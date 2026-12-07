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
    pub apps: AppService,
    pub nodes: NodeService,
    pub secrets: SecretService,
    pub login: LoginService,
    pub live: crate::live::LiveService,
    pub kv: crate::kv::KvService,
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
        let login = LoginService::new(db.clone(), public_url.to_string());
        let bucket = Arc::new(bucket);
        let kv = crate::kv::KvService::new(bucket.clone());
        let apps = AppService::new(db.clone(), bucket, teams.clone(), tmp_dir, max_build, app_url);
        AppState {
            users: UserService::new(db.clone(), login.clone(), public_url),
            login,
            tokens: TokenService::new(db.clone()),
            nodes: NodeService::new(db.clone()),
            secrets: SecretService::new(db.clone(), master, apps.clone()),
            live: crate::live::LiveService::new(db, apps.clone()),
            apps,
            teams,
            kv,
        }
    }

    /// Lets pages on these origins (`https://example.com`) send invite
    /// requests from the browser (`API_SITE_ORIGINS`).
    pub fn with_site_origins(mut self, origins: Vec<String>) -> AppState {
        self.users = self.users.with_site_origins(origins);
        self
    }

    /// Sends invite links and invite requests by email.
    pub fn with_mailer(mut self, mailer: crate::mail::Mailer) -> AppState {
        self.users = self.users.with_mailer(mailer);
        self
    }
}
