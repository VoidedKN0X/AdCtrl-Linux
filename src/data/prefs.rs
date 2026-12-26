// SPDX-License-Identifier: GPL-3.0-only
//! The app's settings (AppSettings.kt, NotifySettings.kt): a JSON file in ~/.config/adctrl.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::data::lock;
use crate::intact::{self, State};

pub const EVENTS: [&str; 5] = ["PROTECTION_OFF", "PAUSED_LONG", "UNREACHABLE", "LISTS_FAILING", "UPDATE"];
pub const INTERVALS: [u32; 4] = [15, 30, 60, 120];
pub const PAUSE_LIMITS: [u32; 6] = [15, 30, 60, 120, 240, 480];
/// Lock again after this many seconds away; -1 only when the app restarts.
pub const LOCK_TIMEOUTS: [i64; 6] = [0, 60, 300, 900, 3600, -1];

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    // Appearance
    /// "system", "light", "dark" or "black".
    pub theme: String,
    /// "Colour from wallpaper" (on by default since Ctrl Island): the tones come from the phone's
    /// accent colour instead of AdCtrl's green. A new key, so the old switch (off by default before)
    /// doesn't carry over, as on Android.
    pub wallpaper_colour: bool,
    /// The settings file's "dynamic_color": the old switch, which no longer changes anything. Kept
    /// so export and import carry it like Android does.
    #[serde(rename = "system_accent")]
    pub legacy_dynamic_color: bool,
    /// Solid panels instead of glass.
    pub reduce_transparency: bool,
    /// While protection is paused, a notification counts down.
    pub live_countdown: bool,
    // Queries
    pub queries_live: bool,
    // Privacy and security
    /// Whether the lock is on is in lock.json since 1.0.21 (lockstate.rs). Written here as well, for an
    /// older version that may be installed again. None: these settings don't say.
    pub app_lock: Option<bool>,
    pub app_lock_fingerprint: bool,
    /// The fingers that were enrolled then (fprint.rs). None: turned on by a version that didn't look.
    pub app_lock_fingers: Option<String>,
    pub lock_timeout: i64,
    pub lock_changes: bool,
    /// Kept for settings files from Android; Phosh can't hide windows from screenshots.
    pub hide_screenshots: bool,
    pub hide_recents: bool,
    // Notifications
    pub polling: bool,
    /// "Run in the background": AdCtrl keeps running after its window closes and starts at login
    /// while checks or timed jobs need it. Off: nothing runs while it's closed.
    pub run_in_background: bool,
    pub interval_minutes: u32,
    pub push: bool,
    pub events: Vec<String>,
    pub pause_limit_minutes: u32,
    /// The ntfy server AdCtrl subscribes to for push (e.g. https://ntfy.sh).
    pub ntfy_server: String,
    /// The secret topic of AdCtrl's push address.
    pub ntfy_topic: String,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            wallpaper_colour: true,
            legacy_dynamic_color: false,
            reduce_transparency: false,
            live_countdown: true,
            queries_live: true,
            app_lock: None,
            app_lock_fingerprint: false,
            app_lock_fingers: None,
            lock_timeout: 0,
            lock_changes: false,
            hide_screenshots: false,
            hide_recents: false,
            polling: false,
            run_in_background: true,
            interval_minutes: 15,
            push: false,
            events: vec!["PROTECTION_OFF".into(), "PAUSED_LONG".into(), "UNREACHABLE".into()],
            pause_limit_minutes: 60,
            ntfy_server: String::new(),
            ntfy_topic: String::new(),
        }
    }
}

impl Prefs {
    pub fn on(&self, event: &str) -> bool {
        self.events.iter().any(|e| e == event)
    }
}

pub fn path() -> PathBuf {
    gtk::glib::user_config_dir().join("adctrl").join("settings.json")
}

pub fn load() -> Prefs {
    read_from(&path(), lock::enabled())
}

/// Settings that can't be read (whole) don't take a protection off.
fn read_from(path: &std::path::Path, lock_on: bool) -> Prefs {
    let (mut p, state) = intact::load_checked::<Prefs>(path);
    p.lock_changes |= lock_on && state.suspect();
    if !INTERVALS.contains(&p.interval_minutes) {
        p.interval_minutes = 15;
    }
    if !PAUSE_LIMITS.contains(&p.pause_limit_minutes) {
        p.pause_limit_minutes = 60;
    }
    if !LOCK_TIMEOUTS.contains(&p.lock_timeout) {
        p.lock_timeout = 0;
    }
    p
}

/// The app lock's switch as versions before 1.0.21 kept it here, and how the settings were found.
pub fn lock_switch() -> (bool, State) {
    let (p, state) = intact::load_checked::<Prefs>(&path());
    match p.app_lock {
        Some(on) => (on, state),
        None => (false, if state.suspect() { state } else { State::Missing }),
    }
}

/// Settings that could only partly be read are written again (the file as it was is kept, intact.rs).
pub fn repair() {
    if lock_switch().1 == State::Damaged {
        // (With what [read_from] keeps on.)
        update(|_| {});
    }
}

pub fn save(p: &Prefs) {
    // While it isn't known whether the lock is on, the switch can't be written either.
    if lock::asking() {
        return;
    }
    let p = &Prefs { app_lock: Some(lock::enabled()), ..p.clone() };
    // (Not written: that is said, saved.rs.)
    crate::saved::json(p, |b| intact::write(&path(), b));
    set_autostart(crate::bg::wanted() && !crate::ntfyctrl::in_use());
}

pub fn update(f: impl FnOnce(&mut Prefs)) -> Prefs {
    // One at a time: turning the lock on or off changes these on another thread. (Never call this from inside `f`.)
    static CHANGING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = CHANGING.lock();
    let mut p = load();
    f(&mut p);
    save(&p);
    p
}

/// Runs AdCtrl at login with --background while background checks or timed jobs need it.
pub fn set_autostart(on: bool) {
    let dir = gtk::glib::user_config_dir().join("autostart");
    let file = dir.join("com.vknxworks.AdCtrl.Background.desktop");
    if crate::test_mode() {
        // Test runs never start at login.
        return;
    }
    if !on {
        let _ = std::fs::remove_file(file);
        return;
    }
    // Written again when it differs (a path that changed, or one with " (deleted)" from an update).
    let exe = installed_exe();
    let _ = std::fs::create_dir_all(&dir);
    let text = format!("[Desktop Entry]\nType=Application\nName=AdCtrl (background checks)\nComment=Checks your AdGuard Home servers and runs timed pauses\nExec={exe} --background\nIcon=com.vknxworks.AdCtrl\nNoDisplay=true\nX-GNOME-Autostart-enabled=true\n");
    if std::fs::read_to_string(&file).ok().as_deref() != Some(text.as_str()) {
        let _ = std::fs::write(file, text);
    }
}

/// The path to start AdCtrl by (autostart): the running binary's, without the " (deleted)" Linux adds
/// to /proc/self/exe while an update replaces the file; if that file is gone, the installed one in
/// ~/.local/bin, or just the program's name.
pub fn installed_exe() -> String {
    let exe = std::env::current_exe().ok().map(|p| p.display().to_string()).unwrap_or_default();
    let exe = exe.strip_suffix(" (deleted)").unwrap_or(&exe).to_string();
    let name = std::path::Path::new(&exe).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "adctrl".into());
    let local = gtk::glib::home_dir().join(".local/bin").join(&name);
    if !exe.is_empty() && std::path::Path::new(&exe).is_file() {
        exe
    } else if local.is_file() {
        local.display().to_string()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damaged_settings_keep_confirm_changes_on_while_the_lock_is() {
        let d = std::env::temp_dir().join(format!("adctrl-prefs-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("settings.json");
        let read = |json: &str, lock_on| {
            std::fs::write(&f, json).unwrap();
            read_from(&f, lock_on).lock_changes
        };
        for damaged in ["", "{\"lock_changes\": tr", r#"{"lock_changes":"no","theme":"dark"}"#, r#"{"theme":5}"#] {
            assert!(read(damaged, true), "{damaged}");
            assert!(!read(damaged, false), "{damaged}");
        }
        assert!(!read(r#"{"lock_changes":false}"#, true) && !read("{}", true) && read(r#"{"lock_changes":true}"#, true));
        // Turned off again: that is a good file.
        std::fs::write(&f, serde_json::to_vec(&Prefs { lock_changes: false, ..read_from(&f, true) }).unwrap()).unwrap();
        assert!(!read_from(&f, true).lock_changes);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
