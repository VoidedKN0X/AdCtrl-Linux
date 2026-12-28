// SPDX-License-Identifier: GPL-3.0-only
//! AdCtrl for Linux phones: control your AdGuard Home DNS server, on GTK4/libadwaita.

/// A test or debug hook from the environment (`<APP>_TAB`, …): only in builds with the
/// `testhooks` feature; release builds don't read (or contain) them.
#[macro_export]
macro_rules! hook {
    ($name:literal) => {{
        #[cfg(feature = "testhooks")]
        let v = std::env::var($name);
        #[cfg(not(feature = "testhooks"))]
        let v: ::std::result::Result<String, ::std::env::VarError> = Err(std::env::VarError::NotPresent);
        v
    }};
}

/// [hook] for `var_os`.
#[macro_export]
macro_rules! hook_os {
    ($name:literal) => {{
        #[cfg(feature = "testhooks")]
        let v = std::env::var_os($name);
        #[cfg(not(feature = "testhooks"))]
        let v: Option<std::ffi::OsString> = None;
        v
    }};
}

/// Forgets a test hook once it has been used (testhooks builds only).
#[macro_export]
macro_rules! unhook {
    ($name:literal) => {{
        #[cfg(feature = "testhooks")]
        {
            let name: &str = $name;
            unsafe { std::env::remove_var(name) };
        }
    }};
}

mod plain;
mod api;
mod bg;
mod ntfyctrl;
mod data;
mod haptic;
mod i18n;
// (Shared by the Ctrl apps: not every app uses all of it.)
#[allow(dead_code)]
mod intact;
mod logic;
mod rt;
mod saved;
mod theme;
mod ui;

use adw::prelude::*;
use gtk::{gio, glib};

pub const APP_ID: &str = "com.vknxworks.AdCtrl";

/// The app id; test runs (ADCTRL_TEST=1) have their own, so they never talk to the real instance and
/// keep their own keyring items.
pub fn app_id() -> &'static str {
    if test_mode() { "com.vknxworks.AdCtrl.Test" } else { APP_ID }
}

pub fn test_mode() -> bool {
    static T: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *T.get_or_init(|| crate::hook!("ADCTRL_TEST").map(|v| !v.is_empty() && v != "0").unwrap_or(false))
}

/// A light tick through feedbackd (Phosh's haptics), like Android's haptic feedback.
pub fn haptic(event: &'static str) {
    crate::haptic::haptic(crate::app_id(), event);
}

/// What the keyring said about the app lock.
pub fn lock_settled(s: data::lock::Settled) {
    use data::lock::Settled;
    match (s, ui::window::Window::current()) {
        (Settled::Nothing, _) => {}
        (Settled::TurnedOn, Some(w)) => {
            if !ui::lock::answered(&w) {
                w.show_lock();
            }
        }
        (Settled::TurnedOn, None) => data::lock::lock(),
        (Settled::Open, Some(w)) => {
            ui::lock::answered(&w);
            // (The lock's file may have turned out to be damaged only now.)
            if data::lock::lost() {
                ui::window::tell_unreadable(w.widget());
            }
        }
        (Settled::Open, None) => {}
    }
}

fn main() -> glib::ExitCode {
    // The main thread owns the main context from here on: a thread that is ready before run() starts would take it otherwise, and the app wouldn't open.
    let context = gtk::glib::MainContext::default();
    let _main = context.acquire();
    data::guard::harden_process();
    let _ = rt::rt();
    // How the lock's file is, before anything is written.
    data::lock::init();
    data::refused::keep_in(data::state::dir().join("refused"));
    // "Forgot PIN?": what it started is finished before anything shows.
    data::reset::finish();
    // The app lock's state in the keyring and in the app's files are brought in line, off the start
    // path (it asks the keyring). A lock that was taken off by deleting a file comes back on.
    std::thread::spawn(|| {
        let settled = data::lock::reconcile();
        gtk::glib::MainContext::default().invoke(move || {
            data::prefs::repair();
            lock_settled(settled);
        });
    });
    gio::resources_register_include!("adctrl.gresource").expect("bundled resources");
    let app = adw::Application::builder().application_id(app_id()).flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE).build();
    app.connect_startup(|app| {
        // The phone locks its screen or goes to sleep: AdCtrl locks with it.
        data::guard::on_screen_lock(|| {
            if data::lock::enabled() {
                match ui::window::Window::current() {
                    Some(w) => w.show_lock(),
                    None => data::lock::lock(),
                }
            }
        });
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::IconTheme::for_display(&display).add_resource_path("/com/vknxworks/AdCtrl/icons");
        }
        let p = data::prefs::load();
        // Test hooks: ADCTRL_TEST_FONT=1.25 (or CTRL_FONT_SCALE) scales every text like the phone's text size setting.
        #[cfg(feature = "testhooks")]
        ui::soak::font("ADCTRL_TEST_FONT");
        theme::init("/com/vknxworks/AdCtrl", &p.theme, p.wallpaper_colour, p.reduce_transparency);
        let quit = gio::SimpleAction::new("quit", None);
        let a = app.clone();
        quit.connect_activate(move |_, _| a.quit());
        app.add_action(&quit);
        let show = gio::SimpleAction::new("show", None);
        let a = app.clone();
        show.connect_activate(move |_, _| activate(&a, true, None));
        app.add_action(&show);
        // NtfyCtrl wakes AdCtrl for a push or a due check (see ntfyctrl.rs).
        ntfyctrl::install_action(app, bg::on_wake);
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
