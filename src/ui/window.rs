// SPDX-License-Identifier: GPL-3.0-only
//! The window: navigation, toasts, the active server's connection, the app lock and the shortcuts.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;

use crate::api::models::ServerStatus;
use crate::api::{AghClient, AghError, AghVersion};
use crate::data::servers::{self, Server};
use crate::rt;

/// The active server's last status: what it runs, and whether it can be reached right now.
#[derive(Clone, Default)]
pub struct Connection {
    pub status: Option<ServerStatus>,
    pub error: Option<AghError>,
    pub loading: bool,
}

#[derive(Default)]
pub struct Hooks {
    pub select_tab: Option<Rc<dyn Fn(&str)>>,
    pub open_pause: Option<Rc<dyn Fn()>>,
    pub set_search: Option<Rc<dyn Fn(crate::logic::ops::QuerySearch)>>,
    pub focus_search: Option<Rc<dyn Fn()>>,
    pub overview_refresh: Option<Rc<dyn Fn()>>,
}

#[derive(Clone)]
pub struct Window(Rc<Inner>);

struct Inner {
    win: adw::ApplicationWindow,
    nav: adw::NavigationView,
    toasts: adw::ToastOverlay,
    /// Above everything: where the easter eggs play.
    layer: gtk::Overlay,
    connection: RefCell<Connection>,
    listeners: RefCell<Vec<Box<dyn Fn(&Connection) -> bool>>>,
    hooks: RefCell<Hooks>,
    pending_shortcut: RefCell<Option<String>>,
}

thread_local! {
    static CURRENT: RefCell<Option<Window>> = const { RefCell::new(None) };
}

impl Window {
    pub fn new(app: &adw::Application) -> Self {
        // (Each saved sign-in may go out once more.)
        crate::data::refused::start_anew();
        let nav = adw::NavigationView::new();
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&nav));
        let layer = gtk::Overlay::new();
        layer.set_child(Some(&toasts));
        let win = adw::ApplicationWindow::builder().application(app).title("AdCtrl").default_width(400).default_height(800).width_request(360).height_request(120).build();
        crate::ui::cover::install(&win, &layer);
        crate::ui::calm::dialogs(&win);
        crate::ui::inview::pages(&win);
        crate::ui::touchtext::install(&win);
        crate::ui::widgets::watch_press(&win);
        crate::ui::release::watch(&win, &nav);
        win.connect_close_request(|w| {
            if crate::bg::wanted() {
                // Background checks and timed jobs keep running; the app locks.
                crate::data::lock::lock();
                w.set_visible(false);
                gtk::glib::Propagation::Stop
            } else {
                CURRENT.with(|c| c.replace(None));
                gtk::glib::Propagation::Proceed
            }
        });
        win.connect_is_active_notify(|w| {
            if !w.is_active() {
                crate::data::lock::left_app();
            } else {
                if crate::data::lock::needs_unlock() {
                    if let Some(me) = Window::current() {
                        me.show_lock();
                    }
                }
                crate::data::away::here();
            }
        });
        let this = Self(Rc::new(Inner {
            win,
            nav,
            toasts,
            layer,
            connection: RefCell::new(Connection::default()),
            listeners: RefCell::new(vec![]),
            hooks: RefCell::new(Hooks::default()),
            pending_shortcut: RefCell::new(None),
        }));
        CURRENT.with(|c| c.replace(Some(this.clone())));
        crate::ui::lock::serve_confirmations(&this);
        this
    }

    pub fn current() -> Option<Window> {
        CURRENT.with(|c| c.borrow().clone())
    }
    pub fn present(&self) {
        // Locked before it's on the screen again, not once it is.
        if crate::data::lock::enabled() && crate::data::lock::needs_unlock() {
            self.show_lock();
        }
        self.0.win.present();
    }
    pub fn widget(&self) -> &adw::ApplicationWindow {
        &self.0.win
    }
    pub fn layer(&self) -> &gtk::Overlay {
        &self.0.layer
    }
    pub fn nav(&self) -> &adw::NavigationView {
        &self.0.nav
    }
    pub fn push(&self, p: &adw::NavigationPage) {
        // A selectable label never selects itself (and shows the keyboard's selection handles) on focus.
        if let Some(st) = gtk::Settings::default() {
            st.set_gtk_label_select_on_focus(false);
        }
        self.0.nav.push(p);
        // AdwNavigationView focuses the new page's first text field: that would pop up the keyboard,
        // which Android doesn't do. Tapping the field still does.
        let page = p.downgrade();
        gtk::glib::idle_add_local_once(move || {
            if let Some(r) = page.upgrade().and_then(|p| p.root())
                && r.focus().is_some_and(|f| f.is::<gtk::Text>() || f.is::<gtk::Label>() || f.is::<gtk::TextView>())
                && r.downcast_ref::<adw::ApplicationWindow>().is_none_or(|w| w.visible_dialog().is_none())
            {
                r.set_focus(None::<&gtk::Widget>);
            }
        });
    }
    pub fn pop(&self) {
        self.0.nav.pop();
    }
    /// Messages sit above the floating tab bar while the tabs show, not on it.
    fn lift_toasts(&self) {
        if self.0.nav.visible_page().and_then(|p| p.tag()).is_some_and(|t| t == "home") {
            self.0.toasts.add_css_class("above-bar");
        } else {
            self.0.toasts.remove_css_class("above-bar");
        }
    }
    pub fn toast(&self, t: &str) {
        // A long text wraps instead of being cut off at the edge of the message. A short one stays whole (the message would break its only word).
        let toast = adw::Toast::new("");
        // Fewer characters a line when the text is large, or the message is measured wider than the screen,
        // too low for its lines, and the first and last line are cut off.
        let chars = (30.0 * 98304.0 / gtk::Settings::default().map_or(98304, |s| s.gtk_xft_dpi()).max(98304) as f64) as i32;
        let label = gtk::Label::builder().label(t).wrap(t.chars().count() as i32 > chars).wrap_mode(gtk::pango::WrapMode::WordChar).max_width_chars(chars).justify(gtk::Justification::Center).build();
        toast.set_custom_title(Some(&label));
        toast.set_timeout(4);
        self.lift_toasts();
        self.0.toasts.add_toast(toast);
    }
    /// A toast with an action (Undo), shown longer.
    pub fn toast_action(&self, t: &str, label: &str, on: impl Fn() + 'static) {
        let toast = adw::Toast::builder().timeout(8).build();
        crate::ui::toast_button::set(&toast, t, label, on);
        self.lift_toasts();
        self.0.toasts.add_toast(toast);
    }
    pub fn hooks(&self) -> std::cell::RefMut<'_, Hooks> {
        self.0.hooks.borrow_mut()
    }

    pub fn server(&self) -> Option<Server> {
        servers::active()
    }
    pub fn client(&self) -> Option<AghClient> {
        self.server().map(|s| AghClient::ui(&s))
    }
    pub fn read_only(&self) -> bool {
        self.server().map(|s| s.read_only).unwrap_or(true)
    }
    pub fn host(&self) -> String {
        self.server().map(|s| s.host()).unwrap_or_default()
    }
    pub fn error_text(&self, e: &AghError) -> String {
        e.message(&self.host())
    }
    pub fn toast_error(&self, e: &AghError) {
        self.toast(&self.error_text(e));
    }

    // ---------- Connection ----------

    pub fn connection(&self) -> Connection {
        self.0.connection.borrow().clone()
    }

    /// [f] runs on every change until it returns false (its widget is gone).
    pub fn on_connection(&self, f: impl Fn(&Connection) -> bool + 'static) {
        self.0.listeners.borrow_mut().push(Box::new(f));
    }

    /// [f] runs when the server answers again after a connection problem, as long as [page] lives: for what failed meanwhile.
    pub fn on_back(&self, page: &impl IsA<gtk::Widget>, f: impl Fn() + 'static) {
        let (page, failed, f) = (page.as_ref().downgrade(), std::cell::Cell::new(false), Rc::new(f));
        self.on_connection(move |c| {
            if page.upgrade().is_none() {
                return false;
            }
            if c.error.is_some() {
                failed.set(true);
            } else if !c.loading && failed.replace(false) {
                let f = f.clone();
                gtk::glib::idle_add_local_once(move || f());
            }
            true
        });
    }

    /// Something was loaded while a connection problem shows: is that over? (Only after an answer: a load that fails costs one
    /// request, as AdGuard Home counts the wrong passwords.)
    pub fn check_again(&self) {
        let c = self.connection();
        if c.error.is_some() && !c.loading {
            self.refresh_status();
        }
    }

    /// The user asks: one request goes out also with a sign-in that the server refused (api/signin.rs), and the keyring
    /// may show its password prompt once more.
    pub fn ask_again(&self) {
        crate::data::guard::ask_again();
        if let Some(s) = self.server() {
            crate::api::signin::ask_again(&s);
        }
    }

    fn set_connection(&self, c: Connection) {
        self.0.connection.replace(c.clone());
        let list = std::mem::take(&mut *self.0.listeners.borrow_mut());
        let kept: Vec<_> = list.into_iter().filter(|f| f(&c)).collect();
        self.0.listeners.borrow_mut().extend(kept);
    }

    /// A screen fetched the status itself: share it.
    pub fn report_status(&self, s: &ServerStatus) {
        let v = AghVersion::parse(&s.version);
        self.set_connection(Connection { status: Some(s.clone()), error: (!v.supported()).then(|| AghError::TooOld(s.version.clone())), loading: false });
    }

    /// A request failed in a way that affects the whole connection.
    pub fn report_error(&self, e: &AghError) {
        if !e.affects_connection() {
            return;
        }
        let mut c = self.connection();
        c.error = Some(e.clone());
        c.loading = false;
        self.set_connection(c);
    }

    pub fn refresh_status(&self) {
        let Some(api) = self.client() else { return };
        let mut c = self.connection();
        c.loading = true;
        self.set_connection(c);
        let w = self.clone();
        rt::spawn_local(async move {
            match rt::run(async move { api.status().await }).await {
                Ok(s) => {
                    if let Some(srv) = w.server() {
                        if srv.version != s.version {
                            servers::update(&srv.id, |x| x.version = s.version.clone());
                        }
                    }
                    w.report_status(&s);
                }
                Err(e) => {
                    let mut c = w.connection();
                    c.loading = false;
                    c.error = Some(e);
                    w.set_connection(c);
                }
            }
        });
    }

    // ---------- Pages ----------

    pub fn start(&self) {
        let me = self.clone();
        crate::saved::on_failure(move || {
            let now = me.0.win.is_visible() && !crate::ui::cover::shown(&me.0.win) && !crate::data::lock::needs_unlock();
            if now {
                me.toast(crate::i18n::t("This couldn't be saved. Is this phone's storage full?"));
            }
            now
        });
        if crate::data::lock::needs_unlock() {
            crate::data::lock::lock();
        }
        self.show_main();
        if crate::data::lock::enabled() && crate::data::lock::is_locked() {
            self.show_lock();
        }
        tell_unreadable(self.widget());
        crate::saved::later();
    }

    /// Setup when there's no server, else the tabs.
    pub fn show_main(&self) {
        self.0.listeners.borrow_mut().clear();
        *self.0.hooks.borrow_mut() = Hooks::default();
        if servers::all().is_empty() {
            self.0.nav.replace(&[crate::ui::setup::page(self, None, true)]);
            return;
        }
        self.set_connection(Connection::default());
        self.0.nav.replace(&[crate::ui::home::page(self)]);
        self.refresh_status();
        crate::ui::overview::clean_ended_pauses(self);
        self.run_pending_shortcut();
    }

    pub fn show_lock(&self) {
        if crate::ui::cover::shown(&self.0.win) {
            return;
        }
        crate::data::lock::lock();
        crate::ui::lock::lock_screen(self);
    }

    /// After unlocking.
    pub fn unlocked(&self) {
        self.run_pending_shortcut();
        crate::saved::later();
        crate::rt::rt().spawn(crate::data::servers::seal_again());
    }

    /// Android's app shortcuts, as .desktop actions: open the right tab once AdCtrl is unlocked.
    pub fn shortcut(&self, name: &str) {
        self.0.pending_shortcut.replace(Some(name.to_string()));
        if !crate::data::lock::is_locked() && !servers::all().is_empty() {
            self.run_pending_shortcut();
        }
    }

    fn run_pending_shortcut(&self) {
        if crate::data::lock::is_locked() {
            return;
        }
        let Some(s) = self.0.pending_shortcut.borrow_mut().take() else { return };
        let w = self.clone();
        gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
            // Back to the tabs first.
            let home = w.0.nav.find_page("home");
            if let Some(h) = home {
                w.0.nav.pop_to_page(&h);
            }
            let hooks = w.0.hooks.borrow();
            let select = hooks.select_tab.clone();
            match s.as_str() {
                "pause" => {
                    if let Some(go) = select {
                        go("overview");
                    }
                    if !w.read_only() {
                        if let Some(f) = hooks.open_pause.clone() {
                            f();
                        }
                    }
                }
                "search" => {
                    if let Some(go) = select {
                        go("queries");
                    }
                    if let Some(f) = hooks.focus_search.clone() {
                        f();
                    }
                }
                "blocked" => {
                    if let Some(go) = select {
                        go("queries");
                    }
                    if let Some(f) = hooks.set_search.clone() {
                        f(crate::logic::ops::QuerySearch { filter: Some(crate::api::models::QueryFilter::Blocked), ..Default::default() });
                    }
                }
                _ => {
                    if let Some(go) = select {
                        go("queries");
                    }
                }
            }
        });
    }
}

/// Says once what of the app's own files couldn't be read.
pub fn tell_unreadable(win: &impl IsA<gtk::Widget>) {
    // Behind the app lock the note stays where it is: unlocking calls this again.
    if win.as_ref().downcast_ref::<adw::ApplicationWindow>().is_some_and(crate::ui::cover::shown) {
        return;
    }
    use crate::i18n::t;
    let dir = crate::data::state::dir();
    crate::ui::unreadable::tell(win, &[
        (crate::data::prefs::path(), t("Settings: some are back to what they were at the start. Check them.")),
        (servers::path(), t("Servers: some may be missing. Add them again.")),
        (dir.join("scheduled.json"), t("Planned pauses: some may be missing. Plan them again.")),
        (dir.join("pause_ends.json"), t("Paused clients: a pause may not end by itself. Check your clients.")),
        (dir.join("checks.json"), t("Background checks: something you were told already may be notified again.")),
        (crate::data::lock::lost_file(), t("App lock: what it saved was damaged, so the lock is off now. Set a PIN again.")),
    ]);
}
