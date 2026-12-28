// SPDX-License-Identifier: GPL-3.0-only
//! The last known Overview per server (OverviewRepository.kt, SealedCache): it holds the top domains
//! and clients, so it's sealed with AES-256-GCM under a data key kept in the keyring. It's a cache:
//! a file that can't be opened is deleted and fetched again.

use std::path::PathBuf;
use std::sync::Mutex;

use base64::Engine;
use rand::RngCore;

use crate::data::guard::{Secret, keyring};
use crate::logic::ops::OverviewSnapshot;

const MARK: &[u8] = b"ADCTRL-REST1";
static KEY: Mutex<Option<[u8; 32]>> = Mutex::new(None);
/// One look-up (and at most one new key) at a time: a load and a save running together must not
/// each make (and store) a key, or what was sealed with the first one can't be opened again.
static GETTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn dir() -> PathBuf {
    gtk::glib::user_data_dir().join("adctrl").join("overview")
}

/// The data key, made once and never replaced.
async fn key() -> Option<[u8; 32]> {
    let _one_at_a_time = GETTING.lock().await;
    if let Some(k) = *KEY.lock().unwrap() {
        return Some(k);
    }
    let read = |b: Vec<u8>| <[u8; 32]>::try_from(base64::engine::general_purpose::STANDARD.decode(b).ok()?).ok();
    let k = match keyring(crate::app_id(), "data-key", Secret::GetKey).await.ok()? {
        Some(b) => read(b)?,
        None => {
            let mut k = [0u8; 32];
            rand::thread_rng().fill_bytes(&mut k);
            let value = base64::engine::general_purpose::STANDARD.encode(k).into_bytes();
            keyring(crate::app_id(), "data-key", Secret::PutNew { label: "AdCtrl data key".into(), value }).await.ok()?;
            // Only a key that reads back is used.
            read(keyring(crate::app_id(), "data-key", Secret::GetKey).await.ok()??)?
        }
    };
    *KEY.lock().unwrap() = Some(k);
    Some(k)
}

pub async fn save(snap: &OverviewSnapshot) {
    let Some(k) = key().await else { return };
    let Ok(json) = serde_json::to_vec(snap) else { return };
    let mut out = MARK.to_vec();
    out.extend(crate::data::lock::seal_bytes(&k, &json));
    let _ = std::fs::create_dir_all(dir());
    let p = dir().join(format!("{}.json", snap.server_id));
    let tmp = p.with_extension("tmp");
    if std::fs::write(&tmp, out).is_ok() {
        let _ = std::fs::set_permissions(&tmp, <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o600));
        let _ = std::fs::rename(tmp, p);
    }
}

pub async fn load(id: &str) -> Option<OverviewSnapshot> {
    let p = dir().join(format!("{id}.json"));
    let data = std::fs::read(&p).ok()?;
    let plain = if let Some(sealed) = data.strip_prefix(MARK) {
        let k = key().await?;
        match crate::data::lock::open_bytes(&k, sealed) {
            Some(p) => p,
            None => {
                let _ = std::fs::remove_file(&p);
                return None;
            }
        }
    } else {
        data
    };
    serde_json::from_slice(&plain).ok()
}

pub fn forget(id: &str) {
    let _ = std::fs::remove_file(dir().join(format!("{id}.json")));
}
