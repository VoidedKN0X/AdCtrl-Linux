// SPDX-License-Identifier: GPL-3.0-only
//! Adding an AdGuard Home server, or changing one (SetupScreen.kt, SecurityDialogs.kt): GET
//! /control/status with the username and password proves the address, the sign-in and the version.
//! An untrusted certificate is shown by its SHA-256 fingerprint to confirm and pin first (nothing has
//! been sent at that point). Only the address typed here is ever used for this server.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;

use crate::api::client::Mode;
use crate::api::models::ServerStatus;
use crate::api::{AghClient, AghError, AghVersion};
use crate::data::servers::{self, AddressProblem, Server};
use crate::i18n::{f, t};
use crate::rt;
use crate::ui::widgets::*;
use crate::ui::window::Window;

struct Form {
    existing: Option<Server>,
    existing_pw: RefCell<String>,
    name: adw::EntryRow,
    address: adw::EntryRow,
    username: adw::EntryRow,
    password: adw::PasswordEntryRow,
    address_note: gtk::Label,
    http_group: adw::PreferencesGroup,
    http: adw::SwitchRow,
    error: gtk::Label,
    connect: gtk::Button,
    spinner: adw::Spinner,
    pin: RefCell<(Option<String>, String)>,
    content: gtk::Box,
    first: bool,
}

pub fn page(win: &Window, existing: Option<Server>, first: bool) -> adw::NavigationPage {
    let content = column();
    let form_box = vbox(12);
    content.append(&form_box);
    if first {
        let brand = label("VKNXWORKS · CTRL", &["brand"]);
        form_box.append(&brand);
        let badge = gtk::Image::from_icon_name("adctrl-shield-symbolic");
        badge.set_pixel_size(32);
        let tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        tile.add_css_class("lock-badge");
        tile.set_halign(gtk::Align::Start);
        badge.set_hexpand(true);
        tile.append(&badge);
        form_box.append(&tile);
        form_box.append(&label(t("Add your AdGuard Home"), &["title-1"]));
        form_box.append(&label(t("Enter the address you open AdGuard Home's web interface on, and the username and password you sign in with there."), &["dim-label"]));
        if let Some(why) = crate::ui::backup_whole::why_empty(&crate::data::servers::path(), false) {
            form_box.append(&label(why, &["error"]));
        }
    }
    let fields = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
    let address = adw::EntryRow::builder().title(t("Address")).text(existing.as_ref().map(|s| s.url.as_str()).unwrap_or("")).input_purpose(gtk::InputPurpose::Url).build();
    crate::ui::hint::fits(&address);
    let name = adw::EntryRow::builder().title(t("Name (optional)")).text(existing.as_ref().map(|s| s.name.as_str()).unwrap_or("")).build();
    crate::ui::hint::fits(&name);
    let username = adw::EntryRow::builder().title(t("Username")).text(existing.as_ref().map(|s| s.username.as_str()).unwrap_or("")).build();
    crate::ui::hint::fits(&username);
    let password = adw::PasswordEntryRow::builder().title(t("Password")).build();
    crate::ui::hint::fits(&password);
    for r in [address.upcast_ref::<gtk::Widget>(), name.upcast_ref(), username.upcast_ref(), password.upcast_ref()] {
        fields.append(r);
    }
    form_box.append(&fields);
    let address_note = label(t("Without http://, AdCtrl uses HTTPS. AdCtrl only ever connects to the address you enter here."), &["caption", "dim-label"]);
    form_box.append(&address_note);
    form_box.append(&label(t("Defaults to the address, like \"Primary\" or \"Secondary\""), &["caption", "dim-label"]));
    let http_group = group(None, Some(t("Only for addresses on your own network or Tailscale. A name like adguard.lan or adguard.tailnet-name.ts.net must also point to a private or Tailscale address, or AdCtrl won't connect. HTTPS is safer: see the README's recommended setup.")));
    let http = adw::SwitchRow::builder().title(t("Allow plain HTTP for this server")).subtitle(t("Your password and query log travel unencrypted on your network")).active(existing.as_ref().map(|s| s.allow_http).unwrap_or(false)).build();
    http_group.add(&http);
    form_box.append(&http_group);
    let error = label("", &["error"]);
    form_box.append(&error);
    let connect = pill(t("Connect"), true, |_| {});
    form_box.append(&connect);
    let spinner = adw::Spinner::new();
    spinner.set_visible(false);
    form_box.append(&spinner);
    if first {
        let w = win.clone();
        let imp = flat(t("Import settings from a file"), move |_| crate::ui::settings::import(&w));
        form_box.append(&imp);
    }
    let pin = existing.as_ref().map(|s| (Some(s.host()), s.cert_pin.clone())).unwrap_or((None, String::new()));
    let form = Rc::new(Form { existing: existing.clone(), existing_pw: RefCell::new(String::new()), name, address, username, password, address_note, http_group, http, error, connect, spinner, pin: RefCell::new(pin), content: content.clone(), first });
    if let Some(s) = existing.clone() {
        let fm = form.clone();
        rt::spawn_local(async move {
            // Asked again while the form is open, as long as the keyring doesn't answer.
            let weak = Rc::downgrade(&fm);
            drop(fm);
            loop {
                let id = s.id.clone();
                let pw = rt::run(async move { servers::password(&id).await }).await;
                let Some(fm) = weak.upgrade() else { return };
                if let Ok(pw) = pw {
                    fm.existing_pw.replace(pw);
                    validate(&fm);
                    return;
                }
                drop(fm);
                gtk::glib::timeout_future_seconds(5).await;
            }
        });
    }
    // For checking on a device: ADCTRL_FILL=address,username,password[,http] fills the form.
    if let Ok(fill) = crate::hook!("ADCTRL_FILL") {
        let parts: Vec<&str> = fill.splitn(4, ',').collect();
        if parts.len() >= 3 {
            if parts.get(3) == Some(&"http") {
                set_quietly(&form.http, true);
            }
            form.address.set_text(parts[0]);
            form.username.set_text(parts[1]);
            form.password.set_text(parts[2]);
            let (w, fm) = (win.clone(), form.clone());
            gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(800), move || {
                if fm.connect.is_sensitive() {
                    do_connect(&w, &fm);
                } else {
                    eprintln!("setup: connect not possible");
                }
            });
        }
    }
    validate(&form);
    for e in [form.address.upcast_ref::<gtk::Editable>(), form.username.upcast_ref(), form.password.upcast_ref()] {
        let fm = form.clone();
        e.connect_changed(move |_| validate(&fm));
    }
    {
        let (fm, w) = (form.clone(), win.clone());
        form.http.connect_active_notify(move |s| {
            if s.is_active() && s.widget_name() != "quiet" {
                let host = reqwest::Url::parse(&servers::parse_address(&fm.address.text()).unwrap_or_default()).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
                let (s2, fm2) = (s.clone(), fm.clone());
                let d = adw::AlertDialog::new(Some(t("Use plain HTTP?")), Some(&f("AdCtrl will talk to {host} without encryption. AdGuard Home sends your username and password with every request, and the query log shows what everyone on your network visits, so anyone who can watch your network can read both. Only do this on a network you trust.", &[("host", &host)])));
                d.add_responses(&[("cancel", t("Cancel")), ("ok", t("Allow HTTP"))]);
                d.set_response_appearance("ok", adw::ResponseAppearance::Destructive);
                d.connect_response(None, move |_, r| {
                    if r != "ok" {
                        set_quietly(&s2, false);
                    }
                    validate(&fm2);
                });
                d.present(Some(w.widget()));
            }
            validate(&fm);
        });
    }
    {
        let (fm, w) = (form.clone(), win.clone());
        form.connect.connect_clicked(move |_| do_connect(&w, &fm));
        let (fm, w) = (form.clone(), win.clone());
        form.password.connect_entry_activated(move |_| {
            if fm.connect.is_sensitive() {
                do_connect(&w, &fm);
            }
        });
    }
    let sc = scrolled(&content);
    let title = if existing.is_some() { t("Change server") } else { t("Add server") };
    let p = if first {
        let tv = adw::ToolbarView::new();
        tv.add_top_bar(&adw::HeaderBar::builder().show_title(false).build());
        tv.set_content(Some(&sc));
        adw::NavigationPage::builder().title("AdCtrl").child(&tv).build()
    } else {
        sub_page_like(title, &sc)
    };
    p.connect_hidden(|_| servers::end_setup());
    p
}

fn sub_page_like(title: &str, child: &impl IsA<gtk::Widget>) -> adw::NavigationPage {
    crate::ui::you::sub_page(title, child)
}

fn reusable(fm: &Form) -> bool {
    let Some(s) = &fm.existing else { return false };
    !fm.existing_pw.borrow().is_empty() && servers::parse_address(&fm.address.text()).ok().as_deref() == Some(s.url.as_str()) && fm.username.text().trim() == s.username
}

fn validate(fm: &Form) {
    let text = fm.address.text().to_string();
    let parsed = servers::parse_address(&text);
    let is_http = match &parsed {
        Ok(b) => b.starts_with("http://"),
        Err(_) => false,
    };
    match &parsed {
        _ if text.trim().is_empty() => {
            fm.address_note.set_label(t("Without http://, AdCtrl uses HTTPS. AdCtrl only ever connects to the address you enter here."));
            fm.address_note.remove_css_class("error");
        }
        Ok(b) => {
            fm.address_note.set_label(&f("Connects to {address}, and only to this address", &[("address", b)]));
            fm.address_note.remove_css_class("error");
        }
        Err((AddressProblem::HttpPublic, _)) => {
            fm.address_note.set_label(t("Plain http:// is only allowed for addresses on your own network or Tailscale (like 192.168.x.x, 100.x.y.z, adguard.lan or adguard.tailnet-name.ts.net), because AdGuard Home sends your password with every request. Use https:// for this address."));
            fm.address_note.add_css_class("error");
        }
        Err(_) => {
            fm.address_note.set_label(t("That doesn't look like a web address."));
            fm.address_note.add_css_class("error");
        }
    }
    fm.http_group.set_visible(is_http);
    let reuse = reusable(fm);
    fm.password.set_title(if fm.existing.is_some() && !reuse && fm.password.text().is_empty() { t("Enter the password again: it's only reused for the same address and username.") } else { t("Password") });
    let ok = parsed.is_ok() && !fm.username.text().trim().is_empty() && (!fm.password.text().is_empty() || reuse) && (!is_http || fm.http.is_active());
    fm.connect.set_sensitive(ok && !fm.spinner.is_visible());
}

fn do_connect(win: &Window, fm: &Rc<Form>) {
    let Ok(base) = servers::parse_address(&fm.address.text()) else { return };
    let url = reqwest::Url::parse(&base).unwrap();
    let host = url.host_str().unwrap_or("").trim_matches(['[', ']']).to_string();
    let port = url.port_or_known_default().unwrap_or(443);
    let secret = if fm.password.text().is_empty() && reusable(fm) { fm.existing_pw.borrow().clone() } else { fm.password.text().to_string() };
    let is_https = base.starts_with("https://");
    let (pinned_host, pin) = fm.pin.borrow().clone();
    let draft = Server {
        id: fm.existing.as_ref().map(|s| s.id.clone()).unwrap_or_default(),
        name: fm.name.text().trim().to_string(),
        url: base.clone(),
        username: fm.username.text().trim().to_string(),
        cert_pin: if is_https && pinned_host.as_deref().map(|h| h.eq_ignore_ascii_case(&host)).unwrap_or(false) { pin } else { String::new() },
        allow_http: !is_https && fm.http.is_active(),
        read_only: fm.existing.as_ref().map(|s| s.read_only).unwrap_or(false),
        version: String::new(),
        sign_in: String::new(),
    };
    fm.error.set_label("");
    fm.spinner.set_visible(true);
    fm.connect.set_sensitive(false);
    fm.connect.set_label(t("Connecting…"));
    servers::begin_setup(&base, draft.allow_http);
    let (w, fm) = (win.clone(), fm.clone());
    rt::spawn_local(async move {
        let api = AghClient::new(draft.clone(), Mode::Setup(secret.clone()));
        let r = rt::run(async move {
            let s = api.status().await?;
            if !AghVersion::parse(&s.version).supported() {
                return Err(AghError::TooOld(s.version));
            }
            Ok(s)
        })
        .await;
        fm.spinner.set_visible(false);
        fm.connect.set_label(t("Connect"));
        validate(&fm);
        match r {
            Ok(status) => {
                let name = if draft.name.is_empty() { host.clone() } else { draft.name.clone() };
                connected(&w, &fm, Server { name, version: status.version.clone(), ..draft }, secret, status);
            }
            Err(e @ (AghError::UntrustedCertificate | AghError::PinMismatch)) => {
                let changed = e == AghError::PinMismatch;
                let h = host.clone();
                match rt::run(async move { crate::api::tls::fetch_leaf(&h, port).await }).await {
                    Some(cert) => trust_dialog(&w, &fm, cert, changed),
                    None => fm.error.set_label(&e.message(&host)),
                }
            }
            Err(e) => {
                if crate::hook_os!("ADCTRL_FILL").is_some() {
                    eprintln!("setup: {e:?}");
                }
                fm.error.set_label(&e.message(&host));
            }
        }
    });
}

fn trust_dialog(win: &Window, fm: &Rc<Form>, cert: crate::api::tls::CertInfo, changed: bool) {
    let b = vbox(10);
    if changed {
        b.append(&label(&f("{host} now presents a different certificate from the one you trusted. Only continue if you replaced or renewed it yourself.", &[("host", &cert.host)]), &["error"]));
    } else {
        b.append(&label(&f("{host} uses a certificate your phone doesn't know, like a self-signed certificate.", &[("host", &cert.host)]), &[]));
    }
    b.append(&label(t("Check that this SHA-256 fingerprint matches your certificate (on the server: openssl x509 -in cert.pem -noout -fingerprint -sha256):"), &[]));
    b.append(&code(&cert.fingerprint, false));
    if !cert.subject.is_empty() {
        b.append(&label(&f("Issued to: {subject}", &[("subject", &cert.subject)]), &["caption", "dim-label"]));
    }
    b.append(&label(t("From now on AdCtrl only accepts this exact certificate from this server."), &["caption", "dim-label"]));
    let d = adw::AlertDialog::new(Some(if changed { t("Certificate changed") } else { t("Trust this certificate?") }), None);
    d.set_extra_child(Some(&b));
    d.add_responses(&[("cancel", t("Cancel")), ("ok", t("Trust"))]);
    d.set_response_appearance("ok", if changed { adw::ResponseAppearance::Destructive } else { adw::ResponseAppearance::Suggested });
    let (w, fm2) = (win.clone(), fm.clone());
    d.connect_response(None, move |_, r| {
        if r == "ok" {
            fm2.pin.replace((Some(cert.host.clone()), cert.fingerprint.clone()));
            do_connect(&w, &fm2);
        }
    });
    d.present(Some(win.widget()));
}

fn connected(win: &Window, fm: &Rc<Form>, server: Server, secret: String, status: ServerStatus) {
    clear(&fm.content);
    let c = &fm.content;
    let icon = gtk::Image::from_icon_name("network-server-symbolic");
    icon.set_pixel_size(48);
    icon.add_css_class("accent");
    icon.set_halign(gtk::Align::Start);
    c.append(&icon);
    c.append(&label(&f("Connected to {server}", &[("server", &server.name)]), &["title-1"]));
    c.append(&label(&format!("{}  ·  {}", f("AdGuard Home {version}", &[("version", &status.version)]), f("Signed in as {user}", &[("user", &server.username)])), &["dim-label"]));
    let g = group(None, None);
    g.add(&row(if status.protection_enabled { t("Protection is on") } else { t("Protection is off") }, Some(&crate::ui::overview::dns_summary(&status)), Some("adctrl-shield-symbolic")));
    let how = if server.is_http() { t("Plain HTTP on your network") } else if !server.cert_pin.is_empty() { t("Pinned certificate") } else { t("Certificate trusted by your phone") };
    g.add(&row(&server.display_url(), Some(how), Some(if server.is_http() { "dialog-warning-symbolic" } else { "channel-secure-symbolic" })));
    c.append(&g);
    let g = group(None, None);
    let ro = adw::SwitchRow::builder().title(t("Read-only mode")).subtitle(t("Hide every action that changes something on this server, and refuse to send one")).active(server.read_only).build();
    g.add(&ro);
    c.append(&g);
    let (w, editing) = (win.clone(), fm.existing.is_some());
    let first = fm.first;
    let cont = pill(if editing { t("Save changes") } else { t("Continue") }, true, move |_| {
        let mut s = server.clone();
        s.read_only = ro.is_active();
        if s.id.is_empty() {
            s.id = servers::new_id();
        }
        s.sign_in = servers::new_id();
        let (w2, s2, pw) = (w.clone(), s.clone(), secret.clone());
        rt::spawn_local(async move {
            let (id, name) = (s2.id.clone(), s2.name.clone());
            crate::data::guard::ask_again();
            // (The password first: without it the server is of no use. Should the server not be saved after that, the old
            // password comes back, or it would be sent to the old address.)
            let before = rt::run(async move {
                let before = servers::stored_secret(&id).await.ok()?;
                servers::save_password(&id, &name, &pw).await.then_some(before)
            })
            .await;
            let Some(before) = before else {
                w2.toast(t("This phone's keyring didn't answer, so nothing was changed. Try again."));
                return;
            };
            if !servers::save(&s2, true) {
                let (id, name) = (s2.id.clone(), s2.name.clone());
                rt::run(async move { servers::put_password_back(&id, &name, before).await }).await;
                w2.toast(t("This couldn't be saved. Is this phone's storage full?"));
                return;
            }
            servers::end_setup();
            let _ = first;
            w2.show_main();
        });
    });
    c.append(&cont);
    if crate::hook!("ADCTRL_FILL").is_ok() {
        gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(800), move || cont.emit_clicked());
    }
}
