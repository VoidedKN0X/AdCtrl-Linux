// SPDX-License-Identifier: GPL-3.0-only
//! AdGuard Home counts wrong sign-ins and blocks the address after a few (5 by default). So a saved sign-in that the server
//! refused is not sent again by itself: not by a tab, a timer, a background check or a planned pause. "Retry" (or a new start)
//! asks once more. And after a pause one request goes ahead (the status): the others follow when it was accepted.
//!
//! Kept in memory only, and no password: a number made of the sign-in with a key that is new at every start. What the checks
//! without a window need at their next start is in data/refused.rs.

use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::error::AghError;

/// The server answered this sign-in so recently that the next requests needn't wait for the first of them.
const FRESH: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Entry {
    url: String,
    username: String,
    /// Refused with this, until it is asked for again.
    refused: Option<AghError>,
    answered: Option<Instant>,
    /// How often the request that went ahead didn't reach the server, and why the last time.
    failed: (u32, Option<AghError>),
    ahead: Arc<tokio::sync::Mutex<()>>,
}

static SEEN: Mutex<Option<HashMap<u64, Entry>>> = Mutex::new(None);

/// One sign-in: this address, user name and password.
#[derive(Clone, Copy)]
pub struct SignIn(u64);

/// One request goes ahead while this lives.
pub type Ahead = tokio::sync::OwnedMutexGuard<()>;

impl SignIn {
    pub fn new(url: &str, username: &str, password: &str) -> Self {
        static KEY: OnceLock<RandomState> = OnceLock::new();
        let id = KEY.get_or_init(RandomState::new).hash_one((url, username, password));
        let s = Self(id);
        s.with(|e| (e.url, e.username) = (url.into(), username.into()));
        s
    }

    fn with<T>(self, f: impl FnOnce(&mut Entry) -> T) -> T {
        f(SEEN.lock().unwrap().get_or_insert_with(HashMap::new).entry(self.0).or_default())
    }

    /// Some: known, without asking. None: a request has to go ahead.
    fn known(self) -> Option<Result<(), AghError>> {
        self.with(|e| match &e.refused {
            Some(r) => Some(Err(r.clone())),
            None => e.answered.is_some_and(|t| t.elapsed() < FRESH).then_some(Ok(())),
        })
    }

    /// Err: nothing may be sent. Ok(None): go. Ok(Some): this request goes ahead (or sends one that does), and [Self::note]s the answer.
    pub async fn turn(self) -> Result<Option<Ahead>, AghError> {
        if let Some(k) = self.known() {
            return k.map(|()| None);
        }
        let (ahead, before) = self.with(|e| (e.ahead.clone(), e.failed.0));
        let mine = ahead.lock_owned().await;
        if let Some(k) = self.known() {
            return k.map(|()| None);
        }
        // The one that went ahead meanwhile didn't get through: nor would this one.
        match self.with(|e| e.failed.clone()) {
            (n, Some(e)) if n != before => Err(e),
            _ => Ok(Some(mine)),
        }
    }

    /// What the server said to a request. `status`: it was the status, which every sign-in may read.
    /// The error to pass on: a refused sign-in gets its own.
    pub fn note(self, said: Option<AghError>, status: bool, ahead: bool) -> Option<AghError> {
        use AghError::*;
        let said = match said {
            Some(Forbidden(d) | Server(429, d)) if status => Some(SignInRefused(d)),
            s => s,
        };
        self.with(|e| match &said {
            Some(r @ (Unauthorized | SignInRefused(_))) => e.refused = Some(r.clone()),
            // Only this path, or the address is blocked by now: the next request asks for the status first.
            Some(Forbidden(_) | Server(429, _)) => e.answered = None,
            None | Some(Server(..) | Redirect(_) | NotAdGuard) => (e.refused, e.answered) = (None, Some(Instant::now())),
            Some(r) if ahead => e.failed = (e.failed.0 + 1, Some(r.clone())),
            Some(_) => {}
        });
        said
    }
}

/// "Retry": the next request for this server goes out, also with a sign-in that was refused.
pub fn ask_again(server: &crate::data::servers::Server) {
    crate::data::refused::forget(&server.id);
    crate::data::refused::forget(&format!("{}:pause-end", server.id));
    if let Some(m) = SEEN.lock().unwrap().as_mut() {
        for e in m.values_mut().filter(|e| e.url == server.url && e.username == server.username) {
            (e.refused, e.answered) = (None, None);
        }
    }
}
