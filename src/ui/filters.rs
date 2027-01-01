// SPDX-License-Identifier: GPL-3.0-only
//! The Filters tab (FiltersScreen.kt and its sections): blocklists and allowlists, the custom rules
//! editor, blocked services with a pause schedule, DNS rewrites, and safe browsing, parental control
//! and safe search. Every change is followed by reading the section again.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use serde_json::json;

use crate::api::models::*;
use crate::api::{AghClient, AghError};
use crate::i18n::{f, plural, t};
use crate::logic::known_lists::{self, Category};
use crate::logic::ops;
use crate::logic::syntax::{self, HintKind, LineKind};
use crate::rt;
use crate::ui::number;
use crate::ui::widgets::*;
use crate::ui::{fit, fmt, window::Window};

#[derive(Clone)]
struct Draft {
    server: String,
    text: String,
    /// The server's rules when the edit began: saving is only safe while they're still these. None: the ones shown next.
    from: Option<Vec<String>>,
}

thread_local! {
    /// Unsaved edits of the custom rules, kept while switching tabs.
    static DRAFT: RefCell<Option<Draft>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, PartialEq)]
enum Section {
    Lists,
    Rules,
    Services,
    Rewrites,
    Protection,
}

struct View {
    win: Window,
    content: gtk::Box,
    section: Cell<Section>,
    busy: Cell<bool>,
    /// The open section couldn't be loaded.
    failed: Cell<bool>,
}

pub fn view(win: &Window) -> gtk::Widget {
    let outer = vbox(4);
    let content = vbox(0);
    content.set_vexpand(true);
    let v = Rc::new(View { win: win.clone(), content, section: Cell::new(Section::Lists), busy: Cell::new(false), failed: Cell::new(false) });
    let start = match crate::hook!("ADCTRL_SECTION").as_deref() {
        Ok("rules") => Section::Rules,
        Ok("services") => Section::Services,
        Ok("rewrites") => Section::Rewrites,
        Ok("protection") => Section::Protection,
        _ => Section::Lists,
    };
    v.section.set(start);
    let v2 = v.clone();
    let tabs = chips(
        vec![(Section::Lists, t("Lists").to_string()), (Section::Rules, t("Custom rules").into()), (Section::Services, t("Services").into()), (Section::Rewrites, t("Rewrites").into()), (Section::Protection, t("Protection").into())],
        Some(start),
        move |s| {
            v2.section.set(s);
            load(&v2);
        },
    );
    tabs.set_margin_top(4);
    // A scrollable tab row (PrimaryScrollableTabRow): the open section in the accent, underlined.
    tabs.add_css_class("section-tabs");
    crate::ui::room::only_with(win.widget(), &tabs);
    outer.append(&tabs);
    outer.append(&v.content);
    let v3 = v.clone();
    win.on_back(&outer, move || {
        if v3.failed.get() {
            load(&v3);
        }
    });
    let v3 = v.clone();
    let loaded = Rc::new(Cell::new(false));
    outer.connect_map(move |_| {
        if !loaded.replace(true) {
            load(&v3);
        }
    });
    outer.upcast()
}

fn api(v: &View) -> Option<AghClient> {
    v.win.client()
}

fn loading(v: &View) {
    clear(&v.content);
    v.content.append(&spinner());
}

fn failed(v: &View, e: &AghError) {
    clear(&v.content);
    v.failed.set(true);
    v.win.report_error(e);
    show(v, &empty("adctrl-filters-symbolic", t("Couldn't load this"), &v.win.error_text(e)));
}

/// A section in the list of the page, below what is wrong with the connection.
fn show(v: &View, section: &impl IsA<gtk::Widget>) {
    let body = vbox(0);
    body.append(&crate::ui::overview::notice(&v.win));
    body.append(section);
    v.content.append(&scrolled(&body));
}

fn load(v: &Rc<View>) {
    let Some(api) = api(v) else { return };
    v.failed.set(false);
    loading(v);
    let v = v.clone();
    let section = v.section.get();
    rt::spawn_local(async move {
        match section {
            Section::Lists | Section::Rules => match rt::run(async move { api.get_all_of::<FilteringStatus>("filtering/status", &["user_rules"]).await }).await {
                Ok(fs) if v.section.get() == section => {
                    v.win.check_again();
                    if section == Section::Lists {
                        render_lists(&v, fs)
                    } else {
                        render_rules(&v, fs)
                    }
                }
                Ok(_) => {}
                Err(e) => failed(&v, &e),
            },
            Section::Services => {
                let r = rt::run(async move {
                    let all: BlockedServicesAll = api.get("blocked_services/all", &[]).await?;
                    let cfg: BlockedServicesConfig = api.get_all_of("blocked_services/get", &["ids"]).await?;
                    Ok::<_, AghError>((all, cfg))
                })
                .await;
                match r {
                    Ok((all, cfg)) if v.section.get() == section => {
                        v.win.check_again();
                        let mut s = all.blocked_services;
                        s.sort_by_key(|x| x.name.to_lowercase());
                        render_services(&v, s, cfg);
                    }
                    Ok(_) => {}
                    Err(e) => failed(&v, &e),
                }
            }
            Section::Rewrites => {
                let r = rt::run(async move {
                    let list: Vec<Rewrite> = crate::api::client::decode(api.get_value("rewrite/list", &[]).await?)?;
                    let enabled = if api.version().rewrite_toggle() { api.get::<EnabledStatus>("rewrite/settings", &[]).await.ok().map(|e| e.enabled) } else { None };
                    Ok::<_, AghError>((list, enabled, api.version().rewrite_toggle()))
                })
                .await;
                match r {
                    Ok((l, e, can)) if v.section.get() == section => {
                        v.win.check_again();
                        render_rewrites(&v, l, e, can)
                    }
                    Ok(_) => {}
                    Err(e) => failed(&v, &e),
                }
            }
            Section::Protection => {
                let r = rt::run(async move {
                    let sb = api.get::<EnabledStatus>("safebrowsing/status", &[]).await?.enabled;
                    let pc = api.get::<EnabledStatus>("parental/status", &[]).await?.enabled;
                    let ss: SafeSearch = api.get("safesearch/status", &[]).await?;
                    Ok::<_, AghError>((sb, pc, ss))
                })
                .await;
                match r {
                    Ok((sb, pc, ss)) if v.section.get() == section => {
                        v.win.check_again();
                        render_protection(&v, sb, pc, ss)
                    }
                    Ok(_) => {}
                    Err(e) => failed(&v, &e),
                }
            }
        }
    });
}

/// Sends a change, shows [success] or what went wrong, then reloads the section.
fn act<F, Fut>(v: &Rc<View>, success: Option<String>, change: F)
where
    F: FnOnce(AghClient) -> Fut + 'static,
    Fut: std::future::Future<Output = Result<String, AghError>> + Send + 'static,
{
    let Some(api) = api(v) else { return };
    v.busy.set(true);
    let v = v.clone();
    rt::spawn_local(async move {
        let fut = change(api);
        let r = rt::run(fut).await;
        v.busy.set(false);
        match r {
            Ok(msg) => {
                if let Some(s) = success {
                    v.win.toast(&s);
                } else if !msg.is_empty() {
                    v.win.toast(&msg);
                }
            }
            Err(e) => v.win.toast_error(&e),
        }
        load(&v);
    });
}

// ---------- Lists ----------

const INTERVALS: [i64; 6] = [0, 1, 12, 24, 72, 168];

fn interval_label(h: i64) -> String {
    match h {
        0 => t("Never").into(),
        1 => t("Every hour").into(),
        24 => t("Every day").into(),
        72 => t("Every 3 days").into(),
        168 => t("Every week").into(),
        _ => plural(h, "Every hour", "Every {n} hours", &[]),
    }
}

fn render_lists(v: &Rc<View>, fs: FilteringStatus) {
    clear(&v.content);
    let col = column();
    let ro = v.win.read_only();
    let g = group(None, None);
    if !ro {
        let v2 = v.clone();
        g.add(&switch_row(t("Filtering"), Some(t("Use blocklists, allowlists and custom rules")), Some("adctrl-filters-symbolic"), fs.enabled, move |on| {
            if on {
                act(&v2, None, move |a| async move { ops::set_filtering(a, Some(true), None).await.map(|_| String::new()) });
            } else {
                let v3 = v2.clone();
                confirm(v2.win.widget(), t("Turn off filtering?"), t("AdGuard Home stops using every blocklist, allowlist and custom rule until you turn it back on. Blocked services, safe browsing and parental control keep working."), t("Turn off"), true, move || {
                    act(&v3, None, move |a| async move { ops::set_filtering(a, Some(false), None).await.map(|_| String::new()) });
                });
                load(&v2);
            }
        }));
        let mut opts: Vec<(i64, String)> = INTERVALS.iter().map(|h| (*h, interval_label(*h))).collect();
        if !INTERVALS.contains(&fs.interval) {
            opts.push((fs.interval, interval_label(fs.interval)));
        }
        let v2 = v.clone();
        g.add(&choice_row(t("Update lists"), opts, Some(fs.interval), Some("alarm-symbolic"), move |h| {
            act(&v2, None, move |a| async move { ops::set_filtering(a, None, Some(h)).await.map(|_| String::new()) });
        }));
        let v2 = v.clone();
        g.add(&action_row(t("Update lists now"), Some(t("Download every blocklist and allowlist again")), Some("view-refresh-symbolic"), move || {
            if v2.busy.get() {
                return;
            }
            act(&v2, None, move |a| async move {
                let mut n = 0i64;
                for allow in [false, true] {
                    let r = a.post("filtering/refresh", Some(json!({"whitelist": allow}))).await?;
                    n += r.get("updated").and_then(|x| x.as_i64()).unwrap_or(0);
                }
                Ok(plural(n, "{n} list updated", "{n} lists updated", &[]))
            });
        }));
    } else {
        g.add(&row(if fs.enabled { t("Filtering is on") } else { t("Filtering is off") }, Some(&interval_label(fs.interval)), Some("adctrl-filters-symbolic")));
    }
    col.append(&g);
    let existing: Vec<String> = fs.filters.iter().chain(fs.whitelist_filters.iter()).map(|l| l.url.clone()).collect();
    for (allow, lists) in [(false, &fs.filters), (true, &fs.whitelist_filters)] {
        let head = hbox(8);
        let hl = label(&format!("{} · {}", if allow { t("Allowlists") } else { t("Blocklists") }, lists.len()), &["section-label"]);
        hl.set_hexpand(true);
        // The button beside it is short, because its full name doesn't fit in French and German. Large text: no word is broken,
        // the button stands below when there is no room beside.
        hl.set_wrap(true);
        hl.set_wrap_mode(gtk::pango::WrapMode::Word);
        hl.set_natural_wrap_mode(gtk::NaturalWrapMode::None);
        head.append(&hl);
        if !ro {
            let (v2, ex) = (v.clone(), existing.clone());
            let add = button(t("Add"), Some("list-add-symbolic"), move |_| list_sheet(&v2, None, allow, ex.clone()));
            add.set_tooltip_text(Some(if allow { t("Add allowlist") } else { t("Add blocklist") }));
            let mut w = add.child();
            while let Some(x) = w {
                if let Some(l) = x.downcast_ref::<gtk::Label>() {
                    l.set_wrap(false);
                }
                w = x.last_child();
            }
            head.append(&add);
            fit::row(&head);
        }
        col.append(&head);
        if lists.is_empty() {
            col.append(&label(if allow { t("No allowlists. Allowlists unblock everything they list.") } else { t("No blocklists yet.") }, &["dim-label"]));
            continue;
        }
        let lb = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
        for l in lists.iter() {
            let updated = crate::logic::attention::last_updated_ms(l);
            let failing = l.enabled && (l.rules_count == 0 || updated.is_none());
            let mut sub = vec![];
            if !l.name.trim().is_empty() {
                sub.push(l.url.clone());
            }
            sub.push(format!(
                "{} · {}",
                plural(l.rules_count.max(0), "{count} rule", "{count} rules", &[("count", &fmt::count(l.rules_count))]),
                updated.map(|u| f("updated {when}", &[("when", &fmt::relative_time(u))])).unwrap_or_else(|| t("never downloaded").into())
            ));
            let (icon, class) = if failing {
                ("dialog-warning-symbolic", "warn")
            } else if !l.enabled {
                (if allow { "adctrl-allow-symbolic" } else { "adctrl-block-symbolic" }, "dim-label")
            } else if allow {
                ("adctrl-allow-symbolic", "ok")
            } else {
                ("adctrl-block-symbolic", "accent")
            };
            let r = row_tinted(if l.name.trim().is_empty() { &l.url } else { &l.name }, Some(&sub.join("\n")), icon, class);
            if !ro {
                let sw = gtk::Switch::builder().active(l.enabled).valign(gtk::Align::Center).build();
                let (v2, list) = (v.clone(), l.clone());
                sw.connect_state_set(move |_, on| {
                    let url = list.url.clone();
                    act(&v2, None, move |a| async move { ops::set_list(a, url, allow, Some(on), None, None).await.map(|_| String::new()) });
                    glib::Propagation::Proceed
                });
                r.add_suffix(&sw);
                r.set_activatable(true);
                let (v2, list, ex) = (v.clone(), l.clone(), existing.clone());
                r.connect_activated(move |_| list_sheet(&v2, Some(list.clone()), allow, ex.clone()));
            }
            lb.append(&r);
        }
        col.append(&lb);
    }
    col.append(&label(t("Tap a list to rename it, change its address or remove it. The switch turns it on or off."), &["dim-label", "caption"]));
    show(v, &col);
}

/// Add a list (from the built-in picks or your own address) or change one.
fn list_sheet(v: &Rc<View>, list: Option<FilterList>, allow: bool, existing: Vec<String>) {
    let b = vbox(12);
    b.set_margin_start(16);
    b.set_margin_end(16);
    b.set_margin_bottom(20);
    let fields = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
    let name = entry_row(t("Name"), list.as_ref().map(|l| l.name.as_str()).unwrap_or(""));
    let url = entry_row(t("Address"), list.as_ref().map(|l| l.url.as_str()).unwrap_or(""));
    url.set_input_purpose(gtk::InputPurpose::Url);
    fields.append(&name);
    fields.append(&url);
    let enabled = adw::SwitchRow::builder().title(t("On")).active(list.as_ref().map(|l| l.enabled).unwrap_or(true)).visible(list.is_some()).build();
    fields.append(&enabled);
    b.append(&fields);
    let note = label("", &["caption", "error"]);
    b.append(&note);
    let dialog: Rc<RefCell<Option<adw::Dialog>>> = Rc::new(RefCell::new(None));
    let save = pill(if list.is_none() { t("Add list") } else { t("Save changes") }, true, {
        let (v, list, name, url, enabled, dialog) = (v.clone(), list.clone(), name.clone(), url.clone(), enabled.clone(), dialog.clone());
        move |_| {
            let u = url.text().trim().to_string();
            let n = if name.text().trim().is_empty() { u.clone() } else { name.text().trim().to_string() };
            let on = enabled.is_active();
            let d = dialog.borrow().clone();
            if let Some(d) = &d {
                d.close();
            }
            match list.clone() {
                None => act(&v, None, move |a| async move { a.post("filtering/add_url", Some(json!({"name": n, "url": u, "whitelist": allow}))).await.map(|_| String::new()) }),
                Some(l) => act(&v, None, move |a| async move { ops::set_list(a, l.url, allow, (on != l.enabled).then_some(on), (n != l.name).then_some(n), Some(u)).await.map(|_| String::new()) }),
            }
        }
    });
    let check = {
        let (url, note, save, existing, is_new) = (url.clone(), note.clone(), save.clone(), existing.clone(), list.is_none());
        move || {
            let u = url.text().trim().to_string();
            let ok = u.starts_with("https://") || u.starts_with("http://") || u.starts_with('/');
            let dup = is_new && existing.contains(&u);
            note.set_label(if dup { t("This list is already added.") } else if !u.is_empty() && !ok { t("Use an http:// or https:// address, or a file path on the server.") } else { "" });
            mark(&url, !u.is_empty() && (!ok || dup));
            save.set_sensitive(ok && !dup);
        }
    };
    check();
    let c2 = check.clone();
    url.connect_changed(move |_| c2());
    b.append(&save);
    if let Some(l) = list.clone() {
        let (v2, d2) = (v.clone(), dialog.clone());
        let rm = flat(t("Remove list"), move |_| {
            let d = d2.borrow().clone();
            if let Some(d) = &d {
                d.close();
            }
            let (v3, l2) = (v2.clone(), l.clone());
            let title = f("Remove {name}?", &[("name", &if l.name.trim().is_empty() { l.url.clone() } else { l.name.clone() })]);
            confirm(v2.win.widget(), &title, if allow { t("Its rules stop allowing anything, so what it unblocked may be blocked again.") } else { t("Its rules stop blocking anything. You can add it again later.") }, t("Remove"), true, move || {
                let l3 = l2.clone();
                act(&v3, None, move |a| async move { a.post("filtering/remove_url", Some(json!({"url": l3.url, "whitelist": allow}))).await.map(|_| String::new()) });
            });
        });
        rm.add_css_class("error");
        b.append(&rm);
    }
    if list.is_none() && !allow {
        b.append(&label(t("Or pick a well-known list"), &["heading"]));
        b.append(&label(t("These come with AdCtrl, from AdGuard Home's own vetted list. Tap one to fill in its name and address."), &["dim-label", "caption"]));
        let picks = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
        let fill = {
            let (picks, name, url, existing) = (picks.clone(), name.clone(), url.clone(), existing.clone());
            move |cat: Category| {
                while let Some(c) = picks.first_child() {
                    picks.remove(&c);
                    crate::ui::release::removed(&c);
                }
                for k in known_lists::ALL.iter().filter(|k| k.category == cat) {
                    let u = k.url();
                    let added = existing.contains(&u);
                    let r = row(k.name, Some(u.rsplit('/').next().unwrap_or("")), None);
                    if added {
                        let i = gtk::Image::from_icon_name("object-select-symbolic");
                        i.add_css_class("ok");
                        i.set_tooltip_text(Some(t("Already added")));
                        r.add_suffix(&i);
                        r.add_css_class("dim-label");
                    } else {
                        r.set_activatable(true);
                        let (n, uu, nm) = (name.clone(), url.clone(), k.name);
                        r.connect_activated(move |_| {
                            n.set_text(nm);
                            uu.set_text(&u);
                        });
                    }
                    picks.append(&r);
                }
            }
        };
        fill(Category::General);
        b.append(&chips(vec![(Category::General, t("General").to_string()), (Category::Security, t("Security").into()), (Category::Other, t("Other").into())], Some(Category::General), fill));
        b.append(&picks);
    }
    let title = if list.is_some() { t("Change list") } else if allow { t("Add allowlist") } else { t("Add blocklist") };
    dialog.replace(Some(sheet(v.win.widget(), title, &b)));
}

// ---------- Custom rules ----------

fn tag(buf: &gtk::TextBuffer, name: &str, class_color: &str) {
    let tag = gtk::TextTag::new(Some(name));
    // Colours follow the theme: read them from a styled label.
    let l = gtk::Label::new(None);
    l.add_css_class(class_color);
    tag.set_foreground_rgba(Some(&l.color()));
    buf.tag_table().add(&tag);
}

fn highlight(buf: &gtk::TextBuffer, search: &str) {
    let (s, e) = buf.bounds();
    buf.remove_all_tags(&s, &e);
    let text = buf.text(&s, &e, false).to_string();
    for (i, line) in text.split('\n').enumerate() {
        let Some(start) = buf.iter_at_line(i as i32) else { continue };
        let mut end = start;
        end.forward_to_line_end();
        let k = syntax::kind(line);
        let name = match k {
            LineKind::Comment => Some("comment"),
            LineKind::Allow => Some("allow"),
            LineKind::Hosts => Some("hosts"),
            _ => None,
        };
        if let Some(n) = name {
            buf.apply_tag_by_name(n, &start, &end);
        }
        if matches!(k, LineKind::Block | LineKind::Allow) {
            if let Some(d) = line.find('$') {
                let ms = buf.iter_at_line_offset(i as i32, line[..d].chars().count() as i32).unwrap_or(start);
                buf.apply_tag_by_name("modifier", &ms, &end);
            }
            let t0 = line.trim_start();
            let lead = line.len() - t0.len();
            let body_off = lead + if t0.starts_with("@@") { 2 } else { 0 };
            let body = &line[body_off..];
            for anchor in ["||", "|"] {
                if body.starts_with(anchor) {
                    let a = buf.iter_at_line_offset(i as i32, line[..body_off].chars().count() as i32).unwrap_or(start);
                    let mut b = a;
                    b.forward_chars(anchor.len() as i32);
                    buf.apply_tag_by_name("anchor", &a, &b);
                    break;
                }
            }
            let pat_end = line.find('$').unwrap_or(line.len());
            if line[..pat_end].ends_with('^') {
                let off = line[..pat_end - 1].chars().count() as i32;
                if let Some(a) = buf.iter_at_line_offset(i as i32, off) {
                    let mut b = a;
                    b.forward_char();
                    buf.apply_tag_by_name("anchor", &a, &b);
                }
            }
        }
    }
    if !search.is_empty() {
        let mut it = buf.start_iter();
        while let Some((a, b)) = it.forward_search(search, gtk::TextSearchFlags::CASE_INSENSITIVE, None) {
            buf.apply_tag_by_name("match", &a, &b);
            it = b;
        }
    }
}

fn hint_text(h: &syntax::RuleHint) -> String {
    match h.kind {
        HintKind::HasScheme => t("DNS filtering only sees host names, not addresses with http:// or https://.").into(),
        HintKind::HasPath => t("DNS filtering can't block a path, only a whole host name.").into(),
        HintKind::LeadingWildcard => t("To cover a domain and its subdomains, use ||example.com^ instead of *.example.com.").into(),
        HintKind::MissingSeparator => t("Without ^ at the end this also matches longer names, like example.com.other.net.").into(),
        HintKind::Cosmetic => t("This is a browser element-hiding rule; AdGuard Home ignores it.").into(),
        HintKind::Empty => t("This rule doesn't name anything to match.").into(),
        HintKind::Duplicate => f("Same as line {line}.", &[("line", &h.text)]),
        HintKind::Spaces => t("Adblock-style rules can't contain spaces.").into(),
    }
}

fn render_rules(v: &Rc<View>, fs: FilteringStatus) {
    clear(&v.content);
    let ro = v.win.read_only();
    let saved = fs.user_rules.clone();
    let saved_text = saved.join("\n");
    let sid = v.win.server().map(|s| s.id).unwrap_or_default();
    let draft = DRAFT.with(|d| d.borrow().clone()).filter(|d| d.server == sid);
    let from = draft.as_ref().and_then(|d| d.from.clone()).unwrap_or_else(|| saved.clone());
    let outer = vbox(6);
    outer.set_margin_start(16);
    outer.set_margin_end(16);
    outer.set_margin_top(6);
    outer.set_vexpand(true);
    let bar = hbox(2);
    let count = label("", &["heading"]);
    count.set_hexpand(true);
    bar.append(&count);
    let search_btn = gtk::ToggleButton::builder().icon_name("system-search-symbolic").tooltip_text(t("Search rules")).css_classes(["flat"]).build();
    let hints_btn = gtk::ToggleButton::builder().icon_name("dialog-warning-symbolic").tooltip_text(t("Possible mistakes")).css_classes(["flat", "warn"]).build();
    let discard = gtk::Button::builder().icon_name("edit-undo-symbolic").tooltip_text(t("Discard changes")).css_classes(["flat"]).build();
    let save = gtk::Button::builder().icon_name("document-save-symbolic").tooltip_text(t("Save")).css_classes(["flat", "accent"]).build();
    for w in [search_btn.upcast_ref::<gtk::Widget>(), hints_btn.upcast_ref(), discard.upcast_ref(), save.upcast_ref()] {
        bar.append(w);
    }
    outer.append(&bar);
    let search_bar = hbox(4);
    let search = gtk::SearchEntry::builder().placeholder_text(t("Search rules")).hexpand(true).build();
    crate::ui::hint::fits(&search);
    crate::ui::widgets::said_as(&search, t("Search rules"));
    let matches = label("", &["caption", "dim-label"]);
    let prev = gtk::Button::builder().icon_name("go-up-symbolic").tooltip_text(t("Previous")).css_classes(["flat"]).build();
    let next = gtk::Button::builder().icon_name("go-down-symbolic").tooltip_text(t("Next")).css_classes(["flat"]).build();
    search_bar.append(&search);
    search_bar.append(&matches);
    search_bar.append(&prev);
    search_bar.append(&next);
    search_bar.set_visible(false);
    outer.append(&search_bar);
    let hints_box = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).visible(false).build();
    let hints_scroll = gtk::ScrolledWindow::builder().child(&hints_box).max_content_height(240).propagate_natural_height(true).visible(false).build();
    outer.append(&hints_scroll);
    let tv = gtk::TextView::builder().monospace(true).wrap_mode(gtk::WrapMode::None).editable(!ro).top_margin(0).left_margin(6).right_margin(12).css_classes(["rules-editor"]).hexpand(true).build();
    tv.set_input_hints(gtk::InputHints::NO_SPELLCHECK | gtk::InputHints::LOWERCASE | gtk::InputHints::NO_EMOJI);
    let buf = tv.buffer();
    for (n, c) in [("comment", "dim-label"), ("allow", "ok"), ("hosts", "tertiary"), ("modifier", "accent"), ("anchor", "warn")] {
        tag(&buf, n, c);
    }
    let mt = gtk::TextTag::new(Some("match"));
    mt.set_background_rgba(Some(&gtk::gdk::RGBA::new(0.2, 0.83, 0.6, 0.3)));
    buf.tag_table().add(&mt);
    buf.set_text(draft.as_ref().map_or(&saved_text, |d| &d.text));
    // (A text view as well: its lines are exactly as high as the rules' lines, a label's are not, and with 300 rules it was 5 lines off.)
    let numbers = gtk::TextView::builder().monospace(true).css_classes(["line-numbers"]).justification(gtk::Justification::Right).editable(false).cursor_visible(false).focusable(false).can_target(false).accessible_role(gtk::AccessibleRole::Presentation).build();
    // A text view asks for no width of its own: the longest number, unseen, gives it, at every text size.
    let widest = gtk::Label::builder().css_classes(["line-numbers"]).margin_end(4).opacity(0.0).valign(gtk::Align::Start).accessible_role(gtk::AccessibleRole::Presentation).build();
    let gutter = gtk::Overlay::builder().child(&widest).margin_start(6).build();
    gutter.add_overlay(&numbers);
    let editor_row = hbox(4);
    editor_row.append(&gutter);
    editor_row.append(&tv);
    crate::ui::widgets::follows_cursor(&tv);
    let hs = gtk::ScrolledWindow::builder().child(&editor_row).vexpand(true).min_content_height(120).build();
    let frame = vbox(0);
    frame.add_css_class("rules-frame");
    frame.set_vexpand(true);
    frame.set_margin_bottom(68);
    let empty_note = label(t("No custom rules. Type one rule per line, like ||example.com^"), &["dim-label"]);
    empty_note.set_margin_start(12);
    frame.append(&empty_note);
    frame.append(&hs);
    outer.append(&frame);
    let match_index = Rc::new(Cell::new(0usize));
    let update: Rc<dyn Fn()> = {
        let from = from.clone();
        let (buf, count, numbers, hints_btn, discard, save, saved, saved_text, hints_box, sid, search, matches, empty_note, hints_scroll, hb2, tv2) =
            (buf.clone(), count.clone(), (numbers.clone(), widest.clone()), hints_btn.clone(), discard.clone(), save.clone(), saved.clone(), saved_text.clone(), hints_box.clone(), sid.clone(), search.clone(), matches.clone(), empty_note.clone(), hints_scroll.clone(), hints_btn.clone(), tv.clone());
        Rc::new(move || {
            let text = buf.text(&buf.start_iter(), &buf.end_iter(), false).to_string();
            let lines: Vec<&str> = text.split('\n').collect();
            let dirty = text != saved_text && syntax::rule_lines(&text) != saved;
            DRAFT.with(|d| d.replace(dirty.then(|| Draft { server: sid.clone(), text: text.clone(), from: Some(from.clone()) })));
            let n = lines.iter().filter(|l| !matches!(syntax::kind(l), LineKind::Blank | LineKind::Comment)).count() as i64;
            let c = plural(n, "{n} rule", "{n} rules", &[]);
            count.set_label(&if dirty { format!("{c} · {}", t("not saved")) } else { c });
            if dirty { count.add_css_class("accent") } else { count.remove_css_class("accent") }
            let hints = syntax::hints(&lines);
            // (Not with each letter: with 2000 rules that made typing slower.)
            let last = lines.len().to_string();
            if numbers.1.label() != last {
                numbers.1.set_label(&last);
                numbers.0.buffer().set_text(&(1..=lines.len()).map(|i| i.to_string()).collect::<Vec<_>>().join("\n"));
            }
            hints_btn.set_visible(!hints.is_empty());
            discard.set_visible(!ro && dirty);
            save.set_visible(!ro && dirty);
            empty_note.set_visible(text.trim().is_empty());
            while let Some(c) = hints_box.first_child() {
                hints_box.remove(&c);
                crate::ui::release::removed(&c);
            }
            for h in hints.iter() {
                let col = vbox(2);
                col.set_margin_start(12);
                col.set_margin_end(12);
                col.set_margin_top(6);
                col.set_margin_bottom(6);
                col.append(&label(&f("Line {line}: {hint}", &[("line", &h.line), ("hint", &hint_text(h))]), &[]));
                let acts = hbox(4);
                let (buf2, tv3, line) = (buf.clone(), tv2.clone(), h.line as i32 - 1);
                acts.append(&flat(t("Show"), move |_| {
                    if let Some(mut it) = buf2.iter_at_line(line) {
                        let start = it;
                        it.forward_to_line_end();
                        buf2.select_range(&start, &it);
                        tv3.grab_focus();
                        crate::ui::widgets::show_cursor(&tv3);
                    }
                }));
                if !ro {
                    if let Some(fix) = syntax::suggestion(h) {
                        let (buf2, line, hs2, hb3) = (buf.clone(), h.line as i32 - 1, hints_scroll.clone(), hb2.clone());
                        let fx = fix.clone();
                        let b = flat(&f("Use {fix}", &[("fix", &fix)]), move |_| {
                            if let Some(mut it) = buf2.iter_at_line(line) {
                                let mut start = it;
                                it.forward_to_line_end();
                                let old = buf2.text(&start, &it, false).to_string();
                                let prefix = if old.trim_start().starts_with("@@") { "@@" } else { "" };
                                buf2.delete(&mut start, &mut it);
                                buf2.insert(&mut start, &format!("{prefix}{fx}"));
                            }
                            hs2.set_visible(false);
                            hb3.set_active(false);
                        });
                        acts.append(&b);
                    }
                }
                col.append(&acts);
                hints_box.append(&col);
            }
            let q = search.text().to_string();
            highlight(&buf, &q);
            if !q.is_empty() {
                let total = text.to_lowercase().matches(&q.to_lowercase()).count();
                matches.set_label(&f("{current} of {total}", &[("current", &if total == 0 { 0 } else { 1 }), ("total", &total)]));
            } else {
                matches.set_label("");
            }
        })
    };
    update();
    {
        let u = update.clone();
        buf.connect_changed(move |_| u());
    }
    {
        let (sb, s) = (search_bar.clone(), search.clone());
        search_btn.connect_toggled(move |b| {
            sb.set_visible(b.is_active());
            if !b.is_active() {
                s.set_text("");
            } else {
                s.grab_focus();
            }
        });
        let u = update.clone();
        let mi = match_index.clone();
        search.connect_search_changed(move |_| {
            mi.set(0);
            u();
        });
    }
    let go = {
        let (buf, tv, search, matches, mi) = (buf.clone(), tv.clone(), search.clone(), matches.clone(), match_index.clone());
        move |delta: i64| {
            let q = search.text().to_string();
            if q.is_empty() {
                return;
            }
            let mut found = vec![];
            let mut it = buf.start_iter();
            while let Some((a, b)) = it.forward_search(&q, gtk::TextSearchFlags::CASE_INSENSITIVE, None) {
                found.push((a, b));
                it = b;
            }
            if found.is_empty() {
                return;
            }
            let n = found.len() as i64;
            let i = ((mi.get() as i64 + delta).rem_euclid(n)) as usize;
            mi.set(i);
            let (a, b) = found[i];
            buf.select_range(&a, &b);
            crate::ui::widgets::show_cursor(&tv);
            matches.set_label(&f("{current} of {total}", &[("current", &(i + 1)), ("total", &n)]));
        }
    };
    let g2 = go.clone();
    prev.connect_clicked(move |_| g2(-1));
    next.connect_clicked(move |_| go(1));
    {
        let hs = hints_scroll.clone();
        let hb = hints_box.clone();
        hints_btn.connect_toggled(move |b| {
            hs.set_visible(b.is_active());
            hb.set_visible(b.is_active());
        });
    }
    {
        let (buf, st) = (buf.clone(), saved_text.clone());
        discard.connect_clicked(move |_| {
            buf.set_text(&st);
            DRAFT.with(|d| d.replace(None));
        });
    }
    {
        let (v2, buf, saved) = (v.clone(), buf.clone(), saved.clone());
        save.connect_clicked(move |_| {
            let text = buf.text(&buf.start_iter(), &buf.end_iter(), false).to_string();
            let new = syntax::rule_lines(&text);
            let diff = syntax::diff(&saved, &new);
            let hint_count = syntax::hints(&text.split('\n').collect::<Vec<_>>()).len();
            save_rules_dialog(&v2, diff, hint_count, from.clone(), new);
        });
    }
    // (The editor scrolls by itself; the page does when it doesn't fit: on its side in large text, or with the keyboard open.)
    let body = vbox(0);
    body.append(&crate::ui::overview::notice(&v.win));
    body.append(&outer);
    v.content.append(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&body).build());
}

fn save_rules_dialog(v: &Rc<View>, diff: Vec<syntax::DiffLine>, hints: usize, from: Vec<String>, rules: Vec<String>) {
    let b = vbox(8);
    let added = diff.iter().filter(|d| d.added).count();
    b.append(&label(&f("{added} added, {removed} removed:", &[("added", &added), ("removed", &(diff.len() - added))]), &[]));
    if hints > 0 {
        b.append(&label(&f("There are {count} possible mistakes. You can save anyway.", &[("count", &hints)]), &["warn", "caption"]));
    }
    let lines = vbox(2);
    for d in &diff {
        let l = gtk::Label::builder().label(format!("{} {}", if d.added { "+" } else { "−" }, d.text)).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["mono", "caption", if d.added { "diff-add" } else { "diff-del" }]).build();
        lines.append(&l);
    }
    let s = gtk::ScrolledWindow::builder().child(&lines).max_content_height(320).propagate_natural_height(true).build();
    b.append(&s);
    let d = adw::AlertDialog::new(Some(t("Save custom rules?")), None);
    d.set_extra_child(Some(&b));
    d.add_responses(&[("cancel", t("Cancel")), ("ok", t("Save"))]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    let v2 = v.clone();
    d.connect_response(None, move |_, r| {
        if r != "ok" {
            return;
        }
        let (from, rules) = (from.clone(), rules.clone());
        let Some(api) = api(&v2) else { return };
        let v3 = v2.clone();
        rt::spawn_local(async move {
            let r = rt::run(ops::save_rules(api, from, rules)).await;
            match r {
                Ok(_) => {
                    // Only once it's saved: a failed save keeps the edits.
                    DRAFT.with(|d| d.replace(None));
                    v3.win.toast(t("Custom rules saved"));
                }
                Err(AghError::RulesChanged) => return rules_changed(&v3),
                Err(e) => v3.win.toast_error(&e),
            }
            load(&v3);
        });
    });
    d.present(Some(v.win.widget()));
}

/// Somebody else changed the rules since the edit began: start again from theirs, or keep the text and save it knowingly.
fn rules_changed(v: &Rc<View>) {
    let d = adw::AlertDialog::new(Some(t("The rules on the server have changed")), Some(t("Somebody or something else changed the custom rules since you began editing. Nothing was saved, and your text is still here.\n\nLoad the server's rules to start again from those; your text is then gone. Or keep your text: when you save again, AdCtrl first shows every line that would be added and removed.")));
    d.connect_map(|d| crate::ui::widgets::whole_buttons(d.upcast_ref()));
    d.add_responses(&[("keep", t("Keep my text")), ("load", t("Load the rules"))]);
    d.set_close_response("keep");
    let v2 = v.clone();
    d.connect_response(None, move |_, r| {
        DRAFT.with(|d| {
            let kept = d.take().filter(|_| r != "load").map(|x| Draft { from: None, ..x });
            d.replace(kept);
        });
        load(&v2);
    });
    d.present(Some(v.win.widget()));
}

// ---------- Blocked services ----------

fn group_label(id: &str) -> String {
    match id {
        "" => t("Other").into(),
        "ai" => t("AI").into(),
        "cdn" => t("CDN").into(),
        "dating" => t("Dating").into(),
        "gambling" => t("Gambling").into(),
        "gaming" => t("Gaming").into(),
        "hosting" => t("Hosting").into(),
        "messenger" => t("Messenger").into(),
        "privacy" => t("Privacy").into(),
        "shopping" => t("Shopping").into(),
        "social_network" => t("Social network").into(),
        "software" => t("Software").into(),
        "streaming" => t("Streaming").into(),
        other => {
            let s = other.replace('_', " ");
            let mut c = s.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }
    }
}

fn day_name(d: usize, short: bool) -> String {
    // 2024-01-01 was a Monday.
    let dt = glib::DateTime::from_local(2024, 1, 1 + d as i32, 12, 0, 0.0).ok();
    dt.map(|x| crate::i18n::format_date(&x, if short { "%a" } else { "%A" })).unwrap_or_default()
}

fn clock_ms(ms: i64) -> String {
    let m = ms / 60_000;
    format!("{:02}:{:02}", (m / 60) % 24, m % 60)
}

fn schedule_summary(s: &PauseSchedule) -> String {
    s.days().iter().filter_map(|(d, r)| r.filter(|r| !r.is_empty()).map(|r| format!("{} {}–{}", day_name(*d, true), clock_ms(r.start), clock_ms(r.end)))).collect::<Vec<_>>().join(", ")
}

fn render_services(v: &Rc<View>, services: Vec<BlockedService>, cfg: BlockedServicesConfig) {
    clear(&v.content);
    let ro = v.win.read_only();
    let col = column();
    let g = group(None, None);
    let (v2, sch) = (v.clone(), cfg.schedule.clone());
    g.add(&nav_row(t("Pause schedule"), Some(&if cfg.schedule.is_empty() { t("Blocked services are blocked all the time").to_string() } else { schedule_summary(&cfg.schedule) }), Some("x-office-calendar-symbolic"), move || schedule_sheet(&v2, sch.clone(), ro)));
    col.append(&g);
    let search = gtk::SearchEntry::builder().placeholder_text(t("Search services")).build();
    crate::ui::hint::fits(&search);
    crate::ui::widgets::said_as(&search, t("Search services"));
    col.append(&search);
    let blocked: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(cfg.ids.clone()));
    let only_blocked = Rc::new(Cell::new(false));
    let list_box = vbox(8);
    let render: Rc<dyn Fn()> = {
        let (list_box, services, blocked, only_blocked, search, v) = (list_box.clone(), services.clone(), blocked.clone(), only_blocked.clone(), search.clone(), v.clone());
        Rc::new(move || {
            clear(&list_box);
            let q = search.text().to_lowercase();
            let b = blocked.borrow().clone();
            let shown: Vec<&BlockedService> = services.iter().filter(|s| (q.is_empty() || s.name.to_lowercase().contains(&q) || s.id.contains(&q)) && (!only_blocked.get() || b.contains(&s.id))).collect();
            let mut groups: Vec<String> = shown.iter().map(|s| s.group_id.clone()).collect();
            groups.sort_by_key(|g| if g.is_empty() { "~".to_string() } else { g.clone() });
            groups.dedup();
            if shown.is_empty() {
                list_box.append(&label(t("No services match."), &["dim-label"]));
            }
            for gid in groups {
                if groups_len_gt1(&shown) || !gid.is_empty() {
                    list_box.append(&label(&group_label(&gid), &["section-label"]));
                }
                let fb = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).min_children_per_line(1).max_children_per_line(4).column_spacing(8).row_spacing(8).homogeneous(true).build();
                for s in shown.iter().filter(|s| s.group_id == gid) {
                    let on = b.contains(&s.id);
                    let tile = hbox(10);
                    tile.add_css_class("service-tile");
                    if on {
                        tile.add_css_class("on");
                    }
                    let letter = gtk::Label::builder().label(s.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default()).css_classes(["service-letter"]).build();
                    tile.append(&letter);
                    let nl = gtk::Label::builder().label(&s.name).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).width_chars(5).max_width_chars(14).xalign(0.0).hexpand(true).build();
                    tile.append(&nl);
                    if !ro {
                        let sw = gtk::Switch::builder().active(on).valign(gtk::Align::Center).build();
                        let (v2, id, blocked2) = (v.clone(), s.id.clone(), blocked.clone());
                        sw.connect_state_set(move |_, now| {
                            // Show it at once; the server's answer follows.
                            {
                                let mut bl = blocked2.borrow_mut();
                                bl.retain(|x| *x != id);
                                if now {
                                    bl.push(id.clone());
                                }
                            }
                            let id2 = id.clone();
                            act(&v2, None, move |a| async move { ops::set_service(a, id2, now).await.map(|_| String::new()) });
                            glib::Propagation::Proceed
                        });
                        tile.append(&sw);
                    }
                    fb.append(&tile);
                }
                list_box.append(&fb);
            }
        })
    };
    let count_all = services.len();
    let count_blocked = cfg.ids.len();
    let (ob, r2) = (only_blocked.clone(), render.clone());
    col.append(&chips(vec![(false, f("All ({count})", &[("count", &count_all)])), (true, f("Blocked ({count})", &[("count", &count_blocked)]))], Some(false), move |b| {
        ob.set(b);
        r2();
    }));
    let r3 = render.clone();
    search.connect_search_changed(move |_| r3());
    render();
    col.append(&list_box);
    show(v, &col);
}

fn groups_len_gt1(shown: &[&BlockedService]) -> bool {
    let mut g: Vec<&str> = shown.iter().map(|s| s.group_id.as_str()).collect();
    g.sort();
    g.dedup();
    g.len() > 1
}

const DAY_MS: i64 = 86_400_000;

/// When blocked services aren't blocked, per day, in the server's time zone.
fn schedule_sheet(v: &Rc<View>, initial: PauseSchedule, ro: bool) {
    let schedule = Rc::new(RefCell::new(initial.clone()));
    let b = vbox(8);
    b.set_margin_start(16);
    b.set_margin_end(16);
    b.set_margin_bottom(20);
    let tz = if initial.time_zone.trim().is_empty() { t("Local").to_string() } else { initial.time_zone.clone() };
    b.append(&label(&f("Blocked services aren't blocked during these hours, for example to allow games in the evening. Times are in the server's time zone ({zone}).", &[("zone", &tz)]), &["dim-label"]));
    let days = vbox(4);
    b.append(&days);
    let invalid = label(t("A pause has to end after it starts."), &["error", "caption"]);
    b.append(&invalid);
    let save = pill(t("Save changes"), true, |_| {});
    let draw: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let redraw: Rc<dyn Fn()> = {
        let (days, schedule, invalid, save, draw, v) = (days.clone(), schedule.clone(), invalid.clone(), save.clone(), draw.clone(), v.clone());
        let initial = initial.clone();
        Rc::new(move || {
            clear(&days);
            let s = schedule.borrow().clone();
            for (d, r) in s.days() {
                let line = hbox(4);
                let n = label(&day_name(d, false), &[]);
                n.set_hexpand(true);
                line.append(&n);
                if let Some(r) = r {
                    for is_start in [true, false] {
                        let (sc, dr, vv) = (schedule.clone(), draw.clone(), v.clone());
                        let tb = flat(&clock_ms(if is_start { r.start } else { r.end }), move |_| {
                            let (sc2, dr2) = (sc.clone(), dr.clone());
                            time_picker(&vv, if is_start { r.start } else { r.end }, is_start, move |ms| {
                                let cur = sc2.borrow().clone();
                                let range = cur.days()[d].1.unwrap_or(DayRange { start: 0, end: DAY_MS });
                                let nr = if is_start { DayRange { start: ms, ..range } } else { DayRange { end: ms, ..range } };
                                sc2.replace(cur.with(d, Some(nr)));
                                if let Some(f) = dr2.borrow().clone() {
                                    f();
                                }
                            });
                        });
                        tb.set_sensitive(!ro);
                        line.append(&tb);
                        if is_start {
                            line.append(&gtk::Label::new(Some("–")));
                        }
                    }
                }
                let sw = gtk::Switch::builder().active(r.is_some()).valign(gtk::Align::Center).sensitive(!ro).build();
                let (sc, dr) = (schedule.clone(), draw.clone());
                sw.connect_state_set(move |_, on| {
                    let cur = sc.borrow().clone();
                    sc.replace(cur.with(d, if on { Some(DayRange { start: 0, end: DAY_MS }) } else { None }));
                    let dr = dr.clone();
                    glib::idle_add_local_once(move || {
                        if let Some(f) = dr.borrow().clone() {
                            f();
                        }
                    });
                    glib::Propagation::Proceed
                });
                line.append(&sw);
                days.append(&line);
            }
            let bad = s.days().iter().any(|(_, r)| r.map(|r| r.end <= r.start).unwrap_or(false));
            invalid.set_visible(bad);
            save.set_sensitive(!bad && s != initial);
        })
    };
    draw.replace(Some(redraw.clone()));
    // The closure holds itself through draw: let go of it when the screen closes (release.rs).
    crate::ui::release::on_close(&days, { let c = draw.clone(); move || drop(c.take()) });
    redraw();
    let dialog: Rc<RefCell<Option<adw::Dialog>>> = Rc::new(RefCell::new(None));
    if !ro {
        let (sc, dr) = (schedule.clone(), redraw.clone());
        b.append(&button(t("Remove all pauses"), None, move |_| {
            let tz = sc.borrow().time_zone.clone();
            sc.replace(PauseSchedule { time_zone: tz, ..Default::default() });
            dr();
        }));
        let (v2, sc, d2) = (v.clone(), schedule.clone(), dialog.clone());
        save.connect_clicked(move |_| {
            let d = d2.borrow().clone();
            if let Some(d) = &d {
                d.close();
            }
            let (was, s) = (initial.clone(), sc.borrow().clone());
            act(&v2, Some(t("Pause schedule saved").into()), move |a| async move { ops::set_schedule(a, was, s).await.map(|_| String::new()) });
        });
        b.append(&save);
    }
    dialog.replace(Some(sheet(v.win.widget(), t("Pause schedule"), &b)));
}

fn time_picker(v: &Rc<View>, ms: i64, is_start: bool, on: impl Fn(i64) + 'static) {
    let (h, hour) = number::clock(0.0, 23.0, ((ms / 3_600_000) % 24) as f64);
    let (m, minute) = number::clock(0.0, 59.0, ((ms / 60_000) % 60) as f64);
    [&h, &m].into_iter().for_each(crate::ui::passing::by);
    let b = hbox(8);
    b.set_halign(gtk::Align::Center);
    b.append(&h);
    b.append(&gtk::Label::new(Some(":")));
    b.append(&m);
    let col = vbox(8);
    col.append(&b);
    if !is_start {
        col.append(&label(t("00:00 means midnight at the end of the day."), &["caption", "dim-label"]));
    }
    let d = adw::AlertDialog::new(Some(if is_start { t("Paused from") } else { t("Paused until") }), None);
    d.add_responses(&[("cancel", t("Cancel")), ("ok", t("OK"))]);
    let d2 = d.downgrade();
    col.append(&says_time(&hour, &minute, move |ok| {
        if let Some(d) = d2.upgrade() {
            d.set_response_enabled("ok", ok)
        }
    }));
    d.set_extra_child(Some(&col));
    d.connect_response(None, move |_, r| {
        if let ("ok", Ok((h, m))) = (r, number::time(&hour, &minute)) {
            let mut picked = h as i64 * 3_600_000 + m as i64 * 60_000;
            if !is_start && picked == 0 {
                picked = DAY_MS;
            }
            on(picked);
        }
    });
    d.present(Some(v.win.widget()));
}

/// Below the hour and the minute: why what stands there is no time. `ok` hears whether it is one.
fn says_time(hour: &number::Field<gtk::SpinButton>, minute: &number::Field<gtk::SpinButton>, ok: impl Fn(bool) + 'static) -> gtk::Label {
    let below = gtk::Label::builder().css_classes(["error"]).wrap(true).justify(gtk::Justification::Center).build();
    let (h, m, l) = (hour.clone(), minute.clone(), below.clone());
    let look = std::rc::Rc::new(move || {
        let wrong = number::time(&h, &m).err();
        l.set_visible(wrong.is_some());
        l.set_label(&wrong.as_ref().map(|typed| crate::i18n::f("There is no time {time}.", &[("time", typed)])).unwrap_or_default());
        ok(wrong.is_none());
    });
    look();
    for field in [hour, minute] {
        let look = look.clone();
        field.on_change(move || look());
    }
    below
}

// ---------- DNS rewrites ----------

fn answer_label(a: &str) -> String {
    match a.to_uppercase().as_str() {
        "A" => t("keep the real IPv4 answer").into(),
        "AAAA" => t("keep the real IPv6 answer").into(),
        _ => a.into(),
    }
}

fn domain_ok(d: &str) -> bool {
    let d = d.strip_prefix("*.").unwrap_or(d).trim_end_matches('.');
    !d.is_empty() && d.split('.').all(|l| !l.is_empty() && l.len() <= 63 && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') && !l.starts_with('-') && !l.ends_with('-'))
}

fn answer_ok(a: &str) -> bool {
    let a = a.trim();
    a.eq_ignore_ascii_case("A") || a.eq_ignore_ascii_case("AAAA") || a.parse::<std::net::IpAddr>().is_ok() || (domain_ok(a) && !number_last(a))
}

/// No domain ends in a number: "1.2.3.400" is an IP address typed wrong.
fn number_last(d: &str) -> bool {
    d.trim_end_matches('.').rsplit('.').next().is_some_and(|l| l.chars().all(|c| c.is_ascii_digit()))
}

fn rewrite_json(r: &Rewrite, with_enabled: bool) -> serde_json::Value {
    if with_enabled { json!({"domain": r.domain, "answer": r.answer, "enabled": r.enabled}) } else { json!({"domain": r.domain, "answer": r.answer}) }
}

fn render_rewrites(v: &Rc<View>, list: Vec<Rewrite>, all_enabled: Option<bool>, can_toggle: bool) {
    clear(&v.content);
    let ro = v.win.read_only();
    let col = column();
    if let Some(on) = all_enabled {
        let g = group(None, None);
        if ro {
            g.add(&row(if on { t("DNS rewrites are on") } else { t("DNS rewrites are off") }, None, Some("adctrl-swap-symbolic")));
        } else {
            let v2 = v.clone();
            g.add(&switch_row(t("DNS rewrites"), Some(t("Answer these domains with your own addresses")), Some("adctrl-swap-symbolic"), on, move |on| {
                act(&v2, None, move |a| async move { a.put("rewrite/settings/update", Some(json!({"enabled": on}))).await.map(|_| String::new()) });
            }));
        }
        col.append(&g);
    }
    // (With large text the button left the search field no room.)
    let bar = if large_text() { vbox(8) } else { hbox(8) };
    let search = gtk::SearchEntry::builder().placeholder_text(t("Search rewrites")).hexpand(true).build();
    crate::ui::hint::fits(&search);
    crate::ui::widgets::said_as(&search, t("Search rewrites"));
    bar.append(&search);
    let keys: Vec<String> = list.iter().map(|r| r.key()).collect();
    if !ro {
        let (v2, k) = (v.clone(), keys.clone());
        bar.append(&button(t("Add rewrite"), Some("list-add-symbolic"), move |_| rewrite_sheet(&v2, None, k.clone(), can_toggle)));
    }
    col.append(&bar);
    let lb_box = vbox(0);
    col.append(&lb_box);
    let render: Rc<dyn Fn()> = {
        let (lb_box, list, search, v) = (lb_box.clone(), list.clone(), search.clone(), v.clone());
        Rc::new(move || {
            clear(&lb_box);
            let q = search.text().to_lowercase();
            let mut shown: Vec<&Rewrite> = list.iter().filter(|r| q.is_empty() || r.domain.to_lowercase().contains(&q) || r.answer.to_lowercase().contains(&q)).collect();
            shown.sort_by_key(|r| r.domain.to_lowercase());
            if shown.is_empty() {
                lb_box.append(&label(if list.is_empty() { t("No DNS rewrites yet. Use them to give devices and services on your network a name.") } else { t("No rewrites match.") }, &["dim-label"]));
                return;
            }
            let lb = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
            for r in shown {
                let row_ = row(&r.domain, Some(&format!("→ {}", answer_label(&r.answer))), None);
                if !r.enabled {
                    row_.add_css_class("dim-label");
                }
                if !ro {
                    if can_toggle {
                        let sw = gtk::Switch::builder().active(r.enabled).valign(gtk::Align::Center).build();
                        let (v2, rr) = (v.clone(), r.clone());
                        sw.connect_state_set(move |_, on| {
                            let (old, new) = (rr.clone(), Rewrite { enabled: on, ..rr.clone() });
                            act(&v2, None, move |a| async move { a.put("rewrite/update", Some(json!({"target": rewrite_json(&old, false), "update": rewrite_json(&new, true)}))).await.map(|_| String::new()) });
                            glib::Propagation::Proceed
                        });
                        row_.add_suffix(&sw);
                    }
                    row_.set_activatable(true);
                    let (v2, rr, keys) = (v.clone(), r.clone(), list.iter().map(|x| x.key()).collect::<Vec<_>>());
                    row_.connect_activated(move |_| rewrite_sheet(&v2, Some(rr.clone()), keys.clone(), can_toggle));
                }
                lb.append(&row_);
            }
            lb_box.append(&lb);
        })
    };
    let r2 = render.clone();
    search.connect_search_changed(move |_| r2());
    render();
    show(v, &col);
}

fn rewrite_sheet(v: &Rc<View>, existing: Option<Rewrite>, taken: Vec<String>, can_toggle: bool) {
    let taken: Vec<String> = taken.into_iter().filter(|k| Some(k) != existing.as_ref().map(|e| e.key()).as_ref()).collect();
    let b = vbox(12);
    b.set_margin_start(16);
    b.set_margin_end(16);
    b.set_margin_bottom(20);
    let fields = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
    let domain = entry_row(t("Domain"), existing.as_ref().map(|e| e.domain.as_str()).unwrap_or(""));
    let answer = entry_row(t("Answer"), existing.as_ref().map(|e| e.answer.as_str()).unwrap_or(""));
    fields.append(&domain);
    fields.append(&answer);
    b.append(&fields);
    b.append(&label(t("*.example.com also covers every subdomain"), &["caption", "dim-label"]));
    let note = label(t("An IP address, a domain (CNAME), or A / AAAA to keep the real answer for that type"), &["caption", "dim-label"]);
    b.append(&note);
    let dialog: Rc<RefCell<Option<adw::Dialog>>> = Rc::new(RefCell::new(None));
    let save = pill(if existing.is_none() { t("Add rewrite") } else { t("Save changes") }, true, {
        let (v, existing, domain, answer, dialog) = (v.clone(), existing.clone(), domain.clone(), answer.clone(), dialog.clone());
        move |_| {
            let d = dialog.borrow().clone();
            if let Some(d) = &d {
                d.close();
            }
            let new = Rewrite { domain: domain.text().trim().to_lowercase(), answer: answer.text().trim().to_string(), enabled: existing.as_ref().map(|e| e.enabled).unwrap_or(true) };
            match existing.clone() {
                None => {
                    let msg = f("Rewrite for {domain} added", &[("domain", &new.domain)]);
                    act(&v, Some(msg), move |a| async move { a.post("rewrite/add", Some(rewrite_json(&new, can_toggle))).await.map(|_| String::new()) })
                }
                Some(old) => act(&v, None, move |a| async move { a.put("rewrite/update", Some(json!({"target": rewrite_json(&old, false), "update": rewrite_json(&new, can_toggle)}))).await.map(|_| String::new()) }),
            }
        }
    });
    let check = {
        let (domain, answer, save, note, existing) = (domain.clone(), answer.clone(), save.clone(), note.clone(), existing.clone());
        move || {
            let d = domain.text().trim().to_lowercase();
            let a = answer.text().trim().to_string();
            let dup = taken.contains(&format!("{d}\u{0}{a}"));
            note.set_label(if dup { t("This rewrite already exists.") } else { t("An IP address, a domain (CNAME), or A / AAAA to keep the real answer for that type") });
            let changed = existing.as_ref().map(|e| e.domain != d || e.answer != a).unwrap_or(true);
            mark(&domain, !d.is_empty() && !domain_ok(&d));
            mark(&answer, !a.is_empty() && !answer_ok(&a));
            save.set_sensitive(domain_ok(&d) && answer_ok(&a) && !dup && changed);
        }
    };
    check();
    let c2 = check.clone();
    domain.connect_changed(move |_| c2());
    answer.connect_changed(move |_| check());
    b.append(&save);
    if let Some(e) = existing.clone() {
        let (v2, d2) = (v.clone(), dialog.clone());
        let del = flat(t("Delete rewrite"), move |_| {
            let d = d2.borrow().clone();
            if let Some(d) = &d {
                d.close();
            }
            let (v3, e2) = (v2.clone(), e.clone());
            confirm(v2.win.widget(), &f("Delete the rewrite for {domain}?", &[("domain", &e.domain)]), &f("{domain} will no longer be answered with {answer}.", &[("domain", &e.domain), ("answer", &answer_label(&e.answer))]), t("Remove"), true, move || {
                let e3 = e2.clone();
                let msg = f("Rewrite for {domain} deleted", &[("domain", &e3.domain)]);
                act(&v3, Some(msg), move |a| async move { a.post("rewrite/delete", Some(rewrite_json(&e3, false))).await.map(|_| String::new()) });
            });
        });
        del.add_css_class("error");
        b.append(&del);
    }
    dialog.replace(Some(sheet(v.win.widget(), if existing.is_none() { t("Add rewrite") } else { t("Change rewrite") }, &b)));
}

// ---------- Protection ----------

fn render_protection(v: &Rc<View>, sb: bool, pc: bool, ss: SafeSearch) {
    clear(&v.content);
    let ro = v.win.read_only();
    let col = column();
    let g = group(None, Some(t("These apply to every device that uses the network-wide settings. Safe browsing and parental control check a hashed prefix of each domain with AdGuard's servers.")));
    let state = |on: bool| if on { t("On") } else { t("Off") };
    if ro {
        g.add(&row(t("Safe browsing"), Some(state(sb)), Some("adctrl-shield-alert-symbolic")));
        g.add(&row(t("Parental control"), Some(state(pc)), Some("view-conceal-symbolic")));
        g.add(&row(t("Safe search"), Some(state(ss.enabled)), Some("system-search-symbolic")));
    } else {
        let v2 = v.clone();
        g.add(&switch_row(t("Safe browsing"), Some(t("Block known malware and phishing sites")), Some("adctrl-shield-alert-symbolic"), sb, move |on| {
            act(&v2, None, move |a| async move { a.post(if on { "safebrowsing/enable" } else { "safebrowsing/disable" }, None).await.map(|_| String::new()) });
        }));
        let v2 = v.clone();
        g.add(&switch_row(t("Parental control"), Some(t("Block adult websites")), Some("view-conceal-symbolic"), pc, move |on| {
            act(&v2, None, move |a| async move { a.post(if on { "parental/enable" } else { "parental/disable" }, None).await.map(|_| String::new()) });
        }));
        let (v2, s2) = (v.clone(), ss.clone());
        g.add(&switch_row(t("Safe search"), Some(t("Force safe search on search engines and YouTube")), Some("system-search-symbolic"), ss.enabled, move |on| {
            let (was, s) = (s2.clone(), SafeSearch { enabled: on, ..s2.clone() });
            act(&v2, None, move |a| async move { ops::set_safe_search(a, was, s).await.map(|_| String::new()) });
        }));
    }
    col.append(&g);
    if ss.enabled {
        let g = group(Some(t("Safe search for")), None);
        let engines: [(&str, bool); 7] = [("Google", ss.google), ("YouTube", ss.youtube), ("Bing", ss.bing), ("DuckDuckGo", ss.duckduckgo), ("Ecosia", ss.ecosia), ("Yandex", ss.yandex), ("Pixabay", ss.pixabay)];
        for (name, on) in engines {
            if ro {
                g.add(&row(name, Some(state(on)), None));
            } else {
                let (v2, s2) = (v.clone(), ss.clone());
                g.add(&switch_row(name, None, None, on, move |val| {
                    let mut s = s2.clone();
                    match name {
                        "Google" => s.google = val,
                        "YouTube" => s.youtube = val,
                        "Bing" => s.bing = val,
                        "DuckDuckGo" => s.duckduckgo = val,
                        "Ecosia" => s.ecosia = val,
                        "Yandex" => s.yandex = val,
                        _ => s.pixabay = val,
                    }
                    let was = s2.clone();
                    act(&v2, None, move |a| async move { ops::set_safe_search(a, was, s).await.map(|_| String::new()) });
                }));
            }
        }
        col.append(&g);
    }
    show(v, &col);
}

#[cfg(test)]
mod rewrite_tests {
    #[test]
    fn a_wrong_ip_address_is_no_domain() {
        for right in ["A", "aaaa", "10.0.0.7", "fd00::7", "nas.example.org", "nas2"] {
            assert!(super::answer_ok(right), "{right}");
        }
        for wrong in ["", "1.2.3.400", "10.0.0", "10.0.0.7.", "a b", "fd00:::7"] {
            assert!(!super::answer_ok(wrong), "{wrong}");
        }
    }
}
