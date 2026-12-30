// SPDX-License-Identifier: GPL-3.0-only
//! The four tabs on the floating tab bar (AppRoot.kt, CtrlBottomBar): Overview, Queries, Filters and
//! Clients. Your profile picture at the top right of every tab opens You.

use std::rc::Rc;

use adw::prelude::*;

use crate::i18n::t;
use crate::ui::{clients, filters, overview, queries, widgets, window::Window, you};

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
    /// "AdCtrl" above the tab's name (not on the Overview).
    pub mark: Option<gtk::Label>,
}

fn tab_head(win: &Window, name: &str, title: &str) -> TabHead {
    let hb = adw::HeaderBar::builder().show_back_button(false).show_start_title_buttons(false).show_end_title_buttons(false).css_classes(["ctrl-tabhead"]).build();
    hb.set_title_widget(Some(&gtk::Box::new(gtk::Orientation::Horizontal, 0)));
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.set_valign(gtk::Align::Center);
    let tl = gtk::Label::builder().label(title).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).natural_wrap_mode(gtk::NaturalWrapMode::None).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["tab-title"]).build();
    let sub = gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["tab-sub"]).build();
    let mut mark = None;
    if name == "overview" {
        tl.add_css_class("overview");
        col.append(&tl);
        sub.set_label(&win.server().map(|s| s.name).unwrap_or_default());
        col.append(&sub);
    } else {
        let m = gtk::Label::builder().label("AdCtrl").xalign(0.0).css_classes(["wordmark"]).build();
        col.append(&m);
        col.append(&tl);
        mark = Some(m);
    }
    hb.pack_start(&col);
    widgets::title_fits(&tl, &hb);
    hb.pack_end(&profile_button(win));
    TabHead { hb, sub, mark }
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
    let mut names: Vec<gtk::Label> = vec![];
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
                crate::haptic(crate::haptic::TOUCH);
            } else if let Some(page) = st.visible_child() {
                // The tab you are on: back to the top of its list.
                to_top(&page);
            }
            st.set_visible_child_name(n);
        });
        bar.append(&b);
        names.push(label);
        parts.push((name, b));
    }
    // Large text: a quarter of the bar is less than "Übersicht" needs. All four get the same smaller letters.
    crate::ui::fit::when_sized(&bar, move |_, width| {
        use gtk::pango::{AttrFloat, AttrList, EllipsizeMode};
        let room = (width - 2 * 24 - 2 * 7) / 4 - 4;
        let widest = names.iter().map(|l| {
            l.set_attributes(None);
            l.set_ellipsize(EllipsizeMode::None);
            l.measure(gtk::Orientation::Horizontal, -1).1
        });
        let widest = widest.max().unwrap_or(0);
        for l in &names {
            if widest > room && room > 0 {
                let small = AttrList::new();
                small.insert(AttrFloat::new_scale(f64::max(room as f64 / widest as f64 * 0.96, 0.65)));
                l.set_attributes(Some(&small));
            }
            l.set_ellipsize(EllipsizeMode::End);
        }
    });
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

/// As on Android (OverviewScreen.kt): the Overview's list scrolls under its header, which blurs it
/// behind the background tone at 55% with rounded bottom corners (blurbar.rs, Haze's 44 dp), solid
/// with Reduce transparency. While the list scrolls, the header follows it with the blur it already
/// has (a tracker) and blurs again when it stops, so the tab bar's blur alone sets the frame rate.
fn frosted_header(tv: &adw::ToolbarView, hb: &adw::HeaderBar, content: &gtk::Widget, top_space: &gtk::Box) {
    tv.set_extend_content_to_top_edge(true);
    hb.add_css_class("frost");
    // The blur's shape: the header, reaching 28 above the window so only its bottom corners round.
    let frame = gtk::Overlay::builder().css_classes(["frost-frame"]).build();
    frame.set_child(Some(hb));
    let shape = gtk::Box::builder().can_target(false).build();
    frame.add_overlay(&shape);
    shape.insert_before(&frame, Some(hb));
    frame.connect_get_child_position(|f, _| {
        Some(gtk::gdk::Rectangle::new(0, -28, f.width(), f.height() + 28))
    });
    let bar = crate::ui::blurbar::BlurBar::new(&frame, content, 28.0, true);
    // The pulsing "live" dot on the Overview changes the page 12 times a second, away from the bars.
    // Blurring the strip under a bar again for each of those frames kept half a processor core busy
    // for as long as the Overview was open. A change that comes right after a dot's frame is the
    // dot's: the bar keeps its strip (blurbar's set_elsewhere), unless the dot is under the bar,
    // then it is blurred again twice a second. Every other change is blurred again at once.
    {
        let (bw, seen) = (bar.downgrade(), std::rc::Rc::new(std::cell::Cell::new(0u64)));
        bar.set_elsewhere(move || {
            let (at, frame) = crate::ui::overview::last_pulse();
            if frame == seen.get() || gtk::glib::monotonic_time() - at > 50_000 {
                return false;
            }
            seen.set(frame);
            let Some(b) = bw.upgrade() else { return false };
            !(frame % 6 == 0 && crate::ui::overview::pulse_under(&b))
        });
    }
    let list = std::rc::Rc::new(std::cell::RefCell::new(None::<gtk::ScrolledWindow>));
    let root = content.downgrade();
    bar.set_tracker(move || {
        if list.borrow().is_none() {
            *list.borrow_mut() = root.upgrade().and_then(|r| first_scrolled(&r));
        }
        let sw = list.borrow().clone()?;
        sw.is_mapped().then(|| (0.0, -sw.vadjustment().value(), 0))
    });
    tv.add_top_bar(&bar);
    let top = top_space.clone();
    tv.connect_top_bar_height_notify(move |tv| top.set_size_request(-1, tv.top_bar_height()));
}

fn first_scrolled(w: &gtk::Widget) -> Option<gtk::ScrolledWindow> {
    if let Some(sw) = w.downcast_ref::<gtk::ScrolledWindow>() {
        return Some(sw.clone());
    }
    let mut c = w.first_child();
    while let Some(ch) = c {
        if let Some(sw) = first_scrolled(&ch) {
            return Some(sw);
        }
        c = ch.next_sibling();
    }
    None
}

pub fn page(win: &Window) -> adw::NavigationPage {
    let stack = adw::ViewStack::new();
    // (Each tab as wide and as high as it needs to be, not as the largest of them.)
    stack.set_hhomogeneous(false);
    stack.set_vhomogeneous(false);
    let tabs: [(&'static str, &'static str, &'static str); 4] = [
        ("overview", t("Overview"), "adctrl-overview-symbolic"),
        ("queries", t("Queries"), "adctrl-queries-symbolic"),
        ("filters", t("Filters"), "adctrl-filters-symbolic"),
        ("clients", t("Clients"), "adctrl-clients-symbolic"),
    ];
    let (mut headers, mut marks) = (vec![], vec![]);
    // Room for the Overview's floating header at the top of its list.
    let top_space = gtk::Box::new(gtk::Orientation::Vertical, 0);
    for (name, title, icon) in tabs {
        let h = tab_head(win, name, title);
        let content: gtk::Widget = match name {
            "overview" => overview::view(win, &h.hb, &h.sub, &top_space),
            "queries" => queries::view(win, &h.hb),
            "filters" => filters::view(win),
            _ => clients::view(win, &h.hb),
        };
        let tv = adw::ToolbarView::new();
        if name == "overview" {
            frosted_header(&tv, &h.hb, &content, &top_space);
        } else {
            tv.add_top_bar(&h.hb);
        }
        content.add_css_class("tab-content");
        tv.set_content(Some(&content));
        stack.add_titled_with_icon(&tv, Some(name), title, icon);
        marks.extend(h.mark);
        headers.push(h.hb);
    }
    let bar = tab_bar(&stack, &tabs);
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&stack));
    // The bar floats over the page with the page blurred behind it (blurbar.rs), like Android's Haze.
    let bar_blur = crate::ui::blurbar::BlurBar::new(&bar, &stack, 999.0, false);
    // The pulsing "live" dot on the Overview changes the page 12 times a second, away from the bars.
    // Blurring the strip under a bar again for each of those frames kept half a processor core busy
    // for as long as the Overview was open. A change that comes right after a dot's frame is the
    // dot's: the bar keeps its strip (blurbar's set_elsewhere), unless the dot is under the bar,
    // then it is blurred again twice a second. Every other change is blurred again at once.
    {
        let (bw, seen) = (bar_blur.downgrade(), std::rc::Rc::new(std::cell::Cell::new(0u64)));
        bar_blur.set_elsewhere(move || {
            let (at, frame) = crate::ui::overview::last_pulse();
            if frame == seen.get() || gtk::glib::monotonic_time() - at > 50_000 {
                return false;
            }
            seen.set(frame);
            let Some(b) = bw.upgrade() else { return false };
            !(frame % 6 == 0 && crate::ui::overview::pulse_under(&b))
        });
    }
    bar_blur.set_valign(gtk::Align::End);
    // On the Overview (two blurred bars over one list) the tab bar follows the list with the blur it
    // has, like the header, and blurs again when it stops; the other tabs blur every frame (v4).
    {
        let (st, list) = (stack.clone(), std::rc::Rc::new(std::cell::RefCell::new(None::<gtk::ScrolledWindow>)));
        bar_blur.set_tracker(move || {
            if st.visible_child_name().as_deref() != Some("overview") {
                return None;
            }
            if list.borrow().is_none() {
                *list.borrow_mut() = st.visible_child().and_then(|c| first_scrolled(&c));
            }
            let sw = list.borrow().clone()?;
            sw.is_mapped().then(|| (0.0, -sw.vadjustment().value(), 0))
        });
    }
    overlay.add_overlay(&bar_blur);
    crate::ui::room::bar(win.widget(), &bar_blur);
    // Large text held sideways: there is no room for "AdCtrl" above the tab's name as well.
    // (Before the wide one: of two that fit, the last one counts.)
    // Only in a wide window: a step that switches takes the focus out of a text field, and
    // upright it would switch as the keyboard opens.
    let low = adw::Breakpoint::new(adw::BreakpointCondition::new_and(
        adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MaxHeight, 420.0, adw::LengthUnit::Px),
        adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MinWidth, 500.0, adw::LengthUnit::Px),
    ));
    for m in &marks {
        low.add_setter(m, "visible", Some(&false.to_value()));
    }
    win.widget().add_breakpoint(low);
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
    if let Ok(tab) = crate::hook!("ADCTRL_TAB") {
        stack.set_visible_child_name(&tab);
    }
    if let Ok(p) = crate::hook!("ADCTRL_PAGE") {
        // Only once, not again when the tabs are rebuilt.
        crate::unhook!("ADCTRL_PAGE");
        let w = win.clone();
        gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || crate::ui::you::open_named(&w, &p));
    }
    // ADCTRL_TEST_SOAK=<secs> (testhooks builds): every few seconds the next tab or screen, for long runs.
    #[cfg(feature = "testhooks")]
    {
        use crate::ui::soak::Step;
        let mut steps: Vec<Step> = vec![];
        for tab in ["overview", "queries", "filters", "clients"] {
            let s = stack.clone();
            steps.push((tab, Rc::new(move || s.set_visible_child_name(tab))));
        }
        for p in ["you", "settings", "notifications", "servers", "dns", "dnsserver", "logs", "encryption", "dhcp", "sync", "checkhost", "client:192.168.0.20"] {
            let w = win.clone();
            steps.push((p, Rc::new(move || crate::ui::you::open_named(&w, p))));
        }
        crate::ui::soak::start(win.widget(), "ADCTRL_TEST_SOAK", "ADCTRL_TEST_FONT", steps);
    }
    // ADCTRL_TEST_FRAMES=12 (testhooks builds): after 12 s, scrolls the open tab's list for 4 s and prints
    // the frame times.
    #[cfg(feature = "testhooks")]
    crate::ui::frametest::schedule(&stack, "ADCTRL_TEST_FRAMES");
    no_text_focus(&stack);
    adw::NavigationPage::builder().title("AdCtrl").tag("home").child(&overlay).build()
}

/// Opening a tab, or the window, never puts the cursor in a search field (that would pop up the
/// keyboard), as on Android; tapping the field does. (The field of an open question keeps it.)
fn no_text_focus(stack: &adw::ViewStack) {
    fn clear(w: &impl IsA<gtk::Widget>) {
        if let Some(r) = w.root()
            && r.focus().is_some_and(|f| f.is::<gtk::Text>())
            && r.downcast_ref::<adw::ApplicationWindow>().is_none_or(|w| w.visible_dialog().is_none())
        {
            r.set_focus(None::<&gtk::Widget>);
        }
    }
    stack.connect_visible_child_name_notify(clear);
    stack.connect_map(|s| {
        let w = s.downgrade();
        gtk::glib::idle_add_local_once(move || {
            if let Some(s) = w.upgrade() {
                clear(&s);
            }
        });
    });
}

/// Scrolls the tab's main list back to its top (a tap on the tab that is already open): the first
/// scrolled list on screen under `page` that isn't at its top. Animated over a quarter of a second;
/// at once when animations are off or the way is long. At the top already: nothing happens.
fn to_top(page: &gtk::Widget) {
    use adw::prelude::*;
    let mut queue = std::collections::VecDeque::from([page.clone()]);
    while let Some(w) = queue.pop_front() {
        if !w.is_mapped() {
            continue;
        }
        if let Some(sc) = w.downcast_ref::<gtk::ScrolledWindow>() {
            let adj = sc.vadjustment();
            let from = adj.value();
            if from > adj.lower() {
                let animate = gtk::Settings::default().is_none_or(|s| s.is_gtk_enable_animations()) && from - adj.lower() < 20.0 * adj.page_size().max(1.0);
                if animate {
                    let (a2, to) = (adj.clone(), adj.lower());
                    let target = adw::CallbackAnimationTarget::new(move |v| a2.set_value(v));
                    adw::TimedAnimation::builder().widget(sc).value_from(from).value_to(to).duration(250).easing(adw::Easing::EaseOutCubic).target(&target).build().play();
                } else {
                    adj.set_value(adj.lower());
                }
                return;
            }
        }
        let mut c = w.first_child();
        while let Some(x) = c {
            c = x.next_sibling();
            queue.push_back(x);
        }
    }
}
