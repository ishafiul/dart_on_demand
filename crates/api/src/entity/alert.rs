use sea_orm::entity::prelude::*;

/// A problem that people were told about (see `crate::alerts`).
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "alerts")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    /// What it is about, the same each time it comes back: `crash:shop-k3f9x2`.
    pub problem: String,
    /// Whose it is; None: the server's, for its admins.
    pub team_id: Option<i64>,
    pub kind: String,
    /// The app's id.
    pub app: Option<String>,
    pub title: String,
    pub detail: String,
    pub started_at: DateTimeUtc,
    /// When it was last found.
    pub seen_at: DateTimeUtc,
    pub ended_at: Option<DateTimeUtc>,
}

impl ActiveModelBehavior for ActiveModel {}
