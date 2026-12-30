// SPDX-License-Identifier: GPL-3.0-only
//! You (YouScreen.kt): which server you're connected to, the servers and read-only mode, this
//! server's DNS, query log, encryption and DHCP, settings, and About.

use adw::prelude::*;

use crate::i18n::{f, t};
use crate::ui::widgets::*;
use crate::ui::window::Window;

const SPONSOR_URL: &str = "https://github.com/sponsors/VoidedKN0X";
const REPO_URL: &str = "https://github.com/VoidedKN0X/AdCtrl-Linux";
const ISSUES_URL: &str = "https://github.com/VoidedKN0X/AdCtrl-Linux/issues";
const LICENCE_URL: &str = "https://www.gnu.org/licenses/gpl-3.0.html";

pub use crate::ui::widgets::sub_page;

/// For checking screens on a device (ADCTRL_PAGE).
pub fn open_named(w: &Window, name: &str) {
    match name {
        "toast" => w.toast("A message that is long enough to wrap over two lines"),
        "settings" => w.push(&crate::ui::settings::page(w)),
        "notifications" => w.push(&crate::ui::settings::notifications(w)),
        "servers" => w.push(&crate::ui::server_pages::servers(w)),
        "dns" => w.push(&crate::ui::dns::dns_page(w)),
        "dnsserver" => w.push(&crate::ui::dns_server::page(w)),
        "logs" => w.push(&crate::ui::dns::logs_page(w)),
        "encryption" => w.push(&crate::ui::server_pages::encryption(w)),
        "dhcp" => w.push(&crate::ui::server_pages::dhcp(w)),
        "sync" => w.push(&crate::ui::server_pages::sync(w)),
        n if n.starts_with("client:") => w.push(&crate::ui::clients::client_page(w, n[7..].to_string(), false)),
        "lockon" => crate::ui::lock::enable(w),
        "lockoff" => crate::ui::lock::disable(w),
        "add" => w.push(&crate::ui::setup::page(w, None, false)),
        "checkhost" => w.push(&crate::ui::queries::check_host_page(w, "example.com".into(), String::new())),
        _ => w.push(&page(w)),
    }
}

pub fn page(win: &Window) -> adw::NavigationPage {
    let col = column();
    let server = win.server();
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    // The server's initial, else the account picture, or the server icon while not connected.
    let tile: gtk::Widget = match server.as_ref().map(|s| s.initial()) {
        Some(Some(i)) => gtk::Label::builder().label(i).css_classes(["avatar-tile"]).build().upcast(),
        other => {
            let i = gtk::Image::from_icon_name(if other.is_none() { "network-server-symbolic" } else { "avatar-default-symbolic" });
            i.set_pixel_size(32);
            i.add_css_class("avatar-tile");
            i.upcast()
        }
    };
    // Keeps its shape when large text makes the lines next to it taller.
    tile.set_valign(gtk::Align::Center);
    head.append(&tile);
    let info = vbox(4);
    info.set_valign(gtk::Align::Center);
    match &server {
        None => {
            info.append(&label(t("Not connected"), &["you-name"]));
            info.append(&label(t("Add your AdGuard Home server to get started."), &["dim-label"]));
        }
        Some(s) => {
            info.append(&label(&s.name, &["you-name"]));
            info.append(&label(&s.display_url(), &["data"]));
            let ver = win.connection().status.map(|x| x.version).unwrap_or(s.version.clone());
            let mut parts = vec![];
            if !ver.is_empty() {
                parts.push(f("AdGuard Home {version}", &[("version", &ver)]));
            }
            parts.push(f("Signed in as {user}", &[("user", &s.username)]));
            info.append(&label(&parts.join(" · "), &["caption", "dim-label"]));
        }
    }
    head.append(&info);
    col.append(&head);
    if let Some(s) = server.clone() {
        let g = group(None, None);
        let w = win.clone();
        g.add(&nav_row(t("Servers"), Some(t("Switch, add or remove AdGuard Home servers")), Some("network-server-symbolic"), move || w.push(&crate::ui::server_pages::servers(&w))));
        let (w, id) = (win.clone(), s.id.clone());
        g.add(&switch_row(t("Read-only mode"), Some(t("Hide every action that changes something on this server, and refuse to send one")), Some("view-reveal-symbolic"), s.read_only, move |on| {
            if !crate::data::servers::update(&id, |x| x.read_only = on) {
                w.toast(t("This couldn't be saved. Is this phone's storage full?"));
            }
            let w2 = w.clone();
            gtk::glib::idle_add_local_once(move || w2.show_main());
        }));
        col.append(&g);
        let g = group(None, None);
        let w = win.clone();
        g.add(&nav_row(t("Upstream DNS"), Some(t("Upstream, fallback, bootstrap and private reverse DNS servers, mode and cache")), Some("network-transmit-receive-symbolic"), move || w.push(&crate::ui::dns::dns_page(&w))));
        let w = win.clone();
        g.add(&nav_row(t("DNS server settings"), Some(t("How blocked names are answered, rate limit, DNSSEC and client subnet")), Some("emblem-system-symbolic"), move || w.push(&crate::ui::dns_server::page(&w))));
        let w = win.clone();
        g.add(&nav_row(t("Query log and statistics"), Some(t("How long they're kept, and clearing them")), Some("document-open-recent-symbolic"), move || w.push(&crate::ui::dns::logs_page(&w))));
        let w = win.clone();
        g.add(&nav_row(t("Encryption"), Some(t("HTTPS, encrypted DNS and the certificate's expiry")), Some("channel-secure-symbolic"), move || w.push(&crate::ui::server_pages::encryption(&w))));
        // AdGuard Home's own DHCP server: only offered while it is switched on, on this server.
        let snap = crate::ui::overview::snapshot();
        if snap.server_id == s.id && snap.dhcp.map(|d| d.enabled).unwrap_or(false) {
            let w = win.clone();
            g.add(&nav_row(t("DHCP"), Some(t("Leases and static leases of AdGuard Home's DHCP server")), Some("network-wired-symbolic"), move || w.push(&crate::ui::server_pages::dhcp(&w))));
        }
        col.append(&g);
    }
    let g = group(None, None);
    let w = win.clone();
    g.add(&nav_row(t("Settings"), Some(t("Appearance, privacy and app lock")), Some("emblem-system-symbolic"), move || w.push(&crate::ui::settings::page(&w))));
    col.append(&g);
    let g = group(Some(t("About")), None);
    for (title, sub, icon, url) in [
        (t("Report a bug"), t("Found a problem or have an idea? Open an issue on GitHub"), "dialog-warning-symbolic", ISSUES_URL),
        (t("Source code"), "github.com/VoidedKN0X/AdCtrl-Linux", "text-x-generic-symbolic", REPO_URL),
        (t("Licence"), t("GNU General Public License v3.0"), "x-office-document-symbolic", LICENCE_URL),
    ] {
        let w = win.clone();
        g.add(&nav_row(title, Some(sub), Some(icon), move || open_uri(w.widget(), url)));
    }
    col.append(&g);
    let w = win.clone();
    let support = pill(t("Support AdCtrl"), true, move |_| open_uri(w.widget(), SPONSOR_URL));
    support.set_margin_top(8);
    col.append(&support);
    let s = label(t("AdCtrl is free and open source. Sponsor development on GitHub"), &["caption", "dim-label"]);
    s.set_justify(gtk::Justification::Center);
    s.set_halign(gtk::Align::Center);
    col.append(&s);
    let b = label(t("GOOGLE-FREE · TELEMETRY-FREE · ARM64"), &["footer-badges"]);
    // (The whole width: at its own width GTK broke it although it fits.)
    b.set_justify(gtk::Justification::Center);
    b.set_xalign(0.5);
    b.set_margin_top(16);
    col.append(&b);
    let v = label(&format!("AdCtrl {} · VKNXWorks", env!("CARGO_PKG_VERSION")), &["data"]);
    v.set_halign(gtk::Align::Center);
    col.append(&v);
    sub_page(t("You"), &scrolled(&col))
}
