use sea_orm::entity::prelude::*;

/// An API token. Only its sha256 is stored; `prefix` is shown in lists.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "tokens")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    pub name: String,
    #[sea_orm(unique)]
    pub hash: String,
    pub prefix: String,
    pub created_at: DateTimeUtc,
    pub last_used_at: Option<DateTimeUtc>,
    pub expires_at: Option<DateTimeUtc>,
    /// What it may do: `apps:read apps:deploy`, or `*` for everything.
    pub scopes: String,
    /// The token that made it, which it ends with; None if it was made in
    /// the console or by `dod login`.
    pub parent_id: Option<i64>,
    /// The only team it reaches; None: all of the user's.
    pub team_id: Option<i64>,
    /// The only app of that team it reaches, by its id (`shop-k3f9x2`).
    pub app: Option<String>,
    /// The repository whose workflow run got it (`github_repos`); it isn't
    /// in its user's list. None: someone made it.
    pub github_repo_id: Option<i64>,
    /// It deploys and deletes that app's previews, and changes nothing else.
    pub previews_only: bool,
}

impl ActiveModelBehavior for ActiveModel {}
