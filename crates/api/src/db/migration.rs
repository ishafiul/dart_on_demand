//! Schema migrations, applied in order on startup.

use sea_orm_migration::{prelude::*, schema::*};

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(M0001Accounts), Box::new(M0002Secrets), Box::new(M0003BrowserLogin)]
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
