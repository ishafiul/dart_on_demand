//! Backups end to end: made by the service, put back on another server.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, Set};
use serde_json::Value;
use tower::ServiceExt;

use api::backup::restore::Restore;
use api::backup::{BackupConfig, BackupKey};
use api::entity::{event, node, request_log, session, user};
use api::nodes::model::CreateNode;
use api::secrets::crypto::MasterKey;
use api::state::AppState;
use api::users::model::CreateUser;
use store::blob::{BlobStore, FsStore};
use store::bucket::Bucket;

struct Server {
    dir: PathBuf,
    db: sea_orm::DatabaseConnection,
    state: AppState,
}

/// A deploy service with its files in `dir` and its apps in `bucket`.
async fn server(dir: &Path, bucket: &Path) -> Server {
    let db = api::db::open(&format!("sqlite://{}?mode=rwc", dir.join("api.db").display())).await.unwrap();
    let store: Arc<dyn BlobStore> = Arc::new(FsStore::open(bucket).unwrap());
    let (master, _) = MasterKey::load_or_create(&dir.join("secret.key")).unwrap();
    let state = AppState::new(db.clone(), Bucket::new(store.clone()), master, dir.join("tmp"), 1 << 20, "http://deploy.test", None)
        .with_backups(BackupConfig {
            store,
            same_machine: true,
            key: BackupKey::load_or_create(&dir.join("backup.key")).unwrap().0,
            daily: true,
            keep: 2,
            tmp_dir: dir.join("tmp"),
            version: "v1.0.0".into(),
        });
    Server { dir: dir.to_path_buf(), db, state }
}

impl Server {
    async fn user(&self, email: &str, admin: bool) -> String {
        let made = self.state.users.create(None, CreateUser { email: email.into(), admin }).await.unwrap();
        self.state.tokens.issue(made.user.id, "test").await.unwrap()
    }

    async fn call(&self, method: &str, token: &str) -> (StatusCode, Value) {
        let req = Request::builder().method(method).uri("/v1/backups").header("authorization", format!("Bearer {token}"));
        let resp = api::app::router(self.state.clone()).oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
        let status = resp.status();
        let body = resp.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }

    fn restore<'a>(&self, backup: &'a [u8], key: &'a BackupKey) -> Restore<'a> {
        Restore {
            backup,
            key,
            database: self.dir.join("api.db"),
            secret_key_file: self.dir.join("secret.key"),
            backup_key_file: self.dir.join("backup.key"),
            replace: false,
            node_token: None,
        }
    }
}

fn read(p: PathBuf) -> String {
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

#[tokio::test]
async fn admins_see_and_make_backups_and_old_ones_go() {
    let (dir, bucket) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let s = server(dir.path(), bucket.path()).await;
    assert_eq!(s.state.backups.run_if_due().await.unwrap(), None, "a server without accounts makes none");
    let admin = s.user("admin@example.com", true).await;
    let bob = s.user("bob@example.com", false).await;
    assert_eq!(s.call("GET", &bob).await.0, StatusCode::FORBIDDEN);
    assert_eq!(s.call("POST", &bob).await.0, StatusCode::FORBIDDEN);

    let (_, v) = s.call("GET", &admin).await;
    assert_eq!((&v["last_at"], &v["key_saved"], &v["late"]), (&Value::Null, &false.into(), &false.into()));
    let first = s.state.backups.run_if_due().await.unwrap().expect("the first one is due");
    assert_eq!(s.state.backups.run_if_due().await.unwrap(), None, "not again on the same day");
    s.state.backups.show_key().await.unwrap();

    // Another server's in the same bucket stays; its own beyond two go.
    let other = "20200101-000000-0123456789abcdef.backup";
    std::fs::write(bucket.path().join("backups").join(other), "x").unwrap();
    for _ in 0..2 {
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await; // names are by the second
        assert_eq!(s.call("POST", &admin).await.0, StatusCode::OK);
    }
    let (_, v) = s.call("GET", &admin).await;
    let names: Vec<&str> = v["backups"].as_array().unwrap().iter().map(|b| b["name"].as_str().unwrap()).collect();
    assert_eq!(names.len(), 3, "{names:?}");
    assert!(!names.contains(&first.as_str()));
    assert_eq!((names[2], &v["backups"][2]["current_key"]), (other, &false.into()));
    assert_eq!((&v["key_saved"], &v["same_machine"]), (&true.into(), &true.into()));
    assert_eq!(event::Entity::find().filter(event::Column::Action.eq("backup")).count(&s.db).await.unwrap(), 2);

    // The bucket fails: said so, and again until one works.
    std::fs::remove_dir_all(bucket.path().join("backups")).unwrap();
    std::fs::write(bucket.path().join("backups"), "in the way").unwrap();
    let (code, v) = s.call("POST", &admin).await;
    assert_eq!(code, StatusCode::SERVICE_UNAVAILABLE);
    assert!(v["error"].as_str().unwrap().contains("the backup failed"), "{v}");
    std::fs::remove_file(bucket.path().join("backups")).unwrap();
    let (_, v) = s.call("GET", &admin).await;
    assert!(v["last_error"].is_string() && !v["last_at"].is_null(), "{v}");
    let (_, v) = s.call("POST", &admin).await;
    assert!(v["last_error"].is_null(), "{v}");
}

#[tokio::test]
async fn a_new_server_takes_over_from_a_backup() {
    let (old_dir, new_dir, bucket) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let old = server(old_dir.path(), bucket.path()).await;
    let token = old.user("admin@example.com", true).await;
    let main = old.state.nodes.create(None, CreateNode { name: "old-machine".into(), allow_http: true }).await.unwrap();
    old.state.nodes.mark_main(&main.token).await.unwrap();
    let now = chrono::Utc::now();
    let admin = user::Entity::find().one(&old.db).await.unwrap().unwrap();
    let signed_in = session::ActiveModel {
        user_id: Set(admin.id), hash: Set("h".into()), csrf: Set("c".into()), created_at: Set(now),
        expires_at: Set(now + chrono::Duration::days(1)), ..Default::default()
    };
    signed_in.insert(&old.db).await.unwrap();
    old.state.backups.run().await.unwrap();
    old.user("later@example.com", false).await;

    // The new server has another key, a node of its own and no accounts.
    let new = server(new_dir.path(), bucket.path()).await;
    let here = new.state.nodes.create(None, CreateNode { name: "new-machine".into(), allow_http: true }).await.unwrap().token;
    new.db.clone().close().await.unwrap();
    let store = FsStore::open(bucket.path()).unwrap();
    let wrong = BackupKey::load_or_create(&new_dir.path().join("backup.key")).unwrap().0;
    assert!(api::backup::fetch(&store, "latest", &wrong).unwrap_err().contains("none of the 1 backups"));
    let key = BackupKey::from_hex(&old.state.backups.show_key().await.unwrap()).unwrap();
    let (_, data) = api::backup::fetch(&store, "latest", &key).unwrap();
    let mut damaged = data.clone();
    damaged[200] ^= 1;
    let before = read(new_dir.path().join("secret.key"));
    assert!(new.restore(&damaged, &key).run().await.is_err());
    assert_eq!(read(new_dir.path().join("secret.key")), before, "a failed restore changes nothing");
    let done = Restore { node_token: Some(here.clone()), ..new.restore(&data, &key) }.run().await.unwrap();
    assert_eq!((done.users, done.main_node.as_deref(), done.unknown_node), (1, Some("old-machine"), false));
    assert_eq!(read(new_dir.path().join("secret.key")), read(old_dir.path().join("secret.key")));
    assert_eq!(read(new_dir.path().join("backup.key")), read(old_dir.path().join("backup.key")));
    assert!(done.kept.iter().all(|f| f.exists()) && done.kept.len() >= 3, "{:?}", done.kept);

    let new = server(new_dir.path(), bucket.path()).await;
    assert_eq!(new.call("GET", &token).await.0, StatusCode::OK, "tokens still work");
    assert_eq!(new.state.nodes.mark_main(&here).await.unwrap(), "old-machine");
    assert_eq!(node::Entity::find().count(&new.db).await.unwrap(), 1);
    assert_eq!(session::Entity::find().count(&new.db).await.unwrap(), 0, "everyone signs in again");
    assert_eq!(request_log::Entity::find().count(&new.db).await.unwrap(), 0);

    // Now it has accounts: they're replaced only when asked.
    new.db.clone().close().await.unwrap();
    assert!(new.restore(&data, &key).run().await.unwrap_err().contains("--replace"));
    Restore { replace: true, ..new.restore(&data, &key) }.run().await.unwrap();
}

#[tokio::test]
async fn what_changed_since_the_daily_backup_is_restored_too() {
    let (dir, new_dir, bucket) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    // Given a server with a daily backup
    let s = server(dir.path(), bucket.path()).await;
    let backups = &s.state.backups;
    assert_eq!(backups.copy_changes(None).await.unwrap(), None, "a server without accounts copies nothing");
    s.user("admin@example.com", true).await;
    backups.run().await.unwrap();
    // (Only the right key opens the copy, and that's what is said)
    let wrong = BackupKey::load_or_create(&new_dir.path().join("other.key")).unwrap().0;
    let refused = |n: usize| api::backup::fetch(&FsStore::open(bucket.path()).unwrap(), "latest", &wrong).unwrap_err().contains(&format!("none of the {n} backups"));
    assert!(refused(1));
    // When something changes after it
    let copied = backups.copy_changes(None).await.unwrap();
    assert!(copied.is_some() && refused(2));
    s.user("bob@example.com", false).await;
    let next = backups.copy_changes(copied).await.unwrap();
    assert!(next > copied);
    let file = bucket.path().join("backups").join(format!("latest-{}.backup", key_of(&s).await.id()));
    let made = std::fs::read(&file).unwrap();
    assert_eq!(backups.copy_changes(next).await.unwrap(), next);
    assert_eq!(std::fs::read(&file).unwrap(), made, "nothing new, no new copy");
    // Then `latest` is that copy, and the list has only the daily one
    let (store, key) = (FsStore::open(bucket.path()).unwrap(), key_of(&s).await);
    assert_eq!(api::backup::list(&store).unwrap().len(), 1);
    let (name, data) = api::backup::fetch(&store, "latest", &key).unwrap();
    assert!(name.starts_with("latest-"), "{name}");
    let new = server(new_dir.path(), bucket.path()).await;
    new.db.clone().close().await.unwrap();
    assert_eq!(new.restore(&data, &key).run().await.unwrap().users, 2);
    // And a damaged copy, or one older than the daily backup, isn't used
    std::fs::write(&file, &made[..made.len() - 1]).unwrap();
    assert!(!api::backup::fetch(&store, "latest", &key).unwrap().0.starts_with("latest-"));
    std::fs::write(&file, &made).unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await; // names are by the second
    let daily = backups.run().await.unwrap();
    assert_eq!(api::backup::fetch(&store, "latest", &key).unwrap().0, daily);
}

async fn key_of(s: &Server) -> BackupKey {
    BackupKey::from_hex(&s.state.backups.show_key().await.unwrap()).unwrap()
}

#[tokio::test]
async fn a_server_that_takes_over_stops_the_one_before() {
    use api::main_server::{claim, MainServer, Place};
    let (old_dir, new_dir, bucket) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let place = |s: &Server, url: &str| MainServer::new(s.db.clone(), Arc::new(FsStore::open(bucket.path()).unwrap()), url);
    // Given a server that has the bucket since it has accounts
    let old = server(old_dir.path(), bucket.path()).await;
    let old_place = place(&old, "https://old.test");
    assert_eq!(old_place.look().await.unwrap(), Place::Main);
    assert!(!bucket.path().join("deploy-service.json").exists(), "not before it's in use");
    old.user("admin@example.com", true).await;
    assert_eq!(old_place.look().await.unwrap(), Place::Main);
    old.state.backups.run().await.unwrap();
    // When another is installed on its bucket, then the old one goes on
    let new = server(new_dir.path(), bucket.path()).await;
    assert!(matches!(place(&new, "https://new.test").look().await.unwrap(), Place::New { other } if other.contains("https://old.test")));
    assert_eq!(old_place.look().await.unwrap(), Place::Main);
    // When its backup is restored there
    new.db.clone().close().await.unwrap();
    let key = key_of(&old).await;
    let (_, data) = api::backup::fetch(&FsStore::open(bucket.path()).unwrap(), "latest", &key).unwrap();
    new.restore(&data, &key).run().await.unwrap();
    assert_eq!(old_place.look().await.unwrap(), Place::Main, "until the new one starts");
    let new = server(new_dir.path(), bucket.path()).await;
    let new_place = place(&new, "https://new.test");
    assert_eq!(new_place.look().await.unwrap(), Place::Main);
    // Then the old one is replaced, also after a restart, and the new one stays
    for _ in 0..2 {
        assert!(matches!(old_place.look().await.unwrap(), Place::Replaced { by } if by.contains("https://new.test")));
        assert_eq!(new_place.look().await.unwrap(), Place::Main);
    }
    // And it can take the bucket back
    claim(&old.db).await.unwrap();
    assert_eq!(old_place.look().await.unwrap(), Place::Main);
    assert!(matches!(new_place.look().await.unwrap(), Place::Replaced { .. }));
}
