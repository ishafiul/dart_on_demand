//! Connections from the node to an app's real database: TCP to a checked
//! address, TLS that checks the certificate (unless the URL says otherwise),
//! and the login (password, MD5 or SCRAM-SHA-256).

use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::BytesMut;
use postgres_protocol::authentication::sasl::{ChannelBinding, ScramSha256};
use postgres_protocol::message::{backend::Message, frontend};
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

use super::addr;
use super::url::{DbUrl, Tls};

/// How long connecting and logging in may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

/// Where and how to connect: an app's database, and the TLS it needs.
pub struct Target {
    pub url: DbUrl,
    /// Shown to the database as `application_name`, so its own views show
    /// which app a connection is for.
    pub app: String,
    pub allow_private: bool,
    /// None with `sslmode=disable`.
    pub tls: Option<Arc<rustls::ClientConfig>>,
}

/// A logged-in connection, idle (ReadyForQuery received).
pub struct ServerConn {
    pub io: Box<dyn Io>,
    /// What the server said about itself at login (server_version, ...).
    pub params: Vec<(String, String)>,
    /// For cancelling a query on it.
    pub key: Option<(i32, i32)>,
    pub last_used: Instant,
}

impl Target {
    pub fn new(url: DbUrl, app: &str, allow_private: bool) -> Result<Target, String> {
        let tls = match url.tls {
            Tls::Disable => None,
            Tls::Require => Some(Arc::new(tls_config(None, false)?)),
            Tls::VerifyFull => Some(Arc::new(tls_config(url.root_cert.as_deref(), true)?)),
        };
        Ok(Target { url, app: app.to_string(), allow_private, tls })
    }

    /// TCP (and TLS) to the database, before any login.
    async fn open(&self) -> Result<Box<dyn Io>, String> {
        let u = &self.url;
        let addrs = addr::resolve(&u.host, u.port, self.allow_private).await?;
        let mut last = String::new();
        let mut tcp = None;
        for a in addrs {
            match TcpStream::connect(a).await {
                Ok(s) => {
                    tcp = Some(s);
                    break;
                }
                Err(e) => last = format!("connect to {a}: {e}"),
            }
        }
        let mut tcp = tcp.ok_or(last)?;
        let _ = tcp.set_nodelay(true);
        let Some(config) = &self.tls else { return Ok(Box::new(tcp)) };
        let mut b = BytesMut::new();
        frontend::ssl_request(&mut b);
        tcp.write_all(&b).await.map_err(|e| e.to_string())?;
        match tcp.read_u8().await.map_err(|e| e.to_string())? {
            b'S' => {}
            _ => {
                return Err(format!(
                    "{} doesn't offer TLS: add sslmode=disable to its URL to connect without it (only on a private network)",
                    u.host
                ))
            }
        }
        let name = ServerName::try_from(u.host.clone()).map_err(|_| format!("{} isn't a valid TLS name", u.host))?;
        let tls = tokio_rustls::TlsConnector::from(config.clone())
            .connect(name, tcp)
            .await
            .map_err(|e| format!("TLS with {}: {e}", u.host))?;
        Ok(Box::new(tls))
    }

    /// A new, logged-in connection.
    pub async fn connect(&self) -> Result<ServerConn, String> {
        tokio::time::timeout(CONNECT_TIMEOUT, self.login())
            .await
            .unwrap_or_else(|_| Err(format!("no answer from {} within {CONNECT_TIMEOUT:?}", self.url.host)))
    }

    async fn login(&self) -> Result<ServerConn, String> {
        let u = &self.url;
        let mut io = self.open().await?;
        let app_name = format!("dod/{}", self.app);
        let mut b = BytesMut::new();
        frontend::startup_message(
            [("user", u.user.as_str()), ("database", u.database.as_str()), ("application_name", app_name.as_str())],
            &mut b,
        )
        .map_err(|e| e.to_string())?;
        io.write_all(&b).await.map_err(|e| e.to_string())?;
        let mut buf = BytesMut::new();
        let mut params = Vec::new();
        let mut key = None;
        let mut scram: Option<ScramSha256> = None;
        loop {
            let reply = match next(&mut io, &mut buf).await? {
                Message::AuthenticationOk => None,
                Message::AuthenticationCleartextPassword => {
                    let mut b = BytesMut::new();
                    frontend::password_message(u.password.as_bytes(), &mut b).map_err(|e| e.to_string())?;
                    Some(b)
                }
                Message::AuthenticationMd5Password(body) => {
                    let hash = postgres_protocol::authentication::md5_hash(u.user.as_bytes(), u.password.as_bytes(), body.salt());
                    let mut b = BytesMut::new();
                    frontend::password_message(hash.as_bytes(), &mut b).map_err(|e| e.to_string())?;
                    Some(b)
                }
                Message::AuthenticationSasl(body) => {
                    use fallible_iterator::FallibleIterator;
                    let mut mechanisms = body.mechanisms();
                    let mut has = false;
                    while let Some(m) = mechanisms.next().map_err(|e| e.to_string())? {
                        has |= m == "SCRAM-SHA-256";
                    }
                    if !has {
                        return Err("the database asks for a login method the node doesn't support".into());
                    }
                    let s = ScramSha256::new(u.password.as_bytes(), ChannelBinding::unsupported());
                    let mut b = BytesMut::new();
                    frontend::sasl_initial_response("SCRAM-SHA-256", s.message(), &mut b).map_err(|e| e.to_string())?;
                    scram = Some(s);
                    Some(b)
                }
                Message::AuthenticationSaslContinue(body) => {
                    let s = scram.as_mut().ok_or("unexpected SASL message")?;
                    s.update(body.data()).map_err(|_| "SCRAM login failed".to_string())?;
                    let mut b = BytesMut::new();
                    frontend::sasl_response(s.message(), &mut b).map_err(|e| e.to_string())?;
                    Some(b)
                }
                Message::AuthenticationSaslFinal(body) => {
                    let s = scram.as_mut().ok_or("unexpected SASL message")?;
                    // Checks that the server knew the password too.
                    s.finish(body.data()).map_err(|_| "the database's SCRAM proof didn't match".to_string())?;
                    None
                }
                Message::ParameterStatus(p) => {
                    params.push((p.name().map_err(|e| e.to_string())?.to_string(), p.value().map_err(|e| e.to_string())?.to_string()));
                    None
                }
                Message::BackendKeyData(k) => {
                    key = Some((k.process_id(), k.secret_key()));
                    None
                }
                Message::ReadyForQuery(_) => {
                    return Ok(ServerConn { io, params, key, last_used: Instant::now() });
                }
                Message::ErrorResponse(e) => return Err(error_text(&e)),
                Message::NoticeResponse(_) => None,
                _ => return Err("unexpected message from the database during login".into()),
            };
            if let Some(b) = reply {
                io.write_all(&b).await.map_err(|e| e.to_string())?;
            }
        }
    }

    /// Asks the database to cancel the query running on connection `key`.
    pub async fn cancel(&self, key: (i32, i32)) -> Result<(), String> {
        let mut io = tokio::time::timeout(CONNECT_TIMEOUT, self.open()).await.map_err(|_| "timed out".to_string())??;
        let mut b = BytesMut::new();
        frontend::cancel_request(key.0, key.1, &mut b);
        io.write_all(&b).await.map_err(|e| e.to_string())?;
        let _ = io.shutdown().await;
        Ok(())
    }
}

impl ServerConn {
    /// Runs `sql` (simple protocol) and waits for ReadyForQuery. Returns the
    /// parameters it changed, and the transaction status.
    pub async fn simple(&mut self, sql: &str) -> Result<(Vec<(String, String)>, u8), String> {
        let mut b = BytesMut::new();
        frontend::query(sql, &mut b).map_err(|e| e.to_string())?;
        self.io.write_all(&b).await.map_err(|e| e.to_string())?;
        let mut buf = BytesMut::new();
        let mut changed = Vec::new();
        let mut failed = None;
        loop {
            match next(&mut self.io, &mut buf).await? {
                Message::ParameterStatus(p) => {
                    changed.push((p.name().map_err(|e| e.to_string())?.to_string(), p.value().map_err(|e| e.to_string())?.to_string()))
                }
                Message::ErrorResponse(e) => failed = Some(error_text(&e)),
                Message::ReadyForQuery(r) => {
                    return match failed {
                        Some(e) => Err(e),
                        None => Ok((changed, r.status())),
                    }
                }
                _ => {}
            }
        }
    }

    /// Makes it as good as new for the next session: ends any transaction,
    /// then drops everything the session set or made (settings, prepared
    /// statements, temporary tables, listeners, advisory locks).
    pub async fn reset(&mut self, status: u8) -> Result<(), String> {
        if status != b'I' {
            self.simple("ROLLBACK").await?;
        }
        let (_, status) = self.simple("DISCARD ALL").await?;
        if status != b'I' {
            return Err("still in a transaction after DISCARD ALL".into());
        }
        self.last_used = Instant::now();
        Ok(())
    }
}

/// Reads the next whole message.
async fn next(io: &mut Box<dyn Io>, buf: &mut BytesMut) -> Result<Message, String> {
    loop {
        if let Some(m) = Message::parse(buf).map_err(|e| e.to_string())? {
            return Ok(m);
        }
        if io.read_buf(buf).await.map_err(|e| e.to_string())? == 0 {
            return Err("the database closed the connection".into());
        }
    }
}

/// `the database says: <message> (<SQLSTATE>)`.
fn error_text(e: &postgres_protocol::message::backend::ErrorResponseBody) -> String {
    use fallible_iterator::FallibleIterator;
    let (mut msg, mut code) = (String::new(), String::new());
    let mut fields = e.fields();
    while let Ok(Some(f)) = fields.next() {
        match f.type_() {
            b'M' => msg = String::from_utf8_lossy(f.value_bytes()).into_owned(),
            b'C' => code = String::from_utf8_lossy(f.value_bytes()).into_owned(),
            _ => {}
        }
    }
    format!("the database says: {msg} ({code})")
}

fn tls_config(root_cert: Option<&std::path::Path>, verify: bool) -> Result<rustls::ClientConfig, String> {
    let builder = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?;
    if !verify {
        return Ok(builder.dangerous().with_custom_certificate_verifier(Arc::new(NoVerify)).with_no_client_auth());
    }
    let mut roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    if let Some(path) = root_cert {
        use rustls::pki_types::pem::PemObject;
        let certs = rustls::pki_types::CertificateDer::pem_file_iter(path)
            .map_err(|e| format!("sslrootcert {}: {e}", path.display()))?;
        for c in certs {
            roots.add(c.map_err(|e| format!("sslrootcert {}: {e}", path.display()))?).map_err(|e| e.to_string())?;
        }
    }
    Ok(builder.with_root_certificates(roots).with_no_client_auth())
}

/// `sslmode=require`: encrypted, but any certificate is accepted.
#[derive(Debug)]
struct NoVerify;

impl rustls::client::danger::ServerCertVerifier for NoVerify {
    fn verify_server_cert(
        &self,
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &[rustls::pki_types::CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        let algs = rustls::crypto::ring::default_provider().signature_verification_algorithms;
        rustls::crypto::verify_tls12_signature(message, cert, dss, &algs)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        let algs = rustls::crypto::ring::default_provider().signature_verification_algorithms;
        rustls::crypto::verify_tls13_signature(message, cert, dss, &algs)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::ring::default_provider().signature_verification_algorithms.supported_schemes()
    }
}
