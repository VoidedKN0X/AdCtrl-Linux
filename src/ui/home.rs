// SPDX-License-Identifier: GPL-3.0-only
//! The four tabs on the floating tab bar (AppRoot.kt, CtrlBottomBar): Overview, Queries, Filters and
//! Clients. Your profile picture at the top right of every tab opens You.

use std::rc::Rc;

use adw::prelude::*;

use crate::i18n::t;
use crate::ui::{clients, filters, overview, queries, window::Window, you};

/// The profile picture (ProfileButton): a 44 circle with the server's initial (or the account
/// picture), and a small accent dot while the server answers.
pub fn profile_button(win: &Window) -> gtk::Widget {
    let initial = win.server().and_then(|s| s.initial());
    let child: gtk::Widget = match initial {
        Some(i) => gtk::Label::new(Some(&i)).upcast(),
        None => gtk::Image::from_icon_name("avatar-default-symbolic").upcast(),
    };
    let b = gtk::Button::builder().child(&child).css_classes(["profile-button"]).tooltip_text(t("You")).valign(gtk::Align::Center).build();
    b.update_property(&[gtk::accessible::Property::Label(t("You"))]);
    let w = win.clone();
    b.connect_clicked(move |_| w.push(&you::page(&w)));
    let dot = gtk::Box::builder().css_classes(["profile-dot"]).halign(gtk::Align::End).valign(gtk::Align::End).can_target(false).build();
    let c = win.connection();
    dot.set_visible(c.status.is_some() && c.error.is_none());
    let o = gtk::Overlay::builder().child(&b).valign(gtk::Align::Center).css_classes(["profile-box"]).build();
    o.add_overlay(&dot);
    let weak = dot.downgrade();
    win.on_connection(move |c| {
        let Some(d) = weak.upgrade() else { return false };
        d.set_visible(c.status.is_some() && c.error.is_none());
        true
    });
    o.upcast()
}

/// The top of a main tab (TabTitle): "AdCtrl" small and muted above the tab's name, then any actions
/// (pack_end on [hb]) and the profile picture on the right. The Overview has its own (OverviewHeader):
/// its name in 24 over the server's name, or "AdGuard Home · Offline" in the error colour.
pub struct TabHead {
    pub hb: adw::HeaderBar,
    pub sub: gtk::Label,
}

fn tab_head(win: &Window, name: &str, title: &str) -> TabHead {
    let hb = adw::HeaderBar::builder().show_back_button(false).show_start_title_buttons(false).show_end_title_buttons(false).css_classes(["ctrl-tabhead"]).build();
    hb.set_title_widget(Some(&gtk::Box::new(gtk::Orientation::Horizontal, 0)));
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.set_valign(gtk::Align::Center);
    let tl = gtk::Label::builder().label(title).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["tab-title"]).build();
    let sub = gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["tab-sub"]).build();
    if name == "overview" {
        tl.add_css_class("overview");
        col.append(&tl);
        sub.set_label(&win.server().map(|s| s.name).unwrap_or_default());
        col.append(&sub);
    } else {
        col.append(&gtk::Label::builder().label("AdCtrl").xalign(0.0).css_classes(["wordmark"]).build());
        col.append(&tl);
    }
    hb.pack_start(&col);
    hb.pack_end(&profile_button(win));
    TabHead { hb, sub }
}

/// The floating tab bar (CtrlBottomBar): a 60 tall pill in the see-through bar tone, 24 in from the
/// screen edges. Every tab shows its icon over a small name; the selected one's icon sits on a soft
/// pill of the accent that grows in, and the phone ticks when the tab changes.
fn tab_bar(stack: &adw::ViewStack, tabs: &[(&'static str, &'static str, &'static str)]) -> gtk::Box {
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    bar.set_homogeneous(true);
    bar.add_css_class("ctrl-tabbar");
    bar.set_valign(gtk::Align::End);
    let mut parts: Vec<(&'static str, gtk::Button)> = vec![];
    for (name, title, icon_name) in tabs {
        let pill = gtk::Box::builder().css_classes(["tab-pill"]).halign(gtk::Align::Center).build();
        let img = gtk::Image::from_icon_name(icon_name);
        img.set_hexpand(true);
        img.set_halign(gtk::Align::Center);
        pill.append(&img);
        let label = gtk::Label::builder().label(*title).css_classes(["tab-name"]).ellipsize(gtk::pango::EllipsizeMode::End).build();
        let inner = gtk::Box::new(gtk::Orientation::Vertical, 2);
        inner.set_valign(gtk::Align::Center);
        inner.append(&pill);
        inner.append(&label);
        let b = gtk::Button::builder().child(&inner).css_classes(["ctrl-tab"]).build();
        b.update_property(&[gtk::accessible::Property::Label(title)]);
        let (st, n) = (stack.clone(), *name);
        b.connect_clicked(move |_| {
            if st.visible_child_name().as_deref() != Some(n) {
                crate::haptic("button-pressed");
            }
            st.set_visible_child_name(n);
        });
        bar.append(&b);
        parts.push((name, b));
    }
    let update = move |st: &adw::ViewStack| {
        let cur = st.visible_child_name();
        for (name, b) in &parts {
            if cur.as_deref() == Some(*name) {
                b.add_css_class("selected");
            } else {
                b.remove_css_class("selected");
            }
        }
    };
    update(stack);
    stack.connect_visible_child_name_notify(update);
    bar
}

pub fn page(win: &Window) -> adw::NavigationPage {
    let stack = adw::ViewStack::new();
    let tabs: [(&'static str, &'static str, &'static str); 4] = [
        ("overview", t("Overview"), "adctrl-overview-symbolic"),
        ("queries", t("Queries"), "adctrl-queries-symbolic"),
        ("filters", t("Filters"), "adctrl-filters-symbolic"),
        ("clients", t("Clients"), "adctrl-clients-symbolic"),
    ];
    let mut headers = vec![];
    for (name, title, icon) in tabs {
        let h = tab_head(win, name, title);
        let content: gtk::Widget = match name {
            "overview" => overview::view(win, &h.hb, &h.sub),
            "queries" => queries::view(win, &h.hb),
            "filters" => filters::view(win),
            _ => clients::view(win, &h.hb),
        };
        let tv = adw::ToolbarView::new();
        tv.add_top_bar(&h.hb);
        content.add_css_class("tab-content");
        tv.set_content(Some(&content));
        stack.add_titled_with_icon(&tv, Some(name), title, icon);
        headers.push(h.hb);
    }
    let bar = tab_bar(&stack, &tabs);
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&stack));
    // The bar floats over the page with the page blurred behind it (blurbar.rs), like Android's Haze.
    stack.add_css_class("blur-source");
    let bar_blur = crate::ui::blurbar::BlurBar::new(&bar, &stack, 999.0, false);
    bar_blur.set_valign(gtk::Align::End);
    overlay.add_overlay(&bar_blur);
    // Tablets and landscape: the tabs move to the header.
    let wide = adw::Breakpoint::new(adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MinWidth, 700.0, adw::LengthUnit::Sp));
    wide.add_setter(&bar_blur, "visible", Some(&false.to_value()));
    for h in &headers {
        let top = adw::ViewSwitcher::builder().stack(&stack).policy(adw::ViewSwitcherPolicy::Wide).visible(false).build();
        h.set_title_widget(Some(&top));
        wide.add_setter(&top, "visible", Some(&true.to_value()));
    }
    win.widget().add_breakpoint(wide);
    {
        let s = stack.clone();
        win.hooks().select_tab = Some(Rc::new(move |name: &str| s.set_visible_child_name(name)));
    }
    // For checking screens on a device: ADCTRL_TAB=queries, ADCTRL_PAGE=you|settings|…
    if let Ok(tab) = std::env::var("ADCTRL_TAB") {
        stack.set_visible_child_name(&tab);
    }
    if let Ok(p) = std::env::var("ADCTRL_PAGE") {
        // Only once, not again when the tabs are rebuilt.
        unsafe { std::env::remove_var("ADCTRL_PAGE") };
        let w = win.clone();
        gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || crate::ui::you::open_named(&w, &p));
    }
    if let Some(secs) = std::env::var("ADCTRL_TEST_FRAMES").ok().and_then(|v| v.parse::<u32>().ok()) {
        let st = stack.clone();
        gtk::glib::timeout_add_seconds_local_once(secs, move || frame_test(st.upcast_ref()));
    }
    adw::NavigationPage::builder().title("AdCtrl").tag("home").child(&overlay).build()
}

/// Scrolls the first long list under `root` for 4 s, one step a frame (as a fling does), and prints
/// the frame times, with or without blur (CTRL_BLUR=0). Test hook: ADCTRL_TEST_FRAMES=<seconds>.
fn frame_test(root: &gtk::Widget) {
    fn find(w: &gtk::Widget) -> Option<gtk::ScrolledWindow> {
        if let Some(sw) = w.downcast_ref::<gtk::ScrolledWindow>() {
            let a = sw.vadjustment();
            if sw.is_mapped() && a.upper() > a.page_size() + 10.0 {
                return Some(sw.clone());
            }
        }
        let mut c = w.first_child();
        while let Some(ch) = c {
            if let Some(s) = find(&ch) {
                return Some(s);
            }
            c = ch.next_sibling();
        }
        None
    }
    let Some(sw) = find(root) else {
        eprintln!("TEST frames: no list to scroll");
        return;
    };
    let Some(clock) = sw.frame_clock() else { return };
    let times = std::rc::Rc::new(std::cell::RefCell::new(Vec::<i64>::new()));
    let start = clock.frame_time();
    let t2 = times.clone();
    let handler = clock.connect_after_paint(move |c| t2.borrow_mut().push(c.frame_time()));
    let handler = std::rc::Rc::new(std::cell::RefCell::new(Some(handler)));
    let c2 = clock.clone();
    sw.add_tick_callback(move |sw, c| {
        let a = sw.vadjustment();
        let elapsed = (c.frame_time() - start) as f64 / 1_000_000.0;
        // Down and back up at about 1500 px/s (a brisk fling).
        let span = (a.upper() - a.page_size()).max(1.0);
        let pos = (elapsed * 1500.0) % (2.0 * span);
        a.set_value(if pos > span { 2.0 * span - pos } else { pos });
        if elapsed < 4.0 {
            return gtk::glib::ControlFlow::Continue;
        }
        if let Some(h) = handler.borrow_mut().take() {
            c2.disconnect(h);
        }
        let t = times.borrow();
        let mut d: Vec<f64> = t.windows(2).map(|w| (w[1] - w[0]) as f64 / 1000.0).collect();
        d.sort_by(|a, b| a.partial_cmp(b).unwrap());
        if d.is_empty() {
            eprintln!("TEST frames: none");
        } else {
            let n = d.len();
            let mean = d.iter().sum::<f64>() / n as f64;
            eprintln!(
                "TEST frames: blur={} radius={} frames={} mean={:.1}ms median={:.1}ms p95={:.1}ms max={:.1}ms fps={:.1} over16.7ms={} over33ms={}",
                crate::ui::blurbar::enabled(),
                std::env::var("CTRL_BLUR_RADIUS").unwrap_or_else(|_| crate::ui::blurbar::RADIUS.to_string()),
                n + 1,
                mean,
                d[n / 2],
                d[(n * 95 / 100).min(n - 1)],
                d[n - 1],
                1000.0 / mean,
                d.iter().filter(|x| **x > 17.5).count(),
                d.iter().filter(|x| **x > 34.0).count()
            );
        }
        gtk::glib::ControlFlow::Break
    });
}
