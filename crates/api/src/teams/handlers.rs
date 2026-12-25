use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::model::{AddMember, CreateTeam, InvitationDto, MemberDto, RenameTeam, TeamDto, TeamOverview};
use crate::auth::scope::Scope;
use crate::auth::AuthUser;
use crate::error::{ApiResult, ErrorBody};
use crate::state::AppState;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_teams, create_team))
        .routes(routes!(rename_team, delete_team))
        .routes(routes!(list_all_teams))
        .routes(routes!(list_members, add_member))
        .routes(routes!(remove_member))
        .routes(routes!(list_invitations))
        .routes(routes!(accept_invitation, decline_invitation))
}

/// Your teams.
#[utoipa::path(get, path = "/teams", tag = "teams", security(("token" = [])),
    responses((status = 200, description = "OK", body = Vec<TeamDto>), (status = 401, description = "Not signed in, or the token is invalid", body = ErrorBody)))]
async fn list_teams(me: AuthUser, State(s): State<AppState>) -> ApiResult<Json<Vec<TeamDto>>> {
    Ok(Json(s.teams.list(&me).await?))
}

/// Create a team; you become its owner.
#[utoipa::path(post, path = "/teams", tag = "teams", security(("token" = [])), request_body = CreateTeam,
    responses((status = 201, description = "Created", body = TeamDto), (status = 400, description = "The request is invalid", body = ErrorBody), (status = 409, description = "Conflicts with the current state", body = ErrorBody)))]
async fn create_team(
    me: AuthUser,
    State(s): State<AppState>,
    Json(req): Json<CreateTeam>,
) -> ApiResult<(StatusCode, Json<TeamDto>)> {
    me.require(Scope::TeamsWrite)?;
    Ok((StatusCode::CREATED, Json(s.teams.create(&me, req).await?)))
}

/// Rename a team (owners only). Its apps keep their addresses.
#[utoipa::path(patch, path = "/teams/{team}", tag = "teams", security(("token" = [])),
    params(("team" = String, Path)), request_body = RenameTeam,
    responses((status = 200, description = "OK", body = TeamDto), (status = 400, description = "The request is invalid", body = ErrorBody), (status = 403, description = "Not allowed", body = ErrorBody),
        (status = 404, description = "Not found", body = ErrorBody), (status = 409, description = "The name is taken", body = ErrorBody)))]
async fn rename_team(
    me: AuthUser,
    State(s): State<AppState>,
    Path(team): Path<String>,
    Json(req): Json<RenameTeam>,
) -> ApiResult<Json<TeamDto>> {
    me.require(Scope::TeamsWrite)?;
    Ok(Json(s.teams.rename(&me, &team, &req.name).await?))
}

/// Delete a team without apps (owners only). Tokens for it stop working.
#[utoipa::path(delete, path = "/teams/{team}", tag = "teams", security(("token" = [])),
    params(("team" = String, Path)),
    responses((status = 204, description = "Done, no content"), (status = 403, description = "Not allowed", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody),
        (status = 409, description = "It still has apps", body = ErrorBody)))]
async fn delete_team(me: AuthUser, State(s): State<AppState>, Path(team): Path<String>) -> ApiResult<StatusCode> {
    me.require(Scope::TeamsWrite)?;
    s.teams.delete(&me, &team).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Every team on the server with its apps (admins only).
#[utoipa::path(get, path = "/all-teams", tag = "teams", security(("token" = [])),
    responses((status = 200, description = "OK", body = Vec<TeamOverview>), (status = 403, description = "Not an admin", body = ErrorBody)))]
async fn list_all_teams(me: AuthUser, State(s): State<AppState>) -> ApiResult<Json<Vec<TeamOverview>>> {
    Ok(Json(s.apps.all_teams(&me).await?))
}

/// A team's members.
#[utoipa::path(get, path = "/teams/{team}/members", tag = "teams", security(("token" = [])),
    params(("team" = String, Path)),
    responses((status = 200, description = "OK", body = Vec<MemberDto>), (status = 404, description = "Not found", body = ErrorBody)))]
async fn list_members(me: AuthUser, State(s): State<AppState>, Path(team): Path<String>) -> ApiResult<Json<Vec<MemberDto>>> {
    Ok(Json(s.teams.members(&me, &team).await?))
}

/// Add someone with an account to a team, or change their role (owners only).
/// They are in it once they accept, or at once if an admin adds them.
#[utoipa::path(post, path = "/teams/{team}/members", tag = "teams", security(("token" = [])),
    params(("team" = String, Path)), request_body = AddMember,
    responses((status = 200, description = "OK", body = MemberDto), (status = 403, description = "Not allowed", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody)))]
async fn add_member(
    me: AuthUser,
    State(s): State<AppState>,
    Path(team): Path<String>,
    Json(req): Json<AddMember>,
) -> ApiResult<Json<MemberDto>> {
    me.require(Scope::TeamsWrite)?;
    Ok(Json(s.teams.add_member(&me, &team, req).await?))
}

/// Remove someone from a team (owners), or leave it yourself.
#[utoipa::path(delete, path = "/teams/{team}/members/{email}", tag = "teams", security(("token" = [])),
    params(("team" = String, Path), ("email" = String, Path)),
    responses((status = 204, description = "Done, no content"), (status = 403, description = "Not allowed", body = ErrorBody), (status = 409, description = "Conflicts with the current state", body = ErrorBody)))]
async fn remove_member(
    me: AuthUser,
    State(s): State<AppState>,
    Path((team, email)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    me.require(Scope::TeamsWrite)?;
    s.teams.remove_member(&me, &team, &email).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Teams that added you and wait for you to accept.
#[utoipa::path(get, path = "/team-invitations", tag = "teams", security(("token" = [])),
    responses((status = 200, description = "OK", body = Vec<InvitationDto>), (status = 401, description = "Not signed in, or the token is invalid", body = ErrorBody)))]
async fn list_invitations(me: AuthUser, State(s): State<AppState>) -> ApiResult<Json<Vec<InvitationDto>>> {
    Ok(Json(s.teams.invitations(&me).await?))
}

/// Join a team that added you.
#[utoipa::path(post, path = "/team-invitations/{team}", tag = "teams", security(("token" = [])),
    params(("team" = String, Path)),
    responses((status = 200, description = "OK", body = TeamDto), (status = 404, description = "Not found", body = ErrorBody)))]
async fn accept_invitation(me: AuthUser, State(s): State<AppState>, Path(team): Path<String>) -> ApiResult<Json<TeamDto>> {
    me.require(Scope::TeamsWrite)?;
    Ok(Json(s.teams.accept(&me, &team).await?))
}

/// Don't join a team that added you.
#[utoipa::path(delete, path = "/team-invitations/{team}", tag = "teams", security(("token" = [])),
    params(("team" = String, Path)),
    responses((status = 204, description = "Done, no content"), (status = 404, description = "Not found", body = ErrorBody)))]
async fn decline_invitation(me: AuthUser, State(s): State<AppState>, Path(team): Path<String>) -> ApiResult<StatusCode> {
    me.require(Scope::TeamsWrite)?;
    s.teams.decline(&me, &team).await?;
    Ok(StatusCode::NO_CONTENT)
}
