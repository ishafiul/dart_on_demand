use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// A service people can sign in with here.
#[derive(Serialize, ToSchema)]
pub struct SignInOption {
    /// `github`, `google` or `oidc`: `/oauth/start/{id}` starts signing in.
    pub id: String,
    /// What its button says.
    pub name: String,
}

/// A service you can sign in with, and yours there once it's connected.
#[derive(Serialize, ToSchema)]
pub struct ConnectionDto {
    pub id: String,
    pub name: String,
    pub connected: Option<Connected>,
}

#[derive(Serialize, ToSchema)]
pub struct Connected {
    /// Your name or address there when you connected it.
    pub label: String,
    pub since: DateTime<Utc>,
}

/// Where to send the browser to connect it.
#[derive(Serialize, ToSchema)]
pub struct ConnectAt {
    pub url: String,
}

/// `POST /v1/session/code`: the second step, after signing in with another
/// service.
#[derive(Deserialize, ToSchema)]
pub struct SecondStep {
    /// From the authenticator app, or a recovery code.
    pub code: String,
}
