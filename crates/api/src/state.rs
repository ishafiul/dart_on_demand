//! What every handler can reach: one service per feature.

use std::path::PathBuf;
use std::sync::Arc;

use sea_orm::DatabaseConnection;
use store::bucket::Bucket;

use crate::apps::AppService;
use crate::login::LoginService;
use crate::nodes::NodeService;
use crate::secrets::crypto::MasterKey;
use crate::secrets::SecretService;
use crate::teams::TeamService;
use crate::tokens::TokenService;
use crate::users::UserService;

#[derive(Clone)]
pub struct AppState {
    pub users: UserService,
    pub tokens: TokenService,
    pub teams: TeamService,
    pub app_domains: crate::app_domains::AppDomainService,
    pub apps: AppService,
    pub nodes: NodeService,
    /// What teams may use in all.
    pub quotas: crate::quotas::QuotaService,
    pub secrets: SecretService,
    pub previews: crate::previews::PreviewService,
    /// Deploying apps from GitHub.
    pub github: crate::github::GithubService,
    pub login: LoginService,
    /// Signing in with GitHub, Google or another provider.
    pub sso: crate::sso::SsoService,
    pub(crate) db: DatabaseConnection,
    /// The first admin, on a server with no accounts yet.
    pub setup: crate::setup::SetupService,
    pub live: crate::live::LiveService,
    pub kv: crate::kv::KvService,
    /// Changes to apps' data, for nodes to make.
    pub work: crate::work::WorkFeed,
    pub queues: crate::queues::QueueService,
    pub cron: crate::cron::CronService,
    /// Where the service and apps are reached; changed from the console.
    pub site: crate::site::Site,
    /// The domains and HTTPS, through Caddy.
    pub domains: crate::domains::DomainService,
    /// Updating every machine to the latest release.
    pub updates: crate::updates::UpdateService,
    /// Backups of the database and the master key.
    pub backups: crate::backup::BackupService,
    /// Telling people about problems.
    pub alerts: crate::alerts::AlertService,
    /// Sending logs to other services.
    pub drains: crate::drains::DrainService,
    /// `API_METRICS_TOKEN`: opens `/metrics`. None: it's off.
    pub metrics_token: Option<Arc<str>>,
    pub(crate) answers: crate::metrics::Answers,
    /// How often an open stream checks that its reader may still have it.
    pub check_streams: std::time::Duration,
}

impl AppState {
    /// `public_url`: where people reach the service (`https://deploy.example.com`),
    /// for links in invites and secure cookies. `app_url`: where apps are
    /// reached (`API_APP_URL`), for deploy results.
    pub fn new(
        db: DatabaseConnection,
        bucket: Bucket,
        master: MasterKey,
        tmp_dir: PathBuf,
        max_build: u64,
        public_url: &str,
        app_url: Option<store::url::AppUrls>,
    ) -> AppState {
        let teams = TeamService::new(db.clone());
        let site = crate::site::Site::new(public_url, app_url);
        let login = LoginService::new(db.clone(), site.clone(), crate::two_step::TwoStep::new(db.clone(), master.clone()));
        let bucket = Arc::new(bucket);
        let kv = crate::kv::KvService::new(bucket.clone());
        let queues = crate::queues::QueueService::new(bucket.clone(), kv.clone());
        let cron = crate::cron::CronService::new(bucket.clone(), kv.clone());
        let apps = AppService::new(db.clone(), bucket, teams.clone(), tmp_dir, max_build, site.clone());
        let users = UserService::new(db.clone(), login.clone());
        let live = crate::live::LiveService::new(db.clone(), apps.clone());
        let updates = crate::updates::UpdateService::new(db.clone(), live.clone(), Default::default());
        let domains = crate::domains::DomainService::new(
            db.clone(),
            site.clone(),
            crate::domains::DomainConfig { public_url: public_url.to_string(), app_url: site.app_url(), ..Default::default() },
        );
        let secrets = SecretService::new(db.clone(), master.clone(), apps.clone());
        AppState {
            github: crate::github::GithubService::new(db.clone(), apps.clone(), live.clone(), site.clone(), master.clone(), Default::default()),
            previews: crate::previews::PreviewService::new(db.clone(), apps.clone(), secrets.clone()),
            app_domains: crate::app_domains::AppDomainService::new(db.clone(), apps.clone(), domains.clone(), site.clone()),
            updates,
            drains: crate::drains::DrainService::new(db.clone(), teams.clone(), master.clone()),
            metrics_token: None,
            answers: Default::default(),
            check_streams: std::time::Duration::from_secs(30),
            alerts: crate::alerts::AlertService::new(db.clone(), teams.clone(), site.clone(), master.clone()),
            backups: crate::backup::BackupService::new(db.clone(), master.clone()),
            setup: crate::setup::SetupService::new(users.clone()),
            users,
            sso: crate::sso::SsoService::new(db.clone(), login.clone(), Default::default()),
            db: db.clone(),
            login,
            tokens: TokenService::new(db.clone()),
            nodes: NodeService::new(db.clone(), site.clone()),
            domains,
            secrets,
            live,
            quotas: apps.quotas.clone(),
            work: apps.work().clone(),
            apps,
            teams,
            kv,
            queues,
            cron,
            site,
        }
    }

    /// How many days the request log and apps' output are kept
    /// (`API_KEEP_LOGS`).
    pub fn with_kept_logs(mut self, days: u32) -> AppState {
        self.live = self.live.keep_logs(days);
        self
    }

    /// The most any app may use (`RUNTIME_MAX_*`): deploys that ask for more
    /// are refused.
    /// `memory`: what an app gets that doesn't say (`RUNTIME_MEMORY`).
    pub fn with_maximums(mut self, memory: Option<u64>, maximums: store::settings::Maximums) -> AppState {
        self.apps = self.apps.with_maximums(memory, maximums);
        self.quotas = self.apps.quotas.clone();
        self.github = self.github.with_apps(self.apps.clone());
        self
    }

    /// Lets pages on these origins (`https://example.com`) send invite
    /// requests from the browser (`API_SITE_ORIGINS`).
    pub fn with_site_origins(mut self, origins: Vec<String>) -> AppState {
        self.users = self.users.with_site_origins(origins);
        self.setup = crate::setup::SetupService::new(self.users.clone());
        self
    }

    /// Where apps are stored, for the console and nodes that join.
    pub fn with_fleet(mut self, fleet: crate::nodes::Fleet) -> AppState {
        self.nodes = self.nodes.with_fleet(fleet);
        self
    }

    /// Where the latest release is checked, and this service's own.
    pub fn with_updates(mut self, cfg: crate::updates::UpdateConfig) -> AppState {
        self.updates = self.updates.with_config(cfg);
        self
    }

    /// Where backups go, and how often one is made.
    pub fn with_backups(mut self, cfg: crate::backup::BackupConfig) -> AppState {
        self.backups = self.backups.with_config(cfg);
        self
    }

    /// How ports 80 and 443 are served: Caddy, for domains and HTTPS.
    pub fn with_domains(mut self, cfg: crate::domains::DomainConfig) -> AppState {
        self.domains = self.domains.with_config(cfg);
        self.app_domains = self.app_domains.with_domains(self.domains.clone());
        self
    }

    /// Serves `/metrics` to who has `token`.
    pub fn with_metrics(mut self, token: Option<String>) -> AppState {
        self.metrics_token = token.map(Into::into);
        self
    }

    /// The services people may sign in with, besides a password.
    pub fn with_sso(mut self, cfg: crate::sso::SsoConfig) -> AppState {
        self.users = self.users.with_providers(&cfg);
        self.setup = crate::setup::SetupService::new(self.users.clone());
        self.sso = crate::sso::SsoService::new(self.db.clone(), self.login.clone(), cfg);
        self
    }

    /// Sends invite links, invite requests and alerts by email.
    pub fn with_mailer(mut self, mailer: crate::mail::Mailer) -> AppState {
        self.alerts = self.alerts.with_mailer(mailer.clone());
        self.users = self.users.with_mailer(mailer);
        self.setup = crate::setup::SetupService::new(self.users.clone());
        self
    }
}
