// SPDX-License-Identifier: GPL-3.0-only
//! AdGuard Home's JSON, read leniently: every field has a default, unknown fields are ignored and
//! nulls are dropped before reading (see [`crate::api::client::strip_nulls`]), so nothing crashes.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ServerStatus {
    pub version: String,
    pub dns_addresses: Vec<String>,
    pub dns_port: i64,
    pub http_port: i64,
    pub protection_enabled: bool,
    /// Milliseconds left in a protection pause.
    pub protection_disabled_duration: i64,
    pub dhcp_available: bool,
    pub running: bool,
    pub language: String,
    pub start_time: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Stats {
    pub time_units: String,
    pub num_dns_queries: i64,
    pub num_blocked_filtering: i64,
    pub num_replaced_safebrowsing: i64,
    pub num_replaced_safesearch: i64,
    pub num_replaced_parental: i64,
    /// Seconds.
    pub avg_processing_time: f64,
    pub top_queried_domains: Vec<Map<String, Value>>,
    pub top_clients: Vec<Map<String, Value>>,
    pub top_blocked_domains: Vec<Map<String, Value>>,
    pub top_upstreams_responses: Vec<Map<String, Value>>,
    pub top_upstreams_avg_time: Vec<Map<String, Value>>,
    pub dns_queries: Vec<f64>,
    pub blocked_filtering: Vec<f64>,
    pub replaced_safebrowsing: Vec<f64>,
    pub replaced_parental: Vec<f64>,
}

impl Stats {
    pub fn unit_seconds(&self) -> i64 {
        if self.time_units == "days" { 86_400 } else { 3_600 }
    }
}

/// One row of a top list ({"example.com": 123}).
#[derive(Clone, Debug)]
pub struct TopEntry {
    pub key: String,
    pub value: f64,
}

pub fn top_entries(list: &[Map<String, Value>]) -> Vec<TopEntry> {
    list.iter()
        .filter_map(|o| {
            let (k, v) = o.iter().next()?;
            Some(TopEntry { key: k.clone(), value: v.as_f64()? })
        })
        .collect()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StatsConfig {
    pub enabled: bool,
    /// Milliseconds.
    pub interval: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DnsInfo {
    pub upstream_dns: Vec<String>,
    pub upstream_mode: String,
    pub cache_enabled: Option<bool>,
    pub cache_size: i64,
}

impl DnsInfo {
    pub fn upstreams(&self) -> Vec<String> {
        self.upstream_dns.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && !s.starts_with('#')).collect()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DhcpStatus {
    pub enabled: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct VersionInfo {
    pub disabled: bool,
    pub new_version: String,
    pub announcement: String,
    pub announcement_url: String,
    pub can_autoupdate: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct FilterList {
    pub id: i64,
    pub enabled: bool,
    pub name: String,
    pub url: String,
    pub rules_count: i64,
    pub last_updated: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct FilteringStatus {
    pub enabled: bool,
    /// Hours (0: never).
    pub interval: i64,
    pub filters: Vec<FilterList>,
    pub whitelist_filters: Vec<FilterList>,
    pub user_rules: Vec<String>,
}

impl Default for FilteringStatus {
    fn default() -> Self {
        Self { enabled: true, interval: 24, filters: vec![], whitelist_filters: vec![], user_rules: vec![] }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ClientsResponse {
    pub clients: Vec<Map<String, Value>>,
    pub auto_clients: Vec<RuntimeClient>,
    pub supported_tags: Vec<String>,
}

/// The fields of a persistent client AdCtrl shows and changes.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ClientFields {
    pub name: String,
    pub ids: Vec<String>,
    pub use_global_settings: bool,
    pub filtering_enabled: bool,
    pub parental_enabled: bool,
    pub safebrowsing_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub safe_search: Option<SafeSearch>,
    pub use_global_blocked_services: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked_services: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstreams: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ignore_querylog: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ignore_statistics: Option<bool>,
}

impl Default for ClientFields {
    fn default() -> Self {
        Self {
            name: String::new(),
            ids: vec![],
            use_global_settings: true,
            filtering_enabled: false,
            parental_enabled: false,
            safebrowsing_enabled: false,
            safe_search: None,
            use_global_blocked_services: true,
            blocked_services: None,
            upstreams: None,
            tags: None,
            ignore_querylog: None,
            ignore_statistics: None,
        }
    }
}

/// A persistent client: the fields, and the server's own JSON (changes are made to it).
#[derive(Clone, Debug)]
pub struct PersistentClient {
    pub fields: ClientFields,
    pub raw: Map<String, Value>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RuntimeClient {
    pub ip: String,
    pub name: String,
    pub source: String,
    pub whois_info: Whois,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AccessList {
    pub allowed_clients: Vec<String>,
    pub disallowed_clients: Vec<String>,
    pub blocked_hosts: Vec<String>,
}

impl AccessList {
    pub fn allowlist_mode(&self) -> bool {
        !self.allowed_clients.is_empty()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ClientFind {
    pub name: String,
    pub ids: Vec<String>,
    pub disallowed: bool,
    pub disallowed_rule: String,
    pub whois_info: Whois,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BlockedServicesAll {
    pub blocked_services: Vec<BlockedService>,
    pub groups: Vec<Value>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BlockedService {
    pub id: String,
    pub name: String,
    pub group_id: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BlockedServicesConfig {
    pub ids: Vec<String>,
    pub schedule: PauseSchedule,
}

/// When blocked services are not blocked, per weekday. Milliseconds since midnight in [time_zone].
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PauseSchedule {
    pub time_zone: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sun: Option<DayRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mon: Option<DayRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tue: Option<DayRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wed: Option<DayRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thu: Option<DayRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fri: Option<DayRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sat: Option<DayRange>,
}

impl Default for PauseSchedule {
    fn default() -> Self {
        Self { time_zone: "Local".into(), sun: None, mon: None, tue: None, wed: None, thu: None, fri: None, sat: None }
    }
}

impl PauseSchedule {
    /// Monday first: (0 = Monday … 6 = Sunday, range).
    pub fn days(&self) -> [(usize, Option<DayRange>); 7] {
        [(0, self.mon), (1, self.tue), (2, self.wed), (3, self.thu), (4, self.fri), (5, self.sat), (6, self.sun)]
    }
    pub fn with(&self, day: usize, r: Option<DayRange>) -> Self {
        let mut s = self.clone();
        match day {
            0 => s.mon = r,
            1 => s.tue = r,
            2 => s.wed = r,
            3 => s.thu = r,
            4 => s.fri = r,
            5 => s.sat = r,
            _ => s.sun = r,
        }
        s
    }
    pub fn is_empty(&self) -> bool {
        self.days().iter().all(|(_, r)| r.map(|r| r.is_empty()).unwrap_or(true))
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DayRange {
    pub start: i64,
    pub end: i64,
}

impl DayRange {
    pub fn is_empty(&self) -> bool {
        self.end <= self.start
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Rewrite {
    pub domain: String,
    pub answer: String,
    pub enabled: bool,
}

impl Default for Rewrite {
    fn default() -> Self {
        Self { domain: String::new(), answer: String::new(), enabled: true }
    }
}

impl Rewrite {
    pub fn key(&self) -> String {
        format!("{}\u{0}{}", self.domain, self.answer)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EnabledStatus {
    pub enabled: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SafeSearch {
    pub enabled: bool,
    pub bing: bool,
    pub duckduckgo: bool,
    pub ecosia: bool,
    pub google: bool,
    pub pixabay: bool,
    pub yandex: bool,
    pub youtube: bool,
}

impl Default for SafeSearch {
    fn default() -> Self {
        Self { enabled: false, bing: true, duckduckgo: true, ecosia: true, google: true, pixabay: true, yandex: true, youtube: true }
    }
}

// ---------- DHCP and encryption ----------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DhcpV4 {
    pub gateway_ip: String,
    pub subnet_mask: String,
    pub range_start: String,
    pub range_end: String,
    pub lease_duration: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DhcpV6 {
    pub range_start: String,
    pub lease_duration: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DhcpLease {
    pub mac: String,
    pub ip: String,
    pub hostname: String,
    pub expires: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DhcpInfo {
    pub enabled: bool,
    pub interface_name: String,
    pub v4: DhcpV4,
    pub v6: DhcpV6,
    pub leases: Vec<DhcpLease>,
    pub static_leases: Vec<DhcpLease>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TlsStatus {
    pub enabled: bool,
    pub server_name: String,
    pub force_https: bool,
    pub port_https: i64,
    pub port_dns_over_tls: i64,
    pub port_dns_over_quic: i64,
    pub port_dnscrypt: i64,
    pub serve_plain_dns: bool,
    pub valid_cert: bool,
    pub valid_chain: bool,
    pub valid_key: bool,
    pub valid_pair: bool,
    pub key_type: String,
    pub subject: String,
    pub issuer: String,
    pub not_before: String,
    pub not_after: String,
    pub dns_names: Vec<String>,
    pub warning_validation: String,
}

impl TlsStatus {
    pub fn has_certificate(&self) -> bool {
        !self.not_after.trim().is_empty() && !self.not_after.starts_with("0001-")
    }
}

// ---------- DNS settings ----------

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DnsSettings {
    pub upstream_dns: Vec<String>,
    pub upstream_dns_file: String,
    pub bootstrap_dns: Vec<String>,
    pub fallback_dns: Vec<String>,
    pub local_ptr_upstreams: Vec<String>,
    pub default_local_ptr_upstreams: Vec<String>,
    pub upstream_mode: String,
    pub use_private_ptr_resolvers: bool,
    pub cache_size: i64,
    pub cache_ttl_min: i64,
    pub cache_ttl_max: i64,
    pub cache_optimistic: bool,
    pub cache_enabled: Option<bool>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RetentionConfig {
    pub enabled: bool,
    pub interval: i64,
    pub anonymize_client_ip: bool,
}

// ---------- Query log ----------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct QueryLogPage {
    pub oldest: String,
    pub data: Vec<QueryLogItem>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct QueryLogItem {
    pub answer: Vec<DnsAnswer>,
    pub original_answer: Vec<DnsAnswer>,
    pub cached: bool,
    pub upstream: String,
    pub answer_dnssec: bool,
    pub client: String,
    pub client_id: String,
    pub client_info: Option<QueryClientInfo>,
    pub client_proto: String,
    pub ecs: String,
    #[serde(rename = "elapsedMs")]
    pub elapsed_ms: String,
    pub question: DnsQuestion,
    pub reason: String,
    pub rules: Vec<ResultRule>,
    pub service_name: String,
    pub status: String,
    pub time: String,
}

impl QueryLogItem {
    pub fn domain(&self) -> String {
        let n = if self.question.unicode_name.trim().is_empty() { &self.question.name } else { &self.question.unicode_name };
        n.trim_end_matches('.').to_string()
    }
    pub fn ascii_domain(&self) -> String {
        let n = if self.question.name.trim().is_empty() { &self.question.unicode_name } else { &self.question.name };
        n.trim_end_matches('.').to_lowercase()
    }
    pub fn client_label(&self) -> String {
        if let Some(n) = self.client_info.as_ref().map(|c| c.name.clone()).filter(|n| !n.trim().is_empty()) {
            return n;
        }
        if self.client.trim().is_empty() { self.client_id.clone() } else { self.client.clone() }
    }
    /// The client a rule can name: its IP address or ClientID.
    pub fn rule_client(&self) -> Option<String> {
        let c = if self.client.trim().is_empty() { self.client_id.clone() } else { self.client.clone() };
        (!c.trim().is_empty()).then_some(c)
    }
    pub fn elapsed(&self) -> Option<f64> {
        self.elapsed_ms.parse().ok()
    }
    pub fn key(&self) -> String {
        format!("{}|{}|{}|{}", self.time, self.client, self.question.name, self.question.qtype)
    }
    pub fn kind(&self) -> QueryKind {
        QueryKind::of(&self.reason)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DnsAnswer {
    #[serde(rename = "type")]
    pub rtype: String,
    pub value: String,
    pub ttl: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DnsQuestion {
    pub class: String,
    pub name: String,
    pub unicode_name: String,
    #[serde(rename = "type")]
    pub qtype: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct QueryClientInfo {
    pub name: String,
    pub disallowed: bool,
    pub disallowed_rule: String,
    pub whois: Whois,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Whois {
    pub city: String,
    pub country: String,
    pub orgname: String,
}

impl Whois {
    pub fn summary(&self) -> Option<String> {
        let parts: Vec<&str> = [self.orgname.as_str(), self.city.as_str(), self.country.as_str()].into_iter().filter(|s| !s.trim().is_empty()).collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ResultRule {
    pub filter_list_id: i64,
    pub text: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CheckHostResult {
    pub reason: String,
    pub rules: Vec<ResultRule>,
    pub service_name: String,
    pub cname: String,
    pub ip_addrs: Vec<String>,
}

impl CheckHostResult {
    pub fn kind(&self) -> QueryKind {
        QueryKind::of(&self.reason)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueryKind {
    Blocked,
    BlockedService,
    SafeBrowsing,
    Parental,
    SafeSearch,
    Allowed,
    Rewritten,
    Processed,
    Error,
}

impl QueryKind {
    pub fn is_blocked(self) -> bool {
        matches!(self, QueryKind::Blocked | QueryKind::BlockedService | QueryKind::SafeBrowsing | QueryKind::Parental)
    }
    pub fn of(reason: &str) -> Self {
        match reason {
            "FilteredBlackList" | "FilteredInvalid" => QueryKind::Blocked,
            "FilteredBlockedService" => QueryKind::BlockedService,
            "FilteredSafeBrowsing" => QueryKind::SafeBrowsing,
            "FilteredParental" => QueryKind::Parental,
            "FilteredSafeSearch" => QueryKind::SafeSearch,
            "NotFilteredWhiteList" | "NotFilteredAllowList" => QueryKind::Allowed,
            "Rewrite" | "RewriteEtcHosts" | "RewriteRule" | "Rewritten" | "RewrittenAutoHosts" | "RewrittenRule" => QueryKind::Rewritten,
            "NotFilteredError" => QueryKind::Error,
            _ => QueryKind::Processed,
        }
    }
}

/// The status filter of the Queries tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueryFilter {
    All,
    Blocked,
    Allowed,
    Processed,
    Rewritten,
    SafeBrowsing,
    Parental,
}

impl QueryFilter {
    pub const ALL: [QueryFilter; 7] = [QueryFilter::All, QueryFilter::Blocked, QueryFilter::Allowed, QueryFilter::Processed, QueryFilter::Rewritten, QueryFilter::SafeBrowsing, QueryFilter::Parental];
    pub fn reasons(self) -> &'static [&'static str] {
        match self {
            QueryFilter::All => &[],
            QueryFilter::Blocked => &["FilteredBlackList", "FilteredBlockedService", "FilteredInvalid"],
            QueryFilter::Allowed => &["NotFilteredWhiteList"],
            QueryFilter::Processed => &["NotFilteredNotFound"],
            QueryFilter::Rewritten => &["Rewrite", "RewriteEtcHosts", "RewriteRule"],
            QueryFilter::SafeBrowsing => &["FilteredSafeBrowsing"],
            QueryFilter::Parental => &["FilteredParental"],
        }
    }
    pub fn response_status(self) -> Option<&'static str> {
        match self {
            QueryFilter::All => None,
            QueryFilter::Blocked => Some("blocked"),
            QueryFilter::Allowed => Some("whitelisted"),
            QueryFilter::Processed => Some("processed"),
            QueryFilter::Rewritten => Some("rewritten"),
            QueryFilter::SafeBrowsing => Some("blocked_safebrowsing"),
            QueryFilter::Parental => Some("blocked_parental"),
        }
    }
}

/// One server's answer from test_upstream_dns.
#[derive(Clone, Debug)]
pub struct UpstreamTest {
    pub server: String,
    pub ok: bool,
    pub message: String,
}
