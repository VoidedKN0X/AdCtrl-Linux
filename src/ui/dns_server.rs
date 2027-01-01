// SPDX-License-Identifier: GPL-3.0-only
//! DNS server settings of the active server: how blocked names are answered, the rate limit, DNSSEC,
//! IPv6 and EDNS Client Subnet. Only the settings this AdGuard Home reports are shown, and saving
//! sends only the ones that changed.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::i18n::{f, t};
use crate::logic::dns_server::{self as ds, BLOCKING_MODES, Bad, DnsServer};
use crate::rt;
use crate::ui::widgets::*;
use crate::ui::window::Window;
use crate::ui::you::sub_page;

fn mode_text(m: &str) -> (&'static str, &'static str) {
    match m {
        "refused" => (t("Refused"), t("Blocked names get the answer REFUSED")),
        "nxdomain" => (t("Doesn't exist (NXDOMAIN)"), t("Blocked names look as if they don't exist")),
        "null_ip" => (t("Null address"), t("Blocked names get the address 0.0.0.0 or ::")),
        ds::CUSTOM_IP => (t("Own address"), t("Blocked names get the addresses you give here")),
        _ => (t("Default"), t("A null address for blocklist rules, the rule's own address for hosts lists")),
    }
}

struct Form {
    loaded: DnsServer,
    now: RefCell<DnsServer>,
    /// The notes under the fields, with their normal text and their field.
    notes: RefCell<Vec<(gtk::Label, String, fn(Bad) -> bool, glib::WeakRef<adw::EntryRow>)>>,
    mode_note: RefCell<Option<gtk::Label>>,
    /// Shown only with "own address", and only with an own client subnet.
    custom: RefCell<Vec<gtk::Widget>>,
    ecs: RefCell<Vec<gtk::Widget>>,
    ecs_ip: RefCell<Option<gtk::Widget>>,
    save: gtk::Button,
}

impl Form {
    fn update(&self) {
        let now = self.now.borrow();
        let bad = now.problems();
        for (l, hint, mine, field) in self.notes.borrow().iter() {
            match bad.iter().copied().find(|b| mine(*b)) {
                Some(b) => {
                    l.set_label(&problem(b));
                    l.add_css_class("error");
                    // (The notes stand below the whole group: the field itself turns red too.)
                    if let Some(e) = field.upgrade() {
                        e.add_css_class("error");
                    }
                }
                None => {
                    l.set_label(hint);
                    l.remove_css_class("error");
                    if let Some(e) = field.upgrade() {
                        e.remove_css_class("error");
                    }
                }
            }
            l.set_visible(!l.label().is_empty());
        }
        if let Some(l) = self.mode_note.borrow().as_ref() {
            l.set_label(mode_text(now.blocking_mode.as_deref().unwrap_or("")).1);
        }
        for w in self.custom.borrow().iter() {
            w.set_visible(now.custom_ip());
        }
        let ecs = now.edns_cs_enabled == Some(true);
        for w in self.ecs.borrow().iter() {
            w.set_visible(ecs);
        }
        if let Some(w) = self.ecs_ip.borrow().as_ref() {
            w.set_visible(ecs && now.edns_cs_use_custom == Some(true));
        }
        self.save.set_sensitive(bad.is_empty() && !now.changes(&self.loaded).is_empty());
    }

    fn set(&self, f: impl FnOnce(&mut DnsServer)) {
        f(&mut self.now.borrow_mut());
        self.update();
    }
}

fn problem(b: Bad) -> String {
    match b {
        Bad::Ipv4 => t("Enter an IPv4 address, like 192.168.0.5.").into(),
        Bad::Ipv6 => t("Enter an IPv6 address, like fd00::5.").into(),
        Bad::BlockedTtl | Bad::RateLimit => t("Enter a whole number from 0 to 4294967295.").into(),
        Bad::Subnet4 => t("Enter a prefix length from 0 to 32.").into(),
        Bad::Subnet6 => t("Enter a prefix length from 0 to 128.").into(),
        Bad::Allowlist(n) => f("Line {line} isn't an IP address.", &[("line", &n)]),
        Bad::EcsIp => t("Enter an IP address.").into(),
        Bad::Timeout => t("Enter a whole number above 0.").into(),
    }
}

pub fn page(win: &Window) -> adw::NavigationPage {
    let col = column();
    col.append(&spinner());
    let page = sub_page(t("DNS server settings"), &scrolled(&col));
    let w = win.clone();
    rt::spawn_local(async move { load(&w, &col).await });
    page
}

async fn load(win: &Window, col: &gtk::Box) {
    let Some(api) = win.client() else { return };
    let r = rt::run(async move { api.get::<DnsServer>("dns_info", &[]).await }).await;
    clear(col);
    match r {
        Ok(d) => build(win, col, d),
        Err(e) => {
            col.append(&empty("dialog-error-symbolic", t("Couldn't load the DNS settings"), &win.error_text(&e)));
            let (w, c) = (win.clone(), col.clone());
            col.append(&flat(t("Retry"), move |_| {
                w.ask_again();
                let (w2, c2) = (w.clone(), c.clone());
                rt::spawn_local(async move { load(&w2, &c2).await });
            }));
        }
    }
}

/// A text or number field in `g` with its note under it. `on` gets the text at every change.
fn field(form: &Rc<Form>, g: &adw::PreferencesGroup, title: &str, value: &str, digits: bool, hint: &str, mine: fn(Bad) -> bool, on: impl Fn(&mut DnsServer, String) + 'static) -> [gtk::Widget; 2] {
    // (With large text a field cuts its name: the whole name stands in a row above it then.)
    let above = large_text().then(|| row(title, None, None));
    let e = adw::EntryRow::builder().title(if above.is_some() { "" } else { title }).text(value).input_purpose(if digits { gtk::InputPurpose::Digits } else { gtk::InputPurpose::FreeForm }).build();
    crate::ui::hint::fits(&e);
    e.set_input_hints(gtk::InputHints::NO_SPELLCHECK | gtk::InputHints::LOWERCASE);
    let note = label("", &["caption", "dim-label"]);
    if let Some(l) = above {
        e.upcast_ref::<gtk::Widget>().update_property(&[gtk::accessible::Property::Label(title)]);
        // (A plain handler: closing the page drops those, and GLib complained about a binding's.)
        let name = l.downgrade();
        l.set_visible(e.get_visible());
        e.connect_visible_notify(move |e| _ = name.upgrade().map(|l| l.set_visible(e.get_visible())));
        g.add(&l);
        e.add_css_class("untitled");
    }
    g.add(&e);
    g.add(&note);
    form.notes.borrow_mut().push((note.clone(), hint.to_string(), mine, e.downgrade()));
    let form = form.clone();
    e.connect_changed(move |e| {
        let text = e.text().trim().to_string();
        form.set(|d| on(d, text));
    });
    [e.upcast(), note.upcast()]
}

/// A number as typed; anything else is out of every range, so its field says what is wrong.
fn number(s: &str) -> i64 {
    s.parse().unwrap_or(-1)
}

fn build(win: &Window, col: &gtk::Box, d: DnsServer) {
    let ro = win.read_only();
    col.append(&label(t("How AdGuard Home answers the devices on your network. Its upstream servers and cache are under Upstream DNS."), &["dim-label"]));
    if ro {
        col.append(&label(t("This server is in read-only mode: you can look, but not change anything."), &["warn"]));
    }
    let form = Rc::new(Form {
        loaded: d.clone(),
        now: RefCell::new(d.clone()),
        notes: RefCell::default(),
        mode_note: RefCell::default(),
        custom: RefCell::default(),
        ecs: RefCell::default(),
        ecs_ip: RefCell::default(),
        save: pill(t("Save changes"), true, |_| {}),
    });
    let switch = |g: &adw::PreferencesGroup, title: &str, sub: &str, on: bool, set: fn(&mut DnsServer, bool)| {
        let form = form.clone();
        let r = switch_row(title, Some(sub), None, on, move |v| form.set(|d| set(d, v)));
        g.add(&r);
        r
    };
    let mut groups = vec![];

    // Blocked names
    if d.blocking_mode.is_some() || d.blocked_response_ttl.is_some() {
        let g = group(Some(t("Blocked names")), None);
        if let Some(m) = &d.blocking_mode {
            let mut modes: Vec<(String, String)> = BLOCKING_MODES.iter().map(|m| (m.to_string(), mode_text(m).0.to_string())).collect();
            // One this app doesn't know yet stays as it is.
            if !modes.iter().any(|x| x.0 == *m) {
                modes.push((m.clone(), m.clone()));
            }
            let f2 = form.clone();
            g.add(&choice_row(t("Answer with"), modes, Some(m.clone()), None, move |m| f2.set(|d| d.blocking_mode = Some(m))));
            let note = label("", &["caption", "dim-label"]);
            g.add(&note);
            form.mode_note.replace(Some(note));
            let a = field(&form, &g, t("IPv4 address"), d.blocking_ipv4.as_deref().unwrap_or(""), false, "", |b| b == Bad::Ipv4, |d, s| d.blocking_ipv4 = Some(s));
            let b = field(&form, &g, t("IPv6 address"), d.blocking_ipv6.as_deref().unwrap_or(""), false, "", |b| b == Bad::Ipv6, |d, s| d.blocking_ipv6 = Some(s));
            // (A note without a text hides itself; its field decides whether it can show.)
            form.custom.replace(vec![a[0].clone(), b[0].clone()]);
        }
        if let Some(v) = d.blocked_response_ttl {
            field(&form, &g, t("Devices remember the answer for (seconds)"), &v.to_string(), true, t("Short, so a name you unblock works again soon."), |b| b == Bad::BlockedTtl, |d, s| d.blocked_response_ttl = Some(number(&s)));
        }
        groups.push(g);
    }

    // Rate limit
    if d.ratelimit.is_some() {
        let g = group(Some(t("Rate limit")), None);
        field(&form, &g, t("Queries per second and client"), &d.ratelimit.unwrap_or(0).to_string(), true, t("More than this isn't answered. 0 is no limit."), |b| b == Bad::RateLimit, |d, s| d.ratelimit = Some(number(&s)));
        if let Some(v) = d.ratelimit_subnet_len_ipv4 {
            field(&form, &g, t("IPv4 prefix that counts as one client"), &v.to_string(), true, t("24 counts a whole network like 192.168.0.x together, 32 each address."), |b| b == Bad::Subnet4, |d, s| d.ratelimit_subnet_len_ipv4 = Some(number(&s)));
        }
        if let Some(v) = d.ratelimit_subnet_len_ipv6 {
            field(&form, &g, t("IPv6 prefix that counts as one client"), &v.to_string(), true, "", |b| b == Bad::Subnet6, |d, s| d.ratelimit_subnet_len_ipv6 = Some(number(&s)));
        }
        groups.push(g);
    }
    let allowlist = d.ratelimit_whitelist.as_ref().map(|list| {
        let (frame, tv) = text_area(&list.join("\n"), true, 2);
        let note = label("", &["caption", "dim-label"]);
        form.notes.borrow_mut().push((note.clone(), t("One IP address per line.").to_string(), |b| matches!(b, Bad::Allowlist(_)), glib::WeakRef::new()));
        // The buffer isn't a widget (release.rs doesn't drop its handlers): it holds the form only weakly.
        let on: Rc<dyn Fn()> = {
            let (form, tv) = (Rc::downgrade(&form), tv.downgrade());
            Rc::new(move || {
                if let (Some(form), Some(tv)) = (form.upgrade(), tv.upgrade()) {
                    form.set(|d| d.ratelimit_whitelist = Some(ds::lines(&text_of(&tv))));
                }
            })
        };
        let on = crate::ui::release::tie(&tv, on);
        tv.buffer().connect_changed(move |_| {
            if let Some(on) = on.upgrade() {
                on();
            }
        });
        tv.set_editable(!ro);
        tv.update_property(&[gtk::accessible::Property::Label(t("Never limited"))]);
        (frame, note)
    });

    // Answers
    let g = group(Some(t("Answers")), None);
    let mut any = false;
    if let Some(v) = d.dnssec_enabled {
        switch(&g, t("DNSSEC"), t("Ask the upstream servers for signed answers and mark the checked ones"), v, |d, on| d.dnssec_enabled = Some(on));
        any = true;
    }
    if let Some(v) = d.disable_ipv6 {
        switch(&g, t("No IPv6 addresses"), t("Leaves every query for an IPv6 address (AAAA) without an answer"), v, |d, on| d.disable_ipv6 = Some(on));
        any = true;
    }
    if let Some(v) = d.edns_cs_enabled {
        switch(&g, t("EDNS Client Subnet"), t("Tells the upstream servers which network a query comes from, for nearer servers; less private"), v, |d, on| d.edns_cs_enabled = Some(on));
        any = true;
        if let Some(v) = d.edns_cs_use_custom {
            let r = switch(&g, t("Give an address of your own"), t("Instead of the client's network"), v, |d, on| d.edns_cs_use_custom = Some(on));
            form.ecs.replace(vec![r.upcast()]);
            let a = field(&form, &g, t("IP address"), d.edns_cs_custom_ip.as_deref().unwrap_or(""), false, "", |b| b == Bad::EcsIp, |d, s| d.edns_cs_custom_ip = Some(s));
            form.ecs_ip.replace(Some(a[0].clone()));
        }
    }
    if let Some(v) = d.upstream_timeout {
        field(&form, &g, t("Wait for an upstream server (seconds)"), &v.to_string(), true, "", |b| b == Bad::Timeout, |d, s| d.upstream_timeout = Some(number(&s)));
        any = true;
    }

    for x in &groups {
        x.set_sensitive(!ro);
        col.append(x);
    }
    if let Some((frame, note)) = allowlist {
        col.append(&label(t("Never limited"), &["heading"]));
        col.append(&frame);
        col.append(&note);
    }
    if any {
        g.set_sensitive(!ro);
        col.append(&g);
    }
    form.save.set_visible(!ro);
    col.append(&form.save);
    form.update();

    let (w, form2, col2) = (win.clone(), Rc::downgrade(&form), col.clone());
    form.save.connect_clicked(move |_| {
        let Some(form) = form2.upgrade() else { return };
        let (changes, was) = (form.now.borrow().changes(&form.loaded), form.loaded.ratelimit_whitelist.clone().unwrap_or_default());
        let name = w.server().map(|s| s.name).unwrap_or_default();
        let (w2, col3) = (w.clone(), col2.clone());
        confirm(w.widget(), t("Apply DNS settings?"), &f("AdGuard Home on {server} restarts its DNS server with these settings. DNS can stop for a moment while it does.", &[("server", &name)]), t("Apply"), false, move || {
            let Some(api) = w2.client() else { return };
            let (w3, c4, changes, was) = (w2.clone(), col3.clone(), changes.clone(), was.clone());
            rt::spawn_local(async move {
                match rt::run(crate::logic::ops::apply_dns_server(api, changes, was)).await {
                    Ok(_) => {
                        w3.toast(t("DNS settings saved"));
                        load(&w3, &c4).await;
                    }
                    Err(e) => w3.toast_error(&e),
                }
            });
        });
    });
}
