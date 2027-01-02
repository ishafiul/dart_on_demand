use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

/// Whether apps can be deployed from GitHub here, and what you still have to
/// do for it.
#[derive(Serialize, ToSchema)]
pub struct GithubStatus {
    /// This server's GitHub App; none until an admin makes it.
    pub app: Option<GithubAppDto>,
    /// The GitHub account you signed in with, for a few hours at most.
    pub signed_in_as: Option<String>,
    /// GitHub's runners can't reach this server at the address it has.
    pub local_only: bool,
}

#[derive(Serialize, ToSchema)]
pub struct GithubAppDto {
    pub name: String,
    /// Its page on GitHub.
    pub url: String,
    /// Where someone gives it repositories.
    pub install_url: String,
}

#[derive(Deserialize, ToSchema)]
pub struct NewGithubApp {
    /// The GitHub organization that owns it; none: your own account.
    #[serde(default)]
    pub organization: Option<String>,
    /// The console's page to come back to.
    #[serde(default)]
    pub next: String,
}

/// What the browser posts to GitHub, as the form field `manifest`.
#[derive(Serialize, ToSchema)]
pub struct GithubManifest {
    pub url: String,
    /// JSON.
    pub manifest: String,
}

#[derive(Deserialize, ToSchema)]
pub struct GithubSignIn {
    /// The console's page to come back to.
    #[serde(default)]
    pub next: String,
}

#[derive(Serialize, ToSchema)]
pub struct GithubSignInAt {
    /// Send the browser there.
    pub url: String,
}

/// A repository you can push to, that the GitHub App can reach.
#[derive(Serialize, ToSchema)]
pub struct GithubRepoDto {
    /// `owner/name`.
    pub repo: String,
    pub private: bool,
    pub default_branch: String,
}

/// An app's repository.
#[derive(Serialize, ToSchema)]
pub struct AppGithub {
    /// None: it isn't connected to one.
    pub connected: Option<ConnectedRepo>,
}

#[derive(Serialize, ToSchema)]
pub struct ConnectedRepo {
    /// `owner/name`.
    pub repo: String,
    pub url: String,
    /// Pushes to it deploy the app.
    pub branch: String,
    /// The project's folder in the repository; empty: all of it.
    pub path: String,
    /// What the workflow runs in that folder before it deploys; empty:
    /// nothing.
    pub build: String,
    /// Pull requests get a preview each.
    pub previews: bool,
    /// The workflow's file in the repository.
    pub workflow: String,
    /// The last pull request that adds or changes that file.
    pub pull_request: Option<String>,
    /// Whose deploys these are; none if that account is gone.
    pub by: Option<String>,
    pub since: DateTime<Utc>,
    /// When a run of the workflow last asked to deploy. None: none did yet.
    pub used_at: Option<DateTime<Utc>>,
}

#[derive(Deserialize, ToSchema)]
pub struct ConnectRepo {
    /// `owner/name`: one you can push to, that the GitHub App can reach.
    pub repo: String,
    /// Default: the repository's.
    #[serde(default)]
    pub branch: Option<String>,
    /// The project's folder in the repository; default: all of it.
    #[serde(default)]
    pub path: String,
    /// Shell commands the workflow runs in that folder before it deploys,
    /// like `npm ci && npm run build`; default: none.
    #[serde(default)]
    pub build: String,
    /// Give each pull request a preview.
    #[serde(default = "yes")]
    pub previews: bool,
}

fn yes() -> bool {
    true
}

/// What to change; what's left out stays.
#[derive(Deserialize, ToSchema)]
pub struct ChangeRepo {
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    /// To change it, sign in with GitHub as someone who can push to the
    /// repository.
    #[serde(default)]
    pub build: Option<String>,
    #[serde(default)]
    pub previews: Option<bool>,
}

/// A new app, deployed from GitHub from the start.
#[derive(Deserialize, ToSchema)]
pub struct ImportRepo {
    /// What the team calls the app.
    pub name: String,
    /// The team that gets it. Default: your only team.
    #[serde(default)]
    pub team: Option<String>,
    #[serde(flatten)]
    pub from: ConnectRepo,
}

#[derive(Serialize, ToSchema)]
pub struct ImportedApp {
    /// The app's id.
    pub app: String,
}

#[derive(Serialize, ToSchema)]
pub struct WorkflowPullRequest {
    /// The pull request with the workflow. None: the branch has it already.
    pub url: Option<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct RunIdentity {
    /// What GitHub gave the run to prove what it is (OpenID Connect), for
    /// this server's address as the audience.
    pub token: String,
    /// The app's id or name. Needed when the repository has several.
    #[serde(default)]
    pub app: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct RunToken {
    /// An API token for the one app.
    pub token: String,
    /// The app's id.
    pub app: String,
    pub expires_at: DateTime<Utc>,
    /// It can deploy and delete previews, and not change the app itself.
    pub previews_only: bool,
}

/// What GitHub's pages send the browser back with.
#[derive(Deserialize, IntoParams)]
pub struct Back {
    pub code: Option<String>,
    #[serde(default)]
    pub state: String,
}
