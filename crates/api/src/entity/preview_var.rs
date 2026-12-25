use sea_orm::entity::prelude::*;

/// An env variable for all of an app's previews, encrypted with the app's key
/// like [`super::secret`].
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "preview_vars")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub app_id: i64,
    pub name: String,
    pub sealed: Vec<u8>,
    pub updated_at: DateTimeUtc,
    pub updated_by: Option<i64>,
}

impl ActiveModelBehavior for ActiveModel {}
