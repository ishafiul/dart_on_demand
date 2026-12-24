//! Where the service and its apps are reached from outside, shared by every
//! service. It starts from `API_PUBLIC_URL` and `API_APP_URL`, and changes
//! while the service runs when an admin sets a domain in the console
//! ([`crate::domains`]): invite links, secure cookies, app addresses and the
//! join command follow at once.

use std::sync::{Arc, RwLock};

use store::url::AppUrls;

#[derive(Clone)]
pub struct Site(Arc<RwLock<Urls>>);

struct Urls {
    public_url: String,
    app_url: Option<AppUrls>,
}

impl Site {
    pub fn new(public_url: &str, app_url: Option<AppUrls>) -> Site {
        Site(Arc::new(RwLock::new(Urls { public_url: public_url.trim_end_matches('/').to_string(), app_url })))
    }

    /// `https://deploy.example.com`, without a trailing `/`.
    pub fn public_url(&self) -> String {
        self.0.read().unwrap().public_url.clone()
    }

    /// Where apps are reached, `https://{app}.example.com`, if known.
    pub fn app_url(&self) -> Option<AppUrls> {
        self.0.read().unwrap().app_url.clone()
    }

    /// Reached over HTTPS: cookies get `Secure`.
    pub fn secure(&self) -> bool {
        self.public_url().starts_with("https://")
    }

    /// Reached only from this machine.
    pub fn loopback(&self) -> bool {
        let url = self.public_url();
        let host = url.split("://").last().unwrap_or_default().split('/').next().unwrap_or_default();
        host.starts_with("[::1]") || matches!(host.split(':').next(), Some("localhost" | "127.0.0.1"))
    }

    pub fn set_public_url(&self, url: &str) {
        self.0.write().unwrap().public_url = url.trim_end_matches('/').to_string();
    }

    pub fn set_app_url(&self, url: Option<AppUrls>) {
        self.0.write().unwrap().app_url = url;
    }
}
