// SPDX-License-Identifier: GPL-3.0-only
//! The API calls behind each screen (the repositories of the Android app): Overview, protection,
//! the query log, clients and the DNS settings.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::api::careful::{self, as_object, texts};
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
    let c: ClientsResponse = api.get_all_of("clients", &["clients"]).await?;
    let access: AccessList = api.get_all_of("access/list", &ACCESS).await?;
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

/// Changes a persistent client: what `updated` has other than the client as shown goes into the server's own
/// JSON for it, read again just before, so every other setting stays exactly as it is there.
pub async fn update_client(api: AghClient, client: PersistentClient, updated: ClientFields) -> Result<(), AghError> {
    api.before_change().await?;
    let now = api.get_all_of::<ClientsResponse>("clients", &["clients"]).await?.clients;
    let name = client.fields.name.clone();
    let data = client_now(now, &client.fields, &updated)?;
    api.post("clients/update", Some(json!({"name": name, "data": Value::Object(data)}))).await.map(|_| ())
}

fn client_now(now: Vec<Map<String, Value>>, was: &ClientFields, new: &ClientFields) -> Result<Map<String, Value>, AghError> {
    let mut m = now.into_iter().find(|m| m.get("name").and_then(|n| n.as_str()) == Some(was.name.as_str())).ok_or(AghError::Gone)?;
    m.retain(|k, _| !["disallowed", "disallowed_rule", "whois_info"].contains(&k.as_str()));
    Ok(careful::objects(&as_object(was), &as_object(new), &m))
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
    api.before_change().await?;
    let mut now = api.get_whole("access/list", &ACCESS).await?;
    let (key, list) = access_change(&decode(Value::Object(now.clone()))?, &usable, block)?;
    now.insert(key.into(), json!(list));
    api.post("access/set", Some(Value::Object(now))).await.map(|_| ())
}

/// The three lists of access/set: AdGuard Home replaces all of them.
const ACCESS: [&str; 3] = ["allowed_clients", "disallowed_clients", "blocked_hosts"];

/// The list of access/set to replace, and what it becomes.
fn access_change(a: &AccessList, ids: &[String], block: bool) -> Result<(&'static str, Vec<String>), AghError> {
    let without = |l: &[String]| l.iter().filter(|x| !ids.contains(x)).cloned().collect::<Vec<_>>();
    let with = |l: &[String]| l.iter().cloned().chain(ids.iter().filter(|x| !l.contains(x)).cloned()).collect::<Vec<_>>();
    if !a.allowlist_mode() {
        return Ok(("disallowed_clients", if block { with(&a.disallowed_clients) } else { without(&a.disallowed_clients) }));
    }
    match if block { without(&a.allowed_clients) } else { with(&a.allowed_clients) } {
        l if l.is_empty() => Err(AghError::LastAllowed),
        l => Ok(("allowed_clients", l)),
    }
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

/// The lists that aren't as `was` any more, by their name in dns_info and dns_config: what they were and what they are to be.
fn dns_lists(e: &DnsEdit, was: &DnsEdit) -> Vec<(&'static str, Vec<String>, Vec<String>)> {
    [("upstream_dns", &was.upstreams, &e.upstreams), ("bootstrap_dns", &was.bootstrap, &e.bootstrap), ("fallback_dns", &was.fallback, &e.fallback), ("local_ptr_upstreams", &was.private_rdns, &e.private_rdns)]
        .into_iter()
        // An empty list of upstreams is only possible when the server reads them from a file: leave it as it is.
        .filter(|(k, _, new)| *k != "upstream_dns" || !new.is_empty())
        .map(|(k, was, new)| (k, clean(was), new.clone()))
        .filter(|(_, was, new)| was != new)
        .collect()
}

fn clean(lines: &[String]) -> Vec<String> {
    crate::logic::syntax::upstream_lines(&lines.join("\n"))
}

/// The dns_config fields that `e` has other than `was`, with the lists made from those in `now`, the server's dns_info.
fn dns_changes(e: &DnsEdit, was: &DnsEdit, now: &Map<String, Value>, v: &AghVersion) -> Result<Map<String, Value>, AghError> {
    let mut b = Map::new();
    for (k, old, new) in dns_lists(e, was) {
        b.insert(k.into(), json!(careful::list(&old, &new, &clean(&texts(now, k)?))));
    }
    let mut put = |k: &str, differs: bool, v: Value| {
        if differs {
            b.insert(k.into(), v);
        }
    };
    put("use_private_ptr_resolvers", e.use_private_rdns != was.use_private_rdns, json!(e.use_private_rdns));
    put("upstream_mode", e.mode != was.mode, json!(if e.mode == UpstreamMode::LoadBalance && !v.load_balance_mode() { "" } else { e.mode.api() }));
    if v.cache_toggle() {
        put("cache_enabled", e.cache_enabled != was.cache_enabled, json!(e.cache_enabled));
        put("cache_size", e.cache_size != was.cache_size, json!(e.cache_size));
    } else {
        // Before 0.107.64 a size of 0 is what turns the cache off.
        put("cache_size", (e.cache_enabled, e.cache_size) != (was.cache_enabled, was.cache_size), json!(if e.cache_enabled { e.cache_size } else { 0 }));
    }
    put("cache_ttl_min", e.ttl_min != was.ttl_min, json!(e.ttl_min));
    put("cache_ttl_max", e.ttl_max != was.ttl_max, json!(e.ttl_max));
    put("cache_optimistic", e.optimistic != was.optimistic, json!(e.optimistic));
    Ok(b)
}

/// Sends only what differs from `was`, the settings the page was filled with; everything else stays as it is.
pub async fn apply_dns(api: AghClient, e: DnsEdit, was: DnsEdit) -> Result<(), AghError> {
    api.before_change().await?;
    let lists: Vec<&str> = dns_lists(&e, &was).iter().map(|l| l.0).collect();
    // A list goes as a whole: the change is made to the one the server has now.
    let now = if lists.is_empty() { Map::new() } else { api.get_whole("dns_info", &lists).await? };
    let body = dns_changes(&e, &was, &now, &api.version())?;
    if body.is_empty() { Ok(()) } else { api.post("dns_config", Some(Value::Object(body))).await.map(|_| ()) }
}

/// Sends `changes` of the page "DNS server"; the list of addresses that are never limited goes as a whole, so
/// the change from `was` is made to the one the server has now.
pub async fn apply_dns_server(api: AghClient, mut changes: Map<String, Value>, was: Vec<String>) -> Result<(), AghError> {
    const K: &str = "ratelimit_whitelist";
    api.before_change().await?;
    if changes.contains_key(K) {
        let now = texts(&api.get_whole("dns_info", &[K]).await?, K)?;
        let new = texts(&changes, K)?;
        changes.insert(K.into(), json!(careful::list(&was, &new, &now)));
    }
    api.post("dns_config", Some(Value::Object(changes))).await.map(|_| ())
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

/// Changes one of the two retention configs, only what is given: the ignored domains and the rest stay exactly as they are.
pub async fn set_retention(api: AghClient, which: &'static str, enabled: Option<bool>, interval: Option<i64>, anonymize: Option<bool>) -> Result<(), AghError> {
    api.before_change().await?;
    let keys: &[&str] = if which == "querylog" { &["enabled", "interval", "ignored", "anonymize_client_ip"] } else { &["enabled", "interval", "ignored"] };
    let now = api.get_whole(&format!("{which}/config"), keys).await?;
    api.put(&format!("{which}/config/update"), Some(Value::Object(retention(now, enabled, interval, anonymize)?))).await.map(|_| ())
}

/// AdGuard Home doesn't take null for "no ignored domains".
fn retention(mut now: Map<String, Value>, enabled: Option<bool>, interval: Option<i64>, anonymize: Option<bool>) -> Result<Map<String, Value>, AghError> {
    let ignored = texts(&now, "ignored")?;
    now.insert("ignored".into(), json!(ignored));
    for (k, v) in [("enabled", enabled.map(Value::from)), ("interval", interval.map(Value::from)), ("anonymize_client_ip", anonymize.map(Value::from))] {
        if let Some(v) = v {
            now.insert(k.into(), v);
        }
    }
    Ok(now)
}

// ---------- Filters ----------

/// Filtering on or off, or the update interval. AdGuard Home takes both together: the other one goes as the server has it.
pub async fn set_filtering(api: AghClient, enabled: Option<bool>, interval: Option<i64>) -> Result<(), AghError> {
    api.before_change().await?;
    let now: FilteringStatus = api.get_all_of("filtering/status", &["enabled", "interval"]).await?;
    api.post("filtering/config", Some(json!({"enabled": enabled.unwrap_or(now.enabled), "interval": interval.unwrap_or(now.interval)}))).await.map(|_| ())
}

/// Changes a list's name, address or on/off (`url` is its current address); what isn't given stays as the server has it.
pub async fn set_list(api: AghClient, url: String, allow: bool, enabled: Option<bool>, name: Option<String>, new_url: Option<String>) -> Result<(), AghError> {
    api.before_change().await?;
    let f: FilteringStatus = api.get_all_of("filtering/status", &["filters", "whitelist_filters"]).await?;
    let now = if allow { f.whitelist_filters } else { f.filters }.into_iter().find(|l| l.url == url).ok_or(AghError::Gone)?;
    let data = json!({"enabled": enabled.unwrap_or(now.enabled), "name": name.unwrap_or(now.name), "url": new_url.unwrap_or(now.url)});
    api.post("filtering/set_url", Some(json!({"url": url, "whitelist": allow, "data": data}))).await.map(|_| ())
}

/// Replaces the custom rules (AdGuard Home always takes the whole list), unless they aren't `from` any more,
/// the ones the edit began with: a rule added on the Queries page or in a browser would be gone.
pub async fn save_rules(api: AghClient, from: Vec<String>, new: Vec<String>) -> Result<(), AghError> {
    api.before_change().await?;
    if api.user_rules().await? != from {
        return Err(AghError::RulesChanged);
    }
    api.post("filtering/set_rules", Some(rules::set_rules_body(&new))).await.map(|_| ())
}

/// Blocks or allows one service; the others stay as the server has them.
pub async fn set_service(api: AghClient, id: String, blocked: bool) -> Result<(), AghError> {
    api.before_change().await?;
    let mut now = api.get_whole("blocked_services/get", &["ids"]).await?;
    let mut ids = texts(&now, "ids")?;
    ids.retain(|x| *x != id);
    if blocked {
        ids.push(id);
    }
    now.insert("ids".into(), json!(ids));
    api.put("blocked_services/update", Some(Value::Object(now))).await.map(|_| ())
}

/// Changes the days and the time zone that differ from `was`, the schedule shown.
pub async fn set_schedule(api: AghClient, was: PauseSchedule, new: PauseSchedule) -> Result<(), AghError> {
    api.before_change().await?;
    let mut now = api.get_whole("blocked_services/get", &["ids"]).await?;
    texts(&now, "ids")?;
    let there = match now.get("schedule") {
        Some(Value::Object(m)) => m.clone(),
        None | Some(Value::Null) => as_object(&PauseSchedule::default()),
        _ => return Err(AghError::Incomplete),
    };
    now.insert("schedule".into(), Value::Object(careful::objects(&as_object(&was), &as_object(&new), &there)));
    api.put("blocked_services/update", Some(Value::Object(now))).await.map(|_| ())
}

/// Changes what differs from `was`, the settings shown.
pub async fn set_safe_search(api: AghClient, was: SafeSearch, new: SafeSearch) -> Result<(), AghError> {
    api.before_change().await?;
    let now = api.get_whole("safesearch/status", &["enabled"]).await?;
    api.put("safesearch/settings", Some(Value::Object(careful::objects(&as_object(&was), &as_object(&new), &now)))).await.map(|_| ())
}

/// Deletes the client pauses that have ended (one read; one write only when needed). Returns the next end.
pub async fn end_client_pauses(api: &AghClient) -> Result<Option<i64>, AghError> {
    let rules_now = api.user_rules().await?;
    let cleaned = rules::pause_remove_expired(&rules_now, now_ms());
    if cleaned != rules_now {
        api.post("filtering/set_rules", Some(rules::set_rules_body(&cleaned))).await?;
    }
    Ok(rules::next_pause_end(&cleaned))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn o(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }
    fn l(x: &[&str]) -> Vec<String> {
        x.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_last_allowed_client_stays() {
        let only = AccessList { allowed_clients: l(&["10.0.0.5"]), blocked_hosts: l(&["version.bind"]), ..Default::default() };
        let two = AccessList { allowed_clients: l(&["10.0.0.5", "10.0.0.6"]), ..Default::default() };
        let open = AccessList { disallowed_clients: l(&["10.0.0.5"]), ..Default::default() };
        assert_eq!(access_change(&only, &l(&["10.0.0.5"]), true), Err(AghError::LastAllowed));
        assert_eq!(access_change(&two, &l(&["10.0.0.5"]), true), Ok(("allowed_clients", l(&["10.0.0.6"]))));
        assert_eq!(access_change(&only, &l(&["10.0.0.7"]), false), Ok(("allowed_clients", l(&["10.0.0.5", "10.0.0.7"]))));
        assert_eq!(access_change(&open, &l(&["10.0.0.5"]), false), Ok(("disallowed_clients", vec![])));
        assert_eq!(access_change(&open, &l(&["10.0.0.5", "10.0.0.6"]), true), Ok(("disallowed_clients", l(&["10.0.0.5", "10.0.0.6"]))));
    }

    #[test]
    fn a_client_keeps_what_was_changed_elsewhere() {
        let was = ClientFields { name: "TV".into(), ids: l(&["10.0.0.5"]), ..Default::default() };
        let new = ClientFields { filtering_enabled: true, ..was.clone() };
        let there = o(json!({"name": "TV", "ids": ["10.0.0.5", "10.0.0.6"], "use_global_settings": true, "filtering_enabled": false, "upstreams_cache_size": 4096, "disallowed": false, "tags": ["device_tv"]}));
        let want = json!({"name": "TV", "ids": ["10.0.0.5", "10.0.0.6"], "use_global_settings": true, "filtering_enabled": true, "upstreams_cache_size": 4096, "tags": ["device_tv"]});
        assert_eq!(client_now(vec![there.clone()], &was, &new), Ok(o(want)));
        assert_eq!(client_now(vec![there], &ClientFields { name: "Phone".into(), ..was.clone() }, &new), Err(AghError::Gone));
    }

    #[test]
    fn dns_sends_only_what_changed() {
        let v = AghVersion::parse("v0.107.79");
        let was = DnsEdit { upstreams: l(&["9.9.9.9", "", "# mine"]), bootstrap: l(&["9.9.9.10"]), fallback: vec![], private_rdns: vec![], use_private_rdns: false, mode: UpstreamMode::LoadBalance, cache_enabled: true, cache_size: 4194304, ttl_min: 0, ttl_max: 0, optimistic: false };
        let page = DnsEdit { upstreams: l(&["9.9.9.9", "# mine"]), ..was.clone() };
        let sent = |e: &DnsEdit, now: Value| dns_changes(e, &was, &o(now), &v).map(Value::Object);
        assert_eq!(sent(&page, json!({})), Ok(json!({})));
        assert_eq!(sent(&DnsEdit { cache_size: 100, ..page.clone() }, json!({})), Ok(json!({"cache_size": 100})));
        let edit = DnsEdit { upstreams: l(&["9.9.9.9", "# mine", "1.1.1.1"]), ..was.clone() };
        assert_eq!(sent(&edit, json!({"upstream_dns": ["9.9.9.9", "8.8.8.8"]})), Ok(json!({"upstream_dns": ["9.9.9.9", "8.8.8.8", "1.1.1.1"]})));
        assert_eq!(sent(&DnsEdit { fallback: l(&["1.1.1.1"]), ..page.clone() }, json!({"fallback_dns": null})), Ok(json!({"fallback_dns": ["1.1.1.1"]})));
        assert_eq!(sent(&edit, json!({})), Err(AghError::Incomplete));
        // Before 0.107.64 the size also switches the cache.
        assert_eq!(dns_changes(&DnsEdit { cache_enabled: false, ..page.clone() }, &was, &Map::new(), &AghVersion::parse("v0.107.60")), Ok(o(json!({"cache_size": 0}))));
    }

    #[test]
    fn retention_keeps_the_rest() {
        let now = json!({"enabled": true, "interval": 86400000, "anonymize_client_ip": true, "ignored": ["a.example"], "ignored_enabled": true});
        assert_eq!(retention(o(now), Some(false), None, None), Ok(o(json!({"enabled": false, "interval": 86400000, "anonymize_client_ip": true, "ignored": ["a.example"], "ignored_enabled": true}))));
        assert_eq!(retention(o(json!({"enabled": true, "interval": 1, "ignored": null})), None, Some(5), None), Ok(o(json!({"enabled": true, "interval": 5, "ignored": []}))));
        for odd in [json!({"enabled": true}), json!({"ignored": "x"}), json!({"ignored": {}})] {
            assert_eq!(retention(o(odd), Some(true), None, None), Err(AghError::Incomplete));
        }
    }
}
