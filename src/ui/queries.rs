// SPDX-License-Identifier: GPL-3.0-only
//! The live query log (QueriesScreen.kt, QueryDetailSheet.kt, CheckHostScreen.kt): newest first,
//! search and filters, everything about one query, and one-tap block or allow. Held in memory only.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::api::models::*;
use crate::i18n::{f, t};
use crate::logic::ops::{self, now_ms, QuerySearch};
use crate::rt;
use crate::ui::rule_dialog::{self, RuleTarget};
use crate::ui::widgets::*;
use crate::ui::{fit, fmt, window::Window};

const MAX_SHOWN: usize = 2000;

#[derive(Default)]
struct State {
    server_id: String,
    search: QuerySearch,
    items: Vec<QueryLogItem>,
    oldest: String,
    loading: bool,
    loading_more: bool,
    error: Option<crate::api::AghError>,
    names: HashMap<i64, String>,
    names_at: i64,
    updated_at: i64,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

pub fn kind_label(k: QueryKind) -> &'static str {
    match k {
        QueryKind::Blocked => t("Blocked"),
        QueryKind::BlockedService => t("Blocked service"),
        QueryKind::SafeBrowsing => t("Blocked: malware or phishing"),
        QueryKind::Parental => t("Blocked: adult website"),
        QueryKind::SafeSearch => t("Safe search enforced"),
        QueryKind::Allowed => t("Allowed by rule"),
        QueryKind::Rewritten => t("Rewritten"),
        QueryKind::Processed => t("Processed"),
        QueryKind::Error => t("Error"),
    }
}

pub fn kind_icon(k: QueryKind) -> &'static str {
    match k {
        QueryKind::Blocked => "adctrl-block-symbolic",
        QueryKind::BlockedService => "view-app-grid-symbolic",
        QueryKind::SafeBrowsing => "adctrl-shield-alert-symbolic",
        QueryKind::Parental => "view-conceal-symbolic",
        QueryKind::SafeSearch => "system-search-symbolic",
        QueryKind::Allowed => "adctrl-allow-symbolic",
        QueryKind::Rewritten => "adctrl-swap-symbolic",
        QueryKind::Processed => "object-select-symbolic",
        QueryKind::Error => "dialog-error-symbolic",
    }
}

pub fn kind_class(k: QueryKind) -> &'static str {
    if k.is_blocked() {
        "critical"
    } else if k == QueryKind::Allowed {
        "ok"
    } else if matches!(k, QueryKind::Rewritten | QueryKind::SafeSearch) {
        "tertiary"
    } else if k == QueryKind::Error {
        "warn"
    } else {
        "dim-label"
    }
}

fn filter_label(fl: QueryFilter) -> &'static str {
    match fl {
        QueryFilter::All => t("All"),
        QueryFilter::Blocked => t("Blocked"),
        QueryFilter::Allowed => t("Allowed"),
        QueryFilter::Processed => t("Processed"),
        QueryFilter::Rewritten => t("Rewritten"),
        QueryFilter::SafeBrowsing => t("Malware and phishing"),
        QueryFilter::Parental => t("Adult websites"),
    }
}

/// Which list a rule came from: 0 is the custom rules.
pub fn rule_source(r: &ResultRule, names: &HashMap<i64, String>) -> String {
    if r.filter_list_id == 0 {
        t("Custom rules").into()
    } else if let Some(n) = names.get(&r.filter_list_id) {
        n.clone()
    } else if r.filter_list_id < 0 {
        t("Built-in rules").into()
    } else {
        f("List {id}", &[("id", &r.filter_list_id)])
    }
}

fn short_upstream(u: &str) -> String {
    u.split_once("://").map(|x| x.1).unwrap_or(u).trim_end_matches('/').to_string()
}

struct View {
    win: Window,
    entry: gtk::SearchEntry,
    chips: gtk::Box,
    list: gtk::ListBox,
    scroller: gtk::ScrolledWindow,
    end: gtk::Box,
    live_btn: gtk::Button,
    held: Cell<bool>,
    typing: Cell<u32>,
    /// [render_all] and [render_status], once no finger is on the page.
    redraw: RefCell<Option<Rc<dyn Fn()>>>,
    restatus: RefCell<Option<Rc<dyn Fn()>>>,
}

/// Runs one of the two for something that wasn't a tap here.
fn soon(f: &RefCell<Option<Rc<dyn Fn()>>>) {
    let f = f.borrow().clone();
    if let Some(f) = f {
        f();
    }
}

pub fn view(win: &Window, header: &adw::HeaderBar) -> gtk::Widget {
    let live = crate::data::prefs::load().queries_live;
    let live_btn = round_button(if live { "media-playback-pause-symbolic" } else { "media-playback-start-symbolic" }, if live { t("Pause live updates") } else { t("Resume live updates") });
    if live {
        // In the accent while the log updates by itself.
        live_btn.add_css_class("on");
    }
    let check = round_button("adctrl-check-host-symbolic", t("Check host"));
    header.pack_end(&live_btn);
    header.pack_end(&check);
    let outer = vbox(4);
    let entry = gtk::SearchEntry::builder().placeholder_text(t("Domains or clients")).build();
    crate::ui::hint::fits(&entry);
    crate::ui::widgets::said_as(&entry, t("Domains or clients"));
    entry.set_margin_start(16);
    entry.set_margin_end(16);
    entry.set_margin_top(4);
    outer.append(&entry);
    let chips_box = hbox(8);
    chips_box.set_margin_start(16);
    chips_box.set_margin_end(16);
    outer.append(&chips_box);
    // (The header too: with suggested words above the keyboard it would push the field itself out of sight.)
    crate::ui::room::only_with(win.widget(), header);
    crate::ui::room::only_with(win.widget(), &chips_box);
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["flat-list"]).build();
    let end = vbox(0);
    let col = column();
    // The log runs edge to edge, its rows 16 in (QueryRow).
    col.set_margin_start(0);
    col.set_margin_end(0);
    col.append(&crate::ui::overview::notice(win));
    col.append(&list);
    col.append(&end);
    let scroller = scrolled(&col);
    let ov = vbox(0);
    ov.append(&scroller);
    ov.set_vexpand(true);
    outer.append(&ov);
    let v = Rc::new(View { win: win.clone(), entry, chips: chips_box, list, scroller, end, live_btn, held: Cell::new(false), typing: Cell::new(0), redraw: RefCell::new(None), restatus: RefCell::new(None) });
    {
        let (a, b) = (Rc::downgrade(&v), Rc::downgrade(&v));
        v.redraw.replace(Some(gently(Rc::new(move || {
            if let Some(v) = a.upgrade() {
                render_all(&v);
            }
        }))));
        v.restatus.replace(Some(gently(Rc::new(move || {
            if let Some(v) = b.upgrade() {
                render_status(&v);
            }
        }))));
    }
    {
        let w = win.clone();
        check.connect_clicked(move |_| w.push(&check_host_page(&w, String::new(), String::new())));
    }
    {
        let v2 = v.clone();
        v.live_btn.connect_clicked(move |b| {
            let p = crate::data::prefs::update(|p| p.queries_live = !p.queries_live);
            b.set_icon_name(if p.queries_live { "media-playback-pause-symbolic" } else { "media-playback-start-symbolic" });
            b.set_tooltip_text(Some(if p.queries_live { t("Pause live updates") } else { t("Resume live updates") }));
            if p.queries_live {
                b.add_css_class("on");
            } else {
                b.remove_css_class("on");
            }
            if p.queries_live {
                poll(&v2);
            }
        });
    }
    // Typing filters the log after a short pause.
    {
        let v2 = v.clone();
        v.entry.connect_search_changed(move |e| {
            let n = v2.typing.get() + 1;
            v2.typing.set(n);
            let (v3, text) = (v2.clone(), e.text().to_string());
            glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || {
                if v3.typing.get() == n {
                    let mut s = STATE.with(|s| s.borrow().search.clone());
                    if s.text != text {
                        s.text = text;
                        set_search(&v3, s);
                    }
                }
            });
        });
    }
    // Infinite scroll; live updates are held while scrolled a page or more down.
    {
        let v2 = v.clone();
        v.scroller.connect_edge_reached(move |_, pos| {
            if pos == gtk::PositionType::Bottom {
                load_more(&v2);
            }
        });
        let v3 = v.clone();
        v.scroller.vadjustment().connect_value_changed(move |a| {
            if a.value() > 50.0 * 70.0 {
                v3.held.set(true);
            } else if a.value() < 1.0 && v3.held.replace(false) {
                poll(&v3);
            }
        });
    }
    {
        let w = win.clone();
        let v2 = v.clone();
        v.list.connect_row_activated(move |_, r| {
            let item = STATE.with(|s| s.borrow().items.get(r.index() as usize).cloned());
            if let Some(i) = item {
                detail(&w, &v2, i);
            }
        });
    }
    {
        let v2 = v.clone();
        win.hooks().set_search = Some(Rc::new(move |s: QuerySearch| {
            v2.entry.set_text(&s.text);
            set_search(&v2, s);
        }));
        let v3 = v.clone();
        win.hooks().focus_search = Some(Rc::new(move || {
            v3.entry.grab_focus();
        }));
    }
    let sid = win.server().map(|s| s.id).unwrap_or_default();
    if STATE.with(|s| s.borrow().server_id != sid) {
        STATE.with(|s| *s.borrow_mut() = State { server_id: sid, ..Default::default() });
    }
    v.entry.set_text(&STATE.with(|s| s.borrow().search.text.clone()));
    render_chips(&v);
    render_all(&v);
    {
        let v2 = v.clone();
        let weak = outer.downgrade();
        let first = Rc::new(Cell::new(true));
        glib::timeout_add_seconds_local(5, move || {
            let Some(o) = weak.upgrade() else { return glib::ControlFlow::Break };
            if o.is_mapped() && !crate::data::lock::is_locked() {
                if STATE.with(|s| s.borrow().updated_at == 0) || first.replace(false) && STATE.with(|s| s.borrow().items.is_empty()) {
                    reload(&v2);
                } else if crate::data::prefs::load().queries_live && !v2.held.get() && v2.win.widget().is_active() {
                    poll(&v2);
                }
            }
            glib::ControlFlow::Continue
        });
        let v3 = v.clone();
        win.on_back(&outer, move || {
            if STATE.with(|s| s.borrow().error.is_some() && !s.borrow().loading) {
                reload(&v3);
            } else {
                soon(&v3.restatus);
            }
        });
        let v3 = v.clone();
        outer.connect_map(move |_| {
            if STATE.with(|s| s.borrow().updated_at == 0) {
                reload(&v3);
            }
        });
    }
    outer.upcast()
}

fn set_search(v: &Rc<View>, s: QuerySearch) {
    let same = STATE.with(|st| st.borrow().search == s && st.borrow().updated_at > 0);
    if same {
        return;
    }
    STATE.with(|st| {
        let mut st = st.borrow_mut();
        st.search = s;
        st.items.clear();
        st.oldest.clear();
        st.updated_at = 0;
    });
    v.held.set(false);
    render_chips(v);
    render_all(v);
    reload(v);
}

fn render_chips(v: &Rc<View>) {
    clear(&v.chips);
    let s = STATE.with(|s| s.borrow().search.clone());
    let row = hbox(8);
    if !s.client.trim().is_empty() {
        let v2 = v.clone();
        let c = gtk::Button::builder().css_classes(["chip", "suggested-action"]).child(&adw::ButtonContent::builder().label(f("Client: {client}", &[("client", &s.client)])).icon_name("window-close-symbolic").build()).build();
        c.connect_clicked(move |_| {
            let mut s = STATE.with(|s| s.borrow().search.clone());
            s.client.clear();
            set_search(&v2, s);
        });
        row.append(&c);
        let w = v.win.clone();
        let client = s.client.clone();
        let o = gtk::Button::builder().label(t("Open client")).css_classes(["chip"]).build();
        o.connect_clicked(move |_| w.push(&crate::ui::clients::client_page(&w, client.clone(), false)));
        row.append(&o);
        v.entry.set_placeholder_text(Some(t("This client's domains")));
    } else {
        v.entry.set_placeholder_text(Some(t("Domains or clients")));
    }
    let v2 = v.clone();
    let ch = chip_row(QueryFilter::ALL.iter().map(|q| (*q, filter_label(*q).to_string())).collect(), Some(s.filter()), move |q| {
        let mut s = STATE.with(|s| s.borrow().search.clone());
        if s.filter() != q {
            s.filter = Some(q);
            set_search(&v2, s);
        }
    });
    let all = hbox(8);
    all.append(&row);
    all.append(&ch);
    let sc = gtk::ScrolledWindow::builder().child(&all).vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::External).propagate_natural_height(true).hexpand(true).build();
    v.chips.append(&sc);
}

fn query_row(i: &QueryLogItem, names: &HashMap<i64, String>) -> gtk::ListBoxRow {
    let k = i.kind();
    let h = hbox(10);
    h.set_margin_start(16);
    h.set_margin_end(16);
    h.set_margin_top(8);
    h.set_margin_bottom(8);
    let col = vbox(2);
    col.set_hexpand(true);
    let time = label(&fmt::query_time(&i.time), &["data"]);
    let domain = gtk::Label::builder().label(i.domain()).ellipsize(gtk::pango::EllipsizeMode::End).xalign(0.0).hexpand(true).css_classes(["heading"]).build();
    // (With large text the date left the domain two letters: it gets a line of its own, the date goes below it.)
    let large = large_text();
    let top = if large { vbox(2) } else { hbox(10) };
    top.append(if large { &domain } else { &time });
    top.append(if large { &time } else { &domain });
    col.append(&top);
    let mut what = kind_label(k).to_string();
    if k == QueryKind::BlockedService && !i.service_name.is_empty() {
        what.push_str(&format!(" · {}", i.service_name));
    }
    if let Some(r) = i.rules.first().filter(|_| k.is_blocked() || k == QueryKind::Allowed) {
        what.push_str(&format!(" · {}", rule_source(r, names)));
    }
    if i.cached {
        what.push_str(&format!(" · {}", t("from cache")));
    }
    // (Large text: whole, on more lines.)
    let more = |l: gtk::Label| {
        if large {
            l.set_wrap(true);
            l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            l.set_lines(3);
        }
        l
    };
    col.append(&more(gtk::Label::builder().label(&what).ellipsize(gtk::pango::EllipsizeMode::End).xalign(0.0).css_classes(["status", kind_class(k)]).build()));
    let meta: Vec<String> = [
        Some(i.question.qtype.clone()).filter(|s| !s.is_empty()),
        Some(i.client_label()).filter(|s| !s.is_empty()),
        i.elapsed().map(|e| fmt::ms(e / 1000.0)),
        Some(i.upstream.clone()).filter(|s| !s.is_empty()).map(|u| short_upstream(&u)),
    ]
    .into_iter()
    .flatten()
    .collect();
    col.append(&more(gtk::Label::builder().label(meta.join(" · ")).ellipsize(gtk::pango::EllipsizeMode::End).xalign(0.0).css_classes(["data"]).build()));
    h.append(&col);
    let img = gtk::Image::from_icon_name(kind_icon(k));
    img.add_css_class(kind_class(k));
    img.set_valign(gtk::Align::Start);
    h.append(&img);
    gtk::ListBoxRow::builder().child(&h).activatable(true).build()
}

fn render_all(v: &Rc<View>) {
    super::widgets::let_go(&v.list);
    while let Some(c) = v.list.first_child() {
        v.list.remove(&c);
        crate::ui::release::removed(&c);
    }
    let (items, names) = STATE.with(|s| (s.borrow().items.clone(), s.borrow().names.clone()));
    for i in &items {
        v.list.append(&query_row(i, &names));
    }
    render_status(v);
}

fn render_status(v: &Rc<View>) {
    clear(&v.end);
    let st = STATE.with(|s| {
        let s = s.borrow();
        (s.items.is_empty(), s.loading, s.error.clone(), s.updated_at, s.search.is_empty(), s.loading_more, s.oldest.is_empty())
    });
    let (empty, loading, error, updated, search_empty, more, end) = st;
    v.list.set_visible(!empty);
    if empty && loading {
        v.end.append(&spinner());
    } else if empty && error.is_some() {
        v.end.append(&empty_page("adctrl-queries-symbolic", t("Couldn't load the query log"), &v.win.error_text(error.as_ref().unwrap())));
    } else if empty && updated > 0 {
        v.end.append(&empty_page("adctrl-queries-symbolic", t("No queries"), if search_empty { t("Nothing in the query log yet. Queries appear here as devices on your network look up names.") } else { t("No queries match. Try another filter or search.") }));
    } else if more {
        v.end.append(&spinner());
    } else if end && !empty {
        let l = label(t("That's everything AdGuard Home keeps in its query log."), &["dim-label", "caption"]);
        l.set_margin_top(12);
        l.set_margin_start(16);
        l.set_margin_end(16);
        v.end.append(&l);
    }
}

fn empty_page(icon: &str, title: &str, body: &str) -> adw::StatusPage {
    empty(icon, title, body)
}

async fn names_if_needed(api: crate::api::AghClient) -> Option<HashMap<i64, String>> {
    let stale = STATE.with(|s| now_ms() - s.borrow().names_at > 300_000 || s.borrow().names.is_empty());
    if !stale {
        return None;
    }
    Some(rt::run(ops::list_names(api)).await)
}

fn reload(v: &Rc<View>) {
    let Some(api) = v.win.client() else { return };
    if STATE.with(|s| s.borrow().loading) {
        return;
    }
    STATE.with(|s| s.borrow_mut().loading = true);
    soon(&v.restatus);
    let search = STATE.with(|s| s.borrow().search.clone());
    let v = v.clone();
    rt::spawn_local(async move {
        if let Some(n) = names_if_needed(api.clone()).await {
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.names = n;
                s.names_at = now_ms();
            });
        }
        let s2 = search.clone();
        let r = rt::run(ops::fetch_queries(api, s2, None)).await;
        if STATE.with(|s| s.borrow().search != search) {
            // The search changed meanwhile: load for the new one.
            STATE.with(|s| s.borrow_mut().loading = false);
            reload(&v);
            return;
        }
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.loading = false;
            match r {
                Ok(page) => {
                    let mut seen = std::collections::HashSet::new();
                    let full = page.data.len() >= ops::PAGE;
                    s.items = page.data.into_iter().filter(|i| seen.insert(i.key())).collect();
                    s.oldest = if full { page.oldest } else { String::new() };
                    s.error = None;
                    s.updated_at = now_ms();
                }
                Err(e) => {
                    v.win.report_error(&e);
                    s.error = Some(e);
                }
            }
        });
        soon(&v.redraw);
        // For checking screens on a device: ADCTRL_OPEN=detail|rule opens the first query.
        if let Ok(o) = crate::hook!("ADCTRL_OPEN") {
            let first = STATE.with(|s| s.borrow().items.first().cloned());
            if let Some(i) = first {
                // SAFETY of intent: only once.
                crate::unhook!("ADCTRL_OPEN");
                let delay = crate::hook!("ADCTRL_DELAY").ok().and_then(|d| d.parse().ok()).unwrap_or(0);
                let v3 = v.clone();
                glib::timeout_add_seconds_local_once(delay, move || {
                    if o == "detail" {
                        detail(&v3.win.clone(), &v3, i);
                    } else if o == "rule" {
                        let v2 = v3.clone();
                        rule_dialog::open(&v3.win, RuleTarget { block: !i.kind().is_blocked(), host: i.ascii_domain(), client: i.rule_client(), client_label: Some(i.client_label()), only_client: true, qtype: Some(i.question.qtype.clone()), logged_blocked: Some(i.kind().is_blocked()), domain: i.domain() }, move || reload(&v2));
                    }
                });
            }
        }
    });
}

/// Live update: new queries go on top; past 2,000 rows the oldest are let go.
fn poll(v: &Rc<View>) {
    let Some(api) = v.win.client() else { return };
    if STATE.with(|s| s.borrow().loading || s.borrow().updated_at == 0) {
        return;
    }
    let search = STATE.with(|s| s.borrow().search.clone());
    let v = v.clone();
    rt::spawn_local(async move {
        let s2 = search.clone();
        let r = rt::run(ops::fetch_queries(api, s2, None)).await;
        if STATE.with(|s| s.borrow().search != search) {
            return;
        }
        let Ok(page) = r else { return };
        v.win.check_again();
        let (fresh, gap) = STATE.with(|s| {
            let mut s = s.borrow_mut();
            let known: std::collections::HashSet<String> = s.items.iter().map(|i| i.key()).collect();
            let fresh: Vec<QueryLogItem> = page.data.iter().take_while(|i| !known.contains(&i.key())).cloned().collect();
            let gap = fresh.len() >= ops::PAGE;
            if gap {
                s.items = page.data.clone();
                s.oldest = page.oldest.clone();
            } else if !fresh.is_empty() {
                let mut merged = fresh.clone();
                merged.extend(s.items.drain(..));
                if merged.len() > MAX_SHOWN {
                    let edge = merged[MAX_SHOWN - 1].time.clone();
                    let mut end = MAX_SHOWN;
                    while end < merged.len() && merged[end].time == edge {
                        end += 1;
                    }
                    if end < merged.len() && !edge.is_empty() {
                        merged.truncate(end);
                        s.oldest = edge;
                    }
                }
                s.items = merged;
            }
            s.updated_at = now_ms();
            s.error = None;
            (fresh, gap)
        });
        if gap {
            soon(&v.redraw);
        } else if !fresh.is_empty() {
            let names = STATE.with(|s| s.borrow().names.clone());
            for (i, item) in fresh.iter().enumerate() {
                v.list.insert(&query_row(item, &names), i as i32);
            }
            let count = STATE.with(|s| s.borrow().items.len()) as i32;
            while let Some(r) = v.list.row_at_index(count) {
                v.list.remove(&r);
            }
            soon(&v.restatus);
        }
    });
}

fn load_more(v: &Rc<View>) {
    let Some(api) = v.win.client() else { return };
    let (busy, older, search) = STATE.with(|s| {
        let s = s.borrow();
        (s.loading || s.loading_more || s.oldest.is_empty(), s.oldest.clone(), s.search.clone())
    });
    if busy {
        return;
    }
    STATE.with(|s| s.borrow_mut().loading_more = true);
    render_status(v);
    let v = v.clone();
    rt::spawn_local(async move {
        let s2 = search.clone();
        let r = rt::run(ops::fetch_queries(api, s2, Some(older))).await;
        let added = STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.loading_more = false;
            if s.search != search {
                return vec![];
            }
            match r {
                Ok(page) => {
                    let known: std::collections::HashSet<String> = s.items.iter().map(|i| i.key()).collect();
                    let full = page.data.len() >= ops::PAGE;
                    let new: Vec<QueryLogItem> = page.data.into_iter().filter(|i| !known.contains(&i.key())).collect();
                    s.items.extend(new.clone());
                    s.oldest = if full { page.oldest } else { String::new() };
                    new
                }
                Err(e) => {
                    s.error = Some(e);
                    vec![]
                }
            }
        });
        let names = STATE.with(|s| s.borrow().names.clone());
        for i in &added {
            v.list.append(&query_row(i, &names));
        }
        render_status(&v);
    });
}

fn protocol_label(p: &str) -> &'static str {
    match p.to_lowercase().as_str() {
        "dot" => t("DNS-over-TLS"),
        "doh" => t("DNS-over-HTTPS"),
        "doq" => t("DNS-over-QUIC"),
        "dnscrypt" => t("DNSCrypt"),
        _ => t("Plain DNS"),
    }
}

fn line(b: &gtk::Box, name: &str, value: &str) {
    // (In large text the value goes below its name: beside it there is room for a few letters only.)
    let large = crate::ui::widgets::large_text();
    let h = if large { vbox(0) } else { hbox(8) };
    let n = label(name, &["dim-label"]);
    if !large {
        n.set_width_chars(14);
        n.set_max_width_chars(14);
    }
    h.append(&n);
    let v = label(value, &[]);
    v.set_hexpand(true);
    no_hyphens(&v);
    v.set_selectable(true);
    h.append(&v);
    b.append(&h);
}

fn section(b: &gtk::Box, title: &str) {
    let l = label(title, &["heading", "accent"]);
    l.set_margin_top(14);
    b.append(&l);
}

fn answer_line(b: &gtk::Box, a: &DnsAnswer) {
    let h = hbox(8);
    let tl = label(&a.rtype, &["dim-label"]);
    tl.set_width_chars(6);
    h.append(&tl);
    let v = label(&a.value, &["mono"]);
    v.set_hexpand(true);
    no_hyphens(&v);
    v.set_selectable(true);
    h.append(&v);
    if a.ttl > 0 {
        h.append(&label(&f("TTL {ttl}", &[("ttl", &a.ttl)]), &["caption", "dim-label"]));
    }
    b.append(&h);
}

/// Everything about one query, with Block and Allow (for everyone or this client), its client's queries and Check host.
fn detail(win: &Window, v: &Rc<View>, item: QueryLogItem) {
    let k = item.kind();
    let names = STATE.with(|s| s.borrow().names.clone());
    let b = vbox(4);
    b.set_margin_start(16);
    b.set_margin_end(16);
    b.set_margin_bottom(20);
    let top = hbox(8);
    let img = gtk::Image::from_icon_name(kind_icon(k));
    img.add_css_class(kind_class(k));
    top.append(&img);
    let kl = label(kind_label(k), &["heading", kind_class(k)]);
    kl.set_hexpand(true);
    top.append(&kl);
    top.append(&label(&fmt::query_time(&item.time), &["caption", "dim-label"]));
    b.append(&top);
    let dl = label(&item.domain(), &["title-3"]);
    no_hyphens(&dl);
    b.append(&dl);
    if item.domain() != item.ascii_domain() && !item.ascii_domain().is_empty() {
        b.append(&label(&item.ascii_domain(), &["caption", "dim-label"]));
    }
    let dialog: Rc<RefCell<Option<adw::Dialog>>> = Rc::new(RefCell::new(None));
    let close = {
        let d = dialog.clone();
        move || {
            let d = d.borrow().clone();
            if let Some(d) = &d {
                d.close();
            }
        }
    };
    if !win.read_only() {
        let fl = flow();
        fl.set_margin_top(10);
        let block_first = !k.is_blocked();
        let has_client = item.rule_client().is_some();
        let mut buttons = vec![(block_first, false), (!block_first, false)];
        if has_client {
            buttons.push((block_first, true));
            buttons.push((!block_first, true));
        }
        for (block, only_client) in buttons {
            let text = match (block, only_client) {
                (true, false) => t("Block this domain"),
                (false, false) => t("Allow this domain"),
                (true, true) => t("Block for this client only"),
                (false, true) => t("Allow for this client only"),
            };
            let (w, it, c, v2) = (win.clone(), item.clone(), close.clone(), v.clone());
            let bt = button(text, Some(if block { "adctrl-block-symbolic" } else { "adctrl-allow-symbolic" }), move |_| {
                c();
                rule_dialog::open(
                    &w,
                    RuleTarget { block, host: it.ascii_domain(), client: it.rule_client(), client_label: Some(it.client_label()), only_client, qtype: Some(it.question.qtype.clone()), logged_blocked: Some(it.kind().is_blocked()), domain: it.domain() },
                    { let v3 = v2.clone(); move || reload(&v3) },
                );
            });
            fit::button(&bt);
            fl.append(&bt);
        }
        b.append(&fl);
    }
    if !item.rules.is_empty() || !item.service_name.is_empty() {
        section(&b, t("Why"));
        if !item.service_name.is_empty() {
            line(&b, t("Service"), &item.service_name);
        }
        for r in &item.rules {
            if !r.text.trim().is_empty() {
                b.append(&code(&r.text, false));
            }
            b.append(&label(&f("From: {list}", &[("list", &rule_source(r, &names))]), &["caption", "dim-label"]));
        }
    }
    section(&b, t("Answer"));
    if item.answer.is_empty() {
        b.append(&label(t("No answer records."), &["dim-label"]));
    }
    for a in &item.answer {
        answer_line(&b, a);
    }
    if !item.original_answer.is_empty() && item.original_answer != item.answer {
        section(&b, t("Answer from upstream"));
        for a in &item.original_answer {
            answer_line(&b, a);
        }
    }
    section(&b, t("Request"));
    line(&b, t("Type"), &[item.question.qtype.as_str(), item.question.class.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "));
    if !item.status.is_empty() {
        line(&b, t("Response"), &item.status);
    }
    if let Some(e) = item.elapsed() {
        line(&b, t("Time taken"), &fmt::ms(e / 1000.0));
    }
    if !item.upstream.is_empty() {
        line(&b, t("Upstream"), &item.upstream);
    }
    line(&b, t("From cache"), if item.cached { t("Yes") } else { t("No") });
    line(&b, t("DNSSEC"), if item.answer_dnssec { t("Yes") } else { t("No") });
    if !item.ecs.is_empty() {
        line(&b, t("Client subnet"), &item.ecs);
    }
    section(&b, t("Client"));
    if let Some(n) = item.client_info.as_ref().map(|c| c.name.clone()).filter(|n| !n.is_empty()) {
        line(&b, t("Name"), &n);
    }
    if !item.client.is_empty() {
        line(&b, t("IP address"), &item.client);
    }
    if !item.client_id.is_empty() {
        line(&b, t("ClientID"), &item.client_id);
    }
    line(&b, t("Protocol"), protocol_label(&item.client_proto));
    if let Some(w) = item.client_info.as_ref().and_then(|c| c.whois.summary()) {
        line(&b, t("Whois"), &w);
    }
    if let Some(ci) = item.client_info.as_ref().filter(|c| c.disallowed) {
        line(&b, t("Blocked client"), if ci.disallowed_rule.is_empty() { t("Yes") } else { &ci.disallowed_rule });
    }
    let fl = flow();
    fl.set_margin_top(16);
    if let Some(c) = item.rule_client() {
        let (v2, cl) = (v.clone(), close.clone());
        let bt = button(t("This client's queries"), Some("view-list-symbolic"), move |_| {
            cl();
            let mut s = STATE.with(|s| s.borrow().search.clone());
            s.client = c.clone();
            s.text.clear();
            v2.entry.set_text("");
            set_search(&v2, s);
        });
        fit::button(&bt);
        fl.append(&bt);
    }
    let (w, it, cl) = (win.clone(), item.clone(), close.clone());
    let bt = button(t("Check host"), Some("adctrl-check-host-symbolic"), move |_| {
        cl();
        w.push(&check_host_page(&w, it.ascii_domain(), it.rule_client().unwrap_or_default()));
    });
    fit::button(&bt);
    fl.append(&bt);
    b.append(&fl);
    let d = sheet(win.widget(), &item.domain(), &b);
    dialog.replace(Some(d));
}

const QTYPES: [&str; 6] = ["A", "AAAA", "HTTPS", "CNAME", "TXT", "MX"];

/// "Would this be blocked?": how AdGuard Home would answer a domain, and by which rule and list.
pub fn check_host_page(win: &Window, host: String, client: String) -> adw::NavigationPage {
    let col = column();
    col.append(&label(t("See how AdGuard Home would answer a domain: whether it's blocked, and by which rule and list."), &["dim-label"]));
    let fields = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
    let he = adw::EntryRow::builder().title(t("Domain")).text(&host).build();
    crate::ui::hint::fits(&he);
    he.set_input_purpose(gtk::InputPurpose::Url);
    fields.append(&he);
    let with_client = win.server().map(|s| s.agh_version().check_host_client()).unwrap_or(true);
    let ce = adw::EntryRow::builder().title(t("Client (optional)")).text(&client).visible(with_client).build();
    crate::ui::hint::fits(&ce);
    ce.set_tooltip_text(Some(t("IP address or ClientID")));
    fields.append(&ce);
    col.append(&fields);
    let qtype = Rc::new(RefCell::new("A".to_string()));
    if with_client {
        let q = qtype.clone();
        col.append(&chips(QTYPES.iter().map(|s| (s.to_string(), s.to_string())).collect(), Some("A".to_string()), move |s| { q.replace(s); }));
    }
    let result = vbox(8);
    let checked = Rc::new(RefCell::new(String::new()));
    let run: Rc<dyn Fn()> = {
        let tie_owner = result.clone();
        let (w, he, ce, qtype, result, checked) = (win.clone(), he.clone(), ce.clone(), qtype.clone(), result.clone(), checked.clone());
        let me: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let me2 = me.clone();
        let f: Rc<dyn Fn()> = Rc::new(move || {
            let h = he.text().trim().trim_end_matches('.').to_lowercase();
            if h.is_empty() {
                return;
            }
            let Some(api) = w.client() else { return };
            clear(&result);
            result.append(&spinner());
            let (c, q) = (ce.text().trim().to_string(), qtype.borrow().clone());
            let (w2, result2, checked2, me3) = (w.clone(), result.clone(), checked.clone(), me2.clone());
            let h2 = h.clone();
            rt::spawn_local(async move {
                let names = rt::run(ops::list_names(api.clone())).await;
                let r = rt::run(ops::check_host(api, h2.clone(), c.clone(), q)).await;
                clear(&result2);
                match r {
                    Ok(r) => {
                        checked2.replace(h2.clone());
                        let again = me3.borrow().clone();
                        result2.append(&check_result(&w2, &h2, &r, &names, if c.is_empty() { None } else { Some(c) }, again));
                    }
                    Err(e) => result2.append(&label(&w2.error_text(&e), &["error"])),
                }
            });
        });
        me.replace(Some(f.clone()));
        // The closure holds itself through me: let go of it when the screen closes (release.rs).
        crate::ui::release::on_close(&tie_owner, { let c = me.clone(); move || drop(c.take()) });
        f
    };
    let r2 = run.clone();
    let btn = pill(t("Check"), true, move |_| r2());
    col.append(&btn);
    let r3 = run.clone();
    he.connect_entry_activated(move |_| r3());
    let r4 = run.clone();
    ce.connect_entry_activated(move |_| r4());
    col.append(&result);
    if !host.is_empty() {
        run();
    }
    crate::ui::you::sub_page(t("Check host"), &scrolled(&col))
}

fn check_result(win: &Window, host: &str, r: &CheckHostResult, names: &HashMap<i64, String>, client: Option<String>, again: Option<Rc<dyn Fn()>>) -> gtk::Box {
    let k = r.kind();
    let b = vbox(8);
    b.add_css_class("ctrl-card");
    let top = hbox(10);
    let img = gtk::Image::from_icon_name(kind_icon(k));
    img.add_css_class(kind_class(k));
    top.append(&img);
    let d = [("domain", &host as &dyn std::fmt::Display)];
    let title = if k.is_blocked() {
        f("{domain} is blocked", &d)
    } else if k == QueryKind::Allowed {
        f("{domain} is allowed by a rule", &d)
    } else if k == QueryKind::Rewritten {
        f("{domain} is rewritten", &d)
    } else if k == QueryKind::SafeSearch {
        f("{domain} gets safe search", &d)
    } else {
        f("{domain} isn't blocked", &d)
    };
    let tl = label(&title, &["heading"]);
    tl.set_hexpand(true);
    no_hyphens(&tl);
    top.append(&tl);
    b.append(&top);
    b.append(&label(kind_label(k), &["caption", kind_class(k)]));
    if !r.service_name.is_empty() {
        b.append(&label(&f("Blocked service: {service}", &[("service", &r.service_name)]), &[]));
    }
    for rule in &r.rules {
        if !rule.text.trim().is_empty() {
            b.append(&code(&rule.text, false));
        }
        b.append(&label(&f("From: {list}", &[("list", &rule_source(rule, names))]), &["caption", "dim-label"]));
    }
    if !r.cname.is_empty() {
        b.append(&label(&f("Rewritten to {name}", &[("name", &r.cname)]), &[]));
    }
    if !r.ip_addrs.is_empty() {
        b.append(&label(&f("Answers: {ips}", &[("ips", &r.ip_addrs.join(", "))]), &[]));
    }
    if !win.read_only() {
        let block = !k.is_blocked();
        let (w, h) = (win.clone(), host.to_string());
        let bt = button(if block { t("Block this domain") } else { t("Allow this domain") }, Some(if block { "adctrl-block-symbolic" } else { "adctrl-allow-symbolic" }), move |_| {
            let a = again.clone();
            rule_dialog::open(&w, RuleTarget { block, host: h.clone(), client: client.clone(), client_label: None, only_client: false, qtype: None, logged_blocked: None, domain: h.clone() }, move || {
                if let Some(a) = &a {
                    a();
                }
            });
        });
        bt.set_halign(gtk::Align::Start);
        fit::button(&bt);
        b.append(&bt);
    }
    b
}
