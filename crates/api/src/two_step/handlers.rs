use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{ConfirmTwoStep, RecoveryCodes, StartTwoStep, TwoStepDto, TwoStepProof, TwoStepRule, TwoStepSecret};
use crate::auth::{AuthUser, SignedIn};
use crate::error::{ApiResult, ErrorBody};
use crate::login::session::MaybeSession;
use crate::login::throttle::ClientIp;
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(get_two_step, start_two_step))
        .routes(routes!(confirm_two_step))
        .routes(routes!(turn_off_two_step))
        .routes(routes!(new_recovery_codes))
        .routes(routes!(get_two_step_rule, set_two_step_rule))
        .routes(routes!(reset_two_step))
}

/// Whether signing in to your account takes a code too.
#[utoipa::path(get, path = "/me/two-step", tag = "two-step", security(("token" = [])),
    responses((status = 200, description = "OK", body = TwoStepDto), (status = 403, description = "The token is narrower than signing in", body = ErrorBody)))]
async fn get_two_step(SignedIn(me): SignedIn, State(s): State<AppState>) -> ApiResult<Json<TwoStepDto>> {
    Ok(Json(s.login.two_step(&me).await?))
}

/// Start setting up an authenticator app. Nothing changes until a code from
/// it is confirmed.
#[utoipa::path(post, path = "/me/two-step", tag = "two-step", security(("token" = [])), request_body = StartTwoStep,
    responses((status = 200, description = "Add this to the app", body = TwoStepSecret), (status = 400, description = "The password is wrong", body = ErrorBody),
        (status = 409, description = "It's on already", body = ErrorBody), (status = 429, description = "Too many failed attempts; see Retry-After", body = ErrorBody)))]
async fn start_two_step(SignedIn(me): SignedIn, State(s): State<AppState>, ClientIp(ip): ClientIp, Json(r): Json<StartTwoStep>) -> ApiResult<Json<TwoStepSecret>> {
    Ok(Json(s.login.start_two_step(&me, &r.password, ip).await?))
}

/// Turn it on with a first code. Your other sessions end; the answer has
/// your recovery codes.
#[utoipa::path(post, path = "/me/two-step/confirm", tag = "two-step", security(("token" = [])), request_body = ConfirmTwoStep,
    responses((status = 200, description = "On", body = RecoveryCodes), (status = 400, description = "The code is wrong", body = ErrorBody),
        (status = 409, description = "Nothing to confirm", body = ErrorBody)))]
async fn confirm_two_step(SignedIn(me): SignedIn, session: MaybeSession, State(s): State<AppState>, Json(r): Json<ConfirmTwoStep>) -> ApiResult<Json<RecoveryCodes>> {
    Ok(Json(s.login.confirm_two_step(&me, &r.code, session.id()).await?))
}

/// Turn it off. Refused while an admin requires it.
#[utoipa::path(post, path = "/me/two-step/off", tag = "two-step", security(("token" = [])), request_body = TwoStepProof,
    responses((status = 204, description = "Off"), (status = 400, description = "The password or the code is wrong", body = ErrorBody),
        (status = 409, description = "It's required, or off already", body = ErrorBody), (status = 429, description = "Too many failed attempts; see Retry-After", body = ErrorBody)))]
async fn turn_off_two_step(SignedIn(me): SignedIn, State(s): State<AppState>, ClientIp(ip): ClientIp, Json(r): Json<TwoStepProof>) -> ApiResult<StatusCode> {
    s.login.turn_off_two_step(&me, r, ip).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// New recovery codes. The old ones stop working.
#[utoipa::path(post, path = "/me/two-step/recovery-codes", tag = "two-step", security(("token" = [])), request_body = TwoStepProof,
    responses((status = 200, description = "OK", body = RecoveryCodes), (status = 400, description = "The password or the code is wrong", body = ErrorBody),
        (status = 409, description = "It's off", body = ErrorBody), (status = 429, description = "Too many failed attempts; see Retry-After", body = ErrorBody)))]
async fn new_recovery_codes(SignedIn(me): SignedIn, State(s): State<AppState>, ClientIp(ip): ClientIp, Json(r): Json<TwoStepProof>) -> ApiResult<Json<RecoveryCodes>> {
    Ok(Json(s.login.new_recovery_codes(&me, r, ip).await?))
}

/// Who has to use two-step sign-in (admins).
#[utoipa::path(get, path = "/two-step", tag = "two-step", security(("token" = [])),
    responses((status = 200, description = "OK", body = TwoStepRule), (status = 403, description = "Not an admin", body = ErrorBody)))]
async fn get_two_step_rule(me: AuthUser, State(s): State<AppState>) -> ApiResult<Json<TwoStepRule>> {
    Ok(Json(s.login.two_step_rule(&me).await?))
}

/// Require two-step sign-in, or stop requiring it (admins). Accounts it
/// applies to can do nothing in the console until they set it up; their API
/// tokens keep working.
#[utoipa::path(put, path = "/two-step", tag = "two-step", security(("token" = [])), request_body = TwoStepRule,
    responses((status = 200, description = "Set", body = TwoStepRule), (status = 403, description = "Not an admin, or a narrow token", body = ErrorBody),
        (status = 409, description = "Set it up for yourself first", body = ErrorBody)))]
async fn set_two_step_rule(me: AuthUser, State(s): State<AppState>, Json(r): Json<TwoStepRule>) -> ApiResult<Json<TwoStepRule>> {
    s.login.set_two_step_rule(&me, r.required).await?;
    Ok(Json(r))
}

/// Turn off someone's two-step sign-in, for when they lost their phone and
/// their recovery codes (admins).
#[utoipa::path(delete, path = "/users/{email}/two-step", tag = "two-step", security(("token" = [])), params(("email" = String, Path)),
    responses((status = 204, description = "Off"), (status = 403, description = "Not allowed", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody),
        (status = 409, description = "It's off already, or it's you", body = ErrorBody)))]
async fn reset_two_step(me: AuthUser, State(s): State<AppState>, Path(email): Path<String>) -> ApiResult<StatusCode> {
    s.users.reset_two_step(&me, &email).await?;
    Ok(StatusCode::NO_CONTENT)
}
