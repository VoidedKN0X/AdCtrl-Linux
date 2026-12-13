// SPDX-License-Identifier: GPL-3.0-only
//! Highlighting and mistake hints for custom rules (RulesSyntax.kt), and the check of upstream DNS
//! lines (UpstreamSyntax in DnsSettings.kt).

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LineKind {
    Blank,
    Comment,
    Block,
    Allow,
    Hosts,
    Regex,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HintKind {
    HasScheme,
    HasPath,
    LeadingWildcard,
    MissingSeparator,
    Cosmetic,
    Empty,
    Duplicate,
    Spaces,
}

#[derive(Clone, Debug)]
pub struct RuleHint {
    pub line: usize,
    pub kind: HintKind,
    pub text: String,
}

fn hosts_line(t: &str) -> bool {
    let mut it = t.split_whitespace();
    let (Some(first), Some(_)) = (it.next(), it.next()) else { return false };
    let v4 = {
        let p: Vec<&str> = first.split('.').collect();
        p.len() == 4 && p.iter().all(|x| !x.is_empty() && x.len() <= 3 && x.chars().all(|c| c.is_ascii_digit()))
    };
    let v6 = first.contains(':') && first.chars().all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.');
    v4 || v6
}

pub fn kind(line: &str) -> LineKind {
    let t = line.trim();
    if t.is_empty() {
        LineKind::Blank
    } else if t.starts_with('#') || t.starts_with('!') {
        LineKind::Comment
    } else if t.starts_with("@@") {
        LineKind::Allow
    } else if t.starts_with('/') && t.len() > 1 && t.split('$').next().unwrap_or("").ends_with('/') {
        LineKind::Regex
    } else if hosts_line(t) {
        LineKind::Hosts
    } else {
        LineKind::Block
    }
}

fn has_path(pattern: &str) -> bool {
    let p = pattern.trim_start_matches('|');
    match p.find('/') {
        Some(i) => i >= 1 && i < p.len() - 1,
        None => false,
    }
}

/// Hints, at most one per line, plus duplicates.
pub fn hints(lines: &[&str]) -> Vec<RuleHint> {
    let mut out = vec![];
    let mut seen: std::collections::HashMap<String, usize> = Default::default();
    for (i, raw) in lines.iter().enumerate() {
        let n = i + 1;
        let t = raw.trim();
        let k = kind(raw);
        if k == LineKind::Blank || k == LineKind::Comment {
            continue;
        }
        match seen.get(t) {
            Some(first) => out.push(RuleHint { line: n, kind: HintKind::Duplicate, text: first.to_string() }),
            None => {
                seen.insert(t.to_string(), n);
            }
        }
        if k == LineKind::Hosts || k == LineKind::Regex {
            continue;
        }
        let body = t.strip_prefix("@@").unwrap_or(t);
        let pattern = body.split('$').next().unwrap_or("");
        let hint = if body.trim().is_empty() || (pattern.trim().is_empty() && !body.starts_with('$')) {
            Some(HintKind::Empty)
        } else if pattern.contains("##") || pattern.contains("#@#") || pattern.contains("#$#") || pattern.contains("#?#") {
            Some(HintKind::Cosmetic)
        } else if pattern.contains("://") {
            Some(HintKind::HasScheme)
        } else if pattern.starts_with("*.") {
            Some(HintKind::LeadingWildcard)
        } else if pattern.contains(' ') {
            Some(HintKind::Spaces)
        } else if has_path(pattern) {
            Some(HintKind::HasPath)
        } else if pattern.starts_with("||") && !pattern.ends_with('^') && !pattern.ends_with('|') && !pattern.ends_with('*') {
            Some(HintKind::MissingSeparator)
        } else {
            None
        };
        if let Some(h) = hint {
            out.push(RuleHint { line: n, kind: h, text: pattern.to_string() });
        }
    }
    out.sort_by_key(|h| h.line);
    out
}

/// An obvious fix for a hint.
pub fn suggestion(h: &RuleHint) -> Option<String> {
    let p = &h.text;
    let host = |s: &str| -> String {
        let s = s.split_once("://").map(|x| x.1).unwrap_or(s);
        let s = s.trim_start_matches('|');
        let s = s.split('/').next().unwrap_or("");
        let s = s.split('^').next().unwrap_or("");
        s.strip_prefix("*.").unwrap_or(s).trim_matches('.').to_string()
    };
    match h.kind {
        HintKind::HasScheme | HintKind::HasPath | HintKind::LeadingWildcard => {
            let x = host(p);
            (!x.trim().is_empty()).then(|| format!("||{x}^"))
        }
        HintKind::MissingSeparator => Some(format!("{p}^")),
        _ => None,
    }
}

#[derive(Clone, Debug)]
pub struct DiffLine {
    pub added: bool,
    pub text: String,
}

/// Lines removed and added between [old] and [new], in order.
pub fn diff(old: &[String], new: &[String]) -> Vec<DiffLine> {
    let (n, m) = (old.len(), new.len());
    if (n as u64) * (m as u64) > 4_000_000 {
        let mut left: std::collections::HashMap<&String, i32> = Default::default();
        for l in new {
            *left.entry(l).or_default() += 1;
        }
        let mut out = vec![];
        for l in old {
            let c = left.entry(l).or_default();
            if *c > 0 {
                *c -= 1;
            } else {
                out.push(DiffLine { added: false, text: l.clone() });
            }
        }
        let mut right: std::collections::HashMap<&String, i32> = Default::default();
        for l in old {
            *right.entry(l).or_default() += 1;
        }
        for l in new {
            let c = right.entry(l).or_default();
            if *c > 0 {
                *c -= 1;
            } else {
                out.push(DiffLine { added: true, text: l.clone() });
            }
        }
        return out;
    }
    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if old[i] == new[j] { lcs[i + 1][j + 1] + 1 } else { lcs[i + 1][j].max(lcs[i][j + 1]) };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = vec![];
    while i < n && j < m {
        if old[i] == new[j] {
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            out.push(DiffLine { added: false, text: old[i].clone() });
            i += 1;
        } else {
            out.push(DiffLine { added: true, text: new[j].clone() });
            j += 1;
        }
    }
    out.extend(old[i..].iter().map(|l| DiffLine { added: false, text: l.clone() }));
    out.extend(new[j..].iter().map(|l| DiffLine { added: true, text: l.clone() }));
    out
}

/// The text as AdGuard Home stores it: one rule per line, trailing blank lines dropped.
pub fn rule_lines(text: &str) -> Vec<String> {
    let mut v: Vec<String> = text.replace("\r\n", "\n").split('\n').map(str::to_string).collect();
    while v.last().map(|l| l.trim().is_empty()).unwrap_or(false) {
        v.pop();
    }
    v
}

// ---------- Upstream DNS lines ----------

const SCHEMES: [&str; 7] = ["udp", "tcp", "tls", "https", "quic", "h3", "sdns"];

/// The lines that count: no blank lines, no comments.
pub fn upstream_entries(lines: &[String]) -> Vec<String> {
    lines.iter().map(|l| l.trim().to_string()).filter(|l| !l.is_empty() && !l.starts_with('#')).collect()
}

pub fn upstream_lines(text: &str) -> Vec<String> {
    text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
}

fn plain_ok(t: &str) -> bool {
    // [ipv6]:port, or host/ip[:port]
    let (host, port) = if let Some(rest) = t.strip_prefix('[') {
        let Some(end) = rest.find(']') else { return false };
        let inner = &rest[..end];
        if inner.is_empty() || !inner.chars().all(|c| c.is_ascii_alphanumeric() || ":.%".contains(c)) {
            return false;
        }
        (None, &rest[end + 1..])
    } else {
        (Some(t), "")
    };
    if let Some(h) = host {
        return !h.is_empty() && h.chars().all(|c| c.is_ascii_alphanumeric() || "_.-:%".contains(c));
    }
    port.is_empty() || (port.starts_with(':') && port.len() <= 6 && port.len() > 1 && port[1..].chars().all(|c| c.is_ascii_digit()))
}

fn token_ok(t: &str) -> bool {
    if let Some(sep) = t.find("://") {
        let scheme = t[..sep].to_lowercase();
        if !SCHEMES.contains(&scheme.as_str()) {
            return false;
        }
        let body = &t[sep + 3..];
        return !body.is_empty() && body.chars().all(|c| c.is_ascii_alphanumeric() || "_.-:%[]/@?=&+~!$'()*,;".contains(c));
    }
    plain_ok(t)
}

fn line_ok(line: &str, domains: bool) -> bool {
    if line.starts_with('#') {
        return true;
    }
    let mut rest = line;
    if line.starts_with("[/") {
        if !domains {
            return false;
        }
        let Some(end) = rest.find("/]") else { return false };
        if end < 2 {
            return false;
        }
        let names = &rest[2..end];
        if names.trim().is_empty() || names.chars().any(char::is_whitespace) {
            return false;
        }
        rest = rest[end + 2..].trim();
        if rest == "#" {
            return true;
        }
        if rest.is_empty() {
            return false;
        }
    }
    let tokens: Vec<&str> = rest.split_whitespace().collect();
    if tokens.is_empty() || (tokens.len() > 1 && !line.starts_with("[/")) {
        return false;
    }
    tokens.iter().all(|t| token_ok(t))
}

/// The 1-based number of the first line that doesn't look like a DNS server, or None.
pub fn first_bad_upstream(text: &str, domains: bool, comments: bool) -> Option<usize> {
    for (i, l) in upstream_lines(text).iter().enumerate() {
        if l.starts_with('#') && !comments {
            return Some(i + 1);
        }
        if !line_ok(l, domains) {
            return Some(i + 1);
        }
    }
    None
}
