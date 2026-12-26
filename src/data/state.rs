// SPDX-License-Identifier: GPL-3.0-only
//! What the background service keeps (not secret, plain files): the last check of each server
//! (CheckState), the pauses planned at a set time (ScheduledPause), and the client pauses to end.
//! The password copy for ending client pauses lives in the keyring (PauseSecrets).

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::guard::{self, Secret};

pub fn dir() -> PathBuf {
    gtk::glib::user_data_dir().join("adctrl")
}

fn read<T: for<'a> Deserialize<'a> + Serialize + Default>(name: &str) -> T {
    crate::intact::load(&dir().join(name))
}

fn write<T: Serialize>(name: &str, v: &T) {
    if let Ok(j) = serde_json::to_vec_pretty(v) {
        let _ = crate::intact::write(&dir().join(name), &j);
    }
}

// ---------- Background checks ----------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CheckState {
    /// Conditions that were true last time (and have been notified).
    pub active: Vec<String>,
    /// When a check first saw protection paused or off (ms); 0 while on.
    pub off_since: i64,
    pub unreachable_count: u32,
    pub notified_version: String,
    pub last_check_at: i64,
    /// "ok" or "failed".
    pub last_result: String,
}

pub fn check_states() -> HashMap<String, CheckState> {
    read("checks.json")
}

pub fn save_check_state(id: &str, s: &CheckState) {
    let mut all = check_states();
    all.insert(id.to_string(), s.clone());
    write("checks.json", &all);
}

pub fn forget_server(id: &str) {
    let mut all = check_states();
    all.remove(id);
    write("checks.json", &all);
    let mut p = scheduled();
    p.remove(id);
    write("scheduled.json", &p);
    let mut e = pause_ends();
    e.remove(id);
    write("pause_ends.json", &e);
}

// ---------- Pause at a set time ----------

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ScheduledPause {
    /// Local time of day in minutes since midnight.
    pub minute_of_day: u32,
    pub duration_ms: i64,
    pub daily: bool,
    /// The next start, ms since the epoch.
    pub next_at_ms: i64,
    /// "" (fine), "missed", "sealed", "failed".
    pub last_result: String,
    /// Retries of the current run.
    pub attempts: u32,
    /// When to try again after a failed try (ms); 0: at [next_at_ms].
    pub retry_at_ms: i64,
}

pub fn scheduled() -> HashMap<String, ScheduledPause> {
    let (mut all, state) = crate::intact::load_checked::<HashMap<String, ScheduledPause>>(&dir().join("scheduled.json"));
    if state.suspect() {
        // A pause that lost its time or length would switch the protection off at another moment.
        all.retain(|_, s| whole(s));
    }
    all
}

fn whole(s: &ScheduledPause) -> bool {
    s.duration_ms > 0 && s.next_at_ms > 0 && next_start(s.minute_of_day, s.next_at_ms - 60_000) == s.next_at_ms
}

pub fn scheduled_for(id: &str) -> Option<ScheduledPause> {
    scheduled().remove(id)
}

pub fn put_scheduled(id: &str, s: Option<ScheduledPause>) {
    let mut all = scheduled();
    match s {
        Some(s) => all.insert(id.to_string(), s),
        None => all.remove(id),
    };
    write("scheduled.json", &all);
}

/// The next moment at or after [now_ms] when the local time is [minute] (on the calendar, so it stays
/// at that local time on the days the clocks change).
pub fn next_start(minute: u32, now_ms: i64) -> i64 {
    use gtk::glib::{DateTime, TimeZone};
    let tz = TimeZone::local();
    let Ok(now) = DateTime::from_unix_local(now_ms / 1000) else { return now_ms };
    let make = |d: &DateTime| DateTime::new(&tz, d.year(), d.month(), d.day_of_month(), (minute / 60) as i32, (minute % 60) as i32, 0.0).ok().map(|x| x.to_unix() * 1000);
    if let Some(t) = make(&now).filter(|t| *t >= now_ms) {
        return t;
    }
    now.add_days(1).ok().and_then(|d| make(&d)).unwrap_or(now_ms + 86_400_000)
}

/// What's left of a planned pause when the job runs at [now] (0: over, skipped).
pub fn remaining(start: i64, duration: i64, now: i64) -> i64 {
    if now <= start {
        duration
    } else if now >= start + duration {
        0
    } else {
        start + duration - now
    }
}

pub fn schedule(id: &str, minute: u32, duration_ms: i64, daily: bool) {
    let next = next_start(minute, crate::logic::ops::now_ms());
    put_scheduled(id, Some(ScheduledPause { minute_of_day: minute, duration_ms, daily, next_at_ms: next, last_result: String::new(), attempts: 0, retry_at_ms: 0 }));
}

/// After a daily pause ran (or was missed): the same time tomorrow.
pub fn schedule_next_day(id: &str, s: &ScheduledPause, result: &str) {
    let next = next_start(s.minute_of_day, crate::logic::ops::now_ms() + 60_000);
    put_scheduled(id, Some(ScheduledPause { next_at_ms: next, last_result: result.to_string(), attempts: 0, retry_at_ms: 0, ..s.clone() }));
}

// ---------- Client pauses to end ----------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PauseEnd {
    /// When the first pause on this server ends (ms).
    pub at_ms: i64,
    pub attempts: u32,
    pub retry_at_ms: i64,
    pub stuck_notified: bool,
}

pub fn pause_ends() -> HashMap<String, PauseEnd> {
    read("pause_ends.json")
}

pub fn put_pause_end(id: &str, e: Option<PauseEnd>) {
    let mut all = pause_ends();
    match e {
        Some(e) => all.insert(id.to_string(), e),
        None => all.remove(id),
    };
    write("pause_ends.json", &all);
}

// ---------- The password copy for ending client pauses (PauseSecrets.kt) ----------

async fn ask(id: &str, what: Secret) -> Result<Option<Vec<u8>>, ()> {
    guard::keyring_of(crate::app_id(), "pause-end", Some(("server", id)), what).await
}

/// Keeps [password] for the pause-end job of [id], while a client pause is active.
pub async fn save_pause_secret(id: &str, password: &str) {
    if password.is_empty() {
        clear_pause_secret(id).await;
        return;
    }
    super::refused::forget(&format!("{id}:pause-end"));
    let _ = ask(id, Secret::Put { label: "AdCtrl: ending a client pause".into(), value: password.as_bytes().to_vec() }).await;
}

pub async fn read_pause_secret(id: &str) -> Option<String> {
    String::from_utf8(ask(id, Secret::Get).await.ok()??).ok().filter(|p| !p.is_empty())
}

pub async fn clear_pause_secret(id: &str) {
    super::refused::forget(&format!("{id}:pause-end"));
    let _ = ask(id, Secret::Delete).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_planned_pause_with_parts_missing() {
        let next = next_start(7 * 60 + 30, 1_800_000_000_000);
        let s = ScheduledPause { minute_of_day: 7 * 60 + 30, duration_ms: 60_000, daily: true, next_at_ms: next, ..Default::default() };
        assert!(whole(&s));
        assert!(!whole(&ScheduledPause { minute_of_day: 0, ..s.clone() }));
        assert!(!whole(&ScheduledPause { next_at_ms: 0, ..s.clone() }));
        assert!(!whole(&ScheduledPause { duration_ms: 0, ..s }));
    }
}
