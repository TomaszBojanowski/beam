// SPDX-License-Identifier: GPL-3.0-or-later

use std::{
    fs,
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

use rcgen::{CertificateParams, DistinguishedName, DnType, KeyPair};
use rustls::pki_types::{CertificateDer, pem::PemObject};
use sha2::{Digest, Sha256};

/// The self-signed certificate that identifies this device in HTTPS mode.
pub struct Identity {
    pub cert_pem: String,
    pub key_pem: String,
    /// SHA-256 hash of the certificate (section 2 of the protocol).
    pub fingerprint: String,
}

impl Identity {
    /// Loads the certificate stored in `dir`, generating it on first use.
    pub fn load_or_create(dir: &Path) -> io::Result<Self> {
        let cert_path = dir.join("cert.pem");
        let key_path = dir.join("key.pem");

        let stored = fs::read_to_string(&cert_path)
            .and_then(|cert_pem| Ok((cert_pem, fs::read_to_string(&key_path)?)));
        let (cert_pem, key_pem) = match stored {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let (cert_pem, key_pem) = generate().map_err(io::Error::other)?;
                fs::create_dir_all(dir)?;
                fs::OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .mode(0o600)
                    .open(&key_path)?
                    .write_all(key_pem.as_bytes())?;
                fs::write(&cert_path, &cert_pem)?;
                (cert_pem, key_pem)
            }
            stored => stored?,
        };

        let cert = CertificateDer::from_pem_slice(cert_pem.as_bytes()).map_err(io::Error::other)?;
        Ok(Self {
            cert_pem,
            key_pem,
            fingerprint: fingerprint(&cert),
        })
    }
}

/// The fingerprint of a certificate in the DER format. Upper case, as in the official app.
pub fn fingerprint(cert: &[u8]) -> String {
    Sha256::digest(cert)
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect()
}

fn generate() -> Result<(String, String), rcgen::Error> {
    let key = KeyPair::generate()?;
    let mut params = CertificateParams::default();
    params.distinguished_name = DistinguishedName::new();
    params.distinguished_name.push(DnType::CommonName, "Beam");
    let cert = params.self_signed(&key)?;
    Ok((cert.pem(), key.serialize_pem()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_is_kept_between_runs() {
        let dir = std::env::temp_dir().join(format!("beam-test-{}", std::process::id()));

        let created = Identity::load_or_create(&dir).unwrap();
        let loaded = Identity::load_or_create(&dir).unwrap();
        fs::remove_dir_all(&dir).unwrap();

        assert_eq!(created.fingerprint.len(), 64);
        assert_eq!(created.fingerprint, loaded.fingerprint);
        assert_eq!(created.key_pem, loaded.key_pem);
    }
}
