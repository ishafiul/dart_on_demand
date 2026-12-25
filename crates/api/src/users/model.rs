use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::entity::user;
use crate::teams::model::TeamDto;

#[derive(Serialize, ToSchema)]
pub struct UserDto {
    pub id: i64,
    pub email: String,
    pub admin: bool,
    pub created_at: DateTime<Utc>,
}

impl From<user::Model> for UserDto {
    fn from(u: user::Model) -> UserDto {
        UserDto { id: u.id, email: u.email, admin: u.admin, created_at: u.created_at }
    }
}

/// An account as admins see it in the list.
#[derive(Serialize, ToSchema)]
pub struct Account {
    #[serde(flatten)]
    pub user: UserDto,
    /// False until they set a password from their invite link.
    pub has_password: bool,
    /// The services they connected to sign in with (`GitHub`).
    pub signs_in_with: Vec<String>,
    /// Signing in takes a code from their authenticator app too.
    pub two_step: bool,
    /// The teams they're in, by name.
    pub teams: Vec<String>,
    /// The nodes they added, whose tokens they saw: replace those when they
    /// stop being an admin.
    pub nodes: Vec<String>,
}

/// `PATCH /v1/users/{email}`: what to change.
#[derive(Deserialize, ToSchema)]
pub struct UpdateUser {
    /// Make them an admin, or not. The last admin stays one.
    #[serde(default)]
    pub admin: Option<bool>,
    /// Their new email address, which they sign in with. It isn't checked:
    /// make sure it's theirs.
    #[serde(default)]
    pub email: Option<String>,
}

/// `POST /v1/password-resets`: a link for a forgotten password.
#[derive(Deserialize, ToSchema)]
pub struct ResetRequest {
    pub email: String,
}

/// `POST /v1/me/email`: your new address.
#[derive(Deserialize, ToSchema)]
pub struct ChangeEmail {
    pub email: String,
    pub password: String,
}

/// `POST /v1/email-changes`: the code from the link sent to the new address.
#[derive(Deserialize, ToSchema)]
pub struct ConfirmEmail {
    pub code: String,
}

/// The address you sign in with now.
#[derive(Serialize, ToSchema)]
pub struct EmailChanged {
    pub email: String,
}

/// `PUT /v1/me/password`.
#[derive(Deserialize, ToSchema)]
pub struct ChangePassword {
    pub current: String,
    /// At least 10 characters.
    pub new: String,
    /// Also revoke your API tokens (except the one this request uses).
    #[serde(default)]
    pub revoke_tokens: bool,
}

#[derive(Serialize, ToSchema)]
pub struct Me {
    #[serde(flatten)]
    pub user: UserDto,
    pub teams: Vec<TeamDto>,
    /// An admin requires two-step sign-in, and you have yet to set it up:
    /// until then, the console's session can't do anything else.
    pub two_step_setup: bool,
    /// What this request's token may do.
    pub scopes: Vec<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct CreateUser {
    pub email: String,
    #[serde(default)]
    pub admin: bool,
}

#[derive(Serialize, ToSchema)]
pub struct CreatedUser {
    pub user: UserDto,
    /// Their personal team.
    pub team: String,
    /// A link to set their password (good for 7 days); then they run
    /// `dod login`. Shown only now.
    pub setup_url: String,
    /// Whether the link was emailed to them (the server sends email when
    /// `API_SMTP_HOST` is set).
    pub emailed: bool,
}

#[derive(Serialize, ToSchema)]
pub struct Invite {
    /// A new link to set (or reset) their password, good for 7 days.
    pub setup_url: String,
    /// Whether the link was emailed to them.
    pub emailed: bool,
}

/// `POST /v1/invite-requests`: someone without an account asks for one.
#[derive(Deserialize, ToSchema)]
pub struct InviteRequest {
    pub email: String,
    /// Their name, if they give one.
    #[serde(default)]
    pub name: Option<String>,
    /// Why they want an account, for the admins.
    #[serde(default)]
    pub note: Option<String>,
}
