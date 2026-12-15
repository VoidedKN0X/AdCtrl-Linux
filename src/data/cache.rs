// SPDX-License-Identifier: GPL-3.0-only
//! The last known Overview per server (OverviewRepository.kt, SealedCache): it holds the top domains
//! and clients, so it's sealed with AES-256-GCM under a data key kept in the keyring. It's a cache:
//! a file that can't be opened is deleted and fetched again.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use base64::Engine;
use rand::RngCore;

use crate::logic::ops::OverviewSnapshot;

const MARK: &[u8] = b"ADCTRL-REST1";
static KEY: Mutex<Option<[u8; 32]>> = Mutex::new(None);
/// One look-up (and at most one new key) at a time: a load and a save running together must not
/// each make (and store) a key, or what was sealed with the first one can't be opened again.
static GETTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn dir() -> PathBuf {
    gtk::glib::user_data_dir().join("adctrl").join("overview")
}

fn attrs() -> HashMap<&'static str, &'static str> {
    HashMap::from([("application", crate::app_id()), ("kind", "data-key")])
}

/// The data key, made once and never replaced.
async fn key() -> Option<[u8; 32]> {
    let _one_at_a_time = GETTING.lock().await;
    if let Some(k) = *KEY.lock().unwrap() {
        return Some(k);
    }
    let kr = crate::data::keyring().await.ok()?;
    let found = kr.search_items(&attrs()).await.ok()?;
    let k: [u8; 32] = if let Some(item) = found.first() {
        let s = item.secret().await.ok()?;
        let raw = base64::engine::general_purpose::STANDARD.decode(&*s).ok()?;
        raw.try_into().ok()?
    } else {
        let mut k = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut k);
        kr.create_item("AdCtrl data key", &attrs(), base64::engine::general_purpose::STANDARD.encode(k).into_bytes(), true).await.ok()?;
        k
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

pub fn forget_all() {
    let _ = std::fs::remove_dir_all(dir());
}
