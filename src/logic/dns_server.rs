// SPDX-License-Identifier: GPL-3.0-only
//! The "DNS server settings" of AdGuard Home (dns_info, dns_config): how it answers blocked names,
//! the rate limit, DNSSEC and EDNS Client Subnet. The upstream servers and the cache are in [super::ops].
//! A setting this AdGuard Home doesn't report is None: it isn't shown and never sent.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DnsServer {
    pub blocking_mode: Option<String>,
    pub blocking_ipv4: Option<String>,
    pub blocking_ipv6: Option<String>,
    pub blocked_response_ttl: Option<i64>,
    pub ratelimit: Option<i64>,
    pub ratelimit_subnet_len_ipv4: Option<i64>,
    pub ratelimit_subnet_len_ipv6: Option<i64>,
    pub ratelimit_whitelist: Option<Vec<String>>,
    pub dnssec_enabled: Option<bool>,
    pub disable_ipv6: Option<bool>,
    pub edns_cs_enabled: Option<bool>,
    pub edns_cs_use_custom: Option<bool>,
    pub edns_cs_custom_ip: Option<String>,
    pub upstream_timeout: Option<i64>,
}

pub const CUSTOM_IP: &str = "custom_ip";
pub const BLOCKING_MODES: [&str; 5] = ["default", "refused", "nxdomain", "null_ip", CUSTOM_IP];
const U32: i64 = u32::MAX as i64;

/// A field that can't be saved as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bad {
    Ipv4,
    Ipv6,
    BlockedTtl,
    RateLimit,
    Subnet4,
    Subnet6,
    /// The n-th line of the allowlist.
    Allowlist(usize),
    EcsIp,
    Timeout,
}

impl DnsServer {
    pub fn custom_ip(&self) -> bool {
        self.blocking_mode.as_deref() == Some(CUSTOM_IP)
    }

    /// Everything AdGuard Home would refuse. What isn't used now (the address of another blocking
    /// mode) isn't checked.
    pub fn problems(&self) -> Vec<Bad> {
        let mut out = vec![];
        let out_of = |v: Option<i64>, min: i64, max: i64| v.is_some_and(|v| !(min..=max).contains(&v));
        if self.custom_ip() {
            if self.blocking_ipv4.as_deref().unwrap_or("").parse::<Ipv4Addr>().is_err() {
                out.push(Bad::Ipv4);
            }
            if self.blocking_ipv6.as_deref().unwrap_or("").parse::<Ipv6Addr>().is_err() {
                out.push(Bad::Ipv6);
            }
        }
        for (bad, b) in [
            (out_of(self.blocked_response_ttl, 0, U32), Bad::BlockedTtl),
            (out_of(self.ratelimit, 0, U32), Bad::RateLimit),
            (out_of(self.ratelimit_subnet_len_ipv4, 0, 32), Bad::Subnet4),
            (out_of(self.ratelimit_subnet_len_ipv6, 0, 128), Bad::Subnet6),
            (out_of(self.upstream_timeout, 1, U32), Bad::Timeout),
        ] {
            if bad {
                out.push(b);
            }
        }
        if let Some(i) = self.ratelimit_whitelist.iter().flatten().position(|a| a.parse::<IpAddr>().is_err()) {
            out.push(Bad::Allowlist(i + 1));
        }
        if self.edns_cs_enabled == Some(true) && self.edns_cs_use_custom == Some(true) && self.edns_cs_custom_ip.as_deref().unwrap_or("").parse::<IpAddr>().is_err() {
            out.push(Bad::EcsIp);
        }
        out
    }

    /// What dns_config gets to go from `from` to this: only what changed, so a setting someone else
    /// changed meanwhile stays. Settings AdGuard Home checks together go together.
    pub fn changes(&self, from: &DnsServer) -> Map<String, Value> {
        let (a, b) = (json!(from), json!(self));
        let mut out: Map<String, Value> = b.as_object().into_iter().flatten().filter(|(k, v)| !v.is_null() && a.get(k.as_str()) != Some(v)).map(|(k, v)| (k.clone(), v.clone())).collect();
        let mut together = |keys: &[&str], needed: bool| {
            if keys.iter().any(|k| out.contains_key(*k)) {
                for k in keys {
                    match b.get(*k) {
                        Some(v) if needed && !v.is_null() => out.insert(k.to_string(), v.clone()),
                        // An address that isn't used isn't sent: it may be empty or half typed.
                        _ if !needed && k.contains("ip") => out.remove(*k),
                        _ => None,
                    };
                }
            }
        };
        together(&["blocking_mode", "blocking_ipv4", "blocking_ipv6"], self.custom_ip());
        together(&["edns_cs_enabled", "edns_cs_use_custom", "edns_cs_custom_ip"], self.edns_cs_enabled == Some(true) && self.edns_cs_use_custom == Some(true));
        out
    }
}

/// The addresses of the allowlist field, one per line.
pub fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> DnsServer {
        serde_json::from_value(json!({
            "upstream_dns": ["9.9.9.9"], "protection_enabled": true, "blocking_mode": "default", "blocking_ipv4": "", "blocking_ipv6": "", "blocked_response_ttl": 10,
            "ratelimit": 20, "ratelimit_subnet_len_ipv4": 24, "ratelimit_subnet_len_ipv6": 56, "ratelimit_whitelist": ["192.168.0.10"], "dnssec_enabled": false,
            "disable_ipv6": false, "edns_cs_enabled": false, "edns_cs_use_custom": false, "edns_cs_custom_ip": ""
        }))
        .unwrap()
    }

    #[test]
    fn only_changes_are_sent() {
        let a = info();
        assert!(a.problems().is_empty());
        // An older AdGuard Home without a timeout setting: nothing to show or send.
        assert_eq!(a.upstream_timeout, None);
        assert!(a.changes(&a).is_empty());
        let mut b = a.clone();
        b.dnssec_enabled = Some(true);
        b.ratelimit = Some(0);
        assert_eq!(Value::Object(b.changes(&a)), json!({"dnssec_enabled": true, "ratelimit": 0}));
    }

    #[test]
    fn blocking_addresses_go_with_their_mode() {
        let a = info();
        let mut b = a.clone();
        b.blocking_mode = Some(CUSTOM_IP.into());
        b.blocking_ipv4 = Some("192.168.0.5".into());
        assert_eq!(b.problems(), [Bad::Ipv6]);
        b.blocking_ipv6 = Some("fd00::5".into());
        assert!(b.problems().is_empty());
        assert_eq!(Value::Object(b.changes(&a)), json!({"blocking_mode": "custom_ip", "blocking_ipv4": "192.168.0.5", "blocking_ipv6": "fd00::5"}));
        // Only one address changed: AdGuard Home still wants the mode and both.
        let mut c = b.clone();
        c.blocking_ipv4 = Some("192.168.0.6".into());
        assert_eq!(c.changes(&b).len(), 3);
        // Back to another mode, with a half-typed address left behind.
        c.blocking_mode = Some("nxdomain".into());
        c.blocking_ipv4 = Some("192.168.".into());
        assert!(c.problems().is_empty());
        assert_eq!(Value::Object(c.changes(&b)), json!({"blocking_mode": "nxdomain"}));
    }

    #[test]
    fn client_subnet() {
        let a = info();
        let mut b = a.clone();
        b.edns_cs_enabled = Some(true);
        assert_eq!(b.changes(&a).get("edns_cs_enabled"), Some(&json!(true)));
        assert!(!b.changes(&a).contains_key("edns_cs_custom_ip"));
        b.edns_cs_use_custom = Some(true);
        assert_eq!(b.problems(), [Bad::EcsIp]);
        b.edns_cs_custom_ip = Some("203.0.113.0".into());
        assert_eq!(b.changes(&a).len(), 3);
    }

    #[test]
    fn limits() {
        let mut b = info();
        b.ratelimit = Some(-1);
        b.blocked_response_ttl = Some(U32 + 1);
        b.ratelimit_subnet_len_ipv4 = Some(33);
        b.ratelimit_subnet_len_ipv6 = Some(129);
        b.upstream_timeout = Some(0);
        b.ratelimit_whitelist = Some(lines("192.168.0.10\n\n  printer \n"));
        assert_eq!(b.problems(), [Bad::BlockedTtl, Bad::RateLimit, Bad::Subnet4, Bad::Subnet6, Bad::Timeout, Bad::Allowlist(2)]);
    }
}
