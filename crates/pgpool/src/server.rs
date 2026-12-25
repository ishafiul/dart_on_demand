//! Connections from the node to an app's real database: TCP to a checked
//! address, TLS that checks the certificate (unless the URL says otherwise),
//! and the login (password, MD5 or SCRAM-SHA-256). Over TLS, a SCRAM login
//! is bound to the connection when the database offers it
//! (SCRAM-SHA-256-PLUS, `tls-server-end-point`): a man in the middle with
//! another certificate can't relay it, even with `sslmode=require`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::BytesMut;
use postgres_protocol::authentication::sasl::{ChannelBinding, ScramSha256};
use postgres_protocol::message::{backend::Message, frontend};
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

use super::addr;
use super::url::{Binding, DbUrl, Tls};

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
    pub fn new(url: DbUrl, app: &str, allow_private: bool, ca_dir: &std::path::Path) -> Result<Target, String> {
        let tls = match url.tls {
            Tls::Disable => None,
            Tls::Require => Some(Arc::new(tls_config(None, false)?)),
            Tls::VerifyFull => {
                let ca = url.root_cert.as_deref().map(|p| read_ca(ca_dir, p)).transpose()?;
                Some(Arc::new(tls_config(ca.as_deref(), true)?))
            }
        };
        Ok(Target { url, app: app.to_string(), allow_private, tls })
    }

    /// TCP (and TLS) to the database, before any login.
    async fn open(&self) -> Result<Box<dyn Io>, String> {
        self.open_tls().await.map(|(io, _)| io)
    }

    /// [`Self::open`], and over TLS the server's certificate (DER).
    async fn open_tls(&self) -> Result<(Box<dyn Io>, Option<Vec<u8>>), String> {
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
        let Some(config) = &self.tls else { return Ok((Box::new(tcp), None)) };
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
        let cert = tls.get_ref().1.peer_certificates().and_then(|c| c.first()).map(|c| c.as_ref().to_vec());
        Ok((Box::new(tls), cert))
    }

    /// A new, logged-in connection.
    pub async fn connect(&self) -> Result<ServerConn, String> {
        tokio::time::timeout(CONNECT_TIMEOUT, self.login())
            .await
            .unwrap_or_else(|_| Err(format!("no answer from {} within {CONNECT_TIMEOUT:?}", self.url.host)))
    }

    async fn login(&self) -> Result<ServerConn, String> {
        let u = &self.url;
        let (mut io, cert) = self.open_tls().await?;
        // What a bound login sends: the hash of the certificate this
        // connection got (None without TLS, or for a certificate whose
        // signature names no hash, like Ed25519).
        let end_point = cert.as_deref().and_then(end_point_hash);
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
        // Whether the server proved it knows the password, over this very TLS
        // connection; and whether it let the login through.
        let (mut binding_asked, mut bound, mut authenticated) = (false, false, false);
        let unbound = "channel_binding=require, but the database let the login through without SCRAM channel binding";
        loop {
            let reply = match next(&mut io, &mut buf).await? {
                Message::AuthenticationOk => {
                    if u.binding == Binding::Require && !bound {
                        return Err(unbound.into());
                    }
                    authenticated = true;
                    None
                }
                // Before anything is sent: a fake server only has to ask.
                Message::AuthenticationCleartextPassword | Message::AuthenticationMd5Password(_) if u.binding == Binding::Require => {
                    return Err("channel_binding=require, but the database asked for the password without SCRAM: nothing was sent".into())
                }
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
                    let (mut plain, mut plus) = (false, false);
                    while let Some(m) = mechanisms.next().map_err(|e| e.to_string())? {
                        plain |= m == "SCRAM-SHA-256";
                        plus |= m == "SCRAM-SHA-256-PLUS";
                    }
                    let (mechanism, binding) = match (u.binding, &end_point, plus) {
                        (Binding::Prefer | Binding::Require, Some(hash), true) => {
                            binding_asked = true;
                            ("SCRAM-SHA-256-PLUS", ChannelBinding::tls_server_end_point(hash.clone()))
                        }
                        (Binding::Require, None, _) if cert.is_some() => {
                            return Err("channel_binding=require, but the database's certificate can't be bound (its signature names no hash)".into())
                        }
                        (Binding::Require, _, _) => {
                            return Err("channel_binding=require, but the database doesn't offer SCRAM-SHA-256-PLUS".into())
                        }
                        // Over TLS, says it could bind: a server that offers
                        // PLUS but had it stripped on the way then refuses.
                        (Binding::Prefer, Some(_), false) if plain => ("SCRAM-SHA-256", ChannelBinding::unrequested()),
                        _ if plain => ("SCRAM-SHA-256", ChannelBinding::unsupported()),
                        _ => return Err("the database asks for a login method the node doesn't support".into()),
                    };
                    let s = ScramSha256::new(u.password.as_bytes(), binding);
                    let mut b = BytesMut::new();
                    frontend::sasl_initial_response(mechanism, s.message(), &mut b).map_err(|e| e.to_string())?;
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
                    bound = binding_asked;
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
                Message::ReadyForQuery(_) if !authenticated => return Err("the database skipped the login".into()),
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

/// The `tls-server-end-point` channel binding (RFC 5929) for a certificate:
/// its hash with the hash function of its own signature, SHA-256 for MD5 or
/// SHA-1. None if its signature names no hash (Ed25519) or one this can't do.
pub fn end_point_hash(cert: &[u8]) -> Option<Vec<u8>> {
    use ring::digest::{digest, SHA256, SHA384, SHA512};
    let algo = match signature_hash(cert)? {
        SigHash::Sha256 => &SHA256,
        SigHash::Sha384 => &SHA384,
        SigHash::Sha512 => &SHA512,
    };
    Some(digest(algo, cert).as_ref().to_vec())
}

#[derive(Debug, PartialEq)]
enum SigHash {
    Sha256,
    Sha384,
    Sha512,
}

/// The hash a certificate's `signatureAlgorithm` names, with MD5 and SHA-1
/// raised to SHA-256 as RFC 5929 says.
fn signature_hash(cert: &[u8]) -> Option<SigHash> {
    // Certificate ::= SEQUENCE { tbsCertificate, signatureAlgorithm, signature }
    let (_, body, _) = der(cert)?;
    let (_, _, rest) = der(body)?; // tbsCertificate
    let (tag, alg, _) = der(rest)?; // AlgorithmIdentifier ::= SEQUENCE { OID, params }
    if tag != 0x30 {
        return None;
    }
    let (tag, oid, params) = der(alg)?;
    if tag != 0x06 {
        return None;
    }
    const RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01]; // 1.2.840.113549.1.1
    const ECDSA: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04]; // 1.2.840.10045.4
    const DSA_SHA1: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x38, 0x04, 0x03]; // 1.2.840.10040.4.3
    const NIST_SIG: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03]; // 2.16.840.1.101.3.4.3
    match oid {
        [p @ .., last] if p == RSA => match last {
            0x04 | 0x05 | 0x0b => Some(SigHash::Sha256), // md5, sha1, sha256 WithRSAEncryption
            0x0c => Some(SigHash::Sha384),
            0x0d => Some(SigHash::Sha512),
            0x0a => pss_hash(params), // RSASSA-PSS: the hash is in its parameters
            _ => None,
        },
        [p @ .., 0x01] if p == ECDSA => Some(SigHash::Sha256), // ecdsa-with-SHA1
        [p @ .., 0x03, n] if p == ECDSA => match n {
            0x02 => Some(SigHash::Sha256),
            0x03 => Some(SigHash::Sha384),
            0x04 => Some(SigHash::Sha512),
            _ => None,
        },
        o if o == DSA_SHA1 => Some(SigHash::Sha256),
        [p @ .., 0x02] if p == NIST_SIG => Some(SigHash::Sha256), // dsa-with-sha256
        _ => None,
    }
}

/// RSASSA-PSS-params ::= SEQUENCE { hashAlgorithm [0] AlgorithmIdentifier
/// DEFAULT sha1, ... }: its hash, SHA-1 raised to SHA-256.
fn pss_hash(params: &[u8]) -> Option<SigHash> {
    let (tag, seq, _) = der(params)?;
    if tag != 0x30 {
        return None;
    }
    let Some((0xa0, explicit, _)) = der(seq) else { return Some(SigHash::Sha256) };
    let (_, alg, _) = der(explicit)?;
    let (tag, oid, _) = der(alg)?;
    const SHA2: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02]; // 2.16.840.1.101.3.4.2
    const SHA1: &[u8] = &[0x2b, 0x0e, 0x03, 0x02, 0x1a];
    match oid {
        _ if tag != 0x06 => None,
        o if o == SHA1 => Some(SigHash::Sha256),
        [p @ .., 0x01] if p == SHA2 => Some(SigHash::Sha256),
        [p @ .., 0x02] if p == SHA2 => Some(SigHash::Sha384),
        [p @ .., 0x03] if p == SHA2 => Some(SigHash::Sha512),
        _ => None,
    }
}

/// One DER element at the start of `b`: (tag, contents, what follows).
fn der(b: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, b) = b.split_first()?;
    let (&first, b) = b.split_first()?;
    let (len, b) = if first < 0x80 {
        (first as usize, b)
    } else {
        let n = (first & 0x7f) as usize;
        if n == 0 || n > 4 || b.len() < n {
            return None;
        }
        (b[..n].iter().fold(0usize, |acc, &x| (acc << 8) | x as usize), &b[n..])
    };
    (b.len() >= len).then(|| (tag, &b[..len], &b[len..]))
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

/// Largest CA file read (AWS RDS's bundle for all regions is 165 KB).
const MAX_CA: u64 = 2 << 20;

/// The CA file an app's URL names. The URL comes from the app, and the node
/// opens the file as itself, so only a file directly in `dir`, which the
/// operator fills, will do: its name alone, or its full path.
fn read_ca(dir: &std::path::Path, path: &std::path::Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    use std::path::{Component, Path};
    let name = if path.is_absolute() { path.strip_prefix(dir).unwrap_or(Path::new("")) } else { path };
    let mut parts = name.components();
    let (Some(Component::Normal(name)), None) = (parts.next(), parts.next()) else {
        return Err(format!("sslrootcert must be the name of a file in {} on the node", dir.display()));
    };
    let err = |e: std::io::Error| format!("sslrootcert {}: {e}", name.display());
    let file = dir.join(name);
    let meta = std::fs::metadata(&file).map_err(err)?;
    if !meta.is_file() || meta.len() > MAX_CA {
        return Err(format!("sslrootcert {}: not a file of at most {} MB", name.display(), MAX_CA >> 20));
    }
    let mut pem = Vec::new();
    std::fs::File::open(&file).map_err(err)?.take(MAX_CA).read_to_end(&mut pem).map_err(err)?;
    Ok(pem)
}

/// `root_cert`: PEM, trusted besides the public CAs.
fn tls_config(root_cert: Option<&[u8]>, verify: bool) -> Result<rustls::ClientConfig, String> {
    let builder = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?;
    if !verify {
        return Ok(builder.dangerous().with_custom_certificate_verifier(Arc::new(NoVerify)).with_no_client_auth());
    }
    let mut roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    if let Some(pem) = root_cert {
        use rustls::pki_types::pem::PemObject;
        for c in rustls::pki_types::CertificateDer::pem_slice_iter(pem) {
            roots.add(c.map_err(|e| format!("sslrootcert: {e}"))?).map_err(|e| format!("sslrootcert: {e}"))?;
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

#[cfg(test)]
mod binding_tests {
    use super::end_point_hash;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn a_ca_file_only_from_the_nodes_folder() {
        let base = std::env::temp_dir().join(format!("pgpool-ca-{}", std::process::id()));
        let dir = base.join("ca");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("rds.pem"), "pem").unwrap();
        std::fs::write(base.join("secret"), "x").unwrap();
        let read = |p: &str| super::read_ca(&dir, std::path::Path::new(p));
        assert_eq!(read("rds.pem").unwrap(), b"pem");
        assert_eq!(read(dir.join("rds.pem").to_str().unwrap()).unwrap(), b"pem");
        for bad in ["/dev/zero", "/etc/passwd", "../secret", "sub/../rds.pem", "sub", "", ".."] {
            assert!(read(bad).is_err(), "{bad}");
        }
        // Outside the folder, it doesn't say whether the file exists.
        assert_eq!(read("/etc/passwd"), read("/etc/no-such-file"));
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// Self-signed test certificates (tests/certs), and the hash openssl
    /// gives for each: `openssl dgst -<hash> <cert>.der`.
    #[test]
    fn hashes_each_certificate_with_its_signatures_hash() {
        let cases: [(&[u8], &str); 4] = [
            (include_bytes!("../tests/certs/rsa_sha256.der"), "9d2a24288f46ea768bee240253c54ece7e1c015e4fde158d7269846265034c2b"),
            (
                include_bytes!("../tests/certs/ecdsa_sha384.der"),
                "f642b2a9a544b069e5e5f2264719b20c31e06e440d7e8c5ee30d9b9116a78c02ba3db52172955decece53354147c1b14",
            ),
            (
                include_bytes!("../tests/certs/rsa_pss_sha512.der"),
                "d4c5652e3df7811002663bd6c723eac398b48c592d49191ffaf58f2823ad72608a55503d4e5b351c707ce1127d062c1e2fde31d0eeef7a0299fe13f49df20cc7",
            ),
            // SHA-1 signatures bind with SHA-256 (RFC 5929).
            (include_bytes!("../tests/certs/rsa_sha1.der"), "326c17c036fcaba3625cd6ebea8b85c892984dc29caf757600adc08fb60f6ac9"),
        ];
        for (cert, want) in cases {
            assert_eq!(end_point_hash(cert).map(|h| hex(&h)).as_deref(), Some(want));
        }
    }

    #[test]
    fn cant_bind_what_names_no_hash() {
        assert_eq!(end_point_hash(include_bytes!("../tests/certs/ed25519.der")), None);
        for junk in [&b""[..], b"\x30", b"\x30\x84\xff\xff\xff\xff", b"\x30\x03\x02\x01\x00"] {
            assert_eq!(end_point_hash(junk), None);
        }
    }
}

#[cfg(test)]
mod login_tests {
    use super::*;

    /// A database on this machine that answers the first message with
    /// `answer`; what it was sent after that.
    async fn login_to(answer: &'static [u8], binding: Binding) -> (Result<(), String>, Vec<u8>) {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let n = s.read_u32().await.unwrap();
            let mut startup = vec![0; n as usize - 4];
            s.read_exact(&mut startup).await.unwrap();
            s.write_all(answer).await.unwrap();
            let mut got = Vec::new();
            let _ = tokio::time::timeout(Duration::from_millis(300), s.read_to_end(&mut got)).await;
            got
        });
        // Without TLS, as a man in the middle ends it: what matters here is
        // what the node does with the messages.
        let mut url = DbUrl::parse("DB", &format!("postgres://bob:hunter2@127.0.0.1:{port}/db?sslmode=disable")).unwrap();
        url.binding = binding;
        let t = Target::new(url, "shop", true, std::path::Path::new("/nowhere")).unwrap();
        let r = tokio::time::timeout(Duration::from_secs(1), t.login()).await.unwrap_or(Err("waits".into())).map(|_| ());
        (r, server.await.unwrap())
    }

    const CLEARTEXT: &[u8] = b"R\0\0\0\x08\0\0\0\x03";
    const MD5: &[u8] = b"R\0\0\0\x0c\0\0\0\x05salt";
    const OK: &[u8] = b"R\0\0\0\x08\0\0\0\0";
    const READY: &[u8] = b"Z\0\0\0\x05I";

    #[tokio::test]
    async fn require_never_sends_a_password_a_fake_server_asks_for() {
        for ask in [CLEARTEXT, MD5] {
            // Given channel_binding=require, when the server asks for the password itself
            let (r, got) = login_to(ask, Binding::Require).await;
            // Then the login fails and nothing was sent
            assert!(r.unwrap_err().contains("nothing was sent"));
            assert!(got.is_empty(), "{got:?}");
            // And without it, the password goes as before
            let (_, got) = login_to(ask, Binding::Prefer).await;
            assert_eq!(got.first(), Some(&b'p'));
        }
    }

    #[tokio::test]
    async fn a_server_cant_skip_the_login() {
        // Given a server that says ready without letting the login through
        for binding in [Binding::Require, Binding::Prefer] {
            assert!(login_to(READY, binding).await.0.unwrap_err().contains("skipped the login"));
        }
        // And one that lets it through unasked
        assert!(login_to(OK, Binding::Require).await.0.unwrap_err().contains("without SCRAM"));
    }
}
