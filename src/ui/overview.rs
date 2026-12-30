// SPDX-License-Identifier: GPL-3.0-only
//! The Overview (OverviewScreen.kt, OverviewCards.kt, Protection.kt, ScheduledPause.kt, ServerInfo.kt):
//! protection first, then what needs attention, statistics, top lists and server info.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::api::models::*;
use crate::api::{AghError, AghVersion};
use crate::i18n::{f, plural, t};
use crate::logic::attention::{self, AttentionItem, Severity};
use crate::logic::ops::{self, now_ms, OverviewSnapshot, QuerySearch};
use crate::rt;
use crate::ui::widgets::*;
use crate::ui::{fit, fmt, window::Window};

#[derive(Default)]
struct State {
    snap: OverviewSnapshot,
    paused_until: i64,
    range: i64,
    loading: bool,
    error: Option<crate::api::AghError>,
    version_checked_at: i64,
    busy: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State { range: ops::RANGES[0], ..Default::default() });
}

/// The period picked on the Overview (the Clients tab counts queries in it too).
pub fn range_ms() -> i64 {
    STATE.with(|s| s.borrow().range)
}

pub fn snapshot() -> OverviewSnapshot {
    STATE.with(|s| s.borrow().snap.clone())
}

pub fn range_label(ms: i64) -> String {
    match ms / 86_400_000 {
        1 => t("24 hours").into(),
        7 => t("7 days").into(),
        30 => t("30 days").into(),
        _ => t("90 days").into(),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Protection {
    On,
    Paused(i64),
    Off,
    Unknown,
}

fn protection(now: i64) -> Protection {
    STATE.with(|s| {
        let s = s.borrow();
        match &s.snap.status {
            None => Protection::Unknown,
            Some(st) if st.protection_enabled => Protection::On,
            Some(_) if s.paused_until > now => Protection::Paused(s.paused_until - now),
            Some(_) => Protection::Off,
        }
    })
}

struct View {
    win: Window,
    banner: gtk::Box,
    content: gtk::Box,
    live: RefCell<Vec<(gtk::Label, Box<dyn Fn() -> String>)>>,
    subtitle: gtk::Label,
    /// The share last shown in the hero, so the number only counts up when it changes.
    shown_share: Cell<f64>,
    /// How many points the hero chart had, so it only draws itself in when that changes.
    shown_points: Cell<usize>,
    rendered_for: Cell<i64>,
    /// [render] and [render_banner], once no finger is on the page.
    redraw: RefCell<Option<Rc<dyn Fn()>>>,
    rebanner: RefCell<Option<Rc<dyn Fn()>>>,
}

/// Draws the page anew for something that wasn't a tap here: an answer, or the time.
fn redraw(v: &View) {
    let f = v.redraw.borrow().clone();
    if let Some(f) = f {
        f();
    }
}

pub fn view(win: &Window, header: &adw::HeaderBar, subtitle: &gtk::Label, top_space: &gtk::Box) -> gtk::Widget {
    let outer = vbox(0);
    let banner = column();
    banner.set_margin_bottom(0);
    let content = column();
    let col = vbox(0);
    // The header floats over the top of the list (home.rs).
    col.append(top_space);
    col.append(&banner);
    col.append(&content);
    let sc = scrolled(&col);
    outer.append(&sc);
    // For checking screens on a device: ADCTRL_SCROLL=<pixels> scrolls the Overview down.
    if let Some(y) = crate::hook!("ADCTRL_SCROLL").ok().and_then(|y| y.parse::<f64>().ok()) {
        let sc = sc.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(2500), move || sc.vadjustment().set_value(y));
    }
    let v = Rc::new(View { win: win.clone(), banner, content, live: RefCell::new(vec![]), subtitle: subtitle.clone(), shown_share: Cell::new(-1.0), shown_points: Cell::new(0), rendered_for: Cell::new(0), redraw: RefCell::new(None), rebanner: RefCell::new(None) });
    {
        let (a, b) = (Rc::downgrade(&v), Rc::downgrade(&v));
        v.redraw.replace(Some(gently(Rc::new(move || {
            if let Some(v) = a.upgrade() {
                render(&v);
            }
        }))));
        v.rebanner.replace(Some(gently(Rc::new(move || {
            if let Some(v) = b.upgrade() {
                render_banner(&v);
            }
        }))));
    }
    // Switching servers shows that server's last known state, then refreshes.
    let server = win.server();
    let sid = server.as_ref().map(|s| s.id.clone()).unwrap_or_default();
    let fresh = STATE.with(|s| s.borrow().snap.server_id != sid);
    if fresh {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            let range = s.range;
            *s = State { range, ..Default::default() };
            s.snap.server_id = sid.clone();
        });
        let v2 = v.clone();
        let id = sid.clone();
        rt::spawn_local(async move {
            if let Some(cached) = rt::run(async move { crate::data::cache::load(&id).await }).await {
                STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    if s.snap.updated_at == 0 && s.snap.server_id == cached.server_id {
                        s.snap = cached;
                    }
                });
                render(&v2);
            }
        });
    }
    render(&v);
    refresh(&v, false);
    {
        // The charts are drawn in the palette's colours: draw them again when it changes.
        let weak = Rc::downgrade(&v);
        crate::theme::on_change(move || {
            if let Some(v) = weak.upgrade() {
                render(&v);
            }
        });
    }
    // Android's pull to refresh: everything, and AdGuard Home's version check now.
    let rb = round_button("view-refresh-symbolic", t("Check again"));
    let v2 = v.clone();
    rb.connect_clicked(move |_| {
        v2.win.ask_again();
        refresh(&v2, true);
    });
    header.pack_end(&rb);
    {
        let v2 = v.clone();
        let w = win.clone();
        let weak = outer.downgrade();
        win.on_connection(move |c| {
            if weak.upgrade().is_none() {
                return false;
            }
            let online = c.status.is_some() && c.error.is_none();
            // A silent keyring says nothing about the server; the banner tells what the page waits for.
            let up = online || c.loading || matches!(c.error, Some(AghError::Keyring));
            v2.subtitle.set_label(&if up { w.server().map(|s| s.name).unwrap_or_default() } else { f("AdGuard Home · {state}", &[("state", &t("Offline"))]) });
            if up {
                v2.subtitle.remove_css_class("offline");
            } else {
                v2.subtitle.add_css_class("offline");
            }
            let banner = v2.rebanner.borrow().clone();
            if let Some(f) = banner {
                f();
            }
            true
        });
        let v2 = v.clone();
        win.on_back(&outer, move || {
            if STATE.with(|s| s.borrow().error.is_some() && !s.borrow().loading) {
                refresh(&v2, false);
            }
        });
    }
    // Every 30 seconds while on screen; every second for the countdown.
    {
        let v2 = v.clone();
        let weak = outer.downgrade();
        glib::timeout_add_seconds_local(30, move || {
            let Some(o) = weak.upgrade() else { return glib::ControlFlow::Break };
            if o.is_mapped() && v2.win.widget().is_active() && !crate::data::lock::is_locked() {
                refresh(&v2, false);
            }
            glib::ControlFlow::Continue
        });
    }
    {
        let v2 = v.clone();
        win.hooks().open_pause = Some(Rc::new(move || pause_sheet(&v2)));
        let v3 = v.clone();
        win.hooks().overview_refresh = Some(Rc::new(move || refresh(&v3, false)));
    }
    if crate::hook!("ADCTRL_OPEN").as_deref() == Ok("pause") {
        let v2 = v.clone();
        glib::timeout_add_local_once(std::time::Duration::from_secs(2), move || pause_sheet(&v2));
    }
    // Easter egg: opening the Overview at 04:04 in the morning (ADCTRL_EGG=404 for checking).
    if let Ok(n) = glib::DateTime::now_local() {
        if (n.hour() == 4 && n.minute() == 4) || crate::hook!("ADCTRL_EGG").as_deref() == Ok("404") {
            let w = win.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(600), move || crate::ui::egg::fire(&w, Some(t("404: ads not found")), crate::ui::egg::Kind::Note));
        }
    }
    // The protection card's egg, for checking (ADCTRL_EGG=confetti); normally 7 quick taps on its text.
    if crate::hook!("ADCTRL_EGG").as_deref() == Ok("confetti") {
        let w = win.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || crate::ui::egg::fire(&w, Some(t("Ads hate this one trick")), crate::ui::egg::Kind::Confetti));
    }
    outer.upcast()
}

fn refresh(v: &Rc<View>, force: bool) {
    let Some(api) = v.win.client() else { return };
    let (range, prev, checked) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.loading = true;
        (s.range, s.snap.version_info.clone(), s.version_checked_at)
    });
    let check_version = force || now_ms() - checked > 6 * 3_600_000 || prev.is_none();
    let v = v.clone();
    let id = api.server.id.clone();
    // The keyring gets its time to answer (or to be unlocked), but the page says what it waits for.
    let v2 = v.clone();
    glib::timeout_add_local_once(std::time::Duration::from_secs(3), move || {
        if STATE.with(|s| s.borrow().loading) && crate::data::servers::asking_keyring() {
            v2.win.report_error(&AghError::Keyring);
            redraw(&v2);
        }
    });
    rt::spawn_local(async move {
        let r = rt::run(ops::refresh_overview(api, range, force, check_version, prev)).await;
        if v.win.server().map(|s| s.id) != Some(id) {
            return;
        }
        match r {
            Ok(snap) => {
                if let Some(st) = &snap.status {
                    v.win.report_status(st);
                }
                let paused_until = match &snap.status {
                    Some(st) if !st.protection_enabled && st.protection_disabled_duration > 0 => snap.updated_at + st.protection_disabled_duration,
                    _ => 0,
                };
                let to_save = snap.clone();
                rt::rt().spawn(async move { crate::data::cache::save(&to_save).await });
                STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    if check_version {
                        s.version_checked_at = now_ms();
                    }
                    s.snap = snap;
                    s.paused_until = paused_until;
                    s.loading = false;
                    s.error = None;
                });
                let name = v.win.server().map(|s| s.name);
                crate::bg::live_countdown(name.as_deref().filter(|_| paused_until > 0), paused_until);
                clean_ended_pauses(&v.win);
            }
            Err(e) => {
                v.win.report_error(&e);
                if matches!(e, AghError::Keyring) {
                    let v = v.clone();
                    glib::timeout_add_local_once(std::time::Duration::from_secs(2), move || {
                        if v.content.is_mapped() && !STATE.with(|s| s.borrow().loading) && !crate::data::lock::is_locked() {
                            refresh(&v, false);
                        }
                    });
                }
                STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    s.loading = false;
                    s.error = Some(e);
                });
            }
        }
        redraw(&v);
    });
}

thread_local! {
    /// The countdown's one-second tick: only while protection is paused (no wake-ups otherwise).
    static TICKER: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
}

/// Starts the countdown's tick when protection is paused; it stops by itself when the pause ends or
/// the Overview goes.
fn sync_ticker(v: &Rc<View>) {
    if STATE.with(|s| s.borrow().paused_until) <= 0 || TICKER.with(|t| t.borrow().is_some()) {
        return;
    }
    let weak = Rc::downgrade(v);
    let id = glib::timeout_add_seconds_local(1, move || {
        let until = STATE.with(|s| s.borrow().paused_until);
        let Some(v) = weak.upgrade().filter(|_| until > 0) else {
            TICKER.with(|t| t.replace(None));
            return glib::ControlFlow::Break;
        };
        if now_ms() >= until {
            STATE.with(|s| s.borrow_mut().paused_until = 0);
            TICKER.with(|t| t.replace(None));
            refresh_status(&v);
            return glib::ControlFlow::Break;
        }
        for (l, f) in v.live.borrow().iter() {
            l.set_label(&f());
        }
        glib::ControlFlow::Continue
    });
    TICKER.with(|t| t.replace(Some(id)));
}

/// Status only: after changing protection, and when the countdown runs out.
fn refresh_status(v: &Rc<View>) {
    let Some(api) = v.win.client() else { return };
    let v = v.clone();
    rt::spawn_local(async move {
        if let Ok(st) = rt::run(async move { api.status().await }).await {
            v.win.report_status(&st);
            let pu = if !st.protection_enabled && st.protection_disabled_duration > 0 { now_ms() + st.protection_disabled_duration } else { 0 };
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.snap.status = Some(st);
                s.paused_until = pu;
            });
            let name = v.win.server().map(|s| s.name);
            crate::bg::live_countdown(name.as_deref().filter(|_| pu > 0), pu);
            redraw(&v);
        }
    });
}

/// Client pauses that have ended but are still in the custom rules are removed (as set up when pausing).
pub fn clean_ended_pauses(win: &Window) {
    let Some(server) = win.server() else { return };
    if server.read_only {
        return;
    }
    let rules = STATE.with(|s| s.borrow().snap.filtering.as_ref().filter(|_| s.borrow().snap.server_id == server.id).map(|f| f.user_rules.clone()));
    let Some(rules) = rules else { return };
    let now = now_ms();
    if !crate::logic::rules::find_pauses(&rules).iter().any(|e| e.until_ms <= now) {
        return;
    }
    let api = crate::api::AghClient::new(server.clone(), crate::api::client::Mode::Timed);
    rt::spawn_local(async move {
        if let Ok(next) = rt::run(async move { ops::end_client_pauses(&api).await }).await {
            crate::bg::pauses_changed(&server.id, next);
        }
    });
}

fn render_banner(v: &Rc<View>) {
    let tall = v.banner.height();
    fill_banner(v);
    scrolled_past(&v.banner, tall);
    if v.win.connection().error.is_some() || v.banner.first_child().is_none() {
        say_out_of_sight(&v.banner, &v.win);
    }
}

fn fill_banner(v: &Rc<View>) {
    clear(&v.banner);
    let c = v.win.connection();
    if let Some(e) = c.error {
        v.banner.append(&connection_banner(&v.win, &e));
        return;
    }
    let (err, updated, loading) = STATE.with(|s| (s.borrow().error.clone(), s.borrow().snap.updated_at, s.borrow().loading));
    if let Some(e) = err.filter(|_| updated > 0 || !loading) {
        let b = vbox(4);
        b.add_css_class("banner-stale");
        let reason = v.win.error_text(&e);
        b.append(&label(&if updated > 0 { f("Showing the state from {when}. {reason}", &[("when", &fmt::relative_time(updated)), ("reason", &reason)]) } else { reason }, &[]));
        let v2 = v.clone();
        let r = flat(t("Retry"), move |_| {
            v2.win.ask_again();
            refresh(&v2, false);
        });
        r.set_halign(gtk::Align::End);
        b.append(&r);
        v.banner.append(&b);
    }
}

/// The notice below as the first thing in a tab's list: it scrolls with the list, so that it doesn't take the page when there
/// is little height. It follows the connection for as long as the list is there.
pub fn notice(win: &Window) -> gtk::Box {
    let slot = vbox(0);
    slot.set_margin_start(16);
    slot.set_margin_end(16);
    let fill = {
        let (slot, win) = (slot.downgrade(), win.clone());
        move || {
            let Some(slot) = slot.upgrade() else { return };
            let tall = slot.height();
            clear(&slot);
            if let Some(e) = &win.connection().error {
                let b = connection_banner(&win, e);
                b.set_margin_bottom(8);
                slot.append(&b);
            }
            scrolled_past(&slot, tall);
            say_out_of_sight(&slot, &win);
        }
    };
    fill();
    let weak = slot.downgrade();
    let fill = crate::ui::widgets::gently(Rc::new(fill));
    win.on_connection(move |_| {
        if weak.upgrade().is_none() {
            return false;
        }
        fill();
        true
    });
    let w = win.clone();
    slot.connect_map(move |s| say_out_of_sight(s, &w));
    slot
}

/// The notice came or went above what is being read: that stays where it is.
fn scrolled_past(slot: &gtk::Box, before: i32) {
    let Some(sc) = slot.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>() else { return };
    if (before > 0) == slot.first_child().is_some() || !slot.is_mapped() || sc.vadjustment().value() < 1.0 {
        return;
    }
    // (Filled twice before it was drawn: that is one notice, not two.)
    let id = slot.as_ptr() as usize;
    if !FOLLOWED.with(|f| f.borrow_mut().insert(id)) {
        return;
    }
    let (slot, left) = (slot.downgrade(), Cell::new(20));
    sc.add_tick_callback(move |sc, _| {
        left.set(left.get() - 1);
        let done = || {
            FOLLOWED.with(|f| f.borrow_mut().remove(&id));
            glib::ControlFlow::Break
        };
        let Some(slot) = slot.upgrade().filter(|s| s.root().is_some() && left.get() > 0) else { return done() };
        let grown = slot.height() - before;
        if grown == 0 {
            return glib::ControlFlow::Continue;
        }
        let a = sc.vadjustment();
        a.set_value((a.value() + f64::from(grown)).max(0.0));
        done()
    });
}

thread_local! {
    /// The notices whose height is being waited for.
    static FOLLOWED: RefCell<std::collections::HashSet<usize>> = RefCell::default();
    /// The message below was shown since the connection went.
    static SAID: Cell<bool> = const { Cell::new(false) };
}

/// Scrolled down, the notice can't be seen: a short message says it then, once each time the connection goes.
fn say_out_of_sight(slot: &gtk::Box, win: &Window) {
    if slot.first_child().is_none() {
        // (While it is tried again there may be no error either.)
        if !win.connection().loading {
            SAID.set(false);
        }
        return;
    }
    let Some(sc) = slot.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>() else { return };
    if slot.is_mapped() && sc.vadjustment().value() >= 1.0 && !SAID.replace(true) {
        win.toast(t("Connection problem"));
    }
}

/// Shown on the tabs when the active server can't be used right now, with the one action that fixes it.
pub fn connection_banner(win: &Window, e: &crate::api::AghError) -> gtk::Box {
    use crate::api::AghError::*;
    let b = vbox(4);
    b.add_css_class("banner-error");
    let h = hbox(12);
    h.append(&gtk::Image::from_icon_name("network-offline-symbolic"));
    let col = vbox(2);
    if !matches!(e, Keyring) {
        col.append(&label(t("Connection problem"), &["heading"]));
    }
    col.append(&label(&win.error_text(e), &[]));
    h.append(&col);
    b.append(&h);
    let actions = hbox(4);
    actions.set_halign(gtk::Align::End);
    if matches!(e, PinMismatch | Unauthorized | SignInRefused(_) | PasswordDamaged | PasswordMissing | UntrustedCertificate | Redirect(_) | CleartextRefused) {
        let text = match e {
            PinMismatch | UntrustedCertificate => t("Check again"),
            Unauthorized | SignInRefused(_) | PasswordDamaged => t("Sign in again"),
            PasswordMissing => t("Enter the password"),
            _ => t("Change address or sign-in"),
        };
        let w = win.clone();
        actions.append(&flat(text, move |_| {
            if let Some(s) = w.server() {
                w.push(&crate::ui::setup::page(&w, Some(s), false));
            }
        }));
    }
    let w = win.clone();
    actions.append(&flat(t("Retry"), move |_| {
        w.ask_again();
        w.refresh_status();
    }));
    b.append(&actions);
    b
}

fn render(v: &Rc<View>) {
    sync_ticker(v);
    render_banner(v);
    clear(&v.content);
    v.live.borrow_mut().clear();
    let Some(server) = v.win.server() else { return };
    let read_only = server.read_only;
    let now = now_ms();
    let st = STATE.with(|s| {
        let s = s.borrow();
        (s.snap.clone(), s.paused_until, s.range)
    });
    let (snap, paused_until, range) = st;
    let snap_ok = snap.server_id == server.id;
    // (Not once the server answered with an error: the banner says it, with "Retry".)
    let failed = STATE.with(|s| s.borrow().error.is_some() && !s.borrow().loading);
    if !failed && (!snap_ok || (snap.status.is_none() && snap.stats.is_none())) {
        v.content.append(&spinner());
    }
    let p = protection(now);
    let status = snap.status.clone();
    let version = status.as_ref().map(|s| AghVersion::parse(&s.version));
    let interval = snap.stats_config.as_ref().map(|c| c.interval).unwrap_or(0);
    let available: Vec<i64> = if version.as_ref().map(|v| v.stats_recent()).unwrap_or(false) && interval > 0 { ops::RANGES.iter().copied().filter(|r| *r <= interval).collect() } else { vec![] };
    let whole = if interval <= 0 {
        None
    } else if interval / 86_400_000 >= 1 {
        Some(plural(interval / 86_400_000, "Last day", "Last {n} days", &[]))
    } else {
        Some(plural(interval / 3_600_000, "Last hour", "Last {n} hours", &[]))
    };
    let hero_range = if !available.is_empty() { Some(range_label(range)) } else { whole.clone() };

    if let Some(stats) = snap.stats.as_ref().filter(|_| snap_ok) {
        v.content.append(&hero(v, stats, hero_range.as_deref(), p));
    }
    v.content.append(&protection_card(v, &server.name, p, read_only));
    if !read_only && server.agh_version().protection_duration() {
        v.content.append(&scheduled_pause_group(v, &server));
    }
    if snap_ok {
        let items = attention::compute(status.as_ref(), snap.filtering.as_ref(), snap.version_info.as_ref(), snap.stats_config.as_ref(), paused_until, now);
        if !items.is_empty() {
            v.content.append(&attention_group(v, &items));
        }
    }
    if let Some(stats) = snap.stats.as_ref().filter(|_| snap_ok) {
        // Range chips.
        let items: Vec<(i64, String)> = if available.is_empty() { whole.clone().map(|w| vec![(0, w)]).unwrap_or_default() } else { available.iter().map(|r| (*r, range_label(*r))).collect() };
        let v2 = v.clone();
        let sel = if available.is_empty() { Some(0) } else { Some(range) };
        v.content.append(&chips(items, sel, move |r| {
            if r > 0 && r != range_ms() {
                STATE.with(|s| s.borrow_mut().range = r);
                refresh(&v2, false);
            }
        }));
        v.content.append(&stats_group(stats));
        v.content.append(&queries_chart(stats, snap.updated_at));
        let w = v.win.clone();
        let open = move |s: QuerySearch| {
            if let Some(f) = w.hooks().set_search.clone() {
                f(s);
            }
            if let Some(go) = w.hooks().select_tab.clone() {
                go("queries");
            }
        };
        let open = Rc::new(open);
        let o = open.clone();
        v.content.append(&top_list(t("Top queried domains"), &top_entries(&stats.top_queried_domains), |e| fmt::count(e.value as i64), Some(Box::new(move |e: &TopEntry| o(QuerySearch { text: e.key.clone(), ..Default::default() })))));
        let o = open.clone();
        v.content.append(&top_list(t("Top blocked domains"), &top_entries(&stats.top_blocked_domains), |e| fmt::count(e.value as i64), Some(Box::new(move |e: &TopEntry| o(QuerySearch { text: e.key.clone(), filter: Some(QueryFilter::Blocked), ..Default::default() })))));
        let o = open.clone();
        v.content.append(&top_list(t("Top clients"), &top_entries(&stats.top_clients), |e| fmt::count(e.value as i64), Some(Box::new(move |e: &TopEntry| o(QuerySearch { client: e.key.clone(), ..Default::default() })))));
        let times: std::collections::HashMap<String, f64> = top_entries(&stats.top_upstreams_avg_time).into_iter().map(|e| (e.key, e.value)).collect();
        v.content.append(&top_list(t("Top upstreams"), &top_entries(&stats.top_upstreams_responses), move |e| match times.get(&e.key) {
            Some(t) => format!("{} · {}", fmt::count(e.value as i64), fmt::ms(*t)),
            None => fmt::count(e.value as i64),
        }, None));
    }
    if snap_ok && snap.status.is_some() {
        v.content.append(&server_info(v, &snap, read_only));
    }
    v.rendered_for.set(now);
}

// ---------- Hero ----------

fn state_word(p: Protection) -> (&'static str, &'static str) {
    match p {
        Protection::On => (t("live"), "live"),
        Protection::Paused(_) => (t("Paused"), "warn"),
        Protection::Off => (t("Off"), "critical"),
        Protection::Unknown => (t("Waiting"), "idle"),
    }
}

fn animations_on() -> bool {
    gtk::Settings::default().map(|s| s.is_gtk_enable_animations()).unwrap_or(true)
}

/// Seconds for the looping animations.
fn clock_seconds(_w: &impl IsA<gtk::Widget>) -> f64 {
    glib::monotonic_time() as f64 / 1e6
}

thread_local! {
    /// The pulsing dots ([keep_drawing]) and the timer that redraws them.
    static PULSING: RefCell<(Vec<glib::WeakRef<gtk::DrawingArea>>, Option<glib::SourceId>)> = const { RefCell::new((Vec::new(), None)) };
    /// The window's is-active is watched (to start the dots again).
    static WATCHED: Cell<bool> = const { Cell::new(false) };
}

/// Redraws [da] 12 times a second while it is on screen (the pulsing dots): smooth enough for a slow
/// breathing glow, and every redraw also blurs the page under the floating bars again, so not on every
/// frame. All dots share one timer (one frame per tick), which stops when none is on screen.
fn keep_drawing(da: &gtk::DrawingArea) {
    if !animations_on() {
        return;
    }
    PULSING.with(|p| p.borrow_mut().0.push(da.downgrade()));
    da.connect_map(|_| start_pulsing());
    if da.is_mapped() {
        start_pulsing();
    }
}

/// How long the dots breathe each time, and how long they then rest. Every frame of the pulse makes
/// the whole window be put together again (a quarter of a processor core for as long as it runs), so
/// it is a short sign of life when the Overview appears, not something that runs all day.
const PULSE_US: i64 = 5_000_000;
const PULSE_REST_US: i64 = 300_000_000;

thread_local! {
    /// When the current (or last) burst of pulsing began (monotonic µs; 0: never).
    static PULSE_BEGAN: Cell<i64> = const { Cell::new(0) };
}

/// The dots are breathing right now (else they are drawn still).
fn pulsing_now() -> bool {
    PULSING.with(|p| p.borrow().1.is_some())
}

/// The dots breathe again now (the app came back to the front).
fn pulse_again() {
    PULSE_BEGAN.with(|b| b.set(0));
    start_pulsing();
}

fn start_pulsing() {
    if PULSING.with(|p| p.borrow().1.is_some()) {
        return;
    }
    let now = glib::monotonic_time();
    let began = PULSE_BEGAN.with(|b| b.get());
    if began != 0 && now - began < PULSE_REST_US {
        return;
    }
    PULSE_BEGAN.with(|b| b.set(now));
    let id = glib::timeout_add_local(std::time::Duration::from_millis(83), || {
        let areas: Vec<gtk::DrawingArea> = PULSING.with(|p| {
            let mut p = p.borrow_mut();
            p.0.retain(|w| w.upgrade().is_some());
            p.0.iter().filter_map(|w| w.upgrade()).filter(|a| a.is_mapped()).collect()
        });
        // In the background (another app in front, screen off): stopped until the window is active again.
        let window = areas.first().and_then(|a| a.root()).and_downcast::<gtk::Window>();
        if areas.is_empty() || window.as_ref().is_some_and(|w| !w.is_active()) {
            PULSING.with(|p| p.borrow_mut().1 = None);
            if let Some(w) = window
                && !WATCHED.with(|x| x.replace(true))
            {
                w.connect_is_active_notify(|w| {
                    if w.is_active() {
                        pulse_again();
                    }
                });
            }
            return glib::ControlFlow::Break;
        }
        PULSE_TICK.with(|t| t.set((glib::monotonic_time(), t.get().1 + 1)));
        // The burst is over: one last picture, still.
        let over = glib::monotonic_time() - PULSE_BEGAN.with(|b| b.get()) > PULSE_US;
        if over {
            PULSING.with(|p| p.borrow_mut().1 = None);
            // They breathe again when the app comes back to the front.
            if let Some(w) = window
                && !WATCHED.with(|x| x.replace(true))
            {
                w.connect_is_active_notify(|w| {
                    if w.is_active() {
                        pulse_again();
                    }
                });
            }
        }
        for a in areas {
            a.queue_draw();
        }
        if over { glib::ControlFlow::Break } else { glib::ControlFlow::Continue }
    });
    PULSING.with(|p| p.borrow_mut().1 = Some(id));
}

thread_local! {
    /// When the dots were last redrawn, and the count of those redraws.
    static PULSE_TICK: Cell<(i64, u64)> = const { Cell::new((0, 0)) };
}

/// When the pulsing dots were last redrawn (monotonic µs) and which redraw that was: the floating
/// bars use it to tell a dot's frame from a real change of the page.
pub fn last_pulse() -> (i64, u64) {
    PULSE_TICK.with(|t| t.get())
}

/// Whether a pulsing dot is under `bar` or within its blur's reach.
pub fn pulse_under(bar: &impl IsA<gtk::Widget>) -> bool {
    let bar = bar.as_ref();
    let (bw, bh) = (bar.width() as f32, bar.height() as f32);
    PULSING.with(|p| {
        p.borrow().0.iter().filter_map(|w| w.upgrade()).filter(|a| a.is_mapped()).any(|a| {
            a.compute_bounds(bar).is_some_and(|r| r.x() < bw + 120.0 && r.x() + r.width() > -120.0 && r.y() < bh + 120.0 && r.y() + r.height() > -120.0)
        })
    })
}

/// The state chip's dot: "live" with a halo that breathes while protected, otherwise a still dot in the
/// state's colour on a faint circle.
fn chip_dot(p: Protection) -> gtk::DrawingArea {
    let da = gtk::DrawingArea::builder().content_width(15).content_height(15).valign(gtk::Align::Center).build();
    let on = p == Protection::On;
    let (_, class) = state_word(p);
    da.add_css_class(class);
    da.set_draw_func(move |area, cr, w, h| {
        let pal = crate::theme::palette();
        let c = if on { pal.accent } else { crate::theme::Rgb(area.color().red(), area.color().green(), area.color().blue()) };
        let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
        let halo = if on && animations_on() && pulsing_now() {
            // 0.15 to 0.45 and back, every 1.2 s each way.
            let ph = (clock_seconds(area) / 1.2) % 2.0;
            let x = if ph < 1.0 { ph } else { 2.0 - ph };
            0.15 + 0.30 * (0.5 - 0.5 * (x * std::f64::consts::PI).cos())
        } else if on {
            0.3
        } else {
            0.2
        };
        c.source(cr, halo);
        cr.arc(cx, cy, 7.5, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
        c.source(cr, 1.0);
        cr.arc(cx, cy, 3.5, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
    });
    if on {
        keep_drawing(&da);
    }
    da
}

/// The Ctrl Tonal hero (BlockedHeroCard): the share of queries blocked by filters as one big, light
/// number that counts up, "x of y queries" under it, a small state chip, and a chart of blocked queries
/// over the period that draws itself in, from the accent into the second hue, with tick marks along the
/// bottom and a softly pulsing dot at "now".
fn hero(v: &Rc<View>, stats: &Stats, range: Option<&str>, p: Protection) -> gtk::Box {
    let b = vbox(0);
    b.add_css_class("ctrl-hero");
    let top = hbox(8);
    let title = [Some(t("Blocked by filters")), range].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let l = label(&title, &["dim-label"]);
    l.set_hexpand(true);
    top.append(&l);
    let chip = hbox(6);
    chip.add_css_class("status-chip");
    chip.append(&chip_dot(p));
    let (word, _) = state_word(p);
    chip.append(&gtk::Label::new(Some(word)));
    chip.set_valign(gtk::Align::Center);
    top.append(&chip);
    b.append(&top);
    let total = stats.num_dns_queries;
    let blocked = stats.num_blocked_filtering;
    let share = if total > 0 { blocked as f64 * 100.0 / total as f64 } else { 0.0 };
    let num = hbox(4);
    num.set_margin_top(8);
    let number = label(&fmt::decimal(share, 1), &["hero-number"]);
    number.set_wrap(false);
    num.append(&number);
    let pc = label("%", &["hero-percent"]);
    // (The margins of the page and the card, and the percent sign.)
    fit::number(&number, 72 + 4 + pc.measure(gtk::Orientation::Horizontal, -1).1);
    pc.set_valign(gtk::Align::End);
    pc.set_margin_bottom(12);
    num.append(&pc);
    b.append(&num);
    // The number counts up to its value when it first shows or changes (900 ms).
    let from = v.shown_share.replace(share);
    let from = if from < 0.0 { 0.0 } else { from };
    if (from - share).abs() > 0.05 && animations_on() {
        number.set_label(&fmt::decimal(from, 1));
        let n2 = number.clone();
        let target = adw::CallbackAnimationTarget::new(move |x| n2.set_label(&fmt::decimal(x, 1)));
        let anim = adw::TimedAnimation::builder().widget(&number).value_from(from).value_to(share).duration(900).easing(adw::Easing::EaseOutCubic).target(&target).build();
        number.connect_map(move |_| anim.play());
    }
    b.append(&label(&f("{blocked} of\n{total} queries", &[("blocked", &fmt::count(blocked)), ("total", &fmt::count(total))]).replace('\n', " "), &["dim-label"]));
    let points = stats.blocked_filtering.clone();
    if points.len() >= 2 {
        let da = gtk::DrawingArea::builder().content_height(112).hexpand(true).build();
        da.set_margin_top(14);
        // The chart draws itself in when it first shows (1.1 s); only while that runs is it cut off.
        let reveal = Rc::new(Cell::new(1.0f64));
        let fresh = v.shown_points.replace(points.len()) != points.len();
        if fresh && animations_on() {
            reveal.set(0.0);
            let (r2, d2) = (reveal.clone(), da.clone());
            let target = adw::CallbackAnimationTarget::new(move |x| {
                r2.set(x);
                d2.queue_draw();
            });
            let anim = adw::TimedAnimation::builder().widget(&da).value_from(0.0).value_to(1.0).duration(1100).easing(adw::Easing::EaseOutCubic).target(&target).build();
            let r3 = reveal.clone();
            anim.connect_done(move |_| r3.set(1.0));
            da.connect_map(move |_| anim.play());
        }
        let r = reveal.clone();
        let pts2 = points.clone();
        da.set_draw_func(move |_, cr, w, h| draw_tonal(cr, w as f64, h as f64, &pts2, r.get()));
        // "Now": the pulsing dot is a small picture of its own over the end of the chart. Drawn as
        // part of the chart it made the whole chart be painted again 12 times a second, which kept
        // half a processor core busy for as long as the Overview was open.
        let now = gtk::DrawingArea::builder().content_width(NOW_W).content_height(NOW_H).halign(gtk::Align::Start).valign(gtk::Align::Start).can_target(false).build();
        let at = Rc::new(Cell::new((0.0f64, 0.0f64)));
        {
            let (at, r) = (at.clone(), reveal.clone());
            now.set_draw_func(move |_, cr, _, _| {
                if r.get() < 1.0 {
                    return;
                }
                let (x, y) = at.get();
                let b = crate::theme::palette().second;
                if animations_on() && pulsing_now() {
                    let pulse = (glib::monotonic_time() as f64 / 1e6 / 1.6).fract();
                    b.source(cr, 0.35 * (1.0 - pulse));
                    cr.arc(x, y, 5.0 + 9.0 * pulse, 0.0, std::f64::consts::TAU);
                    let _ = cr.fill();
                }
                b.source(cr, 1.0);
                cr.arc(x, y, 5.0, 0.0, std::f64::consts::TAU);
                let _ = cr.fill();
            });
        }
        {
            // Placed where the chart's last point is, whenever the chart gets its size.
            let (now, at, points) = (now.downgrade(), at.clone(), points.clone());
            da.connect_resize(move |_, w, h| {
                let Some(now) = now.upgrade() else { return };
                let (x, y) = last_point(w as f64, h as f64, &points);
                let (left, top) = ((w - NOW_W).max(0), ((y - NOW_H as f64 / 2.0).round() as i32).clamp(0, (h - NOW_H).max(0)));
                at.set((x - left as f64, y - top as f64));
                now.set_margin_start(left);
                now.set_margin_top(top);
                now.queue_draw();
            });
        }
        keep_drawing(&now);
        let over = gtk::Overlay::new();
        over.set_child(Some(&da));
        over.add_overlay(&now);
        over.set_margin_top(14);
        da.set_margin_top(0);
        b.append(&over);
    } else {
        b.set_margin_bottom(0);
    }
    b
}

fn smooth(cr: &gtk::cairo::Context, pts: &[(f64, f64)]) {
    cr.move_to(pts[0].0, pts[0].1);
    for i in 1..pts.len() {
        let (p, q) = (pts[i - 1], pts[i]);
        let mx = (p.0 + q.0) / 2.0;
        cr.curve_to(mx, p.1, mx, q.1, q.0, q.1);
    }
}

/// The hero's chart (TonalChart): a smooth line from the accent into the second hue over a soft fill;
/// a tick for every point along the bottom (taller every sixth) and a pulsing dot on the last point.
/// The size of the "now" dot's own picture: its ring grows to 14 px around the point.
const NOW_W: i32 = 24;
const NOW_H: i32 = 30;
const TICKS: f64 = 12.0;

/// Where the chart's points are in a chart of `w` by `h`.
fn chart_points(w: f64, h: f64, values: &[f64]) -> Vec<(f64, f64)> {
    let ch = h - TICKS - 4.0;
    let max = values.iter().cloned().fold(f64::MIN, f64::max);
    let max = if max > 0.0 { max } else { 1.0 };
    let min = values.iter().cloned().fold(f64::MAX, f64::min).min(max);
    let span = if max - min > 0.0 { max - min } else { 1.0 };
    let pad = 6.0;
    let step = w / (values.len() - 1) as f64;
    values.iter().enumerate().map(|(i, v)| (i as f64 * step, pad + (ch - pad * 2.0) * (1.0 - (v - min) / span))).collect()
}

/// The centre of the "now" dot: the last point, kept 5 px inside the chart's right edge.
fn last_point(w: f64, h: f64, values: &[f64]) -> (f64, f64) {
    let last = chart_points(w, h, values).pop().unwrap_or((w, h / 2.0));
    (last.0.min(w - 5.0), last.1)
}

fn draw_tonal(cr: &gtk::cairo::Context, w: f64, h: f64, values: &[f64], shown: f64) {
    let pal = crate::theme::palette();
    let (a, b) = (pal.accent, pal.second);
    let ticks = TICKS;
    let ch = h - ticks - 4.0;
    let pts = chart_points(w, h, values);
    let _ = cr.save();
    cr.rectangle(0.0, 0.0, w * shown + 8.0, h);
    cr.clip();
    // Soft fill.
    smooth(cr, &pts);
    cr.line_to(w, ch);
    cr.line_to(0.0, ch);
    cr.close_path();
    let g = gtk::cairo::LinearGradient::new(0.0, 0.0, 0.0, ch);
    a.stop(&g, 0.0, 0.22);
    a.stop(&g, 1.0, 0.0);
    let _ = cr.set_source(&g);
    let _ = cr.fill();
    // The line, from the accent into the second hue.
    smooth(cr, &pts);
    let lg = gtk::cairo::LinearGradient::new(0.0, 0.0, w, 0.0);
    a.stop(&lg, 0.0, 1.0);
    b.stop(&lg, 1.0, 1.0);
    let _ = cr.set_source(&lg);
    cr.set_line_width(3.5);
    cr.set_line_cap(gtk::cairo::LineCap::Round);
    let _ = cr.stroke();
    let _ = cr.restore();
    // Ticks: one per point, taller every sixth.
    pal.muted.source(cr, 0.45);
    cr.set_line_width(1.5);
    cr.set_line_cap(gtk::cairo::LineCap::Round);
    let y0 = ch + 4.0;
    for (i, p) in pts.iter().enumerate() {
        let tall = i % 6 == 0 || i == pts.len() - 1;
        let x = p.0.clamp(1.0, w - 1.0);
        cr.move_to(x, y0);
        cr.line_to(x, y0 + if tall { ticks } else { ticks * 0.55 });
    }
    let _ = cr.stroke();
}

// ---------- Protection ----------

fn protection_card(v: &Rc<View>, server_name: &str, p: Protection, read_only: bool) -> gtk::Box {
    let card = vbox(14);
    card.add_css_class("protection-card");
    if p == Protection::On {
        card.add_css_class("on");
    }
    let row = hbox(14);
    if p != Protection::On {
        let (icon, class) = match p {
            Protection::Paused(_) => ("adctrl-shield-alert-symbolic", "warn"),
            Protection::Off => ("adctrl-block-symbolic", "critical"),
            _ => ("adctrl-shield-symbolic", "idle"),
        };
        let badge = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        badge.add_css_class("state-badge");
        badge.add_css_class(class);
        let img = gtk::Image::from_icon_name(icon);
        img.set_hexpand(true);
        img.set_halign(gtk::Align::Center);
        badge.append(&img);
        badge.set_valign(gtk::Align::Center);
        // The spare width goes to the text, not to the badge.
        badge.set_hexpand(false);
        row.append(&badge);
    }
    let col = vbox(2);
    col.set_hexpand(true);
    col.set_valign(gtk::Align::Center);
    let title = match p {
        Protection::On => t("Protection is on"),
        Protection::Paused(_) => t("Protection is paused"),
        Protection::Off => t("Protection is off"),
        Protection::Unknown => t("Protection"),
    };
    let tl = label(title, &["protection-title"]);
    col.append(&tl);
    // Then the banner above says what it waits for.
    let keyring = matches!(v.win.connection().error, Some(AghError::Keyring));
    let body_text = move || match protection(now_ms()) {
        Protection::Unknown if keyring => String::new(),
        Protection::On => String::new(),
        Protection::Paused(left) => f("Back on by itself in {time}", &[("time", &fmt::countdown(left))]),
        Protection::Off => t("Off until someone turns it back on. Nothing is blocked.").into(),
        Protection::Unknown => t("Waiting for the server…").into(),
    };
    let body = label(&if p == Protection::On { f("{server} is blocking ads and trackers for your network", &[("server", &server_name)]) } else { body_text() }, &["dim-label"]);
    body.set_visible(!body.label().is_empty());
    if matches!(p, Protection::Paused(_)) {
        v.live.borrow_mut().push((body.clone(), Box::new(body_text)));
    }
    col.append(&body);
    // Easter egg: tap the card's text 7 times quickly.
    {
        let taps = Rc::new(Cell::new((0u32, 0i64)));
        let g = gtk::GestureClick::new();
        let w = v.win.clone();
        g.connect_released(move |_, _, _, _| {
            let now = now_ms();
            let (n, last) = taps.get();
            let n = if now - last < 600 { n + 1 } else { 1 };
            taps.set((n, now));
            if n >= 7 {
                taps.set((0, 0));
                crate::ui::egg::fire(&w, Some(t("Ads hate this one trick")), crate::ui::egg::Kind::Confetti);
            }
        });
        col.add_controller(g);
    }
    row.append(&col);
    if !read_only && p != Protection::Unknown {
        let sw = gtk::Switch::builder().active(p == Protection::On).valign(gtk::Align::Center).build();
        let busy = STATE.with(|s| s.borrow().busy);
        sw.set_sensitive(!busy);
        let v2 = v.clone();
        let mine = Cell::new(false);
        sw.connect_state_set(move |sw, on| {
            if mine.get() {
                return glib::Propagation::Proceed;
            }
            if on {
                change_protection(&v2, None, false);
            } else {
                // Nothing changes until a duration is picked. (Putting the switch back is no wish of the
                // user: it sent "protection on" to the server, and asked for the PIN for that.)
                mine.set(true);
                sw.set_active(true);
                mine.set(false);
                pause_sheet(&v2);
            }
            glib::Propagation::Stop
        });
        row.append(&sw);
    }
    card.append(&row);
    if !read_only && matches!(p, Protection::Paused(_) | Protection::Off) {
        let actions = hbox(8);
        let v2 = v.clone();
        actions.append(&button(t("Resume now"), None, move |_| change_protection(&v2, None, false)));
        if matches!(p, Protection::Paused(_)) {
            let v3 = v.clone();
            let cp = flat(t("Change pause"), move |_| pause_sheet(&v3));
            cp.add_css_class("accent");
            actions.append(&cp);
        }
        card.append(&actions);
    }
    card
}

fn change_protection(v: &Rc<View>, pause: Option<Option<i64>>, all: bool) {
    let Some(server) = v.win.server() else { return };
    STATE.with(|s| s.borrow_mut().busy = true);
    let v = v.clone();
    rt::spawn_local(async move {
        let failed = rt::run(ops::set_protection(server, pause, all)).await;
        STATE.with(|s| s.borrow_mut().busy = false);
        if failed.len() == 1 && !all {
            let (s, e) = &failed[0];
            v.win.toast(&e.message(&s.host()));
        } else if !failed.is_empty() {
            v.win.toast(&crate::api::failed_on_some("Couldn't change protection on: {servers}", &failed));
        } else if all {
            v.win.toast(if pause.is_none() { t("Protection back on, on all servers") } else { t("Protection paused on all servers") });
        }
        refresh_status(&v);
    });
}

const PAUSES: [(Option<i64>, &str); 7] = [
    (Some(30_000), "30 seconds"),
    (Some(60_000), "1 minute"),
    (Some(300_000), "5 minutes"),
    (Some(600_000), "10 minutes"),
    (Some(3_600_000), "1 hour"),
    (Some(8 * 3_600_000), "8 hours"),
    (None, "Until I turn it back on"),
];

/// How long protection stays off; "All servers" pauses every writable server together.
fn pause_sheet(v: &Rc<View>) {
    let b = vbox(8);
    b.set_margin_start(16);
    b.set_margin_end(16);
    b.set_margin_bottom(16);
    b.append(&label(t("Nothing is blocked while protection is paused. It comes back on by itself when the time is up."), &["dim-label"]));
    let list = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
    let writable = crate::data::servers::all().iter().filter(|s| !s.read_only).count();
    let all = Rc::new(Cell::new(false));
    let dialog: Rc<RefCell<Option<adw::Dialog>>> = Rc::new(RefCell::new(None));
    for (ms, name) in PAUSES {
        let r = row(t(name), None, None);
        let img = gtk::Image::from_icon_name("alarm-symbolic");
        img.add_css_class(if ms.is_none() { "critical" } else { "accent" });
        r.add_prefix(&img);
        r.set_activatable(true);
        let (v2, all2, d2) = (v.clone(), all.clone(), dialog.clone());
        r.connect_activated(move |_| {
            let d = d2.borrow().clone();
            if let Some(d) = &d {
                d.close();
            }
            change_protection(&v2, Some(ms), all2.get());
        });
        list.append(&r);
    }
    b.append(&list);
    if writable > 1 {
        let g = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
        let a = all.clone();
        g.append(&switch_row(t("All servers"), Some(&f("Also on your other servers that aren't read-only ({count} in total)", &[("count", &writable)])), None, false, move |on| a.set(on)));
        b.append(&g);
    }
    let d = sheet(v.win.widget(), t("Pause protection"), &b);
    dialog.replace(Some(d));
}

// ---------- Pause at a set time ----------

const SCHEDULE_DURATIONS: [(i64, &str); 6] = [(300_000, "5 minutes"), (600_000, "10 minutes"), (1_800_000, "30 minutes"), (3_600_000, "1 hour"), (7_200_000, "2 hours"), (28_800_000, "8 hours")];

fn duration_name(ms: i64) -> String {
    SCHEDULE_DURATIONS.iter().find(|d| d.0 == ms).map(|d| t(d.1).to_string()).unwrap_or_else(|| f("{n} minutes", &[("n", &(ms / 60_000))]))
}

fn parse_minute(text: &str) -> Option<u32> {
    let (h, m) = text.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60 && text.trim().len() <= 5 && m.to_string().len() <= 2 && text.trim().split(':').nth(1)?.len() == 2).then_some(h * 60 + m)
}

fn scheduled_pause_group(v: &Rc<View>, server: &crate::data::servers::Server) -> adw::PreferencesGroup {
    let g = group(None, None);
    let s = crate::data::state::scheduled_for(&server.id);
    let (title, sub) = match &s {
        None => (t("Pause at a set time").to_string(), t("Protection switches off at a time you pick and back on by itself").to_string()),
        Some(s) => {
            let mut parts = vec![if s.daily { t("Every day") } else { t("Once") }.to_string()];
            match s.last_result.as_str() {
                "missed" => parts.push(t("last time it was skipped: the phone couldn't run it in time").into()),
                "sealed" => parts.push(t("last time it was skipped: AdCtrl was locked and the password sealed").into()),
                "failed" => parts.push(t("last time the server couldn't be reached or refused").into()),
                _ => {}
            }
            (f("Pauses at {time} for {duration}", &[("time", &format!("{:02}:{:02}", s.minute_of_day / 60, s.minute_of_day % 60)), ("duration", &duration_name(s.duration_ms))]), parts.join(" · "))
        }
    };
    let (v2, srv) = (v.clone(), server.clone());
    let r = nav_row(&title, Some(&sub), Some("alarm-symbolic"), move || schedule_dialog(&v2, &srv));
    if s.map(|s| !s.last_result.is_empty()).unwrap_or(false) {
        r.add_css_class("warning");
    }
    g.add(&r);
    g
}

fn schedule_dialog(v: &Rc<View>, server: &crate::data::servers::Server) {
    let s = crate::data::state::scheduled_for(&server.id);
    let b = vbox(12);
    b.append(&label(t("AdGuard Home can't do this by itself, so your phone sends the pause at that time. It needs a connection to the server then, and it may run late when the phone was asleep; the pause still ends at the planned time. AdGuard Home switches protection back on by itself."), &["dim-label"]));
    let time = gtk::Entry::builder().placeholder_text(t("Time (24-hour, like 21:00)")).text(s.as_ref().map(|s| format!("{:02}:{:02}", s.minute_of_day / 60, s.minute_of_day % 60)).unwrap_or_else(|| "21:00".into())).max_length(5).input_purpose(gtk::InputPurpose::Digits).build();
    crate::ui::hint::fits(&time);
    crate::ui::widgets::said_as(&time, t("Time (24-hour, like 21:00)"));
    b.append(&label(t("Time (24-hour, like 21:00)"), &["caption", "dim-label"]));
    b.append(&time);
    let duration = Rc::new(Cell::new(s.as_ref().map(|s| s.duration_ms).filter(|d| SCHEDULE_DURATIONS.iter().any(|x| x.0 == *d)).unwrap_or(3_600_000)));
    let d2 = duration.clone();
    b.append(&chips(SCHEDULE_DURATIONS.iter().map(|(ms, n)| (*ms, t(n).to_string())).collect(), Some(duration.get()), move |ms| d2.set(ms)));
    let daily = gtk::Switch::builder().active(s.as_ref().map(|s| s.daily).unwrap_or(false)).valign(gtk::Align::Center).build();
    let dr = hbox(8);
    let dl = label(t("Every day"), &[]);
    dl.set_hexpand(true);
    dr.append(&dl);
    dr.append(&daily);
    b.append(&dr);
    // With the app lock on and background checks off, the password is sealed while AdCtrl is locked.
    let sealing = crate::data::servers::seal_policy();
    if sealing {
        b.append(&label(t("With the app lock on, AdCtrl can only do this while background checks are on (Settings › Notifications): otherwise the password is sealed whenever AdCtrl is locked."), &["warn", "caption"]));
    }
    let d = adw::AlertDialog::new(Some(&f("Pause {server} at a set time", &[("server", &server.name)])), None);
    d.set_extra_child(Some(&b));
    d.add_response("cancel", t("Cancel"));
    if s.is_some() {
        d.add_response("remove", t("Remove"));
        d.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    }
    d.add_response("save", t("Save"));
    d.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    d.set_response_enabled("save", !sealing);
    let d2 = d.clone();
    time.connect_changed(move |e| d2.set_response_enabled("save", !sealing && parse_minute(&e.text()).is_some()));
    let (v2, id) = (v.clone(), server.id.clone());
    d.connect_response(None, move |_, r| match r {
        "remove" => {
            crate::data::state::put_scheduled(&id, None);
            crate::bg::update_hold();
            render(&v2);
        }
        "save" => {
            let Some(minute) = parse_minute(&time.text()) else { return };
            let (v3, id2, dur, dly) = (v2.clone(), id.clone(), duration.get(), daily.is_active());
            // "Confirm changes" is asked now: the pause itself is sent later with nobody there to ask.
            rt::spawn_local(async move {
                if rt::run(crate::data::lock::confirm_change()).await {
                    crate::data::state::schedule(&id2, minute, dur, dly);
                    crate::bg::update_hold();
                    render(&v3);
                }
            });
        }
        _ => {}
    });
    d.present(Some(v.win.widget()));
}

// ---------- Attention ----------

fn attention_group(v: &Rc<View>, items: &[AttentionItem]) -> adw::PreferencesGroup {
    let g = group(Some(t("Needs attention")), None);
    for item in items {
        let (icon, class) = match item.severity() {
            Severity::Critical => ("dialog-error-symbolic", "critical"),
            Severity::Warning => ("dialog-warning-symbolic", "warn"),
            Severity::Info => ("dialog-information-symbolic", "dim-label"),
        };
        let title = |now: i64| match item {
            AttentionItem::ProtectionOff => t("Protection is off").to_string(),
            AttentionItem::Paused(until) => f("Protection is paused for {time} more", &[("time", &fmt::countdown(until - now))]),
            AttentionItem::FilteringOff => t("Filtering is off").into(),
            AttentionItem::ListsNotUpdating(l) => plural(l.len() as i64, "{n} filter list isn't updating", "{n} filter lists aren't updating", &[]),
            AttentionItem::UpdateAvailable(ver, _) => f("AdGuard Home {version} is available", &[("version", ver)]),
            AttentionItem::StatsOff => t("Statistics are off").into(),
        };
        let detail: Option<String> = match item {
            AttentionItem::ProtectionOff => Some(t("It stays off until someone turns it back on.").into()),
            AttentionItem::ListsNotUpdating(l) => {
                let names: Vec<String> = l.iter().take(5).map(|x| if x.name.trim().is_empty() { x.url.clone() } else { x.name.clone() }).collect();
                Some(f("{lists}. They have no rules or haven't updated for longer than expected, which usually means their downloads fail.", &[("lists", &names.join(", "))]))
            }
            AttentionItem::UpdateAvailable(_, auto) => Some(if *auto { t("Install it from Server info below.") } else { t("This installation can't update itself (for example Docker): update it the way you installed it.") }.into()),
            AttentionItem::FilteringOff => Some(t("Blocklists and custom rules are switched off in AdGuard Home's settings.").into()),
            AttentionItem::StatsOff => Some(t("Turn them on in AdGuard Home's settings to see numbers and graphs here.").into()),
            AttentionItem::Paused(_) => None,
        };
        let r = row_tinted(&title(now_ms()), detail.as_deref(), icon, class);
        if let AttentionItem::Paused(until) = item {
            let until = *until;
            // The row's title follows the countdown.
            let l = gtk::Label::new(None);
            let rr = r.clone();
            let _ = l;
            let weak = rr.downgrade();
            glib::timeout_add_seconds_local(1, move || {
                let Some(r) = weak.upgrade() else { return glib::ControlFlow::Break };
                r.set_title(&glib::markup_escape_text(&f("Protection is paused for {time} more", &[("time", &fmt::countdown(until - now_ms()))])));
                if now_ms() >= until { glib::ControlFlow::Break } else { glib::ControlFlow::Continue }
            });
        }
        g.add(&r);
    }
    let _ = v;
    g
}

// ---------- Numbers, chart and top lists ----------

fn stats_group(stats: &Stats) -> adw::PreferencesGroup {
    let g = group(None, None);
    let rows = [
        ("system-search-symbolic", t("DNS queries"), fmt::count(stats.num_dns_queries)),
        ("power-profile-performance-symbolic", t("Average processing time"), fmt::ms(stats.avg_processing_time)),
        ("adctrl-shield-alert-symbolic", t("Malware and phishing"), fmt::count(stats.num_replaced_safebrowsing)),
        ("view-conceal-symbolic", t("Adult websites"), fmt::count(stats.num_replaced_parental)),
        ("adctrl-shield-symbolic", t("Safe search enforced"), fmt::count(stats.num_replaced_safesearch)),
    ];
    for (icon, title, value) in rows {
        let r = row(title, None, Some(icon));
        r.add_suffix(&gtk::Label::builder().label(&value).css_classes(["row-value"]).build());
        g.add(&r);
    }
    g
}

/// Queries and blocked queries over time, one point per hour or day (QueriesChart, LineChart.kt): thin
/// lines over a recessive grid, a legend with each series' latest value, and a crosshair with the values
/// at that time while you touch or drag across it.
fn queries_chart(stats: &Stats, now: i64) -> gtk::Box {
    let b = vbox(0);
    let n = stats.dns_queries.len();
    if n < 2 {
        return b;
    }
    b.append(&label(t("Queries over time"), &["section-label"]));
    let card = vbox(0);
    card.add_css_class("ctrl-card");
    card.set_margin_top(4);
    let series: Rc<Vec<Vec<f64>>> = Rc::new(vec![stats.dns_queries.clone(), stats.blocked_filtering.clone()]);
    let unit = stats.unit_seconds();
    let last_start = (now / 1000) / unit * unit;
    let first = last_start - (n as i64 - 1) * unit;
    let time_label = move |i: usize| {
        let ms = (first + i as i64 * unit) * 1000;
        if (n as i64 - 1) * unit > 86_400 { format!("{} {}", fmt::date(ms), fmt::clock(ms)) } else { fmt::clock(ms) }
    };
    let top = series.iter().flatten().cloned().fold(0.0, f64::max);
    let top = if top > 0.0 { top } else { 1.0 };
    let touch: Rc<Cell<Option<usize>>> = Rc::new(Cell::new(None));
    // Legend: the values as text, so identity isn't colour alone.
    let legend = hbox(16);
    let mut values = vec![];
    for (i, (name, class)) in [(t("Queries"), "text"), (t("Blocked"), "accent")].into_iter().enumerate() {
        let l = hbox(6);
        let bar = gtk::Box::builder().css_classes(["legend-bar", class]).valign(gtk::Align::Center).build();
        l.append(&bar);
        l.append(&label(name, &["caption", "dim-label"]));
        let v = gtk::Label::builder().label(series[i].last().map(|v| fmt::count(*v as i64)).unwrap_or_else(|| "—".into())).css_classes(["caption", "heading"]).build();
        l.append(&v);
        values.push(v);
        legend.append(&l);
    }
    card.append(&legend);
    let da = gtk::DrawingArea::builder().content_height(140).hexpand(true).build();
    da.set_margin_top(8);
    let (s2, t2) = (series.clone(), touch.clone());
    da.set_draw_func(move |_, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        let pal = crate::theme::palette();
        let colors = [pal.text, pal.accent];
        // A recessive grid: the baseline and two dashed guides.
        cr.set_line_width(1.0);
        for f in [0.0, 0.5, 1.0] {
            let y = (h - f * h).clamp(0.5, h - 0.5);
            pal.muted.source(cr, 0.25);
            cr.set_dash(if f == 0.0 { &[] } else { &[6.0, 6.0] }, 0.0);
            cr.move_to(0.0, y);
            cr.line_to(w, y);
            let _ = cr.stroke();
        }
        cr.set_dash(&[], 0.0);
        let x_of = |i: usize| w * i as f64 / (n - 1) as f64;
        let y_of = |v: f64| h - (v / top).clamp(0.0, 1.0) * h;
        for (si, vals) in s2.iter().enumerate() {
            for (i, v) in vals.iter().enumerate() {
                if i == 0 { cr.move_to(x_of(i), y_of(*v)) } else { cr.line_to(x_of(i), y_of(*v)) }
            }
            colors[si].source(cr, 1.0);
            cr.set_line_width(2.0);
            cr.set_line_cap(gtk::cairo::LineCap::Round);
            cr.set_line_join(gtk::cairo::LineJoin::Round);
            let _ = cr.stroke();
        }
        if let Some(i) = t2.get() {
            let x = x_of(i);
            pal.muted.source(cr, 1.0);
            cr.move_to(x, 0.0);
            cr.line_to(x, h);
            let _ = cr.stroke();
            for (si, vals) in s2.iter().enumerate() {
                if let Some(v) = vals.get(i) {
                    colors[si].source(cr, 1.0);
                    cr.arc(x, y_of(*v), 4.0, 0.0, std::f64::consts::TAU);
                    let _ = cr.fill();
                }
            }
        }
    });
    card.append(&da);
    let foot = hbox(8);
    foot.set_margin_top(4);
    let left = label(&time_label(0), &["caption", "dim-label"]);
    left.set_hexpand(true);
    let right = gtk::Label::builder().label(time_label(n - 1)).css_classes(["caption", "dim-label"]).build();
    foot.append(&left);
    foot.append(&right);
    card.append(&foot);
    // Touch or drag: the crosshair and that time's values; let go and it shows the latest again.
    let show = {
        let (da, touch, series, values, left, right) = (da.clone(), touch.clone(), series.clone(), values.clone(), left.clone(), right.clone());
        let time_label = time_label.clone();
        Rc::new(move |x: Option<f64>| {
            let w = da.width().max(1) as f64;
            let idx = x.map(|x| (((x / w) * (n - 1) as f64) as i64).clamp(0, n as i64 - 1) as usize);
            touch.set(idx);
            for (si, l) in values.iter().enumerate() {
                let v = match idx { Some(i) => series[si].get(i), None => series[si].last() };
                l.set_label(&v.map(|v| fmt::count(*v as i64)).unwrap_or_else(|| "—".into()));
            }
            match idx {
                Some(i) => {
                    left.set_label(&time_label(i));
                    right.set_label(&fmt::count(top as i64));
                }
                None => {
                    left.set_label(&time_label(0));
                    right.set_label(&time_label(n - 1));
                }
            }
            da.queue_draw();
        })
    };
    let drag = gtk::GestureDrag::new();
    let start = Rc::new(Cell::new(0.0));
    {
        let (show, start) = (show.clone(), start.clone());
        drag.connect_drag_begin(move |_, x, _| {
            start.set(x);
            show(Some(x));
        });
    }
    {
        let (show, start) = (show.clone(), start.clone());
        drag.connect_drag_update(move |_, dx, _| show(Some(start.get() + dx)));
    }
    {
        let show = show.clone();
        drag.connect_drag_end(move |_, _, _| show(None));
    }
    da.add_controller(drag);
    b.append(&card);
    b
}

type Pick = Box<dyn Fn(&TopEntry)>;

/// A top list: name, number and a bar relative to the first entry.
fn top_list(title: &str, entries: &[TopEntry], fmtv: impl Fn(&TopEntry) -> String, on: Option<Pick>) -> gtk::Box {
    let b = vbox(4);
    b.append(&label(title, &["section-label"]));
    let list = gtk::ListBox::builder().css_classes(["card-list"]).selection_mode(gtk::SelectionMode::None).build();
    list.set_margin_top(4);
    if entries.is_empty() {
        let l = label(t("Nothing yet in this period."), &["dim-label"]);
        l.set_margin_start(16);
        l.set_margin_end(16);
        l.set_margin_top(10);
        l.set_margin_bottom(10);
        list.append(&gtk::ListBoxRow::builder().child(&l).activatable(false).build());
    }
    let max = entries.iter().take(10).map(|e| e.value).fold(0.0, f64::max).max(1.0);
    let on = on.map(Rc::new);
    for (i, e) in entries.iter().take(10).enumerate() {
        let col = vbox(6);
        col.set_margin_start(16);
        col.set_margin_end(16);
        col.set_margin_top(8);
        col.set_margin_bottom(8);
        let line = hbox(0);
        let rank = label(&format!("{:02}", i + 1), &["data"]);
        rank.set_size_request(28, -1);
        line.append(&rank);
        let name = gtk::Label::builder().label(&e.key).ellipsize(gtk::pango::EllipsizeMode::End).xalign(0.0).hexpand(true).css_classes(["top-name"]).build();
        line.append(&name);
        let value = label(&fmtv(e), &["data"]);
        value.set_margin_start(12);
        line.append(&value);
        col.append(&line);
        let bar = gtk::ProgressBar::builder().fraction((e.value / max).clamp(0.02, 1.0)).css_classes(["rank-bar"]).build();
        if i == 0 {
            bar.add_css_class("first");
        }
        bar.set_margin_start(28);
        col.append(&bar);
        let r = gtk::ListBoxRow::builder().child(&col).activatable(on.is_some()).build();
        list.append(&r);
    }
    if let Some(on) = on {
        let entries = entries.to_vec();
        list.connect_row_activated(move |_, r| {
            if let Some(e) = entries.get(r.index() as usize) {
                on(e);
            }
        });
    }
    b.append(&list);
    b
}

/// "DNS on 192.168.0.2 (port 53)".
pub fn dns_summary(s: &ServerStatus) -> String {
    let addrs: Vec<&str> = s.dns_addresses.iter().take(3).map(|a| a.as_str()).collect();
    if addrs.is_empty() {
        f("DNS on port {port}", &[("port", &s.dns_port)])
    } else {
        f("DNS on {addresses}, port {port}", &[("addresses", &addrs.join(", ")), ("port", &s.dns_port)])
    }
}

fn server_info(v: &Rc<View>, snap: &OverviewSnapshot, read_only: bool) -> adw::PreferencesGroup {
    let g = group(Some(t("Server info")), None);
    let Some(status) = snap.status.clone() else { return g };
    let update = snap.version_info.clone().filter(|i| !i.disabled && !i.new_version.trim().is_empty() && i.new_version != status.version);
    let sub = if let Some(u) = &update {
        f("AdGuard Home {version} is available", &[("version", &u.new_version)])
    } else if snap.version_info.as_ref().map(|i| i.disabled).unwrap_or(false) {
        t("Update checks are turned off on this server").into()
    } else {
        t("Up to date").into()
    };
    g.add(&row(&f("AdGuard Home {version}", &[("version", &status.version)]), Some(&sub), Some("dialog-information-symbolic")));
    g.add(&row(t("DNS server"), Some(&dns_summary(&status)), Some("network-server-symbolic")));
    if let Some(dns) = &snap.dns_info {
        let ups = dns.upstreams();
        let text = if ups.is_empty() {
            t("None").to_string()
        } else {
            let mut l: Vec<String> = ups.iter().take(5).cloned().collect();
            if ups.len() > 5 {
                l.push(f("and {n} more", &[("n", &(ups.len() - 5))]));
            }
            l.join("\n")
        };
        g.add(&row(t("Upstream DNS servers"), Some(&text), Some("network-transmit-receive-symbolic")));
        if let Some(on) = dns.cache_enabled {
            g.add(&row(t("DNS cache"), Some(if on { t("On") } else { t("Off") }), Some("drive-harddisk-symbolic")));
        }
    }
    if status.dhcp_available || snap.dhcp.is_some() {
        g.add(&row(t("DHCP server"), Some(if snap.dhcp.as_ref().map(|d| d.enabled).unwrap_or(false) { t("On") } else { t("Off") }), Some("network-wired-symbolic")));
    }
    let busy = STATE.with(|s| s.borrow().busy);
    if !read_only {
        let v2 = v.clone();
        let r = action_row(t("Clear DNS cache"), Some(t("Forget cached answers, so new lookups go to the upstream servers")), Some("edit-clear-all-symbolic"), move || {
            let v3 = v2.clone();
            let name = v2.win.server().map(|s| s.name).unwrap_or_default();
            confirm(v2.win.widget(), t("Clear the DNS cache?"), &f("{server} forgets every cached DNS answer. Lookups may be slightly slower for a moment while the cache fills again.", &[("server", &name)]), t("Clear cache"), false, move || run_action(&v3, "cache_clear", t("DNS cache cleared")));
        });
        r.set_sensitive(!busy);
        g.add(&r);
        if let Some(u) = update.clone().filter(|u| u.can_autoupdate) {
            let v2 = v.clone();
            let r = action_row(&f("Update to {version}", &[("version", &u.new_version)]), Some(t("AdGuard Home downloads the new version and restarts")), Some("software-update-available-symbolic"), move || {
                let v3 = v2.clone();
                let name = v2.win.server().map(|s| s.name).unwrap_or_default();
                confirm(v2.win.widget(), &f("Update to {version}?", &[("version", &u.new_version)]), &f("{server} downloads the new version and restarts. DNS stops answering for a few seconds while it restarts, and AdCtrl reconnects afterwards.", &[("server", &name)]), t("Update"), false, move || run_action(&v3, "update", t("Update started. AdGuard Home restarts in a moment.")));
            });
            r.set_sensitive(!busy);
            g.add(&r);
        }
    }
    let v2 = v.clone();
    let r = action_row(t("Check for updates"), Some(t("Ask the server to look for a new AdGuard Home version now")), Some("view-refresh-symbolic"), move || {
        let Some(api) = v2.win.client() else { return };
        let range = range_ms();
        let prev = STATE.with(|s| s.borrow().snap.version_info.clone());
        let v3 = v2.clone();
        STATE.with(|s| s.borrow_mut().busy = true);
        rt::spawn_local(async move {
            let r = rt::run(ops::refresh_overview(api, range, true, true, prev)).await;
            STATE.with(|s| s.borrow_mut().busy = false);
            match r {
                Ok(snap) => {
                    let cur = snap.status.as_ref().map(|s| s.version.clone()).unwrap_or_default();
                    let msg = match &snap.version_info {
                        Some(i) if !i.new_version.trim().is_empty() && i.new_version != cur => f("AdGuard Home {version} is available", &[("version", &i.new_version)]),
                        _ => t("Up to date").into(),
                    };
                    STATE.with(|s| s.borrow_mut().snap = snap);
                    v3.win.toast(&msg);
                }
                Err(e) => v3.win.toast_error(&e),
            }
            render(&v3);
        });
    });
    r.set_sensitive(!busy);
    g.add(&r);
    g
}

fn run_action(v: &Rc<View>, path: &'static str, done: &'static str) {
    let Some(api) = v.win.client() else { return };
    STATE.with(|s| s.borrow_mut().busy = true);
    let v = v.clone();
    rt::spawn_local(async move {
        let r = rt::run(async move { api.post(path, None).await }).await;
        STATE.with(|s| s.borrow_mut().busy = false);
        match r {
            Ok(_) => v.win.toast(done),
            Err(e) => v.win.toast_error(&e),
        }
        render(&v);
    });
}
