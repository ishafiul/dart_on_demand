use sea_orm::entity::prelude::*;

/// An account's authenticator app, for two-step sign-in.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "two_step")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub user_id: i64,
    /// What the app makes its codes from, sealed with the master key.
    pub secret: Vec<u8>,
    /// None until a first code showed that the app has it.
    pub on_at: Option<DateTimeUtc>,
    /// The time step of the last code used, so none works twice.
    pub last_step: i64,
}

impl ActiveModelBehavior for ActiveModel {}
