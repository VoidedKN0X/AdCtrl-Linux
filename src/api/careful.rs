// SPDX-License-Identifier: GPL-3.0-only
//! AdGuard Home takes some settings only as a whole: the custom rules, the access list, a client (Careful.kt).
//! So what is sent starts from what the server has at that moment, with only the user's change in it. A part
//! that is missing from the server's answer is unknown, never empty.

use serde::de::DeserializeOwned;
use serde_json::{json, Map, Value};

use super::client::decode;
use super::models::FilteringStatus;
use super::{AghClient, AghError};

type R<T> = Result<T, AghError>;

/// `answer` as an object that has all of `keys`.
fn whole(answer: Value, keys: &[&str]) -> R<Map<String, Value>> {
    match answer {
        Value::Object(m) if keys.iter().all(|k| m.contains_key(*k)) => Ok(m),
        _ => Err(AghError::Incomplete),
    }
}

impl AghClient {
    /// GET `path` as an object that has all of `keys`.
    pub async fn get_whole(&self, path: &str, keys: &[&str]) -> R<Map<String, Value>> {
        whole(self.get_value(path, &[]).await?, keys)
    }

    /// The same, read.
    pub async fn get_all_of<T: DeserializeOwned>(&self, path: &str, keys: &[&str]) -> R<T> {
        decode(Value::Object(self.get_whole(path, keys).await?))
    }

    /// The custom rules as they are on the server now, to change and send back.
    pub async fn user_rules(&self) -> R<Vec<String>> {
        Ok(self.get_all_of::<FilteringStatus>("filtering/status", &["user_rules"]).await?.user_rules)
    }
}

/// The list of texts under `key`; null is how AdGuard Home sometimes writes an empty one.
pub fn texts(m: &Map<String, Value>, key: &str) -> R<Vec<String>> {
    match m.get(key) {
        Some(Value::Null) => Ok(vec![]),
        Some(Value::Array(a)) => a.iter().map(|v| v.as_str().map(str::to_string).ok_or(AghError::Incomplete)).collect(),
        _ => Err(AghError::Incomplete),
    }
}

/// `now` with the change from `was` to `new`: what was added is added, what was taken away is taken away.
pub fn list<T: PartialEq + Clone>(was: &[T], new: &[T], now: &[T]) -> Vec<T> {
    if new == was {
        return now.to_vec();
    }
    if now == was {
        return new.to_vec();
    }
    let mut out: Vec<T> = now.iter().filter(|x| !was.contains(x) || new.contains(x)).cloned().collect();
    for x in new {
        if !was.contains(x) && !out.contains(x) {
            out.push(x.clone());
        }
    }
    out
}

/// The same for any value: an object key by key, everything else as a whole. None is a key that isn't there.
fn value(was: Option<&Value>, new: Option<&Value>, now: Option<&Value>) -> Option<Value> {
    if new == was {
        return now.cloned();
    }
    match (new, now) {
        (Some(Value::Object(n)), Some(Value::Object(o))) => Some(Value::Object(objects(was.and_then(|w| w.as_object()).unwrap_or(&Map::new()), n, o))),
        (Some(Value::Array(n)), Some(Value::Array(o))) if was.is_none_or(|w| w.is_array() || w.is_null()) => Some(json!(list(was.and_then(|w| w.as_array()).map_or(&[][..], |w| w), n, o))),
        _ => new.cloned(),
    }
}

/// `now` with every key that differs between `was` and `new`; keys this app doesn't know stay as they are.
pub fn objects(was: &Map<String, Value>, new: &Map<String, Value>, now: &Map<String, Value>) -> Map<String, Value> {
    let mut out = now.clone();
    for k in was.keys().chain(new.keys()) {
        if was.get(k) == new.get(k) {
            continue;
        }
        match value(was.get(k), new.get(k), now.get(k)) {
            Some(v) => out.insert(k.clone(), v),
            None => out.remove(k),
        };
    }
    out
}

/// `v` as the JSON object it is sent as.
pub fn as_object(v: &impl serde::Serialize) -> Map<String, Value> {
    match serde_json::to_value(v) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn o(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn what_is_missing_isnt_empty() {
        let rules = |v: Value| whole(v, &["user_rules"]).and_then(|m| decode::<FilteringStatus>(Value::Object(m))).map(|f| f.user_rules);
        for odd in [json!({}), json!([]), Value::Null, json!({"enabled": true, "filters": []})] {
            assert_eq!(rules(odd), Err(AghError::Incomplete));
        }
        assert_eq!(rules(json!({"user_rules": {"a": 1}})), Err(AghError::NotAdGuard));
        assert_eq!(rules(json!({"user_rules": ["||a.example^"]})).unwrap(), ["||a.example^"]);
        // An empty list, also in the way Go writes one, is a real answer.
        assert!(rules(json!({"user_rules": []})).unwrap().is_empty() && rules(json!({"user_rules": null})).unwrap().is_empty());
        assert_eq!(texts(&o(json!({"ids": ["a", 1]})), "ids"), Err(AghError::Incomplete));
        assert_eq!(texts(&o(json!({})), "ids"), Err(AghError::Incomplete));
        assert_eq!(texts(&o(json!({"ids": null})), "ids"), Ok(vec![]));
    }

    #[test]
    fn a_list_keeps_what_others_did() {
        assert_eq!(list(&["a", "x"], &["a", "new"], &["a", "x", "b"]), ["a", "b", "new"]);
        assert_eq!(list(&["a", "b"], &["b", "a"], &["a", "b"]), ["b", "a"]);
        assert_eq!(list(&["a"], &["a"], &["c"]), ["c"]);
        assert_eq!(list(&["a"], &["a", "b"], &["a", "b"]), ["a", "b"]);
    }

    #[test]
    fn an_object_keeps_what_adctrl_doesnt_know() {
        let was = o(json!({"name": "TV", "ids": ["10.0.0.5"], "filtering_enabled": false, "safe_search": {"enabled": false, "bing": true}}));
        let now = o(json!({"name": "TV", "ids": ["10.0.0.5", "10.0.0.6"], "filtering_enabled": false, "upstreams_cache_size": 4096, "tags": ["device_tv"], "safe_search": {"enabled": false, "bing": false, "new_engine": true}}));
        let new = o(json!({"name": "TV", "ids": ["10.0.0.7"], "filtering_enabled": true, "safe_search": {"enabled": true, "bing": true}}));
        let want = o(json!({"name": "TV", "ids": ["10.0.0.6", "10.0.0.7"], "filtering_enabled": true, "upstreams_cache_size": 4096, "tags": ["device_tv"], "safe_search": {"enabled": true, "bing": false, "new_engine": true}}));
        assert_eq!(objects(&was, &new, &now), want);
        assert_eq!(objects(&was, &was, &now), now);
        // A day without a pause is a key that isn't there.
        let day = json!({"start": 1, "end": 2});
        assert_eq!(objects(&o(json!({"time_zone": "Local", "mon": day})), &o(json!({"time_zone": "Local"})), &o(json!({"time_zone": "Local", "mon": day, "tue": day}))), o(json!({"time_zone": "Local", "tue": day})));
    }
}
