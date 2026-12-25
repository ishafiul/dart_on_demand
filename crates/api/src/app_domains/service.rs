use std::sync::Arc;

use chrono::Utc;
use sea_orm::sea_query::Expr;
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, Set, TransactionTrait};
use store::bucket::Domains;

use super::model::{AppDomainDto, DnsRecord};
use super::txt::Resolver;
use crate::apps::AppService;
use crate::audit::{self, Event};
use crate::auth::AuthUser;
use crate::domains::{normalize_domain, DomainService};
use crate::entity::app_domain::{ActiveModel, Column, Entity, Model};
use crate::entity::{app, team};
use crate::error::{blocking, ApiError, ApiResult};
use crate::site::Site;

/// Domains one app can have, or be waiting for.
const MAX: u64 = 20;

#[derive(Clone)]
pub struct AppDomainService {
    db: DatabaseConnection,
    apps: AppService,
    domains: DomainService,
    site: Site,
    dns: Resolver,
    /// One change at a time: a domain moves between apps in one step.
    changing: Arc<tokio::sync::Mutex<()>>,
}

/// Where a domain's TXT record is.
fn txt_name(domain: &str) -> String {
    format!("_dod.{domain}")
}

impl AppDomainService {
    pub fn new(db: DatabaseConnection, apps: AppService, domains: DomainService, site: Site) -> AppDomainService {
        AppDomainService { db, apps, domains, site, dns: Resolver::system(), changing: Default::default() }
    }

    /// Asks this DNS server instead of the machine's.
    pub fn with_dns(mut self, dns: Resolver) -> AppDomainService {
        self.dns = dns;
        self
    }

    pub(crate) fn with_domains(mut self, domains: DomainService) -> AppDomainService {
        self.domains = domains;
        self
    }

    pub async fn list(&self, me: &AuthUser, name: &str) -> ApiResult<Vec<AppDomainDto>> {
        let (app, _) = self.apps.access(me, name).await?;
        Ok(self.of(&app).await?.into_iter().map(|d| self.dto(&app, d)).collect())
    }

    async fn of(&self, app: &app::Model) -> ApiResult<Vec<Model>> {
        Ok(Entity::find().filter(Column::AppId.eq(app.id)).order_by_asc(Column::Domain).all(&self.db).await?)
    }

    async fn find(&self, app: &app::Model, domain: &str) -> ApiResult<Model> {
        let d = domain.trim().trim_end_matches('.').to_lowercase();
        let row = Entity::find().filter(Column::AppId.eq(app.id)).filter(Column::Domain.eq(&d)).one(&self.db).await?;
        row.ok_or_else(|| ApiError::NotFound(format!("{} doesn't have the domain {d}", app.name)))
    }

    fn dto(&self, app: &app::Model, d: Model) -> AppDomainDto {
        let urls = self.site.app_url();
        // The server's address if it's known, which every name can point to;
        // else the app's own address, which an apex domain can't.
        let to = match (self.domains.public_ip(), &urls) {
            (Some(ip), _) => Some((if ip.contains(':') { "AAAA" } else { "A" }, ip)),
            (None, Some(u)) => Some(("CNAME", u.for_app(&app.name).host)),
            (None, None) => None,
        };
        let mut records = vec![DnsRecord { kind: "TXT".into(), name: txt_name(&d.domain), value: d.code }];
        records.extend(to.map(|(kind, value)| DnsRecord { kind: kind.into(), name: d.domain.clone(), value }));
        let url = urls.map_or_else(|| format!("https://{}", d.domain), |u| u.for_domain(&d.domain).url);
        AppDomainDto { url, domain: d.domain, checked: d.checked, main: d.main, records }
    }

    /// Adds a domain, still to be checked. Adding it again changes nothing.
    pub async fn add(&self, me: &AuthUser, name: &str, domain: &str) -> ApiResult<AppDomainDto> {
        let (app, team) = self.apps.access(me, name).await?;
        if app.preview_of.is_some() {
            return Err(ApiError::Conflict("a preview can't have a domain of its own: give it to the app".into()));
        }
        let domain = normalize_domain("the domain", domain)?.ok_or_else(|| ApiError::BadRequest("give a domain, like www.example.com".into()))?;
        if self.domains.is_ours(&domain).await? {
            return Err(ApiError::BadRequest(format!("{domain} is one of this server's own addresses")));
        }
        let _one = self.changing.lock().await;
        if let Ok(d) = self.find(&app, &domain).await {
            return Ok(self.dto(&app, d));
        }
        if Entity::find().filter(Column::AppId.eq(app.id)).count(&self.db).await? >= MAX {
            return Err(ApiError::BadRequest(format!("an app can have at most {MAX} domains")));
        }
        let mut code = [0u8; 16];
        getrandom::fill(&mut code).map_err(|e| ApiError::Internal(e.to_string()))?;
        let code: String = code.iter().map(|b| format!("{b:02x}")).collect();
        let d = ActiveModel {
            app_id: Set(app.id),
            domain: Set(domain),
            code: Set(format!("dod-{code}")),
            checked: Set(false),
            main: Set(false),
            created_at: Set(Utc::now()),
            ..Default::default()
        };
        let d = d.insert(&self.db).await?;
        self.record(me, &app, &team, "domain.add", &d.domain).await?;
        Ok(self.dto(&app, d))
    }

    /// Looks for the domain's DNS records; with them, the app has it.
    pub async fn check(&self, me: &AuthUser, name: &str, domain: &str) -> ApiResult<AppDomainDto> {
        let (app, team) = self.apps.access(me, name).await?;
        let d = self.find(&app, domain).await?;
        let at = txt_name(&d.domain);
        let codes = self.dns.txt(&at).await.map_err(|e| ApiError::Unavailable(format!("can't look up {at}: {e}")))?;
        if !codes.contains(&d.code) {
            let found = if codes.is_empty() { "there is none yet" } else { "it holds something else" };
            return Err(ApiError::BadRequest(format!(
                "{at} needs a TXT record with {}, and {found}. DNS changes can take a few minutes to show; try again then.",
                d.code
            )));
        }
        if self.domains.managed() && !d.checked {
            self.domains.reaches_here(&d.domain, &d.domain).await?;
        }

        let _one = self.changing.lock().await;
        let mut d = self.find(&app, domain).await?;
        if !d.checked {
            // An app that had it loses it only when its own record is gone:
            // the domain has another owner now.
            let had = Entity::find().filter(Column::Domain.eq(&d.domain)).filter(Column::Checked.eq(true)).one(&self.db).await?;
            if had.as_ref().is_some_and(|h| codes.contains(&h.code)) {
                return Err(ApiError::Conflict(format!(
                    "another app has {}: take it from that one first, or delete that app's TXT record",
                    d.domain
                )));
            }
            let tx = self.db.begin().await?;
            if let Some(h) = &had {
                Entity::delete_by_id(h.id).exec(&tx).await?;
            }
            let mut row: ActiveModel = d.into();
            row.checked = Set(true);
            d = row.update(&tx).await?;
            tx.commit().await?;
            self.record(me, &app, &team, "domain.check", &d.domain).await?;
            if let Some(h) = had {
                if let Some(old) = app::Entity::find_by_id(h.app_id).one(&self.db).await? {
                    self.publish(&old).await?;
                }
            }
        }
        self.publish(&app).await?;
        self.domains.apply().await?;
        Ok(self.dto(&app, d))
    }

    pub async fn remove(&self, me: &AuthUser, name: &str, domain: &str) -> ApiResult<()> {
        let (app, team) = self.apps.access(me, name).await?;
        let _one = self.changing.lock().await;
        let d = self.find(&app, domain).await?;
        Entity::delete_by_id(d.id).exec(&self.db).await?;
        self.record(me, &app, &team, "domain.remove", &d.domain).await?;
        if d.checked {
            self.publish(&app).await?;
            self.domains.apply().await?;
        }
        Ok(())
    }

    pub async fn set_main(&self, me: &AuthUser, name: &str, domain: Option<&str>) -> ApiResult<Vec<AppDomainDto>> {
        let (app, team) = self.apps.access(me, name).await?;
        let _one = self.changing.lock().await;
        let to = match domain {
            Some(d) => Some(self.find(&app, d).await?),
            None => None,
        };
        if let Some(d) = to.as_ref().filter(|d| !d.checked) {
            return Err(ApiError::Conflict(format!("{} isn't checked yet: the app isn't served there", d.domain)));
        }
        let tx = self.db.begin().await?;
        Entity::update_many().col_expr(Column::Main, Expr::value(false)).filter(Column::AppId.eq(app.id)).exec(&tx).await?;
        if let Some(d) = &to {
            Entity::update_many().col_expr(Column::Main, Expr::value(true)).filter(Column::Id.eq(d.id)).exec(&tx).await?;
        }
        tx.commit().await?;
        self.record(me, &app, &team, "domain.main", to.as_ref().map_or("none", |d| d.domain.as_str())).await?;
        self.publish(&app).await?;
        self.list(me, &app.name).await
    }

    /// After an app was deleted: Caddy forgets its domains.
    pub async fn deleted(&self) {
        if let Err(e) = self.domains.apply().await {
            tracing::warn!("Caddy still has a deleted app's domains: {e}");
        }
    }

    /// Tells the nodes which domains the app has.
    async fn publish(&self, app: &app::Model) -> ApiResult<()> {
        let _guard = self.apps.lock(&app.name).await;
        let has: Vec<Model> = self.of(app).await?.into_iter().filter(|d| d.checked).collect();
        let main = has.iter().find(|d| d.main).map(|d| d.domain.clone()).unwrap_or_default();
        let d = Domains { main, all: has.into_iter().map(|d| d.domain).collect() };
        let (b, n) = (self.apps.bucket(), app.name.clone());
        if blocking(move || b.set_domains(&n, &d)).await? {
            self.apps.changes().changed(&app.name);
        }
        Ok(())
    }

    async fn record(&self, me: &AuthUser, app: &app::Model, team: &team::Model, action: &str, detail: &str) -> ApiResult<()> {
        let e = Event { user_id: Some(me.id()), team_id: Some(team.id), app: Some(&app.name), action, detail: detail.into() };
        Ok(audit::record(&self.db, e).await?)
    }
}
