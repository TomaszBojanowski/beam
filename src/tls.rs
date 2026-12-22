// SPDX-License-Identifier: GPL-3.0-or-later

//! TLS between devices. There are no authorities: a device is identified by the SHA-256 hash of
//! its self-signed certificate, and the handshake proves that it has the private key.

use std::sync::Arc;

use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName, Error, ServerConfig,
    SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{self, CryptoProvider, WebPkiSupportedAlgorithms},
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime, pem::PemObject},
    server::danger::{ClientCertVerified, ClientCertVerifier},
};

use crate::protocol::{Identity, fingerprint};

const ALPN: &[u8] = b"http/1.1";

/// Clients have to present a certificate, as in the official app. Requests compare it with the
/// fingerprint that the client claims.
pub fn server_config(identity: &Identity) -> Result<ServerConfig, Error> {
    let (cert, key) = credentials(identity)?;
    let builder = ServerConfig::builder_with_provider(provider());
    let verifier = Verifier {
        expected: None,
        algorithms: builder.crypto_provider().signature_verification_algorithms,
    };
    let mut config = builder
        .with_safe_default_protocol_versions()?
        .with_client_cert_verifier(Arc::new(verifier))
        .with_single_cert(vec![cert], key)?;
    config.alpn_protocols = vec![ALPN.to_vec()];
    Ok(config)
}

/// Connects only to the device with this fingerprint. Anything else fails before any data is sent.
/// Without it, connects to any device, which is only for asking who it is.
pub fn client_config(
    identity: &Identity,
    fingerprint: Option<&str>,
) -> Result<ClientConfig, Error> {
    let (cert, key) = credentials(identity)?;
    let builder = ClientConfig::builder_with_provider(provider());
    let verifier = Verifier {
        expected: fingerprint.map(str::to_owned),
        algorithms: builder.crypto_provider().signature_verification_algorithms,
    };
    let mut config = builder
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_client_auth_cert(vec![cert], key)?;
    config.alpn_protocols = vec![ALPN.to_vec()];
    Ok(config)
}

/// The same as in the official app. It is deprecated only because it has no post-quantum algorithms.
#[allow(deprecated)]
fn provider() -> Arc<CryptoProvider> {
    Arc::new(crypto::ring::default_provider())
}

fn credentials(
    identity: &Identity,
) -> Result<(CertificateDer<'static>, PrivateKeyDer<'static>), Error> {
    let invalid = |e| Error::General(format!("invalid certificate or key: {e}"));
    Ok((
        CertificateDer::from_pem_slice(identity.cert_pem.as_bytes()).map_err(invalid)?,
        PrivateKeyDer::from_pem_slice(identity.key_pem.as_bytes()).map_err(invalid)?,
    ))
}

#[derive(Debug)]
struct Verifier {
    /// The only accepted fingerprint. Without it, any certificate is accepted.
    expected: Option<String>,
    algorithms: WebPkiSupportedAlgorithms,
}

impl Verifier {
    fn check(&self, cert: &CertificateDer) -> Result<(), Error> {
        match &self.expected {
            Some(expected) if !fingerprint(cert).eq_ignore_ascii_case(expected) => {
                Err(CertificateError::ApplicationVerificationFailure.into())
            }
            _ => Ok(()),
        }
    }
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        self.check(cert).map(|()| ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        crypto::verify_tls12_signature(message, cert, signature, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        crypto::verify_tls13_signature(message, cert, signature, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

impl ClientCertVerifier for Verifier {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        cert: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        self.check(cert).map(|()| ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        crypto::verify_tls12_signature(message, cert, signature, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        crypto::verify_tls13_signature(message, cert, signature, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}
