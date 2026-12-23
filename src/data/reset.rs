// SPDX-License-Identifier: GPL-3.0-only
//! "Forgot PIN?": everything behind the lock goes first, the app lock last.
//!
//! That a reset has started is written down first, in a file that survives AdCtrl being killed, and
//! AdCtrl starts again: nothing of the old run (open connections, copies in memory) can write anything
//! back. The erasing happens at that start, before a window shows, and is done again at the next one
//! if it was cut off. The lock is only taken off when everything is gone. Only AdCtrl's own files and
//! keyring items are touched.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::data::{guard, lock, servers, state};

const MARKER: &str = "reset-started";
/// The last try left something behind (the lock screen says so).
static FAILED: AtomicBool = AtomicBool::new(false);

/// Where the lock's own state is.
fn dir() -> PathBuf {
    gtk::glib::user_data_dir().join("adctrl")
}

/// Makes a new or removed file in [dir] survive a power cut.
fn sync_dir(dir: &Path) {
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
}

/// Test builds: CTRL_TEST_RESET_KILL=<step> ends the app at that step, with no chance to tidy up.
fn test_kill(step: &str) {
    if crate::hook!("CTRL_TEST_RESET_KILL").as_deref() == Ok(step) {
        std::process::abort();
    }
}

/// This program, also while an update is replacing its file.
fn exe() -> String {
    let own = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
    own.strip_suffix(" (deleted)").map(str::to_string).unwrap_or(own)
}

/// Writes down that everything has to go, and starts AdCtrl again to do it. Only returns when that
/// didn't work; nothing has been erased then.
pub fn start() {
    if guard::write_private(&dir().join(MARKER), b"1").is_err() {
        return;
    }
    sync_dir(&dir());
    test_kill("started");
    use std::os::unix::process::CommandExt;
    let _ = std::process::Command::new(exe()).exec();
    let _ = std::fs::remove_file(dir().join(MARKER));
}

/// The right PIN (or finger) was given after all: what's left stays.
pub fn cancel() {
    let m = dir().join(MARKER);
    if m.exists() {
        let _ = std::fs::remove_file(m);
    }
    FAILED.store(false, Ordering::SeqCst);
}

pub fn failed() -> bool {
    FAILED.load(Ordering::SeqCst)
}

/// At the start, before anything else: finishes a reset that was started. Without one, nothing.
pub fn finish() {
    if !dir().join(MARKER).exists() {
        return;
    }
    if !crate::rt::rt().block_on(erase()) {
        FAILED.store(true, Ordering::SeqCst);
        return;
    }
    test_kill("erased");
    crate::rt::rt().block_on(lock::reset());
    test_kill("unlocked");
    let _ = std::fs::remove_file(dir().join(MARKER));
    sync_dir(&dir());
}

/// Deletes one file. True when it isn't there any more.
fn gone(file: &Path) -> bool {
    std::fs::remove_file(file).is_ok() || !file.exists()
}

/// Deletes what is in [dir] except [keep]. True when nothing else is left.
fn empty(dir: &Path, keep: &[&str]) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else { return !dir.exists() };
    let mut ok = true;
    for e in rd.flatten() {
        if keep.iter().any(|k| e.file_name() == *k) {
            continue;
        }
        // (A link is removed itself, not what it points to.)
        let r = if e.file_type().is_ok_and(|t| t.is_dir()) { std::fs::remove_dir_all(e.path()) } else { std::fs::remove_file(e.path()) };
        ok &= r.is_ok();
    }
    sync_dir(dir);
    ok
}

/// Deletes every keyring item of this [kind] of ours, also one whose account is already gone from the
/// list. True when the keyring answered and has none left: only then may the lock go.
async fn forget_items(kind: &str) -> bool {
    let Ok(kr) = crate::data::keyring().await else { return false };
    let _ = kr.unlock().await;
    let a = std::collections::HashMap::from([("application", crate::app_id()), ("kind", kind)]);
    let _ = kr.delete(&a).await;
    kr.search_items(&a).await.is_ok_and(|l| l.is_empty())
}

/// The servers with their passwords, and the statistics. The settings stay.
async fn erase() -> bool {
    // (The keyring first: the list of servers is still there when this is cut off.)
    if !(forget_items("password").await & forget_items("pause-end").await) {
        return false;
    }
    servers::delete_all_passwords().await;
    state::clear_all_pause_secrets().await;
    empty(&dir(), &["lock.json", MARKER]) & gone(&gtk::glib::user_config_dir().join("adctrl").join("servers.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empties_but_keeps() {
        let d = std::env::temp_dir().join(format!("adctrl-reset-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("own/art")).unwrap();
        std::fs::create_dir_all(d.join("other")).unwrap();
        for f in ["own/lock.json", "own/art/a.bin", "own/x.json", "other/kept.txt"] {
            std::fs::write(d.join(f), "x").unwrap();
        }
        std::os::unix::fs::symlink(d.join("other"), d.join("own/link")).unwrap();
        assert!(empty(&d.join("own"), &["lock.json"]));
        assert_eq!(std::fs::read_dir(d.join("own")).unwrap().count(), 1);
        assert!(d.join("other/kept.txt").exists(), "what a link points to stays");
        assert!(empty(&d.join("not-there"), &[]));
        let _ = std::fs::remove_dir_all(&d);
    }
}
