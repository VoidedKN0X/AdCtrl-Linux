// SPDX-License-Identifier: GPL-3.0-only
//! Blocking and allowing domains through the custom rules, keeping them tidy (UserRules.kt): your own
//! opposing rules can be removed first, and a new rule is only added when it's still needed. The whole
//! list is always read first and written back with only the change.

use std::time::Duration;

use crate::api::models::{CheckHostResult, FilteringStatus};
use crate::api::{AghClient, AghError};
use crate::data::servers::Server;
use crate::logic::rules::{self, RuleChange};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RuleOutcome {
    Removed,
    Added,
    RemovedAndAdded,
    Already,
}

#[derive(Clone, Debug, Default)]
pub struct RuleResult {
    pub done: Vec<(Server, RuleOutcome)>,
    pub failed: Vec<(Server, AghError)>,
    pub changes: Vec<(String, RuleChange)>,
}

impl RuleResult {
    pub fn outcome(&self) -> Option<RuleOutcome> {
        let first = self.done.first()?.1;
        self.done.iter().all(|d| d.1 == first).then_some(first)
    }
    pub fn can_undo(&self) -> bool {
        self.changes.iter().any(|(_, c)| !c.is_empty())
    }
}

async fn check(api: &AghClient, host: &str, client: Option<&str>, qtype: Option<&str>) -> Result<CheckHostResult, AghError> {
    let name = rules::normalize_host(host).unwrap_or_else(|| host.trim().trim_end_matches('.').to_string());
    let mut q = vec![("name", name)];
    if api.version().check_host_client() {
        if let Some(c) = client.map(str::trim).filter(|c| !c.is_empty()) {
            q.push(("client", c.to_string()));
        }
        if let Some(t) = qtype.map(str::trim).filter(|t| !t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric())) {
            q.push(("qtype", t.to_string()));
        }
    }
    api.get("filtering/check_host", &q).await
}

async fn current_rules(api: &AghClient) -> Result<Vec<String>, AghError> {
    Ok(api.get::<FilteringStatus>("filtering/status", &[]).await?.user_rules)
}

async fn set_rules(api: &AghClient, list: &[String]) -> Result<(), AghError> {
    api.post("filtering/set_rules", Some(rules::set_rules_body(list))).await.map(|_| ())
}

fn as_wanted(block: bool, r: &CheckHostResult) -> bool {
    if block { r.kind().is_blocked() } else { !r.kind().is_blocked() }
}

async fn opposing_on(api: &AghClient, block: bool, new_rule: Option<&str>, result: &CheckHostResult) -> Result<Vec<String>, AghError> {
    let mut out: Vec<String> = result
        .rules
        .iter()
        .filter(|r| r.filter_list_id == 0 && !r.text.trim().is_empty())
        .map(|r| r.text.trim().to_string())
        .filter(|t| if block { rules::is_allow_rule(t) } else { !rules::is_allow_rule(t) })
        .collect();
    if let Some(n) = new_rule {
        for o in rules::opposites(&current_rules(api).await?, n) {
            if !out.contains(&o) {
                out.push(o);
            }
        }
    }
    Ok(out)
}

/// Your rules on the active server that make [host] the opposite of [block].
pub async fn opposing(api: AghClient, block: bool, host: String, client: Option<String>, new_rule: Option<String>, qtype: Option<String>) -> Vec<String> {
    let Ok(r) = check(&api, &host, client.as_deref(), qtype.as_deref()).await else { return vec![] };
    opposing_on(&api, block, new_rule.as_deref(), &r).await.unwrap_or_default()
}

async fn add_rule(api: &AghClient, rule: &str) -> Result<Option<RuleChange>, AghError> {
    let Some(updated) = rules::append(&current_rules(api).await?, rule) else { return Ok(None) };
    set_rules(api, &updated).await?;
    Ok(Some(RuleChange { added: vec![rule.trim().to_string()], removed: vec![] }))
}

#[allow(clippy::too_many_arguments)]
async fn apply_on(api: &AghClient, block: bool, host: &str, client: Option<&str>, new_rule: &str, remove_opposing: bool, qtype: Option<&str>, logged_blocked: Option<bool>) -> Result<(RuleOutcome, RuleChange), AghError> {
    let before = check(api, host, client, qtype).await?;
    let remove = if remove_opposing { opposing_on(api, block, Some(new_rule), &before).await? } else { vec![] };
    let contradicts = logged_blocked == Some(!block);
    if remove.is_empty() {
        if remove_opposing && as_wanted(block, &before) && !contradicts {
            return Ok((RuleOutcome::Already, RuleChange::default()));
        }
        return Ok(match add_rule(api, new_rule).await? {
            Some(c) => (RuleOutcome::Added, c),
            None => (RuleOutcome::Already, RuleChange::default()),
        });
    }
    let (kept, removed) = rules::remove(&current_rules(api).await?, &remove);
    set_rules(api, &kept).await?;
    for _ in 0..10 {
        tokio::time::sleep(Duration::from_millis(400)).await;
        let after = check(api, host, client, qtype).await?;
        if !after.rules.iter().any(|r| r.filter_list_id == 0 && remove.iter().any(|x| x.trim() == r.text.trim())) {
            return Ok(if as_wanted(block, &after) {
                (RuleOutcome::Removed, RuleChange { added: vec![], removed })
            } else {
                let added = add_rule(api, new_rule).await?.map(|c| c.added).unwrap_or_default();
                (RuleOutcome::RemovedAndAdded, RuleChange { added, removed })
            });
        }
    }
    Ok((RuleOutcome::Removed, RuleChange { added: vec![], removed }))
}

/// Blocks or allows [host] on the active server, or on every writable server with [all].
#[allow(clippy::too_many_arguments)]
pub async fn apply(active: Server, block: bool, host: String, client: Option<String>, new_rule: String, all: bool, remove_opposing: bool, qtype: Option<String>, logged_blocked: Option<bool>) -> RuleResult {
    let targets: Vec<Server> = if all { crate::data::servers::all().into_iter().filter(|s| !s.read_only).collect() } else { vec![active] };
    let mut res = RuleResult::default();
    for s in targets {
        let api = AghClient::ui(&s);
        match apply_on(&api, block, &host, client.as_deref(), &new_rule, remove_opposing, qtype.as_deref(), logged_blocked).await {
            Ok((o, c)) => {
                res.changes.push((s.id.clone(), c));
                res.done.push((s, o));
            }
            Err(e) => res.failed.push((s, e)),
        }
    }
    res
}

/// Puts back what [result] changed, on each server; returns where that failed.
pub async fn undo(result: RuleResult) -> Vec<(Server, AghError)> {
    let mut failed = vec![];
    for (s, _) in &result.done {
        let Some((_, change)) = result.changes.iter().find(|(id, c)| *id == s.id && !c.is_empty()) else { continue };
        let api = AghClient::ui(s);
        let r = async {
            let cur = current_rules(&api).await?;
            let restored = rules::undo(&cur, change);
            if restored != cur {
                set_rules(&api, &restored).await?;
            }
            Ok::<(), AghError>(())
        }
        .await;
        if let Err(e) = r {
            failed.push((s.clone(), e));
        }
    }
    failed
}
