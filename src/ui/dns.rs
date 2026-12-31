// SPDX-License-Identifier: GPL-3.0-only
//! Upstream DNS (DnsSettingsScreen.kt) and Query log and statistics (LogsStatsScreen.kt) of the active server.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;

use crate::api::models::{DnsSettings, RetentionConfig};
use crate::api::AghError;
use crate::i18n::{f, t};
use crate::logic::ops::{self, DnsEdit, UpstreamMode};
use crate::logic::syntax;
use crate::rt;
use crate::ui::widgets::*;
use crate::ui::window::Window;
use crate::ui::you::sub_page;

fn mode_label(m: UpstreamMode) -> (&'static str, &'static str) {
    match m {
        UpstreamMode::LoadBalance => (t("Load balancing"), t("One server at a time, the fastest ones more often")),
        UpstreamMode::Parallel => (t("Parallel requests"), t("Ask every server at once and use the first answer")),
        UpstreamMode::Fastest => (t("Fastest IP address"), t("Ask every server and pick the address that answers fastest; slower answers")),
    }
}

struct Form {
    upstreams: gtk::TextView,
    up_note: gtk::Label,
    fallback: gtk::TextView,
    fb_note: gtk::Label,
    bootstrap: gtk::TextView,
    bs_note: gtk::Label,
    private: gtk::TextView,
    pr_note: gtk::Label,
    use_private: adw::SwitchRow,
    mode: RefCell<UpstreamMode>,
    cache: adw::SwitchRow,
    size: adw::EntryRow,
    ttl_min: adw::EntryRow,
    ttl_max: adw::EntryRow,
    optimistic: adw::SwitchRow,
    number_note: gtk::Label,
    loaded: DnsSettings,
}

fn uint(s: &str) -> Option<i64> {
    s.trim().parse::<i64>().ok().filter(|n| (0..=4_294_967_295).contains(n))
}

impl Form {
    fn edit(&self) -> DnsEdit {
        DnsEdit {
            upstreams: syntax::upstream_lines(&text_of(&self.upstreams)),
            bootstrap: syntax::upstream_lines(&text_of(&self.bootstrap)),
            fallback: syntax::upstream_lines(&text_of(&self.fallback)),
            private_rdns: syntax::upstream_lines(&text_of(&self.private)),
            use_private_rdns: self.use_private.is_active(),
            mode: *self.mode.borrow(),
            cache_enabled: self.cache.is_active(),
            cache_size: uint(&self.size.text()).unwrap_or(0),
            ttl_min: uint(&self.ttl_min.text()).unwrap_or(0),
            ttl_max: uint(&self.ttl_max.text()).unwrap_or(0),
            optimistic: self.optimistic.is_active(),
        }
    }
    fn original(&self) -> DnsEdit {
        let d = &self.loaded;
        DnsEdit {
            upstreams: d.upstream_dns.clone(),
            bootstrap: d.bootstrap_dns.clone(),
            fallback: d.fallback_dns.clone(),
            private_rdns: d.local_ptr_upstreams.clone(),
            use_private_rdns: d.use_private_ptr_resolvers,
            mode: UpstreamMode::from(&d.upstream_mode),
            cache_enabled: d.cache_enabled.unwrap_or(d.cache_size > 0),
            cache_size: d.cache_size,
            ttl_min: d.cache_ttl_min,
            ttl_max: d.cache_ttl_max,
            optimistic: d.cache_optimistic,
        }
    }
    /// (servers fine, everything fine)
    fn check(&self, bootstrap_comments: bool) -> (bool, bool) {
        let from_file = !self.loaded.upstream_dns_file.trim().is_empty();
        let mut servers_ok = true;
        let lines = [
            (&self.upstreams, &self.up_note, true, true, t("Like 9.9.9.9, tls://dns.quad9.net or https://dns.quad9.net/dns-query. [/example.lan/]192.168.0.1 sends one domain to its own server.").to_string()),
            (&self.fallback, &self.fb_note, true, true, t("Used only when the upstream servers don't answer. Can be empty.").to_string()),
            (&self.bootstrap, &self.bs_note, false, bootstrap_comments, t("Plain IP addresses that look up the names of encrypted upstreams (like dns.quad9.net). Empty uses AdGuard Home's defaults.").to_string()),
            (&self.private, &self.pr_note, true, true, if self.loaded.default_local_ptr_upstreams.is_empty() { t("Empty uses your system's resolvers.").to_string() } else { f("Empty uses the default: {servers}", &[("servers", &self.loaded.default_local_ptr_upstreams.join(", "))]) }),
        ];
        for (i, (tv, note, domains, comments, hint)) in lines.into_iter().enumerate() {
            let text = text_of(tv);
            let bad = syntax::first_bad_upstream(&text, domains, comments);
            let empty = i == 0 && !from_file && syntax::upstream_entries(&syntax::upstream_lines(&text)).is_empty();
            if let Some(n) = bad {
                note.set_label(&f("Line {line} doesn't look like a DNS server address.", &[("line", &n)]));
                note.add_css_class("error");
                servers_ok = false;
            } else if empty {
                note.set_label(t("Add at least one upstream server."));
                note.add_css_class("error");
                servers_ok = false;
            } else {
                note.set_label(&hint);
                note.remove_css_class("error");
            }
        }
        let size = uint(&self.size.text());
        let (min, max) = (uint(&self.ttl_min.text()), uint(&self.ttl_max.text()));
        let above = matches!((min, max), (Some(a), Some(b)) if b > 0 && a > b);
        mark(&self.size, size.is_none() || (self.cache.is_active() && size == Some(0)));
        mark(&self.ttl_min, min.is_none() || above);
        mark(&self.ttl_max, max.is_none() || above);
        let msg = if size.is_none() || min.is_none() || max.is_none() {
            Some(t("Enter a whole number from 0 to 4294967295."))
        } else if self.cache.is_active() && size == Some(0) {
            Some(t("Give the cache a size above 0, or turn it off."))
        } else if above {
            Some(t("The minimum TTL can't be above the maximum."))
        } else {
            None
        };
        self.number_note.set_label(msg.unwrap_or(t("4194304 is 4 MB, AdGuard Home's default. 0 keeps the TTL the upstream gave.")));
        if msg.is_some() { self.number_note.add_css_class("error") } else { self.number_note.remove_css_class("error") }
        (servers_ok, servers_ok && msg.is_none())
    }
}

fn server_list(col: &gtk::Box, title: &str, lines: &[String]) -> (gtk::TextView, gtk::Label) {
    col.append(&label(title, &["heading"]));
    let (fr, tv) = text_area(&lines.join("\n"), true, 3);
    col.append(&fr);
    let note = label("", &["caption", "dim-label"]);
    col.append(&note);
    (tv, note)
}

pub fn dns_page(win: &Window) -> adw::NavigationPage {
    let col = column();
    col.append(&spinner());
    let page = sub_page(t("Upstream DNS"), &scrolled(&col));
    let w = win.clone();
    rt::spawn_local(async move { load_dns(&w, &col).await });
    page
}

async fn load_dns(win: &Window, col: &gtk::Box) {
    let Some(api) = win.client() else { return };
    let r = rt::run(async move { api.get::<DnsSettings>("dns_info", &[]).await }).await;
    clear(col);
    match r {
        Ok(d) => build_dns(win, col, d),
        Err(e) => {
            col.append(&empty("dialog-error-symbolic", t("Couldn't load the DNS settings"), &win.error_text(&e)));
            let (w, c) = (win.clone(), col.clone());
            col.append(&flat(t("Retry"), move |_| {
                w.ask_again();
                let (w2, c2) = (w.clone(), c.clone());
                rt::spawn_local(async move { load_dns(&w2, &c2).await });
            }));
        }
    }
}

fn build_dns(win: &Window, col: &gtk::Box, d: DnsSettings) {
    let ro = win.read_only();
    let version = win.server().map(|s| s.agh_version()).unwrap_or_else(|| crate::api::AghVersion::parse(""));
    col.append(&label(t("Where AdGuard Home sends the queries it doesn't block. One server per line; lines starting with # are comments."), &["dim-label"]));
    if ro {
        col.append(&label(t("This server is in read-only mode: you can look and test, but not change anything."), &["warn"]));
    }
    if !d.upstream_dns_file.trim().is_empty() {
        col.append(&label(&f("AdGuard Home reads its upstream servers from {file} on the server, so this list isn't used.", &[("file", &d.upstream_dns_file)]), &["warn", "caption"]));
    }
    let g = group(None, None);
    let w = win.clone();
    g.add(&nav_row(t("DNS server settings"), Some(t("How blocked names are answered, rate limit, DNSSEC and client subnet")), Some("emblem-system-symbolic"), move || w.push(&crate::ui::dns_server::page(&w))));
    col.append(&g);
    let (upstreams, up_note) = server_list(col, t("Upstream DNS servers"), &d.upstream_dns);
    let mode_group = group(None, None);
    let mode_sub = label("", &["caption", "dim-label"]);
    let form_cell: Rc<RefCell<Option<Rc<Form>>>> = Rc::new(RefCell::new(None));
    let ms = mode_sub.clone();
    let fc = form_cell.clone();
    let refresh_cell: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let rc2 = refresh_cell.clone();
    let mode = UpstreamMode::from(&d.upstream_mode);
    mode_group.add(&choice_row(t("Upstream mode"), UpstreamMode::ALL.iter().map(|m| (*m, mode_label(*m).0.to_string())).collect(), Some(mode), Some("mail-send-receive-symbolic"), move |m| {
        ms.set_label(mode_label(m).1);
        let f = fc.borrow().clone();
        if let Some(f) = &f {
            f.mode.replace(m);
        }
        if let Some(r) = rc2.borrow().clone() {
            r();
        }
    }));
    mode_sub.set_label(mode_label(mode).1);
    col.append(&mode_group);
    col.append(&mode_sub);
    let (fallback, fb_note) = server_list(col, t("Fallback DNS servers"), &d.fallback_dns);
    let (bootstrap, bs_note) = server_list(col, t("Bootstrap DNS servers"), &d.bootstrap_dns);
    let g = group(Some(t("Private reverse DNS servers")), None);
    let use_private = adw::SwitchRow::builder().title(t("Use private reverse DNS resolvers")).subtitle(t("Look up names of devices on your network (PTR queries for private addresses)")).active(d.use_private_ptr_resolvers).build();
    g.add(&use_private);
    col.append(&g);
    let (private, pr_note) = server_list(col, t("Private reverse DNS servers"), &d.local_ptr_upstreams);
    let g = group(Some(t("Cache")), None);
    let cache = adw::SwitchRow::builder().title(t("DNS cache")).subtitle(t("Answer repeated queries from memory")).active(d.cache_enabled.unwrap_or(d.cache_size > 0)).build();
    let size = adw::EntryRow::builder().title(t("Cache size (bytes)")).text(d.cache_size.to_string()).input_purpose(gtk::InputPurpose::Digits).build();
    crate::ui::hint::fits(&size);
    let ttl_min = adw::EntryRow::builder().title(t("Minimum TTL (seconds)")).text(d.cache_ttl_min.to_string()).input_purpose(gtk::InputPurpose::Digits).build();
    crate::ui::hint::fits(&ttl_min);
    let ttl_max = adw::EntryRow::builder().title(t("Maximum TTL (seconds)")).text(d.cache_ttl_max.to_string()).input_purpose(gtk::InputPurpose::Digits).build();
    crate::ui::hint::fits(&ttl_max);
    let optimistic = adw::SwitchRow::builder().title(t("Optimistic caching")).subtitle(t("Answer from the cache even after an entry expired, and refresh it in the background")).active(d.cache_optimistic).build();
    for r in [cache.upcast_ref::<gtk::Widget>(), size.upcast_ref(), ttl_min.upcast_ref(), ttl_max.upcast_ref(), optimistic.upcast_ref()] {
        g.add(r);
    }
    let number_note = label("", &["caption", "dim-label"]);
    g.add(&number_note);
    col.append(&g);
    let form = Rc::new(Form { upstreams, up_note, fallback, fb_note, bootstrap, bs_note, private, pr_note, use_private, mode: RefCell::new(mode), cache, size, ttl_min, ttl_max, optimistic, number_note, loaded: d });
    form_cell.replace(Some(form.clone()));
    let results = vbox(0);
    let test = button(t("Test upstreams"), Some("network-transmit-receive-symbolic"), |_| {});
    test.set_halign(gtk::Align::Start);
    col.append(&test);
    col.append(&results);
    let save = pill(t("Save changes"), true, |_| {});
    save.set_visible(!ro);
    col.append(&save);
    let bc = version.bootstrap_comments();
    let refresh_buttons: Rc<dyn Fn()> = {
        let (form, test, save) = (form.clone(), test.clone(), save.clone());
        Rc::new(move || {
            let (servers_ok, all_ok) = form.check(bc);
            test.set_sensitive(servers_ok);
            save.set_sensitive(all_ok && form.edit() != form.original());
        })
    };
    refresh_buttons();
    for tv in [&form.upstreams, &form.fallback, &form.bootstrap, &form.private] {
        // The buffer isn't a widget (release.rs doesn't drop its handlers): it holds the check only weakly.
        let r = crate::ui::release::tie(tv, refresh_buttons.clone());
        tv.buffer().connect_changed(move |_| {
            if let Some(r) = r.upgrade() {
                r();
            }
        });
    }
    for e in [&form.size, &form.ttl_min, &form.ttl_max] {
        let r = refresh_buttons.clone();
        e.connect_changed(move |_| r());
    }
    for s in [&form.use_private, &form.cache, &form.optimistic] {
        let r = refresh_buttons.clone();
        s.connect_active_notify(move |_| r());
    }
    refresh_cell.replace(Some(refresh_buttons.clone()));
    // The closure holds itself through refresh_cell: let go of it when the screen closes (release.rs).
    crate::ui::release::on_close(&mode_group, { let c = refresh_cell.clone(); move || drop(c.take()) });
    {
        let (w, form, results) = (win.clone(), form.clone(), results.clone());
        test.connect_clicked(move |b| {
            let Some(api) = w.client() else { return };
            b.set_sensitive(false);
            b.set_label(t("Testing…"));
            let (w2, results2, b2, e) = (w.clone(), results.clone(), b.clone(), form.edit());
            rt::spawn_local(async move {
                let r = rt::run(ops::test_dns(api, e)).await;
                b2.set_sensitive(true);
                b2.set_label(t("Test upstreams"));
                clear(&results2);
                match r {
                    Ok(list) => {
                        let g = group(Some(t("Test results")), Some(t("AdGuard Home tried each server with the settings as typed above (not saved yet).")));
                        if list.is_empty() {
                            g.add(&row(t("AdGuard Home didn't test any server."), None, None));
                        }
                        for x in list {
                            g.add(&row_tinted(&x.server, Some(if x.ok { t("Works") } else { &x.message }), if x.ok { "object-select-symbolic" } else { "dialog-error-symbolic" }, if x.ok { "ok" } else { "error" }));
                        }
                        results2.append(&g);
                    }
                    Err(e) => w2.toast_error(&e),
                }
            });
        });
    }
    {
        let (w, form, col2) = (win.clone(), form.clone(), col.clone());
        save.connect_clicked(move |_| {
            let name = w.server().map(|s| s.name).unwrap_or_default();
            let (w2, form2, col3) = (w.clone(), form.clone(), col2.clone());
            confirm(w.widget(), t("Apply DNS settings?"), &f("AdGuard Home on {server} restarts its DNS server with these settings. DNS can stop for a moment while it does, and every device on your network uses the new servers.", &[("server", &name)]), t("Apply"), false, move || {
                let Some(api) = w2.client() else { return };
                let (w3, c4, e, was) = (w2.clone(), col3.clone(), form2.edit(), form2.original());
                rt::spawn_local(async move {
                    match rt::run(ops::apply_dns(api, e, was)).await {
                        Ok(_) => {
                            w3.toast(t("DNS settings saved"));
                            if let Some(f) = w3.hooks().overview_refresh.clone() {
                                f();
                            }
                            load_dns(&w3, &c4).await;
                        }
                        Err(e) => w3.toast_error(&e),
                    }
                });
            });
        });
    }
}

// ---------- Query log and statistics ----------

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
const QUERY_LOG_RETENTION: [i64; 5] = [6 * HOUR, DAY, 7 * DAY, 30 * DAY, 90 * DAY];
const STATS_RETENTION: [i64; 4] = [DAY, 7 * DAY, 30 * DAY, 90 * DAY];

fn choices(base: &[i64], current: i64) -> Vec<(i64, String)> {
    let mut v: Vec<i64> = base.to_vec();
    if current > 0 && !v.contains(&current) {
        v.push(current);
        v.sort();
    }
    let opts: Vec<(i64, String)> = v.into_iter().map(|ms| (ms, crate::ui::fmt::retention(ms))).collect();
    let cur_label = opts.iter().find(|o| o.0 == current).map(|o| o.1.clone());
    opts.into_iter().filter(|o| o.0 == current || Some(&o.1) != cur_label.as_ref()).collect()
}

pub fn logs_page(win: &Window) -> adw::NavigationPage {
    let col = column();
    col.append(&spinner());
    let page = sub_page(t("Query log and statistics"), &scrolled(&col));
    let w = win.clone();
    rt::spawn_local(async move { load_logs(&w, &col).await });
    page
}

async fn load_logs(win: &Window, col: &gtk::Box) {
    let Some(api) = win.client() else { return };
    let r = rt::run(async move {
        let l: RetentionConfig = api.get("querylog/config", &[]).await?;
        let s: RetentionConfig = api.get("stats/config", &[]).await?;
        Ok::<_, AghError>((l, s))
    })
    .await;
    clear(col);
    match r {
        Ok((l, s)) => build_logs(win, col, l, s),
        Err(e) => {
            col.append(&empty("dialog-error-symbolic", t("Couldn't load the DNS settings"), &win.error_text(&e)));
            let (w, c) = (win.clone(), col.clone());
            col.append(&flat(t("Retry"), move |_| {
                w.ask_again();
                let (w2, c2) = (w.clone(), c.clone());
                rt::spawn_local(async move { load_logs(&w2, &c2).await });
            }));
        }
    }
}

fn change<F, Fut>(win: &Window, col: &gtk::Box, done: &'static str, f: F)
where
    F: FnOnce(crate::api::AghClient) -> Fut + 'static,
    Fut: std::future::Future<Output = Result<(), AghError>> + Send + 'static,
{
    let Some(api) = win.client() else { return };
    let (w, c) = (win.clone(), col.clone());
    rt::spawn_local(async move {
        match rt::run(f(api)).await {
            Ok(_) => w.toast(done),
            Err(e) => w.toast_error(&e),
        }
        load_logs(&w, &c).await;
    });
}

fn build_logs(win: &Window, col: &gtk::Box, l: RetentionConfig, s: RetentionConfig) {
    let ro = win.read_only();
    let state = |on: bool| if on { t("On") } else { t("Off") };
    if ro {
        col.append(&label(t("This server is in read-only mode: you can look and test, but not change anything."), &["dim-label"]));
    }
    let g = group(Some(t("Query log")), Some(t("Changes apply right away. A shorter time removes older entries.")));
    if ro {
        g.add(&row(t("Keep a query log"), Some(state(l.enabled)), Some("document-open-recent-symbolic")));
        g.add(&row(t("Keep queries for"), Some(&crate::ui::fmt::retention(l.interval)), Some("alarm-symbolic")));
        g.add(&row(t("Anonymise client IP addresses"), Some(state(l.anonymize_client_ip)), Some("view-conceal-symbolic")));
    } else {
        let (w, c) = (win.clone(), col.clone());
        g.add(&switch_row(t("Keep a query log"), Some(t("Record every DNS query, for the Queries tab")), Some("document-open-recent-symbolic"), l.enabled, move |on| {
            change(&w, &c, t("Saved"), move |a| ops::set_retention(a, "querylog", Some(on), None, None));
        }));
        let (w, c, lc) = (win.clone(), col.clone(), l.clone());
        g.add(&choice_row(t("Keep queries for"), choices(&QUERY_LOG_RETENTION, l.interval), Some(l.interval), Some("alarm-symbolic"), move |ms| {
            if ms != lc.interval {
                change(&w, &c, t("Saved"), move |a| ops::set_retention(a, "querylog", None, Some(ms), None));
            }
        }));
        let (w, c) = (win.clone(), col.clone());
        g.add(&switch_row(t("Anonymise client IP addresses"), Some(t("Store only part of each address in the log and statistics")), Some("view-conceal-symbolic"), l.anonymize_client_ip, move |on| {
            change(&w, &c, t("Saved"), move |a| ops::set_retention(a, "querylog", None, None, Some(on)));
        }));
        let (w, c) = (win.clone(), col.clone());
        g.add(&danger_row(t("Clear query log"), Some(t("Remove every entry from the server's query log")), "user-trash-symbolic", move || {
            let name = w.server().map(|s| s.name).unwrap_or_default();
            let (w2, c2) = (w.clone(), c.clone());
            confirm(w.widget(), t("Clear the query log?"), &f("Every query AdGuard Home on {server} logged so far is removed for good. Logging carries on.", &[("server", &name)]), t("Clear"), true, move || {
                change(&w2, &c2, t("Query log cleared"), |a| async move { a.post("querylog_clear", None).await.map(|_| ()) });
            });
        }));
    }
    col.append(&g);
    let g = group(Some(t("Statistics")), None);
    if ro {
        g.add(&row(t("Keep statistics"), Some(state(s.enabled)), Some("x-office-spreadsheet-symbolic")));
        g.add(&row(t("Keep statistics for"), Some(&crate::ui::fmt::retention(s.interval)), Some("alarm-symbolic")));
    } else {
        let (w, c) = (win.clone(), col.clone());
        g.add(&switch_row(t("Keep statistics"), Some(t("Count queries and blocks, for the Overview")), Some("x-office-spreadsheet-symbolic"), s.enabled, move |on| {
            change(&w, &c, t("Saved"), move |a| ops::set_retention(a, "stats", Some(on), None, None));
        }));
        let (w, c, sc) = (win.clone(), col.clone(), s.clone());
        g.add(&choice_row(t("Keep statistics for"), choices(&STATS_RETENTION, s.interval), Some(s.interval), Some("alarm-symbolic"), move |ms| {
            if ms != sc.interval {
                change(&w, &c, t("Saved"), move |a| ops::set_retention(a, "stats", None, Some(ms), None));
            }
        }));
        let (w, c) = (win.clone(), col.clone());
        g.add(&danger_row(t("Reset statistics"), Some(t("Set every number and top list on the server back to zero")), "view-refresh-symbolic", move || {
            let name = w.server().map(|s| s.name).unwrap_or_default();
            let (w2, c2) = (w.clone(), c.clone());
            confirm(w.widget(), t("Reset statistics?"), &f("All statistics of AdGuard Home on {server} go back to zero for good, including the top domains and clients.", &[("server", &name)]), t("Reset statistics"), true, move || {
                let w3 = w2.clone();
                change(&w2, &c2, t("Statistics reset"), |a| async move { a.post("stats_reset", None).await.map(|_| ()) });
                if let Some(f) = w3.hooks().overview_refresh.clone() {
                    f();
                }
            });
        }));
    }
    col.append(&g);
}
