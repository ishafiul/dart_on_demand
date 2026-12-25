//! Caddy, in front of the service and the node: it serves ports 80 and 443,
//! gets and renews the certificates, and passes requests on. The service
//! gives it its whole configuration (a Caddyfile, [`caddyfile`]) through
//! Caddy's admin API, on a Unix socket only the service's user can open
//! (`API_CADDY_ADMIN`, `/run/dod-caddy/admin.sock` from the installer).

use std::path::PathBuf;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Clone, Debug)]
pub struct Caddy {
    socket: PathBuf,
}

impl Caddy {
    pub fn new(socket: PathBuf) -> Caddy {
        Caddy { socket }
    }

    /// Replaces Caddy's configuration with this Caddyfile.
    pub async fn load(&self, caddyfile: &str) -> Result<(), String> {
        let (status, body) = self.call("POST", "/load", "text/caddyfile", caddyfile.as_bytes()).await?;
        match status {
            200 => Ok(()),
            s => Err(format!("Caddy refused the configuration ({s}): {}", body.trim())),
        }
    }

    /// One request on the admin socket: (status, body).
    async fn call(&self, method: &str, path: &str, ct: &str, body: &[u8]) -> Result<(u16, String), String> {
        let shown = self.socket.display();
        let go = async {
            let mut s = tokio::net::UnixStream::connect(&self.socket)
                .await
                .map_err(|e| format!("can't reach Caddy at {shown}: {e} (is dod-caddy running?)"))?;
            let head = format!(
                "{method} {path} HTTP/1.1\r\nHost: caddy\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            s.write_all(head.as_bytes()).await.map_err(|e| e.to_string())?;
            s.write_all(body).await.map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            s.read_to_end(&mut out).await.map_err(|e| e.to_string())?;
            let text = String::from_utf8_lossy(&out);
            let status = text
                .split_whitespace()
                .nth(1)
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| format!("unexpected answer from Caddy: {}", text.lines().next().unwrap_or("")))?;
            let body = text.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default();
            Ok((status, body))
        };
        // Loading a configuration with new certificates to get can take a while.
        tokio::time::timeout(Duration::from_secs(60), go).await.map_err(|_| "Caddy didn't answer in 60s".to_string())?
    }
}

/// What Caddy serves.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    /// The admin socket, kept in every configuration loaded.
    pub admin_socket: String,
    /// The service (`127.0.0.1:8100`) and the node (`127.0.0.1:8080`).
    pub api: String,
    pub node: String,
    /// The console's domain, with a certificate.
    pub console: Option<String>,
    /// HTTPS works for the console's domain: the server's IP sends people
    /// there instead of serving the console over plain HTTP.
    pub console_ready: bool,
    /// Apps are `<app>.<domain>`, each with its own certificate, got the
    /// first time someone visits.
    pub apps: Option<String>,
    /// Apps' own domains, checked. Each gets its certificate the first time
    /// someone visits.
    pub own: Vec<String>,
    /// Without an apps domain: where apps are reached over plain HTTP, a
    /// host pattern (`*.203.0.113.7.sslip.io`).
    pub plain_apps: Option<String>,
    /// For notices from Let's Encrypt.
    pub email: Option<String>,
    /// Certificates from Caddy's own authority instead of Let's Encrypt,
    /// for trying this on a machine the internet can't reach.
    pub local_certs: bool,
    /// For tests on a machine that has them in use; 80 and 443 otherwise.
    pub http_port: u16,
    pub https_port: u16,
}

/// Caddy's whole configuration.
pub fn caddyfile(p: &Plan) -> String {
    let (http, https) = (if p.http_port == 0 { 80 } else { p.http_port }, if p.https_port == 0 { 443 } else { p.https_port });
    let mut c = String::from("# Written by the deploy service (Domains & HTTPS in the console). Changes here are replaced.\n{\n");
    c += &format!("\tadmin unix/{}\n", p.admin_socket);
    if http != 80 {
        c += &format!("\thttp_port {http}\n");
    }
    if https != 443 {
        c += &format!("\thttps_port {https}\n");
    }
    if p.local_certs {
        c += "\tlocal_certs\n";
    }
    if let Some(e) = &p.email {
        c += &format!("\temail {e}\n");
    }
    // An app's certificate only for an app that exists, so strangers can't
    // make this server ask for certificates for any name.
    c += &format!("\ton_demand_tls {{\n\t\task http://{}/caddy/ask\n\t}}\n}}\n", p.api);

    if let Some(d) = &p.console {
        c += &format!("\n{d} {{\n\treverse_proxy {}\n}}\n", p.api);
    }
    if let Some(d) = &p.apps {
        c += &format!("\n*.{d} {{\n\ttls {{\n\t\ton_demand\n\t}}\n\treverse_proxy {}\n}}\n", p.node);
    } else if let Some(h) = &p.plain_apps {
        // Domain checks for a name under it still reach the service.
        c += &format!(
            "\nhttp://{h} {{\n\thandle /.well-known/dod-check/* {{\n\t\treverse_proxy {}\n\t}}\n\thandle {{\n\t\treverse_proxy {}\n\t}}\n}}\n",
            p.api, p.node
        );
    }
    if !p.own.is_empty() {
        c += &format!("\n{} {{\n\ttls {{\n\t\ton_demand\n\t}}\n\treverse_proxy {}\n}}\n", p.own.join(", "), p.node);
    }
    // Any other name on port 80, such as the server's IP: the console over
    // plain HTTP until HTTPS works, then a redirect there. Domain checks
    // still reach the service, and so do the reports of nodes that joined
    // over the IP: the answer moves them to HTTPS. Nothing else they fetch
    // (the bucket's keys, app secrets) goes over plain HTTP any more.
    c += &format!("\n:{http} {{\n\thandle /.well-known/dod-check/* {{\n\t\treverse_proxy {}\n\t}}\n", p.api);
    match (&p.console, p.console_ready) {
        (Some(d), true) => {
            c += &format!("\thandle /v1/node/report {{\n\t\treverse_proxy {}\n\t}}\n", p.api);
            c += &format!("\thandle {{\n\t\tredir https://{d}{{uri}}\n\t}}\n");
        }
        _ => c += &format!("\thandle {{\n\t\treverse_proxy {}\n\t}}\n", p.api),
    }
    c += "}\n";
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> Plan {
        Plan {
            admin_socket: "/run/dod-caddy/admin.sock".into(),
            api: "127.0.0.1:8100".into(),
            node: "127.0.0.1:8080".into(),
            plain_apps: Some("*.203.0.113.7.sslip.io".into()),
            ..Default::default()
        }
    }

    #[test]
    fn before_a_domain_everything_is_plain_http() {
        let c = caddyfile(&plan());
        assert!(c.contains("admin unix//run/dod-caddy/admin.sock"));
        assert!(c.contains("http://*.203.0.113.7.sslip.io {"));
        assert!(c.contains("\thandle {\n\t\treverse_proxy 127.0.0.1:8080"));
        assert!(c.contains(":80 {") && c.contains("handle {\n\t\treverse_proxy 127.0.0.1:8100"));
        assert!(!c.contains("redir") && !c.contains("http_port"));
    }

    #[test]
    fn apps_own_domains_go_to_the_node() {
        assert!(!caddyfile(&plan()).contains("on_demand\n"));
        let c = caddyfile(&Plan { own: vec!["a.com".into(), "www.a.com".into()], ..plan() });
        assert!(c.contains("\na.com, www.a.com {\n\ttls {\n\t\ton_demand\n\t}\n\treverse_proxy 127.0.0.1:8080\n}\n"), "{c}");
    }

    #[test]
    fn with_domains() {
        let p = Plan {
            console: Some("deploy.example.com".into()),
            apps: Some("example.com".into()),
            email: Some("ops@example.com".into()),
            ..plan()
        };
        let c = caddyfile(&p);
        assert!(c.contains("\temail ops@example.com\n"));
        assert!(c.contains("deploy.example.com {\n\treverse_proxy 127.0.0.1:8100"));
        assert!(c.contains("*.example.com {\n\ttls {\n\t\ton_demand"));
        assert!(!c.contains("sslip.io"), "the apps domain replaces plain-HTTP apps");
        assert!(!c.contains("redir"), "the IP keeps the console until HTTPS works");

        let c = caddyfile(&Plan { console_ready: true, ..p });
        assert!(c.contains("redir https://deploy.example.com{uri}"));
        assert!(c.contains("handle /v1/node/report {"), "nodes that joined over the IP hear about HTTPS");
        assert!(!c.contains("/v1/node/*"));
    }
}
