use std::{fs, io, path::Path};

/// Returns the fingerprint stored in `dir`, generating it on first use.
///
/// Random for now; with HTTPS it has to be the SHA-256 hash of the certificate.
pub fn load_or_create(dir: &Path) -> io::Result<String> {
    let path = dir.join("fingerprint");
    match fs::read_to_string(&path) {
        Ok(saved) if !saved.trim().is_empty() => return Ok(saved.trim().to_owned()),
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }

    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)?;
    let fingerprint: String = bytes.iter().map(|b| format!("{b:02x}")).collect();

    fs::create_dir_all(dir)?;
    fs::write(&path, &fingerprint)?;
    Ok(fingerprint)
}
