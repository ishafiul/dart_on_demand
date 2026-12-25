use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect, Set,
};
use serde::{Deserialize, Serialize};
use tokio::task::JoinSet;
use tokio::time::Instant;
use ureq::http::{HeaderName, HeaderValue};

use super::format::{self, Line};
use super::model::{DrainFormat, LogDrain, NewDrain};
use crate::audit::{self, Event};
use crate::auth::scope::Scope;
use crate::auth::AuthUser;
use crate::entity::{app, app_output, log_drain, request_log};
use crate::error::{ApiError, ApiResult};
use crate::outbound::{self, Reach, Refused};
use crate::secrets::crypto::MasterKey;
use crate::teams::{self, TeamService};

const EVERY: Duration = Duration::from_secs(2);
/// The first wait after a batch didn't arrive, doubled up to the longest.
const AGAIN: Duration = Duration::from_secs(4);
const LONGEST: Duration = Duration::from_secs(300);
/// The most of one kind in a batch, and about how many bytes.
const LINES: u64 = 1000;
const BYTES: usize = 1 << 20;
/// Batches in a row, before others have their turn.
const BATCHES: usize = 20;
const MAX_DRAINS: u64 = 3;
const MAX_HEADERS: usize = 5;

/// Where it goes, as it's sealed.
#[derive(Serialize, Deserialize)]
struct Target {
    url: String,
    headers: BTreeMap<String, String>,
}

/// Headers that say how a request is sent aren't anyone's to set.
const OURS: [&str; 7] = ["host", "content-type", "content-length", "transfer-encoding", "connection", "expect", "upgrade"];

fn check_headers(headers: &BTreeMap<String, String>) -> Result<(), String> {
    if headers.len() > MAX_HEADERS {
        return Err(format!("there can be {MAX_HEADERS} headers"));
    }
    for (k, v) in headers {
        let name = HeaderName::try_from(k.as_str()).map_err(|_| format!("{k:?} isn't a header's name"))?;
        if OURS.contains(&name.as_str()) {
            return Err(format!("the header {k} is set by the server"));
        }
        if v.len() > 4096 || HeaderValue::try_from(v.as_str()).is_err() {
            return Err(format!("the value of {k} can't be sent in a header"));
        }
    }
    Ok(())
}

#[derive(Clone)]
pub struct DrainService {
    db: DatabaseConnection,
    teams: TeamService,
    master: MasterKey,
}

impl DrainService {
    pub fn new(db: DatabaseConnection, teams: TeamService, master: MasterKey) -> DrainService {
        DrainService { db, teams, master }
    }

    /// Sends what comes in from now on. Each drain on its own: a slow one
    /// doesn't hold up the others.
    pub fn watch(&self) {
        let me = self.clone();
        tokio::spawn(async move {
            let mut sending = JoinSet::new();
            let mut busy: HashSet<i64> = HashSet::new();
            let mut waits: HashMap<i64, (Instant, Duration)> = HashMap::new();
            loop {
                tokio::time::sleep(EVERY).await;
                while let Some(done) = sending.try_join_next() {
                    let Ok((id, arrived)) = done else { continue };
                    busy.remove(&id);
                    if arrived {
                        waits.remove(&id);
                    } else {
                        let wait = waits.get(&id).map_or(AGAIN, |(_, w)| (*w * 2).min(LONGEST));
                        waits.insert(id, (Instant::now() + wait, wait));
                    }
                }
                let all = match log_drain::Entity::find().all(&me.db).await {
                    Ok(all) => all,
                    Err(e) => {
                        tracing::warn!("log drains: {e}");
                        continue;
                    }
                };
                waits.retain(|id, _| all.iter().any(|d| d.id == *id));
                for d in all {
                    if waits.get(&d.id).is_some_and(|(at, _)| *at > Instant::now()) || !busy.insert(d.id) {
                        continue;
                    }
                    let me = me.clone();
                    sending.spawn(async move {
                        let id = d.id;
                        let arrived = me.send_new(d).await.unwrap_or_else(|e| {
                            tracing::warn!("log drain {id}: {e}");
                            false
                        });
                        (id, arrived)
                    });
                }
            }
        });
    }

    /// Sends what came in since the last time. False: something didn't
    /// arrive.
    pub async fn send_new(&self, mut d: log_drain::Model) -> ApiResult<bool> {
        let apps = self.apps(d.team_id).await?;
        let mut most = LINES;
        for _ in 0..BATCHES {
            let (lines, output_id, request_id, more) = self.next(&d, &apps, most).await?;
            if lines.is_empty() {
                return Ok(true);
            }
            match self.post(&d, &lines).await? {
                Ok(()) => {}
                // Too big for it: in smaller parts, and without a line that
                // is too big by itself.
                Err(Refused { status: Some(413), .. }) if lines.len() > 1 => {
                    most = (lines.len() as u64 / 2).max(1);
                    continue;
                }
                Err(Refused { status: Some(413), .. }) => {}
                Err(e) => {
                    self.failed(&d, &e.why).await?;
                    return Ok(false);
                }
            }
            (d.output_id, d.request_id) = (output_id, request_id);
            log_drain::Entity::update_many()
                .col_expr(log_drain::Column::OutputId, output_id.into())
                .col_expr(log_drain::Column::RequestId, request_id.into())
                .filter(log_drain::Column::Id.eq(d.id))
                .exec(&self.db)
                .await?;
            self.arrived(d.id).await?;
            if !more {
                break;
            }
        }
        Ok(true)
    }

    async fn arrived(&self, id: i64) -> ApiResult<()> {
        use log_drain::Column::*;
        let none: Option<chrono::DateTime<Utc>> = None;
        log_drain::Entity::update_many()
            .col_expr(SentAt, Some(Utc::now()).into())
            .col_expr(FailingSince, none.into())
            .col_expr(Error, Option::<String>::None.into())
            .filter(Id.eq(id))
            .exec(&self.db)
            .await?;
        Ok(())
    }

    async fn failed(&self, d: &log_drain::Model, why: &str) -> ApiResult<()> {
        use log_drain::Column::*;
        if d.error.as_deref() != Some(why) {
            tracing::warn!("log drain {}: {why}", d.id);
        }
        log_drain::Entity::update_many()
            .col_expr(FailingSince, Some(d.failing_since.unwrap_or_else(Utc::now)).into())
            .col_expr(Error, Some(why.to_string()).into())
            .filter(Id.eq(d.id))
            .exec(&self.db)
            .await?;
        Ok(())
    }

    /// The apps whose logs it gets: their names and teams, by id.
    async fn apps(&self, team: Option<i64>) -> ApiResult<HashMap<String, (String, String)>> {
        let teams: HashMap<i64, String> = teams::repo::all(&self.db).await?.into_iter().map(|t| (t.id, t.name)).collect();
        let mut apps = app::Entity::find();
        if let Some(team) = team {
            apps = apps.filter(app::Column::TeamId.eq(team));
        }
        let named = |a: app::Model| (a.name, (a.label, teams.get(&a.team_id).cloned().unwrap_or_default()));
        Ok(apps.all(&self.db).await?.into_iter().map(named).collect())
    }

    /// The next batch, the ids it goes up to, and whether there may be more.
    async fn next(
        &self,
        d: &log_drain::Model,
        apps: &HashMap<String, (String, String)>,
        most: u64,
    ) -> ApiResult<(Vec<Line>, i64, i64, bool)> {
        let (mut lines, mut bytes) = (Vec::new(), 0);
        let (mut output_id, mut request_id, mut more) = (d.output_id, d.request_id, false);
        let names = || apps.keys().map(String::as_str);
        // An app that was deleted meanwhile has only its id.
        let of = |app: &str| apps.get(app).cloned().unwrap_or_else(|| (app.to_string(), String::new()));
        let mut full = |l: &Line, any: bool| {
            bytes += l.size();
            any && bytes > BYTES
        };
        if d.output {
            use app_output::Column::*;
            let mut find = app_output::Entity::find().filter(Id.gt(d.output_id)).order_by_asc(Id).limit(most);
            if d.team_id.is_some() {
                find = find.filter(App.is_in(names()));
            }
            let rows = find.all(&self.db).await?;
            more |= rows.len() as u64 == most;
            for r in rows {
                let (id, (name, team)) = (r.id, of(&r.app));
                let l = Line::output(r, name, team);
                if full(&l, !lines.is_empty()) {
                    return Ok((lines, output_id, request_id, true));
                }
                lines.push(l);
                output_id = id;
            }
        }
        let left = most.saturating_sub(lines.len() as u64);
        if d.requests && left == 0 {
            return Ok((lines, output_id, request_id, true));
        }
        if d.requests {
            use request_log::Column::*;
            let mut find = request_log::Entity::find().filter(Id.gt(d.request_id)).order_by_asc(Id).limit(left);
            if d.team_id.is_some() {
                find = find.filter(App.is_in(names()));
            }
            let rows = find.all(&self.db).await?;
            more |= rows.len() as u64 == left;
            for r in rows {
                let (id, (name, team)) = (r.id, of(&r.app));
                let l = Line::request(r, name, team);
                if full(&l, !lines.is_empty()) {
                    return Ok((lines, output_id, request_id, true));
                }
                lines.push(l);
                request_id = id;
            }
        }
        Ok((lines, output_id, request_id, more))
    }

    fn target(&self, d: &log_drain::Model) -> ApiResult<Target> {
        let json = self.master.open_drain(d.team_id.unwrap_or(0), &d.target).map_err(ApiError::Internal)?;
        serde_json::from_slice(&json).map_err(|e| ApiError::Internal(format!("log drain {}: {e}", d.id)))
    }

    async fn post(&self, d: &log_drain::Model, lines: &[Line]) -> ApiResult<Result<(), Refused>> {
        let (t, reach) = (self.target(d)?, Reach::of(d.team_id));
        let uri = match outbound::parse(&t.url, reach) {
            Ok(uri) => uri,
            Err(why) => return Ok(Err(Refused { status: None, why })),
        };
        let body = format::write(DrainFormat::parse(&d.format), lines);
        let headers: Vec<(String, String)> = t.headers.into_iter().collect();
        tokio::task::spawn_blocking(move || outbound::post(&uri, reach, &headers, &body)).await.map_err(|e| ApiError::Internal(e.to_string()))
    }

    fn shown(&self, d: log_drain::Model) -> LogDrain {
        let t = self.target(&d).unwrap_or(Target { url: "unknown".into(), headers: BTreeMap::new() });
        LogDrain {
            id: d.id,
            url: match t.url.split_once('?') {
                Some((url, _)) => format!("{url}?…"),
                None => t.url,
            },
            headers: t.headers.into_keys().collect(),
            format: DrainFormat::parse(&d.format),
            output: d.output,
            requests: d.requests,
            created_at: d.created_at,
            sent_at: d.sent_at,
            failing_since: d.failing_since,
            error: d.error,
        }
    }

    pub async fn list(&self, me: &AuthUser, team: Option<&str>) -> ApiResult<Vec<LogDrain>> {
        let place = self.teams.place(me, team).await?;
        let all = log_drain::Entity::find().filter(of(place)).order_by_asc(log_drain::Column::Id).all(&self.db).await?;
        Ok(all.into_iter().map(|d| self.shown(d)).collect())
    }

    pub async fn add(&self, me: &AuthUser, team: Option<&str>, req: NewDrain) -> ApiResult<LogDrain> {
        // Who sends logs somewhere can read them.
        me.require(Scope::DataRead)?;
        let place = self.teams.place(me, team).await?;
        let uri = outbound::parse(&req.url, Reach::of(place)).map_err(ApiError::BadRequest)?;
        check_headers(&req.headers).map_err(ApiError::BadRequest)?;
        if !req.output && !req.requests {
            return Err(ApiError::BadRequest("choose what to send: output, requests or both".into()));
        }
        if log_drain::Entity::find().filter(of(place)).count(&self.db).await? >= MAX_DRAINS {
            return Err(ApiError::Conflict(format!("logs can go to {MAX_DRAINS} places: remove one first")));
        }
        let target = Target { url: req.url.trim().into(), headers: req.headers };
        let target = serde_json::to_vec(&target).map_err(|e| ApiError::Internal(e.to_string()))?;
        // From now on, not what is kept already.
        let last_output = app_output::Entity::find().order_by_desc(app_output::Column::Id).one(&self.db).await?.map_or(0, |r| r.id);
        let last_request = request_log::Entity::find().order_by_desc(request_log::Column::Id).one(&self.db).await?.map_or(0, |r| r.id);
        let row = log_drain::ActiveModel {
            team_id: Set(place),
            format: Set(req.format.as_str().into()),
            target: Set(self.master.seal_drain(place.unwrap_or(0), &target)),
            output: Set(req.output),
            requests: Set(req.requests),
            output_id: Set(last_output),
            request_id: Set(last_request),
            created_at: Set(Utc::now()),
            sent_at: Set(None),
            failing_since: Set(None),
            error: Set(None),
            ..Default::default()
        };
        let d = row.insert(&self.db).await?;
        self.record(me, place, "logs.drain.add", uri.host()).await?;
        Ok(self.shown(d))
    }

    async fn record(&self, me: &AuthUser, team_id: Option<i64>, action: &str, host: Option<&str>) -> ApiResult<()> {
        let e = Event { user_id: Some(me.id()), team_id, app: None, action, detail: host.unwrap_or("unknown").into() };
        Ok(audit::record(&self.db, e).await?)
    }

    /// The drain, if `me` may change it. Others can't tell it exists.
    async fn mine(&self, me: &AuthUser, id: i64) -> ApiResult<log_drain::Model> {
        let none = || ApiError::NotFound(format!("no log drain {id}"));
        let d = log_drain::Entity::find_by_id(id).one(&self.db).await?.ok_or_else(none)?;
        let team = match d.team_id {
            Some(t) => Some(teams::repo::by_id(&self.db, t).await?.ok_or_else(none)?.name),
            None => None,
        };
        self.teams.place(me, team.as_deref()).await.map_err(|_| none())?;
        Ok(d)
    }

    pub async fn remove(&self, me: &AuthUser, id: i64) -> ApiResult<()> {
        let d = self.mine(me, id).await?;
        log_drain::Entity::delete_by_id(id).exec(&self.db).await?;
        let url = self.target(&d).map(|t| t.url).unwrap_or_default();
        let uri = outbound::parse(&url, Reach::Anywhere).ok();
        self.record(me, d.team_id, "logs.drain.remove", uri.as_ref().and_then(|u| u.host())).await
    }

    pub async fn test(&self, me: &AuthUser, id: i64) -> ApiResult<LogDrain> {
        let d = self.mine(me, id).await?;
        let line = Line {
            app: "test".into(),
            name: "test".into(),
            team: String::new(),
            node: "-".into(),
            at: Utc::now().timestamp_millis(),
            kind: "out".into(),
            text: "A test: logs from Dart on Demand arrive here.".into(),
            more: Default::default(),
        };
        match self.post(&d, &[line]).await? {
            Ok(()) => self.arrived(id).await?,
            Err(e) => self.failed(&d, &e.why).await?,
        }
        Ok(self.shown(self.mine(me, id).await?))
    }
}

/// Rows of this team, or without one the server's.
fn of(team: Option<i64>) -> sea_orm::sea_query::SimpleExpr {
    match team {
        Some(id) => log_drain::Column::TeamId.eq(id),
        None => log_drain::Column::TeamId.is_null(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_that_can_be_sent() {
        let one = |k: &str, v: &str| check_headers(&BTreeMap::from([(k.to_string(), v.to_string())]));
        assert!(one("Authorization", "Bearer abc").is_ok());
        for (k, v) in [("Host", "x"), ("content-length", "3"), ("a b", "x"), ("X", "a\r\nY: b"), ("", "x")] {
            assert!(one(k, v).is_err(), "{k}: {v:?}");
        }
    }

    #[tokio::test]
    async fn a_team_gets_its_own_apps_logs() {
        // Given two teams' apps that print by turns, a lot
        let db = crate::db::open("sqlite::memory:").await.unwrap();
        let mut teams = Vec::new();
        for name in ["acme", "other"] {
            let t = teams::repo::insert(&db, name).await.unwrap();
            crate::apps::repo::insert(&db, &format!("{name}-x1"), "shop", t.id).await.unwrap();
            teams.push(t);
        }
        let row = |n: usize| app_output::ActiveModel {
            line_id: Set(n.to_string()),
            app: Set(["acme-x1", "other-x1"][n % 2].into()),
            node: Set("eu-1".into()),
            at: Set(1),
            kind: Set("out".into()),
            text: Set(format!("{n} {}", "x".repeat(300_000))),
            ..Default::default()
        };
        app_output::Entity::insert_many((0..10).map(row)).exec(&db).await.unwrap();
        let s = DrainService::new(db.clone(), TeamService::new(db), MasterKey::from_hex(&"5e".repeat(32)).unwrap());
        let mut d = log_drain::Model {
            id: 1,
            team_id: Some(teams[0].id),
            format: "json".into(),
            target: Vec::new(),
            output: true,
            requests: true,
            output_id: 0,
            request_id: 0,
            created_at: Utc::now(),
            sent_at: None,
            failing_since: None,
            error: None,
        };
        // Then a drain of one gets that one's only, in batches of about 1 MB
        let apps = s.apps(d.team_id).await.unwrap();
        let mut got = Vec::new();
        loop {
            let (lines, output_id, _, more) = s.next(&d, &apps, LINES).await.unwrap();
            assert!(lines.len() <= 3, "{}", lines.len());
            assert!(lines.iter().all(|l| l.team == "acme" && l.name == "shop"));
            got.extend(lines.iter().map(|l| l.text.split(' ').next().unwrap().parse::<usize>().unwrap()));
            d.output_id = output_id;
            if !more {
                break;
            }
        }
        assert_eq!(got, [0, 2, 4, 6, 8]);
    }
}
