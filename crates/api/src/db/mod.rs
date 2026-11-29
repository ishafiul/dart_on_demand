//! The database: SQLite for a self-hosted install (`DATABASE_URL`, default
//! `sqlite://.data/api.db`), Postgres later for the managed one.

pub mod migration;

use sea_orm::{ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbErr};
use sea_orm_migration::MigratorTrait;

/// Connects and brings the schema up to date.
pub async fn open(url: &str) -> Result<DatabaseConnection, DbErr> {
    if let Some(path) = url.strip_prefix("sqlite://").map(|p| p.split('?').next().unwrap_or(p)) {
        if let Some(dir) = std::path::Path::new(path).parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| DbErr::Custom(format!("{}: {e}", dir.display())))?;
        }
    }
    let mut opts = ConnectOptions::new(url.to_string());
    opts.sqlx_logging(false);
    if url.contains(":memory:") {
        opts.max_connections(1); // each connection would get its own database
    }
    let db = Database::connect(opts).await?;
    // sqlx turns on SQLite's foreign keys for every connection; WAL is kept
    // in the file and lets reads run during a write.
    if url.starts_with("sqlite:") && !url.contains(":memory:") {
        db.execute_unprepared("PRAGMA journal_mode = WAL;").await?;
    }
    migration::Migrator::up(&db, None).await?;
    Ok(db)
}
