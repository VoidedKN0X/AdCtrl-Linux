// SPDX-License-Identifier: GPL-3.0-only
//! The four tabs on the floating glass tab bar (AppRoot.kt): Overview, Queries, Filters and Clients.
//! Your profile picture at the top right of every tab opens You.

use std::rc::Rc;

use adw::prelude::*;

use crate::i18n::t;
use crate::ui::{clients, filters, overview, queries, window::Window, you};

/// The profile picture: the server's initial on the accent tile, or the shield.
pub fn profile_button(win: &Window) -> gtk::Button {
    let initial = win.server().and_then(|s| s.initial());
    let child: gtk::Widget = match initial {
        Some(i) => gtk::Label::builder().label(&i).css_classes(["heading"]).build().upcast(),
        None => gtk::Image::from_icon_name("adctrl-shield-symbolic").upcast(),
    };
    let b = gtk::Button::builder().child(&child).css_classes(["circular", "suggested-action"]).tooltip_text(t("You")).valign(gtk::Align::Center).build();
    let w = win.clone();
    b.connect_clicked(move |_| w.push(&you::page(&w)));
    b
}

pub fn page(win: &Window) -> adw::NavigationPage {
    let stack = adw::ViewStack::new();
    let server_name = win.server().map(|s| s.name).unwrap_or_default();
    let tabs: [(&str, &str, &str); 4] = [
        ("overview", t("Overview"), "adctrl-overview-symbolic"),
        ("queries", t("Queries"), "adctrl-queries-symbolic"),
        ("filters", t("Filters"), "adctrl-filters-symbolic"),
        ("clients", t("Clients"), "adctrl-clients-symbolic"),
    ];
    let mut headers = vec![];
    for (name, title, icon) in tabs {
        let h = adw::HeaderBar::new();
        let wt = adw::WindowTitle::new(title, &server_name);
        h.set_title_widget(Some(&wt));
        h.pack_end(&profile_button(win));
        let content: gtk::Widget = match name {
            "overview" => overview::view(win, &h, &wt),
            "queries" => queries::view(win, &h),
            "filters" => filters::view(win),
            _ => clients::view(win, &h),
        };
        let tv = adw::ToolbarView::new();
        tv.add_top_bar(&h);
        content.add_css_class("tab-content");
        tv.set_content(Some(&content));
        stack.add_titled_with_icon(&tv, Some(name), title, icon);
        headers.push(h);
    }
    let switcher = adw::ViewSwitcher::builder().stack(&stack).policy(adw::ViewSwitcherPolicy::Narrow).build();
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    bar.add_css_class("ctrl-tabbar");
    bar.set_halign(gtk::Align::Center);
    bar.set_valign(gtk::Align::End);
    bar.append(&switcher);
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&stack));
    overlay.add_overlay(&bar);
    // Tablets and landscape: the tabs move to the header.
    let wide = adw::Breakpoint::new(adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MinWidth, 700.0, adw::LengthUnit::Sp));
    wide.add_setter(&bar, "visible", Some(&false.to_value()));
    for h in &headers {
        let top = adw::ViewSwitcher::builder().stack(&stack).policy(adw::ViewSwitcherPolicy::Wide).visible(false).build();
        h.pack_start(&top);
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
    adw::NavigationPage::builder().title("AdCtrl").tag("home").child(&overlay).build()
}
