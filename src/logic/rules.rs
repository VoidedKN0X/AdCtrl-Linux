// SPDX-License-Identifier: GPL-3.0-only
//! Building and editing AdGuard Home's custom filtering rules (RuleBuilder.kt, RuleEdit.kt,
//! ClientPause.kt, ClientIds).

use serde_json::{json, Value};

// ---------- RuleEdit ----------

#[derive(Clone, Debug, PartialEq)]
pub struct ParsedRule {
    pub allow: bool,
    pub pattern: String,
    pub important: bool,
    pub client: Option<String>,
    pub other: Vec<String>,
}

/// What one block or allow changed, so it can be undone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RuleChange {
    pub added: Vec<String>,
    /// Removed lines with where they were.
    pub removed: Vec<(usize, String)>,
}

impl RuleChange {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty()
    }
}

/// Takes a rule apart; comments, regex and /etc/hosts lines give None.
pub fn parse(rule: &str) -> Option<ParsedRule> {
    let t = rule.trim();
    if t.is_empty() || t.starts_with('!') || t.starts_with('#') {
        return None;
    }
    let allow = t.starts_with("@@");
    let body = if allow { &t[2..] } else { t };
    if body.is_empty() || body.starts_with('/') {
        return None;
    }
    let dollar = body.find('$');
    let pattern = match dollar {
        Some(d) => &body[..d],
        None => body,
    }
    .to_lowercase();
    if pattern.is_empty() || pattern.chars().any(char::is_whitespace) {
        return None;
    }
    let mut important = false;
    let mut client = None;
    let mut other = vec![];
    if let Some(d) = dollar {
        for m in split_modifiers(&body[d + 1..]) {
            if m == "important" {
                important = true;
            } else if let Some(c) = m.strip_prefix("client=") {
                client = Some(c.to_string());
            } else if !m.is_empty() {
                other.push(m);
            }
        }
    }
    Some(ParsedRule { allow, pattern, important, client, other })
}

/// Splits "important,client='a\, b'" at the commas that aren't escaped or quoted.
pub fn split_modifiers(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && i + 1 < chars.len() {
            cur.push(ch);
            cur.push(chars[i + 1]);
            i += 1;
        } else if let Some(q) = quote {
            cur.push(ch);
            if ch == q {
                quote = None;
            }
        } else if ch == '\'' || ch == '"' {
            cur.push(ch);
            quote = Some(ch);
        } else if ch == ',' {
            out.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(ch);
        }
        i += 1;
    }
    out.push(cur.trim().to_string());
    out.into_iter().filter(|x| !x.is_empty()).collect()
}

/// Your rules that are the exact opposite of [new_rule].
pub fn opposites(rules: &[String], new_rule: &str) -> Vec<String> {
    let Some(n) = parse(new_rule) else { return vec![] };
    let mut out: Vec<String> = vec![];
    for r in rules {
        if let Some(p) = parse(r) {
            if p.allow != n.allow && p.pattern == n.pattern && p.client == n.client && p.other.is_empty() {
                let t = r.trim().to_string();
                if !out.contains(&t) {
                    out.push(t);
                }
            }
        }
    }
    out
}

pub fn contains(rules: &[String], rule: &str) -> bool {
    rules.iter().any(|r| r.trim() == rule.trim())
}

pub fn append(current: &[String], rule: &str) -> Option<Vec<String>> {
    if contains(current, rule) {
        return None;
    }
    let mut v = current.to_vec();
    v.push(rule.trim().to_string());
    Some(v)
}

pub fn remove(current: &[String], drop: &[String]) -> (Vec<String>, Vec<(usize, String)>) {
    let set: Vec<&str> = drop.iter().map(|d| d.trim()).collect();
    let removed = current.iter().enumerate().filter(|(_, l)| set.contains(&l.trim())).map(|(i, l)| (i, l.clone())).collect();
    let kept = current.iter().filter(|l| !set.contains(&l.trim())).cloned().collect();
    (kept, removed)
}

/// Undoes [change] on the list as it is now; other edits made since are kept.
pub fn undo(current: &[String], change: &RuleChange) -> Vec<String> {
    let mut list = current.to_vec();
    for a in &change.added {
        if let Some(i) = list.iter().rposition(|l| l.trim() == a.trim()) {
            list.remove(i);
        }
    }
    let mut removed = change.removed.clone();
    removed.sort_by_key(|r| r.0);
    for (index, line) in removed {
        if !list.iter().any(|l| l.trim() == line.trim()) {
            let i = index.min(list.len());
            list.insert(i, line);
        }
    }
    list
}

// ---------- RuleBuilder ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleScope {
    Exact,
    HostAndSubdomains,
    WholeDomain,
}

fn label_ok(l: &str) -> bool {
    let b = l.as_bytes();
    if b.is_empty() || b.len() > 63 {
        return false;
    }
    let ok = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_';
    ok(b[0]) && ok(b[b.len() - 1]) && b.iter().all(|&c| ok(c) || c == b'-')
}

/// [input] as it goes into a rule: lower case, no trailing dot, punycode, "*." dropped. None when it
/// isn't a plain host name.
pub fn normalize_host(input: &str) -> Option<String> {
    let mut h = input.trim().trim_end_matches('.');
    while let Some(rest) = h.strip_prefix("*.") {
        h = rest;
    }
    if h.is_empty() || h.len() > 253 {
        return None;
    }
    let ascii = idna::domain_to_ascii(h).ok()?.to_lowercase();
    if ascii.is_empty() || ascii.len() > 253 {
        return None;
    }
    if !ascii.split('.').all(label_ok) {
        return None;
    }
    Some(ascii)
}

pub fn registrable(host: &str) -> String {
    let Some(h) = normalize_host(host) else { return host.to_string() };
    crate::logic::psl::top_private_domain(&h).unwrap_or(h)
}

pub fn is_wildcard(host: &str) -> bool {
    host.trim().starts_with("*.")
}

/// A blocking rule, or an allow rule that wins over everything ($important), optionally for one client.
pub fn build(block: bool, host: &str, scope: RuleScope, client: Option<&str>) -> Option<String> {
    let h = normalize_host(host)?;
    let pattern = if scope == RuleScope::WholeDomain {
        format!("||{}^", registrable(&h))
    } else if scope == RuleScope::Exact && !is_wildcard(host) {
        format!("|{h}^")
    } else {
        format!("||{h}^")
    };
    let mut mods = vec![];
    if !block {
        mods.push("important".to_string());
    }
    if let Some(c) = client.map(str::trim).filter(|c| !c.is_empty()) {
        mods.push(format!("client={}", quote_client(c)));
    }
    let prefix = if block { "" } else { "@@" };
    Some(if mods.is_empty() { format!("{prefix}{pattern}") } else { format!("{prefix}{pattern}${}", mods.join(",")) })
}

/// An IP, CIDR or ClientID as is; anything else in quotes with \ ' and , escaped.
pub fn quote_client(c: &str) -> String {
    if !c.is_empty() && c.chars().all(|ch| ch.is_ascii_alphanumeric() || ".:_-/".contains(ch)) {
        c.to_string()
    } else {
        format!("'{}'", c.replace('\\', "\\\\").replace('\'', "\\'").replace(',', "\\,"))
    }
}

pub fn is_allow_rule(r: &str) -> bool {
    r.trim_start().starts_with("@@")
}

pub fn set_rules_body(rules: &[String]) -> Value {
    json!({ "rules": rules })
}

// ---------- Client pauses ----------

const MARK: &str = "! AdCtrl pause until ";
const PAUSE_RULE: &str = "@@||*^$important,client=";

#[derive(Clone, Debug)]
pub struct PauseEntry {
    pub client: String,
    pub until_ms: i64,
    pub index: usize,
}

pub fn pause_rule_for(client: &str) -> String {
    format!("{PAUSE_RULE}{}", quote_client(client))
}

pub fn find_pauses(rules: &[String]) -> Vec<PauseEntry> {
    let mut out = vec![];
    for i in 0..rules.len().saturating_sub(1) {
        let line = rules[i].trim();
        let Some(rest) = line.strip_prefix(MARK) else { continue };
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        let Ok(until) = digits.parse::<i64>() else { continue };
        if let Some(c) = rules[i + 1].trim().strip_prefix(PAUSE_RULE) {
            out.push(PauseEntry { client: c.to_string(), until_ms: until, index: i });
        }
    }
    out
}

pub fn pause_until(rules: &[String], client: &str) -> Option<i64> {
    let q = quote_client(client);
    find_pauses(rules).into_iter().find(|e| e.client == q).map(|e| e.until_ms)
}

fn without(rules: &[String], entries: &[PauseEntry]) -> Vec<String> {
    let drop: std::collections::HashSet<usize> = entries.iter().flat_map(|e| [e.index, e.index + 1]).collect();
    rules.iter().enumerate().filter(|(i, _)| !drop.contains(i)).map(|(_, l)| l.clone()).collect()
}

pub fn pause_add(rules: &[String], client: &str, until_ms: i64, label: &str) -> Vec<String> {
    let mut v = pause_remove(rules, client);
    v.push(format!("{MARK}{until_ms} ({label}), removed automatically"));
    v.push(pause_rule_for(client));
    v
}

pub fn pause_remove(rules: &[String], client: &str) -> Vec<String> {
    let q = quote_client(client);
    let e: Vec<PauseEntry> = find_pauses(rules).into_iter().filter(|e| e.client == q).collect();
    without(rules, &e)
}

pub fn pause_remove_expired(rules: &[String], now_ms: i64) -> Vec<String> {
    let e: Vec<PauseEntry> = find_pauses(rules).into_iter().filter(|e| e.until_ms <= now_ms).collect();
    without(rules, &e)
}

pub fn without_all_pauses(rules: &[String]) -> Vec<String> {
    without(rules, &find_pauses(rules))
}

pub fn pause_lines(rules: &[String]) -> Vec<String> {
    find_pauses(rules).into_iter().flat_map(|e| [rules[e.index].clone(), rules[e.index + 1].clone()]).collect()
}

/// What a copy from another server leaves: the source's rules without its pauses, plus the target's own.
pub fn rules_for_copy(source: &[String], target: &[String]) -> Vec<String> {
    let mut v = without_all_pauses(source);
    v.extend(pause_lines(target));
    v
}

pub fn next_pause_end(rules: &[String]) -> Option<i64> {
    find_pauses(rules).into_iter().map(|e| e.until_ms).min()
}

// ---------- Client IDs ----------

#[derive(PartialEq, Eq, Clone, Copy)]
pub enum IdKind {
    Ip,
    Cidr,
    Mac,
    ClientId,
}

pub fn id_kind(id: &str) -> IdKind {
    let t = id.trim();
    let mac = {
        let parts: Vec<&str> = t.split([':', '-']).collect();
        parts.len() == 6 && parts.iter().all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit()))
    };
    if mac {
        IdKind::Mac
    } else if t.contains('/') {
        IdKind::Cidr
    } else if t.parse::<std::net::IpAddr>().is_ok() {
        IdKind::Ip
    } else {
        IdKind::ClientId
    }
}

/// The IDs that can go on the access list (not MAC addresses).
pub fn blockable(ids: &[String]) -> Vec<String> {
    ids.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && id_kind(s) != IdKind::Mac).collect()
}

pub fn is_blocked(ids: &[String], access: Option<&crate::api::models::AccessList>) -> bool {
    let Some(a) = access else { return false };
    let usable = blockable(ids);
    if usable.is_empty() {
        return false;
    }
    if a.allowlist_mode() {
        usable.iter().all(|i| !a.allowed_clients.contains(i))
    } else {
        usable.iter().all(|i| a.disallowed_clients.contains(i))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: &[&str]) -> Vec<String> {
        x.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn builds_rules() {
        assert_eq!(build(true, "ads.example.co.uk", RuleScope::WholeDomain, None).unwrap(), "||example.co.uk^");
        assert_eq!(build(true, "ads.example.com", RuleScope::Exact, None).unwrap(), "|ads.example.com^");
        assert_eq!(build(false, "ads.example.com", RuleScope::HostAndSubdomains, Some("192.168.1.5")).unwrap(), "@@||ads.example.com^$important,client=192.168.1.5");
        assert_eq!(build(true, "x.com", RuleScope::HostAndSubdomains, Some("Kids tablet")).unwrap(), "||x.com^$client='Kids tablet'");
        assert_eq!(build(true, "münchen.de", RuleScope::HostAndSubdomains, None).unwrap(), "||xn--mnchen-3ya.de^");
        assert!(build(true, "a b.com", RuleScope::Exact, None).is_none());
        assert_eq!(build(true, "*.example.com", RuleScope::Exact, None).unwrap(), "||example.com^");
        assert_eq!(registrable("a.b.example.github.io"), "example.github.io");
    }

    #[test]
    fn opposites_and_undo() {
        let rules = v(&["||ads.com^", "@@||ads.com^$important", "@@||ads.com^$dnstype=AAAA", "! c"]);
        assert_eq!(opposites(&rules, "||ads.com^"), v(&["@@||ads.com^$important"]));
        let (kept, removed) = remove(&rules, &v(&["@@||ads.com^$important"]));
        assert_eq!(kept.len(), 3);
        let change = RuleChange { added: v(&["||new.com^"]), removed };
        let mut now = kept.clone();
        now.push("||new.com^".into());
        assert_eq!(undo(&now, &change), rules);
        assert_eq!(split_modifiers("important,client='a\\, b'"), v(&["important", "client='a\\, b'"]));
    }

    #[test]
    fn client_pauses() {
        let r = pause_add(&v(&["||x^"]), "Kids tablet", 1000, "1 Jan 00:00");
        assert_eq!(r[2], "@@||*^$important,client='Kids tablet'");
        assert_eq!(pause_until(&r, "Kids tablet"), Some(1000));
        assert_eq!(pause_remove_expired(&r, 2000), v(&["||x^"]));
        assert_eq!(rules_for_copy(&r, &v(&["||y^"])), v(&["||x^"]));
    }

    #[test]
    fn syntax() {
        use crate::logic::syntax::*;
        let h = hints(&["https://ads.com/x", "*.foo.com", "||bar.com", "||bar.com", "example.com##.ad"]);
        let kinds: Vec<HintKind> = h.iter().map(|x| x.kind).collect();
        assert!(kinds.contains(&HintKind::HasScheme) && kinds.contains(&HintKind::LeadingWildcard) && kinds.contains(&HintKind::MissingSeparator) && kinds.contains(&HintKind::Duplicate) && kinds.contains(&HintKind::Cosmetic));
        assert_eq!(first_bad_upstream("9.9.9.9\ntls://dns.quad9.net\n[/lan/]192.168.1.1\nhttps://dns.quad9.net/dns-query\n[::1]:53", true, true), None);
        assert_eq!(first_bad_upstream("9.9.9.9\nftp://x", true, true), Some(2));
        assert_eq!(first_bad_upstream("[/lan/]1.1.1.1", false, true), Some(1));
        let d = diff(&v(&["a", "b", "c"]), &v(&["a", "c", "d"]));
        assert_eq!(d.len(), 2);
    }
}
