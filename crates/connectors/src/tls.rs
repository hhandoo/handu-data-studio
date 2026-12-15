//! rustls client configuration for connectors that use rustls directly
//! (PostgreSQL). MySQL/MariaDB configure TLS through the `mysql` crate's
//! own options (see `mysql_conn`).

use crate::{ConnectorError, ConnectorResult, TlsConfig, TlsMode};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};
use std::sync::Arc;

fn provider() -> Arc<CryptoProvider> {
    install_default_provider();
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

/// Install aws-lc-rs as the process-wide rustls provider. Libraries that
/// build their own rustls configuration (the MySQL driver) use it.
pub(crate) fn install_default_provider() {
    // An error only means a provider is already installed.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

fn tls_err(context: &str, e: impl std::fmt::Display) -> ConnectorError {
    ConnectorError::Tls(format!("{context}: {e}"))
}

/// Build the client configuration for `tls`. Must not be called for
/// [`TlsMode::Disable`].
pub(crate) fn client_config(tls: &TlsConfig) -> ConnectorResult<ClientConfig> {
    let provider = provider();
    let builder = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| tls_err("TLS setup", e))?;

    let builder = match tls.mode {
        TlsMode::Disable => {
            return Err(ConnectorError::Tls(
                "TLS is disabled for this connection".into(),
            ));
        }
        // Prefer and Require encrypt without authenticating the server, as
        // libpq does for `sslmode=prefer|require`.
        TlsMode::Prefer | TlsMode::Require => builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(EncryptOnly(provider))),
        TlsMode::VerifyFull => {
            if tls.ca_cert_path.trim().is_empty() {
                let verifier = rustls_platform_verifier::Verifier::new(provider)
                    .map_err(|e| tls_err("loading the system trust store", e))?;
                builder
                    .dangerous()
                    .with_custom_certificate_verifier(Arc::new(verifier))
            } else {
                let mut roots = RootCertStore::empty();
                let certs = CertificateDer::pem_file_iter(&tls.ca_cert_path)
                    .map_err(|e| tls_err(&format!("reading {}", tls.ca_cert_path), e))?;
                for cert in certs {
                    let cert =
                        cert.map_err(|e| tls_err(&format!("reading {}", tls.ca_cert_path), e))?;
                    roots.add(cert).map_err(|e| {
                        tls_err(&format!("CA certificate in {}", tls.ca_cert_path), e)
                    })?;
                }
                if roots.is_empty() {
                    return Err(ConnectorError::Tls(format!(
                        "{} contains no certificates",
                        tls.ca_cert_path
                    )));
                }
                builder.with_root_certificates(roots)
            }
        }
    };

    if tls.client_cert_path.is_empty() {
        Ok(builder.with_no_client_auth())
    } else {
        let chain: Vec<CertificateDer<'static>> =
            CertificateDer::pem_file_iter(&tls.client_cert_path)
                .map_err(|e| tls_err(&format!("reading {}", tls.client_cert_path), e))?
                .collect::<Result<_, _>>()
                .map_err(|e| tls_err(&format!("reading {}", tls.client_cert_path), e))?;
        let key = PrivateKeyDer::from_pem_file(&tls.client_key_path)
            .map_err(|e| tls_err(&format!("reading {}", tls.client_key_path), e))?;
        builder
            .with_client_auth_cert(chain, key)
            .map_err(|e| tls_err("client certificate", e))
    }
}

/// Encrypts the connection but accepts any server certificate. Handshake
/// signatures are still checked, so the session key is bound to the
/// certificate the server presented.
#[derive(Debug)]
struct EncryptOnly(Arc<CryptoProvider>);

impl ServerCertVerifier for EncryptOnly {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(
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
        verify_tls13_signature(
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_ca_file_is_a_clear_error() {
        let cfg = TlsConfig {
            mode: TlsMode::VerifyFull,
            ca_cert_path: "/nonexistent/ca.pem".into(),
            ..Default::default()
        };
        let e = client_config(&cfg).expect_err("must fail");
        assert!(e.to_string().contains("/nonexistent/ca.pem"), "{e}");
    }

    #[test]
    fn require_and_system_roots_build() {
        for mode in [TlsMode::Require, TlsMode::Prefer] {
            client_config(&TlsConfig {
                mode,
                ..Default::default()
            })
            .expect("config");
        }
    }
}
