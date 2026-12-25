use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration, Utc};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, ConnectionTrait, DatabaseConnection, DbErr, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder,
    QuerySelect, Set, Unchanged,
};
use tokio::task::JoinSet;

use super::find::{self, Problem};
use super::model::{AlertDto, AlertKind, AlertSettings, AlertWebhook, AlertsDto};
use super::webhook::{self, Reach};
use crate::audit::{self, Event};
use crate::auth::scope::Scope;
use crate::auth::AuthUser;
use crate::entity::{alert, alert_webhook, app, node};
use crate::error::{ApiError, ApiResult};
use crate::mail::{Email, Mailer};
use crate::secrets::crypto::MasterKey;
use crate::settings;
use crate::site::Site;
use crate::state::AppState;
use crate::teams::{self, Role, TeamService};

const LOOK_EVERY: std::time::Duration = std::time::Duration::from_secs(30);
/// A problem that wasn't found for this long is over.
const OVER_AFTER: Duration = Duration::minutes(10);
/// Nodes and apps haven't reported yet when the service just started.
const FIRST_REPORTS: Duration = Duration::minutes(2);
/// How long alerts are kept once they're over, and how many are listed.
const KEEP: Duration = Duration::days(30);
const LISTED: u64 = 100;
const MAX_WEBHOOKS: u64 = 5;
/// An email or a message that didn't go is tried again after these waits.
const AGAIN: [std::time::Duration; 2] = [std::time::Duration::from_secs(20), std::time::Duration::from_secs(120)];

/// How often a certificate is checked: one that works, and one that just
/// failed. After that rarely again: each check can make Caddy ask for a
/// certificate, and Let's Encrypt allows few failures an hour.
const CERTIFICATE_EVERY: Duration = Duration::hours(1);
const CERTIFICATE_AGAIN: Duration = Duration::minutes(10);

/// Whether alerts are emailed; they are unless someone turned it off.
fn email_key(team: Option<i64>) -> String {
    format!("alerts_email_off:{}", team.unwrap_or(0))
}

/// Turns emails on or off; on for a team that is deleted, which leaves
/// nothing behind.
pub(crate) async fn email_on<C: ConnectionTrait>(db: &C, team: Option<i64>, on: bool) -> Result<(), DbErr> {
    settings::set(db, &email_key(team), if on { None } else { Some("1") }).await
}

/// What the last checks of certificates said.
#[derive(Clone, Default)]
pub struct Certificates(Arc<Mutex<HashMap<String, Checked>>>);

struct Checked {
    app_id: Option<i64>,
    next: DateTime<Utc>,
    /// Checks that failed in a row, and why the last one did.
    failed: u32,
    error: String,
}

impl Certificates {
    /// Names whose certificate failed twice: one that was just added gets its
    /// certificate during the first.
    pub fn failing(&self) -> Vec<(String, Option<i64>, String)> {
        let all = self.0.lock().unwrap();
        let mut bad: Vec<_> = all.iter().filter(|(_, c)| c.failed >= 2).map(|(d, c)| (d.clone(), c.app_id, c.error.clone())).collect();
        bad.sort();
        bad
    }

    fn keep(&self, domain: String, app_id: Option<i64>, result: Result<(), String>, now: DateTime<Utc>) {
        let mut all = self.0.lock().unwrap();
        let failed = if result.is_ok() { 0 } else { all.get(&domain).map_or(0, |c| c.failed) + 1 };
        let next = now + if failed == 1 { CERTIFICATE_AGAIN } else { CERTIFICATE_EVERY };
        all.insert(domain, Checked { app_id, next, failed, error: result.err().unwrap_or_default() });
    }

    async fn check(&self, s: &AppState) -> ApiResult<()> {
        let names = s.domains.with_certificates().await?;
        self.0.lock().unwrap().retain(|d, _| names.iter().any(|(n, _)| n == d));
        for (domain, app_id) in names {
            let due = self.0.lock().unwrap().get(&domain).is_none_or(|c| c.next <= Utc::now());
            if due {
                let result = s.domains.certificate_works(&domain).await;
                self.keep(domain, app_id, result, Utc::now());
            }
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct AlertService {
    db: DatabaseConnection,
    teams: TeamService,
    site: Site,
    master: MasterKey,
    mailer: Mailer,
    certificates: Certificates,
    started: DateTime<Utc>,
}

/// What happened to an alert, for those who are told.
struct News {
    over: bool,
    alert: AlertDto,
}

impl News {
    fn title(&self) -> String {
        if self.over {
            format!("Solved: {}", self.alert.title)
        } else {
            self.alert.title.clone()
        }
    }

    fn text(&self) -> String {
        match self.alert.ended_at {
            Some(at) if self.over => format!("{}\nIt lasted {}.", self.title(), lasted(at - self.alert.started_at)),
            _ => format!("{}\n{}", self.title(), self.alert.detail),
        }
    }
}

/// `2 h 5 min`.
fn lasted(d: Duration) -> String {
    match (d.num_days(), d.num_hours() % 24, d.num_minutes() % 60) {
        (0, 0, m) => format!("{} min", m.max(1)),
        (0, h, m) => format!("{h} h {m} min"),
        (d, h, _) => format!("{d} d {h} h"),
    }
}

fn dto(a: alert::Model, teams: &HashMap<i64, String>) -> AlertDto {
    AlertDto {
        id: a.id,
        kind: AlertKind::parse(&a.kind).unwrap_or(AlertKind::Errors),
        title: a.title,
        detail: a.detail,
        team: a.team_id.and_then(|id| teams.get(&id).cloned()),
        app: a.app,
        started_at: a.started_at,
        seen_at: a.seen_at,
        ended_at: a.ended_at,
    }
}

impl AlertService {
    pub fn new(db: DatabaseConnection, teams: TeamService, site: Site, master: MasterKey) -> AlertService {
        AlertService { db, teams, site, master, mailer: Mailer::off(), certificates: Default::default(), started: Utc::now() }
    }

    pub fn with_mailer(mut self, mailer: Mailer) -> AlertService {
        self.mailer = mailer;
        self
    }

    /// Looks for problems from now on.
    pub fn watch(&self, s: AppState) {
        let (certificates, state) = (self.certificates.clone(), s.clone());
        // On its own: a server that doesn't answer takes a while.
        tokio::spawn(async move {
            loop {
                if let Err(e) = certificates.check(&state).await {
                    tracing::warn!("checking certificates: {e}");
                }
                tokio::time::sleep(LOOK_EVERY).await;
            }
        });
        let me = self.clone();
        tokio::spawn(async move {
            let mut telling = JoinSet::new();
            loop {
                tokio::time::sleep(LOOK_EVERY).await;
                if let Err(e) = me.look(&s, Utc::now(), &mut telling).await {
                    tracing::warn!("looking for problems: {e}");
                }
                while telling.try_join_next().is_some() {}
            }
        });
    }

    /// Finds what is wrong and tells people what is new, and what is over.
    /// Emails and webhooks go on their own in `telling`.
    pub async fn look(&self, s: &AppState, now: DateTime<Utc>, telling: &mut JoinSet<()>) -> ApiResult<()> {
        let up = now - self.started;
        let mut found = find::problems(s, &self.certificates, now).await?;
        if up < FIRST_REPORTS {
            found.retain(|p| p.kind != AlertKind::Node);
        }
        let open = alert::Entity::find().filter(alert::Column::EndedAt.is_null()).all(&self.db).await?;
        let node_away = found.iter().any(|p| p.kind == AlertKind::Node);

        let same = |a: &alert::Model, p: &Problem| a.problem == p.id && a.team_id == p.team_id;
        let still: Vec<i64> = open.iter().filter(|a| found.iter().any(|p| same(a, p))).map(|a| a.id).collect();
        if !still.is_empty() {
            alert::Entity::update_many()
                .col_expr(alert::Column::SeenAt, now.into())
                .filter(alert::Column::Id.is_in(still.iter().copied()))
                .exec(&self.db)
                .await?;
        }

        let teams: HashMap<i64, String> = teams::repo::all(&self.db).await?.into_iter().map(|t| (t.id, t.name)).collect();
        let mut news = Vec::new();
        for p in found.iter().filter(|p| !open.iter().any(|a| same(a, p))) {
            let row = alert::ActiveModel {
                problem: Set(p.id.clone()),
                team_id: Set(p.team_id),
                kind: Set(p.kind.as_str().into()),
                app: Set(p.app.clone()),
                title: Set(p.title.clone()),
                detail: Set(p.detail.clone()),
                started_at: Set(now),
                seen_at: Set(now),
                ended_at: Set(None),
                ..Default::default()
            };
            let a = row.insert(&self.db).await?;
            tracing::warn!("alert: {}: {}", a.title, a.detail);
            news.push((a.team_id, News { over: false, alert: dto(a, &teams) }));
        }

        for a in open.into_iter().filter(|a| !still.contains(&a.id)) {
            let gone = self.gone(&a).await?;
            // Nobody knows how an app does on a node that is away.
            let unknown = a.kind == AlertKind::Crash.as_str() && node_away;
            if !gone && (unknown || up < OVER_AFTER || now - a.seen_at < OVER_AFTER) {
                continue;
            }
            let row = alert::ActiveModel { id: Unchanged(a.id), ended_at: Set(Some(now)), ..Default::default() };
            let a = row.update(&self.db).await?;
            // Its app or node was deleted: whoever did that knows.
            if !gone {
                tracing::info!("alert over: {}", a.title);
                news.push((a.team_id, News { over: true, alert: dto(a, &teams) }));
            }
        }

        alert::Entity::delete_many().filter(alert::Column::EndedAt.lt(now - KEEP)).exec(&self.db).await?;
        let places: HashSet<Option<i64>> = news.iter().map(|(team, _)| *team).collect();
        for place in places {
            let (of, rest) = news.into_iter().partition(|(team, _)| *team == place);
            news = rest;
            self.tell(place, of.into_iter().map(|(_, n)| n).collect(), telling).await?;
        }
        Ok(())
    }

    /// What it is about isn't there any more, or is another team's now.
    async fn gone(&self, a: &alert::Model) -> ApiResult<bool> {
        if let Some(name) = &a.app {
            let app = app::Entity::find().filter(app::Column::Name.eq(name)).one(&self.db).await?;
            return Ok(app.is_none_or(|app| Some(app.team_id) != a.team_id));
        }
        match a.problem.strip_prefix("node:").and_then(|id| id.parse::<i64>().ok()) {
            Some(id) => Ok(node::Entity::find_by_id(id).one(&self.db).await?.is_none()),
            None => Ok(false),
        }
    }

    /// Who gets the emails of a team, or of the server.
    async fn recipients(&self, team: Option<i64>) -> ApiResult<Vec<String>> {
        let Some(id) = team else {
            if !self.mailer.notify().is_empty() {
                return Ok(self.mailer.notify().to_vec());
            }
            let all = crate::users::repo::all(&self.db).await?;
            return Ok(all.into_iter().filter(|u| u.admin).map(|u| u.email).collect());
        };
        let members = teams::repo::members(&self.db, id).await?;
        Ok(members.into_iter().filter(|(m, _)| !m.pending && Role::parse(&m.role) == Role::Owner).map(|(_, u)| u.email).collect())
    }

    async fn emails(&self, team: Option<i64>) -> ApiResult<bool> {
        Ok(settings::get(&self.db, &email_key(team)).await?.is_none())
    }

    async fn tell(&self, team: Option<i64>, news: Vec<News>, telling: &mut JoinSet<()>) -> ApiResult<()> {
        let server = self.site.public_url();
        let text = news.iter().map(News::text).collect::<Vec<_>>().join("\n\n");
        if self.mailer.enabled() && self.emails(team).await? {
            let subject = match &news[..] {
                [one] => one.title(),
                more => format!("{} and {} more", more[0].title(), more.len() - 1),
            };
            let who = match news[0].alert.team.as_ref() {
                Some(t) => format!("you own the team {t}"),
                None => "you look after this server".into(),
            };
            let body = format!("{text}\n\nSee it in the console:\n{server}/console/alerts\n\nYou get this because {who}. You can turn these emails off on that page.\n");
            for to in self.recipients(team).await? {
                let (mailer, email) = (self.mailer.clone(), Email { to, subject: subject.clone(), text: body.clone() });
                telling.spawn(async move {
                    for wait in AGAIN {
                        if mailer.try_send(email.clone()).await {
                            return;
                        }
                        tokio::time::sleep(wait).await;
                    }
                    mailer.try_send(email).await;
                });
            }
        }
        let (text, news) = (format!("{text}\n{server}/console/alerts"), Arc::new(news));
        for hook in self.webhooks(team).await? {
            let (me, text, news) = (self.clone(), text.clone(), news.clone());
            telling.spawn(async move {
                for wait in AGAIN {
                    if me.send(&hook, &text, &news).await.is_ok_and(|h| h.last_error.is_none()) {
                        return;
                    }
                    tokio::time::sleep(wait).await;
                }
                let _ = me.send(&hook, &text, &news).await;
            });
        }
        Ok(())
    }

    /// Posts to a webhook and keeps how that went.
    async fn send(&self, hook: &alert_webhook::Model, text: &str, news: &[News]) -> ApiResult<alert_webhook::Model> {
        let reach = if hook.team_id.is_some() { Reach::Public } else { Reach::Anywhere };
        let url = self.master.open_webhook(hook.team_id.unwrap_or(0), &hook.url).map_err(ApiError::Internal)?;
        let sent = match webhook::parse(&url, reach) {
            Ok(uri) => {
                let alerts: Vec<(&str, &AlertDto)> = news.iter().map(|n| (if n.over { "over" } else { "started" }, &n.alert)).collect();
                let body = webhook::message(&uri, text, &alerts, &self.site.public_url());
                tokio::task::spawn_blocking(move || webhook::post(&uri, reach, &body)).await.map_err(|e| ApiError::Internal(e.to_string()))?
            }
            Err(e) => Err(e),
        };
        if let Err(e) = &sent {
            tracing::warn!("alert webhook {}: {e}", hook.id);
        }
        let (at, error) = (Some(Utc::now()), sent.err());
        // Removed meanwhile: nothing to keep.
        alert_webhook::Entity::update_many()
            .col_expr(alert_webhook::Column::LastAt, at.into())
            .col_expr(alert_webhook::Column::LastError, error.clone().into())
            .filter(alert_webhook::Column::Id.eq(hook.id))
            .exec(&self.db)
            .await?;
        Ok(alert_webhook::Model { last_at: at, last_error: error, ..hook.clone() })
    }

    async fn webhooks(&self, team: Option<i64>) -> ApiResult<Vec<alert_webhook::Model>> {
        Ok(alert_webhook::Entity::find().filter(of(alert_webhook::Column::TeamId, team)).order_by_asc(alert_webhook::Column::Id).all(&self.db).await?)
    }

    fn shown(&self, w: alert_webhook::Model) -> AlertWebhook {
        let url = self.master.open_webhook(w.team_id.unwrap_or(0), &w.url).unwrap_or_default();
        let host = webhook::parse(&url, Reach::Anywhere).ok().and_then(|u| u.authority().map(|a| a.to_string()));
        let end = url.chars().count().saturating_sub(4);
        AlertWebhook {
            id: w.id,
            host: host.unwrap_or_else(|| "unknown".into()),
            ending: url.chars().skip(end).collect(),
            created_at: w.created_at,
            last_at: w.last_at,
            last_error: w.last_error,
        }
    }

    pub async fn list(&self, me: &AuthUser, team: Option<&str>) -> ApiResult<AlertsDto> {
        me.require(Scope::AppsRead)?;
        let teams: HashMap<i64, String> = match team {
            Some(t) => {
                let t = self.teams.access(me, t, Role::Member).await?;
                HashMap::from([(t.id, t.name)])
            }
            None => self.teams.mine(me).await?.into_iter().map(|(t, _)| (t.id, t.name)).collect(),
        };
        let mut mine = Condition::any().add(alert::Column::TeamId.is_in(teams.keys().copied()));
        if team.is_none() && me.is_admin() {
            mine = mine.add(alert::Column::TeamId.is_null());
        }
        let mut all = alert::Entity::find().filter(mine).order_by_desc(alert::Column::Id);
        // A token for one app sees that one's.
        if let Some(app) = me.only.as_ref().and_then(|o| o.app.as_ref()) {
            all = all.filter(alert::Column::App.eq(app));
        }
        let now = all.clone().filter(alert::Column::EndedAt.is_null()).all(&self.db).await?;
        let earlier = all.filter(alert::Column::EndedAt.is_not_null()).limit(LISTED).all(&self.db).await?;
        let list = |v: Vec<alert::Model>| v.into_iter().map(|a| dto(a, &teams)).collect();
        Ok(AlertsDto { now: list(now), earlier: list(earlier) })
    }

    /// Whose settings `me` may change: a team's own, as its owner, or the
    /// server's, as an admin.
    async fn place(&self, me: &AuthUser, team: Option<&str>) -> ApiResult<Option<i64>> {
        match team {
            Some(t) => {
                me.require(Scope::TeamsWrite)?;
                Ok(Some(self.teams.access(me, t, Role::Owner).await?.id))
            }
            None => me.require_admin().map(|()| None),
        }
    }

    async fn settings_of(&self, place: Option<i64>) -> ApiResult<AlertSettings> {
        Ok(AlertSettings {
            email: self.emails(place).await?,
            can_email: self.mailer.enabled(),
            to: self.recipients(place).await?,
            webhooks: self.webhooks(place).await?.into_iter().map(|w| self.shown(w)).collect(),
        })
    }

    pub async fn settings(&self, me: &AuthUser, team: Option<&str>) -> ApiResult<AlertSettings> {
        let place = self.place(me, team).await?;
        self.settings_of(place).await
    }

    async fn record(&self, me: &AuthUser, team_id: Option<i64>, action: &str, detail: String) -> ApiResult<()> {
        Ok(audit::record(&self.db, Event { user_id: Some(me.id()), team_id, app: None, action, detail }).await?)
    }

    pub async fn set_email(&self, me: &AuthUser, team: Option<&str>, on: bool) -> ApiResult<AlertSettings> {
        let place = self.place(me, team).await?;
        if on != self.emails(place).await? {
            email_on(&self.db, place, on).await?;
            self.record(me, place, "alerts.email", if on { "on" } else { "off" }.into()).await?;
        }
        self.settings_of(place).await
    }

    pub async fn add_webhook(&self, me: &AuthUser, team: Option<&str>, url: &str) -> ApiResult<AlertWebhook> {
        let place = self.place(me, team).await?;
        let reach = if place.is_some() { Reach::Public } else { Reach::Anywhere };
        webhook::parse(url, reach).map_err(ApiError::BadRequest)?;
        if alert_webhook::Entity::find().filter(of(alert_webhook::Column::TeamId, place)).count(&self.db).await? >= MAX_WEBHOOKS {
            return Err(ApiError::Conflict(format!("there can be {MAX_WEBHOOKS} webhooks: remove one first")));
        }
        let row = alert_webhook::ActiveModel {
            team_id: Set(place),
            url: Set(self.master.seal_webhook(place.unwrap_or(0), url.trim())),
            created_at: Set(Utc::now()),
            last_at: Set(None),
            last_error: Set(None),
            ..Default::default()
        };
        let shown = self.shown(row.insert(&self.db).await?);
        self.record(me, place, "alerts.webhook.add", shown.host.clone()).await?;
        Ok(shown)
    }

    /// The webhook, if `me` may change it. Others can't tell it exists.
    async fn webhook(&self, me: &AuthUser, id: i64) -> ApiResult<alert_webhook::Model> {
        let none = || ApiError::NotFound(format!("no webhook {id}"));
        let w = alert_webhook::Entity::find_by_id(id).one(&self.db).await?.ok_or_else(none)?;
        let team = match w.team_id {
            Some(t) => Some(teams::repo::by_id(&self.db, t).await?.ok_or_else(none)?.name),
            None => None,
        };
        self.place(me, team.as_deref()).await.map_err(|_| none())?;
        Ok(w)
    }

    pub async fn remove_webhook(&self, me: &AuthUser, id: i64) -> ApiResult<()> {
        let w = self.webhook(me, id).await?;
        alert_webhook::Entity::delete_by_id(id).exec(&self.db).await?;
        let team = w.team_id;
        self.record(me, team, "alerts.webhook.remove", self.shown(w).host).await
    }

    pub async fn test_webhook(&self, me: &AuthUser, id: i64) -> ApiResult<AlertWebhook> {
        let w = self.webhook(me, id).await?;
        let text = format!("A test: alerts from {} arrive here.", self.site.public_url());
        Ok(self.shown(self.send(&w, &text, &[]).await?))
    }
}

/// Rows of this team, or without one the server's.
fn of<C: ColumnTrait>(column: C, team: Option<i64>) -> sea_orm::sea_query::SimpleExpr {
    match team {
        Some(id) => column.eq(id),
        None => column.is_null(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_certificate_fails_twice_before_it_counts() {
        let (c, now) = (Certificates::default(), Utc::now());
        let bad = || Err("no certificate".to_string());
        c.keep("shop.example".into(), Some(1), bad(), now);
        assert!(c.failing().is_empty());
        c.keep("shop.example".into(), Some(1), bad(), now);
        assert_eq!(c.failing(), [("shop.example".to_string(), Some(1), "no certificate".to_string())]);
        c.keep("shop.example".into(), Some(1), Ok(()), now);
        assert!(c.failing().is_empty());
    }

    #[test]
    fn says_how_long_it_lasted() {
        assert_eq!(lasted(Duration::seconds(20)), "1 min");
        assert_eq!(lasted(Duration::minutes(125)), "2 h 5 min");
        assert_eq!(lasted(Duration::hours(50)), "2 d 2 h");
    }
}
