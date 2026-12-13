// SPDX-License-Identifier: GPL-3.0-only
//! AdCtrl for Linux phones: control your AdGuard Home DNS server, on GTK4/libadwaita.

mod api;
mod bg;
mod data;
mod i18n;
mod logic;
mod rt;
mod theme;
mod ui;

use adw::prelude::*;
use gtk::{gio, glib};

pub const APP_ID: &str = "com.vknxworks.AdCtrl";

fn main() -> glib::ExitCode {
    let _ = rt::rt();
    gio::resources_register_include!("adctrl.gresource").expect("bundled resources");
    let app = adw::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE).build();
    app.connect_startup(|app| {
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::IconTheme::for_display(&display).add_resource_path("/com/vknxworks/AdCtrl/icons");
        }
        let p = data::prefs::load();
        theme::init("/com/vknxworks/AdCtrl", &p.theme);
        theme::set_options(p.system_accent, p.reduce_transparency);
        let quit = gio::SimpleAction::new("quit", None);
        let a = app.clone();
        quit.connect_activate(move |_, _| a.quit());
        app.add_action(&quit);
        let show = gio::SimpleAction::new("show", None);
        let a = app.clone();
        show.connect_activate(move |_, _| activate(&a, true, None));
        app.add_action(&show);
        bg::start(app);
    });
    // The .desktop actions (Android's app shortcuts): adctrl --shortcut pause|queries|search|blocked.
    app.connect_command_line(|app, cl| {
        let args: Vec<String> = cl.arguments().iter().map(|a| a.to_string_lossy().to_string()).collect();
        let background = args.iter().any(|a| a == "--background");
        let shortcut = args.iter().position(|a| a == "--shortcut").and_then(|i| args.get(i + 1).cloned());
        activate(app, !background, shortcut);
        glib::ExitCode::SUCCESS
    });
    let args: Vec<String> = std::env::args().collect();
    app.run_with_args(&args)
}

fn activate(app: &adw::Application, show: bool, shortcut: Option<String>) {
    if let Some(w) = ui::window::Window::current() {
        if show {
            w.present();
        }
        if let Some(s) = shortcut {
            w.shortcut(&s);
        }
        return;
    }
    if !show {
        // Background only: no window until AdCtrl is opened.
        return;
    }
    let win = ui::window::Window::new(app);
    win.present();
    win.start();
    if let Some(s) = shortcut {
        win.shortcut(&s);
    }
}
