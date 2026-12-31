// SPDX-License-Identifier: GPL-3.0-only
//! Servers (ServersScreen.kt), DHCP (DhcpScreen.kt), Encryption (EncryptionScreen.kt) and copying
//! settings to another server (SyncScreen.kt).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use serde_json::json;

use crate::api::models::*;
use crate::api::{AghClient, AghError};
use crate::data::servers::{self, Server};
use crate::i18n::{f, plural, t};
use crate::logic::sync::{self, SyncPart, SyncPlan};
use crate::rt;
use crate::ui::widgets::*;
use crate::ui::window::Window;
use crate::ui::{fmt, you::sub_page};

pub fn summary(s: &Server) -> String {
    let mut parts = vec![f("Signed in as {user}", &[("user", &s.username)])];
    if !s.version.is_empty() {
        parts.push(f("AdGuard Home {version}", &[("version", &s.version)]));
    }
    parts.push(if s.is_http() { t("Plain HTTP on your network") } else if !s.cert_pin.is_empty() { t("Pinned certificate") } else { t("Certificate trusted by your phone") }.into());
    parts.join("  ·  ")
}

/// All saved servers: switch, change, read-only mode, remove; add one; copy settings.
pub fn servers(win: &Window) -> adw::NavigationPage {
    let col = column();
    let page = sub_page(t("Servers"), &scrolled(&col));
    let (w, c) = (win.clone(), col.clone());
    page.connect_showing(move |_| build_servers(&w, &c));
    build_servers(win, &col);
    page
}

fn build_servers(win: &Window, col: &gtk::Box) {
    clear(col);
    let active = win.server().map(|s| s.id);
    let list = servers::all();
    for s in &list {
        let g = group(Some(&s.name), None);
        let r = row(&s.display_url(), Some(&summary(s)), Some("network-server-symbolic"));
        if Some(&s.id) == active.as_ref() {
            let i = gtk::Image::from_icon_name("object-select-symbolic");
            i.add_css_class("ok");
            i.set_tooltip_text(Some(t("Active server")));
            r.add_suffix(&i);
        }
        g.add(&r);
        if Some(&s.id) != active.as_ref() {
            let (w, id) = (win.clone(), s.id.clone());
            g.add(&action_row(t("Switch to this server"), None, Some("adctrl-swap-symbolic"), move || {
                if servers::set_active(Some(&id)) {
                    w.show_main();
                } else {
                    w.toast(t("This couldn't be saved. Is this phone's storage full?"));
                }
            }));
        }
        let (w, id, c) = (win.clone(), s.id.clone(), col.clone());
        g.add(&switch_row(t("Read-only mode"), Some(t("Hide every action that changes something on this server, and refuse to send one")), Some("view-reveal-symbolic"), s.read_only, move |on| {
            if !servers::update(&id, |x| x.read_only = on) {
                w.toast(t("This couldn't be saved. Is this phone's storage full?"));
            }
            build_servers(&w, &c);
        }));
        let (w, s2) = (win.clone(), s.clone());
        g.add(&nav_row(t("Change address or sign-in"), None, Some("document-edit-symbolic"), move || w.push(&crate::ui::setup::page(&w, Some(s2.clone()), false))));
        let (w, s2, c) = (win.clone(), s.clone(), col.clone());
        g.add(&danger_row(t("Remove server"), None, "user-trash-symbolic", move || {
            let (w2, s3, c2) = (w.clone(), s2.clone(), c.clone());
            confirm(w.widget(), &f("Remove {server}?", &[("server", &s2.name)]), t("AdCtrl forgets this server and deletes its saved password from the phone. Nothing changes on the server itself."), t("Remove"), true, move || {
                let id = s3.id.clone();
                if !servers::remove(&id) {
                    w2.toast(t("This couldn't be saved. Is this phone's storage full?"));
                    return;
                }
                if servers::all().is_empty() {
                    // The last one is gone: so are the copies of files that couldn't be read.
                    crate::intact::forget(&crate::data::state::dir());
                    servers::path().parent().map(crate::intact::forget);
                }
                crate::data::cache::forget(&id);
                crate::data::state::forget_server(&id);
                crate::bg::withdraw_server(&id);
                crate::bg::update_hold();
                let id2 = id.clone();
                rt::rt().spawn(async move {
                    servers::delete_password(&id2).await;
                    crate::data::state::clear_pause_secret(&id2).await;
                });
                if servers::all().is_empty() {
                    w2.show_main();
                } else {
                    build_servers(&w2, &c2);
                }
            });
        }));
        col.append(&g);
    }
    let g = group(None, None);
    let w = win.clone();
    g.add(&nav_row(t("Add server"), None, Some("list-add-symbolic"), move || w.push(&crate::ui::setup::page(&w, None, false))));
    col.append(&g);
    if list.len() > 1 {
        let g = group(None, None);
        let w = win.clone();
        g.add(&nav_row(t("Copy settings to another server"), Some(t("Make a secondary server match this one")), Some("adctrl-swap-symbolic"), move || w.push(&sync(&w))));
        col.append(&g);
    }
}

// ---------- DHCP ----------

fn mac_ok(m: &str) -> bool {
    rules_mac(m)
}
fn rules_mac(m: &str) -> bool {
    crate::logic::rules::id_kind(m) == crate::logic::rules::IdKind::Mac
}
fn ipv4_ok(s: &str) -> bool {
    s.parse::<std::net::Ipv4Addr>().is_ok()
}
fn hostname_ok(h: &str) -> bool {
    h.is_empty() || (h.len() <= 63 && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && !h.starts_with('-') && !h.ends_with('-'))
}

fn lease_time(s: i64) -> String {
    if s <= 0 {
        "—".into()
    } else if s % 86_400 == 0 {
        plural(s / 86_400, "{n} day", "{n} days", &[])
    } else if s % 3_600 == 0 {
        plural(s / 3_600, "{n} hour", "{n} hours", &[])
    } else {
        plural(s / 60, "{n} minute", "{n} minutes", &[])
    }
}

pub fn dhcp(win: &Window) -> adw::NavigationPage {
    let col = column();
    col.append(&spinner());
    let tv = adw::ToolbarView::new();
    let hb = BackBar::new(t("DHCP"));
    let add = round_button("list-add-symbolic", t("Add static lease"));
    add.set_visible(false);
    hb.pack_end(&add);
    tv.add_top_bar(&hb.hb);
    tv.set_content(Some(&scrolled(&col)));
    let page = adw::NavigationPage::builder().title(t("DHCP")).child(&tv).build();
    let (w, c) = (win.clone(), col.clone());
    add.connect_clicked(move |_| lease_dialog(&w, &c, false, DhcpLease::default()));
    let (w, c) = (win.clone(), col.clone());
    rt::spawn_local(async move { load_dhcp(&w, &c, &add).await });
    page
}

async fn load_dhcp(win: &Window, col: &gtk::Box, add: &gtk::Button) {
    let Some(api) = win.client() else { return };
    let r = rt::run(async move { api.get::<DhcpInfo>("dhcp/status", &[]).await }).await;
    clear(col);
    let ro = win.read_only();
    let d = match r {
        Ok(d) => d,
        Err(e) => {
            let body = if matches!(e, AghError::Server(501, _)) { t("AdGuard Home has no DHCP server on the system this server runs on.").to_string() } else { win.error_text(&e) };
            col.append(&empty("dialog-error-symbolic", t("Couldn't load DHCP"), &body));
            return;
        }
    };
    if !d.enabled {
        col.append(&empty("network-wired-symbolic", t("DHCP is switched off"), t("AdGuard Home's own DHCP server isn't switched on on this server, so there are no leases to manage here.")));
        return;
    }
    add.set_visible(!ro);
    if ro {
        col.append(&label(t("This server is in read-only mode: you can look and test, but not change anything."), &["dim-label"]));
    }
    let g = group(Some(t("DHCP server")), Some(t("The range and the interface are shown, not changed: change them in AdGuard Home's web interface.")));
    if !d.interface_name.is_empty() {
        g.add(&row(t("Interface"), Some(&d.interface_name), Some("network-wired-symbolic")));
    }
    if !d.v4.range_start.is_empty() {
        g.add(&row(t("Address range"), Some(&format!("{} – {}", d.v4.range_start, d.v4.range_end)), None));
        g.add(&row(t("Gateway / subnet mask"), Some(&[d.v4.gateway_ip.as_str(), d.v4.subnet_mask.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" / ")), None));
        g.add(&row(t("Lease time"), Some(&lease_time(d.v4.lease_duration)), None));
    }
    if !d.v6.range_start.is_empty() {
        g.add(&row(t("IPv6 range starts at"), Some(&d.v6.range_start), None));
    }
    col.append(&g);
    let can_update = win.server().map(|s| s.agh_version().dhcp_update_lease()).unwrap_or(true);
    let g = group(Some(&f("Static leases ({count})", &[("count", &d.static_leases.len())])), None);
    if d.static_leases.is_empty() {
        g.add(&row(t("No static leases"), None, None));
    }
    for l in &d.static_leases {
        let r = row(if l.hostname.is_empty() { &l.ip } else { &l.hostname }, Some(&[l.ip.as_str(), l.mac.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")), Some("view-pin-symbolic"));
        if !ro {
            if can_update {
                r.set_activatable(true);
                let (w, c, l2) = (win.clone(), col.clone(), l.clone());
                r.connect_activated(move |_| lease_dialog(&w, &c, true, l2.clone()));
            }
            let del = gtk::Button::builder().icon_name("user-trash-symbolic").css_classes(["flat", "error"]).tooltip_text(t("Remove")).valign(gtk::Align::Center).build();
            let (w, c, l2) = (win.clone(), col.clone(), l.clone());
            del.connect_clicked(move |_| {
                let (w2, c2, l3) = (w.clone(), c.clone(), l2.clone());
                confirm(w.widget(), t("Remove static lease"), &f("Remove the static lease of {name} ({ip})? The device gets an address from the range again.", &[("name", &if l2.hostname.is_empty() { l2.mac.clone() } else { l2.hostname.clone() }), ("ip", &l2.ip)]), t("Remove"), true, move || {
                    let l4 = l3.clone();
                    lease_change(&w2, &c2, t("Static lease removed"), move |a| async move { a.post("dhcp/remove_static_lease", Some(json!({"mac": l4.mac, "ip": l4.ip, "hostname": l4.hostname}))).await.map(|_| ()) });
                });
            });
            r.add_suffix(&del);
        }
        g.add(&r);
    }
    col.append(&g);
    let g = group(Some(&f("Leases ({count})", &[("count", &d.leases.len())])), if ro { None } else { Some(t("Tap a lease to make it static, so that device always gets the same address.")) });
    if d.leases.is_empty() {
        g.add(&row(t("No leases handed out"), None, None));
    }
    let mut leases = d.leases.clone();
    leases.sort_by_key(|l| l.hostname.to_lowercase());
    for l in leases {
        let mut sub = vec![l.ip.clone(), l.mac.clone()];
        if let Some(ms) = fmt::parse_time_ms(&l.expires) {
            sub.push(f("expires {when}", &[("when", &fmt::relative_time(ms))]));
        }
        let r = row(if l.hostname.is_empty() { &l.ip } else { &l.hostname }, Some(&sub.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")), None);
        if !ro && ipv4_ok(&l.ip) {
            r.set_activatable(true);
            let (w, c) = (win.clone(), col.clone());
            r.connect_activated(move |_| lease_dialog(&w, &c, false, l.clone()));
        }
        g.add(&r);
    }
    col.append(&g);
}

fn lease_change<F, Fut>(win: &Window, col: &gtk::Box, done: &'static str, f: F)
where
    F: FnOnce(AghClient) -> Fut + 'static,
    Fut: std::future::Future<Output = Result<(), AghError>> + Send + 'static,
{
    let Some(api) = win.client() else { return };
    let (w, c) = (win.clone(), col.clone());
    rt::spawn_local(async move {
        match rt::run(f(api)).await {
            Ok(_) => w.toast(done),
            Err(e) => w.toast_error(&e),
        }
        let dummy = gtk::Button::new();
        load_dhcp(&w, &c, &dummy).await;
    });
}

fn lease_dialog(win: &Window, col: &gtk::Box, existing: bool, l: DhcpLease) {
    let fields = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
    let mac = entry_row(t("MAC address"), &l.mac);
    mac.set_sensitive(!existing);
    let ip = entry_row(t("IPv4 address"), &l.ip);
    let host = entry_row(t("Hostname (optional)"), &l.hostname);
    fields.append(&mac);
    fields.append(&ip);
    fields.append(&host);
    let d = adw::AlertDialog::new(Some(if existing { t("Change static lease") } else { t("Add static lease") }), None);
    d.set_extra_child(Some(&fields));
    d.add_responses(&[("cancel", t("Cancel")), ("ok", t("Save"))]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    let check = {
        // Weak: the fields hold this.
        let (d, mac, ip, host) = (d.downgrade(), mac.downgrade(), ip.downgrade(), host.downgrade());
        move || {
            let (Some(d), Some(mac), Some(ip), Some(host)) = (d.upgrade(), mac.upgrade(), ip.upgrade(), host.upgrade()) else { return };
            let mut fine = true;
            // (An empty field isn't marked: it's still to be filled in.)
            for (e, ok) in [(&mac, mac_ok as fn(&str) -> bool), (&ip, ipv4_ok), (&host, hostname_ok)] {
                let text = e.text();
                let ok = ok(text.trim());
                mark(e, !ok && !text.trim().is_empty());
                fine &= ok;
            }
            d.set_response_enabled("ok", fine);
        }
    };
    check();
    for e in [&mac, &ip, &host] {
        let c = check.clone();
        e.connect_changed(move |_| c());
    }
    let (w, c) = (win.clone(), col.clone());
    d.connect_response(None, move |_, r| {
        if r != "ok" {
            return;
        }
        let body = json!({"mac": mac.text().trim(), "ip": ip.text().trim(), "hostname": host.text().trim()});
        let path = if existing { "dhcp/update_static_lease" } else { "dhcp/add_static_lease" };
        lease_change(&w, &c, t("Static lease saved"), move |a| async move { a.post(path, Some(body)).await.map(|_| ()) });
    });
    d.present(Some(win.widget()));
}

// ---------- Encryption ----------

pub fn encryption(win: &Window) -> adw::NavigationPage {
    let col = column();
    col.append(&spinner());
    let page = sub_page(t("Encryption"), &scrolled(&col));
    let w = win.clone();
    rt::spawn_local(async move {
        let Some(api) = w.client() else { return };
        let r = rt::run(async move { api.get::<TlsStatus>("tls/status", &[]).await }).await;
        clear(&col);
        let tls = match r {
            Ok(t) => t,
            Err(e) => {
                col.append(&empty("dialog-error-symbolic", t("Couldn't load the encryption status"), &w.error_text(&e)));
                return;
            }
        };
        let state = |on: bool| if on { t("On") } else { t("Off") };
        let port = |p: i64| if p > 0 { f("Port {port}", &[("port", &p)]) } else { t("Off").into() };
        let g = group(Some(t("Status")), None);
        g.add(&row_tinted(t("Encryption"), Some(if tls.enabled { t("Switched on") } else { t("Switched off") }), if tls.enabled { "channel-secure-symbolic" } else { "channel-insecure-symbolic" }, if tls.enabled { "ok" } else { "dim-label" }));
        if !tls.server_name.is_empty() {
            g.add(&row(t("Server name"), Some(&tls.server_name), None));
        }
        if tls.enabled {
            let mut https = port(tls.port_https);
            if tls.port_https > 0 && tls.force_https {
                https.push_str(&format!(" · {}", t("always redirects to HTTPS")));
            }
            g.add(&row(t("HTTPS"), Some(&https), None));
            g.add(&row(t("DNS-over-TLS"), Some(&port(tls.port_dns_over_tls)), None));
            g.add(&row(t("DNS-over-QUIC"), Some(&port(tls.port_dns_over_quic)), None));
            g.add(&row(t("Plain DNS"), Some(state(tls.serve_plain_dns)), None));
        }
        col.append(&g);
        if tls.has_certificate() {
            let g = group(Some(t("Certificate")), None);
            let now = crate::logic::ops::now_ms();
            let after = fmt::parse_time_ms(&tls.not_after);
            let before = fmt::parse_time_ms(&tls.not_before);
            if let Some(na) = after {
                let days = (na - now).div_euclid(86_400_000);
                let (text, icon, class) = if na <= now {
                    (f("Expired on {date}", &[("date", &fmt::date(na))]), "dialog-warning-symbolic", "critical")
                } else if before.map(|b| b > now).unwrap_or(false) {
                    (f("Not valid yet (from {date})", &[("date", &fmt::date(before.unwrap()))]), "dialog-warning-symbolic", "critical")
                } else if days < 21 {
                    (plural(days.max(0), "{n} day left (until {date})", "{n} days left (until {date})", &[("date", &fmt::date(na))]), "dialog-warning-symbolic", "warn")
                } else {
                    (plural(days, "{n} day left (until {date})", "{n} days left (until {date})", &[("date", &fmt::date(na))]), "x-office-calendar-symbolic", "ok")
                };
                g.add(&row_tinted(t("Expiry"), Some(&text), icon, class));
            }
            let checks = [
                if tls.valid_cert { t("Certificate is valid") } else { t("Certificate isn't valid") },
                if tls.valid_chain { t("Chain is trusted") } else { t("Chain isn't trusted (normal for a self-signed certificate)") },
                if tls.valid_key && tls.valid_pair { t("Private key fits the certificate") } else { t("Private key is missing or doesn't fit") },
            ]
            .join("\n");
            let all_ok = tls.valid_cert && tls.valid_chain && tls.valid_key && tls.valid_pair;
            g.add(&row_tinted(t("Checks by AdGuard Home"), Some(&checks), "channel-secure-symbolic", if all_ok { "ok" } else { "warn" }));
            for (title, v) in [(t("Issued to"), tls.subject.clone()), (t("Issued by"), tls.issuer.clone()), (t("Names"), tls.dns_names.join(", ")), (t("Valid from"), before.map(fmt::date).unwrap_or_default()), (t("Key type"), tls.key_type.clone())] {
                if !v.is_empty() {
                    g.add(&row(title, Some(&v), None));
                }
            }
            col.append(&g);
        }
        if !tls.warning_validation.is_empty() {
            let g = group(Some(t("Warning")), None);
            g.add(&row_tinted(t("AdGuard Home says"), Some(&tls.warning_validation), "dialog-warning-symbolic", "warn"));
            col.append(&g);
        }
        col.append(&label(if tls.has_certificate() || tls.enabled { t("Status only. Certificates and ports are set up in AdGuard Home's web interface (Settings › Encryption settings). AdCtrl doesn't read the certificate or the key themselves.") } else { t("Encryption isn't set up in AdGuard Home itself. If you reach it through a reverse proxy, the proxy holds the certificate and this page can't see it.") }, &["caption", "dim-label"]));
    });
    page
}

// ---------- Copy settings to another server ----------

fn part_label(p: SyncPart) -> &'static str {
    match p {
        SyncPart::Lists => t("Blocklists and allowlists"),
        SyncPart::Rules => t("Custom rules"),
        SyncPart::Rewrites => t("DNS rewrites"),
        SyncPart::Services => t("Blocked services"),
        SyncPart::Protection => t("Safe browsing, parental control, safe search"),
        SyncPart::Clients => t("Clients"),
    }
}

fn names(list: Vec<String>) -> String {
    let mut s = list.iter().take(6).cloned().collect::<Vec<_>>().join(", ");
    if list.len() > 6 {
        s.push_str(", …");
    }
    s
}

struct SyncState {
    target: RefCell<Option<Server>>,
    parts: RefCell<Vec<SyncPart>>,
    plan: RefCell<Option<SyncPlan>>,
    busy: Cell<bool>,
    progress: Cell<Option<(usize, usize)>>,
    failures: RefCell<Vec<sync::SyncFailure>>,
}

pub fn sync(win: &Window) -> adw::NavigationPage {
    let col = column();
    let page = sub_page(t("Copy settings to another server"), &scrolled(&col));
    let source = win.server();
    let targets: Vec<Server> = servers::all().into_iter().filter(|s| Some(&s.id) != source.as_ref().map(|x| &x.id) && !s.read_only).collect();
    let st = Rc::new(SyncState { target: RefCell::new(targets.first().cloned()), parts: RefCell::new(sync::PARTS.to_vec()), plan: RefCell::new(None), busy: Cell::new(false), progress: Cell::new(None), failures: RefCell::new(vec![]) });
    build_sync(win, &col, &st);
    if crate::hook_os!("ADCTRL_SYNC").is_some() {
        compare(win, &col, &st, None);
    }
    page
}

fn build_sync(win: &Window, col: &gtk::Box, st: &Rc<SyncState>) {
    clear(col);
    let source = win.server();
    let targets: Vec<Server> = servers::all().into_iter().filter(|s| Some(&s.id) != source.as_ref().map(|x| &x.id) && !s.read_only).collect();
    let g = group(Some(t("Servers")), Some(t("Settings are copied from the server you're connected to. To copy the other way, switch servers first.")));
    g.add(&row(t("From"), source.as_ref().map(|s| format!("{} · {}", s.name, s.display_url())).as_deref(), Some("network-server-symbolic")));
    if targets.is_empty() {
        g.add(&row(t("To"), Some(t("No other server that may be changed (read-only servers can't be a target)")), Some("adctrl-swap-symbolic")));
    } else {
        let (w, c, s2) = (win.clone(), col.clone(), st.clone());
        let tl = targets.clone();
        g.add(&choice_row(t("To"), targets.iter().map(|s| (s.id.clone(), format!("{} · {}", s.name, s.display_url()))).collect(), st.target.borrow().as_ref().map(|s| s.id.clone()), Some("adctrl-swap-symbolic"), move |id| {
            if s2.busy.get() {
                return;
            }
            s2.target.replace(tl.iter().find(|s| s.id == id).cloned());
            s2.plan.replace(None);
            s2.failures.borrow_mut().clear();
            let (w2, c2, s3) = (w.clone(), c.clone(), s2.clone());
            gtk::glib::idle_add_local_once(move || build_sync(&w2, &c2, &s3));
        }));
    }
    col.append(&g);
    let g = group(Some(t("What to copy")), None);
    for p in sync::PARTS {
        let (w, c, s2) = (win.clone(), col.clone(), st.clone());
        g.add(&switch_row(part_label(p), None, None, st.parts.borrow().contains(&p), move |on| {
            s2.parts.borrow_mut().retain(|x| *x != p);
            if on {
                s2.parts.borrow_mut().push(p);
            }
            s2.plan.replace(None);
            let (w2, c2, s3) = (w.clone(), c.clone(), s2.clone());
            gtk::glib::idle_add_local_once(move || build_sync(&w2, &c2, &s3));
        }));
    }
    col.append(&g);
    let (w, c, s2) = (win.clone(), col.clone(), st.clone());
    let cmp = pill(if st.busy.get() && st.progress.get().is_none() { t("Comparing…") } else { t("Compare") }, true, move |_| compare(&w, &c, &s2, None));
    cmp.set_sensitive(!st.busy.get() && st.target.borrow().is_some() && !st.parts.borrow().is_empty());
    col.append(&cmp);
    let target = st.target.borrow().clone();
    if let (Some(p), Some(target)) = (st.plan.borrow().clone(), target.clone()) {
        let g = group(Some(&f("Changes on {server}", &[("server", &target.name)])), None);
        if p.is_empty() {
            g.add(&row_tinted(t("Already the same"), Some(t("Nothing to copy for what you picked")), "object-select-symbolic", "ok"));
        }
        let counts = |a: usize, r: usize, c: usize| f("Add {added} · remove {removed} · change {changed}", &[("added", &a), ("removed", &r), ("changed", &c)]);
        if !p.lists_add.is_empty() || !p.lists_remove.is_empty() || !p.lists_update.is_empty() || p.filtering_config.is_some() {
            let mut s = counts(p.lists_add.len(), p.lists_remove.len(), p.lists_update.len() + p.filtering_config.is_some() as usize);
            if !p.lists_remove.is_empty() {
                s.push('\n');
                s.push_str(&f("Removed there: {names}", &[("names", &names(p.lists_remove.iter().map(|l| if l.name.is_empty() { l.url.clone() } else { l.name.clone() }).collect()))]));
            }
            g.add(&row(part_label(SyncPart::Lists), Some(&s), None));
        }
        if let Some(r) = &p.rules {
            g.add(&row(part_label(SyncPart::Rules), Some(&f("Its {before} rules are replaced by these {after}", &[("before", &p.rules_before), ("after", &r.len())])), None));
        }
        if !p.rewrites_add.is_empty() || !p.rewrites_remove.is_empty() || !p.rewrites_toggle.is_empty() || p.rewrites_enabled.is_some() {
            let mut s = counts(p.rewrites_add.len(), p.rewrites_remove.len(), p.rewrites_toggle.len() + p.rewrites_enabled.is_some() as usize);
            if !p.rewrites_remove.is_empty() {
                s.push('\n');
                s.push_str(&f("Removed there: {names}", &[("names", &names(p.rewrites_remove.iter().map(|r| r.domain.clone()).collect()))]));
            }
            g.add(&row(part_label(SyncPart::Rewrites), Some(&s), None));
        }
        if let Some(s) = &p.services {
            g.add(&row(part_label(SyncPart::Services), Some(&f("Replaced: {count} blocked services and their pause schedule", &[("count", &s.ids.len())])), None));
        }
        if p.safe_browsing.is_some() || p.parental.is_some() || p.safe_search.is_some() {
            g.add(&row(part_label(SyncPart::Protection), Some(t("Switches set as on this server")), None));
        }
        if !p.clients_add.is_empty() || !p.clients_remove.is_empty() || !p.clients_update.is_empty() {
            let mut s = counts(p.clients_add.len(), p.clients_remove.len(), p.clients_update.len());
            if !p.clients_remove.is_empty() {
                s.push('\n');
                s.push_str(&f("Removed there: {names}", &[("names", &names(p.clients_remove.clone()))]));
            }
            g.add(&row(part_label(SyncPart::Clients), Some(&s), None));
        }
        col.append(&g);
        if !p.is_empty() {
            let label_text = match st.progress.get() {
                Some((d, n)) => f("Copying… {done} of {total}", &[("done", &d), ("total", &n)]),
                None => f("Copy to {server}", &[("server", &target.name)]),
            };
            let (w, c, s2, src) = (win.clone(), col.clone(), st.clone(), source.clone());
            let b = pill(&label_text, true, move |_| {
                let Some(src) = src.clone() else { return };
                let (w2, c2, s3) = (w.clone(), c.clone(), s2.clone());
                let mut body = plural(p.steps() as i64, "1 change is made on {target} so that what you picked matches {source}. The servers are compared once more right before copying.", "{n} changes are made on {target} so that what you picked matches {source}. The servers are compared once more right before copying.", &[("source", &src.name), ("target", &target.name)]);
                if p.removals() > 0 {
                    body.push_str("\n\n");
                    body.push_str(&f("{count} lists, rewrites or clients that only exist on {server} are removed there. That can't be undone from AdCtrl.", &[("count", &p.removals()), ("server", &target.name)]));
                }
                confirm(w.widget(), &f("Copy to {server}?", &[("server", &target.name)]), &body, t("Copy"), true, move || {
                    // Compared again right before copying.
                    let (w3, c3, s4) = (w2.clone(), c2.clone(), s3.clone());
                    compare(&w2, &c2, &s3, Some(Box::new(move |fresh: SyncPlan| {
                        if !fresh.is_empty() {
                            copy(&w3, &c3, &s4, fresh);
                        }
                    })));
                });
            });
            b.set_sensitive(!st.busy.get());
            col.append(&b);
        }
    }
    if !st.failures.borrow().is_empty() {
        let g = group(Some(t("Refused by the server")), None);
        let host = target.as_ref().map(|s| s.host()).unwrap_or_default();
        for fl in st.failures.borrow().iter() {
            let title = [part_label(fl.part).to_string(), fl.subject.clone()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(": ");
            g.add(&row_tinted(&title, Some(&fl.error.message(&host)), "dialog-error-symbolic", "error"));
        }
        col.append(&g);
    }
    col.append(&label(t("Never copied: upstream DNS servers, DHCP, encryption, the access list (allowed and blocked clients), the query log and statistics settings, and passwords. Nothing is sent until you confirm."), &["caption", "dim-label"]));
}

type Then = Box<dyn FnOnce(SyncPlan)>;

fn compare(win: &Window, col: &gtk::Box, st: &Rc<SyncState>, then: Option<Then>) {
    let (Some(from), Some(to)) = (win.server(), st.target.borrow().clone()) else { return };
    st.busy.set(true);
    build_sync(win, col, st);
    let parts = st.parts.borrow().clone();
    let (w, c, s2) = (win.clone(), col.clone(), st.clone());
    rt::spawn_local(async move {
        let (f2, t2) = (from.clone(), to.clone());
        let r = rt::run(async move {
            let a_api = AghClient::ui(&f2);
            let a = sync::read_snapshot(&a_api, &f2.agh_version()).await.map_err(|e| (true, e))?;
            let b_api = AghClient::ui(&t2);
            let b = sync::read_snapshot(&b_api, &t2.agh_version()).await.map_err(|e| (false, e))?;
            Ok::<_, (bool, AghError)>(sync::plan(&a, &b, &parts))
        })
        .await;
        s2.busy.set(false);
        match r {
            Ok(p) => {
                s2.plan.replace(Some(p.clone()));
                build_sync(&w, &c, &s2);
                if let Some(f) = then {
                    f(p);
                }
            }
            Err((source, e)) => {
                build_sync(&w, &c, &s2);
                if source {
                    w.toast(&e.message(&from.host()));
                } else {
                    w.toast(&f("Couldn't read {server}: {error}", &[("server", &to.name), ("error", &e.message(&to.host()))]));
                }
            }
        }
    });
}

fn copy(win: &Window, col: &gtk::Box, st: &Rc<SyncState>, p: SyncPlan) {
    let Some(to) = st.target.borrow().clone() else { return };
    st.busy.set(true);
    st.failures.borrow_mut().clear();
    st.progress.set(Some((0, p.steps())));
    build_sync(win, col, st);
    let (tx, rx) = async_channel::unbounded::<usize>();
    let (w, c, s2) = (win.clone(), col.clone(), st.clone());
    let total = p.steps();
    {
        let (w, c, s2) = (w.clone(), c.clone(), s2.clone());
        rt::spawn_local(async move {
            while let Ok(d) = rx.recv().await {
                s2.progress.set(Some((d, total)));
                build_sync(&w, &c, &s2);
            }
        });
    }
    rt::spawn_local(async move {
        let to2 = to.clone();
        // The copy always runs to its end, also when leaving this page.
        let r = rt::run(async move {
            let api = AghClient::ui(&to2);
            sync::apply(&p, &api, &to2.agh_version(), move |d| {
                let _ = tx.try_send(d);
            })
            .await
        })
        .await;
        s2.progress.set(None);
        s2.busy.set(false);
        match r {
            Ok(failed) if failed.is_empty() => w.toast(&f("{server} now matches", &[("server", &to.name)])),
            Ok(failed) => {
                w.toast(&f("{failed} of {total} changes were refused", &[("failed", &failed.len()), ("total", &total)]));
                s2.failures.replace(failed);
            }
            Err(e) => w.toast(&f("Stopped part-way: {error}", &[("error", &e.message(&to.host()))])),
        }
        // Show what is still different.
        compare(&w, &c, &s2, None);
    });
}
