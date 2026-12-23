// SPDX-License-Identifier: GPL-3.0-only
//! Block or allow a domain (RuleDialog.kt): the exact rule is shown before anything is saved; your
//! own opposing custom rules are listed and offered for removal; Undo puts your rules back.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;

use crate::i18n::{f, t};
use crate::logic::rules::{self, RuleScope};
use crate::logic::user_rules::{self, RuleOutcome, RuleResult};
use crate::rt;
use crate::ui::widgets::*;
use crate::ui::window::Window;

pub struct RuleTarget {
    pub block: bool,
    pub host: String,
    pub client: Option<String>,
    pub client_label: Option<String>,
    pub only_client: bool,
    pub qtype: Option<String>,
    pub logged_blocked: Option<bool>,
    pub domain: String,
}

pub fn open(win: &Window, target: RuleTarget, after: impl Fn() + 'static) {
    let Some(server) = win.server() else { return };
    let block = target.block;
    let registrable = rules::registrable(&target.host);
    let shown = rules::normalize_host(&target.host).unwrap_or_else(|| target.host.clone());
    let wildcard = rules::is_wildcard(&target.host);
    let mut scopes = vec![];
    if !wildcard {
        scopes.push(RuleScope::Exact);
    }
    scopes.push(RuleScope::HostAndSubdomains);
    if registrable != shown {
        scopes.push(RuleScope::WholeDomain);
    }
    let scope = Rc::new(Cell::new(if registrable != shown { RuleScope::WholeDomain } else { RuleScope::HostAndSubdomains }));
    let only_client = Rc::new(Cell::new(target.only_client && target.client.is_some()));
    let all = Rc::new(Cell::new(false));
    let remove_opposing = Rc::new(Cell::new(true));
    let opposing: Rc<RefCell<Option<Vec<String>>>> = Rc::new(RefCell::new(None));

    let b = vbox(6);
    let d = adw::AlertDialog::new(Some(&if block { f("Block {domain}?", &[("domain", &shown)]) } else { f("Allow {domain}?", &[("domain", &shown)]) }), None);
    d.add_response("cancel", t("Cancel"));
    d.add_response("ok", if block { t("Block") } else { t("Allow") });
    d.set_response_appearance("ok", if block { adw::ResponseAppearance::Destructive } else { adw::ResponseAppearance::Suggested });
    d.set_default_response(Some("ok"));
    let target = Rc::new(target);
    let current_rule = {
        let (scope, only_client, target) = (scope.clone(), only_client.clone(), target.clone());
        move || rules::build(block, &target.host, scope.get(), if only_client.get() { target.client.as_deref() } else { None })
    };
    let current_rule = Rc::new(current_rule);
    if current_rule().is_none() {
        b.append(&label(&f("AdCtrl can't make a rule from \"{host}\": it isn't a plain domain name. Use the custom rules editor under Filters instead.", &[("host", &target.host)]), &["error"]));
        d.set_response_enabled("ok", false);
        d.set_extra_child(Some(&b));
        d.present(Some(win.widget()));
        return;
    }
    let dynamic = vbox(6);
    // Renders the part that depends on the opposing rules and the rule shown.
    let redraw: Rc<dyn Fn()> = {
        let tie_owner = dynamic.clone();
        let (dynamic, opposing, remove_opposing, current_rule, d) = (dynamic.clone(), opposing.clone(), remove_opposing.clone(), current_rule.clone(), d.clone());
        let me: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let me2 = me.clone();
        let f: Rc<dyn Fn()> = Rc::new(move || {
            clear(&dynamic);
            let rule = current_rule().unwrap_or_default();
            let ops = opposing.borrow().clone();
            d.set_response_enabled("ok", ops.is_some());
            let Some(ops) = ops else {
                dynamic.append(&spinner());
                return;
            };
            if !ops.is_empty() {
                dynamic.append(&label(if block { t("Your custom rules allow this:") } else { t("Your custom rules block this:") }, &[]));
                for r in &ops {
                    dynamic.append(&code(r, remove_opposing.get()));
                }
                let sw = gtk::Switch::builder().active(remove_opposing.get()).valign(gtk::Align::Center).build();
                let line = hbox(8);
                let l = label(&crate::i18n::plural(ops.len() as i64, "Remove this rule", "Remove these rules", &[]), &[]);
                l.set_hexpand(true);
                line.append(&l);
                line.append(&sw);
                dynamic.append(&line);
                let (ro, me3) = (remove_opposing.clone(), me2.clone());
                sw.connect_active_notify(move |s| {
                    ro.set(s.is_active());
                    if let Some(f) = me3.borrow().clone() {
                        f();
                    }
                });
                let note = if !remove_opposing.get() {
                    if block { t("Kept: allow rules with $important win over block rules, so the domain may stay allowed until you remove it.") } else { t("Kept: the allow rule below is added next to it. With $important it wins over your block rule.") }
                } else if block {
                    t("If nothing blocks it once that rule is gone, AdCtrl adds the block rule below too.")
                } else {
                    t("If a blocklist, blocked service, safe browsing or parental control still blocks it afterwards, AdCtrl adds the allow rule below too.")
                };
                dynamic.append(&label(note, &["caption", if !remove_opposing.get() && block { "error" } else { "dim-label" }]));
            }
            dynamic.append(&label(if ops.is_empty() || !remove_opposing.get() { t("This rule is added to your custom rules:") } else { t("Added only if it's still needed:") }, &["caption", "dim-label"]));
            dynamic.append(&code(&rule, false));
            dynamic.append(&label(if block { t("Devices may keep using an answer they already have until it expires.") } else { t("$important makes this allow rule win over every blocklist, blocked service, safe browsing and parental control. Devices may keep the old answer until it expires.") }, &["caption", "dim-label"]));
        });
        me.replace(Some(f.clone()));
        // The closure holds itself through me: let go of it when the screen closes (release.rs).
        crate::ui::release::on_close(&tie_owner, { let c = me.clone(); move || drop(c.take()) });
        f
    };
    let reload: Rc<dyn Fn()> = {
        let (opposing, redraw, current_rule, target, server) = (opposing.clone(), redraw.clone(), current_rule.clone(), target.clone(), server.clone());
        Rc::new(move || {
            opposing.replace(None);
            redraw();
            let Some(rule) = current_rule() else { return };
            let api = crate::api::AghClient::ui(&server);
            let (h, c, q) = (target.host.clone(), target.client.clone().filter(|_| true), target.qtype.clone());
            let (opposing, redraw) = (opposing.clone(), redraw.clone());
            let client = if rule.contains("$client=") || rule.contains(",client=") { c } else { None };
            rt::spawn_local(async move {
                let r = rt::run(user_rules::opposing(api, block, h, client, Some(rule), q)).await;
                opposing.replace(Some(r));
                redraw();
            });
        })
    };
    // Scope.
    let mut first: Option<gtk::CheckButton> = None;
    for s in scopes {
        let text = match s {
            RuleScope::Exact => f("Only {host}", &[("host", &shown)]),
            RuleScope::HostAndSubdomains => f("{host} and its subdomains", &[("host", &shown)]),
            RuleScope::WholeDomain => f("All of {domain} and its subdomains", &[("domain", &registrable)]),
        };
        let cb = gtk::CheckButton::with_label(&text);
        crate::ui::widgets::wrap_check(&cb);
        if let Some(fb) = &first {
            cb.set_group(Some(fb));
        } else {
            first = Some(cb.clone());
        }
        cb.set_active(scope.get() == s);
        let (sc, rl) = (scope.clone(), reload.clone());
        cb.connect_toggled(move |c| {
            if c.is_active() {
                sc.set(s);
                rl();
            }
        });
        b.append(&cb);
    }
    if let Some(c) = &target.client {
        let line = hbox(8);
        let l = label(&f("Only for {client}", &[("client", &target.client_label.as_deref().unwrap_or(c))]), &[]);
        l.set_hexpand(true);
        line.append(&l);
        let sw = gtk::Switch::builder().active(only_client.get()).valign(gtk::Align::Center).build();
        let (oc, rl) = (only_client.clone(), reload.clone());
        sw.connect_active_notify(move |s| {
            oc.set(s.is_active());
            rl();
        });
        line.append(&sw);
        b.append(&line);
    }
    let writable = crate::data::servers::all().iter().filter(|s| !s.read_only).count();
    if writable > 1 {
        let line = hbox(8);
        let l = label(&f("On all servers ({count})", &[("count", &writable)]), &[]);
        l.set_hexpand(true);
        line.append(&l);
        let sw = gtk::Switch::builder().valign(gtk::Align::Center).build();
        let a = all.clone();
        sw.connect_active_notify(move |s| a.set(s.is_active()));
        line.append(&sw);
        b.append(&line);
    }
    b.append(&dynamic);
    let s = gtk::ScrolledWindow::builder().child(&b).propagate_natural_height(true).max_content_height(480).hscrollbar_policy(gtk::PolicyType::Never).build();
    d.set_extra_child(Some(&s));
    reload();
    let w = win.clone();
    let after = Rc::new(after);
    d.connect_response(None, move |_, r| {
        if r != "ok" {
            return;
        }
        let Some(rule) = current_rule() else { return };
        let (w, target, after, server) = (w.clone(), target.clone(), after.clone(), server.clone());
        let (all, ro, oc) = (all.get(), remove_opposing.get(), only_client.get());
        rt::spawn_local(async move {
            let client = if oc { target.client.clone() } else { None };
            let res = rt::run(user_rules::apply(server, block, target.host.clone(), client, rule, all, ro, target.qtype.clone(), target.logged_blocked)).await;
            show_result(&w, res, block, &target.domain, after.clone());
            after();
        });
    });
    d.present(Some(win.widget()));
    auto_respond(&d);
}

pub fn result_message(win: &Window, r: &RuleResult, block: bool, domain: &str) -> String {
    if r.done.is_empty() {
        if let Some((s, e)) = r.failed.first() {
            return e.message(&s.host());
        }
    }
    if !r.failed.is_empty() {
        let names: Vec<String> = r.failed.iter().map(|(s, _)| s.name.clone()).collect();
        return f("Couldn't add the rule on: {servers}", &[("servers", &names.join(", "))]);
    }
    let _ = win;
    let d = [("domain", &domain as &dyn std::fmt::Display)];
    match r.outcome() {
        Some(RuleOutcome::Removed) => if block { f("{domain} is blocked again: removed your rule that allowed it", &d) } else { f("{domain} is allowed: removed your rule that blocked it", &d) },
        Some(RuleOutcome::RemovedAndAdded) => if block { f("{domain} is blocked: removed your allow rule, and added a block rule because nothing else blocks it", &d) } else { f("{domain} is allowed: removed your rule, and added an allow rule because a blocklist also blocks it", &d) },
        Some(RuleOutcome::Already) => if block { f("{domain} is already blocked", &d) } else { f("{domain} already isn't blocked", &d) },
        _ => if block { f("{domain} is blocked", &d) } else { f("{domain} is allowed", &d) },
    }
}

/// What blocking or allowing did, with Undo when something changed.
pub fn show_result(win: &Window, r: RuleResult, block: bool, domain: &str, after: Rc<dyn Fn()>) {
    let msg = result_message(win, &r, block, domain);
    if !r.can_undo() {
        win.toast(&msg);
        return;
    }
    let (w, d) = (win.clone(), domain.to_string());
    win.toast_action(&msg, t("Undo"), move || {
        let (w, d, r, after) = (w.clone(), d.clone(), r.clone(), after.clone());
        rt::spawn_local(async move {
            let failed = rt::run(user_rules::undo(r)).await;
            match failed.first() {
                None => w.toast(&f("Undone: your custom rules for {domain} are back as they were", &[("domain", &d)])),
                Some((s, e)) => w.toast(&e.message(&s.host())),
            }
            after();
        });
    });
}
