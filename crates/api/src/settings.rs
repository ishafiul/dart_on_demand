//! Server settings changed in the console (domains, the fleet's update
//! target), kept in the database: one value per key.

use chrono::Utc;
use sea_orm::sea_query::OnConflict;
use sea_orm::{ConnectionTrait, DbErr, EntityTrait, Set};

use crate::entity::setting;

pub async fn get<C: ConnectionTrait>(db: &C, key: &str) -> Result<Option<String>, DbErr> {
    Ok(setting::Entity::find_by_id(key.to_string()).one(db).await?.map(|s| s.value))
}

/// Sets `key`, or removes it for None.
pub async fn set<C: ConnectionTrait>(db: &C, key: &str, value: Option<&str>) -> Result<(), DbErr> {
    match value {
        Some(v) => {
            let row = setting::ActiveModel { key: Set(key.into()), value: Set(v.into()), updated_at: Set(Utc::now()) };
            setting::Entity::insert(row)
                .on_conflict(
                    OnConflict::column(setting::Column::Key)
                        .update_columns([setting::Column::Value, setting::Column::UpdatedAt])
                        .to_owned(),
                )
                .exec(db)
                .await
                .map(|_| ())
        }
        None => setting::Entity::delete_by_id(key.to_string()).exec(db).await.map(|_| ()),
    }
}
