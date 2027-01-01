use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, IntoActiveModel, QueryFilter, QueryOrder, Set,
};

use crate::entity::{node, removed_node};

pub async fn insert<C: ConnectionTrait>(db: &C, name: &str, hash: &str, created_by: Option<i64>) -> Result<node::Model, DbErr> {
    node::ActiveModel {
        name: Set(name.to_string()),
        hash: Set(hash.to_string()),
        created_at: Set(Utc::now()),
        last_seen_at: Set(None),
        paused: Set(false),
        main: Set(false),
        created_by: Set(created_by),
        ..Default::default()
    }
    .insert(db)
    .await
}

/// Gives a node a new token, which `by` saw; the old one stops working.
pub async fn set_token<C: ConnectionTrait>(db: &C, id: i64, hash: &str, by: i64) -> Result<(), DbErr> {
    node::Entity::update_many()
        .col_expr(node::Column::Hash, hash.into())
        .col_expr(node::Column::CreatedBy, by.into())
        .filter(node::Column::Id.eq(id))
        .exec(db)
        .await
        .map(|_| ())
}

pub async fn by_name<C: ConnectionTrait>(db: &C, name: &str) -> Result<Option<node::Model>, DbErr> {
    node::Entity::find().filter(node::Column::Name.eq(name)).one(db).await
}

pub async fn by_hash<C: ConnectionTrait>(db: &C, hash: &str) -> Result<Option<node::Model>, DbErr> {
    node::Entity::find().filter(node::Column::Hash.eq(hash)).one(db).await
}

pub async fn all<C: ConnectionTrait>(db: &C) -> Result<Vec<node::Model>, DbErr> {
    node::Entity::find().order_by_asc(node::Column::Name).all(db).await
}

pub async fn touch<C: ConnectionTrait>(db: &C, n: node::Model) -> Result<(), DbErr> {
    let mut a = n.into_active_model();
    a.last_seen_at = Set(Some(Utc::now()));
    a.update(db).await.map(|_| ())
}

pub async fn set_paused<C: ConnectionTrait>(db: &C, id: i64, paused: bool) -> Result<(), DbErr> {
    node::Entity::update_many().col_expr(node::Column::Paused, paused.into()).filter(node::Column::Id.eq(id)).exec(db).await.map(|_| ())
}

/// Makes `id` the main node, and no other.
pub async fn set_main<C: ConnectionTrait>(db: &C, id: i64) -> Result<(), DbErr> {
    node::Entity::update_many().col_expr(node::Column::Main, false.into()).filter(node::Column::Id.ne(id)).exec(db).await?;
    node::Entity::update_many()
        .col_expr(node::Column::Main, true.into())
        .col_expr(node::Column::Paused, false.into())
        .filter(node::Column::Id.eq(id))
        .exec(db)
        .await
        .map(|_| ())
}

pub async fn delete<C: ConnectionTrait>(db: &C, name: &str) -> Result<bool, DbErr> {
    let r = node::Entity::delete_many().filter(node::Column::Name.eq(name)).exec(db).await?;
    Ok(r.rows_affected > 0)
}

/// How the others reach node `id`.
pub async fn set_link<C: ConnectionTrait>(db: &C, id: i64, kv_node: Option<&str>, key: Option<&str>, address: Option<&str>) -> Result<(), DbErr> {
    let own = |v: Option<&str>| v.map(str::to_string);
    node::Entity::update_many()
        .col_expr(node::Column::KvNode, own(kv_node).into())
        .col_expr(node::Column::PeerKey, own(key).into())
        .col_expr(node::Column::PeerAddress, own(address).into())
        .filter(node::Column::Id.eq(id))
        .exec(db)
        .await
        .map(|_| ())
}

pub async fn by_kv_node<C: ConnectionTrait>(db: &C, kv_node: &str) -> Result<Vec<node::Model>, DbErr> {
    node::Entity::find().filter(node::Column::KvNode.eq(kv_node)).all(db).await
}

pub async fn add_removed<C: ConnectionTrait>(db: &C, n: &node::Model) -> Result<(), DbErr> {
    let gone = removed_node::ActiveModel { hash: Set(n.hash.clone()), kv_node: Set(n.kv_node.clone()), removed_at: Set(Utc::now()) };
    removed_node::Entity::insert(gone).exec_without_returning(db).await.map(|_| ())
}

/// Whether `hash` is the token of a node that was removed.
pub async fn was_removed<C: ConnectionTrait>(db: &C, hash: &str) -> Result<bool, DbErr> {
    Ok(removed_node::Entity::find_by_id(hash.to_string()).one(db).await?.is_some())
}

/// The bucket ids of removed nodes.
pub async fn removed<C: ConnectionTrait>(db: &C) -> Result<Vec<String>, DbErr> {
    let all = removed_node::Entity::find().order_by_asc(removed_node::Column::KvNode).all(db).await?;
    let mut ids: Vec<String> = all.into_iter().filter_map(|n| n.kv_node).collect();
    ids.dedup();
    Ok(ids)
}

/// The machine with this id joined again.
pub async fn forget_removed<C: ConnectionTrait>(db: &C, kv_node: &str) -> Result<(), DbErr> {
    removed_node::Entity::delete_many().filter(removed_node::Column::KvNode.eq(kv_node)).exec(db).await.map(|_| ())
}
