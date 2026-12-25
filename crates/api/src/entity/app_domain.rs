use sea_orm::entity::prelude::*;

/// A domain an app asked for, and has once it's checked.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "app_domains")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub app_id: i64,
    /// `www.example.com`, in lower case.
    pub domain: String,
    /// What its TXT record must hold: only who controls the domain can add it.
    pub code: String,
    /// The record was there, and the app is served at the domain. One app
    /// can have a checked domain.
    pub checked: bool,
    /// The app's main address: its others lead here.
    pub main: bool,
    pub created_at: DateTimeUtc,
}

impl ActiveModelBehavior for ActiveModel {}
