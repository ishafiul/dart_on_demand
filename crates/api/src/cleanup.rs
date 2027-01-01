//! Deletes what nobody needs any more, once a day: ended sessions, old
//! password links and sign-in codes, old entries of the audit log, apps' old
//! versions and files in the bucket that no version uses. (The request log
//! and per-minute counts go with `live`.)

use std::time::Duration;

use chrono::{DateTime, Utc};
use sea_orm::{ColumnTrait, Condition, DatabaseConnection, DbErr, EntityTrait, QueryFilter};

use crate::apps::AppService;
use crate::entity::{email_change, event, invite, oauth_code, session};
use crate::kv::KvService;
use crate::previews::PreviewService;

/// Used and expired password links are kept this long, so the page can still
/// say what's wrong with one instead of that it never existed.
const KEEP_INVITES: chrono::Duration = chrono::Duration::days(30);
const EVERY_HOUR: Duration = Duration::from_secs(3600);

/// Deletes the rows that are over at `now`. `keep_events`: days the audit log
/// goes back; None: forever. Returns how many went.
pub async fn run(db: &DatabaseConnection, now: DateTime<Utc>, keep_events: Option<u32>) -> Result<u64, DbErr> {
    let old = now - KEEP_INVITES;
    let mut n = session::Entity::delete_many().filter(session::Column::ExpiresAt.lt(now)).exec(db).await?.rows_affected;
    let over = Condition::any().add(invite::Column::ExpiresAt.lt(old)).add(invite::Column::UsedAt.lt(old));
    n += invite::Entity::delete_many().filter(over).exec(db).await?.rows_affected;
    n += oauth_code::Entity::delete_many().filter(oauth_code::Column::ExpiresAt.lt(now)).exec(db).await?.rows_affected;
    n += email_change::Entity::delete_many().filter(email_change::Column::ExpiresAt.lt(now)).exec(db).await?.rows_affected;
    n += crate::github::drop_old_tokens(db, now).await?;
    if let Some(days) = keep_events {
        let before = now - chrono::Duration::days(days.into());
        n += event::Entity::delete_many().filter(event::Column::At.lt(before)).exec(db).await?.rows_affected;
    }
    Ok(n)
}

/// Cleans up now and then once a day, and every hour deletes previews whose
/// time is over and lets go of stores in memory that nobody looks at.
pub fn watch(db: DatabaseConnection, apps: AppService, previews: PreviewService, kv: KvService, keep_events: Option<u32>, keep_versions: Option<usize>) {
    tokio::spawn(async move {
        let mut hour = 0;
        loop {
            if hour == 0 {
                match run(&db, Utc::now(), keep_events).await {
                    Ok(0) => {}
                    Ok(n) => tracing::info!("cleanup: deleted {n} old sessions, links, codes and audit log entries"),
                    Err(e) => tracing::warn!("cleanup: {e}; trying again tomorrow"),
                }
                match apps.tidy(Utc::now(), keep_versions).await {
                    Ok(t) if t == Default::default() => {}
                    Ok(t) => tracing::info!("cleanup: deleted {} old versions and {} files no version used", t.versions, t.files),
                    Err(e) => tracing::warn!("cleanup of old versions: {e}; trying again tomorrow"),
                }
            }
            match previews.drop_over(Utc::now()).await {
                Ok(0) => {}
                Ok(n) => tracing::info!("cleanup: deleted {n} previews whose time was over"),
                Err(e) => tracing::warn!("cleanup of previews: {e}; trying again in an hour"),
            }
            hour = (hour + 1) % 24;
            kv.drop_unused();
            tokio::time::sleep(EVERY_HOUR).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use sea_orm::{ActiveModelTrait, PaginatorTrait, Set};

    use super::*;

    #[tokio::test]
    async fn only_what_is_over_goes() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::open(&format!("sqlite://{}?mode=rwc", dir.path().join("t.db").display())).await.unwrap();
        let now = Utc::now();
        let user = crate::entity::user::ActiveModel { email: Set("a@x".into()), admin: Set(false), created_at: Set(now), ..Default::default() };
        let user_id = user.insert(&db).await.unwrap().id;
        let days = |n: i64| now + chrono::Duration::days(n);
        for (hash, ends) in [("over", days(-1)), ("open", days(1))] {
            let (hash, created_at, expires_at) = (Set(hash.to_string()), Set(days(-60)), Set(ends));
            session::ActiveModel {
                user_id: Set(user_id), hash: hash.clone(), csrf: Set("c".into()), created_at: created_at.clone(), expires_at: expires_at.clone(),
                ..Default::default()
            }
            .insert(&db).await.unwrap();
            oauth_code::ActiveModel {
                user_id: Set(user_id), hash, challenge: Set("c".into()), redirect_uri: Set("r".into()), scopes: Set("*".into()),
                device: Set("d".into()), created_at, expires_at, used_at: Set(None), ..Default::default()
            }
            .insert(&db).await.unwrap();
        }
        for (hash, ends, used) in [("expired", -31, None), ("used", 1, Some(-31)), ("just expired", -1, None), ("open", 1, None)] {
            invite::ActiveModel {
                user_id: Set(user_id), hash: Set(hash.into()), created_at: Set(days(-60)), expires_at: Set(days(ends)),
                used_at: Set(used.map(days)), created_by: Set(None), ..Default::default()
            }
            .insert(&db).await.unwrap();
        }
        for at in [-400, -10] {
            event::ActiveModel {
                at: Set(days(at)), user_id: Set(None), team_id: Set(None), app: Set(None), action: Set("deploy".into()),
                detail: Set(String::new()), ..Default::default()
            }
            .insert(&db).await.unwrap();
        }

        assert_eq!(run(&db, now, None).await.unwrap(), 4, "a session, a code and two links; every event stays");
        assert_eq!(run(&db, now, Some(365)).await.unwrap(), 1);
        assert_eq!(session::Entity::find().one(&db).await.unwrap().unwrap().hash, "open");
        assert_eq!(oauth_code::Entity::find().one(&db).await.unwrap().unwrap().hash, "open");
        assert_eq!(invite::Entity::find().count(&db).await.unwrap(), 2);
        assert_eq!(event::Entity::find().count(&db).await.unwrap(), 1);
    }
}
