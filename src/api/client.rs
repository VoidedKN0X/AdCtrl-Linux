// SPDX-License-Identifier: GPL-3.0-only
//! The AdGuard Home REST client (AghClient.kt): <server>/control/…, signed in with HTTP Basic auth on
//! every request. Never logs requests, responses, the password or addresses with credentials.
//!
//! Every request goes through the host allowlist (only saved servers, plus the one being set up),
//! redirects are never followed, plain-HTTP servers only resolve to private addresses, and read-only
//! mode and "Confirm changes" are enforced here for every request that could change something.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use base64::Engine;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::error::AghError;
use super::models::ServerStatus;
use super::signin::SignIn;
use super::AghVersion;
use crate::data::refused;
use crate::data::servers::Server;

/// How the client signs in, and what it may do.
#[derive(Clone, Debug)]
pub enum Mode {
    /// The app on screen: waits while AdCtrl is locked, asks "Confirm changes" before a change.
    Ui,
    /// Background checks: reads only.
    Background,
    /// The timed jobs the user set up: may send the change they were set up for, never asks.
    Timed,
    /// Ending client pauses with the password copy kept for that job only.
    PauseEnd(String),
    /// Server setup, with the password just typed in.
    Setup(String),
}

#[derive(Clone)]
pub struct AghClient {
    pub server: Server,
    mode: Mode,
    http: reqwest::Client,
}

/// Removes nulls from objects (recursively), so every field falls back to its default.
pub fn strip_nulls(v: &mut Value) {
    match v {
        Value::Object(m) => {
            m.retain(|_, x| !x.is_null());
            for x in m.values_mut() {
                strip_nulls(x);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(strip_nulls),
        _ => {}
    }
}

pub fn decode<T: DeserializeOwned>(mut v: Value) -> Result<T, AghError> {
    strip_nulls(&mut v);
    if v.is_null() {
        v = Value::Object(Default::default());
    }
    serde_json::from_value(v).map_err(|_| AghError::NotAdGuard)
}

const CLEARTEXT: &str = "adctrl-cleartext-refused";

/// For plain-HTTP servers given by name: only private addresses are used.
struct PrivateOnly;

impl reqwest::dns::Resolve for PrivateOnly {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let all: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0)).await?.collect();
            let private: Vec<SocketAddr> = all.into_iter().filter(|a| crate::data::servers::is_private_ip(a.ip())).collect();
            if private.is_empty() {
                return Err(Box::new(std::io::Error::other(CLEARTEXT)) as Box<dyn std::error::Error + Send + Sync>);
            }
            Ok(Box::new(private.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

fn http_for(server: &Server) -> reqwest::Client {
    static CACHE: OnceLock<Mutex<HashMap<(String, String), reqwest::Client>>> = OnceLock::new();
    let key = (server.url.clone(), server.cert_pin.clone());
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(c) = cache.lock().unwrap().get(&key) {
        return c.clone();
    }
    let mut b = reqwest::Client::builder()
        // (No Referer: after a redirect it would give the full address here to the other server.)
        .referer(false)
        .user_agent(concat!("AdCtrl/", env!("CARGO_PKG_VERSION"), " (Linux)"))
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(30));
    if server.is_http() {
        b = b.dns_resolver(std::sync::Arc::new(PrivateOnly));
    } else {
        b = b.use_preconfigured_tls(super::tls::config(Some(&server.cert_pin)));
    }
    let c = b.build().expect("HTTP client");
    cache.lock().unwrap().insert(key, c.clone());
    c
}

/// Sorts a network-level failure.
fn from_reqwest(e: &reqwest::Error) -> AghError {
    let mut text = String::new();
    let mut cur: Option<&dyn std::error::Error> = Some(e);
    while let Some(err) = cur {
        text.push_str(&format!("{err:?} {err} | "));
        cur = err.source();
    }
    if text.contains(super::tls::PIN_MISMATCH) {
        AghError::PinMismatch
    } else if text.contains(CLEARTEXT) {
        AghError::CleartextRefused
    } else if text.contains("InvalidCertificate") || text.contains("certificate") || text.contains("UnknownIssuer") {
        AghError::UntrustedCertificate
    } else {
        AghError::Unreachable
    }
}

/// The same for a change: only a connection that couldn't be made says that it wasn't carried out.
fn of_change(e: &reqwest::Error) -> AghError {
    match from_reqwest(e) {
        AghError::Unreachable if !e.is_connect() && !e.is_builder() => AghError::NoAnswer,
        e => e,
    }
}

/// AdGuard Home's own error text, kept short. HTML pages from a proxy are dropped.
fn detail_of(text: &str) -> Option<String> {
    let t = text.trim();
    (!t.is_empty() && !t.starts_with('<')).then(|| t.chars().take(300).collect())
}

impl AghClient {
    pub fn new(server: Server, mode: Mode) -> Self {
        let http = http_for(&server);
        Self { server, mode, http }
    }

    /// A client for the active screen.
    pub fn ui(server: &Server) -> Self {
        Self::new(server.clone(), Mode::Ui)
    }

    pub fn version(&self) -> AghVersion {
        AghVersion::parse(&crate::data::servers::get(&self.server.id).map(|s| s.version).unwrap_or_else(|| self.server.version.clone()))
    }

    fn read_only(&self) -> bool {
        match self.mode {
            Mode::Background => true,
            Mode::Setup(_) => self.server.read_only,
            _ => crate::data::servers::get(&self.server.id).map(|s| s.read_only).unwrap_or(true),
        }
    }

    pub fn url(&self, path: &str) -> Result<reqwest::Url, AghError> {
        let mut u = reqwest::Url::parse(&self.server.url).map_err(|_| AghError::Unreachable)?;
        {
            let mut segs = u.path_segments_mut().map_err(|_| AghError::Unreachable)?;
            segs.clear();
            segs.push("control");
            for s in path.trim_matches('/').split('/').filter(|s| !s.is_empty()) {
                segs.push(s);
            }
        }
        Ok(u)
    }

    /// The password to sign in with. When AdCtrl locks in between, nothing is sent: reading on screen waits for the unlock, a
    /// change has to be made (and confirmed) again.
    pub async fn password(&self, write: bool) -> Result<String, AghError> {
        use crate::data::servers::{NotSent, password_to_send};
        loop {
            match &self.mode {
                Mode::Setup(p) | Mode::PauseEnd(p) => return Ok(p.clone()),
                mode => match password_to_send(&self.server.id).await {
                    Ok(p) => return Ok(p),
                    Err(NotSent::Keyring) => return Err(AghError::Keyring),
                    Err(NotSent::Damaged) => return Err(AghError::PasswordDamaged),
                    Err(NotSent::Missing) => return Err(AghError::PasswordMissing),
                    Err(NotSent::Locked) if write || !matches!(mode, Mode::Ui) => return Err(AghError::Cancelled),
                    Err(NotSent::Locked) => crate::data::lock::wait_unlocked().await,
                },
            }
        }
    }

    /// What every change waits for: not in read-only mode, unlocked, and confirmed. A change that has to read
    /// something first calls this before that, so that the PIN isn't asked between reading and sending.
    pub async fn before_change(&self) -> Result<(), AghError> {
        if self.read_only() {
            return Err(AghError::ReadOnly);
        }
        if matches!(self.mode, Mode::Ui) {
            crate::data::lock::wait_unlocked().await;
            if !crate::data::lock::confirm_change().await {
                return Err(AghError::Cancelled);
            }
        }
        Ok(())
    }

    async fn call(&self, method: reqwest::Method, path: &str, query: &[(&str, String)], body: Option<Value>, write: bool) -> Result<Value, AghError> {
        if write {
            self.before_change().await?;
        } else if matches!(self.mode, Mode::Ui) {
            crate::data::lock::wait_unlocked().await;
        }
        let url = self.url(path)?;
        if let Some(e) = crate::data::servers::check_allowed(&url) {
            return Err(e);
        }
        let is_status = path == "status";
        // Without a tap: not what the server refused, also when that was in a process before this one.
        if !matches!(self.mode, Mode::Ui | Mode::Setup(_)) && refused::is(&self.mark(), &self.sign_in()) {
            return Err(AghError::Unauthorized);
        }
        let (pw, ahead) = loop {
            let pw = self.password(write).await?;
            if matches!(self.mode, Mode::Setup(_)) {
                break (pw, None);
            }
            // A sign-in the server refused isn't sent again, and after a pause one request goes ahead (signin.rs).
            let s = SignIn::new(&self.server.url, &self.server.username, &pw);
            let mut ahead = s.turn().await?;
            if ahead.is_some() && !is_status {
                self.send(reqwest::Method::GET, self.url("status")?, true, &[], None, false, &pw, true).await.or_else(|e| match e {
                    AghError::Server(..) | AghError::Redirect(_) | AghError::NotAdGuard => Ok(Value::Null),
                    e => Err(e),
                })?;
                ahead = None;
            }
            // (Locked while waiting: as in password().)
            if matches!(self.mode, Mode::Ui) && crate::data::lock::is_locked() {
                if write {
                    return Err(AghError::Cancelled);
                }
                drop(ahead);
                crate::data::lock::wait_unlocked().await;
                continue;
            }
            break (pw, ahead);
        };
        self.send(method, url, is_status, query, body, write, &pw, ahead.is_some()).await
    }

    /// Sends one request and notes what the server says to the sign-in.
    #[allow(clippy::too_many_arguments)]
    async fn send(&self, method: reqwest::Method, url: reqwest::Url, is_status: bool, query: &[(&str, String)], body: Option<Value>, write: bool, pw: &str, ahead: bool) -> Result<Value, AghError> {
        let r = self.send_as_is(method, url, query, body, write, pw).await;
        let said = SignIn::new(&self.server.url, &self.server.username, pw).note(r.as_ref().err().cloned(), is_status, ahead);
        // (A blocked address isn't kept: that ends by itself, and the password may be right.)
        if matches!(said, Some(AghError::Unauthorized)) && !matches!(self.mode, Mode::Setup(_)) {
            refused::remember(&self.mark(), &self.sign_in());
        } else if r.is_ok() && refused::is(&self.mark(), &self.sign_in()) {
            refused::forget(&self.mark());
        }
        match said {
            Some(e) => Err(e),
            None => r,
        }
    }

    /// Whose refusal it is: the job that ends a pause has its own copy of the password.
    fn mark(&self) -> String {
        match self.mode {
            Mode::PauseEnd(_) => format!("{}:pause-end", self.server.id),
            _ => self.server.id.clone(),
        }
    }

    /// What a refusal holds for. (Not what the keyring has: without the app lock that is the password itself.)
    fn sign_in(&self) -> String {
        format!("{}\n{}\n{}", self.server.sign_in, self.server.url, self.server.username)
    }

    async fn send_as_is(&self, method: reqwest::Method, url: reqwest::Url, query: &[(&str, String)], body: Option<Value>, write: bool, pw: &str) -> Result<Value, AghError> {
        let auth = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", self.server.username, pw));
        let mut r = self.http.request(method.clone(), url).header("Authorization", format!("Basic {auth}")).header("Accept", "application/json");
        if !query.is_empty() {
            r = r.query(query);
        }
        if method != reqwest::Method::GET {
            r = match body {
                // Exactly "application/json": AdGuard Home refuses anything else with 415.
                Some(b) => r.header("Content-Type", "application/json").body(serde_json::to_vec(&b).unwrap_or_default()),
                None => r.body(Vec::new()),
            };
        }
        let failed = |e: reqwest::Error| if write { of_change(&e) } else { from_reqwest(&e) };
        let resp = r.send().await.map_err(failed)?;
        let code = resp.status().as_u16();
        let location = resp.headers().get("location").and_then(|v| v.to_str().ok()).map(str::to_string);
        let asks = resp.headers().contains_key("www-authenticate");
        let text = resp.text().await.map_err(failed)?;
        match code {
            // AdGuard Home's own has neither: this is a proxy or VPN page in between, and says nothing about the password.
            401 if asks || text.trim_start().starts_with('<') => return Err(AghError::NotAdGuard),
            401 => return Err(AghError::Unauthorized),
            403 => return Err(AghError::Forbidden(detail_of(&text))),
            300..=399 => {
                let host = location.and_then(|l| self.url("").ok()?.join(&l).ok()).and_then(|u| u.host_str().map(str::to_string));
                return Err(AghError::Redirect(host));
            }
            200..=299 => {}
            _ => return Err(AghError::Server(code, detail_of(&text))),
        }
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        if text.trim_start().starts_with('<') {
            return Err(AghError::NotAdGuard);
        }
        // Some actions answer with plain text ("OK"): a success, not data.
        Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    pub async fn get_value(&self, path: &str, query: &[(&str, String)]) -> Result<Value, AghError> {
        self.call(reqwest::Method::GET, path, query, None, false).await
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, String)]) -> Result<T, AghError> {
        decode(self.get_value(path, query).await?)
    }

    pub async fn post(&self, path: &str, body: Option<Value>) -> Result<Value, AghError> {
        self.call(reqwest::Method::POST, path, &[], body, true).await
    }

    /// A POST that only reads (the version check, clients/search, test_upstream_dns).
    pub async fn post_read(&self, path: &str, body: Option<Value>) -> Result<Value, AghError> {
        self.call(reqwest::Method::POST, path, &[], body, false).await
    }

    pub async fn put(&self, path: &str, body: Option<Value>) -> Result<Value, AghError> {
        self.call(reqwest::Method::PUT, path, &[], body, true).await
    }

    /// GET /control/status: also proves the address is AdGuard Home and the sign-in works.
    pub async fn status(&self) -> Result<ServerStatus, AghError> {
        let v = match self.get_value("status", &[]).await {
            Err(AghError::Server(404, _)) => return Err(AghError::NotAdGuard),
            other => other?,
        };
        let s: ServerStatus = decode(v)?;
        if s.version.trim().is_empty() {
            return Err(AghError::NotAdGuard);
        }
        Ok(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// (One address at a time may be asked without being saved.)
    static ALONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    /// A server that answers every request with what `say` gives for its path, after `ms`; and the paths it was asked for.
    fn server(ms: u64, say: impl Fn(&str) -> &'static str + Send + Sync + 'static) -> (String, Arc<Mutex<Vec<String>>>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let (url, asked, say) = (format!("http://{}", l.local_addr().unwrap()), Arc::new(Mutex::new(vec![])), Arc::new(say));
        let list = asked.clone();
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let (list, say) = (list.clone(), say.clone());
                std::thread::spawn(move || {
                    let (mut all, mut b) = (Vec::<u8>::new(), [0u8; 4096]);
                    while !all.windows(4).any(|w| w == b"\r\n\r\n") {
                        match c.read(&mut b) {
                            Ok(k @ 1..) => all.extend(&b[..k]),
                            _ => return,
                        }
                    }
                    let path = String::from_utf8_lossy(&all).split(' ').nth(1).unwrap_or_default().replace("/control/", "");
                    list.lock().unwrap().push(path.clone());
                    std::thread::sleep(Duration::from_millis(ms));
                    let said = say(&path);
                    let _ = c.write_all(format!("HTTP/1.1 {said}\r\nContent-Length: 20\r\nConnection: close\r\n\r\n{{\"version\":\"v0.108\"}}").as_bytes());
                });
            }
        });
        (url, asked)
    }

    #[tokio::test]
    async fn a_missing_part_stops_a_copy() {
        use crate::logic::sync;
        let _alone = ALONE.lock().await;
        for (odd, body) in [("", ""), ("rewrite/list", ""), ("rewrite/list", "<html>Sign in</html>"), ("rewrite/list", "null"), ("rewrite/list", "OK"), ("filtering/status", ""), ("filtering/status", "{\"filters\":[]}"), ("clients", "{}"), ("clients", "<html></html>")] {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let (url, asked) = (format!("http://{}", l.local_addr().unwrap()), Arc::new(Mutex::new(vec![])));
            let list = asked.clone();
            std::thread::spawn(move || {
                for mut c in l.incoming().flatten() {
                    let (mut all, mut b) = (Vec::<u8>::new(), [0u8; 4096]);
                    while !all.windows(4).any(|w| w == b"\r\n\r\n") {
                        match c.read(&mut b) {
                            Ok(k @ 1..) => all.extend(&b[..k]),
                            _ => break,
                        }
                    }
                    let all = String::from_utf8_lossy(&all).to_string();
                    let mut w = all.split(' ');
                    let (method, path) = (w.next().unwrap_or_default().to_string(), w.next().unwrap_or_default().replace("/control/", ""));
                    list.lock().unwrap().push(method);
                    let say = match path.as_str() {
                        p if !odd.is_empty() && p == odd => body,
                        "status" => r#"{"version":"v0.107.79"}"#,
                        "filtering/status" => r#"{"enabled":true,"interval":24,"filters":[],"whitelist_filters":null,"user_rules":null}"#,
                        "rewrite/list" => r#"[{"domain":"nas.example","answer":"10.0.0.4"}]"#,
                        "blocked_services/get" => r#"{"ids":null}"#,
                        "clients" => r#"{"clients":null}"#,
                        _ => r#"{"enabled":false}"#,
                    };
                    let _ = c.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{say}", say.len()).as_bytes());
                }
            });
            crate::data::servers::begin_setup(&url, true);
            let api = AghClient::new(Server { url: url.clone(), username: "admin".into(), allow_http: true, ..Default::default() }, Mode::Setup("example".into()));
            let r = sync::read_snapshot(&api, &AghVersion::parse("v0.107.79")).await;
            assert_eq!(r.is_ok(), odd.is_empty(), "{odd} {body} {r:?}");
            assert!(asked.lock().unwrap().iter().all(|m| m == "GET"));
            // Without the target's own rules nothing is written there either.
            if odd == "filtering/status" {
                let plan = sync::SyncPlan { rules: Some(vec!["||a.example^".into()]), ..Default::default() };
                assert!(sync::apply(&plan, &api, &AghVersion::parse("v0.107.79"), |_| {}).await.is_err());
                assert!(asked.lock().unwrap().iter().all(|m| m == "GET"));
            }
            crate::data::servers::end_setup();
        }
    }

    #[tokio::test]
    async fn a_refused_sign_in_is_not_sent_again_by_itself() {
        use std::sync::atomic::AtomicBool;
        let _alone = ALONE.lock().await;
        let right = Arc::new(AtomicBool::new(false));
        let r2 = right.clone();
        let (url, asked) = server(80, move |_| if r2.load(Ordering::SeqCst) { "200 OK" } else { "401 Unauthorized" });
        let srv = Server { url: url.clone(), username: "admin".into(), allow_http: true, ..Default::default() };
        crate::data::servers::begin_setup(&url, true);
        let api = |pw: &str| AghClient::new(srv.clone(), Mode::PauseEnd(pw.into()));
        let count = || std::mem::take(&mut *asked.lock().unwrap());
        // Five at once, twice: one request, the status, and all of them know.
        let old = api("old");
        for n in [1, 0] {
            let (a, b, c, d, e) = tokio::join!(old.get_value("stats", &[]), old.status(), old.get_value("clients", &[]), old.post_read("version.json", None), old.get_value("dns_info", &[]));
            assert_eq!([a.err(), b.err(), c.err(), d.err(), e.err()], [const { Some(AghError::Unauthorized) }; 5]);
            assert_eq!(count(), vec!["status"; n]);
        }
        // "Retry": one more, still refused.
        super::super::signin::ask_again(&srv);
        assert_eq!(old.status().await.err(), Some(AghError::Unauthorized));
        assert_eq!(old.get_value("stats", &[]).await.err(), Some(AghError::Unauthorized));
        assert_eq!(count(), ["status"]);
        // Kept for a check without a window, also when nothing of this is in memory any more.
        assert!(refused::is(&old.mark(), &old.sign_in()) && !refused::is(&srv.id, &old.sign_in()));
        // A sign-in saved after it is another one, also with the same name.
        let newer = AghClient::new(Server { sign_in: "2".into(), ..srv.clone() }, Mode::PauseEnd("new".into()));
        assert!(!refused::is(&newer.mark(), &newer.sign_in()));
        // Another password is another sign-in; the refused one stays refused.
        refused::forget(&old.mark());
        right.store(true, Ordering::SeqCst);
        assert!(api("new").get_value("stats", &[]).await.is_ok());
        assert_eq!(count(), ["status", "stats"]);
        assert_eq!(old.get_value("stats", &[]).await.err(), Some(AghError::Unauthorized));
        assert!(count().is_empty());
        // Accepted once more (also by setting the server up again with it): everything goes out, without asking first.
        assert!(AghClient::new(srv.clone(), Mode::Setup("old".into())).status().await.is_ok());
        assert!(old.get_value("stats", &[]).await.is_ok() && old.get_value("clients", &[]).await.is_ok());
        assert_eq!(count(), ["status", "stats", "clients"]);
        crate::data::servers::end_setup();
    }

    #[tokio::test]
    async fn blocked_and_unreachable_servers_are_asked_once() {
        let _alone = ALONE.lock().await;
        // The address is blocked: 403 to everything.
        let (url, asked) = server(0, |_| "403 Forbidden");
        let of = |url: &str| AghClient::new(Server { url: url.into(), allow_http: true, ..Default::default() }, Mode::PauseEnd("x".into()));
        crate::data::servers::begin_setup(&url, true);
        for _ in 0..3 {
            assert!(matches!(of(&url).get_value("stats", &[]).await, Err(AghError::SignInRefused(_))));
        }
        assert_eq!(*asked.lock().unwrap(), ["status"]);
        // Only one path is refused (by a proxy): the rest goes on.
        let (url, asked) = server(0, |p| if p == "stats" { "403 Forbidden" } else { "200 OK" });
        crate::data::servers::begin_setup(&url, true);
        for _ in 0..2 {
            assert!(matches!(of(&url).get_value("stats", &[]).await, Err(AghError::Forbidden(_))));
            assert!(of(&url).get_value("clients", &[]).await.is_ok());
        }
        assert_eq!(*asked.lock().unwrap(), ["status", "stats", "status", "clients", "stats", "status", "clients"]);
        // A proxy or VPN page in between wants a sign-in of its own: that isn't AdGuard Home refusing this one, and isn't kept.
        let (url, asked) = server(0, |_| "401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"door\"");
        crate::data::servers::begin_setup(&url, true);
        for _ in 0..2 {
            assert_eq!(of(&url).status().await.err(), Some(AghError::NotAdGuard));
        }
        assert!(!refused::is(&of(&url).mark(), &of(&url).sign_in()));
        assert_eq!(*asked.lock().unwrap(), ["status", "status"]);
        // A server error says nothing about the sign-in.
        let (url, asked) = server(0, |_| "500 Internal Server Error");
        crate::data::servers::begin_setup(&url, true);
        assert!(matches!(of(&url).get_value("stats", &[]).await, Err(AghError::Server(500, _))));
        assert_eq!(*asked.lock().unwrap(), ["status", "stats"]);
        // Nobody there: those who waited for the first don't try too, a later one does.
        let url = format!("http://{}", std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap());
        crate::data::servers::begin_setup(&url, true);
        let api = of(&url);
        let (a, b) = tokio::join!(api.status(), api.get_value("stats", &[]));
        assert_eq!((a.err(), b.err()), (Some(AghError::Unreachable), Some(AghError::Unreachable)));
        assert_eq!(api.get_value("stats", &[]).await, Err(AghError::Unreachable));
        crate::data::servers::end_setup();
    }

    #[tokio::test]
    async fn a_change_without_an_answer_is_unknown_and_goes_out_once() {
        let _alone = ALONE.lock().await;
        // (Nothing at all, and an answer that breaks off.)
        for answer in ["", "HTTP/1.1 200 OK\r\nContent-Length: 90\r\n\r\n{\"version\""] {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let (url, n) = (format!("http://{}", l.local_addr().unwrap()), Arc::new(AtomicU32::new(0)));
            let n2 = n.clone();
            std::thread::spawn(move || {
                for mut c in l.incoming().flatten() {
                    let (mut all, mut b) = (Vec::<u8>::new(), [0u8; 4096]);
                    while !all.windows(4).any(|w| w == b"\r\n\r\n") {
                        match c.read(&mut b) {
                            Ok(k @ 1..) => all.extend(&b[..k]),
                            _ => break,
                        }
                    }
                    n2.fetch_add(1, Ordering::SeqCst);
                    let _ = c.write_all(answer.as_bytes());
                }
            });
            crate::data::servers::begin_setup(&url, true);
            let api = AghClient::new(Server { url: url.clone(), allow_http: true, ..Default::default() }, Mode::Setup("example".into()));
            assert_eq!(api.post("rewrite/add", None).await, Err(AghError::NoAnswer), "{answer}");
            assert_eq!(n.load(Ordering::SeqCst), 1);
            // What only reads is simply not reached.
            assert_eq!(api.post_read("version.json", None).await, Err(AghError::Unreachable));
            assert_eq!(api.get_value("status", &[]).await, Err(AghError::Unreachable));
        }
        // Nobody there: it never went out.
        let url = format!("http://{}", std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap());
        crate::data::servers::begin_setup(&url, true);
        let api = AghClient::new(Server { url, allow_http: true, ..Default::default() }, Mode::Setup("example".into()));
        assert_eq!(api.post("rewrite/add", None).await, Err(AghError::Unreachable));
        crate::data::servers::end_setup();
    }
}
