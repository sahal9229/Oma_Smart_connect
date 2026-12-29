use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Result, DEFAULT_PORT};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub device_name: String,
    pub listen_port: u16,
    pub download_dir: PathBuf,
    pub clipboard_sync: bool,
    pub notification_sync: bool,
    pub allow_remote_lock: bool,
    pub auto_accept_paired_files: bool,
    pub follow_omarchy_theme: bool,
    pub preferred_scrcpy_max_size: u32,
    pub preferred_scrcpy_bitrate: String,
    pub preferred_v4l2_device: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        let download_dir = dirs::download_dir()
            .unwrap_or_else(|| {
                dirs::home_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("Downloads")
            })
            .join("OmarchyConnect");

        Self {
            device_name: detect_hostname(),
            listen_port: DEFAULT_PORT,
            download_dir,
            clipboard_sync: true,
            notification_sync: true,
            allow_remote_lock: true,
            auto_accept_paired_files: true,
            follow_omarchy_theme: true,
            preferred_scrcpy_max_size: 1600,
            preferred_scrcpy_bitrate: "8M".to_string(),
            preferred_v4l2_device: "/dev/video10".to_string(),
        }
    }
}

impl AppConfig {
    pub fn config_dir() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from(".config"))
            .join("omarchy-connect")
    }

    pub fn config_path() -> PathBuf {
        Self::config_dir().join("config.toml")
    }

    pub fn data_dir() -> PathBuf {
        dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from(".local/share"))
            .join("omarchy-connect")
    }

    pub fn identity_dir() -> PathBuf {
        Self::data_dir().join("identity")
    }

    pub fn trust_store_path() -> PathBuf {
        Self::data_dir().join("trusted_peers.json")
    }

    pub fn ipc_socket_path() -> PathBuf {
        if let Some(rt) = dirs::runtime_dir() {
            return rt.join("omarchy-connect.sock");
        }
        std::env::var_os("XDG_RUNTIME_DIR")
            .map(|p| PathBuf::from(p).join("omarchy-connect.sock"))
            .unwrap_or_else(|| PathBuf::from("/tmp/omarchy-connect.sock"))
    }

    pub fn ensure_dirs(&self) -> Result<()> {
        fs::create_dir_all(Self::config_dir())?;
        fs::create_dir_all(Self::data_dir())?;
        fs::create_dir_all(Self::identity_dir())?;
        fs::create_dir_all(&self.download_dir)?;
        Ok(())
    }

    pub fn load_or_create() -> Result<Self> {
        let path = Self::config_path();
        Self::load_or_create_at(&path)
    }

    pub fn load_or_create_at(path: &Path) -> Result<Self> {
        if path.exists() {
            let raw = fs::read_to_string(path)?;
            let cfg: Self = toml::from_str(&raw)?;
            return Ok(cfg);
        }
        let cfg = Self::default();
        cfg.save_to(path)?;
        Ok(cfg)
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::config_path())
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let raw = toml::to_string_pretty(self)?;
        fs::write(path, raw)?;
        Ok(())
    }
}

fn detect_hostname() -> String {
    if let Ok(h) = fs::read_to_string("/etc/hostname") {
        let trimmed = h.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if let Ok(h) = std::env::var("HOSTNAME") {
        let trimmed = h.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    "omarchy-host".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn config_round_trip() {
        let dir = std::env::temp_dir().join(format!("omarchy-cfg-test-{}", Uuid::new_v4()));
        let path = dir.join("config.toml");
        let cfg = AppConfig::load_or_create_at(&path).unwrap();
        assert_eq!(cfg.listen_port, DEFAULT_PORT);
        let loaded = AppConfig::load_or_create_at(&path).unwrap();
        assert_eq!(loaded.device_name, cfg.device_name);
        let _ = fs::remove_dir_all(&dir);
    }
}
