use sea_orm::entity::prelude::*;

/// A person who can sign in. `admin` can manage users and every team.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "users")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    #[sea_orm(unique)]
    pub email: String,
    pub admin: bool,
    pub created_at: DateTimeUtc,
    /// Argon2id (PHC string); None until they set one from their invite.
    pub password_hash: Option<String>,
}

impl ActiveModelBehavior for ActiveModel {}
