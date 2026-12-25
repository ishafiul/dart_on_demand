use sea_orm::entity::prelude::*;

/// An account at another service (GitHub, Google, ...) that signs in to one
/// here.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "identities")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    /// Who vouches for it: `https://github.com`, or the OpenID issuer.
    pub issuer: String,
    /// Its id there, which never changes, unlike its name and address.
    pub subject: String,
    /// Its address or name there when it was connected, to show.
    pub label: String,
    pub created_at: DateTimeUtc,
}

impl ActiveModelBehavior for ActiveModel {}
