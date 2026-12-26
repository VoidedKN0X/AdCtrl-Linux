// SPDX-License-Identifier: GPL-3.0-only
//! Export and import of AdCtrl's own settings and the list of servers (SettingsBackup.kt): nothing
//! secret is ever in the file, and an import only adds servers you don't have yet (without a
//! password, a trusted certificate or plain HTTP). The file format is the Android app's.

use serde::{Deserialize, Serialize};

pub const FORMAT: &str = "adctrl-settings";
pub const VERSION: u32 = 1;
pub const MAX_BYTES: usize = 256 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SettingsBackup {
    pub format: String,
    pub version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    pub settings: BackupSettings,
    pub servers: Vec<BackupServer>,
}

impl Default for SettingsBackup {
    fn default() -> Self {
        Self { format: FORMAT.into(), version: VERSION, app_version: None, created_at: None, settings: BackupSettings::default(), servers: vec![] }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BackupSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dynamic_color: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hide_screenshots: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hide_recents: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queries_live: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pause_limit_minutes: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notify_events: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notify_interval_minutes: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BackupServer {
    pub name: String,
    pub url: String,
    pub username: String,
    pub read_only: bool,
}

pub struct ImportPlan {
    pub to_add: Vec<BackupServer>,
    pub already_here: Vec<BackupServer>,
}

#[derive(Debug)]
pub enum BackupError {
    NotValid,
    TooNew,
}

/// Android's theme names ↔ ours.
fn theme_to_file(t: &str) -> &'static str {
    match t {
        "light" => "LIGHT",
        "dark" => "DARK",
        "black" => "BLACK",
        _ => "SYSTEM",
    }
}
fn theme_from_file(t: &str) -> Option<&'static str> {
    match t {
        "LIGHT" => Some("light"),
        "DARK" => Some("dark"),
        "BLACK" => Some("black"),
        "SYSTEM" => Some("system"),
        _ => None,
    }
}

pub fn current() -> SettingsBackup {
    let p = crate::data::prefs::load();
    let mut events = p.events.clone();
    events.sort();
    let now = gtk::glib::DateTime::now_local().ok().and_then(|d| d.format_iso8601().ok()).map(|s| s.to_string());
    SettingsBackup {
        app_version: Some(env!("CARGO_PKG_VERSION").into()),
        created_at: now,
        settings: BackupSettings {
            theme: Some(theme_to_file(&p.theme).into()),
            dynamic_color: Some(p.legacy_dynamic_color),
            hide_screenshots: Some(p.hide_screenshots),
            hide_recents: Some(p.hide_recents),
            queries_live: Some(p.queries_live),
            pause_limit_minutes: Some(p.pause_limit_minutes),
            notify_events: Some(events),
            notify_interval_minutes: Some(p.interval_minutes),
        },
        servers: crate::data::servers::all().into_iter().map(|s| BackupServer { name: s.name, url: s.url, username: s.username, read_only: s.read_only }).collect(),
        ..Default::default()
    }
}

pub fn encode(b: &SettingsBackup) -> String {
    serde_json::to_string_pretty(b).unwrap_or_default()
}

pub fn parse(text: &str) -> Result<SettingsBackup, BackupError> {
    let b: SettingsBackup = serde_json::from_str(text).map_err(|_| BackupError::NotValid)?;
    if b.format != FORMAT {
        return Err(BackupError::NotValid);
    }
    if b.version > VERSION {
        return Err(BackupError::TooNew);
    }
    let addr_ok = |u: &str| u.len() <= 300 && (u.starts_with("http://") || u.starts_with("https://")) && !u.chars().any(char::is_whitespace);
    if b.servers.len() > 50 || b.servers.iter().any(|s| !addr_ok(&s.url) || s.name.len() > 200 || s.username.len() > 200) {
        return Err(BackupError::NotValid);
    }
    Ok(b)
}

fn key(url: &str, user: &str) -> String {
    format!("{}\n{user}", url.trim_end_matches('/').to_lowercase())
}

pub fn plan(b: &SettingsBackup) -> ImportPlan {
    let have: std::collections::HashSet<String> = crate::data::servers::all().iter().map(|s| key(&s.url, &s.username)).collect();
    let mut seen = std::collections::HashSet::new();
    let unique: Vec<BackupServer> = b.servers.iter().filter(|s| seen.insert(key(&s.url, &s.username))).cloned().collect();
    let (here, new): (Vec<_>, Vec<_>) = unique.into_iter().partition(|s| have.contains(&key(&s.url, &s.username)));
    ImportPlan { to_add: new, already_here: here }
}

/// Applies a settings file; returns how many servers were added, and whether one couldn't be saved.
pub fn apply(b: &SettingsBackup, add: &[BackupServer]) -> (usize, bool) {
    let s = &b.settings;
    crate::data::prefs::update(|p| {
        if let Some(t) = s.theme.as_deref().and_then(theme_from_file) {
            p.theme = t.into();
        }
        if let Some(d) = s.dynamic_color {
            p.legacy_dynamic_color = d;
        }
        // Hiding can be switched on by a file, never off.
        p.hide_screenshots |= s.hide_screenshots == Some(true);
        p.hide_recents |= s.hide_recents == Some(true);
        if let Some(q) = s.queries_live {
            p.queries_live = q;
        }
        if let Some(ev) = &s.notify_events {
            p.events = ev.iter().filter(|e| crate::data::prefs::EVENTS.contains(&e.as_str())).cloned().collect();
        }
        if let Some(i) = s.notify_interval_minutes.filter(|i| crate::data::prefs::INTERVALS.contains(i)) {
            p.interval_minutes = i;
        }
        if let Some(l) = s.pause_limit_minutes.filter(|l| crate::data::prefs::PAUSE_LIMITS.contains(l)) {
            p.pause_limit_minutes = l;
        }
    });
    let (mut added, mut failed) = (0, false);
    for item in add {
        let Ok(base) = crate::data::servers::parse_address(&item.url) else { continue };
        let host = reqwest::Url::parse(&base).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
        let s = crate::data::servers::Server {
            id: crate::data::servers::new_id(),
            name: if item.name.trim().is_empty() { host } else { item.name.clone() },
            url: base,
            username: item.username.clone(),
            cert_pin: String::new(),
            allow_http: false,
            read_only: item.read_only,
            version: String::new(),
            sign_in: crate::data::servers::new_id(),
        };
        if crate::data::servers::save(&s, false) {
            added += 1;
        } else {
            failed = true;
        }
    }
    (added, failed)
}
