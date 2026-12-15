// SPDX-License-Identifier: GPL-3.0-only
//! Ctrl Tonal, the series' look (Theme.kt, Tonal.kt, Pulse.kt, Island.kt): every screen is built from
//! deep tones of one colour family (soft light ones in light mode), with cards as solid rounded blocks
//! one tone above the background and a see-through floating tab bar in the bar tone.
//!
//! The tones are worked out from one colour, as on Android: the system accent (libadwaita's, set in
//! the phone's settings) when "Colour from wallpaper" is on and the desktop offers one, otherwise
//! AdCtrl's own green. Light or dark: System (Phosh's setting through libadwaita's StyleManager),
//! Light, Dark or Black. The palette is written as CSS variables and swapped whenever any of that
//! changes.

use std::cell::{Cell, RefCell};

/// AdCtrl's own colour, the seed of every tone when wallpaper colours are off (CtrlColors.Seed).
pub const SEED: Rgb = Rgb(0x34 as f32 / 255.0, 0xD3 as f32 / 255.0, 0x99 as f32 / 255.0);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgb(pub f32, pub f32, pub f32);

fn byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

impl Rgb {
    fn hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", byte(self.0), byte(self.1), byte(self.2))
    }
    fn rgba(self, a: f32) -> String {
        format!("rgba({}, {}, {}, {a})", byte(self.0), byte(self.1), byte(self.2))
    }
    /// Mixes towards [o] by [f] (Compose's lerp).
    pub fn lerp(self, o: Rgb, f: f32) -> Rgb {
        Rgb(self.0 + (o.0 - self.0) * f, self.1 + (o.1 - self.1) * f, self.2 + (o.2 - self.2) * f)
    }
    /// Sets this colour as cairo's source.
    pub fn source(self, cr: &gtk::cairo::Context, alpha: f64) {
        cr.set_source_rgba(self.0 as f64, self.1 as f64, self.2 as f64, alpha);
    }
    pub fn stop(self, g: &gtk::cairo::Gradient, offset: f64, alpha: f64) {
        g.add_color_stop_rgba(offset, self.0 as f64, self.1 as f64, self.2 as f64, alpha);
    }
}

fn rgb(hex: u32) -> Rgb {
    Rgb(((hex >> 16) & 0xFF) as f32 / 255.0, ((hex >> 8) & 0xFF) as f32 / 255.0, (hex & 0xFF) as f32 / 255.0)
}

fn hue(c: Rgb) -> f32 {
    let Rgb(r, g, b) = c;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    if d == 0.0 {
        return 0.0;
    }
    let h = if max == r {
        ((g - b) / d) % 6.0
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    } * 60.0;
    if h < 0.0 { h + 360.0 } else { h }
}

fn hsl(hue: f32, s: f32, l: f32) -> Rgb {
    let h = ((hue % 360.0) + 360.0) % 360.0;
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match h {
        h if h < 60.0 => (c, x, 0.0),
        h if h < 120.0 => (x, c, 0.0),
        h if h < 180.0 => (0.0, c, x),
        h if h < 240.0 => (0.0, x, c),
        h if h < 300.0 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    Rgb(r + m, g + m, b + m)
}

/// Ctrl Tonal's tones (Tonal.kt): dark mode is deep and close to black: [background] is the darkest
/// tone, cards sit one step up on [surface], small things (icon circles, chips) one more on [raised],
/// and floating bars on [highest]. [tertiary] is the second hue at the far end of charts.
#[derive(Clone, Copy, Debug)]
pub struct Tonal {
    pub background: Rgb,
    pub surface: Rgb,
    pub raised: Rgb,
    pub highest: Rgb,
    pub primary: Rgb,
    pub on_primary: Rgb,
    pub primary_container: Rgb,
    pub on_primary_container: Rgb,
    pub tertiary: Rgb,
    pub text: Rgb,
    pub muted: Rgb,
}

impl Tonal {
    /// Worked out from one colour: hue kept, tones set per role (Tonal.fromSeed).
    pub fn from_seed(seed: Rgb, dark: bool) -> Tonal {
        let h = hue(seed);
        let t = h + 55.0;
        if dark {
            Tonal {
                background: hsl(h, 0.18, 0.055),
                surface: hsl(h, 0.13, 0.11),
                raised: hsl(h, 0.12, 0.145),
                highest: hsl(h, 0.11, 0.19),
                primary: hsl(h, 0.75, 0.80),
                on_primary: hsl(h, 0.55, 0.18),
                primary_container: hsl(h, 0.42, 0.27),
                on_primary_container: hsl(h, 0.80, 0.90),
                tertiary: hsl(t, 0.65, 0.78),
                text: hsl(h, 0.12, 0.92),
                muted: hsl(h, 0.10, 0.72),
            }
        } else {
            Tonal {
                background: hsl(h, 0.30, 0.975),
                surface: hsl(h, 0.25, 0.935),
                raised: hsl(h, 0.22, 0.905),
                highest: hsl(h, 0.20, 0.88),
                primary: hsl(h, 0.60, 0.33),
                on_primary: Rgb(1.0, 1.0, 1.0),
                primary_container: hsl(h, 0.60, 0.86),
                on_primary_container: hsl(h, 0.60, 0.15),
                tertiary: hsl(t, 0.50, 0.40),
                text: hsl(h, 0.15, 0.10),
                muted: hsl(h, 0.10, 0.35),
            }
        }
    }
}

/// The colours in use now, for what is drawn in code (the hero chart, the queries chart, the egg).
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    /// The accent as a fill (CtrlColors.Fill: switches, the hero chart, the "live" dot).
    pub accent: Rgb,
    /// The second hue (CtrlColors.Second): the far end of the hero chart and its "now" dot.
    pub second: Rgb,
    pub text: Rgb,
    pub muted: Rgb,
}

pub const CHOICES: [(&str, &str); 4] = [("system", "System"), ("light", "Light"), ("dark", "Dark"), ("black", "Black")];

thread_local! {
    /// ("Colour from wallpaper", "Reduce transparency"), as on Android.
    static OPTIONS: Cell<(bool, bool)> = const { Cell::new((true, false)) };
    static CHOICE: RefCell<String> = const { RefCell::new(String::new()) };
    static PROVIDER: RefCell<Option<gtk::CssProvider>> = const { RefCell::new(None) };
    static CURRENT: Cell<Option<Palette>> = const { Cell::new(None) };
    static LISTENERS: RefCell<Vec<Box<dyn Fn()>>> = const { RefCell::new(Vec::new()) };
}

/// The seed: the system accent when "Colour from wallpaper" is on and the desktop has one.
fn seed() -> Rgb {
    let sm = adw::StyleManager::default();
    let (wallpaper, _) = OPTIONS.with(|o| o.get());
    if wallpaper && sm.is_system_supports_accent_colors() {
        let c = sm.accent_color_rgba();
        return Rgb(c.red(), c.green(), c.blue());
    }
    SEED
}

pub fn palette() -> Palette {
    CURRENT.with(|c| c.get()).unwrap_or_else(|| palette_of(&Tonal::from_seed(SEED, true), true))
}

fn fixed(dark: bool) -> (Rgb, Rgb, Rgb, Rgb, Rgb, Rgb) {
    // error, on error, warn, info, error container, on error container (CtrlColors in Theme.kt).
    if dark {
        (rgb(0xFFB4AB), rgb(0x690005), rgb(0xFBCB6B), rgb(0x9CCAFF), rgb(0x93000A), rgb(0xFFDAD6))
    } else {
        (rgb(0xBA1A1A), rgb(0xFFFFFF), rgb(0x8A5A00), rgb(0x1F63B0), rgb(0xFFDAD6), rgb(0x410002))
    }
}

fn palette_of(t: &Tonal, dark: bool) -> Palette {
    Palette { dark, accent: t.primary, second: t.tertiary, text: t.text, muted: t.muted }
}

/// Runs [f] whenever the palette changes (light/dark, accent, options).
pub fn on_change(f: impl Fn() + 'static) {
    LISTENERS.with(|l| l.borrow_mut().push(Box::new(f)));
}

/// The CSS variables of the current look (CtrlColors.palette in Theme.kt).
fn css(dark: bool, black: bool) -> (String, Palette) {
    let seed = seed();
    let t = Tonal::from_seed(seed, dark);
    // CtrlColors.Accent, the older fixed accent: AdCtrl's green, or the wallpaper's dark primary (the
    // You page's picture, the first bar of the top lists, the "connected" dot).
    let fixed_accent = if seed == SEED { SEED } else { Tonal::from_seed(seed, true).primary };
    let (_, reduce) = OPTIONS.with(|o| o.get());
    let bg = if black && dark { Rgb(0.0, 0.0, 0.0) } else { t.background };
    // Laid under the page inside the floating bars' blur, as Haze does with the background colour.
    crate::ui::blurbar::set_backdrop(bg.0, bg.1, bg.2);
    let (error, on_error, warn, info, error_container, on_error_container) = fixed(dark);
    // The floating tab bar: the highest tone, see-through (42%), or solid with "Reduce transparency".
    let bar = if reduce { t.highest.hex() } else { t.highest.rgba(0.42) };
    let edge = if dark { "rgba(255, 255, 255, 0.07)" } else { "rgba(255, 255, 255, 0.6)" };
    // The "showing the state from…" banner: a quiet warm tone.
    let stale = warn.lerp(t.surface, if dark { 0.86 } else { 0.8 });
    let css = format!(
        ":root {{
  --accent-bg-color: {primary};
  --accent-fg-color: {on_primary};
  --accent-color: {primary};
  --window-bg-color: {bg};
  --window-fg-color: {text};
  --view-bg-color: {bg};
  --view-fg-color: {text};
  --headerbar-bg-color: {bg};
  --headerbar-fg-color: {text};
  --headerbar-backdrop-color: {bg};
  --headerbar-shade-color: transparent;
  --headerbar-border-color: transparent;
  --card-bg-color: {surface};
  --card-fg-color: {text};
  --popover-bg-color: {surface};
  --popover-fg-color: {text};
  --dialog-bg-color: {surface};
  --dialog-fg-color: {text};
  --sidebar-bg-color: {bg};
  --thumbnail-bg-color: {surface};
  --destructive-bg-color: {error};
  --destructive-fg-color: {on_error};
  --destructive-color: {error};
  --error-bg-color: {error};
  --error-fg-color: {on_error};
  --error-color: {error};
  --warning-color: {warn};
  --success-color: {primary};
  --ctrl-bg: {bg};
  --ctrl-surface: {surface};
  --ctrl-raised: {raised};
  --ctrl-highest: {highest};
  --ctrl-divider: {raised};
  --ctrl-border: {raised};
  --ctrl-control-outline: {highest};
  --ctrl-muted: {muted};
  --ctrl-disabled: {disabled};
  --ctrl-fixed-accent: {fixed_accent};
  --ctrl-on-fixed-accent: #03140D;
  --ctrl-strong: {primary};
  --ctrl-on-strong: {on_primary};
  --ctrl-container: {container};
  --ctrl-on-container: {on_container};
  --ctrl-second: {tertiary};
  --ctrl-bar: {bar};
  --ctrl-bar-edge: {edge};
  --ctrl-switch-off: {highest};
  --ctrl-knob-off: {muted};
  --ctrl-track: {raised};
  --ctrl-pin-empty: {highest};
  --ctrl-ok: {primary};
  --ctrl-warn: {warn};
  --ctrl-critical: {error};
  --ctrl-info: {info};
  --ctrl-error-container: {error_container};
  --ctrl-on-error-container: {on_error_container};
  --ctrl-stale-container: {stale};
}}
",
        fixed_accent = fixed_accent.hex(),
        primary = t.primary.hex(),
        on_primary = t.on_primary.hex(),
        bg = bg.hex(),
        text = t.text.hex(),
        surface = t.surface.hex(),
        raised = t.raised.hex(),
        highest = t.highest.hex(),
        muted = t.muted.hex(),
        disabled = t.muted.rgba(0.7),
        container = t.primary_container.hex(),
        on_container = t.on_primary_container.hex(),
        tertiary = t.tertiary.hex(),
        error = error.hex(),
        on_error = on_error.hex(),
        warn = warn.hex(),
        info = info.hex(),
        error_container = error_container.hex(),
        on_error_container = on_error_container.hex(),
        stale = stale.hex(),
    );
    (css, palette_of(&t, dark))
}

fn load_palette() {
    let Some(display) = gtk::gdk::Display::default() else { return };
    let dark = adw::StyleManager::default().is_dark();
    let black = CHOICE.with(|c| c.borrow().as_str() == "black");
    let (text, pal) = css(dark, black);
    CURRENT.with(|c| c.set(Some(pal)));
    let provider = gtk::CssProvider::new();
    provider.load_from_string(&text);
    PROVIDER.with(|p| {
        if let Some(old) = p.borrow_mut().take() {
            gtk::style_context_remove_provider_for_display(&display, &old);
        }
        // Above libadwaita's own colours, below the app's rules.
        gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION - 1);
        p.replace(Some(provider));
    });
    LISTENERS.with(|l| l.borrow().iter().for_each(|f| f()));
}

/// Call once at startup with the GResource prefix holding the CSS rules.
pub fn init(resource_prefix: &str, choice: &str, wallpaper: bool, reduce_transparency: bool) {
    OPTIONS.with(|o| o.set((wallpaper, reduce_transparency)));
    crate::ui::blurbar::set_enabled(!reduce_transparency);
    let sm = adw::StyleManager::default();
    sm.connect_dark_notify(|_| load_palette());
    // The phone's accent colour changed in its settings.
    sm.connect_accent_color_notify(|_| load_palette());
    if let Some(display) = gtk::gdk::Display::default() {
        let rules = gtk::CssProvider::new();
        rules.load_from_resource(&format!("{resource_prefix}/style.css"));
        gtk::style_context_add_provider_for_display(&display, &rules, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
    apply(choice);
}

pub fn apply(choice: &str) {
    CHOICE.with(|c| c.replace(choice.to_string()));
    let sm = adw::StyleManager::default();
    sm.set_color_scheme(match choice {
        "light" => adw::ColorScheme::ForceLight,
        "dark" | "black" => adw::ColorScheme::ForceDark,
        _ => adw::ColorScheme::Default,
    });
    load_palette();
}

/// "Colour from wallpaper" and "Reduce transparency" (as on Android).
pub fn set_options(wallpaper: bool, reduce_transparency: bool) {
    OPTIONS.with(|o| o.set((wallpaper, reduce_transparency)));
    crate::ui::blurbar::set_enabled(!reduce_transparency);
    load_palette();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn green_tones_match_android() {
        let d = Tonal::from_seed(SEED, true);
        assert_eq!(d.background.hex(), "#0C110F");
        assert_eq!(d.primary.hex(), "#A6F2D6");
        assert_eq!(d.primary_container.hex(), "#28624D");
        assert_eq!(d.tertiary.hex(), "#A2C3EB");
        let l = Tonal::from_seed(SEED, false);
        assert_eq!(l.background.hex(), "#F7FBF9");
        assert_eq!(l.on_primary.hex(), "#FFFFFF");
    }
}
