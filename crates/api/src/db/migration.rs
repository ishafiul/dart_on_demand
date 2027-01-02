//! Schema migrations, applied in order on startup.

use sea_orm_migration::{prelude::*, schema::*};

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(M0001Accounts), Box::new(M0002Secrets), Box::new(M0003BrowserLogin), Box::new(M0004AppMinutes), Box::new(M0005RequestLogs), Box::new(M0006AppUsage), Box::new(M0007AssetBundles), Box::new(M0008LibBundles), Box::new(M0009NodePause), Box::new(M0010NodeMain), Box::new(M0011Settings), Box::new(M0012AppLabels), Box::new(M0013FirstTokens), Box::new(M0014Makers), Box::new(M0015ReportOnce), Box::new(M0016AppOutput), Box::new(M0017UnusedFiles), Box::new(M0018AppDomains), Box::new(M0019TeamQuotas), Box::new(M0020TokenReach), Box::new(M0021SessionDevices), Box::new(M0022TwoStep), Box::new(M0023EmailChanges), Box::new(M0024Identities), Box::new(M0025TeamEvents), Box::new(M0026Alerts), Box::new(M0027LogDrains), Box::new(M0028Previews), Box::new(M0029AppCounts), Box::new(M0030NodeLinks), Box::new(M0031GithubRepos), Box::new(M0032GithubBuild)]
    }
}

/// Users, teams, tokens, apps, builds and the audit log.
pub struct M0001Accounts;

// Named by hand: the derive names a migration after its module, and these
// share one.
impl MigrationName for M0001Accounts {
    fn name(&self) -> &str {
        "m0001_accounts"
    }
}

fn fk(from: &str, col: &str, to: &str) -> ForeignKeyCreateStatement {
    ForeignKey::create()
        .from(from.to_string(), col.to_string())
        .to(to.to_string(), "id")
        .on_delete(ForeignKeyAction::Cascade)
        .to_owned()
}

#[async_trait::async_trait]
impl MigrationTrait for M0001Accounts {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table("users")
                .col(big_pk_auto("id"))
                .col(string_uniq("email"))
                .col(boolean("admin").default(false))
                .col(timestamp_with_time_zone("created_at"))
                .to_owned(),
        )
        .await?;
        m.create_table(
            Table::create()
                .table("teams")
                .col(big_pk_auto("id"))
                .col(string_uniq("name"))
                .col(timestamp_with_time_zone("created_at"))
                .to_owned(),
        )
        .await?;
        m.create_table(
            Table::create()
                .table("members")
                .col(big_integer("team_id"))
                .col(big_integer("user_id"))
                .col(string("role"))
                .col(timestamp_with_time_zone("created_at"))
                .primary_key(Index::create().col("team_id").col("user_id"))
                .foreign_key(&mut fk("members", "team_id", "teams"))
                .foreign_key(&mut fk("members", "user_id", "users"))
                .to_owned(),
        )
        .await?;
        m.create_table(
            Table::create()
                .table("tokens")
                .col(big_pk_auto("id"))
                .col(big_integer("user_id"))
                .col(string("name"))
                .col(string_uniq("hash"))
                .col(string("prefix"))
                .col(timestamp_with_time_zone("created_at"))
                .col(timestamp_with_time_zone_null("last_used_at"))
                .col(timestamp_with_time_zone_null("expires_at"))
                .foreign_key(&mut fk("tokens", "user_id", "users"))
                .to_owned(),
        )
        .await?;
        m.create_table(
            Table::create()
                .table("apps")
                .col(big_pk_auto("id"))
                .col(string_uniq("name"))
                .col(big_integer("team_id"))
                .col(timestamp_with_time_zone("created_at"))
                .foreign_key(&mut fk("apps", "team_id", "teams"))
                .to_owned(),
        )
        .await?;
        m.create_table(
            Table::create()
                .table("builds")
                .col(big_pk_auto("id"))
                .col(big_integer("team_id"))
                .col(string("sha256"))
                .col(big_integer("size"))
                .col(string("dart"))
                .col(string("target"))
                .col(timestamp_with_time_zone("created_at"))
                .foreign_key(&mut fk("builds", "team_id", "teams"))
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create().name("builds_team_sha").table("builds").col("team_id").col("sha256").unique().to_owned(),
        )
        .await?;
        m.create_table(
            Table::create()
                .table("events")
                .col(big_pk_auto("id"))
                .col(timestamp_with_time_zone("at"))
                .col(big_integer_null("user_id"))
                .col(big_integer_null("team_id"))
                .col(string_null("app"))
                .col(string("action"))
                .col(text("detail"))
                .to_owned(),
        )
        .await?;
        m.create_index(Index::create().name("events_app").table("events").col("app").col("at").to_owned()).await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        for t in ["events", "builds", "apps", "tokens", "members", "teams", "users"] {
            m.drop_table(Table::drop().table(t).to_owned()).await?;
        }
        Ok(())
    }
}

/// Encrypted app secrets, their keys, and the nodes that may read them.
pub struct M0002Secrets;

impl MigrationName for M0002Secrets {
    fn name(&self) -> &str {
        "m0002_secrets"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0002Secrets {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(Table::alter().table("apps").add_column(big_integer("secrets_rev").default(0)).to_owned()).await?;
        m.create_table(
            Table::create()
                .table("app_keys")
                .col(big_integer("app_id").primary_key())
                .col(binary("wrapped"))
                .col(timestamp_with_time_zone("created_at"))
                .foreign_key(&mut fk("app_keys", "app_id", "apps"))
                .to_owned(),
        )
        .await?;
        m.create_table(
            Table::create()
                .table("secrets")
                .col(big_pk_auto("id"))
                .col(big_integer("app_id"))
                .col(string("name"))
                .col(binary("sealed"))
                .col(timestamp_with_time_zone("updated_at"))
                .col(big_integer_null("updated_by"))
                .foreign_key(&mut fk("secrets", "app_id", "apps"))
                .to_owned(),
        )
        .await?;
        m.create_index(Index::create().name("secrets_app_name").table("secrets").col("app_id").col("name").unique().to_owned())
            .await?;
        m.create_table(
            Table::create()
                .table("nodes")
                .col(big_pk_auto("id"))
                .col(string_uniq("name"))
                .col(string_uniq("hash"))
                .col(timestamp_with_time_zone("created_at"))
                .col(timestamp_with_time_zone_null("last_seen_at"))
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        for t in ["nodes", "secrets", "app_keys"] {
            m.drop_table(Table::drop().table(t).to_owned()).await?;
        }
        m.alter_table(Table::alter().table("apps").drop_column("secrets_rev").to_owned()).await
    }
}

/// Passwords, scoped tokens, browser sessions, invites and login codes.
pub struct M0003BrowserLogin;

impl MigrationName for M0003BrowserLogin {
    fn name(&self) -> &str {
        "m0003_browser_login"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0003BrowserLogin {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(Table::alter().table("users").add_column(string_null("password_hash")).to_owned()).await?;
        m.alter_table(Table::alter().table("tokens").add_column(string("scopes").default("*")).to_owned()).await?;
        m.create_table(
            Table::create()
                .table("sessions")
                .col(big_pk_auto("id"))
                .col(big_integer("user_id"))
                .col(string_uniq("hash"))
                .col(string("csrf"))
                .col(timestamp_with_time_zone("created_at"))
                .col(timestamp_with_time_zone("expires_at"))
                .foreign_key(&mut fk("sessions", "user_id", "users"))
                .to_owned(),
        )
        .await?;
        m.create_table(
            Table::create()
                .table("invites")
                .col(big_pk_auto("id"))
                .col(big_integer("user_id"))
                .col(string_uniq("hash"))
                .col(timestamp_with_time_zone("created_at"))
                .col(timestamp_with_time_zone("expires_at"))
                .col(timestamp_with_time_zone_null("used_at"))
                .foreign_key(&mut fk("invites", "user_id", "users"))
                .to_owned(),
        )
        .await?;
        m.create_table(
            Table::create()
                .table("oauth_codes")
                .col(big_pk_auto("id"))
                .col(big_integer("user_id"))
                .col(string_uniq("hash"))
                .col(string("challenge"))
                .col(string("redirect_uri"))
                .col(string("scopes"))
                .col(string("device"))
                .col(timestamp_with_time_zone("created_at"))
                .col(timestamp_with_time_zone("expires_at"))
                .col(timestamp_with_time_zone_null("used_at"))
                .foreign_key(&mut fk("oauth_codes", "user_id", "users"))
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        for t in ["oauth_codes", "invites", "sessions"] {
            m.drop_table(Table::drop().table(t).to_owned()).await?;
        }
        m.alter_table(Table::alter().table("tokens").drop_column("scopes").to_owned()).await?;
        m.alter_table(Table::alter().table("users").drop_column("password_hash").to_owned()).await
    }
}

/// Per-minute request summaries from the nodes, for the console's analytics.
pub struct M0004AppMinutes;

impl MigrationName for M0004AppMinutes {
    fn name(&self) -> &str {
        "m0004_app_minutes"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0004AppMinutes {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table("app_minutes")
                .col(big_pk_auto("id"))
                .col(string("app"))
                .col(string("node"))
                .col(big_integer("minute"))
                .col(big_integer("requests"))
                .col(big_integer("s2xx"))
                .col(big_integer("s3xx"))
                .col(big_integer("s4xx"))
                .col(big_integer("s5xx"))
                .col(big_integer("cold_starts"))
                .col(big_integer("cpu_micros"))
                .col(big_integer("cpu_samples"))
                .col(text("latency"))
                .col(text("paths"))
                .col(big_integer("other_paths"))
                .to_owned(),
        )
        .await?;
        m.create_index(Index::create().name("app_minutes_app_minute").table("app_minutes").col("app").col("minute").to_owned())
            .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table("app_minutes").to_owned()).await
    }
}

/// The request log: every request, without headers, for 7 days.
pub struct M0005RequestLogs;

impl MigrationName for M0005RequestLogs {
    fn name(&self) -> &str {
        "m0005_request_logs"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0005RequestLogs {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table("request_logs")
                .col(big_pk_auto("id"))
                .col(string("request_id"))
                .col(string("app"))
                .col(string("node"))
                .col(big_integer("at"))
                .col(string("method"))
                .col(text("path"))
                .col(integer("status"))
                .col(big_integer("micros"))
                .col(big_integer_null("cpu_micros"))
                .col(big_integer_null("mem_bytes"))
                .col(string("note"))
                .col(string_null("client_ip"))
                .col(string_null("http_version"))
                .col(string_null("host"))
                .col(text_null("user_agent"))
                .col(text_null("referer"))
                .col(string_null("country"))
                .col(big_integer_null("request_bytes"))
                .col(big_integer("response_bytes"))
                .col(string_null("content_type"))
                .to_owned(),
        )
        .await?;
        m.create_index(Index::create().name("request_logs_app_id").table("request_logs").col("app").col("id").to_owned()).await?;
        m.create_index(Index::create().name("request_logs_at").table("request_logs").col("at").to_owned()).await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table("request_logs").to_owned()).await
    }
}

/// CPU and memory of each app per minute, sampled while it runs.
pub struct M0006AppUsage;

impl MigrationName for M0006AppUsage {
    fn name(&self) -> &str {
        "m0006_app_usage"
    }
}

const USAGE_COLUMNS: [&str; 5] = ["samples", "cpu_centi_sum", "cpu_centi_max", "mem_sum", "mem_max"];

#[async_trait::async_trait]
impl MigrationTrait for M0006AppUsage {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        // One column per statement: SQLite adds one at a time.
        for c in USAGE_COLUMNS {
            m.alter_table(Table::alter().table("app_minutes").add_column(big_integer(c).default(0)).to_owned()).await?;
        }
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        for c in USAGE_COLUMNS {
            m.alter_table(Table::alter().table("app_minutes").drop_column(c).to_owned()).await?;
        }
        Ok(())
    }
}

/// Bundles of static files a team uploaded (`store::assets`). Like builds:
/// stored once by hash in the bucket, deployed only by the team that
/// uploaded them.
pub struct M0007AssetBundles;

impl MigrationName for M0007AssetBundles {
    fn name(&self) -> &str {
        "m0007_asset_bundles"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0007AssetBundles {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table("asset_bundles")
                .col(big_pk_auto("id"))
                .col(big_integer("team_id"))
                .col(string("sha256"))
                .col(big_integer("size"))
                .col(big_integer("files"))
                .col(timestamp_with_time_zone("created_at"))
                .foreign_key(&mut fk("asset_bundles", "team_id", "teams"))
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create().name("asset_bundles_team_sha").table("asset_bundles").col("team_id").col("sha256").unique().to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table("asset_bundles").to_owned()).await
    }
}

/// Bundles of native libraries a team uploaded with its builds (what the
/// packages' build hooks made). Stored and checked like static files.
pub struct M0008LibBundles;

impl MigrationName for M0008LibBundles {
    fn name(&self) -> &str {
        "m0008_lib_bundles"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0008LibBundles {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table("lib_bundles")
                .col(big_pk_auto("id"))
                .col(big_integer("team_id"))
                .col(string("sha256"))
                .col(big_integer("size"))
                .col(big_integer("files"))
                .col(timestamp_with_time_zone("created_at"))
                .foreign_key(&mut fk("lib_bundles", "team_id", "teams"))
                .to_owned(),
        )
        .await?;
        m.create_index(Index::create().name("lib_bundles_team_sha").table("lib_bundles").col("team_id").col("sha256").unique().to_owned())
            .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table("lib_bundles").to_owned()).await
    }
}

/// A node an admin paused: it stops its apps and serves none until resumed.
pub struct M0009NodePause;

impl MigrationName for M0009NodePause {
    fn name(&self) -> &str {
        "m0009_node_pause"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0009NodePause {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(Table::alter().table("nodes").add_column(boolean("paused").default(false)).to_owned()).await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(Table::alter().table("nodes").drop_column("paused").to_owned()).await
    }
}

/// The node on the deploy service's own machine, which can't be paused or
/// removed from the console.
pub struct M0010NodeMain;

impl MigrationName for M0010NodeMain {
    fn name(&self) -> &str {
        "m0010_node_main"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0010NodeMain {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(Table::alter().table("nodes").add_column(boolean("main").default(false)).to_owned()).await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(Table::alter().table("nodes").drop_column("main").to_owned()).await
    }
}

/// Server settings an admin changes in the console (its domains).
pub struct M0011Settings;

impl MigrationName for M0011Settings {
    fn name(&self) -> &str {
        "m0011_settings"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0011Settings {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table("settings")
                .col(string("key").primary_key())
                .col(text("value"))
                .col(timestamp_with_time_zone("updated_at"))
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table("settings").to_owned()).await
    }
}

/// Each app's name in its team (`label`), apart from its id (`name`): the
/// id is its address and is unique on the server, the label only in its
/// team. Apps from before keep their name as both.
pub struct M0012AppLabels;

impl MigrationName for M0012AppLabels {
    fn name(&self) -> &str {
        "m0012_app_labels"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0012AppLabels {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(Table::alter().table("apps").add_column(string("label").default("")).to_owned()).await?;
        m.get_connection().execute_unprepared("UPDATE apps SET label = name").await?;
        m.create_index(
            Index::create().name("apps_team_label").table("apps").col("team_id").col("label").unique().to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_index(Index::drop().name("apps_team_label").table("apps").to_owned()).await?;
        m.alter_table(Table::alter().table("apps").drop_column("label").to_owned()).await
    }
}

/// Accounts used to come with a token that never expires and that the admin
/// who made the account saw. The ones nobody used go.
pub struct M0013FirstTokens;

impl MigrationName for M0013FirstTokens {
    fn name(&self) -> &str {
        "m0013_first_tokens"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0013FirstTokens {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        let unused = "DELETE FROM tokens WHERE name = 'first token' AND last_used_at IS NULL";
        m.get_connection().execute_unprepared(unused).await.map(|_| ())
    }

    async fn down(&self, _: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}

/// Who made each token, node and password link, so they can end with their
/// maker; and memberships that wait until the person accepts.
pub struct M0014Makers;

impl MigrationName for M0014Makers {
    fn name(&self) -> &str {
        "m0014_makers"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0014Makers {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(Table::alter().table("tokens").add_column(big_integer_null("parent_id")).to_owned()).await?;
        m.alter_table(Table::alter().table("nodes").add_column(big_integer_null("created_by")).to_owned()).await?;
        m.alter_table(Table::alter().table("invites").add_column(big_integer_null("created_by")).to_owned()).await?;
        m.alter_table(Table::alter().table("members").add_column(boolean("pending").default(false)).to_owned()).await?;
        // The audit log knows who added the nodes there are.
        let makers = "UPDATE nodes SET created_by = (SELECT e.user_id FROM events e \
                      WHERE e.action = 'node.create' AND e.detail = nodes.name ORDER BY e.id DESC LIMIT 1)";
        m.get_connection().execute_unprepared(makers).await.map(|_| ())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        for (table, column) in [("tokens", "parent_id"), ("nodes", "created_by"), ("invites", "created_by"), ("members", "pending")] {
            m.alter_table(Table::alter().table(table).drop_column(column).to_owned()).await?;
        }
        Ok(())
    }
}

/// Request log rows and per-minute summaries are stored once, even if a node
/// sends them again. Rows from before that were stored twice go; summaries
/// from before have no id to tell.
pub struct M0015ReportOnce;

impl MigrationName for M0015ReportOnce {
    fn name(&self) -> &str {
        "m0015_report_once"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0015ReportOnce {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(Table::alter().table("app_minutes").add_column(string("report_id").default("")).to_owned()).await?;
        let db = m.get_connection();
        for sql in [
            "DELETE FROM request_logs WHERE request_id <> '' AND id NOT IN \
             (SELECT MIN(id) FROM request_logs GROUP BY node, request_id)",
            "CREATE UNIQUE INDEX request_logs_once ON request_logs (request_id, node) WHERE request_id <> ''",
            "CREATE UNIQUE INDEX app_minutes_once ON app_minutes (report_id, node) WHERE report_id <> ''",
        ] {
            db.execute_unprepared(sql).await?;
        }
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        for sql in ["DROP INDEX request_logs_once", "DROP INDEX app_minutes_once"] {
            m.get_connection().execute_unprepared(sql).await?;
        }
        m.alter_table(Table::alter().table("app_minutes").drop_column("report_id").to_owned()).await
    }
}

/// What apps print, and what nodes say about them.
pub struct M0016AppOutput;

impl MigrationName for M0016AppOutput {
    fn name(&self) -> &str {
        "m0016_app_output"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0016AppOutput {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table("app_output")
                .col(big_pk_auto("id"))
                .col(string("line_id"))
                .col(string("app"))
                .col(string("node"))
                .col(big_integer("at"))
                .col(string("kind"))
                .col(text("text"))
                .to_owned(),
        )
        .await?;
        m.create_index(Index::create().name("app_output_app_id").table("app_output").col("app").col("id").to_owned()).await?;
        m.create_index(Index::create().name("app_output_at").table("app_output").col("at").to_owned()).await?;
        m.create_index(Index::create().name("app_output_once").table("app_output").col("line_id").col("node").unique().to_owned()).await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table("app_output").to_owned()).await
    }
}

/// Files in the bucket that no version uses, and since when.
pub struct M0017UnusedFiles;

impl MigrationName for M0017UnusedFiles {
    fn name(&self) -> &str {
        "m0017_unused_files"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0017UnusedFiles {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create().table("unused_files").col(string("key").primary_key()).col(timestamp_with_time_zone("since")).to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table("unused_files").to_owned()).await
    }
}

/// Apps' own domains.
pub struct M0018AppDomains;

impl MigrationName for M0018AppDomains {
    fn name(&self) -> &str {
        "m0018_app_domains"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0018AppDomains {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table("app_domains")
                .col(big_pk_auto("id"))
                .col(big_integer("app_id"))
                .col(string("domain"))
                .col(string("code"))
                .col(boolean("checked").default(false))
                .col(boolean("main").default(false))
                .col(timestamp_with_time_zone("created_at"))
                .foreign_key(&mut fk("app_domains", "app_id", "apps"))
                .to_owned(),
        )
        .await?;
        m.create_index(Index::create().name("app_domains_app").table("app_domains").col("app_id").col("domain").unique().to_owned()).await?;
        // Several apps may ask for a domain, one can have it.
        let once = "CREATE UNIQUE INDEX app_domains_once ON app_domains (domain) WHERE checked = 1";
        m.get_connection().execute_unprepared(once).await.map(|_| ())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table("app_domains").to_owned()).await
    }
}

/// Teams' quotas, and what apps store and write.
pub struct M0019TeamQuotas;

impl MigrationName for M0019TeamQuotas {
    fn name(&self) -> &str {
        "m0019_team_quotas"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0019TeamQuotas {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        // No foreign key: 0 is the default for every team.
        let mut quotas = Table::create().table("team_quotas").col(big_integer("team_id").primary_key()).to_owned();
        for col in ["apps", "memory_mb", "builds_mb", "stored_mb", "kv_writes"] {
            quotas.col(big_integer_null(col));
        }
        m.create_table(quotas).await?;
        m.create_table(
            Table::create()
                .table("app_usage")
                .col(big_integer("app_id").primary_key())
                .col(big_integer("stored_bytes"))
                .col(big_integer("kv_writes"))
                .col(string("month"))
                .foreign_key(&mut fk("app_usage", "app_id", "apps"))
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table("app_usage").to_owned()).await?;
        m.drop_table(Table::drop().table("team_quotas").to_owned()).await
    }
}

/// Tokens for one team or one app.
pub struct M0020TokenReach;

impl MigrationName for M0020TokenReach {
    fn name(&self) -> &str {
        "m0020_token_reach"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0020TokenReach {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(Table::alter().table("tokens").add_column(big_integer_null("team_id")).to_owned()).await?;
        m.alter_table(Table::alter().table("tokens").add_column(string_null("app")).to_owned()).await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(Table::alter().table("tokens").drop_column("app").to_owned()).await?;
        m.alter_table(Table::alter().table("tokens").drop_column("team_id").to_owned()).await
    }
}

/// Where each session was signed in, and when it was last used.
pub struct M0021SessionDevices;

impl MigrationName for M0021SessionDevices {
    fn name(&self) -> &str {
        "m0021_session_devices"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0021SessionDevices {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        for col in [string_null("ip"), string_null("agent"), timestamp_with_time_zone_null("seen_at")] {
            m.alter_table(Table::alter().table("sessions").add_column(col).to_owned()).await?;
        }
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        for col in ["seen_at", "agent", "ip"] {
            m.alter_table(Table::alter().table("sessions").drop_column(col).to_owned()).await?;
        }
        Ok(())
    }
}

/// Two-step sign-in: accounts' authenticator apps and recovery codes.
pub struct M0022TwoStep;

impl MigrationName for M0022TwoStep {
    fn name(&self) -> &str {
        "m0022_two_step"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0022TwoStep {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table("two_step")
                .col(big_integer("user_id").primary_key())
                .col(blob("secret"))
                .col(timestamp_with_time_zone_null("on_at"))
                .col(big_integer("last_step"))
                .foreign_key(&mut fk("two_step", "user_id", "users"))
                .to_owned(),
        )
        .await?;
        m.create_table(
            Table::create()
                .table("recovery_codes")
                .col(pk_auto("id"))
                .col(big_integer("user_id"))
                .col(string("hash"))
                .foreign_key(&mut fk("recovery_codes", "user_id", "users"))
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table("recovery_codes").to_owned()).await?;
        m.drop_table(Table::drop().table("two_step").to_owned()).await
    }
}

/// New email addresses waiting for their link to be opened.
pub struct M0023EmailChanges;

impl MigrationName for M0023EmailChanges {
    fn name(&self) -> &str {
        "m0023_email_changes"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0023EmailChanges {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table("email_changes")
                .col(big_integer("user_id").primary_key())
                .col(string("email"))
                .col(string_uniq("hash"))
                .col(timestamp_with_time_zone("expires_at"))
                .foreign_key(&mut fk("email_changes", "user_id", "users"))
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table("email_changes").to_owned()).await
    }
}

/// Accounts at other services that sign in to one here.
pub struct M0024Identities;

impl MigrationName for M0024Identities {
    fn name(&self) -> &str {
        "m0024_identities"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0024Identities {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table("identities")
                .col(pk_auto("id"))
                .col(big_integer("user_id"))
                .col(string("issuer"))
                .col(string("subject"))
                .col(string("label"))
                .col(timestamp_with_time_zone("created_at"))
                .foreign_key(&mut fk("identities", "user_id", "users"))
                .to_owned(),
        )
        .await?;
        for (name, col) in [("idx_identities_who", "subject"), ("idx_identities_user", "user_id")] {
            let index = Index::create().name(name).table("identities").col("issuer").col(col).unique().to_owned();
            m.create_index(index).await?;
        }
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table("identities").to_owned()).await
    }
}

/// For a team's audit log.
pub struct M0025TeamEvents;

impl MigrationName for M0025TeamEvents {
    fn name(&self) -> &str {
        "m0025_team_events"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0025TeamEvents {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_index(Index::create().name("events_team").table("events").col("team_id").col("id").to_owned()).await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_index(Index::drop().name("events_team").table("events").to_owned()).await
    }
}

/// Problems people are told about, and where.
pub struct M0026Alerts;

impl MigrationName for M0026Alerts {
    fn name(&self) -> &str {
        "m0026_alerts"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0026Alerts {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table("alerts")
                .col(big_pk_auto("id"))
                .col(string("problem"))
                .col(big_integer_null("team_id"))
                .col(string("kind"))
                .col(string_null("app"))
                .col(string("title"))
                .col(string("detail"))
                .col(timestamp_with_time_zone("started_at"))
                .col(timestamp_with_time_zone("seen_at"))
                .col(timestamp_with_time_zone_null("ended_at"))
                .foreign_key(&mut fk("alerts", "team_id", "teams"))
                .to_owned(),
        )
        .await?;
        m.create_index(Index::create().name("alerts_team").table("alerts").col("team_id").col("id").to_owned()).await?;
        m.create_index(Index::create().name("alerts_ended").table("alerts").col("ended_at").to_owned()).await?;
        m.create_table(
            Table::create()
                .table("alert_webhooks")
                .col(big_pk_auto("id"))
                .col(big_integer_null("team_id"))
                .col(binary("url"))
                .col(timestamp_with_time_zone("created_at"))
                .col(timestamp_with_time_zone_null("last_at"))
                .col(string_null("last_error"))
                .foreign_key(&mut fk("alert_webhooks", "team_id", "teams"))
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table("alert_webhooks").to_owned()).await?;
        m.drop_table(Table::drop().table("alerts").to_owned()).await
    }
}

/// Other services that logs are sent to.
pub struct M0027LogDrains;

impl MigrationName for M0027LogDrains {
    fn name(&self) -> &str {
        "m0027_log_drains"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0027LogDrains {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table("log_drains")
                .col(big_pk_auto("id"))
                .col(big_integer_null("team_id"))
                .col(string("format"))
                .col(binary("target"))
                .col(boolean("output"))
                .col(boolean("requests"))
                .col(big_integer("output_id"))
                .col(big_integer("request_id"))
                .col(timestamp_with_time_zone("created_at"))
                .col(timestamp_with_time_zone_null("sent_at"))
                .col(timestamp_with_time_zone_null("failing_since"))
                .col(string_null("error"))
                .foreign_key(&mut fk("log_drains", "team_id", "teams"))
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table("log_drains").to_owned()).await
    }
}

/// Previews: apps that try a version of another app for a while, and env
/// variables for them.
pub struct M0028Previews;

impl MigrationName for M0028Previews {
    fn name(&self) -> &str {
        "m0028_previews"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0028Previews {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        // One column at a time: SQLite takes no more.
        m.alter_table(Table::alter().table("apps").add_column(big_integer_null("preview_of")).to_owned()).await?;
        m.alter_table(Table::alter().table("apps").add_column(string_null("preview_name")).to_owned()).await?;
        m.alter_table(Table::alter().table("apps").add_column(boolean("shared_data").default(false)).to_owned()).await?;
        m.alter_table(Table::alter().table("apps").add_column(timestamp_with_time_zone_null("expires_at")).to_owned()).await?;
        m.create_index(Index::create().name("apps_preview").table("apps").col("preview_of").col("preview_name").unique().to_owned()).await?;
        m.create_table(
            Table::create()
                .table("preview_vars")
                .col(big_pk_auto("id"))
                .col(big_integer("app_id"))
                .col(string("name"))
                .col(binary("sealed"))
                .col(timestamp_with_time_zone("updated_at"))
                .col(big_integer_null("updated_by"))
                .foreign_key(&mut fk("preview_vars", "app_id", "apps"))
                .to_owned(),
        )
        .await?;
        m.create_index(Index::create().name("preview_vars_app_name").table("preview_vars").col("app_id").col("name").unique().to_owned()).await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table("preview_vars").to_owned()).await?;
        m.drop_index(Index::drop().name("apps_preview").table("apps").to_owned()).await?;
        for column in ["preview_of", "preview_name", "shared_data", "expires_at"] {
            m.alter_table(Table::alter().table("apps").drop_column(column).to_owned()).await?;
        }
        Ok(())
    }
}

/// Each app's counts over the nodes' restarts.
pub struct M0029AppCounts;

impl MigrationName for M0029AppCounts {
    fn name(&self) -> &str {
        "m0029_app_counts"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0029AppCounts {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table("app_counts")
                .col(string("app"))
                .col(string("node"))
                .col(big_integer("requests"))
                .col(big_integer("starts"))
                .col(big_integer("crashes"))
                .col(big_integer("early_stops"))
                .col(big_integer_null("last_request_at"))
                .col(string("run"))
                .col(big_integer("run_requests"))
                .col(big_integer("run_starts"))
                .col(big_integer("run_crashes"))
                .col(big_integer("run_early_stops"))
                .primary_key(Index::create().col("app").col("node"))
                .to_owned(),
        )
        .await?;
        // The counts begin with what the stored minutes have (a week).
        let begin = format!(
            "INSERT INTO app_counts (app, node, requests, starts, crashes, early_stops, last_request_at, run, run_requests, run_starts, run_crashes, run_early_stops) \
             SELECT app, node, CAST(SUM(requests) AS BIGINT), CAST(SUM(cold_starts) AS BIGINT), 0, 0, MAX(minute) * 1000, '{}', 0, 0, 0, 0 \
             FROM app_minutes WHERE requests > 0 GROUP BY app, node",
            crate::live::FROM_MINUTES
        );
        m.get_connection().execute_unprepared(&begin).await.map(|_| ())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table("app_counts").to_owned()).await
    }
}

/// How nodes reach each other, and the nodes that were removed.
pub struct M0030NodeLinks;

impl MigrationName for M0030NodeLinks {
    fn name(&self) -> &str {
        "m0030_node_links"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0030NodeLinks {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        for column in ["kv_node", "peer_key", "peer_address"] {
            m.alter_table(Table::alter().table("nodes").add_column(string_null(column)).to_owned()).await?;
        }
        m.create_table(
            Table::create()
                .table("removed_nodes")
                .col(string("hash").primary_key())
                .col(string_null("kv_node"))
                .col(timestamp_with_time_zone("removed_at"))
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table("removed_nodes").to_owned()).await?;
        for column in ["kv_node", "peer_key", "peer_address"] {
            m.alter_table(Table::alter().table("nodes").drop_column(column).to_owned()).await?;
        }
        Ok(())
    }
}

/// The repositories apps are deployed from, and the tokens their workflow
/// runs get.
pub struct M0031GithubRepos;

impl MigrationName for M0031GithubRepos {
    fn name(&self) -> &str {
        "m0031_github_repos"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0031GithubRepos {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table("github_repos")
                .col(big_pk_auto("id"))
                .col(big_integer_uniq("app_id"))
                .col(big_integer("repo_id"))
                .col(string("repo"))
                .col(string("branch"))
                .col(string("path"))
                .col(boolean("previews"))
                .col(string_null("pull_request"))
                .col(big_integer("user_id"))
                .col(timestamp_with_time_zone("created_at"))
                .col(timestamp_with_time_zone_null("used_at"))
                .foreign_key(&mut fk("github_repos", "app_id", "apps"))
                .foreign_key(&mut fk("github_repos", "user_id", "users"))
                .to_owned(),
        )
        .await?;
        m.create_index(Index::create().name("github_repos_repo").table("github_repos").col("repo_id").to_owned()).await?;
        m.alter_table(Table::alter().table("tokens").add_column(big_integer_null("github_repo_id")).to_owned()).await?;
        m.alter_table(Table::alter().table("tokens").add_column(boolean("previews_only").default(false)).to_owned()).await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        for column in ["github_repo_id", "previews_only"] {
            m.alter_table(Table::alter().table("tokens").drop_column(column).to_owned()).await?;
        }
        m.drop_table(Table::drop().table("github_repos").to_owned()).await
    }
}

/// What an app's workflow runs before it deploys.
pub struct M0032GithubBuild;

impl MigrationName for M0032GithubBuild {
    fn name(&self) -> &str {
        "m0032_github_build"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for M0032GithubBuild {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(Table::alter().table("github_repos").add_column(string("build").default("")).to_owned()).await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(Table::alter().table("github_repos").drop_column("build").to_owned()).await
    }
}
