//! Mutually authenticated TLS 1.3 with certificate pinning (REQ-IAM-001, REQ-DEP-002).
//!
//! Identity is a self-signed certificate; trust is a pinned SHA-256 fingerprint, never a CA:
//! * the device pins the Core's fingerprint (given to it out of band with the pairing code);
//! * the Core accepts any client certificate at the TLS layer (it must still prove possession of the
//!   private key through the handshake signature) and decides at the application layer: only a
//!   fingerprint bound by a redeemed pairing code may call anything but `PairingService.Pair`.

use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, ring};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    ClientConfig, DigitallySignedStruct, DistinguishedName, ServerConfig, SignatureScheme,
};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

/// TLS/identity errors.
#[derive(Debug, thiserror::Error)]
pub enum TlsError {
    /// Certificate generation or TLS configuration failed.
    #[error("tls: {0}")]
    Config(String),
    /// Identity file I/O failure.
    #[error("identity file: {0}")]
    Io(#[from] std::io::Error),
    /// The private key file is accessible to others.
    #[error("identity key file permissions must be 0600")]
    Permissions,
}

/// A certificate with its private key (server identity or device identity).
pub struct Identity {
    cert_der: Vec<u8>,
    key_der: Zeroizing<Vec<u8>>,
}

/// SHA-256 over the DER certificate.
#[must_use]
pub fn fingerprint(cert_der: &[u8]) -> [u8; 32] {
    Sha256::digest(cert_der).into()
}

/// Lowercase hex of a fingerprint (for out-of-band comparison).
#[must_use]
pub fn fingerprint_hex(fp: &[u8; 32]) -> String {
    fp.iter().map(|b| format!("{b:02x}")).collect()
}

impl Identity {
    /// Generates a fresh self-signed identity.
    pub fn generate(name: &str) -> Result<Self, TlsError> {
        let ck = rcgen::generate_simple_self_signed(vec![name.to_owned()])
            .map_err(|e| TlsError::Config(e.to_string()))?;
        Ok(Self {
            cert_der: ck.cert.der().to_vec(),
            key_der: Zeroizing::new(ck.signing_key.serialize_der()),
        })
    }

    /// Certificate fingerprint.
    #[must_use]
    pub fn fingerprint(&self) -> [u8; 32] {
        fingerprint(&self.cert_der)
    }

    /// DER certificate.
    #[must_use]
    pub fn cert_der(&self) -> &[u8] {
        &self.cert_der
    }

    fn parts(&self) -> (Vec<CertificateDer<'static>>, PrivateKeyDer<'static>) {
        (
            vec![CertificateDer::from(self.cert_der.clone())],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.key_der.to_vec())),
        )
    }

    /// Writes `<dir>/<name>.cert.der` (0644) and `<dir>/<name>.key.der` (0600).
    pub fn save(&self, dir: &Path, name: &str) -> Result<(), TlsError> {
        std::fs::write(dir.join(format!("{name}.cert.der")), &self.cert_der)?;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(dir.join(format!("{name}.key.der")))?;
        f.write_all(&self.key_der)?;
        f.sync_all()?;
        Ok(())
    }

    /// Loads an identity, refusing a key file readable by group or others.
    pub fn load(dir: &Path, name: &str) -> Result<Self, TlsError> {
        let key_path = dir.join(format!("{name}.key.der"));
        if std::fs::metadata(&key_path)?.permissions().mode() & 0o077 != 0 {
            return Err(TlsError::Permissions);
        }
        Ok(Self {
            cert_der: std::fs::read(dir.join(format!("{name}.cert.der")))?,
            key_der: Zeroizing::new(std::fs::read(key_path)?),
        })
    }
}

#[allow(deprecated)] // classical TLS 1.3 suites are intended; post-quantum hybrids are a later ADR
fn provider() -> Arc<CryptoProvider> {
    Arc::new(ring::default_provider())
}

#[derive(Debug)]
struct AcceptAnyClientCert(Arc<CryptoProvider>);

impl ClientCertVerifier for AcceptAnyClientCert {
    fn offer_client_auth(&self) -> bool {
        true
    }

    fn client_auth_mandatory(&self) -> bool {
        true
    }

    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        // Trust is the pairing binding of the fingerprint, decided per RPC; possession of the key
        // is proven by the handshake signature verified below.
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

#[derive(Debug)]
struct PinnedServer {
    pin: [u8; 32],
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for PinnedServer {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if fingerprint(end_entity.as_ref()) == self.pin {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General(
                "server certificate does not match the pinned fingerprint".into(),
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Server side: TLS 1.3 only, ALPN h2, client certificate mandatory.
pub fn server_config(identity: &Identity) -> Result<Arc<ServerConfig>, TlsError> {
    let p = provider();
    let (chain, key) = identity.parts();
    let mut cfg = ServerConfig::builder_with_provider(p.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| TlsError::Config(e.to_string()))?
        .with_client_cert_verifier(Arc::new(AcceptAnyClientCert(p)))
        .with_single_cert(chain, key)
        .map_err(|e| TlsError::Config(e.to_string()))?;
    cfg.alpn_protocols = vec![b"h2".to_vec()];
    Ok(Arc::new(cfg))
}

/// Client side (device): TLS 1.3 only, pins the Core's fingerprint, presents the device certificate.
pub fn client_config(
    device: &Identity,
    pinned_server: [u8; 32],
) -> Result<Arc<ClientConfig>, TlsError> {
    let p = provider();
    let (chain, key) = device.parts();
    let mut cfg = ClientConfig::builder_with_provider(p.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| TlsError::Config(e.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedServer {
            pin: pinned_server,
            provider: p,
        }))
        .with_client_auth_cert(chain, key)
        .map_err(|e| TlsError::Config(e.to_string()))?;
    cfg.alpn_protocols = vec![b"h2".to_vec()];
    Ok(Arc::new(cfg))
}
