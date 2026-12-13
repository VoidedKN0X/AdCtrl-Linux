// SPDX-License-Identifier: GPL-3.0-only
//! The registrable domain of a host (example.co.uk for a.b.example.co.uk), from the Public Suffix
//! List shipped with the app (what OkHttp's topPrivateDomain does on Android).

use std::collections::HashSet;
use std::sync::OnceLock;

struct List {
    rules: HashSet<&'static str>,
    wild: HashSet<&'static str>,
    except: HashSet<&'static str>,
}

fn list() -> &'static List {
    static L: OnceLock<List> = OnceLock::new();
    L.get_or_init(|| {
        let mut l = List { rules: HashSet::new(), wild: HashSet::new(), except: HashSet::new() };
        for line in include_str!("../../data/psl.txt").lines() {
            if let Some(r) = line.strip_prefix('!') {
                l.except.insert(r);
            } else if let Some(r) = line.strip_prefix("*.") {
                l.wild.insert(r);
            } else if !line.is_empty() {
                l.rules.insert(line);
            }
        }
        l
    })
}

/// The number of labels of [host]'s public suffix.
fn suffix_labels(labels: &[&str]) -> usize {
    let l = list();
    let n = labels.len();
    let mut best = 1;
    for i in 0..n {
        let cand = labels[i..].join(".");
        let count = n - i;
        if l.except.contains(cand.as_str()) {
            return count - 1;
        }
        if l.rules.contains(cand.as_str()) && count > best {
            best = count;
        }
        if i + 1 < n {
            let parent = labels[i + 1..].join(".");
            if l.wild.contains(parent.as_str()) && count > best {
                best = count;
            }
        }
    }
    best
}

/// The registrable domain, or None when [host] is itself a public suffix.
pub fn top_private_domain(host: &str) -> Option<String> {
    let labels: Vec<&str> = host.split('.').filter(|s| !s.is_empty()).collect();
    let s = suffix_labels(&labels);
    if labels.len() <= s {
        return None;
    }
    Some(labels[labels.len() - s - 1..].join("."))
}
