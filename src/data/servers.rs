// SPDX-License-Identifier: GPL-3.0-only
//! Saved servers and the active one (Server.kt, ServerStore.kt, NetworkGuard.kt). Server settings are
//! plain JSON in ~/.config/adctrl; passwords live in the keyring (oo7), and with the app lock on they
//! are also sealed with the lock's key (see [`crate::data::lock`]). AdCtrl only ever talks to exactly
//! the saved address: there is no second or fallback address.

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Mutex, RwLock};

use serde::{Deserialize, Serialize};

use super::guard::Secret;

/// Garbled in a damaged file counts as on: damage doesn't take a protection off. (Missing: from an older version, off.)
fn on_if_garbled<'d, D: serde::Deserializer<'d>>(d: D) -> Result<bool, D::Error> {
    Ok(serde_json::Value::deserialize(d)?.as_bool().unwrap_or(true))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Server {
    pub id: String,
    pub name: String,
    /// Base address without a path: https://adguard.example.com or http://192.168.0.2:3000.
    pub url: String,
    pub username: String,
    /// SHA-256 fingerprint of the pinned self-signed certificate; empty when trusted normally.
    pub cert_pin: String,
    /// Plain HTTP allowed (only for addresses on your own network).
    pub allow_http: bool,
    /// Hide every action that changes something, and refuse to send one.
    #[serde(deserialize_with = "on_if_garbled")]
    pub read_only: bool,
    /// Last seen AdGuard Home version.
    pub version: String,
    /// A new random number with every sign-in that is saved: what a refusal is kept for (refused.rs). Nothing of the password.
    pub sign_in: String,
}

impl Server {
    pub fn parsed(&self) -> Option<reqwest::Url> {
        reqwest::Url::parse(&self.url).ok()
    }
    pub fn host(&self) -> String {
        self.parsed().and_then(|u| u.host_str().map(|h| h.trim_matches(['[', ']']).to_string())).unwrap_or_else(|| self.url.clone())
    }
    pub fn is_http(&self) -> bool {
        self.url.starts_with("http://")
    }
    /// The first letter of the name, or None (an IP address: the shield shows instead).
    pub fn initial(&self) -> Option<String> {
        self.name.trim().chars().next().filter(|c| c.is_alphabetic()).map(|c| c.to_uppercase().to_string())
    }
    /// No https://, but http:// stays visible as a warning.
    pub fn display_url(&self) -> String {
        self.url.trim_start_matches("https://").to_string()
    }
    pub fn agh_version(&self) -> crate::api::AghVersion {
        crate::api::AghVersion::parse(&self.version)
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    servers: Vec<Server>,
    active: Option<String>,
}

static STORE: RwLock<Option<Stored>> = RwLock::new(None);

pub fn path() -> PathBuf {
    gtk::glib::user_config_dir().join("adctrl").join("servers.json")
}

fn with<T>(f: impl FnOnce(&mut Stored) -> T) -> T {
    let mut g = STORE.write().unwrap();
    if g.is_none() {
        *g = Some(read_from(&path()));
    }
    f(g.as_mut().unwrap())
}

fn read_from(path: &std::path::Path) -> Stored {
    let mut s: Stored = crate::intact::load(path);
    // (Of a damaged row there may be too little left to be a server.)
    s.servers.retain(|x| !x.id.is_empty() && !x.url.is_empty());
    s
}

/// Every saved server is in the list: what belongs to one that isn't there may go.
pub fn complete() -> bool {
    with(|_| ());
    crate::intact::complete(&path())
}

/// [f] on the list, only when the result gets on disk; else false, and [s] is as it was.
#[must_use]
fn commit(path: &std::path::Path, s: &mut Stored, f: impl FnOnce(&mut Stored)) -> bool {
    let mut next = s.clone();
    f(&mut next);
    let ok = serde_json::to_vec_pretty(&next).is_ok_and(|j| crate::intact::write(path, &j).is_ok());
    if ok {
        *s = next;
    }
    ok
}

pub fn all() -> Vec<Server> {
    with(|s| s.servers.clone())
}

pub fn get(id: &str) -> Option<Server> {
    with(|s| s.servers.iter().find(|x| x.id == id).cloned())
}

pub fn active() -> Option<Server> {
    with(|s| {
        let id = s.active.clone();
        s.servers.iter().find(|x| Some(&x.id) == id.as_ref()).or(s.servers.first()).cloned()
    })
}

// (Each of these: false when it isn't on disk, and then nothing changed.)

#[must_use]
pub fn set_active(id: Option<&str>) -> bool {
    with(|s| commit(&path(), s, |s| s.active = id.map(str::to_string)))
}

/// Saves [server]; with [show] it becomes the active one.
#[must_use]
pub fn save(server: &Server, show: bool) -> bool {
    with(|s| {
        commit(&path(), s, |s| {
            match s.servers.iter_mut().find(|x| x.id == server.id) {
                Some(x) => *x = server.clone(),
                None => s.servers.push(server.clone()),
            }
            if show || s.active.is_none() {
                s.active = Some(server.id.clone());
            }
        })
    })
}

pub fn update(id: &str, f: impl FnOnce(&mut Server)) -> bool {
    with(|s| {
        commit(&path(), s, |s| {
            if let Some(x) = s.servers.iter_mut().find(|x| x.id == id) {
                f(x);
            }
        })
    })
}

#[must_use]
pub fn remove(id: &str) -> bool {
    // (The last sign-in takes what was kept of a damaged list along.)
    let ok = with(|s| {
        (s.servers.iter().any(|x| x.id != id) || super::kept_copies::delete(&path())) && commit(&path(), s, |s| {
            s.servers.retain(|x| x.id != id);
            if s.active.as_deref() == Some(id) {
                s.active = s.servers.first().map(|x| x.id.clone());
            }
        })
    });
    if ok {
        forget_cached(id);
    }
    ok
}

pub fn new_id() -> String {
    use rand::RngCore;
    let mut b = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = hex::encode(b);
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

// ---------- Addresses ----------

#[derive(Debug, PartialEq)]
pub enum AddressProblem {
    Invalid,
    HttpPublic,
}

/// Turns what the user typed into a base URL. No scheme means HTTPS; paths are dropped.
/// Plain http:// is only accepted for addresses on the user's own network.
pub fn parse_address(input: &str) -> Result<String, (AddressProblem, Option<String>)> {
    let text = input.trim().trim_end_matches('/');
    if text.is_empty() {
        return Err((AddressProblem::Invalid, None));
    }
    let lower = text.to_lowercase();
    let http = lower.starts_with("http://");
    let has_scheme = http || lower.starts_with("https://");
    let with_scheme = if has_scheme { text.to_string() } else { format!("https://{text}") };
    let Ok(u) = reqwest::Url::parse(&with_scheme) else { return Err((AddressProblem::Invalid, None)) };
    let Some(host) = u.host_str().filter(|h| !h.is_empty()) else { return Err((AddressProblem::Invalid, None)) };
    if host.contains(' ') {
        return Err((AddressProblem::Invalid, None));
    }
    let scheme = if http { "http" } else { "https" };
    let base = match u.port() {
        Some(p) => format!("{scheme}://{host}:{p}"),
        None => format!("{scheme}://{host}"),
    };
    if http && !is_private_host(host) {
        return Err((AddressProblem::HttpPublic, Some(base)));
    }
    Ok(base)
}

/// scheme://host:port, what the allowlist works on.
pub fn origin(u: &reqwest::Url) -> String {
    format!("{}://{}:{}", u.scheme(), u.host_str().unwrap_or("").to_lowercase(), u.port_or_known_default().unwrap_or(0))
}

const LOCAL_SUFFIXES: [&str; 5] = [".lan", ".local", ".home.arpa", ".internal", ".ts.net"];

/// Addresses that can only be on the user's own network or tailnet (or this phone itself, where
/// AdGuard Home can run too).
pub fn is_private_host(host: &str) -> bool {
    let h = host.trim_matches(['[', ']']).to_lowercase();
    if let Ok(ip) = h.parse::<IpAddr>() {
        return is_private_ip(ip);
    }
    if !h.contains('.') {
        return !h.is_empty();
    }
    LOCAL_SUFFIXES.iter().any(|s| h.ends_with(s))
}

pub fn is_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let [a, b, ..] = v.octets();
            a == 10 || a == 127 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168) || (a == 169 && b == 254) || (a == 100 && (64..=127).contains(&b))
        }
        IpAddr::V6(v) => {
            let s = v.segments();
            v.is_loopback() || (s[0] & 0xfe00) == 0xfc00 || (s[0] & 0xffc0) == 0xfe80
        }
    }
}

// ---------- The host allowlist ----------

static PENDING: Mutex<Option<(String, bool)>> = Mutex::new(None);

/// Server setup may contact the address it's testing, and nothing else that isn't saved.
pub fn begin_setup(base: &str, allow_http: bool) {
    if let Ok(u) = reqwest::Url::parse(base) {
        *PENDING.lock().unwrap() = Some((origin(&u), allow_http));
    }
}

pub fn end_setup() {
    *PENDING.lock().unwrap() = None;
}

/// None when [u] may be requested, otherwise why not.
pub fn check_allowed(u: &reqwest::Url) -> Option<crate::api::AghError> {
    let o = origin(u);
    let saved = all().into_iter().find(|s| s.parsed().map(|p| origin(&p)) == Some(o.clone()));
    let pending = PENDING.lock().unwrap().clone().filter(|(po, _)| *po == o);
    if saved.is_none() && pending.is_none() {
        return Some(crate::api::AghError::BlockedHost);
    }
    if u.scheme() != "https" {
        let allowed = (saved.map(|s| s.allow_http).unwrap_or(false) || pending.map(|p| p.1).unwrap_or(false)) && is_private_host(u.host_str().unwrap_or(""));
        if !allowed {
            return Some(crate::api::AghError::CleartextRefused);
        }
    }
    None
}

// ---------- Passwords ----------

static SECRET_CACHE: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

fn cache_get(id: &str) -> Option<String> {
    SECRET_CACHE.lock().unwrap().as_ref().and_then(|m| m.get(id).cloned())
}
fn cache_put(id: &str, pw: &str) {
    SECRET_CACHE.lock().unwrap().get_or_insert_with(HashMap::new).insert(id.to_string(), pw.to_string());
}
fn forget_cached(id: &str) {
    if let Some(m) = SECRET_CACHE.lock().unwrap().as_mut() {
        m.remove(id);
    }
}
/// The app locked: drop every decrypted password from memory.
pub fn forget_secrets() {
    *SECRET_CACHE.lock().unwrap() = None;
}

async fn ask(id: &str, what: Secret) -> Result<Option<Vec<u8>>, ()> {
    #[cfg(test)]
    return super::fake_keyring::ask("password", id, what);
    #[cfg(not(test))]
    {
        let _asking = Asking::new();
        super::guard::keyring_of(crate::app_id(), "password", Some(("server", id)), what).await
    }
}

static ASKING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Counts a question to the keyring for as long as it runs, also when it's dropped halfway.
struct Asking;

impl Asking {
    fn new() -> Self {
        ASKING.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Asking
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        ASKING.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// A password is being asked of the keyring at this moment, and hasn't come yet.
pub fn asking_keyring() -> bool {
    ASKING.load(std::sync::atomic::Ordering::SeqCst) > 0
}

/// What's stored for a server: the password, or a sealed one ("vault1:…"). Err: the keyring didn't answer.
pub async fn stored_secret(id: &str) -> Result<Option<String>, ()> {
    Ok(ask(id, Secret::Get).await?.and_then(|b| String::from_utf8(b).ok()))
}

async fn write_stored(id: &str, name: &str, value: &str) -> bool {
    ask(id, Secret::Put { label: format!("AdCtrl: {name}"), value: value.as_bytes().to_vec() }).await.is_ok()
}

/// The password, empty while it's sealed and AdCtrl is locked. Err: the keyring didn't answer.
pub async fn password(id: &str) -> Result<String, ()> {
    if let Some(p) = cache_get(id) {
        return Ok(p);
    }
    let Some(stored) = stored_secret(id).await? else { return Ok(String::new()) };
    let plain = if crate::data::lock::is_sealed(&stored) { crate::data::lock::open(&stored).unwrap_or_default() } else { stored };
    if !plain.is_empty() && !crate::data::lock::is_locked() {
        cache_put(id, &plain);
    }
    Ok(plain)
}

/// Why a saved password can't be sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotSent {
    /// The keyring didn't answer.
    Keyring,
    /// It's sealed, and AdCtrl is locked (or was, a moment ago).
    Locked,
    /// It's sealed and can't be opened any more, though AdCtrl is unlocked.
    Damaged,
    /// None is saved (yet: the server came with imported settings).
    Missing,
}

/// The password to sign in with. Never an empty one: that counts as a wrong one on the server.
pub async fn password_to_send(id: &str) -> Result<String, NotSent> {
    use crate::data::lock;
    if let Some(p) = cache_get(id) {
        return Ok(p);
    }
    let Some(stored) = stored_secret(id).await.map_err(|()| NotSent::Keyring)?.filter(|s| !s.is_empty()) else { return Err(NotSent::Missing) };
    if !lock::is_sealed(&stored) {
        return Ok(stored);
    }
    let (at, locked) = (lock::locks(), lock::is_locked());
    match lock::open(&stored) {
        Some(p) => {
            if !lock::is_locked() {
                cache_put(id, &p);
            }
            Ok(p)
        }
        None if locked || lock::is_locked() || lock::locks() != at => Err(NotSent::Locked),
        None => Err(NotSent::Damaged),
    }
}

/// Whether passwords are sealed with the app lock: with the lock on, unless background checks are on.
pub fn seal_policy() -> bool {
    let p = crate::data::prefs::load();
    crate::data::lock::enabled() && !p.polling
}

/// One at a time: sealing the saved passwords, turning the lock on or off, and saving or deleting one.
pub static SEALING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// After an unlock, or when background checks were turned on or off: every saved password is as [seal_policy] says. (One can be
/// saved without the lock: it came on while it was being turned off, or the keyring didn't answer when it was turned on.)
pub async fn seal_again() {
    let _one = SEALING.lock().await;
    if crate::data::lock::enabled() {
        let _ = apply_sealing(seal_policy()).await;
    }
}

/// Saves a password (sealed when the policy says so; never written unsealed when it should be sealed).
/// False: it couldn't be saved.
#[must_use]
pub async fn save_password(id: &str, name: &str, pw: &str) -> bool {
    if pw.is_empty() {
        return true;
    }
    let _one = SEALING.lock().await;
    let value = if seal_policy() { crate::data::lock::seal(pw) } else { Some(pw.to_string()) };
    let Some(value) = value else { return false };
    let ok = write_stored(id, name, &value).await;
    if ok {
        forget_cached(id);
    }
    ok
}

/// What [stored_secret] gave before a [save_password], back in its place: the server itself couldn't be saved.
pub async fn put_password_back(id: &str, name: &str, before: Option<String>) {
    let _one = SEALING.lock().await;
    match before {
        Some(v) => {
            write_stored(id, name, &v).await;
            forget_cached(id);
        }
        None => delete_stored(id).await,
    }
}

pub async fn delete_password(id: &str) {
    let _one = SEALING.lock().await;
    delete_stored(id).await;
}

async fn delete_stored(id: &str) {
    forget_cached(id);
    super::refused::forget(id);
    let _ = ask(id, Secret::Delete).await;
}

/// The password is sealed and AdCtrl is locked: nothing can sign in to this server right now. Err: the
/// keyring didn't answer.
pub async fn sealed_now(id: &str) -> Result<bool, ()> {
    if crate::data::lock::is_open() {
        return Ok(false);
    }
    Ok(stored_secret(id).await?.is_some_and(|s| crate::data::lock::is_sealed(&s)))
}

/// Seals or unseals every saved password to match [seal] (only while unlocked). False when one of them
/// couldn't be read or written: that one is still as it was, so the lock must not go.
#[must_use]
pub async fn apply_sealing(seal: bool) -> bool {
    apply_to(&all(), seal).await
}

async fn apply_to(servers: &[Server], seal: bool) -> bool {
    let mut done = true;
    for s in servers {
        let stored = match stored_secret(&s.id).await {
            Ok(Some(v)) => v,
            Ok(None) => continue,
            Err(()) => {
                done = false;
                continue;
            }
        };
        let sealed = crate::data::lock::is_sealed(&stored);
        if sealed == seal || stored.is_empty() {
            continue;
        }
        let clear = if sealed {
            match crate::data::lock::open(&stored) {
                Some(c) => c,
                // Sealed by a lock that is gone: nothing opens it any more.
                None => {
                    done &= crate::data::lock::is_open();
                    continue;
                }
            }
        } else {
            stored
        };
        let value = if seal { crate::data::lock::seal(&clear) } else { Some(clear) };
        done &= match value {
            Some(v) => write_stored(&s.id, &s.name, &v).await && stored_secret(&s.id).await == Ok(Some(v)),
            None => false,
        };
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_garbled_read_only_flag_is_on() {
        let on = |json: &str| {
            let d = std::env::temp_dir().join(format!("adctrl-read-only-{}", std::process::id()));
            std::fs::create_dir_all(&d).unwrap();
            let p = d.join("server.json");
            std::fs::write(&p, json).unwrap();
            let s: Server = crate::intact::load(&p);
            let _ = std::fs::remove_dir_all(&d);
            assert_eq!(s.id, "a");
            s.read_only
        };
        for x in ["\"tr\"", "null", "7", "{}", "true"] {
            assert!(on(&format!(r#"{{"id":"a","read_only":{x}}}"#)), "{x}");
        }
        assert!(!on(r#"{"id":"a","read_only":false}"#) && !on(r#"{"id":"a"}"#));
    }

    use crate::data::fake_keyring::with;

    /// (The build machine is root, whom a folder without write permission doesn't stop: only this thread isn't.)
    #[test]
    fn a_server_that_can_not_be_removed_stays() {
        use std::os::unix::fs::PermissionsExt;
        unsafe extern "C" {
            fn setfsuid(uid: u32) -> i32;
        }
        let d = std::env::temp_dir().join(format!("adctrl-servers-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("servers.json");
        std::fs::write(&p, r#"{"servers":[{"id":"a","name":"Home","url":"https://adguard.example.org"},{"id":"","url":"https://x.example.org"},{"id":"b","url":5},9],"active":"a"}"#).unwrap();
        let mut s = read_from(&p);
        assert_eq!(s.servers.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["a"], "what is left of a damaged row is no server");
        assert!(commit(&p, &mut s, |_| {}));
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o500)).unwrap();
        std::thread::scope(|t| {
            t.spawn(|| {
                unsafe { setfsuid(65534) };
                assert!(std::fs::write(d.join("x"), "x").is_err(), "nothing can be written here");
                assert!(!commit(&p, &mut s, |s| s.servers.clear()));
            });
        });
        assert_eq!((s.servers.len(), read_from(&p).servers.len()), (1, 1), "here and on disk");
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(commit(&p, &mut s, |s| s.servers.clear()));
        assert!(read_from(&p).servers.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn asking_ends_with_the_question() {
        let a = Asking::new();
        assert!(asking_keyring());
        drop(a);
        assert!(!asking_keyring());
    }

    #[tokio::test]
    async fn a_silent_keyring_is_not_no_password() {
        assert_eq!(password("test-1").await, Ok(String::new()));
        assert!(write_stored("test-1", "Home", "secret-1").await);
        with(|k| (k.silent, k.writes) = (true, 0));
        assert_eq!(password("test-1").await, Err(()));
        assert!(!write_stored("test-1", "Home", "secret-2").await);
        with(|k| k.silent = false);
        assert_eq!(password("test-1").await, Ok("secret-1".into()));
        assert_eq!(with(|k| k.writes), 0);
    }

    /// Two servers, one password saved as it is and one sealed, and the lock open with a key: both sealed after the unlock, written once.
    #[tokio::test]
    async fn the_unlock_seals_what_was_left_open() {
        let list: Vec<Server> = ["two-a", "two-b"].iter().map(|id| serde_json::from_str(&format!(r#"{{"id":"{id}","name":"Home","url":"https://adguard.example.org"}}"#)).unwrap()).collect();
        crate::data::lock::set_key(Some([7; 32]));
        assert!(write_stored("two-a", "Home", "secret-a").await);
        assert!(write_stored("two-b", "Home", &crate::data::lock::seal("secret-b").unwrap()).await);
        with(|k| k.writes = 0);
        assert!(apply_to(&list, true).await);
        assert_eq!(with(|k| k.writes), 1);
        for (id, pw) in [("two-a", "secret-a"), ("two-b", "secret-b")] {
            let v = stored_secret(id).await.unwrap().unwrap();
            assert!(crate::data::lock::is_sealed(&v));
            assert_eq!(crate::data::lock::open(&v).as_deref(), Some(pw));
        }
        // One that is cut off is damaged, not "no password".
        let whole = stored_secret("two-a").await.unwrap().unwrap();
        assert_eq!(password_to_send("two-a").await, Ok("secret-a".into()));
        assert_eq!(password_to_send("nobody").await, Err(NotSent::Missing));
        assert!(write_stored("two-a", "Home", &whole[..whole.len() - 6]).await);
        forget_secrets();
        assert_eq!(password_to_send("two-a").await, Err(NotSent::Damaged));
        // Locked: neither the whole one nor the damaged one is sent, and not an empty one either.
        crate::data::lock::set_locked(true);
        assert_eq!(password_to_send("two-a").await, Err(NotSent::Locked));
        crate::data::lock::set_key(None);
        assert_eq!(password_to_send("two-b").await, Err(NotSent::Locked));
        // A change ends there, and so does whatever isn't on screen; reading on screen waits for the unlock.
        use crate::api::{AghClient, AghError, client::Mode};
        assert_eq!(AghClient::new(list[1].clone(), Mode::Ui).password(true).await, Err(AghError::Cancelled));
        assert_eq!(AghClient::new(list[1].clone(), Mode::Background).password(false).await, Err(AghError::Cancelled));
        assert_eq!(AghClient::new(list[1].clone(), Mode::Timed).password(true).await, Err(AghError::Cancelled));
        let waits = tokio::spawn({
            let s = list[1].clone();
            async move { AghClient::new(s, Mode::Ui).password(false).await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(!waits.is_finished());
        crate::data::lock::set_key(Some([7; 32]));
        crate::data::lock::set_locked(false);
        assert_eq!(waits.await.unwrap(), Ok("secret-b".into()));
        assert!(write_stored("two-a", "Home", &whole).await);
        with(|k| k.writes = 1);
        crate::data::lock::set_key(None);
        assert!(!apply_to(&list, false).await, "without the key none can be opened, and the lock must stay");
        assert_eq!(with(|k| k.writes), 1);
    }
}
