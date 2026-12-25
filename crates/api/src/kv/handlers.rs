use axum::extract::{Path, Query, State};
use axum::Json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{KeysQuery, KvKeyPage, KvOverview, KvValue, ValueQuery};
use crate::auth::scope::Scope;
use crate::auth::AuthUser;
use crate::error::{ApiResult, ErrorBody};
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(kv_overview)).routes(routes!(kv_keys)).routes(routes!(kv_value))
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

/// One value, to read. Values are shown, never changed, from here.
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
