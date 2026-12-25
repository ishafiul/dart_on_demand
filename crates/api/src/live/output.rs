//! What apps print, and what nodes say about them (starts, stops, crashes):
//! kept for some days, and up to a size per app.

use sea_orm::{ColumnTrait, Condition, ConnectionTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter, QueryOrder, QuerySelect, Set, Statement};

use super::model::{OutputDto, OutputLine, OutputPage};
use super::service::once;
use crate::entity::app_output::{ActiveModel, Column, Entity};
use crate::error::{ApiError, ApiResult};

/// Kept per app, whatever its age. A line counts as its text and 100 bytes.
const KEEP_BYTES: i64 = 20 << 20;

/// The kinds of lines there are; others (from newer nodes) are kept as `warn`.
const KINDS: [&str; 8] = ["out", "err", "start", "stop", "crash", "limit", "warn", "skipped"];

/// Filters for an app's output.
#[derive(Default)]
pub struct OutputQuery {
    /// Only lines before this `seq`: the older page.
    pub before: Option<i64>,
    /// Only lines after this `seq`: what's new.
    pub after: Option<i64>,
    pub limit: u64,
    /// `out`, `err`, `node` (what the node says) or `problems`.
    pub kind: Option<String>,
    pub search: Option<String>,
    pub node: Option<String>,
    /// Unix times in milliseconds.
    pub from: Option<i64>,
    pub to: Option<i64>,
}

pub async fn store(db: &DatabaseConnection, node: &str, lines: Vec<OutputDto>) -> Result<(), DbErr> {
    let rows: Vec<ActiveModel> = lines
        .into_iter()
        .map(|l| ActiveModel {
            line_id: Set(l.id),
            app: Set(l.app),
            node: Set(node.to_string()),
            at: Set(l.at as i64),
            kind: Set(KINDS.iter().find(|k| **k == l.kind).unwrap_or(&"warn").to_string()),
            text: Set(l.text),
            ..Default::default()
        })
        .collect();
    for chunk in rows.chunks(1000) {
        Entity::insert_many(chunk.to_vec()).on_conflict(once()).exec_without_returning(db).await?;
    }
    Ok(())
}

/// A page of `app`'s output, oldest line first: the newest lines, or those
/// just before or after a line.
pub async fn page(db: &DatabaseConnection, app: &str, q: OutputQuery) -> ApiResult<OutputPage> {
    let limit = q.limit.clamp(1, 1000);
    let mut find = Entity::find().filter(Column::App.eq(app));
    find = match q.kind.as_deref() {
        None => find,
        Some(k @ ("out" | "err")) => find.filter(Column::Kind.eq(k)),
        Some("node") => find.filter(Column::Kind.is_not_in(["out", "err"])),
        Some("problems") => find.filter(Column::Kind.is_in(["err", "crash", "limit", "warn"])),
        Some(other) => return Err(ApiError::BadRequest(format!("kind {other:?}: use out, err, node or problems"))),
    };
    if let Some(text) = q.search.as_deref().filter(|t| !t.is_empty()) {
        find = find.filter(Column::Text.contains(text));
    }
    let mut also = Condition::all();
    if let Some(node) = q.node {
        also = also.add(Column::Node.eq(node));
    }
    if let Some(t) = q.from {
        also = also.add(Column::At.gte(t));
    }
    if let Some(t) = q.to {
        also = also.add(Column::At.lte(t));
    }
    if let Some(id) = q.before {
        also = also.add(Column::Id.lt(id));
    }
    if let Some(id) = q.after {
        also = also.add(Column::Id.gt(id));
    }
    find = find.filter(also).limit(limit + 1);
    // After a line: the ones right after it, so none is missed.
    let forward = q.after.is_some();
    let mut rows = match forward {
        true => find.order_by_asc(Column::Id),
        false => find.order_by_desc(Column::Id),
    }
    .all(db)
    .await?;
    let more = rows.len() as u64 > limit;
    rows.truncate(limit as usize);
    if !forward {
        rows.reverse();
    }
    let lines: Vec<OutputLine> =
        rows.into_iter().map(|r| OutputLine { seq: r.id, node: r.node, at: r.at as u64, kind: r.kind, text: r.text }).collect();
    Ok(OutputPage { lines, more })
}

/// Drops lines from before `oldest` (Unix milliseconds), and each app's oldest
/// ones over [`KEEP_BYTES`].
pub async fn prune(db: &DatabaseConnection, oldest: i64) -> Result<(), DbErr> {
    prune_to(db, oldest, KEEP_BYTES).await
}

async fn prune_to(db: &DatabaseConnection, oldest: i64, keep: i64) -> Result<(), DbErr> {
    Entity::delete_many().filter(Column::At.lt(oldest)).exec(db).await?;
    let size = "SUM(LENGTH(text) + 100)";
    let apps = db
        .query_all_raw(Statement::from_sql_and_values(
            db.get_database_backend(),
            format!("SELECT app FROM app_output GROUP BY app HAVING {size} > $1"),
            [keep.into()],
        ))
        .await?;
    for row in apps {
        let app: String = row.try_get("", "app")?;
        // The newest line that no longer fits, counting from the last one.
        let over = db
            .query_one_raw(Statement::from_sql_and_values(
                db.get_database_backend(),
                format!(
                    "SELECT MAX(id) AS id FROM (SELECT id, {size} OVER (ORDER BY id DESC) AS total FROM app_output WHERE app = $1) AS t \
                     WHERE total > $2"
                ),
                [app.clone().into(), keep.into()],
            ))
            .await?;
        if let Some(id) = over.and_then(|r| r.try_get::<Option<i64>>("", "id").ok().flatten()) {
            Entity::delete_many().filter(Column::App.eq(app)).filter(Column::Id.lte(id)).exec(db).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(id: &str, app: &str, at: u64, kind: &str, text: &str) -> OutputDto {
        OutputDto { id: id.into(), app: app.into(), at, kind: kind.into(), text: text.into() }
    }

    fn texts(p: &OutputPage) -> Vec<&str> {
        p.lines.iter().map(|l| l.text.as_str()).collect()
    }

    #[tokio::test]
    async fn pages_filters_and_follows() {
        let db = crate::db::open("sqlite::memory:").await.unwrap();
        let lines = vec![
            line("1", "shop", 10, "start", "pid 1"),
            line("2", "shop", 20, "out", "one"),
            line("3", "shop", 30, "err", "two 100%"),
            line("4", "blog", 30, "out", "other app"),
            line("5", "shop", 40, "crash", "exited"),
            line("6", "shop", 50, "later", "from a newer node"),
        ];
        store(&db, "n1", lines.clone()).await.unwrap();
        store(&db, "n1", lines).await.unwrap(); // the node sent it again
        let get = |q: OutputQuery| page(&db, "shop", q);
        let all = get(OutputQuery { limit: 100, ..Default::default() }).await.unwrap();
        assert_eq!(texts(&all), ["pid 1", "one", "two 100%", "exited", "from a newer node"]);
        assert!(!all.more && all.lines[4].kind == "warn");
        let last = get(OutputQuery { limit: 2, ..Default::default() }).await.unwrap();
        assert_eq!((texts(&last), last.more), (vec!["exited", "from a newer node"], true));
        let older = get(OutputQuery { limit: 2, before: Some(last.lines[0].seq), ..Default::default() }).await.unwrap();
        assert_eq!((texts(&older), older.more), (vec!["one", "two 100%"], true));
        let new = get(OutputQuery { limit: 1, after: Some(older.lines[1].seq), ..Default::default() }).await.unwrap();
        assert_eq!((texts(&new), new.more), (vec!["exited"], true), "the next one, not the newest");
        let kind = |k: &str| OutputQuery { limit: 100, kind: Some(k.into()), ..Default::default() };
        assert_eq!(texts(&get(kind("node")).await.unwrap()), ["pid 1", "exited", "from a newer node"]);
        assert_eq!(texts(&get(kind("problems")).await.unwrap()), ["two 100%", "exited", "from a newer node"]);
        assert!(get(kind("all")).await.is_err());
        let found = get(OutputQuery { limit: 100, search: Some("0%".into()), ..Default::default() }).await.unwrap();
        assert_eq!(texts(&found), ["two 100%"]);
        let around = get(OutputQuery { limit: 100, from: Some(20), to: Some(30), node: Some("n1".into()), ..Default::default() }).await.unwrap();
        assert_eq!(texts(&around), ["one", "two 100%"]);
        assert!(get(OutputQuery { limit: 100, node: Some("n2".into()), ..Default::default() }).await.unwrap().lines.is_empty());
    }

    #[tokio::test]
    async fn keeps_a_while_and_up_to_a_size() {
        let db = crate::db::open("sqlite::memory:").await.unwrap();
        let big = "x".repeat(900); // counts as 1000
        let mut lines: Vec<OutputDto> = (0..20).map(|i| line(&i.to_string(), "loud", 100 + i, "out", &big)).collect();
        lines.push(line("a", "quiet", 50, "out", "old"));
        lines.push(line("b", "quiet", 100, "out", "new"));
        store(&db, "n1", lines).await.unwrap();
        prune_to(&db, 60, 5_000).await.unwrap();
        let q = || OutputQuery { limit: 100, ..Default::default() };
        let loud = page(&db, "loud", q()).await.unwrap();
        assert_eq!(loud.lines.iter().map(|l| l.at).collect::<Vec<_>>(), [115, 116, 117, 118, 119], "the newest");
        assert_eq!(texts(&page(&db, "quiet", q()).await.unwrap()), ["new"]);
    }
}
