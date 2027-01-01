//! The node's Postgres pool against a real database. Runs when PG_TEST_URL
//! is set, e.g. with Docker:
//!
//! ```sh
//! PGPASSWORD=$(openssl rand -hex 12)   # a throwaway database's password
//! docker run -d --name dod-pg-test -e POSTGRES_PASSWORD="$PGPASSWORD" -e POSTGRES_USER=shop \
//!   -e POSTGRES_DB=orders -p 127.0.0.1:55432:5432 postgres:17
//! PG_TEST_URL="postgres://shop:$PGPASSWORD@127.0.0.1:55432/orders?sslmode=disable" \
//!   cargo test -p pgpool --test pg_pool -- --test-threads=1
//! ```
//!
//! The channel binding test needs a database with TLS and a role `plain`
//! whose login method is cleartext (pg_hba `password`). Set PG_TLS_TEST_URL
//! to `shop`'s URL without options (see `channel_binding_needs_a_bound_login`).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use pgpool::{AppDbs, PgConfig, Postgres};
use store::settings::PostgresBinding;

fn url() -> Option<String> {
    std::env::var("PG_TEST_URL").ok().filter(|u| !u.is_empty())
}

fn config() -> PgConfig {
    PgConfig {
        listen: Some("127.0.0.1:0".into()),
        allow_private: true,
        max_connections: 10,
        idle: Duration::from_secs(300),
        wait: Duration::from_millis(500),
        ca_dir: "/etc/dod/ca".into(),
    }
}

/// A node pool serving `app` in a fresh folder; returns the app's variables.
async fn serve(pg: &Arc<Postgres>, app: &str, url: &str, max: usize) -> (pgpool::Serving, BTreeMap<String, String>, tempdir::Dir) {
    let dir = tempdir::Dir::new();
    let env = BTreeMap::from([("DB".to_string(), url.to_string())]);
    let bindings = [PostgresBinding { binding: "DB".into(), max_connections: Some(max) }];
    let dbs = AppDbs { app, bindings: &bindings, env: &env, network: true };
    let (serving, env) = pg.serve(&dbs, dir.path()).unwrap();
    (serving, env, dir)
}

/// Connects like an app would, over its Unix socket.
async fn connect_unix(env: &BTreeMap<String, String>) -> tokio_postgres::Client {
    let mut c = tokio_postgres::Config::new();
    c.host_path(&env["DB_SOCKET_DIR"]).port(5432).user(&env["DB_USER"]).dbname(&env["DB_NAME"]);
    let (client, conn) = c.connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    client
}

#[tokio::test]
async fn pools_resets_and_isolates() {
    let Some(url) = url() else { return eprintln!("PG_TEST_URL not set: skipped") };
    let pg = Arc::new(Postgres::new(config()));
    pg.listen().await.unwrap();
    let (_s, env, _d) = serve(&pg, "shop", &url, 1).await;

    // The real password never reaches the app.
    let real = pgpool::url::DbUrl::parse("DB", &url).unwrap();
    assert!(env.values().all(|v| !v.contains(&real.password)));
    assert!(env["DB"].contains("host=") && env["DB"].contains("sslmode=disable"));

    // First session: opens the connection, leaves state behind.
    let t0 = Instant::now();
    let a = connect_unix(&env).await;
    let first = t0.elapsed();
    let pid: i32 = a.query_one("select pg_backend_pid()", &[]).await.unwrap().get(0);
    let app_name: String = a.query_one("show application_name", &[]).await.unwrap().get(0);
    assert_eq!(app_name, "dod/shop");
    a.batch_execute("set search_path = nowhere; create temp table leftover(x int); begin; create table public.tx_marker(x int)")
        .await
        .unwrap();
    drop(a); // leaves inside a transaction
    tokio::time::sleep(Duration::from_millis(100)).await;

    // Second session: same server connection, nothing left of the first.
    let t0 = Instant::now();
    let b = connect_unix(&env).await;
    let pooled = t0.elapsed();
    let pid2: i32 = b.query_one("select pg_backend_pid()", &[]).await.unwrap().get(0);
    assert_eq!(pid, pid2, "the connection is reused");
    let path: String = b.query_one("show search_path", &[]).await.unwrap().get(0);
    assert_ne!(path, "nowhere");
    let temp: i64 = b.query_one("select count(*) from pg_tables where tablename = 'leftover'", &[]).await.unwrap().get(0);
    assert_eq!(temp, 0);
    // The first session's open transaction was rolled back.
    let marker: bool = b.query_one("select to_regclass('public.tx_marker') is null", &[]).await.unwrap().get(0);
    assert!(marker, "the earlier transaction was rolled back");
    eprintln!("first connection {first:?}, pooled {pooled:?}");

    // max_connections = 1: a second session at once waits, then gets an error.
    let mut c = tokio_postgres::Config::new();
    c.host_path(&env["DB_SOCKET_DIR"]).port(5432).user("x").dbname("x");
    let e = c.connect(tokio_postgres::NoTls).await.err().expect("pool busy");
    assert_eq!(e.code().map(|c| c.code()), Some("53300"), "{e}");
    drop(b);
}

#[tokio::test]
async fn tcp_needs_the_apps_password_and_pools_are_per_app() {
    let Some(url) = url() else { return eprintln!("PG_TEST_URL not set: skipped") };
    let pg = Arc::new(Postgres::new(config()));
    pg.listen().await.unwrap();
    let (_s1, shop, _d1) = serve(&pg, "shop", &url, 2).await;
    let (_s2, blog, _d2) = serve(&pg, "blog", &url, 2).await;
    assert_ne!(shop["DB_PASSWORD"], blog["DB_PASSWORD"]);

    let (client, conn) = tokio_postgres::connect(&shop["DB_TCP_URL"], tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    let name: String = client.query_one("show application_name", &[]).await.unwrap().get(0);
    assert_eq!(name, "dod/shop");
    let (client, conn) = tokio_postgres::connect(&blog["DB_TCP_URL"], tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    let name: String = client.query_one("show application_name", &[]).await.unwrap().get(0);
    assert_eq!(name, "dod/blog", "the same URL, but its own pool");

    let wrong = shop["DB_TCP_URL"].replace(&shop["DB_PASSWORD"], "guess");
    let e = tokio_postgres::connect(&wrong, tokio_postgres::NoTls).await.err().expect("refused");
    assert_eq!(e.code().map(|c| c.code()), Some("28P01"), "{e}");
}

#[tokio::test]
async fn a_new_limit_applies_to_the_same_database() {
    let Some(url) = url() else { return eprintln!("PG_TEST_URL not set: skipped") };
    let pg = Arc::new(Postgres::new(config()));
    let (_s1, env, _d1) = serve(&pg, "shop", &url, 1).await;
    let refused = || async {
        let mut c = tokio_postgres::Config::new();
        c.host_path(&env["DB_SOCKET_DIR"]).port(5432).user("x").dbname("x");
        c.connect(tokio_postgres::NoTls).await.is_err()
    };
    let a = connect_unix(&env).await;
    assert!(refused().await, "one at most");

    let (_s2, _, _d2) = serve(&pg, "shop", &url, 3).await;
    let (b, c) = (connect_unix(&env).await, connect_unix(&env).await);
    assert!(refused().await, "three at most");

    // Lowered with all in use: none is cut off, and they close as they end.
    let (_s3, _, _d3) = serve(&pg, "shop", &url, 1).await;
    let one: i32 = c.query_one("select 1", &[]).await.unwrap().get(0);
    assert_eq!(one, 1);
    drop((a, b));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(refused().await, "the third still has the only place");
    drop(c);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let _again = connect_unix(&env).await;
    assert!(refused().await);
}

#[tokio::test]
async fn cancels_a_running_query() {
    let Some(url) = url() else { return eprintln!("PG_TEST_URL not set: skipped") };
    let pg = Arc::new(Postgres::new(config()));
    let (_s, env, _d) = serve(&pg, "shop", &url, 2).await;
    let client = connect_unix(&env).await;
    let token = client.cancel_token();
    let canceller = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        // A cancel request goes in on a new connection, like psql's Ctrl-C.
        let dir = env["DB_SOCKET_DIR"].clone();
        token.cancel_query_raw(tokio::net::UnixStream::connect(format!("{dir}/.s.PGSQL.5432")).await.unwrap(), tokio_postgres::NoTls).await
    });
    let t0 = Instant::now();
    let e = client.batch_execute("select pg_sleep(10)").await.expect_err("cancelled");
    assert_eq!(e.code().map(|c| c.code()), Some("57014"), "{e}");
    assert!(t0.elapsed() < Duration::from_secs(5));
    canceller.await.unwrap().unwrap();
    // The connection is still good afterwards.
    let one: i32 = client.query_one("select 1", &[]).await.unwrap().get(0);
    assert_eq!(one, 1);
}

#[tokio::test]
async fn refuses_private_addresses_unless_allowed() {
    let Some(url) = url() else { return eprintln!("PG_TEST_URL not set: skipped") };
    let pg = Arc::new(Postgres::new(PgConfig { allow_private: false, ..config() }));
    let (_s, env, _d) = serve(&pg, "shop", &url, 2).await;
    let mut c = tokio_postgres::Config::new();
    c.host_path(&env["DB_SOCKET_DIR"]).port(5432).user("x").dbname("x");
    let e = c.connect(tokio_postgres::NoTls).await.err().expect("refused");
    let msg = e.as_db_error().map(|d| d.message().to_string()).unwrap_or_default();
    assert!(msg.contains("RUNTIME_PG_ALLOW_PRIVATE"), "{msg}");
}

#[tokio::test]
async fn channel_binding_needs_a_bound_login() {
    // E.g. postgres:17 with ssl=on, and in pg_hba.conf:
    //   hostssl all plain 0.0.0.0/0 password
    //   hostssl all all   0.0.0.0/0 scram-sha-256
    let Some(base) = std::env::var("PG_TLS_TEST_URL").ok().filter(|u| !u.is_empty()) else {
        return eprintln!("PG_TLS_TEST_URL not set: skipped");
    };
    let pg = Arc::new(Postgres::new(config()));
    pg.listen().await.unwrap();
    let query = |env: BTreeMap<String, String>| async move {
        let mut c = tokio_postgres::Config::new();
        c.host_path(&env["DB_SOCKET_DIR"]).port(5432).user(&env["DB_USER"]).dbname(&env["DB_NAME"]);
        let (client, conn) = c.connect(tokio_postgres::NoTls).await.map_err(|e| format!("{e:?}"))?;
        tokio::spawn(conn);
        client.query_one("select 1", &[]).await.map(|r| r.get::<_, i32>(0)).map_err(|e| format!("{e:?}"))
    };

    // Neon's form: TLS without checking the certificate, and a bound login.
    let (_s, env, _d) = serve(&pg, "bound", &format!("{base}?sslmode=require&channel_binding=require"), 2).await;
    assert_eq!(query(env).await, Ok(1));
    let (_s, env, _d) = serve(&pg, "prefer", &format!("{base}?sslmode=require"), 2).await;
    assert_eq!(query(env).await, Ok(1), "binds when it can, by default");

    // A server that takes a password without SCRAM can't prove the
    // connection is the one it logged in on: refused with require only.
    let plain = base.replacen("://shop:", "://plain:", 1);
    let (_s, env, _d) = serve(&pg, "plain", &format!("{plain}?sslmode=require&channel_binding=require"), 2).await;
    let err = query(env).await.unwrap_err();
    assert!(err.contains("without SCRAM channel binding"), "{err}");
    let (_s, env, _d) = serve(&pg, "plain2", &format!("{plain}?sslmode=require"), 2).await;
    assert_eq!(query(env).await, Ok(1));
}

/// A temporary folder with a short path (Unix socket paths are limited).
mod tempdir {
    pub struct Dir(std::path::PathBuf);

    impl Dir {
        pub fn new() -> Dir {
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let p = std::path::PathBuf::from(format!("/tmp/pgt-{}-{n}", std::process::id()));
            std::fs::create_dir_all(&p).unwrap();
            Dir(p)
        }

        pub fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
