//! Whether a name's certificate works, now and for a while longer.

use std::io::ErrorKind;
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use rustls::pki_types::{ServerName, UnixTime};
use rustls::time_provider::TimeProvider;
use rustls::{CertificateError, ClientConfig, ClientConnection, RootCertStore};

/// Certificates are renewed weeks before they end: one with less left than
/// this wasn't.
pub const WEEK: Duration = Duration::from_secs(7 * 24 * 3600);

/// Judges certificates as if it were this moment.
#[derive(Debug)]
struct At(UnixTime);

impl TimeProvider for At {
    fn current_time(&self) -> Option<UnixTime> {
        Some(self.0)
    }
}

/// The certificate authorities browsers trust.
pub fn public_roots() -> RootCertStore {
    RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() }
}

/// Err: what is wrong with the certificate `addr` shows for `domain`, or
/// will be at the time `at`.
pub fn check(addr: SocketAddr, domain: &str, roots: RootCertStore, at: SystemTime) -> Result<(), String> {
    let name = ServerName::try_from(domain.to_string()).map_err(|_| format!("{domain} isn't a domain name"))?;
    let at = UnixTime::since_unix_epoch(at.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default());
    let config = ClientConfig::builder_with_details(Arc::new(rustls::crypto::ring::default_provider()), Arc::new(At(at)))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let mut conn = ClientConnection::new(Arc::new(config), name).map_err(|e| e.to_string())?;
    let answers = |e: std::io::Error| match e.kind() {
        ErrorKind::ConnectionRefused => "Nothing answers HTTPS requests on this server.".to_string(),
        ErrorKind::WouldBlock | ErrorKind::TimedOut => "HTTPS requests get no answer on this server.".to_string(),
        _ => format!("HTTPS requests fail: {e}."),
    };
    let mut tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(10)).map_err(answers)?;
    // The first request for a name can wait for its certificate.
    tcp.set_read_timeout(Some(Duration::from_secs(60))).map_err(answers)?;
    tcp.set_write_timeout(Some(Duration::from_secs(10))).map_err(answers)?;
    while conn.is_handshaking() {
        if let Err(e) = conn.complete_io(&mut tcp) {
            let tls = e.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>());
            return Err(match tls {
                Some(rustls::Error::InvalidCertificate(CertificateError::Expired | CertificateError::ExpiredContext { .. })) => {
                    "Its certificate ends within a week, and wasn't renewed.".into()
                }
                Some(rustls::Error::AlertReceived(_)) => "It has no certificate: getting one failed.".into(),
                Some(e) => format!("Its certificate isn't valid: {e}."),
                None => answers(e),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};

    // Made with openssl for shop.example, valid from 2026-01-01 to 2026-04-01.
    const ROOT: &[u8] = include_bytes!("testdata/root.der");
    const CERT: &[u8] = include_bytes!("testdata/shop.der");
    const KEY: &[u8] = include_bytes!("testdata/shop-key.der");

    /// Answers one connection with the certificate, or without one.
    fn serve(cert: bool) -> SocketAddr {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth();
        let config = if cert {
            config
                .with_single_cert(vec![CertificateDer::from(CERT)], PrivateKeyDer::try_from(KEY).unwrap())
                .unwrap()
        } else {
            config.with_cert_resolver(Arc::new(rustls::server::ResolvesServerCertUsingSni::new()))
        };
        std::thread::spawn(move || {
            let mut conn = rustls::ServerConnection::new(Arc::new(config)).unwrap();
            let (mut tcp, _) = l.accept().unwrap();
            while conn.is_handshaking() && conn.complete_io(&mut tcp).is_ok() {}
        });
        addr
    }

    #[test]
    fn a_certificate_must_last() {
        let mut roots = RootCertStore::empty();
        roots.add(CertificateDer::from(ROOT)).unwrap();
        let day = |n: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(1_767_225_600 + n * 24 * 3600);
        let check = |addr, domain, at| check(addr, domain, roots.clone(), at);

        assert_eq!(check(serve(true), "shop.example", day(30)), Ok(()));
        // 88 days in, with a week added: it ends before that.
        assert!(check(serve(true), "shop.example", day(88) + WEEK).unwrap_err().contains("wasn't renewed"));
        assert!(check(serve(true), "other.example", day(30)).unwrap_err().contains("isn't valid"));
        assert!(check(serve(false), "shop.example", day(30)).unwrap_err().contains("no certificate"));
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        assert!(check(closed, "shop.example", day(30)).unwrap_err().contains("Nothing answers"));
    }
}
