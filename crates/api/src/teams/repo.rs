use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, Set, Unchanged,
};

use super::Role;
use crate::entity::{alert, alert_webhook, app, asset_bundle, build, lib_bundle, log_drain, member, team, team_quota, token, user};

pub async fn by_name<C: ConnectionTrait>(db: &C, name: &str) -> Result<Option<team::Model>, DbErr> {
    team::Entity::find().filter(team::Column::Name.eq(name)).one(db).await
}

pub async fn by_id<C: ConnectionTrait>(db: &C, id: i64) -> Result<Option<team::Model>, DbErr> {
    team::Entity::find_by_id(id).one(db).await
}

pub async fn insert<C: ConnectionTrait>(db: &C, name: &str) -> Result<team::Model, DbErr> {
    team::ActiveModel { name: Set(name.to_string()), created_at: Set(Utc::now()), ..Default::default() }.insert(db).await
}

/// Inserts `name`, or `name-2`, `name-3`, ... if it's taken.
pub async fn insert_unique<C: ConnectionTrait>(db: &C, name: &str) -> Result<team::Model, DbErr> {
    let mut candidate = name.to_string();
    for n in 2.. {
        if by_name(db, &candidate).await?.is_none() {
            break;
        }
        candidate = format!("{name}-{n}");
    }
    insert(db, &candidate).await
}

pub async fn add_member<C: ConnectionTrait>(db: &C, team_id: i64, user_id: i64, role: Role, pending: bool) -> Result<(), DbErr> {
    member::ActiveModel {
        team_id: Set(team_id),
        user_id: Set(user_id),
        role: Set(role.as_str().to_string()),
        created_at: Set(Utc::now()),
        pending: Set(pending),
    }
    .insert(db)
    .await
    .map(|_| ())
}

pub async fn set_role<C: ConnectionTrait>(db: &C, team_id: i64, user_id: i64, role: Role) -> Result<(), DbErr> {
    member::Entity::update_many()
        .col_expr(member::Column::Role, role.as_str().into())
        .filter(member::Column::TeamId.eq(team_id))
        .filter(member::Column::UserId.eq(user_id))
        .exec(db)
        .await
        .map(|_| ())
}

pub async fn remove_member<C: ConnectionTrait>(db: &C, team_id: i64, user_id: i64) -> Result<bool, DbErr> {
    let r = member::Entity::delete_many()
        .filter(member::Column::TeamId.eq(team_id))
        .filter(member::Column::UserId.eq(user_id))
        .exec(db)
        .await?;
    Ok(r.rows_affected > 0)
}

/// Their role in the team; None too while they haven't accepted.
pub async fn role<C: ConnectionTrait>(db: &C, team_id: i64, user_id: i64) -> Result<Option<Role>, DbErr> {
    let m = member::Entity::find_by_id((team_id, user_id)).one(db).await?;
    Ok(m.filter(|m| !m.pending).map(|m| Role::parse(&m.role)))
}

/// Whether they were added and haven't accepted yet.
pub async fn is_pending<C: ConnectionTrait>(db: &C, team_id: i64, user_id: i64) -> Result<bool, DbErr> {
    Ok(member::Entity::find_by_id((team_id, user_id)).one(db).await?.is_some_and(|m| m.pending))
}

/// Accepts a membership; false if there was none to accept.
pub async fn accept<C: ConnectionTrait>(db: &C, team_id: i64, user_id: i64) -> Result<bool, DbErr> {
    let r = member::Entity::update_many()
        .col_expr(member::Column::Pending, false.into())
        .filter(member::Column::TeamId.eq(team_id))
        .filter(member::Column::UserId.eq(user_id))
        .filter(member::Column::Pending.eq(true))
        .exec(db)
        .await?;
    Ok(r.rows_affected > 0)
}

/// Teams that added the user, who hasn't accepted yet.
pub async fn invitations<C: ConnectionTrait>(db: &C, user_id: i64) -> Result<Vec<(team::Model, member::Model)>, DbErr> {
    let theirs = member::Entity::find().filter(member::Column::UserId.eq(user_id)).filter(member::Column::Pending.eq(true));
    let mut out = Vec::new();
    for m in theirs.order_by_asc(member::Column::CreatedAt).all(db).await? {
        out.extend(by_id(db, m.team_id).await?.map(|t| (t, m)));
    }
    Ok(out)
}

pub async fn owners<C: ConnectionTrait>(db: &C, team_id: i64) -> Result<u64, DbErr> {
    member::Entity::find()
        .filter(member::Column::TeamId.eq(team_id))
        .filter(member::Column::Role.eq(Role::Owner.as_str()))
        .filter(member::Column::Pending.eq(false))
        .count(db)
        .await
}

/// The user's teams with their role, by name; not those they haven't
/// accepted.
pub async fn for_user<C: ConnectionTrait>(db: &C, user_id: i64) -> Result<Vec<(team::Model, Role)>, DbErr> {
    let ms = member::Entity::find().filter(member::Column::UserId.eq(user_id)).filter(member::Column::Pending.eq(false)).all(db).await?;
    let ids: Vec<i64> = ms.iter().map(|m| m.team_id).collect();
    let teams = team::Entity::find().filter(team::Column::Id.is_in(ids)).order_by_asc(team::Column::Name).all(db).await?;
    Ok(teams
        .into_iter()
        .map(|t| {
            let role = ms.iter().find(|m| m.team_id == t.id).map(|m| Role::parse(&m.role)).unwrap_or(Role::Member);
            (t, role)
        })
        .collect())
}

/// Members of a team with their user, owners first, also those who haven't
/// accepted.
pub async fn members<C: ConnectionTrait>(db: &C, team_id: i64) -> Result<Vec<(member::Model, user::Model)>, DbErr> {
    let ms = member::Entity::find().filter(member::Column::TeamId.eq(team_id)).all(db).await?;
    let ids: Vec<i64> = ms.iter().map(|m| m.user_id).collect();
    let users = user::Entity::find().filter(user::Column::Id.is_in(ids)).all(db).await?;
    let mut out: Vec<_> =
        ms.into_iter().filter_map(|m| users.iter().find(|u| u.id == m.user_id).cloned().map(|u| (m, u))).collect();
    out.sort_by(|a, b| Role::parse(&b.0.role).cmp(&Role::parse(&a.0.role)).then(a.1.email.cmp(&b.1.email)));
    Ok(out)
}

pub async fn member_count<C: ConnectionTrait>(db: &C, team_id: i64) -> Result<u64, DbErr> {
    member::Entity::find().filter(member::Column::TeamId.eq(team_id)).filter(member::Column::Pending.eq(false)).count(db).await
}

/// The names of the apps a team owns.
pub async fn app_names<C: ConnectionTrait>(db: &C, team_id: i64) -> Result<Vec<String>, DbErr> {
    let apps = app::Entity::find().filter(app::Column::TeamId.eq(team_id)).order_by_asc(app::Column::Name).all(db).await?;
    Ok(apps.into_iter().map(|a| a.name).collect())
}

pub async fn all<C: ConnectionTrait>(db: &C) -> Result<Vec<team::Model>, DbErr> {
    team::Entity::find().order_by_asc(team::Column::Name).all(db).await
}

pub async fn rename<C: ConnectionTrait>(db: &C, team_id: i64, name: &str) -> Result<(), DbErr> {
    team::ActiveModel { id: Unchanged(team_id), name: Set(name.to_string()), ..Default::default() }.update(db).await.map(|_| ())
}

/// Deletes a team without apps, with everything that's only for it. The
/// files it uploaded leave the bucket once no team uses them.
pub async fn delete<C: ConnectionTrait>(db: &C, team_id: i64) -> Result<(), DbErr> {
    build::Entity::delete_many().filter(build::Column::TeamId.eq(team_id)).exec(db).await?;
    asset_bundle::Entity::delete_many().filter(asset_bundle::Column::TeamId.eq(team_id)).exec(db).await?;
    lib_bundle::Entity::delete_many().filter(lib_bundle::Column::TeamId.eq(team_id)).exec(db).await?;
    team_quota::Entity::delete_by_id(team_id).exec(db).await?;
    alert::Entity::delete_many().filter(alert::Column::TeamId.eq(team_id)).exec(db).await?;
    alert_webhook::Entity::delete_many().filter(alert_webhook::Column::TeamId.eq(team_id)).exec(db).await?;
    log_drain::Entity::delete_many().filter(log_drain::Column::TeamId.eq(team_id)).exec(db).await?;
    crate::alerts::email_on(db, Some(team_id), true).await?;
    token::Entity::delete_many().filter(token::Column::TeamId.eq(team_id)).exec(db).await?;
    member::Entity::delete_many().filter(member::Column::TeamId.eq(team_id)).exec(db).await?;
    team::Entity::delete_by_id(team_id).exec(db).await.map(|_| ())
}

/// Deletes a team with no members, apps or uploads; keeps it otherwise
/// (admins can still open it). True if it's gone.
pub async fn delete_if_unused<C: ConnectionTrait>(db: &C, team_id: i64) -> Result<bool, DbErr> {
    let used = member_count(db, team_id).await? > 0
        || app::Entity::find().filter(app::Column::TeamId.eq(team_id)).count(db).await? > 0
        || build::Entity::find().filter(build::Column::TeamId.eq(team_id)).count(db).await? > 0
        || asset_bundle::Entity::find().filter(asset_bundle::Column::TeamId.eq(team_id)).count(db).await? > 0
        || lib_bundle::Entity::find().filter(lib_bundle::Column::TeamId.eq(team_id)).count(db).await? > 0;
    if used {
        return Ok(false);
    }
    // Only people who never accepted are left, and tokens for the team.
    delete(db, team_id).await?;
    Ok(true)
}

/// Every membership with its team's name: (user id, team name).
pub async fn all_memberships<C: ConnectionTrait>(db: &C) -> Result<Vec<(i64, String)>, DbErr> {
    let ms = member::Entity::find().filter(member::Column::Pending.eq(false)).all(db).await?;
    let teams = team::Entity::find().order_by_asc(team::Column::Name).all(db).await?;
    let mut out: Vec<(i64, String)> = ms
        .into_iter()
        .filter_map(|m| teams.iter().find(|t| t.id == m.team_id).map(|t| (m.user_id, t.name.clone())))
        .collect();
    out.sort_by(|a, b| a.1.cmp(&b.1));
    Ok(out)
}
