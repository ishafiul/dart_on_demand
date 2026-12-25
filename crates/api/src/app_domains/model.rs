use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// One of an app's own domains.
#[derive(Serialize, ToSchema, Debug)]
pub struct AppDomainDto {
    pub domain: String,
    /// The app is served there. Until then, make `records` and ask for a
    /// check.
    pub checked: bool,
    /// The app's main address: its other addresses lead here.
    pub main: bool,
    /// `https://www.example.com`
    pub url: String,
    /// The DNS records it needs.
    pub records: Vec<DnsRecord>,
}

/// A record to add at the domain's DNS provider.
#[derive(Serialize, ToSchema, Debug)]
pub struct DnsRecord {
    /// `A`, `CNAME` or `TXT`.
    pub kind: String,
    pub name: String,
    pub value: String,
}

#[derive(Deserialize, ToSchema)]
pub struct AddDomain {
    /// `www.example.com`
    pub domain: String,
}

#[derive(Deserialize, ToSchema)]
pub struct SetMainDomain {
    /// One of the app's checked domains; none: no main address, each address
    /// serves the app.
    pub domain: Option<String>,
}
