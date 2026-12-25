use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// `/oauth/authorize` parameters, from `dod login`.
#[derive(Deserialize, Serialize, Clone, Default)]
pub struct Authorize {
    #[serde(default)]
    pub response_type: String,
    #[serde(default)]
    pub client_id: String,
    #[serde(default)]
    pub redirect_uri: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub code_challenge: String,
    #[serde(default)]
    pub code_challenge_method: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub device: String,
}

/// The consent form: the request again, the decision and the CSRF token.
#[derive(Deserialize)]
pub struct Consent {
    #[serde(flatten)]
    pub req: Authorize,
    pub decision: String,
    pub csrf: String,
}

#[derive(Deserialize)]
pub struct LoginForm {
    pub email: String,
    pub password: String,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub next: String,
}

#[derive(Deserialize)]
pub struct SetupForm {
    pub code: String,
    pub password: String,
    pub confirm: String,
}

/// `POST /v1/session`: sign in to the console.
#[derive(Deserialize, ToSchema)]
pub struct SignIn {
    pub email: String,
    pub password: String,
    /// With two-step sign-in: the code the authenticator app shows, or a
    /// recovery code. Without it the answer is a 401 with the code `two_step`.
    #[serde(default)]
    pub code: Option<String>,
}

/// An invite link's account, for the console's setup page.
#[derive(Serialize, ToSchema)]
pub struct InviteInfo {
    pub email: String,
    /// The account has two-step sign-in: setting the password doesn't sign
    /// in, since that takes a code.
    pub two_step: bool,
    /// The account's API tokens, which stop working when the password is set.
    pub tokens: u64,
}

/// A browser signed in to the console.
#[derive(Serialize, ToSchema)]
pub struct SessionDto {
    pub id: i64,
    /// `Firefox on macOS`, as the browser says; none when it doesn't.
    pub device: Option<String>,
    /// The address it was signed in from, when known.
    pub ip: Option<String>,
    pub created_at: DateTime<Utc>,
    /// When it was last used, to within a few minutes.
    pub seen_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    /// The one this request comes from.
    pub current: bool,
}

/// `POST /v1/invites/{code}`: the password to set.
#[derive(Deserialize, ToSchema)]
pub struct AcceptInvite {
    pub password: String,
}

#[derive(Deserialize)]
pub struct CsrfForm {
    pub csrf: String,
}

/// `POST /oauth/token`: a code from the consent page for a token.
#[derive(Deserialize, ToSchema)]
pub struct TokenRequest {
    /// `authorization_code`.
    pub grant_type: String,
    pub code: String,
    /// The PKCE verifier whose challenge was sent to `/oauth/authorize`.
    pub code_verifier: String,
    /// The same `redirect_uri` as in `/oauth/authorize`.
    pub redirect_uri: String,
    /// `dod`.
    pub client_id: String,
}

#[derive(Serialize, ToSchema)]
pub struct TokenResponse {
    /// An API token (`dod_...`), for `Authorization: Bearer`.
    pub access_token: String,
    /// `bearer`.
    pub token_type: String,
    /// The approved scopes, space-separated.
    pub scope: String,
    /// Who signed in.
    pub email: String,
}
