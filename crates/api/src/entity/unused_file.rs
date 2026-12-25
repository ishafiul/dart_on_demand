use sea_orm::entity::prelude::*;

/// A file in the bucket that no version of any app uses: deleted once it
/// has been here long enough.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "unused_files")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub key: String,
    pub since: DateTimeUtc,
}

impl ActiveModelBehavior for ActiveModel {}
