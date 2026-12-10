use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// `GET /v1/domains`: where the console and apps are reached, and HTTPS.
#[derive(Serialize, ToSchema, Debug)]
pub struct DomainsDto {
    /// Caddy serves ports 80 and 443 for this server, so domains and HTTPS
    /// can be set here. False on a server installed without it.
    pub managed: bool,
    /// The server's public IP, for DNS records, if the installer found it.
    pub public_ip: Option<String>,
    /// `deploy.example.com`.
    pub console_domain: Option<String>,
    /// `example.com`: apps are `<app>.example.com`.
    pub apps_domain: Option<String>,
    /// Where Let's Encrypt sends notices about certificates.
    pub email: Option<String>,
    /// Where the console is reached now.
    pub public_url: String,
    /// Where apps are reached now, with `{app}`.
    pub apps_url: Option<String>,
    pub https: HttpsStatus,
}

/// The console's certificate.
#[derive(Serialize, ToSchema, Debug)]
pub struct HttpsStatus {
    /// `off` (no console domain), `waiting` (getting the certificate) or
    /// `ready` (the console is served over HTTPS at its domain).
    pub state: String,
    /// Why it isn't ready yet, from the last try.
    pub error: Option<String>,
}

/// `PUT /v1/domains`. A name that's new must already point at this server.
#[derive(Deserialize, ToSchema)]
pub struct UpdateDomains {
    /// None or empty: the console only at the server's IP.
    pub console_domain: Option<String>,
    /// None or empty: no apps domain.
    pub apps_domain: Option<String>,
    pub email: Option<String>,
}
