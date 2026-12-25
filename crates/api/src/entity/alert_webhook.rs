use sea_orm::entity::prelude::*;

/// An address that is told about alerts.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "alert_webhooks")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    /// None: the server's own.
    pub team_id: Option<i64>,
    /// Sealed with the master key: who has it can post there.
    pub url: Vec<u8>,
    pub created_at: DateTimeUtc,
    /// The last message sent there, and why it didn't arrive.
    pub last_at: Option<DateTimeUtc>,
    pub last_error: Option<String>,
}

impl ActiveModelBehavior for ActiveModel {}
