// SPDX-License-Identifier: GPL-3.0-only
//! The Ctrl building blocks (Ctrl.kt, Ui.kt): grouped rows, switches, choices, cards, chips,
//! dialogs and bottom sheets, on libadwaita.

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::i18n::t;

pub fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::builder().label(text).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).xalign(0.0).build();
    for c in classes {
        l.add_css_class(c);
    }
    l
}

/// Text of more than 1.25 times the normal size: what stood side by side goes below each other.
pub fn large_text() -> bool {
    gtk::Settings::default().is_some_and(|s| s.gtk_xft_dpi() > 98304 * 5 / 4)
}

/// A domain that has to break in the middle breaks without a hyphen, which would read as part of it.
pub fn no_hyphens(l: &gtk::Label) {
    let a = gtk::pango::AttrList::new();
    a.insert(gtk::pango::AttrInt::new_insert_hyphens(false));
    l.set_attributes(Some(&a));
}

thread_local! {
    static WAITING: std::cell::RefCell<Vec<std::rc::Weak<dyn Fn()>>> = const { std::cell::RefCell::new(vec![]) };
    static PRESSED: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
    static ASKS_AGAIN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Sees when a finger or a mouse button goes down on the window and up again, and takes nothing.
pub fn watch_press(win: &impl IsA<gtk::Widget>) {
    use gtk::gdk::EventType::*;
    let c = gtk::EventControllerLegacy::new();
    c.set_propagation_phase(gtk::PropagationPhase::Capture);
    c.connect_event(|_, e| {
        match e.event_type() {
            ButtonPress | TouchBegin => PRESSED.set(Some(std::time::Instant::now())),
            ButtonRelease | TouchEnd | TouchCancel => {
                PRESSED.set(None);
                draw_waiting();
            }
            _ => {}
        }
        glib::Propagation::Proceed
    });
    win.add_controller(c);
}

/// What waited for the finger, once the click itself is dealt with. That takes a moment: a switch slides over
/// first and only then says that it was tapped, and one that is gone by then says nothing. 300 ms are enough for that.
fn draw_waiting() {
    glib::timeout_add_local_once(std::time::Duration::from_millis(300), || {
        for draw in WAITING.with(|l| l.take()) {
            if let Some(draw) = draw.upgrade() {
                after_press(&draw);
            }
        }
    });
}

/// `draw` as [after_press] runs it.
pub fn gently(draw: Rc<dyn Fn()>) -> Rc<dyn Fn()> {
    Rc::new(move || after_press(&draw))
}

/// A finger is on the window. (One that never went up, as far as the window saw, counts for 15 s.)
pub fn pressed() -> bool {
    PRESSED.get().is_some_and(|t| t.elapsed().as_secs() < 15)
}

/// Runs `draw`, which makes a page's cards anew: now, or as soon as no finger is down. (The button under the finger would go
/// with its card, and that tap did nothing.)
pub fn after_press(draw: &Rc<dyn Fn()>) {
    if !pressed() {
        return draw();
    }
    // (Its end missed, and nothing else to ask again: once more when the 15 s are over.)
    if !ASKS_AGAIN.replace(true) {
        glib::timeout_add_local_once(std::time::Duration::from_secs(15), || {
            ASKS_AGAIN.set(false);
            draw_waiting();
        });
    }
    let draw = Rc::downgrade(draw);
    WAITING.with(|l| {
        let mut l = l.borrow_mut();
        if !l.iter().any(|d| d.ptr_eq(&draw)) {
            l.push(draw);
        }
    });
}

pub fn vbox(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}

pub fn hbox(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, spacing)
}

/// A page's scrolling column, clamped to a readable width, with room for the tab bar.
pub fn scrolled(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    let clamp = adw::Clamp::builder().maximum_size(640).child(child).build();
    gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&clamp).build()
}

pub fn column() -> gtk::Box {
    let b = vbox(12);
    b.set_margin_start(16);
    b.set_margin_end(16);
    b.set_margin_top(8);
    b.set_margin_bottom(24);
    b
}

/// Before a part of a page is built again: a tapped button in it lets go of the focus. GTK would give it to the first
/// button of the page and the page would jump up.
pub fn let_go(b: &impl IsA<gtk::Widget>) {
    if let Some(root) = b.root().filter(|r| r.focus().is_some_and(|w| w.is_ancestor(b))) {
        root.set_focus(None::<&gtk::Widget>);
    }
}

pub fn clear(b: &gtk::Box) {
    let_go(b);
    while let Some(c) = b.first_child() {
        b.remove(&c);
        crate::ui::release::removed(&c);
    }
}

pub fn group(title: Option<&str>, footer: Option<&str>) -> adw::PreferencesGroup {
    let g = adw::PreferencesGroup::new();
    if let Some(t) = title {
        g.set_title(&glib::markup_escape_text(t));
        // (It has the whole width: a long one goes on in a second line in large text.)
        fn wrap(w: &gtk::Widget) {
            if let Some(l) = w.downcast_ref::<gtk::Label>() {
                l.set_ellipsize(gtk::pango::EllipsizeMode::None);
                l.set_wrap(true);
                l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            }
            let mut c = w.first_child();
            while let Some(x) = c {
                wrap(&x);
                c = x.next_sibling();
            }
        }
        wrap(g.upcast_ref());
    }
    if let Some(f) = footer {
        let l = label(f, &["dim-label", "caption"]);
        l.set_margin_top(8);
        g.add(&l);
    }
    g
}

/// A row's icon in its circle (GroupRow: 40, one tone up, the icon 20 in the accent).
pub fn row_tile(name: &str) -> gtk::Image {
    let i = gtk::Image::from_icon_name(name);
    i.add_css_class("row-tile");
    i.set_valign(gtk::Align::Center);
    i
}

fn icon(row: &adw::ActionRow, name: Option<&str>, class: Option<&str>) {
    if let Some(n) = name {
        let i = row_tile(n);
        if let Some(c) = class {
            i.add_css_class(c);
        }
        row.add_prefix(&i);
    }
}

/// A row: title, subtitle, optional icon; [on] makes it tappable (with a chevron when [chevron]).
pub fn row(title: &str, subtitle: Option<&str>, icon_name: Option<&str>) -> adw::ActionRow {
    let r = adw::ActionRow::builder().title(glib::markup_escape_text(title)).use_markup(true).build();
    r.set_title_lines(0);
    if let Some(s) = subtitle.filter(|s| !s.is_empty()) {
        r.set_subtitle(&glib::markup_escape_text(s));
        r.set_subtitle_lines(0);
    }
    icon(&r, icon_name, None);
    r
}

pub fn row_tinted(title: &str, subtitle: Option<&str>, icon_name: &str, class: &str) -> adw::ActionRow {
    let r = row(title, subtitle, None);
    icon(&r, Some(icon_name), Some(class));
    r
}

pub fn nav_row(title: &str, subtitle: Option<&str>, icon_name: Option<&str>, on: impl Fn() + 'static) -> adw::ActionRow {
    let r = row(title, subtitle, icon_name);
    r.set_activatable(true);
    r.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    r.connect_activated(move |_| on());
    r
}

pub fn action_row(title: &str, subtitle: Option<&str>, icon_name: Option<&str>, on: impl Fn() + 'static) -> adw::ActionRow {
    let r = row(title, subtitle, icon_name);
    r.set_activatable(true);
    r.connect_activated(move |_| on());
    r
}

pub fn danger_row(title: &str, subtitle: Option<&str>, icon_name: &str, on: impl Fn() + 'static) -> adw::ActionRow {
    let r = row_tinted(title, subtitle, icon_name, "error");
    r.add_css_class("error");
    r.set_activatable(true);
    r.connect_activated(move |_| on());
    r
}

/// A switch row that only calls [on] when the user flips it (not when set from code).
pub fn switch_row(title: &str, subtitle: Option<&str>, icon_name: Option<&str>, active: bool, on: impl Fn(bool) + 'static) -> adw::SwitchRow {
    let r = adw::SwitchRow::builder().title(glib::markup_escape_text(title)).active(active).build();
    r.set_title_lines(0);
    if let Some(s) = subtitle.filter(|s| !s.is_empty()) {
        r.set_subtitle(&glib::markup_escape_text(s));
        r.set_subtitle_lines(0);
    }
    if let Some(n) = icon_name {
        r.add_prefix(&row_tile(n));
    }
    r.connect_active_notify(move |r| {
        if r.widget_name() != "quiet" {
            // The phone ticks (on) or clicks (off), like CtrlSwitch.
            crate::haptic(if r.is_active() { crate::haptic::ON } else { crate::haptic::OFF });
            on(r.is_active());
        }
    });
    r
}

/// Sets a switch without calling its handler.
pub fn set_quietly(r: &adw::SwitchRow, on: bool) {
    r.set_widget_name("quiet");
    r.set_active(on);
    r.set_widget_name("");
}

/// A choice from a list (GroupChoice): shows the current one under its title; tapping opens a sheet
/// to pick another (ChoiceSheet), the current one in the accent with a check mark.
pub fn choice_row<T: Clone + PartialEq + 'static>(title: &str, options: Vec<(T, String)>, selected: Option<T>, icon_name: Option<&str>, on: impl Fn(T) + 'static) -> adw::ActionRow {
    let current = selected.as_ref().and_then(|s| options.iter().find(|(v, _)| v == s)).map(|(_, n)| n.clone()).unwrap_or_default();
    let r = row(title, Some(&current), icon_name);
    r.set_activatable(true);
    r.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let state = Rc::new((std::cell::RefCell::new(selected), options, on, title.to_string()));
    r.connect_activated(move |r| {
        let st = state.clone();
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
        let dialog: Rc<std::cell::RefCell<Option<adw::Dialog>>> = Rc::new(std::cell::RefCell::new(None));
        for (v, name) in st.1.iter() {
            let item = adw::ActionRow::builder().title(glib::markup_escape_text(name)).activatable(true).build();
            item.set_title_lines(0);
            if st.0.borrow().as_ref() == Some(v) {
                item.add_css_class("selected-choice");
                item.add_suffix(&gtk::Image::builder().icon_name("object-select-symbolic").css_classes(["accent"]).build());
            }
            let (st2, d2, v2, name2, row) = (st.clone(), dialog.clone(), v.clone(), name.clone(), r.clone());
            item.connect_activated(move |_| {
                let d = d2.borrow().clone();
                if let Some(d) = &d {
                    d.close();
                }
                st2.0.replace(Some(v2.clone()));
                row.set_subtitle(&glib::markup_escape_text(&name2));
                (st2.2)(v2.clone());
            });
            list.append(&item);
        }
        list.set_margin_start(16);
        list.set_margin_end(16);
        list.set_margin_bottom(16);
        dialog.replace(Some(sheet(r, &st.3, &list)));
    });
    r
}

/// A row of filter chips (toggle buttons), one selected.
pub fn chips<T: Clone + PartialEq + 'static>(items: Vec<(T, String)>, selected: Option<T>, on: impl Fn(T) + 'static) -> gtk::ScrolledWindow {
    let b = chip_row(items, selected, on);
    let sc = gtk::ScrolledWindow::builder().child(&b).vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::External).propagate_natural_height(true).build();
    keep_chosen_in_view(&sc, &b);
    sc
}

/// The chosen chip is always in view, also one past the edge (large text, a page opened on it).
fn keep_chosen_in_view(sc: &gtk::ScrolledWindow, chips: &gtk::Box) {
    let show = {
        let (sc, chips) = (sc.downgrade(), chips.downgrade());
        Rc::new(move || {
            let (Some(sc), Some(chips)) = (sc.upgrade(), chips.upgrade()) else { return };
            let mut c = chips.first_child();
            while let Some(w) = c {
                if w.downcast_ref::<gtk::ToggleButton>().is_some_and(|b| b.is_active()) {
                    if let Some(r) = w.compute_bounds(&chips) {
                        let room = (chips.margin_start() + chips.margin_end()) as f32;
                        sc.hadjustment().clamp_page(r.x() as f64, (r.x() + r.width() + room) as f64);
                    }
                    return;
                }
                c = w.next_sibling();
            }
        })
    };
    // (Laid out for the first time, or for another width.)
    let s2 = show.clone();
    sc.hadjustment().connect_changed(move |_| {
        let s = s2.clone();
        glib::idle_add_local_once(move || s());
    });
    let mut c = chips.first_child();
    while let Some(w) = c {
        if let Some(b) = w.downcast_ref::<gtk::ToggleButton>() {
            let s = show.clone();
            b.connect_toggled(move |b| {
                if b.is_active() {
                    s();
                }
            });
        }
        c = w.next_sibling();
    }
}

/// The chips without their own scrolling.
pub fn chip_row<T: Clone + PartialEq + 'static>(items: Vec<(T, String)>, selected: Option<T>, on: impl Fn(T) + 'static) -> gtk::Box {
    let b = hbox(8);
    let on = Rc::new(on);
    let mut first: Option<gtk::ToggleButton> = None;
    for (v, name) in items {
        let tb = gtk::ToggleButton::builder().label(&name).css_classes(["chip"]).build();
        if let Some(f) = &first {
            tb.set_group(Some(f));
        } else {
            first = Some(tb.clone());
        }
        tb.set_active(selected.as_ref() == Some(&v));
        let on = on.clone();
        tb.connect_toggled(move |b| {
            if b.is_active() {
                on(v.clone());
            }
        });
        b.append(&tb);
    }
    b
}

/// The main action (CtrlButton: a 56 tall strong pill), or a secondary one (a raised pill).
pub fn pill(text: &str, suggested: bool, on: impl Fn(&gtk::Button) + 'static) -> gtk::Button {
    let b = gtk::Button::builder().label(text).css_classes(["pill"]).build();
    b.add_css_class(if suggested { "suggested-action" } else { "secondary" });
    b.connect_clicked(on);
    wrap_label(&b);
    b
}

pub fn button(text: &str, icon_name: Option<&str>, on: impl Fn(&gtk::Button) + 'static) -> gtk::Button {
    let b = match icon_name {
        Some(i) => {
            let c = adw::ButtonContent::builder().label(text).icon_name(i).build();
            gtk::Button::builder().child(&c).build()
        }
        None => gtk::Button::with_label(text),
    };
    // CtrlSecondaryButton: a raised pill without a border.
    b.add_css_class("secondary");
    b.connect_clicked(on);
    crate::ui::fit::button(&b);
    b
}

/// CtrlSquareButton: a 44 round icon button in the raised tone (back, actions in the tab tops).
pub fn round_button(icon_name: &str, tooltip: &str) -> gtk::Button {
    let b = gtk::Button::builder().icon_name(icon_name).tooltip_text(tooltip).css_classes(["round-button"]).valign(gtk::Align::Center).build();
    b.update_property(&[gtk::accessible::Property::Label(tooltip)]);
    b
}

/// The title of a top bar: up to three lines at large text, two else, then "…". A word that alone is wider than the room
/// the buttons leave gets smaller letters first, and breaks only when they'd be too small. `bar`: what stands in the bar.
pub fn title_fits(title: &gtk::Label, bar: &adw::HeaderBar) {
    fn fit(l: &gtk::Label, room: i32) {
        use gtk::pango::{AttrFloat, AttrList, EllipsizeMode, WrapMode};
        l.set_attributes(None);
        if room <= 0 {
            return;
        }
        l.set_lines(if gtk::Settings::default().is_some_and(|s| s.gtk_xft_dpi() > 98304) { 3 } else { 2 });
        l.set_ellipsize(EllipsizeMode::None);
        l.set_wrap_mode(WrapMode::Word);
        let mut scale = 1.0;
        for _ in 0..3 {
            let word = l.measure(gtk::Orientation::Horizontal, -1).0;
            if word <= room {
                break;
            }
            scale = f64::max(scale * room as f64 / word as f64 * 0.98, 0.65);
            let small = AttrList::new();
            small.insert(AttrFloat::new_scale(scale));
            l.set_attributes(Some(&small));
        }
        l.set_wrap_mode(WrapMode::WordChar);
        l.set_ellipsize(EllipsizeMode::End);
        // (The bar gives a title the width that its height asks for, also when that runs off the screen.)
        for _ in 0..5 {
            let high = l.measure(gtk::Orientation::Vertical, room).1;
            if scale <= 0.65 || l.measure(gtk::Orientation::Horizontal, high).0 <= room {
                break;
            }
            scale = f64::max(scale * 0.93, 0.65);
            let small = AttrList::new();
            small.insert(AttrFloat::new_scale(scale));
            l.set_attributes(Some(&small));
        }
    }
    // (The bar's own padding, and the gaps between what stands in it.)
    fn beside(l: &gtk::Label, bar: &adw::HeaderBar) -> i32 {
        fn walk(w: &gtk::Widget, title: &gtk::Widget) -> i32 {
            if w == title || !w.is_visible() {
                return 0;
            }
            if w.is::<gtk::Button>() || w.is::<gtk::MenuButton>() {
                return w.measure(gtk::Orientation::Horizontal, -1).1 + 7;
            }
            let (mut sum, mut c) = (0, w.first_child());
            while let Some(x) = c {
                sum += walk(&x, title);
                c = x.next_sibling();
            }
            sum
        }
        walk(bar.upcast_ref(), l.upcast_ref()) + 40
    }
    let b = bar.downgrade();
    let again = move |l: &gtk::Label, width: i32| {
        if let Some(b) = b.upgrade().filter(|_| width > 0) {
            fit(l, width - beside(l, &b));
        }
    };
    let b2 = again.clone();
    crate::ui::fit::when_sized(title, move |l, width| again(l, width));
    title.connect_label_notify(move |l| {
        if l.is_mapped() {
            b2(l, l.root().map_or(0, |r| r.width()));
        }
    });
}

/// A pushed screen's top bar (ScreenTopBar): a 44 round back button, then the title (20, semibold)
/// on the left, and actions on the right ([pack_end]).
#[derive(Clone)]
pub struct BackBar {
    pub hb: adw::HeaderBar,
    title: gtk::Label,
}

impl BackBar {
    pub fn new(title: &str) -> BackBar {
        let hb = adw::HeaderBar::builder().show_back_button(false).show_start_title_buttons(false).show_end_title_buttons(false).css_classes(["ctrl-backbar"]).build();
        hb.set_title_widget(Some(&gtk::Box::new(gtk::Orientation::Horizontal, 0)));
        let back = round_button("go-previous-symbolic", t("Back"));
        back.add_css_class("back");
        back.set_action_name(Some("navigation.pop"));
        hb.pack_start(&back);
        let tl = gtk::Label::builder().label(title).xalign(0.0).max_width_chars(26 * 98304 / gtk::Settings::default().map_or(98304, |s| s.gtk_xft_dpi()).max(98304)).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).natural_wrap_mode(gtk::NaturalWrapMode::None).lines(2).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["back-title"]).valign(gtk::Align::Center).build();
        hb.pack_start(&tl);
        crate::ui::title_slot::one_line(&tl);
        title_fits(&tl, &hb);
        let me = BackBar { hb, title: tl };
        me.set_title(title);
        me
    }

    pub fn set_title(&self, text: &str) {
        self.title.set_label(text);
        self.title.set_visible(!text.is_empty());
    }

    pub fn pack_end(&self, w: &impl IsA<gtk::Widget>) {
        w.add_css_class("end");
        self.hb.pack_end(w);
    }
}

/// A pushed page with its top bar (ScreenTopBar).
pub fn sub_page(title: &str, child: &impl IsA<gtk::Widget>) -> adw::NavigationPage {
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&BackBar::new(title).hb);
    tv.set_content(Some(child));
    adw::NavigationPage::builder().title(title).child(&tv).build()
}

pub fn flat(text: &str, on: impl Fn(&gtk::Button) + 'static) -> gtk::Button {
    let b = gtk::Button::builder().label(text).css_classes(["flat"]).build();
    b.connect_clicked(on);
    wrap_label(&b);
    b
}

/// A box of buttons that wraps to the next line.
pub fn flow() -> gtk::FlowBox {
    gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).column_spacing(8).row_spacing(8).homogeneous(false).max_children_per_line(4).build()
}

pub fn code(text: &str, remove: bool) -> gtk::Label {
    let l = label(text, &["code"]);
    if remove {
        l.add_css_class("remove");
    }
    l.set_selectable(true);
    l
}

pub fn spinner() -> adw::Spinner {
    let s = adw::Spinner::new();
    s.set_size_request(32, 32);
    s.set_halign(gtk::Align::Center);
    s.set_margin_top(32);
    s
}

pub fn empty(icon_name: &str, title: &str, body: &str) -> adw::StatusPage {
    let s = adw::StatusPage::builder().icon_name(icon_name).title(title).description(glib::markup_escape_text(body)).vexpand(true).build();
    // As tall as its text in a page that scrolls: it scrolls by itself, so there it would shrink to its icon when there is
    // little height.
    s.connect_realize(|s| {
        let page = s.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>();
        if let (Some(p), Some(inner)) = (page, s.first_child().and_downcast::<gtk::ScrolledWindow>()) {
            if p.vscrollbar_policy() != gtk::PolicyType::Never {
                inner.set_vscrollbar_policy(gtk::PolicyType::Never);
            }
        }
    });
    s
}

/// The buttons of a question show their whole text, on two lines when it's long in large text.
pub fn whole_buttons(w: &gtk::Widget) {
    if let Some(l) = w.downcast_ref::<gtk::Button>().and_then(|b| b.child()).and_downcast::<gtk::Label>() {
        l.set_ellipsize(gtk::pango::EllipsizeMode::None);
        l.set_wrap(true);
        l.set_justify(gtk::Justification::Center);
        // (The dialog counts with one line: the room for a second one is asked for when its width is known.)
        l.add_tick_callback(|l, _| {
            if l.width() == 0 {
                return gtk::glib::ControlFlow::Continue;
            }
            l.set_height_request(l.measure(gtk::Orientation::Vertical, l.width()).1);
            gtk::glib::ControlFlow::Break
        });
        return;
    }
    let mut c = w.first_child();
    while let Some(ch) = c {
        whole_buttons(&ch);
        c = ch.next_sibling();
    }
}

/// A confirmation dialog (ConfirmDialog in Ui.kt).
pub fn confirm(parent: &impl IsA<gtk::Widget>, title: &str, body: &str, confirm_label: &str, danger: bool, on: impl Fn() + 'static) {
    let d = adw::AlertDialog::new(Some(title), Some(body));
    d.add_responses(&[("cancel", t("Cancel")), ("ok", confirm_label)]);
    d.set_response_appearance("ok", if danger { adw::ResponseAppearance::Destructive } else { adw::ResponseAppearance::Suggested });
    d.set_default_response(Some("cancel"));
    d.connect_response(None, move |_, r| {
        if r == "ok" {
            on();
        }
    });
    d.connect_map(|d| whole_buttons(d.upcast_ref()));
    d.present(Some(parent));
    auto_respond(&d);
}

/// A bottom sheet on the phone (CtrlSheet): a dialog with a title and scrolling content.
pub fn sheet(parent: &impl IsA<gtk::Widget>, title: &str, content: &impl IsA<gtk::Widget>) -> adw::Dialog {
    let tv = adw::ToolbarView::new();
    // The sheet's title on the left, 20 and semibold, as on Android; on more lines in large text.
    let tl = gtk::Label::builder().label(title).xalign(0.0).hexpand(true).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["sheet-title"]).build();
    let close = gtk::Button::builder().icon_name("window-close-symbolic").tooltip_text(t("Close")).valign(gtk::Align::Start).css_classes(["circular"]).build();
    let bar = gtk::Box::builder().spacing(8).margin_top(8).margin_bottom(8).margin_start(16).margin_end(8).build();
    bar.append(&tl);
    bar.append(&close);
    tv.add_top_bar(&bar);
    let s = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).child(content).build();
    tv.set_content(Some(&s));
    let d = adw::Dialog::builder().child(&tv).content_width(480).title(title).css_classes(["ctrl-sheet"]).build();
    let d2 = d.downgrade();
    close.connect_clicked(move |_| {
        if let Some(d) = d2.upgrade() {
            d.close();
        }
    });
    // (The first field has the focus, not the button that closes it.)
    let inside = content.as_ref().downgrade();
    d.connect_map(move |_| {
        if let Some(c) = inside.upgrade() {
            c.child_focus(gtk::DirectionType::TabForward);
        }
    });
    d.present(Some(parent));
    d
}

/// A field with something wrong in it is red.
pub fn mark(e: &adw::EntryRow, wrong: bool) {
    if wrong { e.add_css_class("error") } else { e.remove_css_class("error") }
}

pub fn entry_row(title: &str, text: &str) -> adw::EntryRow {
    let e = adw::EntryRow::builder().title(title).text(text).build();
    crate::ui::hint::fits(&e);
    e
}

/// A multi-line text field with a title and a note below (the DNS server lists, client IDs).
pub fn text_area(text: &str, mono: bool, min_lines: i32) -> (gtk::Frame, gtk::TextView) {
    let tv = gtk::TextView::builder().wrap_mode(gtk::WrapMode::WordChar).top_margin(10).bottom_margin(10).left_margin(12).right_margin(12).accepts_tab(false).build();
    tv.buffer().set_text(text);
    if mono {
        tv.add_css_class("mono");
    }
    tv.set_input_hints(gtk::InputHints::NO_SPELLCHECK | gtk::InputHints::LOWERCASE);
    tv.set_size_request(-1, min_lines * 22 + 20);
    let fr = gtk::Frame::builder().child(&tv).css_classes(["card"]).build();
    follows_width(&tv);
    follows_cursor(&tv);
    (fr, tv)
}

pub fn text_of(tv: &gtk::TextView) -> String {
    let b = tv.buffer();
    b.text(&b.start_iter(), &b.end_iter(), false).to_string()
}

/// Opens a link in the browser (doesn't count as leaving for the app lock).
pub fn open_uri(parent: &impl IsA<gtk::Window>, uri: &str) {
    crate::data::lock::expect_return();
    gtk::UriLauncher::new(uri).launch(Some(parent), gtk::gio::Cancellable::NONE, |_| {});
}

pub fn copy(text: &str) {
    if let Some(d) = gtk::gdk::Display::default() {
        d.clipboard().set_text(text);
    }
}

/// A short label that never wraps (numbers next to a row).
pub fn nowrap(text: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    for c in classes {
        l.add_css_class(c);
    }
    l
}

/// For checking flows on a device: ADCTRL_AUTO=ok answers the next dialog with "ok" after 3 seconds.
pub fn auto_respond(d: &adw::AlertDialog) {
    if crate::hook!("ADCTRL_AUTO").as_deref() != Ok("ok") {
        return;
    }
    crate::unhook!("ADCTRL_AUTO");
    let d = d.clone();
    glib::timeout_add_local_once(std::time::Duration::from_secs(3), move || {
        d.emit_by_name::<()>("response", &[&"ok"]);
        d.close();
    });
}

/// The button's words take more lines when they don't fit on one (large text, longer languages): a
/// button that can't shrink makes the whole page wider than the screen.
pub fn wrap_label(b: &gtk::Button) {
    if let Some(l) = b.child().and_downcast::<gtk::Label>() {
        l.set_wrap(true);
        l.set_justify(gtk::Justification::Center);
    }
}

/// A tick box's words go on in a next line when they don't fit on one: a tick box that can't shrink
/// makes its page or dialog wider than the screen (large text, longer languages).
pub fn wrap_check(c: &gtk::CheckButton) {
    if let Some(l) = c.last_child().and_downcast::<gtk::Label>() {
        l.set_wrap(true);
        l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        l.set_xalign(0.0);
    }
}

/// A text view knows how tall its text is only once it has its width, and what it stands in doesn't ask again: after the
/// screen was turned, the last lines of a text were gone or had a gap below them. So it asks when its width changes,
/// also the first time: in an app's settings a long text was cut from the start.
pub fn follows_width(view: &gtk::TextView) {
    use gtk::prelude::*;
    let Some(a) = view.hadjustment() else { return };
    let (width, view) = (std::cell::Cell::new(0.0), view.downgrade());
    a.connect_page_size_notify(move |a| {
        let before = width.replace(a.page_size());
        if let (Some(v), true) = (view.upgrade(), before != a.page_size()) {
            // (After this layout.)
            v.add_tick_callback(|v, _| {
                v.queue_resize();
                gtk::glib::ControlFlow::Break
            });
        }
    });
}

/// A text view without a scroller of its own only knows its own lines: while you type past the edge, its page stays where it
/// is and you no longer see what you write. So after each change you make, the page follows the line with the cursor, if that
/// is out of sight or under the floating tab bar.
pub fn follows_cursor(view: &gtk::TextView) {
    use gtk::prelude::*;
    let (view, asked) = (view.downgrade(), std::rc::Rc::new(std::cell::Cell::new(false)));
    let Some(buffer) = view.upgrade().map(|v| v.buffer()) else { return };
    // (Typing, Enter, deleting and pasting; not a text the app puts in.)
    buffer.connect_end_user_action(move |_| {
        let Some(v) = view.upgrade().filter(|v| v.has_focus() && !asked.replace(true)) else { return };
        // The text, and with it the page, gets its new height in the frames after this.
        let (asked, height, frames) = (asked.clone(), std::cell::Cell::new(-1.0), std::cell::Cell::new(0));
        v.add_tick_callback(move |v, _| {
            frames.set(frames.get() + 1);
            let page = v.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>();
            let upper = page.as_ref().map_or(0.0, |p| p.vadjustment().upper());
            if frames.get() < 3 || (height.replace(upper) != upper && frames.get() < 12) {
                return gtk::glib::ControlFlow::Continue;
            }
            asked.set(false);
            if let Some(page) = page {
                line_in_sight(v, &page);
            }
            gtk::glib::ControlFlow::Break
        });
    });
}

/// Scrolls the page to the line with the cursor ("Show", the steps of the search): the view itself has nothing to scroll.
pub fn show_cursor(view: &gtk::TextView) {
    use gtk::prelude::*;
    let frames = std::cell::Cell::new(0);
    // (Not before the page has done its own scrolling for a view that just got the focus.)
    view.add_tick_callback(move |v, _| {
        frames.set(frames.get() + 1);
        if frames.get() < 3 {
            return gtk::glib::ControlFlow::Continue;
        }
        // Sideways the view does it, in a line longer than the window: the end of what is selected, then its start.
        let b = v.buffer();
        for m in [b.selection_bound(), b.get_insert()] {
            v.scroll_to_iter(&mut b.iter_at_mark(&m), 0.05, false, 0.0, 0.0);
        }
        if let Some(page) = v.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>() {
            line_in_sight(v, &page);
        }
        gtk::glib::ControlFlow::Break
    });
}

fn line_in_sight(v: &gtk::TextView, page: &gtk::ScrolledWindow) {
    use gtk::prelude::*;
    let line = v.cursor_locations(None).0;
    let (x, y) = v.buffer_to_window_coords(gtk::TextWindowType::Widget, line.x(), line.y());
    let at = |w: &gtk::Widget, x: i32, y: i32| v.compute_point(w, &gtk::graphene::Point::new(x as f32, y as f32));
    let Some(top) = at(page.upcast_ref(), x, y).map(|p| f64::from(p.y())) else { return };
    let (a, bottom) = (page.vadjustment(), top + f64::from(line.height()));
    let room = a.page_size();
    // The tab bar lies over the middle of the end of the page.
    let covered = || {
        let root = v.root()?.upcast::<gtk::Widget>();
        let p = at(&root, v.width() / 2, y + line.height() / 2)?;
        let on = root.pick(f64::from(p.x()), f64::from(p.y()), gtk::PickFlags::INSENSITIVE)?;
        Some(on != *v.upcast_ref::<gtk::Widget>() && !on.is_ancestor(v) && !v.is_ancestor(&on))
    };
    let by = if top < 0.0 {
        top - 8.0
    } else if bottom > room {
        bottom + 8.0 - room
    } else if top > room / 2.0 && covered().unwrap_or(false) {
        (bottom + 96.0 - room).clamp(0.0, top)
    } else {
        return;
    };
    a.set_value(a.value() + by);
}

/// The name of a field for a screen reader, where the field shows it as a hint only.
pub fn said_as(e: &impl IsA<gtk::Editable>, name: &str) {
    let e: &gtk::Editable = e.as_ref();
    // (An entry has the focus itself; in an entry row it is the text in it, named by a label that may be empty.)
    e.update_property(&[gtk::accessible::Property::Label(name)]);
    if let Some(typed) = e.delegate().and_downcast::<gtk::Text>() {
        typed.reset_relation(gtk::AccessibleRelation::LabelledBy);
        typed.update_property(&[gtk::accessible::Property::Label(name)]);
    }
}
