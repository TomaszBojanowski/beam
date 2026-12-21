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

const CERT: &str = "cert.pem";
const KEY: &str = "key.pem";

/// The self-signed certificate that identifies this device in HTTPS mode.
pub struct Identity {
    pub cert_pem: String,
    pub key_pem: String,
    /// SHA-256 hash of the certificate (section 2 of the protocol).
    pub fingerprint: String,
}

impl Identity {
    /// The certificate stored in `dir`. A missing one is made, and one that cannot be read, or
    /// that `works` refuses, is replaced. Also says whether a new one could not be saved: it then
    /// lasts until Beam closes, and other devices see a new device after that.
    pub fn load_or_create(dir: &Path, works: impl Fn(&Self) -> bool) -> (Self, io::Result<()>) {
        match Self::load(dir) {
            Ok(identity) if works(&identity) => return (identity, Ok(())),
            Ok(_) => log::warn!("The certificate in {dir:?} does not work, a new one replaces it"),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => {
                log::warn!("Cannot read the certificate in {dir:?}, a new one replaces it: {e}")
            }
        }
        let identity = Self::generate();
        let saved = identity.save(dir);
        if let Err(e) = &saved {
            log::error!("Cannot save the certificate in {dir:?}: {e}");
        }
        (identity, saved)
    }

    fn load(dir: &Path) -> io::Result<Self> {
        let cert_pem = fs::read_to_string(dir.join(CERT))?;
        let key_pem = fs::read_to_string(dir.join(KEY))?;
        let cert = CertificateDer::from_pem_slice(cert_pem.as_bytes()).map_err(io::Error::other)?;
        Ok(Self {
            fingerprint: fingerprint(&cert),
            cert_pem,
            key_pem,
        })
    }

    fn generate() -> Self {
        let (cert_pem, key_pem) = generate().expect("cannot make a certificate");
        let cert =
            CertificateDer::from_pem_slice(cert_pem.as_bytes()).expect("a certificate just made");
        Self {
            fingerprint: fingerprint(&cert),
            cert_pem,
            key_pem,
        }
    }

    /// The key first: a certificate without its key is replaced at the next start anyway.
    fn save(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        replace(&dir.join(KEY), &self.key_pem)?;
        replace(&dir.join(CERT), &self.cert_pem)
    }
}

/// Replaces a file in one step, so that it is never half-written. Only this user can read it.
fn replace(path: &Path, content: &str) -> io::Result<()> {
    let new = path.with_extension("pem.new");
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&new)?;
    file.write_all(content.as_bytes())?;
    file.sync_all()?;
    fs::rename(&new, path)
}

/// The fingerprint of a certificate in the DER format. Upper case, as in the official app.
pub fn fingerprint(cert: &[u8]) -> String {
    hex(&Sha256::digest(cert))
}

pub fn hex(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02X}")).collect()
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
    use std::{os::unix::fs::PermissionsExt, path::PathBuf};

    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("beam-test-{}", uuid::Uuid::new_v4())))
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn works(_: &Identity) -> bool {
        true
    }

    #[test]
    fn identity_is_kept_between_runs() {
        let dir = Dir::new();
        let (created, saved) = Identity::load_or_create(&dir.0, works);
        saved.unwrap();
        let (loaded, saved) = Identity::load_or_create(&dir.0, works);
        saved.unwrap();

        assert_eq!(created.fingerprint.len(), 64);
        assert_eq!(created.fingerprint, loaded.fingerprint);
        assert_eq!(created.key_pem, loaded.key_pem);
        let mode = fs::metadata(dir.0.join(KEY)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        // Nothing is left over.
        let mut files: Vec<_> = fs::read_dir(&dir.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        files.sort();
        assert_eq!(files, [CERT, KEY]);
    }

    #[test]
    fn a_broken_certificate_is_replaced() {
        let dir = Dir::new();
        let (first, _) = Identity::load_or_create(&dir.0, works);
        // As if the computer had stopped while writing it.
        fs::write(dir.0.join(CERT), "-----BEGIN CERTIFICATE-----\nMIIB").unwrap();

        let (replaced, saved) = Identity::load_or_create(&dir.0, works);
        saved.unwrap();
        assert_ne!(replaced.fingerprint, first.fingerprint);
        let (loaded, _) = Identity::load_or_create(&dir.0, works);
        assert_eq!(loaded.fingerprint, replaced.fingerprint);
    }

    #[test]
    fn a_certificate_that_does_not_work_is_replaced() {
        let dir = Dir::new();
        let (first, _) = Identity::load_or_create(&dir.0, works);
        let (replaced, saved) = Identity::load_or_create(&dir.0, |_| false);
        saved.unwrap();
        assert_ne!(replaced.fingerprint, first.fingerprint);
    }

    #[test]
    fn a_certificate_that_cannot_be_saved_still_works() {
        let dir = Dir::new();
        fs::write(&dir.0, "a file where the folder should be").unwrap();
        let (identity, saved) = Identity::load_or_create(&dir.0, works);
        assert!(saved.is_err());
        assert_eq!(identity.fingerprint.len(), 64);
        fs::remove_file(&dir.0).unwrap();
    }
}
