use sea_orm::entity::prelude::*;

/// A browser session on the service's own pages (sign-in, consent). The
/// cookie holds the raw value; only its sha256 is stored.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "sessions")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    #[sea_orm(unique)]
    pub hash: String,
    /// Sent back in every form, so other sites can't post as this user.
    pub csrf: String,
    pub created_at: DateTimeUtc,
    pub expires_at: DateTimeUtc,
    /// The address it was signed in from, when known.
    pub ip: Option<String>,
    /// The browser's `User-Agent`, cut short.
    pub agent: Option<String>,
    /// Used lately, to within a few minutes; None: not since signing in.
    pub seen_at: Option<DateTimeUtc>,
}

impl ActiveModelBehavior for ActiveModel {}
