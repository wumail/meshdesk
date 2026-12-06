//! TLS identity, certificate pinning, and rustls configuration.
//!
//! Each node keeps a persistent self-signed certificate.  Peers are pinned by
//! the SHA-256 fingerprint of the peer certificate; a pairing connection may
//! temporarily accept an unknown certificate while the six-digit code is
//! verified by the accepting node.

use anyhow::{Context, Result};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    ClientConfig, DigitallySignedStruct, DistinguishedName, Error as TlsError, ServerConfig,
    SignatureScheme,
};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Once};

static PROVIDER_INIT: Once = Once::new();

/// Install the ring crypto provider exactly once.
#[allow(deprecated)]
pub fn init_crypto_provider() {
    PROVIDER_INIT.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// Persistent certificate and key material for the local node.
#[derive(Debug, Clone)]
pub struct TlsIdentity {
    pub cert_der: Vec<u8>,
    pub key_der: Vec<u8>,
    pub fingerprint: String,
}

/// Compute the lowercase hex SHA-256 fingerprint of a DER certificate.
pub fn cert_fingerprint(cert_der: &[u8]) -> String {
    let digest = Sha256::digest(cert_der);
    hex::encode(digest)
}

impl TlsIdentity {
    /// Load `tls/cert.der` and `tls/key.der` from `data_dir`, generating a new
    /// self-signed identity when either file is missing or unreadable.
    pub fn load_or_generate(data_dir: &Path) -> Result<Self> {
        let tls_dir = data_dir.join("tls");
        fs::create_dir_all(&tls_dir)
            .with_context(|| format!("create TLS dir {}", tls_dir.display()))?;
        let cert_path = tls_dir.join("cert.der");
        let key_path = tls_dir.join("key.der");

        if cert_path.exists() && key_path.exists() {
            match (fs::read(&cert_path), fs::read(&key_path)) {
                (Ok(cert_der), Ok(key_der)) if !cert_der.is_empty() && !key_der.is_empty() => {
                    let fingerprint = cert_fingerprint(&cert_der);
                    return Ok(Self {
                        cert_der,
                        key_der,
                        fingerprint,
                    });
                }
                _ => {
                    tracing::warn!("stored TLS identity is unreadable; regenerating");
                }
            }
        }

        init_crypto_provider();
        let certified = rcgen::generate_simple_self_signed(vec![
            "localhost".to_string(),
            "meshdesk.local".to_string(),
        ])
        .context("generate self-signed MeshDesk certificate")?;
        let cert_der = certified.cert.der().to_vec();
        let key_der = certified.key_pair.serialize_der();
        let fingerprint = cert_fingerprint(&cert_der);
        fs::write(&cert_path, &cert_der)
            .with_context(|| format!("write certificate {}", cert_path.display()))?;
        fs::write(&key_path, &key_der)
            .with_context(|| format!("write private key {}", key_path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&key_path, fs::Permissions::from_mode(0o600));
        }
        Ok(Self {
            cert_der,
            key_der,
            fingerprint,
        })
    }

    fn cert_chain(&self) -> Vec<CertificateDer<'static>> {
        vec![CertificateDer::from(self.cert_der.clone())]
    }

    fn private_key(&self) -> PrivateKeyDer<'static> {
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.key_der.clone()))
    }

    /// Build the rustls server configuration enforcing mutual TLS (mTLS).
    ///
    /// Every connecting peer must present a client certificate and prove
    /// possession of its private key via the TLS handshake signature.  Trust
    /// pinning (checking the cryptographically verified SHA-256 fingerprint
    /// against `trusted_peers`, or pinning it after 6-digit pairing-code
    /// validation) is enforced immediately after TLS accept in `handle_inbound`.
    #[allow(deprecated)]
    pub fn server_config(&self) -> Result<Arc<ServerConfig>> {
        init_crypto_provider();
        let client_verifier = Arc::new(MutualTlsClientVerifier {
            supported: rustls::crypto::ring::default_provider().signature_verification_algorithms,
        });
        let config = ServerConfig::builder()
            .with_client_cert_verifier(client_verifier)
            .with_single_cert(self.cert_chain(), self.private_key())
            .context("build rustls mTLS server config")?;
        Ok(Arc::new(config))
    }

    /// Build an mTLS client configuration that always presents our local client
    /// certificate and only accepts servers whose fingerprint is in `allowed`
    /// (unless `allow_any` is true for initial pairing).
    #[allow(deprecated)]
    pub fn client_config(
        &self,
        allowed: impl IntoIterator<Item = String>,
        allow_any: bool,
    ) -> Result<Arc<ClientConfig>> {
        init_crypto_provider();
        let verifier = Arc::new(PinnedCertVerifier {
            allowed: allowed.into_iter().collect(),
            allow_any,
            supported: rustls::crypto::ring::default_provider().signature_verification_algorithms,
        });
        let config = ClientConfig::builder()
            .dangerous()
            .with_custom_certificate_verifier(verifier)
            .with_client_auth_cert(self.cert_chain(), self.private_key())
            .context("build rustls mTLS client config")?;
        Ok(Arc::new(config))
    }

    /// Convenience helper used when opening a normal pinned mTLS connection.
    pub fn pinned_client_config(
        &self,
        trusted_fingerprints: impl IntoIterator<Item = String>,
    ) -> Result<Arc<ClientConfig>> {
        self.client_config(trusted_fingerprints, false)
    }
}

/// Mandatory mTLS client certificate verifier for self-signed MeshDesk peers.
/// Verifies cryptographic proof-of-possession (TLS handshake signature) while
/// delegating peer-list trust pinning to the application handshake layer.
#[derive(Debug)]
struct MutualTlsClientVerifier {
    supported: rustls::crypto::WebPkiSupportedAlgorithms,
}

impl ClientCertVerifier for MutualTlsClientVerifier {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn client_auth_mandatory(&self) -> bool {
        true
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, TlsError> {
        if end_entity.as_ref().is_empty() {
            return Err(TlsError::General("empty client certificate".into()));
        }
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls12_signature(message, cert, dss, &self.supported)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls13_signature(message, cert, dss, &self.supported)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.supported.supported_schemes()
    }
}

#[derive(Debug)]
struct PinnedCertVerifier {
    allowed: HashSet<String>,
    allow_any: bool,
    supported: rustls::crypto::WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for PinnedCertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        let fingerprint = cert_fingerprint(end_entity.as_ref());
        if self.allow_any || self.allowed.contains(&fingerprint) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(TlsError::General(format!(
                "peer certificate fingerprint {fingerprint} is not trusted"
            )))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls12_signature(message, cert, dss, &self.supported)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls13_signature(message, cert, dss, &self.supported)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.supported.supported_schemes()
    }
}

/// Return the certificate fingerprint presented by a connected rustls peer.
pub fn peer_certificate_fingerprint(certs: Option<&[CertificateDer<'static>]>) -> Option<String> {
    certs
        .and_then(|certs| certs.first())
        .map(|cert| cert_fingerprint(cert.as_ref()))
}

/// Resolve a path to a TLS identity, creating the directory when needed.
pub fn identity_path(data_dir: &Path) -> PathBuf {
    data_dir.join("tls")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_is_stable_and_identity_persists() {
        let dir = std::env::temp_dir().join(format!("meshdesk-tls-{}", uuid::Uuid::new_v4()));
        let first = TlsIdentity::load_or_generate(&dir).expect("generate");
        let second = TlsIdentity::load_or_generate(&dir).expect("reload");
        assert_eq!(first.fingerprint, second.fingerprint);
        assert_eq!(first.cert_der, second.cert_der);
        assert_eq!(first.fingerprint.len(), 64);
        assert!(first.server_config().is_ok());
        let client = first
            .client_config([first.fingerprint.clone()], false)
            .expect("client config");
        assert_eq!(client.alpn_protocols.len(), 0);
        let _ = fs::remove_dir_all(dir);
    }
}
