use sea_orm::entity::prelude::*;

/// A one-time code from the consent page, which `dod login` exchanges for
/// a token (OAuth 2 authorization code with PKCE).
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "oauth_codes")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    #[sea_orm(unique)]
    pub hash: String,
    /// base64url(sha256(verifier)), from the CLI.
    pub challenge: String,
    pub redirect_uri: String,
    pub scopes: String,
    /// The machine `dod login` ran on, to name the token.
    pub device: String,
    pub created_at: DateTimeUtc,
    pub expires_at: DateTimeUtc,
    pub used_at: Option<DateTimeUtc>,
}

impl ActiveModelBehavior for ActiveModel {}
