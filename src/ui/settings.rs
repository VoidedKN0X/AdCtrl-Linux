// SPDX-License-Identifier: GPL-3.0-only
//! Settings (SettingsScreen.kt, NotificationsScreen.kt, BackupSection.kt): notifications, appearance,
//! privacy and security with the app lock, and export and import of AdCtrl's settings.

use adw::prelude::*;
use gtk::{gio, glib};

use crate::ui::backup_whole;
use crate::data::{backup, lock, prefs};
use crate::i18n::{f, plural, t};
use crate::rt;
use crate::ui::widgets::*;
use crate::ui::window::Window;
use crate::ui::you::sub_page;

pub fn page(win: &Window) -> adw::NavigationPage {
    let col = column();
    build(win, &col);
    let page = sub_page(t("Settings"), &scrolled(&col));
    // Rebuilt when coming back from a PIN screen or the notifications page.
    let (w, c) = (win.clone(), col.clone());
    page.connect_showing(move |_| {
        clear(&c);
        build(&w, &c);
    });
    page
}

thread_local! {
    /// The fingerprint row that shows now: this page is built anew every time it shows.
    static FP_ROW: std::cell::RefCell<glib::WeakRef<adw::SwitchRow>> = std::cell::RefCell::new(glib::WeakRef::new());
}

fn sync_fp_row() {
    if let Some(r) = FP_ROW.with(|r| r.borrow().upgrade()) {
        r.set_active(prefs::load().app_lock_fingerprint);
    }
}

fn lock_timeout_label(s: i64) -> &'static str {
    match s {
        0 => t("As soon as you leave the app"),
        60 => t("After 1 minute away"),
        300 => t("After 5 minutes away"),
        900 => t("After 15 minutes away"),
        3600 => t("After 1 hour away"),
        _ => t("Only when the app restarts"),
    }
}

fn build(win: &Window, col: &gtk::Box) {
    let p = prefs::load();
    let g = group(Some(t("Notifications")), None);
    let w = win.clone();
    g.add(&nav_row(t("Notifications"), Some(t("Background checks, push through ntfy, what to notify about")), Some("preferences-system-notifications-symbolic"), move || w.push(&notifications(&w))));
    col.append(&g);

    let g = group(Some(t("Appearance")), None);
    g.add(&choice_row(t("Theme"), crate::theme::CHOICES.iter().map(|(k, _)| (k.to_string(), theme_name(k).to_string())).collect(), Some(p.theme.clone()), Some("weather-clear-night-symbolic"), |c| {
        prefs::update(|p| p.theme = c.clone());
        crate::theme::apply(&c);
    }));
    g.add(&switch_row(t("Colour from wallpaper"), Some(t("Take all the app's colours and tones from your wallpaper")), Some("applications-graphics-symbolic"), p.wallpaper_colour, |on| {
        let p = prefs::update(|p| p.wallpaper_colour = on);
        crate::theme::set_options(p.wallpaper_colour, p.reduce_transparency);
    }));
    g.add(&switch_row(t("Reduce transparency"), Some(t("Solid header and tab bar, nothing blurred")), Some("view-dual-symbolic"), p.reduce_transparency, |on| {
        let p = prefs::update(|p| p.reduce_transparency = on);
        crate::theme::set_options(p.wallpaper_colour, p.reduce_transparency);
    }));
    g.add(&switch_row(t("Live countdown"), Some(t("While protection is paused, count down in a notification")), Some("alarm-symbolic"), p.live_countdown, |on| {
        prefs::update(|p| p.live_countdown = on);
        if !on {
            crate::bg::live_countdown(None, 0);
        }
    }));
    col.append(&g);

    let footer = if crate::data::lock::enabled() && p.polling {
        t("Background checks are on, so they can still sign in while AdCtrl is locked: your server passwords are then only encrypted with the keyring, as without the app lock. Turn off background checks in Notifications to keep them sealed with your PIN too. AdCtrl has no analytics or tracking.")
    } else {
        t("AdCtrl has no analytics or tracking. It only talks to your own AdGuard Home servers. With push through ntfy on, it also connects to the ntfy server you chose.")
    };
    let g = group(Some(t("Privacy and security")), Some(footer));
    let w = win.clone();
    g.add(&switch_row(t("App lock"), Some(t("Ask for an app PIN (and optionally your fingerprint) when opening AdCtrl. While locked, your server passwords stay encrypted with the PIN and nothing is sent to your servers, unless you turned on background checks")), Some("system-lock-screen-symbolic"), crate::data::lock::enabled(), move |on| {
        if on {
            crate::ui::lock::enable(&w);
        } else {
            crate::ui::lock::disable(&w);
        }
    }));
    if crate::data::lock::enabled() {
        let w = win.clone();
        g.add(&nav_row(t("Change app PIN"), Some(&f("At least {n} digits, separate from your phone's PIN", &[("n", &lock::PIN_MIN)])), Some("dialog-password-symbolic"), move || crate::ui::lock::change(&w)));
        let fp = switch_row(t("Unlock with fingerprint"), Some(t("Your fingerprint, checked by the phone itself. The PIN is still needed after a restart and every 72 hours.")), Some("auth-fingerprint-symbolic"), p.app_lock_fingerprint, {
            let w = win.clone();
            // (Left without the PIN: the row is right again when this page shows, below.)
            move |on| {
                if on == prefs::load().app_lock_fingerprint {
                    return;
                }
                if !on {
                    rt::spawn_local(async { rt::run(lock::disable_fingerprint()).await });
                    return;
                }
                let (w2, stays) = (w.clone(), crate::ui::lock::page_stays(&w));
                crate::ui::lock::before_fingerprint(&w, std::rc::Rc::new(move |at| {
                    if lock::locks() != at {
                        return;
                    }
                    let (w, stays) = (w2.clone(), stays.clone());
                    w.toast(t("Touch the fingerprint sensor"));
                    rt::spawn_local(async move {
                        let ok = crate::ui::lock::turn_on_fingerprint(&w, at, stays).await;
                        if lock::locks() != at {
                            return;
                        }
                        if !ok {
                            w.toast(t("Couldn't set up fingerprint unlock"));
                        }
                        // (Settings may have been left meanwhile: only the row changes, never the page in front.)
                        sync_fp_row();
                    });
                }));
            }
        });
        FP_ROW.with(|r| r.replace(fp.downgrade()));
        fp.connect_map(|r| r.set_active(prefs::load().app_lock_fingerprint));
        g.add(&fp);
        {
            let fp2 = fp.clone();
            let on = p.app_lock_fingerprint;
            rt::spawn_local(async move {
                if !crate::data::fprint::available().await && !on {
                    fp2.set_subtitle(t("Set up a fingerprint on this phone first"));
                    fp2.set_sensitive(false);
                }
            });
        }
        g.add(&choice_row(t("Lock again"), prefs::LOCK_TIMEOUTS.iter().map(|s| (*s, lock_timeout_label(*s).to_string())).collect(), Some(p.lock_timeout), Some("alarm-symbolic"), |s| {
            prefs::update(|p| p.lock_timeout = s);
        }));
        g.add(&switch_row(t("Confirm changes"), Some(t("Ask for your fingerprint or app PIN before anything that changes a server: pausing protection, rules, lists, blocked services, rewrites, clients and settings. Once confirmed, the next minute doesn't ask again")), Some("dialog-password-symbolic"), p.lock_changes, |on| {
            prefs::update(|p| p.lock_changes = on);
        }));
    }
    col.append(&g);
    col.append(&backup_group(win));
}

fn theme_name(k: &str) -> &'static str {
    match k {
        "light" => t("Light"),
        "dark" => t("Dark"),
        "black" => t("Pure black"),
        _ => t("Follow system"),
    }
}

// ---------- Notifications ----------

pub fn notifications(win: &Window) -> adw::NavigationPage {
    let col = column();
    let page = sub_page(t("Notifications"), &scrolled(&col));
    build_notifications(win, &col);
    let w = win.clone();
    // The push status and last checks change by themselves: look again now and then (while the
    // screen exists: the timer holds it only weakly).
    let weak = col.downgrade();
    glib::timeout_add_seconds_local(5, move || {
        let Some(c) = weak.upgrade() else { return glib::ControlFlow::Break };
        if c.is_mapped() && c.focus_child().is_none() && !pressed() {
            clear(&c);
            build_notifications(&w, &c);
        }
        glib::ControlFlow::Continue
    });
    page
}

fn rebuild(win: &Window, col: &gtk::Box) {
    let (w, c) = (win.clone(), col.clone());
    glib::idle_add_local_once(move || {
        clear(&c);
        build_notifications(&w, &c);
    });
}

fn build_notifications(win: &Window, col: &gtk::Box) {
    let p = prefs::load();
    col.append(&label(t("AdGuard Home can't send notifications itself, so AdCtrl checks your servers in the background and tells you when protection is off or paused for too long, a server can't be reached, filter lists stop updating or a new version is out. Push through ntfy can start that check at once. The checks only read; nothing changes on your servers."), &["dim-label"]));
    let g = group(Some(t("Background checks")), Some(t("AdCtrl keeps running in the background while these checks are on, and starts with your phone. They only talk to your own AdGuard Home servers. With the app lock on, your server passwords stay usable in the background while these checks are on (see Privacy and security).")));
    let (w, c) = (win.clone(), col.clone());
    g.add(&switch_row(t("Check in the background"), Some(t("Looks at every saved server and notifies about new problems")), Some("alarm-symbolic"), p.polling, move |on| {
        prefs::update(|p| p.polling = on);
        crate::bg::update_hold();
        // Passwords are sealed with the app lock only while background checks are off.
        if lock::is_open() {
            rt::rt().spawn(crate::data::servers::seal_again());
        }
        rebuild(&w, &c);
    }));
    if p.polling {
        g.add(&choice_row(t("Check every"), prefs::INTERVALS.iter().map(|m| (*m, plural(*m as i64, "{n} minute", "{n} minutes", &[]))).collect(), Some(p.interval_minutes), Some("alarm-symbolic"), |m| {
            prefs::update(|p| p.interval_minutes = m);
        }));
    }
    let (w, c) = (win.clone(), col.clone());
    g.add(&switch_row(t("Run in the background"), Some(t("Keeps AdCtrl running after you close it, and starts it when you log in. Off: no background checks, push or timed pauses while it's closed.")), Some("system-run-symbolic"), p.run_in_background, move |on| {
        prefs::update(|p| p.run_in_background = on);
        crate::bg::update_hold();
        rebuild(&w, &c);
    }));
    let states = crate::data::state::check_states();
    for s in crate::data::servers::all() {
        let st = states.get(&s.id);
        let sub = match st {
            None => t("Not checked yet").to_string(),
            Some(x) if x.last_check_at == 0 => t("Not checked yet").to_string(),
            Some(x) if x.last_result == "ok" => f("Last check {when}", &[("when", &crate::ui::fmt::relative_time(x.last_check_at))]),
            Some(x) => f("Last check {when} couldn't reach the server", &[("when", &crate::ui::fmt::relative_time(x.last_check_at))]),
        };
        g.add(&row(&s.name, Some(&sub), None));
    }
    let w = win.clone();
    g.add(&action_row(t("Check now"), None, Some("view-refresh-symbolic"), move || {
        crate::data::servers::all().iter().for_each(crate::api::signin::ask_again);
        crate::bg::check_now();
        w.toast(t("Checking your servers…"));
    }));
    col.append(&g);

    let g = group(Some(t("Push through ntfy")), Some(t("AdGuard Home can't push anything itself. Turn this on, copy the push address and let something on your network post to it, like a cron job on your router (the README has a one-line example). Every push makes AdCtrl check your servers at once, at most once a minute; what the message says is ignored. The regular background checks keep running as well.")));
    let (w, c) = (win.clone(), col.clone());
    g.add(&switch_row(t("Check when ntfy pushes"), Some(t("Runs the background check right away whenever something posts to AdCtrl's push address")), Some("mail-send-receive-symbolic"), p.push, move |on| {
        prefs::update(|p| {
            p.push = on;
            // A new address each time push is turned on: turning it off makes the old one stop working.
            p.ntfy_topic = if on { crate::bg::new_topic() } else { String::new() };
        });
        crate::bg::update_hold();
        rebuild(&w, &c);
    }));
    if p.push {
        let server = adw::EntryRow::builder().title(t("ntfy server")).text(&p.ntfy_server).show_apply_button(true).build();
        crate::ui::hint::fits(&server);
        let (w, c) = (win.clone(), col.clone());
        server.connect_apply(move |e| {
            let s = e.text().trim().trim_end_matches('/').to_string();
            let ok = s.starts_with("https://") || (s.starts_with("http://") && reqwest::Url::parse(&s).ok().and_then(|u| u.host_str().map(crate::data::servers::is_private_host)).unwrap_or(false));
            if !ok && !s.is_empty() {
                w.toast(t("Use an https:// address (plain http:// only on your own network)."));
                return;
            }
            prefs::update(|p| p.ntfy_server = s.clone());
            crate::bg::update_hold();
            rebuild(&w, &c);
        });
        g.add(&server);
        g.add(&row(t("Its whole address, like https://ntfy.sh"), None, None));
        if !p.polling {
            g.add(&row(t("Turn on Check in the background too: a push only starts that check."), None, Some("dialog-information-symbolic")));
        }
        if let Some(addr) = crate::bg::push_address() {
            match crate::bg::push_status() {
                crate::bg::PushStatus::Failed(reason) => {
                    g.add(&row_tinted(&f("ntfy temporarily unavailable ({reason}): its server can't be reached. The push address stays the same and background checks keep running.", &[("reason", &reason)]), None, "dialog-warning-symbolic", "warn"));
                }
                crate::bg::PushStatus::Connecting if p.polling => {
                    g.add(&row(t("Waiting for ntfy…"), None, Some("content-loading-symbolic")));
                }
                _ => {}
            }
            let url = format!("{addr}?up=1");
            let w = win.clone();
            let shown = url.clone();
            let r = action_row(t("Push address"), Some(&shown), Some("preferences-system-notifications-symbolic"), move || {
                copy(&url);
                w.toast(t("Copied"));
            });
            r.add_suffix(&gtk::Image::from_icon_name("edit-copy-symbolic"));
            g.add(&r);
            g.add(&row(t("Tap to copy. Treat this address like a password: anyone who has it can make AdCtrl check your servers (it never changes anything on them)."), None, None));
        }
    }
    col.append(&g);

    let g = group(Some(t("What to notify about")), Some(t("The first three are on as soon as background checks are. Filter lists and updates are up to you.")));
    let events: [(&str, &str, &str); 5] = [
        ("PROTECTION_OFF", t("Protection turned off"), t("Protection or filtering is switched off until someone turns it back on")),
        ("PAUSED_LONG", t("Paused longer than expected"), t("Protection is paused or off for longer than the time below")),
        ("UNREACHABLE", t("Server unreachable"), t("Two checks in a row couldn't reach AdGuard Home, or its sign-in stopped working")),
        ("LISTS_FAILING", t("Filter lists not updating"), t("Enabled blocklists or allowlists with no rules, or that haven't updated for longer than expected")),
        ("UPDATE", t("AdGuard Home updates"), t("Once for each new version")),
    ];
    for (key, title, sub) in events {
        let (w, c) = (win.clone(), col.clone());
        g.add(&switch_row(title, Some(sub), None, p.on(key), move |on| {
            prefs::update(|p| {
                p.events.retain(|e| e != key);
                if on {
                    p.events.push(key.to_string());
                }
            });
            if key == "PAUSED_LONG" {
                rebuild(&w, &c);
            }
        }));
        if key == "PAUSED_LONG" && p.on(key) {
            g.add(&choice_row(t("Expect protection back within"), prefs::PAUSE_LIMITS.iter().map(|m| (*m, crate::bg::duration_label(*m as i64))).collect(), Some(p.pause_limit_minutes), Some("alarm-symbolic"), |m| {
                prefs::update(|p| p.pause_limit_minutes = m);
            }));
        }
    }
    col.append(&g);
}

// ---------- Export and import ----------

/// What the file is made of, each with what is said when some of it couldn't be read.
fn made_of() -> [(std::path::PathBuf, &'static str); 2] {
    [(crate::data::prefs::path(), t("Settings: some are back to what they were at the start. Check them.")), (crate::data::servers::path(), t("Servers: some may be missing. Add them again."))]
}

/// False, with the reason shown, while something of it can't be opened.
fn can(win: &Window, title: &str) -> bool {
    backup_whole::can(win.widget(), title, &made_of(), false)
}

fn backup_group(win: &Window) -> adw::PreferencesGroup {
    let g = group(Some(t("Export and import")), Some(t("The file holds AdCtrl's settings and your servers' names, addresses and usernames. Passwords, the app lock and trusted certificates are never in it, and an import never switches on plain HTTP.")));
    let w = win.clone();
    g.add(&action_row(t("Export settings"), Some(t("Save them to a file")), Some("document-save-symbolic"), move || export(&w)));
    let w = win.clone();
    g.add(&action_row(t("Import settings"), Some(t("Read them from a file")), Some("document-open-symbolic"), move || import(&w)));
    g
}

fn json_filter() -> gio::ListStore {
    let fl = gtk::FileFilter::new();
    fl.add_suffix("json");
    fl.set_name(Some("JSON"));
    let store = gio::ListStore::new::<gtk::FileFilter>();
    store.append(&fl);
    store
}

fn export(win: &Window) {
    if !can(win, t("No file was written")) {
        return;
    }
    let date = glib::DateTime::now_local().ok().and_then(|d| d.format("%Y-%m-%d").ok()).map(|s| s.to_string()).unwrap_or_default();
    let d = gtk::FileDialog::builder().initial_name(format!("adctrl-settings-{date}.json")).filters(&json_filter()).build();
    let w = win.clone();
    lock::expect_return();
    d.save(Some(win.widget()), gio::Cancellable::NONE, move |r| {
        let Ok(file) = r else { return };
        let text = backup::encode(&backup::current());
        if !can(&w, t("No file was written")) {
            return;
        }
        let ok = file.path().is_some_and(|p| crate::data::save_as::write(&p, text.as_bytes()).is_ok());
        if ok && backup_whole::said_missing(w.widget(), &made_of()) {
            return;
        }
        w.toast(if ok { t("Settings exported") } else { t("Couldn't write the file") });
    });
}

/// Picks a settings file, shows what it would change and applies it after a confirmation.
pub fn import(win: &Window) {
    if !can(win, t("Nothing was restored")) {
        return;
    }
    let d = gtk::FileDialog::builder().filters(&json_filter()).build();
    let w = win.clone();
    lock::expect_return();
    d.open(Some(win.widget()), gio::Cancellable::NONE, move |r| {
        let Ok(file) = r else { return };
        let Some(path) = file.path() else { return };
        let text = match std::fs::metadata(&path) {
            Ok(m) if m.len() as usize <= backup::MAX_BYTES => std::fs::read_to_string(&path).unwrap_or_default(),
            _ => String::new(),
        };
        let b = match backup::parse(&text) {
            Ok(b) => b,
            Err(backup::BackupError::TooNew) => return w.toast(t("This file comes from a newer AdCtrl. Update AdCtrl first.")),
            Err(_) => return w.toast(t("This isn't an AdCtrl settings file")),
        };
        let plan = backup::plan(&b);
        let mut lines = vec![f("The app settings from this file (written on {date}) replace the ones on this phone: theme, live query log, and which notifications you get and how often.", &[("date", &b.created_at.clone().map(|c| c.chars().take(10).collect::<String>()).unwrap_or("?".into()))])];
        if !plan.to_add.is_empty() {
            lines.push(f("Servers that will be added, without a password:\n{servers}", &[("servers", &plan.to_add.iter().map(|s| format!("• {} ({})", if s.name.is_empty() { &s.url } else { &s.name }, s.url)).collect::<Vec<_>>().join("\n"))]));
        }
        if !plan.already_here.is_empty() {
            lines.push(f("Already on this phone, left as they are: {servers}", &[("servers", &plan.already_here.iter().map(|s| if s.name.is_empty() { s.url.clone() } else { s.name.clone() }).collect::<Vec<_>>().join(", "))]));
        }
        lines.push(t("The app lock, saved passwords, trusted certificates and servers you already have don't change. Background checks stay as they are.").into());
        let w2 = w.clone();
        confirm(w.widget(), t("Import these settings?"), &lines.join("\n\n"), t("Import settings"), false, move || {
            let (n, failed) = backup::apply(&b, &plan.to_add);
            let p = prefs::load();
            crate::theme::apply(&p.theme);
            crate::theme::set_options(p.wallpaper_colour, p.reduce_transparency);
            w2.toast(&if failed { t("This couldn't be saved. Is this phone's storage full?").into() } else if n > 0 { f("Settings imported. Servers added: {count}. Enter each one's password under Servers.", &[("count", &n)]) } else { t("Settings imported").into() });
            if n > 0 {
                w2.show_main();
            } else if let Some(p) = w2.nav().visible_page() {
                // The page behind still shows the choices from before.
                p.emit_by_name::<()>("showing", &[]);
            }
        });
    });
}
