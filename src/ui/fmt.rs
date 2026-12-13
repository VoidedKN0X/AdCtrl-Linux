// SPDX-License-Identifier: GPL-3.0-only
//! Numbers, times and durations as the user reads them (Format.kt, QueryFormat.kt).

use gtk::glib::{DateTime, TimeZone};

use crate::i18n::{f, plural, t};

/// An RFC 3339 time (also with nanoseconds) as ms since the epoch.
pub fn parse_time_ms(raw: &str) -> Option<i64> {
    if raw.trim().is_empty() {
        return None;
    }
    let d = DateTime::from_iso8601(raw.trim(), Some(&TimeZone::utc())).ok()?;
    Some(d.to_unix() * 1000 + (d.microsecond() / 1000) as i64)
}

fn local(ms: i64) -> Option<DateTime> {
    DateTime::from_unix_local(ms.div_euclid(1000)).ok()
}

/// "21:05" in the phone's time zone.
pub fn clock(ms: i64) -> String {
    local(ms).and_then(|d| d.format("%H:%M").ok()).map(|s| s.to_string()).unwrap_or_default()
}

/// "14:02:31" today, "21 Oct 2026, 14:02" before.
pub fn query_time(raw: &str) -> String {
    let Some(ms) = parse_time_ms(raw) else { return raw.to_string() };
    let Some(d) = local(ms) else { return raw.to_string() };
    let today = DateTime::now_local().ok().map(|n| (n.year(), n.day_of_year())) == Some((d.year(), d.day_of_year()));
    let fmt = if today { "%H:%M:%S" } else { "%e %b %Y, %H:%M" };
    d.format(fmt).map(|s| s.trim().to_string()).unwrap_or_else(|_| raw.to_string())
}

/// "21 Oct 2026".
pub fn date(ms: i64) -> String {
    local(ms).and_then(|d| d.format("%e %b %Y").ok()).map(|s| s.trim().to_string()).unwrap_or_default()
}

/// "5 minutes ago", "in 3 hours".
pub fn relative_time(ms: i64) -> String {
    let now = crate::logic::ops::now_ms();
    let diff = now - ms;
    let future = diff < 0;
    let s = diff.abs() / 1000;
    if s < 60 {
        return t("just now").into();
    }
    let (n, one, other, fone, fother) = if s < 3600 {
        (s / 60, "{n} minute ago", "{n} minutes ago", "in {n} minute", "in {n} minutes")
    } else if s < 86_400 {
        (s / 3600, "{n} hour ago", "{n} hours ago", "in {n} hour", "in {n} hours")
    } else if s < 30 * 86_400 {
        (s / 86_400, "{n} day ago", "{n} days ago", "in {n} day", "in {n} days")
    } else {
        return date(ms);
    };
    if future { plural(n, fone, fother, &[]) } else { plural(n, one, other, &[]) }
}

fn group_sep() -> &'static str {
    match crate::i18n::lang() {
        "nl" | "de" => ".",
        "fr" => "\u{202f}",
        _ => ",",
    }
}

fn decimal_sep() -> &'static str {
    match crate::i18n::lang() {
        "nl" | "de" | "fr" => ",",
        _ => ".",
    }
}

/// 1,234,567 with the phone's grouping.
pub fn count(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push_str(group_sep());
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// "12.3" with the phone's decimal separator.
pub fn decimal(v: f64, places: usize) -> String {
    format!("{v:.places$}").replace('.', decimal_sep())
}

/// Milliseconds from seconds: 12 ms, 0.4 ms.
pub fn ms(seconds: f64) -> String {
    let m = seconds * 1000.0;
    let n = if m >= 10.0 { format!("{}", m.round() as i64) } else { decimal(m, 1) };
    f("{value} ms", &[("value", &n)])
}

/// A countdown: 0:42, 9:05, 1:02:30.
pub fn countdown(ms: i64) -> String {
    let total = (ms.max(0) + 999) / 1000;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// "6 hours", "1 day", "90 days": a retention period in ms.
pub fn retention(ms: i64) -> String {
    let hours = ms / 3_600_000;
    if hours > 0 && hours % 24 == 0 {
        plural(hours / 24, "{n} day", "{n} days", &[])
    } else {
        plural(hours, "{n} hour", "{n} hours", &[])
    }
}

pub fn percent(fraction: f64) -> i64 {
    ((fraction * 100.0).round() as i64).clamp(0, 100)
}

/// Strings picked at run time from tables, listed here so scripts/i18n.py finds them.
#[allow(dead_code)]
fn i18n_keys() {
    for s in [t("30 seconds"), t("1 minute"), t("5 minutes"), t("10 minutes"), t("30 minutes"), t("1 hour"), t("2 hours"), t("8 hours"), t("Until I turn it back on")] {
        let _ = s;
    }
    let _ = plural(1, "{n} minute ago", "{n} minutes ago", &[]);
    let _ = plural(1, "{n} hour ago", "{n} hours ago", &[]);
    let _ = plural(1, "{n} day ago", "{n} days ago", &[]);
    let _ = plural(1, "in {n} minute", "in {n} minutes", &[]);
    let _ = plural(1, "in {n} hour", "in {n} hours", &[]);
    let _ = plural(1, "in {n} day", "in {n} days", &[]);
}
