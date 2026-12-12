//! This computer's sharing identity: a self-signed certificate and its key,
//! created once. The device ID other computers pin is derived from the
//! certificate, so it can't be claimed by anyone without the key.
//!
//! The key is stored in the app data folder, readable only by the user
//! (0600 on macOS/Linux). Moving it to the OS keychain is a follow-up.

use std::io;
use std::path::Path;

use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};

const CERT_FILE: &str = "identity-cert.der";
const KEY_FILE: &str = "identity-key.der";

pub struct Identity {
    pub cert: CertificateDer<'static>,
    pub key: PrivatePkcs8KeyDer<'static>,
    pub device_id: String,
}

impl Identity {
    /// Load the identity from `dir`, creating it on first run.
    pub fn load_or_create(dir: &Path) -> io::Result<Self> {
        let (cert_path, key_path) = (dir.join(CERT_FILE), dir.join(KEY_FILE));
        if let (Ok(cert), Ok(key)) = (std::fs::read(&cert_path), std::fs::read(&key_path)) {
            return Ok(Self::from_der(cert, key));
        }
        let id = Self::generate();
        std::fs::create_dir_all(dir)?;
        write_private(&key_path, id.key.secret_pkcs8_der())?;
        std::fs::write(&cert_path, id.cert.as_ref())?;
        Ok(id)
    }

    pub fn generate() -> Self {
        let key = rcgen::KeyPair::generate().expect("key generation");
        let mut params = rcgen::CertificateParams::new(vec!["fileporter.local".to_string()])
            .expect("certificate params");
        params.distinguished_name = rcgen::DistinguishedName::new();
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, "FilePorter device");
        // Identity, not a CA: validity is long because pinning, not expiry,
        // is what makes it trustworthy.
        params.not_before = rcgen::date_time_ymd(2024, 1, 1);
        params.not_after = rcgen::date_time_ymd(2124, 1, 1);
        let cert = params.self_signed(&key).expect("self-signed certificate");
        Self::from_der(cert.der().to_vec(), key.serialize_der())
    }

    fn from_der(cert: Vec<u8>, key: Vec<u8>) -> Self {
        let device_id = device_id_of(&cert);
        Self {
            cert: CertificateDer::from(cert),
            key: PrivatePkcs8KeyDer::from(key),
            device_id,
        }
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        f.write_all(bytes)?;
        f.sync_all()
    }
    #[cfg(not(unix))]
    std::fs::write(path, bytes)
}

/// Device ID: first 16 bytes of the BLAKE3 hash of the certificate, as hex.
pub fn device_id_of(cert_der: &[u8]) -> String {
    hex(&blake3::hash(cert_der).as_bytes()[..16])
}

/// Short fingerprint for the device details panel: "3F9A 1C2B 77E0 4D11".
pub fn fingerprint_of(device_id: &str) -> String {
    device_id
        .chars()
        .take(16)
        .collect::<Vec<_>>()
        .chunks(4)
        .map(|c| c.iter().collect::<String>().to_uppercase())
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn created_once_then_reloaded_with_private_key_file() {
        let dir = tempfile::tempdir().unwrap();
        let a = Identity::load_or_create(dir.path()).unwrap();
        let b = Identity::load_or_create(dir.path()).unwrap();
        assert_eq!(a.device_id, b.device_id);
        assert_eq!(a.device_id.len(), 32);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join(KEY_FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_ne!(Identity::generate().device_id, a.device_id);
    }

    #[test]
    fn fingerprint_format() {
        assert_eq!(
            fingerprint_of("3f9a1c2b77e04d11ffff"),
            "3F9A 1C2B 77E0 4D11"
        );
    }
}
