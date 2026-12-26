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
use super::AghVersion;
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

    async fn password(&self) -> Result<String, AghError> {
        match &self.mode {
            Mode::Setup(p) | Mode::PauseEnd(p) => Ok(p.clone()),
            _ => crate::data::servers::password(&self.server.id).await.map_err(|()| AghError::Keyring),
        }
    }

    async fn call(&self, method: reqwest::Method, path: &str, query: &[(&str, String)], body: Option<Value>, write: bool) -> Result<Value, AghError> {
        if write && self.read_only() {
            return Err(AghError::ReadOnly);
        }
        if matches!(self.mode, Mode::Ui) {
            crate::data::lock::wait_unlocked().await;
            if write && !crate::data::lock::confirm_change().await {
                return Err(AghError::Cancelled);
            }
        }
        let url = self.url(path)?;
        if let Some(e) = crate::data::servers::check_allowed(&url) {
            return Err(e);
        }
        let pw = self.password().await?;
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
        let text = resp.text().await.map_err(failed)?;
        match code {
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

    #[tokio::test]
    async fn a_change_without_an_answer_is_unknown_and_goes_out_once() {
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
