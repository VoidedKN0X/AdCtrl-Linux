// SPDX-License-Identifier: GPL-3.0-only
//! What on the Overview needs a look, most important first (Attention.kt).

use crate::api::models::{FilterList, FilteringStatus, ServerStatus, StatsConfig, VersionInfo};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Severity {
    Critical,
    Warning,
    Info,
}

#[derive(Clone, Debug)]
pub enum AttentionItem {
    ProtectionOff,
    Paused(i64),
    FilteringOff,
    ListsNotUpdating(Vec<FilterList>),
    UpdateAvailable(String, bool),
    StatsOff,
}

impl AttentionItem {
    pub fn severity(&self) -> Severity {
        match self {
            AttentionItem::ProtectionOff | AttentionItem::FilteringOff => Severity::Critical,
            AttentionItem::Paused(_) | AttentionItem::ListsNotUpdating(_) => Severity::Warning,
            AttentionItem::UpdateAvailable(..) | AttentionItem::StatsOff => Severity::Info,
        }
    }
}

pub fn compute(status: Option<&ServerStatus>, filtering: Option<&FilteringStatus>, version: Option<&VersionInfo>, stats_config: Option<&StatsConfig>, paused_until: i64, now: i64) -> Vec<AttentionItem> {
    let mut items = vec![];
    if let Some(s) = status {
        if !s.protection_enabled {
            items.push(if paused_until > now { AttentionItem::Paused(paused_until) } else { AttentionItem::ProtectionOff });
        }
    }
    if let Some(f) = filtering {
        if !f.enabled {
            items.push(AttentionItem::FilteringOff);
        }
        let failing = failing_lists(f, now);
        if !failing.is_empty() {
            items.push(AttentionItem::ListsNotUpdating(failing));
        }
    }
    if let Some(v) = version {
        if !v.disabled && !v.new_version.trim().is_empty() && Some(v.new_version.as_str()) != status.map(|s| s.version.as_str()) {
            items.push(AttentionItem::UpdateAvailable(v.new_version.clone(), v.can_autoupdate));
        }
    }
    if stats_config.map(|c| !c.enabled).unwrap_or(false) {
        items.push(AttentionItem::StatsOff);
    }
    items.sort_by_key(|i| i.severity());
    items
}

/// Enabled lists with no rules, never downloaded, or not updated for over twice the interval (at least a day).
pub fn failing_lists(f: &FilteringStatus, now: i64) -> Vec<FilterList> {
    f.filters.iter().chain(f.whitelist_filters.iter()).filter(|l| l.enabled && is_failing(l, f.interval, now)).cloned().collect()
}

fn is_failing(l: &FilterList, interval_hours: i64, now: i64) -> bool {
    if l.rules_count == 0 {
        return true;
    }
    let Some(updated) = last_updated_ms(l) else { return true };
    if interval_hours <= 0 {
        return false;
    }
    let allowed = (2 * interval_hours * 3_600_000).max(24 * 3_600_000);
    now - updated > allowed
}

pub fn last_updated_ms(l: &FilterList) -> Option<i64> {
    crate::ui::fmt::parse_time_ms(&l.last_updated)
}
