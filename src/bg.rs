// SPDX-License-Identifier: GPL-3.0-only
//! AdCtrl's own background work (NotifyWorker.kt, Checker.kt, TimedWorker.kt, Push.kt, LivePause.kt),
//! running while AdCtrl runs, also with the window closed (started at login with --background):
//!
//! - background checks every 15 to 120 minutes: protection off, paused too long, a server that can't
//!   be reached, filter lists that stop updating and AdGuard Home updates, as desktop notifications;
//! - push through ntfy: AdCtrl subscribes to its own ntfy topic and checks at once on every message
//!   (at most once a minute), whatever the message says;
//! - the timed jobs the user set up: a pause at a set time, and ending a client's pause;
//! - the live countdown notification while protection is paused.

use std::cell::{Cell, RefCell};
use std::time::Duration;

use adw::prelude::*;
use gtk::{gio, glib};
use serde_json::json;

use crate::api::client::{decode, Mode};
use crate::api::models::{FilteringStatus, VersionInfo};
use crate::api::{AghClient, AghError};
use crate::data::{prefs, servers, state};
use crate::i18n::{f, plural, t};
use crate::logic::attention;
use crate::logic::ops::now_ms;
use crate::rt;

thread_local! {
    static APP: RefCell<Option<adw::Application>> = const { RefCell::new(None) };
    static CHECKING: Cell<bool> = const { Cell::new(false) };
    static LAST_PUSH_CHECK: Cell<i64> = const { Cell::new(0) };
    static PUSH_TASK: RefCell<Option<(String, rt::TaskGuard)>> = const { RefCell::new(None) };
    static HOLD: RefCell<Option<gio::ApplicationHoldGuard>> = const { RefCell::new(None) };
}

/// Whether AdCtrl has to keep running (and start at login): checks on, or a timed job waiting.
pub fn wanted() -> bool {
    let p = prefs::load();
    if !p.run_in_background {
        return false;
    }
    // Handed over to NtfyCtrl, only the timed jobs need AdCtrl running.
    (p.polling && !crate::ntfyctrl::in_use()) || timed_jobs_waiting()
}

fn timed_jobs_waiting() -> bool {
    !state::scheduled().is_empty() || !state::pause_ends().is_empty()
}

/// Keeps the app running with the window closed while background work is wanted.
pub fn update_hold() {
    let want = wanted();
    APP.with(|a| {
        let Some(app) = a.borrow().clone() else { return };
        HOLD.with(|h| {
            let mut h = h.borrow_mut();
            if want && h.is_none() {
                *h = Some(app.hold());
            } else if !want {
                *h = None;
            }
        });
    });
    if !prefs::load().run_in_background {
        // "Run in the background" off: nothing starts AdCtrl, and it ends with its window.
        crate::ntfyctrl::unregister();
        prefs::set_autostart(false);
    } else if crate::ntfyctrl::in_use() {
        // NtfyCtrl listens and keeps the time (and starts AdCtrl at login for timed jobs).
        prefs::set_autostart(false);
        crate::ntfyctrl::register(&registration(&prefs::load()));
    } else {
        crate::ntfyctrl::unregister();
        prefs::set_autostart(want);
    }
    sync_push();
}

/// What NtfyCtrl does for AdCtrl: the push topic and the check interval.
fn registration(p: &prefs::Prefs) -> crate::ntfyctrl::Registration {
    let push = if p.push && p.polling { push_address().and_then(|a| crate::ntfyctrl::split_endpoint(&a)) } else { None };
    crate::ntfyctrl::Registration {
        name: "AdCtrl",
        enabled: p.polling || timed_jobs_waiting(),
        topics: push.into_iter().collect(),
        check_every_min: if p.polling { p.interval_minutes.max(15) } else { 0 },
        // At login AdCtrl checked as soon as it had started.
        first_check_after_s: 20,
        // A push checks at most once a minute.
        push_min_gap_s: 60,
        extra_checks: vec![],
        // Timed pauses and pause ends run in AdCtrl itself.
        resident: timed_jobs_waiting(),
        background_args: vec!["--background".into()],
        categories: vec![],
        settings_action: String::new(),
    }
}

/// NtfyCtrl woke AdCtrl: a push on its topic (a wake-up call, as from its own stream) or a due check.
pub fn on_wake(trigger: crate::ntfyctrl::Trigger, work: crate::ntfyctrl::Work) {
    let p = prefs::load();
    if matches!(trigger, crate::ntfyctrl::Trigger::Push { .. }) {
        if !(p.push && p.polling) {
            return;
        }
        let now = now_ms();
        if now - LAST_PUSH_CHECK.with(|c| c.get()) < 60_000 {
            return;
        }
        LAST_PUSH_CHECK.with(|c| c.set(now));
    }
    check_now_then(move || work.finish());
}

pub fn start(app: &adw::Application) {
    APP.with(|a| a.replace(Some(app.clone())));
    update_hold();
    glib::timeout_add_seconds_local(30, || {
        tick();
        glib::ControlFlow::Continue
    });
    glib::idle_add_local_once(tick);
}

fn tick() {
    timed_jobs();
    let p = prefs::load();
    if p.polling && !crate::ntfyctrl::in_use() {
        let last = state::check_states().values().map(|s| s.last_check_at).max().unwrap_or(0);
        if now_ms() - last >= p.interval_minutes as i64 * 60_000 - 15_000 {
            check_now();
        }
    }
    sync_push();
}

// ---------- Notifications ----------

fn send(key: &str, title: &str, body: &str, urgent: bool) {
    APP.with(|a| {
        if let Some(app) = a.borrow().as_ref() {
            let mut n = crate::ntfyctrl::Note::new(title);
            n.set_body(Some(body));
            n.set_icon(&gio::ThemedIcon::new("com.vknxworks.AdCtrl"));
            n.set_priority(if urgent { gio::NotificationPriority::High } else { gio::NotificationPriority::Normal });
            n.set_default_action("app.show");
            crate::ntfyctrl::send(app, Some(key), &n);
        }
    });
}

fn withdraw(key: &str) {
    APP.with(|a| {
        let app = a.borrow().clone();
        if let Some(app) = &app {
            crate::ntfyctrl::withdraw(app, key);
        }
    });
}

/// Removes every notification about a server (it was removed from the app).
pub fn withdraw_server(id: &str) {
    for k in ["protection-off", "paused-long", "filtering-off", "lists-failing", "update", "unreachable", "client-pause-stuck"] {
        withdraw(&format!("{id}:{k}"));
    }
}

/// Takes back every notification ("Forgot PIN?").
pub fn withdraw_all() {
    withdraw("live-pause");
    for s in crate::data::servers::all() {
        withdraw_server(&s.id);
    }
}

/// "30 minutes", "2 hours".
pub fn duration_label(minutes: i64) -> String {
    if minutes % 60 == 0 {
        plural(minutes / 60, "{n} hour", "{n} hours", &[])
    } else {
        plural(minutes, "{n} minute", "{n} minutes", &[])
    }
}

// ---------- Background checks ----------

struct Alert {
    key: String,
    title: String,
    text: String,
    urgent: bool,
}

struct CheckOutcome {
    post: Vec<Alert>,
    cancel: Vec<String>,
    state: state::CheckState,
}

fn title(server: &servers::Server, many: bool, text: String) -> String {
    if many { f("{server}: {text}", &[("server", &server.name), ("text", &text)]) } else { text }
}

async fn check_one(server: servers::Server, p: prefs::Prefs, prev: state::CheckState, many: bool) -> CheckOutcome {
    let api = AghClient::new(server.clone(), Mode::Background);
    let now = now_ms();
    let status = match api.status().await {
        Ok(s) => s,
        // The keyring didn't answer, or AdCtrl locked just now: this says nothing about the server.
        Err(AghError::Keyring | AghError::Cancelled) => return CheckOutcome { post: vec![], cancel: vec![], state: prev },
        Err(e) => {
            let count = prev.unreachable_count + 1;
            let key = format!("{}:unreachable", server.id);
            let mut active: Vec<String> = prev.active.iter().filter(|k| **k != key).cloned().collect();
            let mut post = vec![];
            if p.on("UNREACHABLE") && count >= 2 {
                active.push(key.clone());
                if !prev.active.contains(&key) {
                    let t = if matches!(e, AghError::Unauthorized | AghError::SignInRefused(_)) { f("Can't sign in to {server}", &[("server", &server.name)]) } else { f("Can't reach {server}", &[("server", &server.name)]) };
                    post.push(Alert { key: key.clone(), title: t, text: e.message(&server.host()), urgent: false });
                }
            }
            let cancel = if prev.active.contains(&key) && !active.contains(&key) { vec![key] } else { vec![] };
            return CheckOutcome { post, cancel, state: state::CheckState { active, unreachable_count: count, last_check_at: now, last_result: "failed".into(), ..prev } };
        }
    };
    let mut conditions: Vec<Alert> = vec![];
    let mut events: Vec<Alert> = vec![];
    let mut notified_version = prev.notified_version.clone();
    let off = !status.protection_enabled;
    let off_since = if off { if prev.off_since > 0 { prev.off_since } else { now } } else { 0 };
    let paused_until = if off && status.protection_disabled_duration > 0 { now + status.protection_disabled_duration } else { 0 };
    if off {
        let limit = p.pause_limit_minutes as i64 * 60_000;
        let until_on = paused_until == 0;
        if until_on && p.on("PROTECTION_OFF") {
            conditions.push(Alert { key: format!("{}:protection-off", server.id), title: title(&server, many, t("Protection is off").into()), text: t("Nothing is blocked until someone turns protection back on.").into(), urgent: true });
        } else if p.on("PAUSED_LONG") && (now - off_since >= limit || (!until_on && paused_until - off_since > limit)) {
            let l = duration_label(p.pause_limit_minutes as i64);
            let (tt, tx) = if until_on {
                (f("Protection has been off for longer than {limit}", &[("limit", &l)]), t("Nothing is blocked until someone turns protection back on.").to_string())
            } else {
                (f("Protection is paused for longer than {limit}", &[("limit", &l)]), f("It comes back on by itself at {time}.", &[("time", &crate::ui::fmt::clock(paused_until))]))
            };
            conditions.push(Alert { key: format!("{}:paused-long", server.id), title: title(&server, many, tt), text: tx, urgent: false });
        }
    }
    if p.on("PROTECTION_OFF") || p.on("LISTS_FAILING") {
        if let Ok(fs) = api.get::<FilteringStatus>("filtering/status", &[]).await {
            if !fs.enabled && p.on("PROTECTION_OFF") {
                conditions.push(Alert { key: format!("{}:filtering-off", server.id), title: title(&server, many, t("Filtering is off").into()), text: t("Blocklists and custom rules are switched off in AdGuard Home's settings.").into(), urgent: true });
            }
            if p.on("LISTS_FAILING") {
                let failing = attention::failing_lists(&fs, now);
                if !failing.is_empty() {
                    let names: Vec<String> = failing.iter().map(|l| if l.name.trim().is_empty() { l.url.clone() } else { l.name.clone() }).collect();
                    conditions.push(Alert {
                        key: format!("{}:lists-failing", server.id),
                        title: title(&server, many, plural(failing.len() as i64, "{n} filter list isn't updating", "{n} filter lists aren't updating", &[])),
                        text: f("{lists}. They have no rules or haven't updated for longer than expected, which usually means their downloads fail.", &[("lists", &names.join(", "))]),
                        urgent: false,
                    });
                }
            }
        }
    }
    if p.on("UPDATE") {
        if let Ok(v) = api.post_read("version.json", Some(json!({"recheck_now": false}))).await {
            if let Ok(info) = decode::<VersionInfo>(v) {
                let nv = info.new_version.clone();
                if !info.disabled && !nv.trim().is_empty() && nv != status.version && nv != prev.notified_version {
                    events.push(Alert {
                        key: format!("{}:update", server.id),
                        title: title(&server, many, f("AdGuard Home {version} is available", &[("version", &nv)])),
                        text: if info.can_autoupdate { t("Open AdCtrl to install it from Server info.").into() } else { t("This installation can't update itself (for example Docker): update it the way you installed it.").into() },
                        urgent: false,
                    });
                    notified_version = nv;
                }
            }
        }
    }
    let keys: Vec<String> = conditions.iter().map(|c| c.key.clone()).collect();
    let cancel: Vec<String> = prev.active.iter().filter(|k| !keys.contains(k)).cloned().collect();
    let mut post: Vec<Alert> = conditions.into_iter().filter(|c| !prev.active.contains(&c.key)).collect();
    post.extend(events);
    CheckOutcome { post, cancel, state: state::CheckState { active: keys, off_since, unreachable_count: 0, notified_version, last_check_at: now, last_result: "ok".into() } }
}

/// Checks every saved server now (reads only).
pub fn check_now() {
    check_now_then(|| {});
}

/// `check_now`, then `done` (also when a check was already running).
fn check_now_then(done: impl FnOnce() + 'static) {
    if CHECKING.with(|c| c.replace(true)) {
        done();
        return;
    }
    rt::spawn_local(async move {
        let p = prefs::load();
        let list = servers::all();
        let many = list.len() > 1;
        let states = state::check_states();
        for s in list {
            let prev = states.get(&s.id).cloned().unwrap_or_default();
            let id = s.id.clone();
            let out = rt::run(check_one(s, p.clone(), prev, many)).await;
            for a in &out.post {
                send(&a.key, &a.title, &a.text, a.urgent);
            }
            for k in &out.cancel {
                withdraw(k);
            }
            state::save_check_state(&id, &out.state);
        }
        CHECKING.with(|c| c.set(false));
        done();
    });
}

// ---------- Push through ntfy ----------

/// The push address (treat it like a password): the ntfy server and AdCtrl's secret topic.
pub fn push_address() -> Option<String> {
    let p = prefs::load();
    (!p.ntfy_server.trim().is_empty() && !p.ntfy_topic.is_empty()).then(|| format!("{}/{}", p.ntfy_server.trim().trim_end_matches('/'), p.ntfy_topic))
}

pub fn new_topic() -> String {
    use rand::Rng;
    let chars: Vec<char> = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789".chars().collect();
    let mut r = rand::thread_rng();
    format!("up{}", (0..14).map(|_| chars[r.gen_range(0..chars.len())]).collect::<String>())
}

#[derive(Clone, Debug, PartialEq)]
pub enum PushStatus {
    Off,
    Connecting,
    Connected,
    Failed(String),
}

thread_local! {
    static PUSH_STATUS: RefCell<PushStatus> = const { RefCell::new(PushStatus::Off) };
}

pub fn push_status() -> PushStatus {
    if crate::ntfyctrl::in_use() {
        // NtfyCtrl holds the stream: its state, in the same words.
        let p = prefs::load();
        let Some((server, topic)) = push_address().and_then(|a| crate::ntfyctrl::split_endpoint(&a)).filter(|_| p.push && p.polling) else { return PushStatus::Off };
        return match crate::ntfyctrl::stream_state(&server, &topic).as_deref() {
            Some("connected") => PushStatus::Connected,
            Some("waiting") | Some("failed") => PushStatus::Failed("unreachable".into()),
            _ => PushStatus::Connecting,
        };
    }
    PUSH_STATUS.with(|s| s.borrow().clone())
}

fn sync_push() {
    let p = prefs::load();
    let want = if p.push && p.polling && !crate::ntfyctrl::in_use() { push_address() } else { None };
    let current = PUSH_TASK.with(|t| t.borrow().as_ref().map(|(a, _)| a.clone()));
    if want == current {
        return;
    }
    PUSH_TASK.with(|t| t.replace(None));
    let Some(addr) = want else {
        PUSH_STATUS.with(|s| s.replace(PushStatus::Off));
        return;
    };
    PUSH_STATUS.with(|s| s.replace(PushStatus::Connecting));
    let (tx, rx) = async_channel::unbounded::<Result<bool, String>>();
    let url = format!("{addr}/json");
    let handle = rt::rt().spawn(async move {
        let http = reqwest::Client::builder().referer(false).connect_timeout(Duration::from_secs(15)).user_agent(concat!("AdCtrl/", env!("CARGO_PKG_VERSION"))).build();
        let Ok(http) = http else { return };
        let mut wait = 5u64;
        loop {
            match http.get(&url).send().await {
                Ok(resp) if resp.status().is_success() => {
                    let _ = tx.send(Ok(false)).await;
                    wait = 5;
                    use futures_util::StreamExt;
                    let mut stream = resp.bytes_stream();
                    let mut buf = Vec::new();
                    while let Ok(Some(chunk)) = tokio::time::timeout(Duration::from_secs(120), stream.next()).await {
                        let Ok(chunk) = chunk else { break };
                        buf.extend_from_slice(&chunk);
                        while let Some(pos) = buf.iter().position(|b| *b == b'\n') {
                            let line: Vec<u8> = buf.drain(..=pos).collect();
                            if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&line) {
                                // Only "message" events wake the check; keepalives and "open" don't.
                                if v.get("event").and_then(|e| e.as_str()) == Some("message") {
                                    let _ = tx.send(Ok(true)).await;
                                }
                            }
                        }
                    }
                }
                Ok(resp) => {
                    let _ = tx.send(Err(resp.status().to_string())).await;
                }
                Err(e) => {
                    let _ = tx.send(Err(crate::plain::error(&e))).await;
                }
            }
            tokio::time::sleep(Duration::from_secs(wait)).await;
            wait = (wait * 2).min(300);
        }
    });
    PUSH_TASK.with(|t| t.replace(Some((addr, rt::TaskGuard::from_handle(handle)))));
    rt::spawn_local(async move {
        while let Ok(m) = rx.recv().await {
            match m {
                Ok(false) => {
                    PUSH_STATUS.with(|s| s.replace(PushStatus::Connected));
                }
                Ok(true) => {
                    PUSH_STATUS.with(|s| s.replace(PushStatus::Connected));
                    let now = now_ms();
                    if now - LAST_PUSH_CHECK.with(|c| c.get()) >= 60_000 {
                        LAST_PUSH_CHECK.with(|c| c.set(now));
                        check_now();
                    }
                }
                Err(e) => {
                    PUSH_STATUS.with(|s| s.replace(PushStatus::Failed(e)));
                }
            }
        }
    });
}

// ---------- Timed jobs ----------

const MAX_ATTEMPTS: u32 = 12;

fn timed_jobs() {
    let now = now_ms();
    for (id, s) in state::scheduled() {
        let due = if s.retry_at_ms > 0 { now >= s.retry_at_ms } else { now >= s.next_at_ms - 60_000 };
        if due {
            rt::spawn_local(run_scheduled_pause(id, s));
        }
    }
    for (id, e) in state::pause_ends() {
        let due = if e.retry_at_ms > 0 { now >= e.retry_at_ms } else { now >= e.at_ms + 5_000 };
        if due {
            rt::spawn_local(run_pause_end(id, e));
        }
    }
}

fn pause_failed(id: &str, s: state::ScheduledPause, result: &str, retry: bool) {
    let left = state::remaining(s.next_at_ms, s.duration_ms, now_ms());
    if retry && left > 0 && s.attempts < MAX_ATTEMPTS {
        let attempts = s.attempts + 1;
        state::put_scheduled(id, Some(state::ScheduledPause { attempts, retry_at_ms: now_ms() + 120_000 * attempts as i64, ..s }));
        return;
    }
    if s.daily {
        state::schedule_next_day(id, &s, result);
    } else {
        // Shown on the card until changed or removed; not run again.
        state::put_scheduled(id, Some(state::ScheduledPause { last_result: result.into(), next_at_ms: i64::MAX / 4, retry_at_ms: 0, ..s }));
    }
    update_hold();
}

async fn run_scheduled_pause(id: String, s: state::ScheduledPause) {
    let Some(server) = servers::get(&id) else {
        // (Not when the list of servers couldn't be read whole: it may still be one of yours.)
        if servers::complete() {
            state::put_scheduled(&id, None);
            update_hold();
        }
        return;
    };
    let now = now_ms();
    let left = state::remaining(s.next_at_ms, s.duration_ms, now);
    if left <= 0 {
        pause_failed(&id, s, "missed", false);
        return;
    }
    let sid = id.clone();
    if rt::run(async move { servers::sealed_now(&sid).await }).await == Ok(true) {
        pause_failed(&id, s, "sealed", true);
        return;
    }
    let api = AghClient::new(server, Mode::Timed);
    let r = rt::run(async move { api.post("protection", Some(json!({"enabled": false, "duration": left}))).await }).await;
    match r {
        Ok(_) => {
            if s.daily {
                state::schedule_next_day(&id, &s, "");
            } else {
                state::put_scheduled(&id, None);
            }
            update_hold();
        }
        // (No answer: a pause until the same time can safely be asked for again.)
        Err(AghError::Unreachable | AghError::NoAnswer | AghError::Keyring) => pause_failed(&id, s, "failed", true),
        // AdCtrl locked just now, with the password sealed: nothing was sent.
        Err(AghError::Cancelled) => pause_failed(&id, s, "sealed", true),
        Err(_) => pause_failed(&id, s, "failed", false),
    }
}

/// After the client pauses of a server changed: when the first one ends, or none left.
pub fn pauses_changed(id: &str, next_end: Option<i64>) {
    match next_end {
        Some(at) => state::put_pause_end(id, Some(state::PauseEnd { at_ms: at, ..Default::default() })),
        None => {
            state::put_pause_end(id, None);
            let id = id.to_string();
            rt::rt().spawn(async move { state::clear_pause_secret(&id).await });
        }
    }
    update_hold();
}

async fn run_pause_end(id: String, e: state::PauseEnd) {
    let Some(server) = servers::get(&id) else {
        // (Not when the list of servers couldn't be read whole: it may still be one of yours.)
        if servers::complete() {
            state::put_pause_end(&id, None);
            update_hold();
        }
        return;
    };
    let sid = id.clone();
    let srv = server.clone();
    let api = rt::run(async move {
        if servers::sealed_now(&sid).await == Ok(false) {
            Some(AghClient::new(srv, Mode::Timed))
        } else {
            state::read_pause_secret(&sid).await.map(|pw| AghClient::new(srv, Mode::PauseEnd(pw)))
        }
    })
    .await;
    let r = match api {
        Some(api) => rt::run(async move { crate::logic::ops::end_client_pauses(&api).await }).await,
        None => Err(AghError::Unreachable),
    };
    match r {
        Ok(next) => {
            withdraw(&format!("{id}:client-pause-stuck"));
            pauses_changed(&id, next);
        }
        Err(err) => {
            let attempts = e.attempts + 1;
            let give_up = attempts >= MAX_ATTEMPTS || !matches!(err, AghError::Unreachable | AghError::NoAnswer | AghError::Cancelled | AghError::Incomplete);
            if give_up && !e.stuck_notified {
                send(
                    &format!("{id}:client-pause-stuck"),
                    &f("A client pause on {server} couldn't be ended", &[("server", &server.name)]),
                    t("Filtering is still off for that device. Open AdCtrl to end the pause."),
                    true,
                );
            }
            state::put_pause_end(&id, Some(state::PauseEnd { attempts, retry_at_ms: now_ms() + if give_up { 3_600_000 } else { 120_000 * attempts as i64 }, stuck_notified: e.stuck_notified || give_up, ..e }));
        }
    }
}

// ---------- Live countdown ----------

/// While protection on the active server is paused for a set time, a notification says when it's back.
pub fn live_countdown(server_name: Option<&str>, until_ms: i64) {
    let p = prefs::load();
    match server_name {
        Some(name) if p.live_countdown && until_ms > now_ms() => {
            APP.with(|a| {
                if let Some(app) = a.borrow().as_ref() {
                    let mut n = crate::ntfyctrl::Note::new(t("Protection paused"));
                    n.set_body(Some(&format!("{} · {}", f("{server} · back on when the timer ends", &[("server", &name)]), crate::ui::fmt::clock(until_ms))));
                    n.set_icon(&gio::ThemedIcon::new("com.vknxworks.AdCtrl"));
                    n.set_priority(gio::NotificationPriority::Low);
                    n.set_default_action("app.show");
                    crate::ntfyctrl::send(app, Some("live-pause"), &n);
                }
            });
        }
        _ => withdraw("live-pause"),
    }
}
