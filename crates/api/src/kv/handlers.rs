use std::collections::HashSet;

use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::Value;
use store::work::{Put, Task};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{KeysQuery, KeysSet, KvEntry, KvEntryPage, KvKeyPage, KvOverview, KvValue, SetKeys, ValueQuery};
use super::now_ms;
use crate::auth::scope::Scope;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult, ErrorBody};
use crate::state::AppState;
use crate::work::{change, Change};

/// Most keys set at once, and most bytes of them with their values.
const MAX_ENTRIES: usize = 1000;
const MAX_BYTES: usize = 8 << 20;
/// The same as JSON, where quotes and base64 take more room.
const MAX_BODY: usize = 20 << 20;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(kv_entries, kv_set))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .routes(routes!(kv_overview))
        .routes(routes!(kv_keys))
        .routes(routes!(kv_value, kv_delete))
}

/// An app's key-value stores, and its writes this month against its limit.
#[utoipa::path(get, path = "/apps/{name}/kv", tag = "kv", security(("token" = [])),
    params(("name" = String, Path)),
    responses((status = 200, description = "OK", body = KvOverview), (status = 404, description = "Not found", body = ErrorBody)))]
async fn kv_overview(me: AuthUser, State(s): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<KvOverview>> {
    me.require(Scope::AppsRead)?;
    let name = s.apps.access(&me, &name).await?.0.name;
    Ok(Json(s.kv.overview(&name, s.live.kv_write_limit(), s.live.kv_writes(&name), s.live.sockets(&name)).await?))
}

/// A page of a store's keys, in order.
#[utoipa::path(get, path = "/apps/{name}/kv/{binding}/keys", tag = "kv", security(("token" = [])),
    params(("name" = String, Path), ("binding" = String, Path), KeysQuery),
    responses((status = 200, description = "OK", body = KvKeyPage), (status = 404, description = "Not found", body = ErrorBody)))]
async fn kv_keys(
    me: AuthUser,
    State(s): State<AppState>,
    Path((name, binding)): Path<(String, String)>,
    Query(q): Query<KeysQuery>,
) -> ApiResult<Json<KvKeyPage>> {
    me.require(Scope::DataRead)?;
    let name = s.apps.access(&me, &name).await?.0.name;
    Ok(Json(s.kv.keys(&name, &binding, q).await?))
}

/// One value, to show: its start, if it is long.
#[utoipa::path(get, path = "/apps/{name}/kv/{binding}/value", tag = "kv", security(("token" = [])),
    params(("name" = String, Path), ("binding" = String, Path), ValueQuery),
    responses((status = 200, description = "OK", body = KvValue), (status = 404, description = "No such key", body = ErrorBody)))]
async fn kv_value(
    me: AuthUser,
    State(s): State<AppState>,
    Path((name, binding)): Path<(String, String)>,
    Query(q): Query<ValueQuery>,
) -> ApiResult<Json<KvValue>> {
    me.require(Scope::DataRead)?;
    let name = s.apps.access(&me, &name).await?.0.name;
    Ok(Json(s.kv.value(&name, &binding, &q.key).await?))
}

/// A page of a store's keys with their whole values, in order: for an
/// export, or one key (its name as `prefix`, `limit` 1).
#[utoipa::path(get, path = "/apps/{name}/kv/{binding}/entries", tag = "kv", security(("token" = [])),
    params(("name" = String, Path), ("binding" = String, Path), KeysQuery),
    responses((status = 200, description = "OK", body = KvEntryPage), (status = 404, description = "Not found", body = ErrorBody)))]
async fn kv_entries(
    me: AuthUser,
    State(s): State<AppState>,
    Path((name, binding)): Path<(String, String)>,
    Query(q): Query<KeysQuery>,
) -> ApiResult<Json<KvEntryPage>> {
    me.require(Scope::DataRead)?;
    let name = s.apps.access(&me, &name).await?.0.name;
    Ok(Json(s.kv.entries(&name, &binding, q).await?))
}

/// Set keys of a store. A node writes them, so one must be online; they
/// count as the app's own writes. Not all or nothing: after an error, some
/// may be written.
#[utoipa::path(put, path = "/apps/{name}/kv/{binding}/entries", tag = "kv", security(("token" = [])),
    params(("name" = String, Path), ("binding" = String, Path)), request_body = SetKeys,
    responses((status = 200, description = "OK", body = KeysSet), (status = 400, description = "A bad key or value", body = ErrorBody),
        (status = 404, description = "Not found", body = ErrorBody), (status = 409, description = "The app stores as much as it can", body = ErrorBody),
        (status = 413, description = "Too many at once, or a value over 1 MB", body = ErrorBody),
        (status = 429, description = "The month's writes are used up", body = ErrorBody),
        (status = 503, description = "No node can do it now", body = ErrorBody)))]
async fn kv_set(
    me: AuthUser,
    State(s): State<AppState>,
    Path((name, binding)): Path<(String, String)>,
    Json(req): Json<SetKeys>,
) -> ApiResult<Json<KeysSet>> {
    me.require(Scope::DataWrite)?;
    let (app, team) = s.apps.access(&me, &name).await?;
    let owner = s.kv.owner(&app.name, &binding).await?;
    let (entries, expired) = puts(req.entries, now_ms())?;
    let mut written = 0;
    if !entries.is_empty() {
        let what = Change { action: "data.kv.set", on: binding.clone() };
        let count = |v: &Value| v["written"].as_u64().unwrap_or(0);
        let detail = |v: &Value| format!("{} key{} set", count(v), if count(v) == 1 { "" } else { "s" });
        written = count(&change(&s, &me, (&app, &team), owner.as_deref(), what, Task::KvPut { binding, entries }, detail).await?);
    }
    Ok(Json(KeysSet { written, expired }))
}

/// Delete a key of a store (also OK if there is none). Counts as a write.
#[utoipa::path(delete, path = "/apps/{name}/kv/{binding}/value", tag = "kv", security(("token" = [])),
    params(("name" = String, Path), ("binding" = String, Path), ValueQuery),
    responses((status = 204, description = "Done, no content"), (status = 404, description = "Not found", body = ErrorBody),
        (status = 429, description = "The month's writes are used up", body = ErrorBody),
        (status = 503, description = "No node can do it now", body = ErrorBody)))]
async fn kv_delete(
    me: AuthUser,
    State(s): State<AppState>,
    Path((name, binding)): Path<(String, String)>,
    Query(q): Query<ValueQuery>,
) -> ApiResult<StatusCode> {
    me.require(Scope::DataWrite)?;
    let (app, team) = s.apps.access(&me, &name).await?;
    let owner = s.kv.owner(&app.name, &binding).await?;
    let what = Change { action: "data.kv.delete", on: binding.clone() };
    let task = Task::KvDelete { binding, key: q.key };
    change(&s, &me, (&app, &team), owner.as_deref(), what, task, |_| "1 key deleted".into()).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// What a node writes: each key once, without those that expired already
/// (and how many those are).
fn puts(entries: Vec<KvEntry>, now: u64) -> ApiResult<(Vec<Put>, u64)> {
    if entries.len() > MAX_ENTRIES {
        return Err(ApiError::TooLarge(format!("at most {MAX_ENTRIES} keys at a time, got {}", entries.len())));
    }
    let (mut puts, mut expired, mut size, mut seen) = (Vec::new(), 0, 0, HashSet::new());
    for e in entries.into_iter().rev() {
        let bad = |why: &str| ApiError::BadRequest(format!("key {:?}: {why}", e.key));
        let value = match (&e.value, &e.base64) {
            (Some(text), None) => text.clone().into_bytes(),
            (None, Some(b)) => STANDARD.decode(b).map_err(|_| bad("its base64 can't be read"))?,
            _ => return Err(bad("give its value, or its base64")),
        };
        let ttl = match (e.ttl, e.expires_at) {
            (Some(_), Some(_)) => return Err(bad("give ttl or expires_at, not both")),
            (Some(s), None) if s > 0.0 && s <= 100.0 * 365.0 * 86400.0 => Some(s),
            (Some(_), None) => return Err(bad("ttl is seconds above 0, up to 100 years")),
            (None, Some(at)) if at <= now => {
                expired += 1;
                continue;
            }
            (None, at) => at.map(|at| (at - now) as f64 / 1000.0),
        };
        size += e.key.len() + value.len();
        if size > MAX_BYTES {
            return Err(ApiError::TooLarge(format!("at most {} MB at a time", MAX_BYTES >> 20)));
        }
        if seen.insert(e.key.clone()) {
            puts.push(Put { key: e.key, value, ttl });
        }
    }
    puts.reverse();
    Ok((puts, expired))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str, value: &str) -> KvEntry {
        KvEntry { key: key.into(), value: Some(value.into()), base64: None, expires_at: None, ttl: None }
    }

    #[test]
    fn takes_what_an_export_has() {
        let old = KvEntry { expires_at: Some(500), ..entry("old", "x") };
        let soon = KvEntry { expires_at: Some(3500), ..entry("soon", "x") };
        let bytes = KvEntry { value: None, base64: Some("AP8=".into()), ..entry("bytes", "") };
        let (p, expired) = puts(vec![entry("a", "1"), old, soon, bytes, entry("a", "2")], 1000).unwrap();
        let p: Vec<_> = p.into_iter().map(|p| (p.key, p.value, p.ttl)).collect();
        assert_eq!(expired, 1);
        assert_eq!(p, [("soon".into(), b"x".to_vec(), Some(2.5)), ("bytes".into(), vec![0, 255], None), ("a".into(), b"2".to_vec(), None)]);

        let both = KvEntry { base64: Some("AA==".into()), ..entry("a", "1") };
        let neither = KvEntry { value: None, ..entry("a", "1") };
        for bad in [both, neither, KvEntry { ttl: Some(0.0), ..entry("a", "1") }, KvEntry { ttl: Some(f64::NAN), ..entry("a", "1") }] {
            assert!(matches!(puts(vec![bad], 1000), Err(ApiError::BadRequest(_))));
        }
        assert!(matches!(puts((0..=MAX_ENTRIES).map(|n| entry(&n.to_string(), "")).collect(), 0), Err(ApiError::TooLarge(_))));
    }
}
