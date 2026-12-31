// SPDX-License-Identifier: GPL-3.0-only
//! The Clients tab and one client (ClientsScreen.kt, ClientScreen.kt, ClientSheets.kt,
//! ClientPauseGroup.kt): every device, its activity and settings, blocking it, and a temporary pause.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;

use crate::api::models::*;
use crate::api::AghError;
use crate::i18n::{f, plural, t};
use crate::logic::ops::{self, now_ms, ClientsData, QuerySearch};
use crate::logic::rules;
use crate::rt;
use crate::ui::widgets::*;
use crate::ui::{fmt, window::Window};

thread_local! {
    static DATA: RefCell<Option<(String, ClientsData)>> = const { RefCell::new(None) };
    /// Why the last load of this server failed, for a page that has nothing to show.
    static FAILED: RefCell<Option<(String, AghError)>> = const { RefCell::new(None) };
}

fn cached(win: &Window) -> Option<ClientsData> {
    let id = win.server()?.id;
    DATA.with(|d| d.borrow().as_ref().filter(|(s, _)| *s == id).map(|(_, c)| c.clone()))
}

async fn load(win: &Window) -> Result<ClientsData, AghError> {
    let api = win.client().ok_or(AghError::Unreachable)?;
    let id = api.server.id.clone();
    let r = rt::run(ops::load_clients(api)).await;
    if let Ok(c) = &r {
        FAILED.with(|f| f.replace(None));
        DATA.with(|d| d.replace(Some((id, c.clone()))));
        win.check_again();
    } else if let Err(e) = &r {
        FAILED.with(|f| f.replace(Some((id, e.clone()))));
        win.report_error(e);
    }
    r
}

/// Nothing to show yet: the wait, or why the load failed.
fn nothing_yet(win: &Window) -> gtk::Widget {
    let id = win.server().map(|s| s.id);
    match FAILED.with(|f| f.borrow().as_ref().filter(|(s, _)| Some(s) == id.as_ref()).map(|(_, e)| e.clone())) {
        Some(e) => empty("dialog-error-symbolic", t("Couldn't load this"), &win.error_text(&e)).upcast(),
        None => spinner().upcast(),
    }
}

pub fn source_label(s: &str) -> Option<String> {
    match s.to_lowercase().as_str() {
        "dhcp" => Some(t("from DHCP").into()),
        "arp" => Some(t("from ARP").into()),
        "rdns" => Some(t("from reverse DNS").into()),
        "etc/hosts" | "hosts" => Some(t("from the hosts file").into()),
        "whois" => Some(t("from whois").into()),
        "" => None,
        o => Some(o.to_string()),
    }
}

#[derive(Clone)]
struct Item {
    persistent: bool,
    name: String,
    ids: Vec<String>,
    detail: String,
    tags: Vec<String>,
    queries: Option<i64>,
    blocked: bool,
}

fn counts() -> std::collections::HashMap<String, i64> {
    crate::ui::overview::snapshot().stats.map(|s| top_entries(&s.top_clients).into_iter().map(|e| (e.key, e.value as i64)).collect()).unwrap_or_default()
}

fn items(d: &ClientsData) -> Vec<Item> {
    let c = counts();
    let pids: std::collections::HashSet<&String> = d.persistent.iter().flat_map(|p| p.fields.ids.iter()).collect();
    let mut v: Vec<Item> = d
        .persistent
        .iter()
        .map(|p| Item {
            persistent: true,
            name: p.fields.name.clone(),
            ids: p.fields.ids.clone(),
            detail: p.fields.ids.join(", "),
            tags: p.fields.tags.clone().unwrap_or_default(),
            queries: { let q: Vec<i64> = p.fields.ids.iter().filter_map(|i| c.get(i).copied()).collect(); (!q.is_empty()).then(|| q.iter().sum()) },
            blocked: rules::is_blocked(&p.fields.ids, Some(&d.access)),
        })
        .collect();
    for r in d.runtime.iter().filter(|r| !pids.contains(&r.ip)) {
        let detail = [Some(r.ip.clone()).filter(|_| !r.name.trim().is_empty()), source_label(&r.source)].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        v.push(Item { persistent: false, name: if r.name.trim().is_empty() { r.ip.clone() } else { r.name.clone() }, ids: vec![r.ip.clone()], detail, tags: vec![], queries: c.get(&r.ip).copied(), blocked: rules::is_blocked(&[r.ip.clone()], Some(&d.access)) });
    }
    v
}

pub fn view(win: &Window, header: &adw::HeaderBar) -> gtk::Widget {
    let outer = vbox(4);
    if !win.read_only() {
        let add = round_button("list-add-symbolic", t("Add client"));
        let w = win.clone();
        add.connect_clicked(move |_| {
            let tags = cached(&w).map(|d| d.supported_tags).unwrap_or_default();
            let taken: Vec<String> = cached(&w).map(|d| d.persistent.iter().map(|p| p.fields.name.to_lowercase()).collect()).unwrap_or_default();
            let w2 = w.clone();
            edit_sheet(&w, t("Add client"), String::new(), vec![], tags, vec![], taken, move |name, ids, tags| {
                let w3 = w2.clone();
                let api = w2.client();
                rt::spawn_local(async move {
                    let Some(api) = api else { return };
                    let n = name.clone();
                    match rt::run(ops::add_client(api, ClientFields { name: n, ids, tags: Some(tags), ..Default::default() })).await {
                        Ok(_) => {
                            let _ = load(&w3).await;
                            w3.push(&client_page(&w3, name, true));
                        }
                        Err(e) => w3.toast_error(&e),
                    }
                });
            });
        });
        header.pack_end(&add);
    }
    let search = gtk::SearchEntry::builder().placeholder_text(t("Names, addresses or tags")).build();
    crate::ui::hint::fits(&search);
    crate::ui::widgets::said_as(&search, t("Names, addresses or tags"));
    search.set_margin_start(16);
    search.set_margin_end(16);
    outer.append(&search);
    let chips_box = vbox(0);
    chips_box.set_margin_start(16);
    chips_box.set_margin_end(16);
    outer.append(&chips_box);
    // (The header too: with suggested words above the keyboard it would push the field itself out of sight.)
    crate::ui::room::only_with(win.widget(), header);
    crate::ui::room::only_with(win.widget(), &chips_box);
    let col = column();
    let body = vbox(0);
    body.append(&crate::ui::overview::notice(win));
    body.append(&col);
    outer.append(&scrolled(&body));
    let filter = Rc::new(Cell::new(0u8));
    let render: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let r: Rc<dyn Fn()> = {
        let (w, col, search, chips_box, filter, render) = (win.clone(), col.clone(), search.clone(), chips_box.clone(), filter.clone(), render.clone());
        Rc::new(move || {
            clear(&col);
            clear(&chips_box);
            let Some(d) = cached(&w) else {
                col.append(&nothing_yet(&w));
                return;
            };
            let all = items(&d);
            let n = |k: u8| all.iter().filter(|i| match k { 1 => i.persistent, 2 => !i.persistent, 3 => i.blocked, _ => true }).count();
            let (fl, rr) = (filter.clone(), render.clone());
            chips_box.append(&chips(
                vec![(0u8, f("All ({count})", &[("count", &n(0))])), (1, f("Added ({count})", &[("count", &n(1))])), (2, f("Found ({count})", &[("count", &n(2))])), (3, f("Blocked ({count})", &[("count", &n(3))]))],
                Some(filter.get()),
                move |k| {
                    if fl.get() != k {
                        fl.set(k);
                        if let Some(f) = rr.borrow().clone() {
                            f();
                        }
                    }
                },
            ));
            if d.access.allowlist_mode() {
                col.append(&label(t("Only allowed clients can use AdGuard Home: its access list is in allowlist mode."), &["warn", "caption"]));
            }
            let q = search.text().to_lowercase();
            let mut shown: Vec<Item> = all
                .iter()
                .filter(|i| (q.is_empty() || i.name.to_lowercase().contains(&q) || i.ids.iter().any(|x| x.to_lowercase().contains(&q)) || i.tags.iter().any(|x| x.to_lowercase().contains(&q))) && match filter.get() { 1 => i.persistent, 2 => !i.persistent, 3 => i.blocked, _ => true })
                .cloned()
                .collect();
            shown.sort_by(|a, b| b.queries.unwrap_or(-1).cmp(&a.queries.unwrap_or(-1)).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
            if shown.is_empty() {
                col.append(&empty("adctrl-clients-symbolic", t("No clients"), if all.is_empty() { t("Devices appear here once they use AdGuard Home for DNS.") } else { t("No clients match.") }));
                return;
            }
            col.append(&label(&f("Numbers are queries in the last {period}, the period chosen on the Overview.", &[("period", &crate::ui::overview::range_label(crate::ui::overview::range_ms()))]), &["caption", "dim-label"]));
            let lb = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
            for i in &shown {
                let sub = [Some(i.detail.clone()).filter(|s| !s.is_empty()), (!i.tags.is_empty()).then(|| i.tags.iter().map(|t| format!("#{t}")).collect::<Vec<_>>().join(" ")), i.blocked.then(|| t("Blocked").to_string())].into_iter().flatten().collect::<Vec<_>>().join(" · ");
                let r = row(&i.name, Some(&sub), None);
                let tile = gtk::Label::builder().label(i.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default()).css_classes(["small-tile"]).valign(gtk::Align::Center).build();
                if i.blocked {
                    tile.set_label("⊘");
                    tile.add_css_class("blocked");
                } else if i.persistent {
                    tile.add_css_class("persistent");
                }
                r.add_prefix(&tile);
                if let Some(q) = i.queries {
                    r.add_suffix(&nowrap(&fmt::count(q), &["data"]));
                }
                r.set_activatable(true);
                let (w2, it) = (w.clone(), i.clone());
                r.connect_activated(move |_| w2.push(&client_page(&w2, if it.persistent { it.name.clone() } else { it.ids[0].clone() }, it.persistent)));
                lb.append(&r);
            }
            col.append(&lb);
        })
    };
    render.replace(Some(r.clone()));
    // The closure holds itself through render: let go of it when the screen closes (release.rs).
    crate::ui::release::on_close(&col, { let c = render.clone(); move || drop(c.take()) });
    let r2 = r.clone();
    search.connect_search_changed(move |_| r2());
    r();
    {
        let (w, r3) = (win.clone(), r.clone());
        win.on_back(&outer, move || {
            if FAILED.with(|f| f.borrow().is_some()) {
                let (w2, r4) = (w.clone(), r3.clone());
                rt::spawn_local(async move {
                    let _ = load(&w2).await;
                    r4();
                });
            }
        });
    }
    {
        let (w, r3) = (win.clone(), r.clone());
        outer.connect_map(move |_| {
            let (w2, r4) = (w.clone(), r3.clone());
            rt::spawn_local(async move {
                // (A failed load is said on the page.)
                let _ = load(&w2).await;
                r4();
            });
        });
    }
    outer.upcast()
}

/// Whether that can be an IP address, a CIDR range, a MAC address or a ClientID. Only the first two have a "." or a "/".
fn id_ok(id: &str) -> bool {
    if !id.contains(['.', '/']) {
        return id.chars().all(|c| c.is_ascii_alphanumeric() || ":_-".contains(c));
    }
    let (ip, bits) = id.split_once('/').map_or((id, None), |(ip, bits)| (ip, Some(bits)));
    let Ok(ip) = ip.parse::<std::net::IpAddr>() else {
        // (A MAC address can also be written 0200.0000.0001.)
        return bits.is_none() && matches!(id.len(), 14 | 19) && id.split('.').all(|p| p.len() == 4 && p.chars().all(|c| c.is_ascii_hexdigit()));
    };
    bits.is_none_or(|b| b.parse::<u8>().is_ok_and(|b| b <= if ip.is_ipv4() { 32 } else { 128 }))
}

/// Name, IDs (IP, CIDR, MAC or ClientID, one per line) and tags of a persistent client.
#[allow(clippy::too_many_arguments)]
fn edit_sheet(win: &Window, title: &str, name: String, ids: Vec<String>, supported: Vec<String>, tags: Vec<String>, taken: Vec<String>, on: impl Fn(String, Vec<String>, Vec<String>) + 'static) {
    let b = vbox(10);
    b.set_margin_start(16);
    b.set_margin_end(16);
    b.set_margin_bottom(20);
    let fields = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
    let ne = entry_row(t("Name"), &name);
    fields.append(&ne);
    b.append(&fields);
    let name_note = label(t("Another client already has this name."), &["error", "caption"]);
    b.append(&name_note);
    b.append(&label(t("Addresses"), &["heading"]));
    let (fr, tv) = text_area(&ids.join("\n"), true, 2);
    b.append(&fr);
    let ids_note = label(t("One per line: IP address, CIDR range, MAC address or ClientID"), &["caption", "dim-label"]);
    b.append(&ids_note);
    let picked = Rc::new(RefCell::new(tags.clone()));
    if !supported.is_empty() {
        b.append(&label(t("Tags"), &["heading"]));
        let fl = flow();
        for tg in supported {
            let tb = gtk::ToggleButton::builder().label(&tg).css_classes(["chip"]).active(tags.contains(&tg)).build();
            let p = picked.clone();
            tb.connect_toggled(move |x| {
                let mut v = p.borrow_mut();
                v.retain(|y| *y != tg);
                if x.is_active() {
                    v.push(tg.clone());
                }
            });
            fl.append(&tb);
        }
        b.append(&fl);
    }
    let dialog: Rc<RefCell<Option<adw::Dialog>>> = Rc::new(RefCell::new(None));
    let parse = |text: &str| -> Vec<String> {
        let mut v: Vec<String> = vec![];
        for s in text.split(['\n', ',']).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            if !v.contains(&s) {
                v.push(s);
            }
        }
        v
    };
    let save = pill(t("Save changes"), true, {
        let (ne, tv, picked, dialog) = (ne.clone(), tv.clone(), picked.clone(), dialog.clone());
        move |_| {
            let d = dialog.borrow().clone();
            if let Some(d) = &d {
                d.close();
            }
            let mut tags = picked.borrow().clone();
            tags.sort();
            on(ne.text().trim().to_string(), parse(&text_of(&tv)), tags);
        }
    });
    let check = {
        let (ne, tv, save, name_note, ids_note) = (ne.clone(), tv.clone(), save.clone(), name_note.clone(), ids_note.clone());
        move || {
            let n = ne.text().trim().to_lowercase();
            let taken_now = taken.contains(&n);
            name_note.set_visible(taken_now);
            let ids = parse(&text_of(&tv));
            let bad = ids.iter().find(|i| !id_ok(i)).cloned();
            match &bad {
                Some(b) => {
                    ids_note.set_label(&f("\"{id}\" isn't an IP, CIDR, MAC address or ClientID.", &[("id", b)]));
                    ids_note.add_css_class("error");
                }
                None => {
                    ids_note.set_label(t("One per line: IP address, CIDR range, MAC address or ClientID"));
                    ids_note.remove_css_class("error");
                }
            }
            save.set_sensitive(!n.is_empty() && !ids.is_empty() && bad.is_none() && !taken_now);
        }
    };
    let check = Rc::new(check);
    check();
    let c2 = check.clone();
    ne.connect_changed(move |_| c2());
    let c3 = check.clone();
    // The buffer isn't a widget (release.rs doesn't drop its handlers): drop them with the view.
    crate::ui::release::on_close(&tv, { let b: gtk::glib::Object = tv.buffer().upcast(); move || unsafe { gtk::glib::gobject_ffi::g_signal_handlers_destroy(b.as_ptr()) } });
    tv.buffer().connect_changed(move |_| c3());
    b.append(&save);
    dialog.replace(Some(sheet(win.widget(), title, &b)));
}

const PAUSES: [(i64, &str); 5] = [(600_000, "10 minutes"), (1_800_000, "30 minutes"), (3_600_000, "1 hour"), (7_200_000, "2 hours"), (28_800_000, "8 hours")];

/// One client. [key] is a persistent client's name, or the address of a found one.
pub fn client_page(win: &Window, key: String, persistent: bool) -> adw::NavigationPage {
    let col = column();
    let page = crate::ui::you::sub_page(&key, &scrolled(&col));
    let state = Rc::new(RefCell::new((key, persistent)));
    let seen: Rc<Seen> = Rc::default();
    let render: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let r: Rc<dyn Fn()> = {
        let (w, col, state, seen, render, page) = (win.clone(), col.clone(), state.clone(), seen.clone(), render.clone(), page.clone());
        Rc::new(move || {
            // (An answer that comes after the page was closed: nothing to show it on any more.)
            let Some(me) = render.borrow().clone() else { return };
            render_client(&w, &col, &page, &state, &seen, me);
        })
    };
    render.replace(Some(r.clone()));
    // The closure holds itself through render: let go of it when the screen closes (release.rs).
    crate::ui::release::on_close(&col, { let c = render.clone(); move || drop(c.take()) });
    col.append(&spinner());
    let w = win.clone();
    rt::spawn_local(async move {
        if cached(&w).is_none() {
            let _ = load(&w).await;
        }
        r();
    });
    page
}

/// What a client's page only gets a moment later, while the page is open: a page that is built again shows it at once.
/// Without it the page was shorter for a moment, and jumped up under your finger after every switch.
#[derive(Default)]
struct Seen {
    /// The newest queries, with the server and the address they belong to: only shown for the same ones.
    queries: RefCell<Option<((String, String), ops::RecentSample)>>,
    pause: RefCell<Option<Rc<Pause>>>,
}

/// The "Pause" part of a client's page.
struct Pause {
    /// The server and the client it belongs to.
    key: (String, String),
    b: gtk::Box,
    /// Counts what is under way: only the newest answer is shown and opens the part for taps again.
    turn: Cell<u32>,
    /// A change is on its way to the server: the part stays closed until that is done, also on a page that is built
    /// again meanwhile, and two quick taps are one.
    changing: Cell<bool>,
}

#[allow(clippy::type_complexity)]
fn render_client(win: &Window, col: &gtk::Box, page: &adw::NavigationPage, state: &Rc<RefCell<(String, bool)>>, seen: &Rc<Seen>, again: Rc<dyn Fn()>) {
    let old_pause = seen.pause.take();
    if let Some(p) = &old_pause {
        let_go(&p.b);
        col.remove(&p.b);
    }
    clear(col);
    let Some(d) = cached(win) else {
        col.append(&nothing_yet(win));
        return;
    };
    let (mut key, mut persistent) = state.borrow().clone();
    // An address that belongs to a persistent client opens that client.
    if !persistent {
        if let Some(owner) = d.persistent.iter().find(|p| p.fields.ids.iter().any(|i| i.eq_ignore_ascii_case(&key))) {
            key = owner.fields.name.clone();
            persistent = true;
            state.replace((key.clone(), true));
        }
    }
    let pc = if persistent { d.persistent.iter().find(|p| p.fields.name == key).cloned() } else { None };
    let rc = if !persistent { d.runtime.iter().find(|r| r.ip == key).cloned() } else { None };
    if persistent && pc.is_none() {
        col.append(&empty("adctrl-clients-symbolic", t("Client not found"), t("It may have been renamed or removed on the server.")));
        return;
    }
    let name = pc.as_ref().map(|p| p.fields.name.clone()).or_else(|| rc.as_ref().map(|r| if r.name.trim().is_empty() { r.ip.clone() } else { r.name.clone() })).unwrap_or(key.clone());
    page.set_title(&name);
    let ids: Vec<String> = pc.as_ref().map(|p| p.fields.ids.clone()).unwrap_or_else(|| vec![rc.as_ref().map(|r| r.ip.clone()).unwrap_or(key.clone())]);
    let sample_id = rules::blockable(&ids).first().cloned();
    let ro = win.read_only();
    let access_blocked = rules::is_blocked(&ids, Some(&d.access));
    // Who it is.
    let head = vbox(6);
    head.set_halign(gtk::Align::Center);
    let tile = gtk::Label::builder().label(name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default()).css_classes(["avatar-tile"]).halign(gtk::Align::Center).build();
    head.append(&tile);
    let kind = if pc.is_some() { t("Client you added").to_string() } else { [Some(t("Found by AdGuard Home").to_string()), rc.as_ref().and_then(|r| source_label(&r.source))].into_iter().flatten().collect::<Vec<_>>().join(" · ") };
    let kl = label(&kind, &["dim-label"]);
    kl.set_halign(gtk::Align::Center);
    head.append(&kl);
    let fl = flow();
    fl.set_halign(gtk::Align::Center);
    for i in &ids {
        fl.append(&label(i, &["status-chip", "mono"]));
    }
    for tg in pc.as_ref().and_then(|p| p.fields.tags.clone()).unwrap_or_default() {
        fl.append(&label(&format!("#{tg}"), &["status-chip"]));
    }
    head.append(&fl);
    let whois_l = label("", &["caption", "dim-label"]);
    whois_l.set_halign(gtk::Align::Center);
    whois_l.set_justify(gtk::Justification::Center);
    head.append(&whois_l);
    let blocked_l = label(t("This client is blocked: AdGuard Home doesn't answer its DNS queries."), &["critical"]);
    blocked_l.set_justify(gtk::Justification::Center);
    blocked_l.set_visible(access_blocked);
    if access_blocked {
        tile.add_css_class("blocked");
    }
    head.append(&blocked_l);
    col.append(&head);
    if let Some(w) = rc.as_ref().and_then(|r| r.whois_info.summary()) {
        whois_l.set_label(&w);
    }
    // What it did.
    let act = group(Some(t("Activity")), None);
    let q: Vec<i64> = ids.iter().filter_map(|i| counts().get(i).copied()).collect();
    act.add(&row(&if q.is_empty() { "—".to_string() } else { fmt::count(q.iter().sum()) }, Some(&f("Queries in the last {period}", &[("period", &crate::ui::overview::range_label(crate::ui::overview::range_ms()))])), Some("x-office-spreadsheet-symbolic")));
    let sample_row = row_tinted("…", None, "adctrl-block-symbolic", "critical");
    sample_row.set_visible(false);
    act.add(&sample_row);
    if let Some(sid) = sample_id.clone() {
        let w = win.clone();
        act.add(&nav_row(t("Recent queries"), Some(t("Open this client's queries in the query log")), Some("view-list-symbolic"), move || {
            if let Some(f) = w.hooks().set_search.clone() {
                f(QuerySearch { client: sid.clone(), ..Default::default() });
            }
            if let Some(h) = w.nav().find_page("home") {
                w.nav().pop_to_page(&h);
            }
            if let Some(go) = w.hooks().select_tab.clone() {
                go("queries");
            }
        }));
    }
    col.append(&act);
    let tops = vbox(12);
    col.append(&tops);
    // Pause blocking for this device.
    let pause_client = if persistent { key.clone() } else { sample_id.clone().unwrap_or(key.clone()) };
    let pause_key = (win.server().map(|s| s.id).unwrap_or_default(), pause_client);
    let pause = old_pause.filter(|p| p.key == pause_key).unwrap_or_else(|| {
        Rc::new(Pause { key: pause_key, b: vbox(0), turn: Cell::default(), changing: Cell::default() })
    });
    col.append(&pause.b);
    seen.pause.replace(Some(pause.clone()));
    render_pause(win, &pause);
    // Settings of a persistent client.
    if let Some(pc) = pc.clone() {
        let fl = pc.fields.clone();
        let update = {
            let (w, pc, again) = (win.clone(), pc.clone(), again.clone());
            Rc::new(move |change: Box<dyn Fn(&mut ClientFields)>| {
                let mut nf = pc.fields.clone();
                change(&mut nf);
                let (w2, pc2, again) = (w.clone(), pc.clone(), again.clone());
                let Some(api) = w.client() else { return };
                rt::spawn_local(async move {
                    if let Err(e) = rt::run(ops::update_client(api, pc2, nf)).await {
                        w2.toast_error(&e);
                    }
                    let _ = load(&w2).await;
                    again();
                });
            })
        };
        let state_text = |on: bool| if on { t("On") } else { t("Off") };
        let g = group(Some(t("Settings")), None);
        if ro {
            g.add(&row(t("Use the network-wide settings"), Some(state_text(fl.use_global_settings)), Some("emblem-system-symbolic")));
        } else {
            let u = update.clone();
            g.add(&switch_row(t("Use the network-wide settings"), Some(t("Filtering, safe browsing, parental control and safe search as set under Filters")), Some("emblem-system-symbolic"), fl.use_global_settings, move |on| u(Box::new(move |f| f.use_global_settings = on))));
        }
        if !fl.use_global_settings {
            let ss = fl.safe_search.as_ref().map(|s| s.enabled).unwrap_or(false);
            let items: [(&str, bool, &str, u8); 4] = [(t("Filtering"), fl.filtering_enabled, "adctrl-filters-symbolic", 0), (t("Safe browsing"), fl.safebrowsing_enabled, "adctrl-shield-alert-symbolic", 1), (t("Parental control"), fl.parental_enabled, "view-conceal-symbolic", 2), (t("Safe search"), ss, "system-search-symbolic", 3)];
            for (title, value, icon, which) in items {
                if ro {
                    g.add(&row(title, Some(state_text(value)), Some(icon)));
                } else {
                    let u = update.clone();
                    g.add(&switch_row(title, None, Some(icon), value, move |on| {
                        u(Box::new(move |f| match which {
                            0 => f.filtering_enabled = on,
                            1 => f.safebrowsing_enabled = on,
                            2 => f.parental_enabled = on,
                            _ => {
                                let mut s = f.safe_search.clone().unwrap_or_default();
                                s.enabled = on;
                                f.safe_search = Some(s);
                            }
                        }))
                    }));
                }
            }
        }
        col.append(&g);
        let g = group(Some(t("Blocked services")), None);
        if ro {
            g.add(&row(t("Use the network-wide blocked services"), Some(state_text(fl.use_global_blocked_services)), Some("view-app-grid-symbolic")));
        } else {
            let u = update.clone();
            g.add(&switch_row(t("Use the network-wide blocked services"), Some(t("Off: choose this client's own blocked services")), Some("view-app-grid-symbolic"), fl.use_global_blocked_services, move |on| u(Box::new(move |f| f.use_global_blocked_services = on))));
        }
        if !fl.use_global_blocked_services {
            let ids = fl.blocked_services.clone().unwrap_or_default();
            let names_row = row(&plural(ids.len() as i64, "{n} service blocked", "{n} services blocked", &[]), Some(t("None blocked")), Some("adctrl-block-symbolic"));
            g.add(&names_row);
            let (w, ids2, u, nr) = (win.clone(), ids.clone(), update.clone(), names_row.clone());
            rt::spawn_local(async move {
                let Some(api) = w.client() else { return };
                let all: Vec<BlockedService> = rt::run(async move { api.get::<BlockedServicesAll>("blocked_services/all", &[]).await }).await.map(|a| a.blocked_services).unwrap_or_default();
                let names: Vec<String> = ids2.iter().map(|id| all.iter().find(|s| s.id == *id).map(|s| s.name.clone()).unwrap_or(id.clone())).collect();
                if !names.is_empty() {
                    nr.set_subtitle(&glib_escape(&names.iter().take(6).cloned().collect::<Vec<_>>().join(", ")));
                }
                if !ro {
                    nr.set_activatable(true);
                    nr.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
                    let (w2, u2) = (w.clone(), u.clone());
                    nr.connect_activated(move |_| {
                        let u3 = u2.clone();
                        services_picker(&w2, all.clone(), ids2.clone(), move |picked| u3(Box::new(move |f| f.blocked_services = Some(picked.clone()))));
                    });
                }
            });
        }
        col.append(&g);
        let g = group(Some(t("DNS")), None);
        let ups = fl.upstreams.clone().unwrap_or_default();
        let ur = row(t("Upstream DNS servers"), Some(&if ups.is_empty() { t("The network-wide upstream servers").to_string() } else { ups.join("\n") }), Some("network-transmit-receive-symbolic"));
        if !ro {
            ur.set_activatable(true);
            ur.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
            let (w, u) = (win.clone(), update.clone());
            ur.connect_activated(move |_| {
                let u2 = u.clone();
                upstreams_sheet(&w, ups.clone(), move |list| u2(Box::new(move |f| f.upstreams = Some(list.clone()))));
            });
        }
        g.add(&ur);
        if ro {
            g.add(&row(t("Keep out of the query log"), Some(if fl.ignore_querylog == Some(true) { t("Yes") } else { t("No") }), Some("view-conceal-symbolic")));
            g.add(&row(t("Keep out of statistics"), Some(if fl.ignore_statistics == Some(true) { t("Yes") } else { t("No") }), Some("x-office-spreadsheet-symbolic")));
        } else {
            let u = update.clone();
            g.add(&switch_row(t("Keep out of the query log"), Some(t("This client's queries aren't logged")), Some("view-conceal-symbolic"), fl.ignore_querylog == Some(true), move |on| u(Box::new(move |f| f.ignore_querylog = Some(on)))));
            let u = update.clone();
            g.add(&switch_row(t("Keep out of statistics"), Some(t("This client isn't counted on the Overview")), Some("x-office-spreadsheet-symbolic"), fl.ignore_statistics == Some(true), move |on| u(Box::new(move |f| f.ignore_statistics = Some(on)))));
        }
        col.append(&g);
    }
    // Changes that affect the whole client.
    let blocked_cell = Rc::new(Cell::new(access_blocked));
    let block_row = row("", None, None);
    if !ro {
        let g = group(None, None);
        match &pc {
            None => {
                let (w, ids2, rcn, tags, taken, state2, again2) = (win.clone(), ids.clone(), rc.as_ref().map(|r| r.name.clone()).unwrap_or_default(), d.supported_tags.clone(), d.persistent.iter().map(|p| p.fields.name.to_lowercase()).collect::<Vec<_>>(), state.clone(), again.clone());
                g.add(&nav_row(t("Add as a client"), Some(t("Give it a name, tags and its own settings")), Some("contact-new-symbolic"), move || {
                    let (w2, s2, a2) = (w.clone(), state2.clone(), again2.clone());
                    edit_sheet(&w, t("Add as a client"), rcn.clone(), ids2.clone(), tags.clone(), vec![], taken.clone(), move |n, ids, tags| {
                        let (w3, s3, a3) = (w2.clone(), s2.clone(), a2.clone());
                        let Some(api) = w2.client() else { return };
                        rt::spawn_local(async move {
                            match rt::run(ops::add_client(api, ClientFields { name: n.clone(), ids, tags: Some(tags), ..Default::default() })).await {
                                Ok(_) => {
                                    w3.toast(&f("{name} added", &[("name", &n)]));
                                    s3.replace((n, true));
                                }
                                Err(e) => w3.toast_error(&e),
                            }
                            let _ = load(&w3).await;
                            a3();
                        });
                    });
                }));
            }
            Some(p) => {
                let (w, p2, tags, taken, state2, again2) = (win.clone(), p.clone(), d.supported_tags.clone(), d.persistent.iter().map(|x| x.fields.name.to_lowercase()).filter(|n| *n != p.fields.name.to_lowercase()).collect::<Vec<_>>(), state.clone(), again.clone());
                g.add(&nav_row(t("Change name, addresses and tags"), Some(t("Names and tags show in the query log and statistics")), Some("document-edit-symbolic"), move || {
                    let (w2, p3, s2, a2) = (w.clone(), p2.clone(), state2.clone(), again2.clone());
                    edit_sheet(&w, t("Change name, addresses and tags"), p2.fields.name.clone(), p2.fields.ids.clone(), tags.clone(), p2.fields.tags.clone().unwrap_or_default(), taken.clone(), move |n, ids, tags| {
                        let (w3, s3, a3) = (w2.clone(), s2.clone(), a2.clone());
                        let mut nf = p3.fields.clone();
                        nf.name = n.clone();
                        nf.ids = ids;
                        nf.tags = Some(tags);
                        let Some(api) = w2.client() else { return };
                        let p4 = p3.clone();
                        rt::spawn_local(async move {
                            match rt::run(ops::update_client(api, p4, nf)).await {
                                // A renamed client is found by its new name.
                                Ok(_) => {
                                    s3.replace((n, true));
                                }
                                Err(e) => w3.toast_error(&e),
                            }
                            let _ = load(&w3).await;
                            a3();
                        });
                    });
                }));
            }
        }
        let can_block = !rules::blockable(&ids).is_empty();
        let block_tile = crate::ui::widgets::row_tile("adctrl-block-symbolic");
        let set_block_row = {
            let (br, tile) = (block_row.clone(), block_tile.clone());
            move |blocked: bool| {
                br.set_title(if blocked { t("Unblock this client") } else { t("Block this client") });
                br.set_subtitle(if !can_block { t("Only IP addresses, CIDR ranges and ClientIDs can be blocked, not MAC addresses") } else if blocked { t("Let it use AdGuard Home again") } else { t("AdGuard Home stops answering all of its DNS queries") });
                for w in [br.upcast_ref::<gtk::Widget>(), tile.upcast_ref()] {
                    if blocked { w.remove_css_class("error") } else { w.add_css_class("error") }
                }
            }
        };
        block_row.add_prefix(&block_tile);
        set_block_row(access_blocked);
        block_row.set_activatable(can_block);
        let (w, ids2, name2, allowlist, bc, again2) = (win.clone(), ids.clone(), name.clone(), d.access.allowlist_mode(), blocked_cell.clone(), again.clone());
        block_row.connect_activated(move |_| {
            let blocked = bc.get();
            let usable = rules::blockable(&ids2).join(", ");
            let (title, body, lbl) = if blocked {
                (f("Unblock {name}?", &[("name", &name2)]), f("{name} can use AdGuard Home for DNS again.", &[("name", &name2)]), t("Unblock this client"))
            } else if allowlist {
                (f("Block {name}?", &[("name", &name2)]), f("AdGuard Home will stop answering every DNS query from {name}, so it can't reach websites or apps by name until you unblock it. Your access list only allows listed clients, so {ids} is taken off the allowed list.", &[("name", &name2), ("ids", &usable)]), t("Block this client"))
            } else {
                (f("Block {name}?", &[("name", &name2)]), f("AdGuard Home will stop answering every DNS query from {name}, so it can't reach websites or apps by name until you unblock it. Added to the access list: {ids}.", &[("name", &name2), ("ids", &usable)]), t("Block this client"))
            };
            let (w2, ids3, n3, a3) = (w.clone(), ids2.clone(), name2.clone(), again2.clone());
            confirm(w.widget(), &title, &body, lbl, !blocked, move || {
                let Some(api) = w2.client() else { return };
                let (w3, ids4, n4, a4) = (w2.clone(), ids3.clone(), n3.clone(), a3.clone());
                rt::spawn_local(async move {
                    match rt::run(ops::set_client_blocked(api, ids4, !blocked)).await {
                        Ok(_) => w3.toast(&if blocked { f("{name} is unblocked", &[("name", &n4)]) } else { f("{name} is blocked", &[("name", &n4)]) }),
                        Err(e) => w3.toast_error(&e),
                    }
                    let _ = load(&w3).await;
                    a4();
                });
            });
        });
        g.add(&block_row);
        if let Some(p) = pc.clone() {
            let (w, n) = (win.clone(), p.fields.name.clone());
            g.add(&danger_row(t("Remove client"), None, "user-trash-symbolic", move || {
                let (w2, n2) = (w.clone(), n.clone());
                confirm(w.widget(), &f("Remove {name}?", &[("name", &n)]), t("Its name, tags and own settings are removed. The device keeps working with the network-wide settings."), t("Remove"), true, move || {
                    let Some(api) = w2.client() else { return };
                    let (w3, n3) = (w2.clone(), n2.clone());
                    rt::spawn_local(async move {
                        match rt::run(ops::delete_client(api, n3)).await {
                            Ok(_) => {
                                let _ = load(&w3).await;
                                w3.pop();
                            }
                            Err(e) => w3.toast_error(&e),
                        }
                    });
                });
            }));
        }
        col.append(&g);
    }
    col.append(&label(t("\"Recently\" means the client's newest 500 queries in the query log. They're only read while this page is open and never stored on the phone."), &["caption", "dim-label"]));
    // What AdGuard Home knows (blocked and why, whois) and the recent sample.
    let Some(api) = win.client() else { return };
    let fill = {
        let (sample_row, tops) = (sample_row.clone(), tops.clone());
        move |s: &ops::RecentSample| {
            clear(&tops);
            let pct = if s.total > 0 { fmt::percent(s.blocked as f64 / s.total as f64) } else { 0 };
            sample_row.set_title(&plural(s.blocked as i64, "{n} blocked recently ({percent}%)", "{n} blocked recently ({percent}%)", &[("percent", &pct)]));
            sample_row.set_subtitle(&plural(s.total as i64, "out of its newest {n} query", "out of its newest {n} queries", &[]));
            sample_row.set_visible(true);
            for (title, list, crit) in [(t("Most queried recently"), &s.top_domains, false), (t("Most blocked recently"), &s.top_blocked, true)] {
                if list.is_empty() {
                    continue;
                }
                let g = group(Some(title), None);
                for (dmn, n) in list {
                    let r = row(dmn, None, None);
                    if crit {
                        r.add_css_class("critical");
                    }
                    r.add_suffix(&nowrap(&fmt::count(*n as i64), &["data"]));
                    g.add(&r);
                }
                tops.append(&g);
            }
        }
    };
    let whose = sample_id.clone().map(|id| (api.server.id.clone(), id));
    if let Some((_, s)) = seen.queries.borrow().as_ref().filter(|(k, _)| Some(k) == whose.as_ref()) {
        fill(s);
    }
    let seen = seen.clone();
    let (ids2, sid, w) = (ids.clone(), sample_id.clone(), win.clone());
    let can_block = !rules::blockable(&ids).is_empty();
    rt::spawn_local(async move {
        let a2 = api.clone();
        let info = rt::run(ops::find_clients(a2, ids2)).await;
        if let Some(rule) = info.values().find(|i| i.disallowed).map(|i| i.disallowed_rule.clone()) {
            blocked_cell.set(true);
            blocked_l.set_visible(true);
            tile.add_css_class("blocked");
            if !rule.is_empty() {
                blocked_l.set_label(&f("Blocked by the access list ({rule}): AdGuard Home doesn't answer its DNS queries.", &[("rule", &rule)]));
            }
            block_row.set_title(t("Unblock this client"));
            if can_block {
                block_row.set_subtitle(t("Let it use AdGuard Home again"));
            }
            block_row.remove_css_class("error");
        }
        if let Some(wh) = info.values().filter_map(|i| i.whois_info.summary()).next() {
            whois_l.set_label(&wh);
        }
        let Some(sid) = sid else { return };
        if let Ok(s) = rt::run(ops::recent(api, sid)).await {
            fill(&s);
            seen.queries.replace(whose.map(|k| (k, s)));
        }
        let _ = w;
    });
}

fn glib_escape(s: &str) -> String {
    gtk::glib::markup_escape_text(s).to_string()
}

fn services_picker(win: &Window, all: Vec<BlockedService>, initial: Vec<String>, on: impl Fn(Vec<String>) + 'static) {
    let picked = Rc::new(RefCell::new(initial.clone()));
    let b = vbox(8);
    b.set_margin_start(16);
    b.set_margin_end(16);
    b.set_margin_bottom(20);
    let search = gtk::SearchEntry::builder().placeholder_text(t("Search services")).build();
    crate::ui::hint::fits(&search);
    crate::ui::widgets::said_as(&search, t("Search services"));
    b.append(&search);
    let lb = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
    let mut checks = vec![];
    for s in &all {
        let cb = gtk::CheckButton::builder().active(initial.contains(&s.id)).build();
        let r = adw::ActionRow::builder().title(glib_escape(&s.name)).activatable_widget(&cb).build();
        r.add_prefix(&cb);
        let (p, id) = (picked.clone(), s.id.clone());
        cb.connect_toggled(move |c| {
            let mut v = p.borrow_mut();
            v.retain(|x| *x != id);
            if c.is_active() {
                v.push(id.clone());
            }
        });
        lb.append(&r);
        checks.push((s.name.to_lowercase(), r));
    }
    search.connect_search_changed(move |e| {
        let q = e.text().to_lowercase();
        for (n, r) in &checks {
            r.set_visible(q.is_empty() || n.contains(&q));
        }
    });
    b.append(&lb);
    let dialog: Rc<RefCell<Option<adw::Dialog>>> = Rc::new(RefCell::new(None));
    let d2 = dialog.clone();
    b.append(&pill(t("Save changes"), true, move |_| {
        let d = d2.borrow().clone();
        if let Some(d) = &d {
            d.close();
        }
        let mut v = picked.borrow().clone();
        v.sort();
        on(v);
    }));
    dialog.replace(Some(sheet(win.widget(), &f("Blocked services ({count})", &[("count", &initial.len())]), &b)));
}

fn upstreams_sheet(win: &Window, initial: Vec<String>, on: impl Fn(Vec<String>) + 'static) {
    let b = vbox(10);
    b.set_margin_start(16);
    b.set_margin_end(16);
    b.set_margin_bottom(20);
    b.append(&label(t("This client's DNS goes to these servers instead of the network-wide ones. One per line; leave empty to use the network-wide servers."), &["dim-label"]));
    let (fr, tv) = text_area(&initial.join("\n"), true, 4);
    b.append(&fr);
    let dialog: Rc<RefCell<Option<adw::Dialog>>> = Rc::new(RefCell::new(None));
    let d2 = dialog.clone();
    b.append(&pill(t("Save changes"), true, move |_| {
        let d = d2.borrow().clone();
        if let Some(d) = &d {
            d.close();
        }
        on(text_of(&tv).lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect());
    }));
    dialog.replace(Some(sheet(win.widget(), t("Upstream DNS servers"), &b)));
}

/// Pause blocking for one client: an allow-everything rule for it with a comment holding the end time.
/// What is there stays until the server has answered, but can't be tapped meanwhile.
fn render_pause(win: &Window, p: &Rc<Pause>) {
    let Some(api) = win.client() else { return };
    let_go(&p.b);
    p.b.set_sensitive(false);
    if p.changing.get() {
        // (Its end draws the part.)
        return;
    }
    let mine = p.turn.get().wrapping_add(1);
    p.turn.set(mine);
    let (w, p, b2, client) = (win.clone(), p.clone(), p.b.clone(), p.key.1.clone());
    rt::spawn_local(async move {
        let a2 = api.clone();
        let now = rt::run(async move { a2.user_rules().await }).await;
        if p.turn.get() != mine {
            return;
        }
        b2.set_sensitive(true);
        let Ok(now) = now else { return };
        let until = rules::pause_until(&now, &client);
        let ro = w.read_only();
        clear(&b2);
        if until.is_none() && ro {
            return;
        }
        let g = group(Some(t("Pause")), Some(t("The pause is an allow-everything rule for this device in your custom rules, with a comment that holds the end time; AdCtrl removes both when the time is up. Blocked services, safe browsing and parental control are separate settings and keep working. If the phone is off or has no connection at that moment, the pause ends as soon as AdCtrl can reach the server again. If it still can't be ended after a few hours of trying, a notification tells you.")));
        let change = {
            let (w, p, client) = (w.clone(), p.clone(), client.clone());
            Rc::new(move |done: String, end: Option<i64>| {
                let Some(api) = w.client() else { return };
                if p.changing.replace(true) {
                    return;
                }
                let_go(&p.b);
                p.b.set_sensitive(false);
                p.turn.set(p.turn.get().wrapping_add(1));
                let (w2, p, c2) = (w.clone(), p.clone(), client.clone());
                let id = api.server.id.clone();
                rt::spawn_local(async move {
                    let c3 = c2.clone();
                    let id2 = id.clone();
                    let r = rt::run(async move {
                        // Read again right before writing, so nothing that changed elsewhere is lost.
                        api.before_change().await?;
                        let current = api.user_rules().await?;
                        let updated = match end {
                            Some(e) => {
                                // The pause-end job must be able to sign in even when the password is sealed later.
                                let pw = api.password(true).await?;
                                crate::data::state::save_pause_secret(&id2, &pw).await;
                                let label = gtk::glib::DateTime::from_unix_local(e / 1000).ok().map(|d| crate::i18n::format_date(&d, "%-d %b %H:%M")).unwrap_or_default();
                                rules::pause_add(&current, &c3, e, &label)
                            }
                            None => rules::pause_remove(&current, &c3),
                        };
                        api.post("filtering/set_rules", Some(rules::set_rules_body(&updated))).await?;
                        Ok::<_, AghError>(rules::next_pause_end(&updated))
                    })
                    .await;
                    match r {
                        Ok(next) => {
                            crate::bg::pauses_changed(&id, next);
                            w2.toast(&done);
                        }
                        Err(e) => w2.toast_error(&e),
                    }
                    p.changing.set(false);
                    render_pause(&w2, &p);
                });
            })
        };
        match until {
            Some(u) => {
                let title = if u > now_ms() { f("Blocking is paused until {time}", &[("time", &fmt::clock(u))]) } else { t("The pause is over").into() };
                let r = row_tinted(&title, if ro { None } else { Some(t("Tap to block again now")) }, "media-playback-start-symbolic", "warn");
                if !ro {
                    r.set_activatable(true);
                    let c = change.clone();
                    r.connect_activated(move |_| c(t("Blocking is back on for this device").into(), None));
                }
                g.add(&r);
            }
            None => {
                let (w2, c) = (w.clone(), change.clone());
                g.add(&action_row(t("Pause blocking for this device"), Some(t("Lets everything through for a while, then blocks again by itself")), Some("media-playback-pause-symbolic"), move || {
                    let lb = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
                    lb.set_margin_start(12);
                    lb.set_margin_end(12);
                    lb.set_margin_bottom(16);
                    let dialog: Rc<RefCell<Option<adw::Dialog>>> = Rc::new(RefCell::new(None));
                    for (ms, name) in PAUSES {
                        let r = action_row(t(name), None, Some("alarm-symbolic"), {
                            let (c, d) = (c.clone(), dialog.clone());
                            move || {
                                let d = d.borrow().clone();
                                if let Some(d) = &d {
                                    d.close();
                                }
                                let end = now_ms() + ms;
                                c(f("Blocking is paused until {time}", &[("time", &fmt::clock(end))]), Some(end));
                            }
                        });
                        lb.append(&r);
                    }
                    dialog.replace(Some(sheet(w2.widget(), t("Pause blocking for how long?"), &lb)));
                }));
            }
        }
        b2.append(&g);
    });
}

#[cfg(test)]
mod id_tests {
    #[test]
    fn a_wrong_address_is_no_client() {
        for right in ["192.0.2.61", "10.0.0.0/8", "fd00::7", "fd00::/64", "02:00:00:00:00:01", "02-00-00-00-00-01", "0200.0000.0001", "my-phone"] {
            assert!(super::id_ok(right), "{right}");
        }
        for wrong in ["300.1.1.1", "192.0.2", "10.0.0.0/33", "10.0.0.0/x", "a b", "my.phone", "0200.0000.000x"] {
            assert!(!super::id_ok(wrong), "{wrong}");
        }
    }
}
