// SPDX-License-Identifier: GPL-3.0-only
//! Ctrl easter eggs (EasterEgg.kt): small hidden surprises. An egg plays over the whole window for a
//! moment (a burst of confetti, or only a short line of text in a bubble at the top) and then goes away
//! by itself. It never changes anything and never takes a tap.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use rand::Rng;

use crate::theme::Rgb;
use crate::ui::window::Window;

pub enum Kind {
    Confetti,
    Note,
}

struct Bit {
    vx: f64,
    vy: f64,
    color: Rgb,
    spin: f64,
    turn: f64,
    size: f64,
}

/// Plays an egg over [win]: [kind], with [text] in a small bubble at the top if given.
pub fn fire(win: &Window, text: Option<&str>, kind: Kind) {
    crate::haptic(crate::haptic::FIRM);
    let layer = win.layer().clone();
    let root = gtk::Overlay::builder().can_target(false).can_focus(false).build();
    let area = gtk::DrawingArea::builder().hexpand(true).vexpand(true).can_target(false).build();
    root.set_child(Some(&area));
    if let Kind::Confetti = kind {
        let pal = crate::theme::palette();
        // The theme's primary and tertiary (the info blue), gold, white and coral, as on Android.
        let info = if pal.dark { Rgb(0x9C as f32 / 255.0, 0xCA as f32 / 255.0, 1.0) } else { Rgb(0x1F as f32 / 255.0, 0x63 as f32 / 255.0, 0xB0 as f32 / 255.0) };
        let colors = [pal.accent, info, Rgb(1.0, 0xD5 as f32 / 255.0, 0x4F as f32 / 255.0), Rgb(1.0, 1.0, 1.0), Rgb(1.0, 0x8A as f32 / 255.0, 0x80 as f32 / 255.0)];
        let mut r = rand::thread_rng();
        // Android's numbers are in device pixels; these are in GTK's logical ones (about 2.5 times as big).
        let bits: Vec<Bit> = (0..90)
            .map(|_| {
                let a = -std::f64::consts::FRAC_PI_2 + (r.gen_range(0.0..1.0f64) - 0.5) * 2.2;
                let v = 360.0 + r.gen_range(0.0..1.0f64) * 360.0;
                Bit { vx: a.cos() * v, vy: a.sin() * v, color: colors[r.gen_range(0..colors.len())], spin: r.gen_range(0.0..1.0f64) * 360.0, turn: (r.gen_range(0.0..1.0f64) - 0.5) * 720.0, size: 2.5 + r.gen_range(0.0..1.0f64) * 3.5 }
            })
            .collect();
        let start = Rc::new(Cell::new(None::<i64>));
        let s2 = start.clone();
        area.set_draw_func(move |a, cr, w, h| {
            let now = a.frame_clock().map(|c| c.frame_time()).unwrap_or(0);
            let t = s2.get().map(|s| (now - s) as f64 / 1e6).unwrap_or(0.0);
            let (ox, oy) = (w as f64 / 2.0, h as f64 * 0.38);
            for b in &bits {
                let x = ox + b.vx * t;
                let y = oy + b.vy * t + 600.0 * t * t;
                let _ = cr.save();
                cr.translate(x, y);
                cr.rotate((b.spin + b.turn * t).to_radians());
                b.color.source(cr, 1.0);
                cr.rectangle(-b.size / 2.0, -b.size / 4.0, b.size, b.size / 2.0);
                let _ = cr.fill();
                let _ = cr.restore();
            }
        });
        area.add_tick_callback(move |a, clock| {
            if start.get().is_none() {
                start.set(Some(clock.frame_time()));
            }
            a.queue_draw();
            glib::ControlFlow::Continue
        });
    }
    if let Some(text) = text {
        let note = gtk::Label::builder().label(text).wrap(true).justify(gtk::Justification::Center).halign(gtk::Align::Center).valign(gtk::Align::Start).css_classes(["egg-note"]).can_target(false).build();
        root.add_overlay(&note);
    }
    layer.add_overlay(&root);
    // Fades out after 2.2 s and is gone by 2.8 s.
    let r2 = root.clone();
    glib::timeout_add_local_once(std::time::Duration::from_millis(2200), move || {
        let r3 = r2.clone();
        let target = adw::CallbackAnimationTarget::new(move |v| r3.set_opacity(v));
        let anim = adw::TimedAnimation::builder().widget(&r2).value_from(1.0).value_to(0.0).duration(500).target(&target).build();
        anim.play();
    });
    glib::timeout_add_local_once(std::time::Duration::from_millis(2800), move || layer.remove_overlay(&root));
}
