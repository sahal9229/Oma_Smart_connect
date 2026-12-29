use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use rcgen::{CertificateParams, DnType, KeyPair, PKCS_ECDSA_P256_SHA256};
use rustls_pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::protocol::{now_unix_ms, DeviceInfo, DevicePlatform};
use crate::{ConnectError, Result};

/// Compute lowercase hex SHA-256 digest of raw bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Compute normalized lowercase hex SHA-256 fingerprint of a DER-encoded X.509 certificate.
pub fn cert_fingerprint_hex(cert_der: &[u8]) -> String {
    sha256_hex(cert_der)
}

/// Format a hex fingerprint as `AA:BB:CC:DD:...` (truncated or full for UI readability).
pub fn format_fingerprint_short(fp_hex: &str) -> String {
    let upper = fp_hex.to_ascii_uppercase();
    let prefix = if upper.len() > 24 {
        &upper[..24]
    } else {
        &upper[..]
    };
    prefix
        .as_bytes()
        .chunks(2)
        .map(|c| std::str::from_utf8(c).unwrap_or("??"))
        .collect::<Vec<_>>()
        .join(":")
}

/// Derive a symmetric 6-digit Short Authentication String (SAS) pairing code
/// from two peers' certificate SHA-256 fingerprints.
pub fn compute_sas_code(fp_a: &str, fp_b: &str) -> String {
    let a = fp_a.to_ascii_lowercase();
    let b = fp_b.to_ascii_lowercase();
    let (first, second) = if a <= b { (a, b) } else { (b, a) };

    let mut hasher = Sha256::new();
    hasher.update(b"omarchy-connect-sas-v1\0");
    hasher.update(first.as_bytes());
    hasher.update(b"\0");
    hasher.update(second.as_bytes());
    let digest = hasher.finalize();
    let num = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]) % 1_000_000;
    format!("{num:06}")
}

/// Constant-time comparison for lowercase/mixed-case hex strings of equal length.
pub fn constant_time_eq_hex(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (x, y) in ab.iter().zip(bb.iter()) {
        diff |= x.to_ascii_lowercase() ^ y.to_ascii_lowercase();
    }
    diff == 0
}

fn encode_pem(label: &str, der: &[u8]) -> String {
    let b64 = BASE64.encode(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    for chunk in b64.as_bytes().chunks(64) {
        if let Ok(line) = std::str::from_utf8(chunk) {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

fn decode_pem(pem: &str, expected_label: &str) -> Result<Vec<u8>> {
    let begin = format!("-----BEGIN {expected_label}-----");
    let end = format!("-----END {expected_label}-----");
    let mut inside = false;
    let mut b64 = String::new();
    for line in pem.lines() {
        let trimmed = line.trim();
        if trimmed == begin {
            inside = true;
            continue;
        }
        if trimmed == end {
            inside = false;
            break;
        }
        if inside && !trimmed.is_empty() {
            b64.push_str(trimmed);
        }
    }
    if b64.is_empty() {
        return Err(ConnectError::Encoding(format!(
            "PEM block '{expected_label}' not found or empty"
        )));
    }
    BASE64
        .decode(b64.as_bytes())
        .map_err(|e| ConnectError::Encoding(format!("invalid base64 in PEM: {e}")))
}

#[derive(Clone)]
pub struct DeviceIdentity {
    pub device_id: String,
    pub cert_der: Vec<u8>,
    pub key_pkcs8_der: Vec<u8>,
    pub fingerprint: String,
}

impl DeviceIdentity {
    /// Generate a fresh in-memory ECDSA P-256 self-signed identity (useful for tests).
    pub fn generate(device_id: impl Into<String>, common_name: &str) -> Result<Self> {
        let device_id = device_id.into();
        let key_pair = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)?;
        let mut params = CertificateParams::new(vec![
            "omarchy-connect.local".to_string(),
            "localhost".to_string(),
        ])?;
        params
            .distinguished_name
            .push(DnType::CommonName, common_name);
        params
            .distinguished_name
            .push(DnType::OrganizationName, "Omarchy Connect");
        let cert = params.self_signed(&key_pair)?;
        let cert_der = cert.der().to_vec();
        let key_pkcs8_der = key_pair.serialize_der();
        let fingerprint = cert_fingerprint_hex(&cert_der);

        Ok(Self {
            device_id,
            cert_der,
            key_pkcs8_der,
            fingerprint,
        })
    }

    /// Load existing identity from `identity_dir`, or generate and save a new one with
    /// restrictive permissions (`0700` directory, `0600` private key).
    pub fn load_or_create(identity_dir: &Path, device_name: &str) -> Result<Self> {
        fs::create_dir_all(identity_dir)?;
        set_dir_private(identity_dir)?;

        let id_path = identity_dir.join("device_id");
        let cert_path = identity_dir.join("cert.pem");
        let key_path = identity_dir.join("key.pem");

        if id_path.exists() && cert_path.exists() && key_path.exists() {
            let device_id = fs::read_to_string(&id_path)?.trim().to_string();
            let cert_pem = fs::read_to_string(&cert_path)?;
            let key_pem = fs::read_to_string(&key_path)?;
            let cert_der = decode_pem(&cert_pem, "CERTIFICATE")?;
            let key_pkcs8_der = decode_pem(&key_pem, "PRIVATE KEY")?;
            let fingerprint = cert_fingerprint_hex(&cert_der);
            return Ok(Self {
                device_id,
                cert_der,
                key_pkcs8_der,
                fingerprint,
            });
        }

        let device_id = format!("omarchy-{}", Uuid::new_v4().simple());
        let identity = Self::generate(&device_id, device_name)?;
        identity.save_to(identity_dir)?;
        Ok(identity)
    }

    pub fn save_to(&self, identity_dir: &Path) -> Result<()> {
        fs::create_dir_all(identity_dir)?;
        set_dir_private(identity_dir)?;

        let id_path = identity_dir.join("device_id");
        let cert_path = identity_dir.join("cert.pem");
        let key_path = identity_dir.join("key.pem");

        fs::write(&id_path, format!("{}\n", self.device_id))?;
        fs::write(&cert_path, encode_pem("CERTIFICATE", &self.cert_der))?;
        fs::write(&key_path, encode_pem("PRIVATE KEY", &self.key_pkcs8_der))?;
        set_file_private(&key_path)?;
        Ok(())
    }

    pub fn cert_chain(&self) -> Vec<CertificateDer<'static>> {
        vec![CertificateDer::from(self.cert_der.clone())]
    }

    pub fn private_key(&self) -> PrivateKeyDer<'static> {
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.key_pkcs8_der.clone()))
    }

    pub fn device_info(&self, display_name: &str) -> DeviceInfo {
        DeviceInfo::default_linux(
            self.device_id.clone(),
            display_name.to_string(),
            self.fingerprint.clone(),
        )
    }
}

#[cfg(unix)]
fn set_file_private(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = fs::metadata(path)?.permissions();
    perms.set_mode(0o600);
    fs::set_permissions(path, perms)?;
    Ok(())
}

#[cfg(not(unix))]
fn set_file_private(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(unix)]
fn set_dir_private(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = fs::metadata(path)?.permissions();
    perms.set_mode(0o700);
    fs::set_permissions(path, perms)?;
    Ok(())
}

#[cfg(not(unix))]
fn set_dir_private(_path: &Path) -> Result<()> {
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrustedPeer {
    pub device_id: String,
    pub name: String,
    pub platform: DevicePlatform,
    pub fingerprint: String,
    pub paired_at_ms: u64,
    #[serde(default)]
    pub last_addr: Option<String>,
    #[serde(default)]
    pub last_port: Option<u16>,
}

impl TrustedPeer {
    pub fn from_device_info(info: &DeviceInfo, addr: Option<String>, port: Option<u16>) -> Self {
        Self {
            device_id: info.id.clone(),
            name: info.name.clone(),
            platform: info.platform,
            fingerprint: info.fingerprint.to_ascii_lowercase(),
            paired_at_ms: now_unix_ms(),
            last_addr: addr,
            last_port: port,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct TrustStore {
    path: Option<PathBuf>,
    peers: HashMap<String, TrustedPeer>,
}

impl TrustStore {
    pub fn in_memory() -> Self {
        Self::default()
    }

    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self {
                path: Some(path.to_path_buf()),
                peers: HashMap::new(),
            });
        }
        let raw = fs::read_to_string(path)?;
        let list: Vec<TrustedPeer> = serde_json::from_str(&raw)?;
        let mut peers = HashMap::new();
        for p in list {
            peers.insert(p.device_id.clone(), p);
        }
        Ok(Self {
            path: Some(path.to_path_buf()),
            peers,
        })
    }

    pub fn save(&self) -> Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut list: Vec<&TrustedPeer> = self.peers.values().collect();
        list.sort_by(|a, b| a.name.cmp(&b.name));
        let json = serde_json::to_string_pretty(&list)?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json)?;
        set_file_private(&tmp)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn upsert(&mut self, peer: TrustedPeer) -> Result<()> {
        self.peers.insert(peer.device_id.clone(), peer);
        self.save()
    }

    pub fn remove(&mut self, device_id: &str) -> Result<Option<TrustedPeer>> {
        let removed = self.peers.remove(device_id);
        if removed.is_some() {
            self.save()?;
        }
        Ok(removed)
    }

    pub fn get(&self, device_id: &str) -> Option<&TrustedPeer> {
        self.peers.get(device_id)
    }

    pub fn find_by_fingerprint(&self, fp_hex: &str) -> Option<&TrustedPeer> {
        self.peers
            .values()
            .find(|p| constant_time_eq_hex(&p.fingerprint, fp_hex))
    }

    pub fn is_fingerprint_trusted(&self, fp_hex: &str) -> bool {
        self.find_by_fingerprint(fp_hex).is_some()
    }

    pub fn list(&self) -> Vec<TrustedPeer> {
        let mut v: Vec<TrustedPeer> = self.peers.values().cloned().collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sas_code_is_symmetric_and_six_digits() {
        let a = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let b = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
        let c1 = compute_sas_code(a, b);
        let c2 = compute_sas_code(b, a);
        let c3 = compute_sas_code(&a.to_ascii_uppercase(), b);
        assert_eq!(c1, c2);
        assert_eq!(c1, c3);
        assert_eq!(c1.len(), 6);
        assert!(c1.chars().all(|c| c.is_ascii_digit()));
    }

    #[test]
    fn constant_time_hex_comparison() {
        assert!(constant_time_eq_hex("aAbB01", "aabb01"));
        assert!(!constant_time_eq_hex("aabb01", "aabb02"));
        assert!(!constant_time_eq_hex("aabb", "aabb00"));
    }

    #[test]
    fn identity_pem_round_trip() {
        let id = DeviceIdentity::generate("dev-1", "test-host").unwrap();
        let cert_pem = encode_pem("CERTIFICATE", &id.cert_der);
        let key_pem = encode_pem("PRIVATE KEY", &id.key_pkcs8_der);
        assert_eq!(decode_pem(&cert_pem, "CERTIFICATE").unwrap(), id.cert_der);
        assert_eq!(
            decode_pem(&key_pem, "PRIVATE KEY").unwrap(),
            id.key_pkcs8_der
        );
    }

    #[test]
    fn trust_store_round_trip() {
        let dir = std::env::temp_dir().join(format!("omarchy-trust-test-{}", Uuid::new_v4()));
        let path = dir.join("trusted_peers.json");
        let mut store = TrustStore::load(&path).unwrap();
        let peer = TrustedPeer {
            device_id: "phone-1".into(),
            name: "Pixel".into(),
            platform: DevicePlatform::Android,
            fingerprint: "abcd1234".into(),
            paired_at_ms: 1234,
            last_addr: Some("192.168.1.25".into()),
            last_port: Some(53318),
        };
        store.upsert(peer.clone()).unwrap();
        let reloaded = TrustStore::load(&path).unwrap();
        assert_eq!(reloaded.get("phone-1"), Some(&peer));
        assert!(reloaded.is_fingerprint_trusted("ABCD1234"));
        let _ = fs::remove_dir_all(&dir);
    }
}
