//! How nodes prove who they are: TLS 1.3 where both sides show a bare public
//! key (RFC 7250), with no certificates, names or expiry dates. A key counts
//! if it is on the list the deploy service gave this node.

use std::fmt;
use std::future::Future;
use std::io;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use base64::Engine;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{ring as provider, verify_tls13_signature_with_raw_key, CryptoProvider};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, SubjectPublicKeyInfoDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::sign::CertifiedKey;
use rustls::{CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName, Error, ServerConfig, SignatureScheme};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

/// This node's key pair, kept in `RUNTIME_DATA/peer-key`.
pub struct Identity {
    key: Arc<CertifiedKey>,
}

impl Identity {
    /// The node's key, made the first time.
    pub fn open(dir: &Path) -> Result<Identity, String> {
        let file = dir.join("peer-key");
        let failed = |e: &dyn fmt::Display| format!("{}: {e}", file.display());
        let pkcs8 = match std::fs::read_to_string(&file) {
            Ok(text) => B64.decode(text.trim()).map_err(|e| failed(&e))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let made = ring::signature::Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new())
                    .map_err(|_| "the OS random number generator failed".to_string())?;
                super::write_private(dir, &file, &format!("{}\n", B64.encode(made.as_ref()))).map_err(|e| failed(&e))?;
                made.as_ref().to_vec()
            }
            Err(e) => return Err(failed(&e)),
        };
        let signer = provider::sign::any_eddsa_type(&PrivatePkcs8KeyDer::from(pkcs8)).map_err(|e| failed(&e))?;
        let public = signer.public_key().ok_or("the node's key has no public half")?.as_ref().to_vec();
        Ok(Identity { key: Arc::new(CertifiedKey::new(vec![CertificateDer::from(public)], signer)) })
    }

    /// The public key, as the deploy service gives it to the other nodes.
    pub fn public(&self) -> String {
        B64.encode(&self.key.cert[0])
    }

    /// Takes connections from nodes whose key `known` accepts.
    pub fn server(&self, known: impl Fn(&str) -> bool + Send + Sync + 'static) -> Result<ServerConfig, String> {
        let mut cfg = ServerConfig::builder_with_provider(Arc::new(provider::default_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|e| e.to_string())?
            .with_client_cert_verifier(Arc::new(Verifier::new(known)))
            .with_cert_resolver(Arc::new(rustls::server::AlwaysResolvesServerRawPublicKeys::new(self.key.clone())));
        // No resumed sessions: every connection shows its key again, so a
        // removed node can't come back with an old one.
        cfg.send_tls13_tickets = 0;
        cfg.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
        Ok(cfg)
    }

    /// Connects to the node with the key `expected`, and no other.
    pub fn client(&self, expected: String) -> Result<ClientConfig, String> {
        let mut cfg = ClientConfig::builder_with_provider(Arc::new(provider::default_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|e| e.to_string())?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Verifier::new(move |key: &str| key == expected)))
            .with_client_cert_resolver(Arc::new(rustls::client::AlwaysResolvesClientRawPublicKeys::new(self.key.clone())));
        cfg.resumption = rustls::client::Resumption::disabled();
        cfg.enable_sni = false;
        Ok(cfg)
    }
}

/// A key as the deploy service lists it.
pub fn text(key: &CertificateDer<'_>) -> String {
    B64.encode(key)
}

/// Accepts the keys `known` accepts, once the other side signed with them.
struct Verifier {
    known: Box<dyn Fn(&str) -> bool + Send + Sync>,
    provider: CryptoProvider,
}

impl Verifier {
    fn new(known: impl Fn(&str) -> bool + Send + Sync + 'static) -> Verifier {
        Verifier { known: Box::new(known), provider: provider::default_provider() }
    }

    fn check(&self, key: &CertificateDer<'_>) -> Result<(), Error> {
        match (self.known)(&text(key)) {
            true => Ok(()),
            false => Err(Error::InvalidCertificate(CertificateError::ApplicationVerificationFailure)),
        }
    }

    fn signed(&self, message: &[u8], key: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        let key = SubjectPublicKeyInfoDer::from(key.as_ref());
        verify_tls13_signature_with_raw_key(message, &key, dss, &self.provider.signature_verification_algorithms)
    }
}

impl fmt::Debug for Verifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Verifier")
    }
}

fn no_tls12() -> Result<HandshakeSignatureValid, Error> {
    Err(Error::General("nodes speak TLS 1.3 only".into()))
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        key: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        self.check(key).map(|()| ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        no_tls12()
    }
    fn verify_tls13_signature(&self, m: &[u8], key: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        self.signed(m, key, dss)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }
    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

impl ClientCertVerifier for Verifier {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(&self, key: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: UnixTime) -> Result<ClientCertVerified, Error> {
        self.check(key).map(|()| ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        no_tls12()
    }
    fn verify_tls13_signature(&self, m: &[u8], key: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        self.signed(m, key, dss)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }
    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

/// A connection that ends when `cut` does: when the node on the other side is
/// taken off the list, whatever the connection is used for by then.
pub struct Cuttable<S> {
    io: S,
    cut: Option<Pin<Box<dyn Future<Output = ()> + Send>>>,
}

impl<S> Cuttable<S> {
    pub fn new(io: S, cut: impl Future<Output = ()> + Send + 'static) -> Cuttable<S> {
        Cuttable { io, cut: Some(Box::pin(cut)) }
    }

    fn check(&mut self, cx: &mut Context<'_>) -> io::Result<()> {
        if self.cut.as_mut().is_some_and(|c| c.as_mut().poll(cx).is_ready()) {
            self.cut = None;
        }
        match self.cut {
            Some(_) => Ok(()),
            None => Err(io::Error::new(io::ErrorKind::ConnectionAborted, "that node was removed")),
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Cuttable<S> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        self.check(cx)?;
        Pin::new(&mut self.io).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Cuttable<S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        self.check(cx)?;
        Pin::new(&mut self.io).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}
