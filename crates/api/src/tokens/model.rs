use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::entity::token;

#[derive(Serialize, ToSchema)]
pub struct TokenDto {
    pub id: i64,
    pub name: String,
    /// The start of the token, to tell them apart.
    pub prefix: String,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
    /// True for the token this request was made with.
    pub current: bool,
    /// What it may do.
    pub scopes: Vec<String>,
    /// The token it was made with: revoking that one revokes this one too.
    pub parent_id: Option<i64>,
    /// The only team it reaches.
    pub team: Option<String>,
    /// The only app it reaches, by its id.
    pub app: Option<String>,
}

impl TokenDto {
    /// `team`: the name of the only team it reaches.
    pub fn from(t: token::Model, team: Option<String>, current_id: i64) -> TokenDto {
        let scopes = crate::auth::scope::Scopes::parse(&t.scopes).unwrap_or_else(|_| crate::auth::scope::Scopes::parse("").unwrap());
        TokenDto {
            scopes: scopes.names().into_iter().map(String::from).collect(),
            current: t.id == current_id,
            id: t.id,
            name: t.name,
            prefix: t.prefix,
            created_at: t.created_at,
            last_used_at: t.last_used_at,
            expires_at: t.expires_at,
            parent_id: t.parent_id,
            team,
            app: t.app,
        }
    }
}

#[derive(Deserialize, ToSchema)]
pub struct CreateToken {
    /// What it's for: `laptop`, `ci`.
    pub name: String,
    /// Days until it stops working. If left out: never, or when the calling
    /// token does. It can't outlive the calling token.
    pub expires_in_days: Option<u32>,
    /// Space-separated scopes (`apps:read apps:deploy`); default: the
    /// calling token's. Never more than the calling token has.
    pub scopes: Option<String>,
    /// Only this team's apps. Such a token can't have `teams:write`,
    /// `tokens:write` or `admin`.
    #[serde(default)]
    pub team: Option<String>,
    /// Only this app, by its id or its name in one of your teams. It can't
    /// make new apps.
    #[serde(default)]
    pub app: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct CreatedToken {
    /// The token itself. It's shown only now: store it.
    pub token: String,
    #[serde(flatten)]
    pub info: TokenDto,
}
