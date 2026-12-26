// SPDX-License-Identifier: GPL-3.0-only
//! The API calls behind each screen (the repositories of the Android app): Overview, protection,
//! the query log, clients and the DNS settings.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::api::client::decode;
use crate::api::models::*;
use crate::api::{AghClient, AghError, AghVersion};
use crate::data::servers::Server;
use crate::logic::rules;

// ---------- Overview ----------

/// Everything the Overview shows, as last fetched (saved per server, sealed, for when it can't be reached).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OverviewSnapshot {
    pub server_id: String,
    pub status: Option<ServerStatus>,
    pub stats: Option<Stats>,
    pub stats_range_ms: i64,
    pub stats_config: Option<StatsConfig>,
    pub dns_info: Option<DnsInfo>,
    pub dhcp: Option<DhcpStatus>,
    pub version_info: Option<VersionInfo>,
    pub filtering: Option<FilteringStatus>,
    pub updated_at: i64,
}

pub const RANGES: [i64; 4] = [86_400_000, 7 * 86_400_000, 30 * 86_400_000, 90 * 86_400_000];

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Reloads everything. [check_version] also asks AdGuard Home's version check (forced with [force]).
pub async fn refresh_overview(api: AghClient, range_ms: i64, force: bool, check_version: bool, prev: Option<VersionInfo>) -> Result<OverviewSnapshot, AghError> {
    // The status alone first: a sign-in that isn't right any more is tried once, not five times at once.
    let status = api.status().await?;
    let (config, dns, dhcp, filtering) = tokio::join!(
        api.get::<StatsConfig>("stats/config", &[]),
        api.get::<DnsInfo>("dns_info", &[]),
        api.get::<DhcpStatus>("dhcp/status", &[]),
        api.get::<FilteringStatus>("filtering/status", &[]),
    );
    let config = config?;
    let version = AghVersion::parse(&status.version);
    let range = if !version.stats_recent() || (config.interval > 0 && config.interval < range_ms) { 0 } else { range_ms };
    let q: Vec<(&str, String)> = if range > 0 { vec![("recent", range.to_string())] } else { vec![] };
    let stats: Stats = api.get("stats", &q).await?;
    let version_info = if check_version || force {
        match api.post_read("version.json", Some(json!({"recheck_now": force}))).await {
            Ok(v) => decode::<VersionInfo>(v).ok().or(prev),
            Err(_) => prev,
        }
    } else {
        prev
    };
    if status.version != api.server.version {
        crate::data::servers::update(&api.server.id, |s| s.version = status.version.clone());
    }
    Ok(OverviewSnapshot {
        server_id: api.server.id.clone(),
        status: Some(status),
        stats: Some(stats),
        stats_range_ms: range,
        stats_config: Some(config),
        dns_info: dns.ok(),
        dhcp: dhcp.ok(),
        version_info,
        filtering: filtering.ok(),
        updated_at: now_ms(),
    })
}

/// Pauses protection for [pause] ms (Some(None): until turned back on), or turns it back on (None).
async fn send_protection(api: &AghClient, pause: Option<Option<i64>>) -> Result<(), AghError> {
    let legacy = !api.version().protection_duration();
    let modern = |p: Option<Option<i64>>| match p {
        None => json!({"enabled": true}),
        Some(None) => json!({"enabled": false}),
        Some(Some(ms)) => json!({"enabled": false, "duration": ms}),
    };
    let old = |p: Option<Option<i64>>| -> Result<Value, AghError> {
        if let Some(Some(_)) = p {
            return Err(AghError::TimedPauseUnsupported);
        }
        Ok(json!({"protection_enabled": p.is_none()}))
    };
    if legacy {
        api.post("dns_config", Some(old(pause)?)).await?;
        return Ok(());
    }
    match api.post("protection", Some(modern(pause))).await {
        Ok(_) => Ok(()),
        Err(AghError::Server(404 | 405, _)) => {
            api.post("dns_config", Some(old(pause)?)).await?;
            Ok(())
        }
        Err(e) => Err(e),
    }
}

/// On the active server, or on every writable server; returns the ones that failed.
pub async fn set_protection(active: Server, pause: Option<Option<i64>>, all: bool) -> Vec<(Server, AghError)> {
    let targets: Vec<Server> = if all { crate::data::servers::all().into_iter().filter(|s| !s.read_only).collect() } else { vec![active] };
    let mut failed = vec![];
    for s in targets {
        if let Err(e) = send_protection(&AghClient::ui(&s), pause).await {
            failed.push((s, e));
        }
    }
    failed
}

// ---------- Query log ----------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct QuerySearch {
    pub text: String,
    pub client: String,
    pub filter: Option<QueryFilter>,
}

impl QuerySearch {
    pub fn filter(&self) -> QueryFilter {
        self.filter.unwrap_or(QueryFilter::All)
    }
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.client.trim().is_empty() && self.filter() == QueryFilter::All
    }
}

pub const PAGE: usize = 50;

pub async fn fetch_queries(api: AghClient, search: QuerySearch, older_than: Option<String>) -> Result<QueryLogPage, AghError> {
    let mut q: Vec<(&str, String)> = vec![("limit", PAGE.to_string())];
    if let Some(o) = older_than.filter(|o| !o.trim().is_empty()) {
        q.push(("older_than", o));
    }
    let term = if !search.client.trim().is_empty() { format!("\"{}\"", search.client.trim()) } else { search.text.trim().to_string() };
    if !term.is_empty() {
        q.push(("search", term));
    }
    let f = search.filter();
    if f != QueryFilter::All {
        if api.version().querylog_reason() {
            for r in f.reasons() {
                q.push(("reason", r.to_string()));
            }
        } else if let Some(s) = f.response_status() {
            q.push(("response_status", s.to_string()));
        }
    }
    let mut page: QueryLogPage = api.get("querylog", &q).await?;
    let text = search.text.trim().to_lowercase();
    if !search.client.trim().is_empty() && !text.is_empty() {
        page.data.retain(|i| i.domain().to_lowercase().contains(&text) || i.ascii_domain().contains(&text));
    }
    Ok(page)
}

/// List names by ID, for "blocked by …" (0 is the custom rules).
pub async fn list_names(api: AghClient) -> std::collections::HashMap<i64, String> {
    match api.get::<FilteringStatus>("filtering/status", &[]).await {
        Ok(f) => f.filters.iter().chain(f.whitelist_filters.iter()).map(|l| (l.id, if l.name.trim().is_empty() { l.url.clone() } else { l.name.clone() })).collect(),
        Err(_) => Default::default(),
    }
}

pub async fn check_host(api: AghClient, host: String, client: String, qtype: String) -> Result<CheckHostResult, AghError> {
    let mut q = vec![("name", host.trim().trim_end_matches('.').to_string())];
    if api.version().check_host_client() {
        if !client.trim().is_empty() {
            q.push(("client", client.trim().to_string()));
        }
        if !qtype.trim().is_empty() {
            q.push(("qtype", qtype));
        }
    }
    api.get("filtering/check_host", &q).await
}

// ---------- Clients ----------

#[derive(Clone, Debug, Default)]
pub struct ClientsData {
    pub persistent: Vec<PersistentClient>,
    pub runtime: Vec<RuntimeClient>,
    pub supported_tags: Vec<String>,
    pub access: AccessList,
}

fn read_client(raw: Map<String, Value>) -> Option<PersistentClient> {
    let fields = decode::<ClientFields>(Value::Object(raw.clone())).unwrap_or_else(|_| ClientFields {
        name: raw.get("name").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
        ids: raw.get("ids").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
        ..Default::default()
    });
    (!fields.name.trim().is_empty()).then_some(PersistentClient { fields, raw })
}

pub async fn load_clients(api: AghClient) -> Result<ClientsData, AghError> {
    let c: ClientsResponse = api.get("clients", &[]).await?;
    let access: AccessList = api.get("access/list", &[]).await?;
    let mut persistent: Vec<PersistentClient> = c.clients.into_iter().filter_map(read_client).collect();
    persistent.sort_by_key(|p| p.fields.name.to_lowercase());
    let mut runtime = c.auto_clients;
    runtime.sort_by_key(|r| if r.name.trim().is_empty() { r.ip.to_lowercase() } else { r.name.to_lowercase() });
    Ok(ClientsData { persistent, runtime, supported_tags: c.supported_tags, access })
}

/// What AdGuard Home knows about these IDs: blocked and why, whois.
pub async fn find_clients(api: AghClient, ids: Vec<String>) -> std::collections::HashMap<String, ClientFind> {
    let wanted: Vec<String> = ids.into_iter().filter(|i| !i.trim().is_empty()).take(10).collect();
    if wanted.is_empty() {
        return Default::default();
    }
    let v = if api.version().clients_search() {
        let body = json!({"clients": wanted.iter().map(|id| json!({"id": id})).collect::<Vec<_>>()});
        api.post_read("clients/search", Some(body)).await
    } else {
        let q: Vec<(String, String)> = wanted.iter().enumerate().map(|(i, id)| (format!("ip{i}"), id.clone())).collect();
        let qr: Vec<(&str, String)> = q.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        api.get_value("clients/find", &qr).await
    };
    let Ok(v) = v else { return Default::default() };
    let list: Vec<std::collections::HashMap<String, ClientFind>> = decode(v).unwrap_or_default();
    list.into_iter().flatten().collect()
}

#[derive(Clone, Debug, Default)]
pub struct RecentSample {
    pub total: usize,
    pub blocked: usize,
    pub top_domains: Vec<(String, usize)>,
    pub top_blocked: Vec<(String, usize)>,
}

/// The client's newest 500 queries, summarised. Only kept in memory.
pub async fn recent(api: AghClient, id: String) -> Result<RecentSample, AghError> {
    let page: QueryLogPage = api.get("querylog", &[("limit", "500".into()), ("search", format!("\"{id}\""))]).await?;
    let top = |items: &[&QueryLogItem]| {
        let mut m: std::collections::HashMap<String, usize> = Default::default();
        for i in items {
            *m.entry(i.domain()).or_default() += 1;
        }
        let mut v: Vec<(String, usize)> = m.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        v.truncate(8);
        v
    };
    let all: Vec<&QueryLogItem> = page.data.iter().collect();
    let blocked: Vec<&QueryLogItem> = page.data.iter().filter(|i| i.kind().is_blocked()).collect();
    Ok(RecentSample { total: all.len(), blocked: blocked.len(), top_domains: top(&all), top_blocked: top(&blocked) })
}

pub async fn add_client(api: AghClient, fields: ClientFields) -> Result<(), AghError> {
    api.post("clients/add", Some(serde_json::to_value(&fields).unwrap_or_default())).await.map(|_| ())
}

/// Changes a persistent client: only the keys AdCtrl models are replaced in the server's own JSON.
pub async fn update_client(api: AghClient, client: PersistentClient, updated: ClientFields) -> Result<(), AghError> {
    let mut data = client.raw.clone();
    for k in ["disallowed", "disallowed_rule", "whois_info"] {
        data.remove(k);
    }
    if let Value::Object(patch) = serde_json::to_value(&updated).unwrap_or_default() {
        for (k, v) in patch {
            data.insert(k, v);
        }
    }
    api.post("clients/update", Some(json!({"name": client.fields.name, "data": Value::Object(data)}))).await.map(|_| ())
}

pub async fn delete_client(api: AghClient, name: String) -> Result<(), AghError> {
    api.post("clients/delete", Some(json!({"name": name}))).await.map(|_| ())
}

/// Blocks or unblocks [ids] for all DNS through the access list (allowlist mode: the allowed list).
pub async fn set_client_blocked(api: AghClient, ids: Vec<String>, block: bool) -> Result<(), AghError> {
    let usable = rules::blockable(&ids);
    if usable.is_empty() {
        return Ok(());
    }
    let mut a: AccessList = api.get("access/list", &[]).await?;
    if a.allowlist_mode() {
        if block {
            a.allowed_clients.retain(|x| !usable.contains(x));
        } else {
            for u in &usable {
                if !a.allowed_clients.contains(u) {
                    a.allowed_clients.push(u.clone());
                }
            }
        }
    } else if block {
        for u in &usable {
            if !a.disallowed_clients.contains(u) {
                a.disallowed_clients.push(u.clone());
            }
        }
    } else {
        a.disallowed_clients.retain(|x| !usable.contains(x));
    }
    api.post("access/set", Some(serde_json::to_value(&a).unwrap_or_default())).await.map(|_| ())
}

// ---------- DNS settings ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UpstreamMode {
    LoadBalance,
    Parallel,
    Fastest,
}

impl UpstreamMode {
    pub const ALL: [UpstreamMode; 3] = [UpstreamMode::LoadBalance, UpstreamMode::Parallel, UpstreamMode::Fastest];
    pub fn api(self) -> &'static str {
        match self {
            UpstreamMode::LoadBalance => "load_balance",
            UpstreamMode::Parallel => "parallel",
            UpstreamMode::Fastest => "fastest_addr",
        }
    }
    pub fn from(s: &str) -> Self {
        Self::ALL.into_iter().find(|m| m.api() == s).unwrap_or(UpstreamMode::LoadBalance)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DnsEdit {
    pub upstreams: Vec<String>,
    pub bootstrap: Vec<String>,
    pub fallback: Vec<String>,
    pub private_rdns: Vec<String>,
    pub use_private_rdns: bool,
    pub mode: UpstreamMode,
    pub cache_enabled: bool,
    pub cache_size: i64,
    pub ttl_min: i64,
    pub ttl_max: i64,
    pub optimistic: bool,
}

pub async fn apply_dns(api: AghClient, e: DnsEdit) -> Result<(), AghError> {
    let v = api.version();
    let mut b = Map::new();
    if !e.upstreams.is_empty() {
        b.insert("upstream_dns".into(), json!(e.upstreams));
    }
    b.insert("bootstrap_dns".into(), json!(e.bootstrap));
    b.insert("fallback_dns".into(), json!(e.fallback));
    b.insert("local_ptr_upstreams".into(), json!(e.private_rdns));
    b.insert("use_private_ptr_resolvers".into(), json!(e.use_private_rdns));
    let mode = if e.mode == UpstreamMode::LoadBalance && !v.load_balance_mode() { "" } else { e.mode.api() };
    b.insert("upstream_mode".into(), json!(mode));
    if v.cache_toggle() {
        b.insert("cache_enabled".into(), json!(e.cache_enabled));
        b.insert("cache_size".into(), json!(e.cache_size));
    } else {
        b.insert("cache_size".into(), json!(if e.cache_enabled { e.cache_size } else { 0 }));
    }
    b.insert("cache_ttl_min".into(), json!(e.ttl_min));
    b.insert("cache_ttl_max".into(), json!(e.ttl_max));
    b.insert("cache_optimistic".into(), json!(e.optimistic));
    api.post("dns_config", Some(Value::Object(b))).await.map(|_| ())
}

/// test_upstream_dns with the settings as typed. Only tests, so it works in read-only mode too.
pub async fn test_dns(api: AghClient, e: DnsEdit) -> Result<Vec<UpstreamTest>, AghError> {
    use crate::logic::syntax::upstream_entries as ent;
    let mut b = json!({
        "upstream_dns": ent(&e.upstreams),
        "bootstrap_dns": ent(&e.bootstrap),
        "fallback_dns": ent(&e.fallback),
    });
    if e.use_private_rdns {
        b["private_upstream"] = json!(ent(&e.private_rdns));
    }
    let r = api.post_read("test_upstream_dns", Some(b)).await?;
    Ok(match r {
        Value::Object(m) => m
            .into_iter()
            .map(|(k, v)| {
                let t = v.as_str().unwrap_or_default().to_string();
                UpstreamTest { server: k, ok: t.eq_ignore_ascii_case("OK"), message: t.chars().take(300).collect() }
            })
            .collect(),
        _ => vec![],
    })
}

/// Changes one retention config, keeping everything else (the ignored domains) as it is.
pub async fn set_retention(api: AghClient, which: &'static str, enabled: bool, interval: i64, anonymize: Option<bool>) -> Result<(), AghError> {
    let mut m = match api.get_value(&format!("{which}/config"), &[]).await? {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    m.insert("enabled".into(), json!(enabled));
    m.insert("interval".into(), json!(interval));
    if let Some(a) = anonymize {
        m.insert("anonymize_client_ip".into(), json!(a));
    }
    if !m.get("ignored").map(|v| v.is_array()).unwrap_or(false) {
        m.insert("ignored".into(), json!([]));
    }
    api.put(&format!("{which}/config/update"), Some(Value::Object(m))).await.map(|_| ())
}

/// Deletes the client pauses that have ended (one read; one write only when needed). Returns the next end.
pub async fn end_client_pauses(api: &AghClient) -> Result<Option<i64>, AghError> {
    let rules_now = api.get::<FilteringStatus>("filtering/status", &[]).await?.user_rules;
    let cleaned = rules::pause_remove_expired(&rules_now, now_ms());
    if cleaned != rules_now {
        api.post("filtering/set_rules", Some(rules::set_rules_body(&cleaned))).await?;
    }
    Ok(rules::next_pause_end(&cleaned))
}
