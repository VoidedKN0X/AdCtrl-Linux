// SPDX-License-Identifier: GPL-3.0-only
//! Copying settings from one server to another (SyncPlan.kt, ServerSync.kt): read both, work out what
//! has to change on the target, and apply it after a confirmation. Additions first, then changes, then
//! removals, so a copy that stops halfway never leaves the target with less than before.

use serde_json::{json, Map, Value};

use crate::api::models::*;
use crate::api::{AghClient, AghError, AghVersion};
use crate::logic::rules;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum SyncPart {
    Lists,
    Rules,
    Rewrites,
    Services,
    Protection,
    Clients,
}

pub const PARTS: [SyncPart; 6] = [SyncPart::Lists, SyncPart::Rules, SyncPart::Rewrites, SyncPart::Services, SyncPart::Protection, SyncPart::Clients];

#[derive(Clone, Debug)]
pub struct SyncClient {
    pub name: String,
    pub data: Map<String, Value>,
}

#[derive(Clone, Debug, Default)]
pub struct ServerSnapshot {
    pub lists: Vec<FilterList>,
    pub allowlists: Vec<FilterList>,
    pub filtering_enabled: bool,
    pub interval: i64,
    pub rules: Vec<String>,
    pub rewrites: Vec<Rewrite>,
    pub rewrites_enabled: Option<bool>,
    pub services: BlockedServicesConfig,
    pub safe_browsing: bool,
    pub parental: bool,
    pub safe_search: SafeSearch,
    pub clients: Vec<SyncClient>,
}

#[derive(Clone, Debug)]
pub struct ListChange {
    pub url: String,
    pub name: String,
    pub allowlist: bool,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default)]
pub struct SyncPlan {
    pub lists_add: Vec<ListChange>,
    pub lists_remove: Vec<ListChange>,
    pub lists_update: Vec<ListChange>,
    pub filtering_config: Option<(bool, i64)>,
    pub rules: Option<Vec<String>>,
    pub rules_before: usize,
    pub rewrites_add: Vec<Rewrite>,
    pub rewrites_remove: Vec<Rewrite>,
    pub rewrites_toggle: Vec<Rewrite>,
    pub rewrites_enabled: Option<bool>,
    pub services: Option<BlockedServicesConfig>,
    pub safe_browsing: Option<bool>,
    pub parental: Option<bool>,
    pub safe_search: Option<SafeSearch>,
    pub clients_add: Vec<SyncClient>,
    pub clients_update: Vec<SyncClient>,
    pub clients_remove: Vec<String>,
}

impl SyncPlan {
    pub fn steps(&self) -> usize {
        self.lists_add.len()
            + self.lists_add.iter().filter(|l| !l.enabled).count()
            + self.lists_remove.len()
            + self.lists_update.len()
            + self.filtering_config.is_some() as usize
            + self.rules.is_some() as usize
            + self.rewrites_add.len()
            + self.rewrites_remove.len()
            + self.rewrites_toggle.len()
            + self.rewrites_enabled.is_some() as usize
            + self.services.is_some() as usize
            + self.safe_browsing.is_some() as usize
            + self.parental.is_some() as usize
            + self.safe_search.is_some() as usize
            + self.clients_add.len()
            + self.clients_update.len()
            + self.clients_remove.len()
    }
    pub fn is_empty(&self) -> bool {
        self.steps() == 0
    }
    pub fn removals(&self) -> usize {
        self.lists_remove.len() + self.rewrites_remove.len() + self.clients_remove.len()
    }
}

const OUTPUT_ONLY: [&str; 3] = ["disallowed", "disallowed_rule", "whois_info"];

fn normalize_client(raw: &Map<String, Value>) -> Map<String, Value> {
    raw.iter().filter(|(k, v)| !OUTPUT_ONLY.contains(&k.as_str()) && !v.is_null()).map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// Reads everything a copy compares from one server. A part that is missing isn't "none": copying that would empty the other server.
pub async fn read_snapshot(api: &AghClient, version: &AghVersion) -> Result<ServerSnapshot, AghError> {
    let f: FilteringStatus = api.get_all_of("filtering/status", &["enabled", "interval", "filters", "whitelist_filters", "user_rules"]).await?;
    let rewrites: Vec<Rewrite> = crate::api::client::decode(api.get_value("rewrite/list", &[]).await?)?;
    let rewrites_enabled = if version.rewrite_toggle() { Some(api.get_all_of::<EnabledStatus>("rewrite/settings", &["enabled"]).await?.enabled) } else { None };
    let services: BlockedServicesConfig = api.get_all_of("blocked_services/get", &["ids"]).await?;
    let sb = api.get_all_of::<EnabledStatus>("safebrowsing/status", &["enabled"]).await?.enabled;
    let pc = api.get_all_of::<EnabledStatus>("parental/status", &["enabled"]).await?.enabled;
    let ss: SafeSearch = api.get_all_of("safesearch/status", &["enabled"]).await?;
    let clients = api
        .get_all_of::<ClientsResponse>("clients", &["clients"])
        .await?
        .clients
        .into_iter()
        .filter_map(|raw| {
            let name = raw.get("name")?.as_str()?.to_string();
            (!name.trim().is_empty()).then(|| SyncClient { name, data: raw.into_iter().filter(|(k, _)| !OUTPUT_ONLY.contains(&k.as_str())).collect() })
        })
        .collect();
    Ok(ServerSnapshot {
        lists: f.filters,
        allowlists: f.whitelist_filters,
        filtering_enabled: f.enabled,
        interval: f.interval,
        rules: f.user_rules,
        rewrites,
        rewrites_enabled,
        services,
        safe_browsing: sb,
        parental: pc,
        safe_search: ss,
        clients,
    })
}

fn list_key(l: &FilterList, allow: bool) -> String {
    format!("{}{}", if allow { "A" } else { "B" }, l.url)
}

pub fn plan(source: &ServerSnapshot, target: &ServerSnapshot, parts: &[SyncPart]) -> SyncPlan {
    let mut p = SyncPlan { rules_before: target.rules.len(), ..Default::default() };
    if parts.contains(&SyncPart::Lists) {
        let src: Vec<(&FilterList, bool)> = source.lists.iter().map(|l| (l, false)).chain(source.allowlists.iter().map(|l| (l, true))).collect();
        let dst: Vec<(&FilterList, bool)> = target.lists.iter().map(|l| (l, false)).chain(target.allowlists.iter().map(|l| (l, true))).collect();
        let dst_keys: std::collections::HashMap<String, &FilterList> = dst.iter().map(|(l, a)| (list_key(l, *a), *l)).collect();
        let src_keys: std::collections::HashSet<String> = src.iter().map(|(l, a)| list_key(l, *a)).collect();
        for (l, a) in &src {
            match dst_keys.get(&list_key(l, *a)) {
                None => p.lists_add.push(ListChange { url: l.url.clone(), name: l.name.clone(), allowlist: *a, enabled: l.enabled }),
                Some(there) if there.enabled != l.enabled || there.name != l.name => p.lists_update.push(ListChange { url: l.url.clone(), name: l.name.clone(), allowlist: *a, enabled: l.enabled }),
                _ => {}
            }
        }
        for (l, a) in &dst {
            if !src_keys.contains(&list_key(l, *a)) {
                p.lists_remove.push(ListChange { url: l.url.clone(), name: l.name.clone(), allowlist: *a, enabled: l.enabled });
            }
        }
        if source.filtering_enabled != target.filtering_enabled || source.interval != target.interval {
            p.filtering_config = Some((source.filtering_enabled, source.interval));
        }
    }
    if parts.contains(&SyncPart::Rules) {
        let wanted = rules::rules_for_copy(&source.rules, &target.rules);
        if wanted != target.rules {
            p.rules = Some(wanted);
        }
    }
    if parts.contains(&SyncPart::Rewrites) {
        let dst: std::collections::HashMap<String, &Rewrite> = target.rewrites.iter().map(|r| (r.key(), r)).collect();
        let src_keys: std::collections::HashSet<String> = source.rewrites.iter().map(|r| r.key()).collect();
        let mut seen = std::collections::HashSet::new();
        for r in &source.rewrites {
            if !dst.contains_key(&r.key()) && seen.insert(r.key()) {
                p.rewrites_add.push(r.clone());
            }
        }
        let mut seen = std::collections::HashSet::new();
        for r in &target.rewrites {
            if !src_keys.contains(&r.key()) && seen.insert(r.key()) {
                p.rewrites_remove.push(r.clone());
            }
        }
        if target.rewrites_enabled.is_some() {
            p.rewrites_toggle = source.rewrites.iter().filter(|r| dst.get(&r.key()).map(|t| t.enabled != r.enabled).unwrap_or(false)).cloned().collect();
        }
        p.rewrites_enabled = source.rewrites_enabled.filter(|e| target.rewrites_enabled.is_some() && Some(*e) != target.rewrites_enabled);
    }
    if parts.contains(&SyncPart::Services) {
        let a: std::collections::HashSet<&String> = source.services.ids.iter().collect();
        let b: std::collections::HashSet<&String> = target.services.ids.iter().collect();
        if a != b || source.services.schedule != target.services.schedule {
            p.services = Some(source.services.clone());
        }
    }
    if parts.contains(&SyncPart::Protection) {
        p.safe_browsing = (source.safe_browsing != target.safe_browsing).then_some(source.safe_browsing);
        p.parental = (source.parental != target.parental).then_some(source.parental);
        p.safe_search = (source.safe_search != target.safe_search).then(|| source.safe_search.clone());
    }
    if parts.contains(&SyncPart::Clients) {
        let dst: std::collections::HashMap<&String, &SyncClient> = target.clients.iter().map(|c| (&c.name, c)).collect();
        let src: std::collections::HashSet<&String> = source.clients.iter().map(|c| &c.name).collect();
        for c in &source.clients {
            match dst.get(&c.name) {
                None => p.clients_add.push(c.clone()),
                Some(t) if normalize_client(&t.data) != normalize_client(&c.data) => p.clients_update.push(c.clone()),
                _ => {}
            }
        }
        p.clients_remove = target.clients.iter().filter(|c| !src.contains(&c.name)).map(|c| c.name.clone()).collect();
    }
    p
}

#[derive(Clone, Debug)]
pub struct SyncFailure {
    pub part: SyncPart,
    pub subject: String,
    pub error: AghError,
}

fn rewrite_json(r: &Rewrite, with_enabled: bool) -> Value {
    if with_enabled { json!({"domain": r.domain, "answer": r.answer, "enabled": r.enabled}) } else { json!({"domain": r.domain, "answer": r.answer}) }
}

fn refused(e: &AghError) -> bool {
    matches!(e, AghError::Server(..) | AghError::Forbidden(_))
}

/// Applies [plan] to the target. A request the server refuses is noted and the rest goes on; read-only
/// mode, a cancelled "Confirm changes" and an unreachable server stop everything (Err).
pub async fn apply(plan: &SyncPlan, api: &AghClient, version: &AghVersion, progress: impl Fn(usize)) -> Result<Vec<SyncFailure>, AghError> {
    let mut failures: Vec<SyncFailure> = vec![];
    let mut done = 0usize;
    macro_rules! step {
        ($part:expr, $subject:expr, $fut:expr) => {{
            let r: Result<Value, AghError> = $fut.await;
            let ok = match r {
                Ok(_) => true,
                Err(e) if refused(&e) => {
                    failures.push(SyncFailure { part: $part, subject: $subject.to_string(), error: e });
                    false
                }
                Err(e) => return Err(e),
            };
            done += 1;
            progress(done);
            ok
        }};
    }
    let set_url = |l: &ListChange| json!({"url": l.url, "whitelist": l.allowlist, "data": {"enabled": l.enabled, "name": l.name, "url": l.url}});
    for l in &plan.lists_add {
        let subject = if l.name.trim().is_empty() { l.url.clone() } else { l.name.clone() };
        let ok = step!(SyncPart::Lists, subject, api.post("filtering/add_url", Some(json!({"name": l.name, "url": l.url, "whitelist": l.allowlist}))));
        if !l.enabled {
            if ok {
                step!(SyncPart::Lists, subject, api.post("filtering/set_url", Some(set_url(l))));
            } else {
                done += 1;
                progress(done);
            }
        }
    }
    for l in &plan.lists_update {
        let subject = if l.name.trim().is_empty() { l.url.clone() } else { l.name.clone() };
        step!(SyncPart::Lists, subject, api.post("filtering/set_url", Some(set_url(l))));
    }
    for l in &plan.lists_remove {
        let subject = if l.name.trim().is_empty() { l.url.clone() } else { l.name.clone() };
        step!(SyncPart::Lists, subject, api.post("filtering/remove_url", Some(json!({"url": l.url, "whitelist": l.allowlist}))));
    }
    if let Some((enabled, interval)) = plan.filtering_config {
        step!(SyncPart::Lists, "", api.post("filtering/config", Some(json!({"enabled": enabled, "interval": interval}))));
    }
    if let Some(r) = &plan.rules {
        step!(SyncPart::Rules, "", async {
            // The target's client pauses as they are right now.
            api.before_change().await?;
            let current = api.user_rules().await?;
            let wanted = rules::rules_for_copy(r, &current);
            api.post("filtering/set_rules", Some(rules::set_rules_body(&wanted))).await
        });
    }
    for r in &plan.rewrites_add {
        step!(SyncPart::Rewrites, r.domain, api.post("rewrite/add", Some(rewrite_json(r, version.rewrite_toggle()))));
    }
    for r in &plan.rewrites_toggle {
        step!(SyncPart::Rewrites, r.domain, api.put("rewrite/update", Some(json!({"target": rewrite_json(r, false), "update": rewrite_json(r, true)}))));
    }
    for r in &plan.rewrites_remove {
        step!(SyncPart::Rewrites, r.domain, api.post("rewrite/delete", Some(rewrite_json(r, false))));
    }
    if let Some(on) = plan.rewrites_enabled {
        step!(SyncPart::Rewrites, "", api.put("rewrite/settings/update", Some(json!({"enabled": on}))));
    }
    if let Some(s) = &plan.services {
        step!(SyncPart::Services, "", api.put("blocked_services/update", Some(serde_json::to_value(s).unwrap_or_default())));
    }
    if let Some(on) = plan.safe_browsing {
        step!(SyncPart::Protection, "", api.post(if on { "safebrowsing/enable" } else { "safebrowsing/disable" }, None));
    }
    if let Some(on) = plan.parental {
        step!(SyncPart::Protection, "", api.post(if on { "parental/enable" } else { "parental/disable" }, None));
    }
    if let Some(s) = &plan.safe_search {
        step!(SyncPart::Protection, "", api.put("safesearch/settings", Some(serde_json::to_value(s).unwrap_or_default())));
    }
    let mut add_failed: Vec<(SyncClient, usize)> = vec![];
    for c in &plan.clients_add {
        let ok = step!(SyncPart::Clients, c.name, api.post("clients/add", Some(Value::Object(c.data.clone()))));
        if !ok {
            add_failed.push((c.clone(), failures.len() - 1));
        }
    }
    for c in &plan.clients_update {
        step!(SyncPart::Clients, c.name, api.post("clients/update", Some(json!({"name": c.name, "data": Value::Object(c.data.clone())}))));
    }
    for n in &plan.clients_remove {
        step!(SyncPart::Clients, n, api.post("clients/delete", Some(json!({"name": n}))));
    }
    // A new client can be refused because a removed one still used its address: try once more.
    let mut fixed = vec![];
    for (c, idx) in add_failed {
        if api.post("clients/add", Some(Value::Object(c.data.clone()))).await.is_ok() {
            fixed.push(idx);
        }
    }
    let failures = failures.into_iter().enumerate().filter(|(i, _)| !fixed.contains(i)).map(|(_, f)| f).collect();
    Ok(failures)
}
