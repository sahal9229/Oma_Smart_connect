use serde::{Deserialize, Serialize};
use tokio::process::{Child, Command};
use tracing::info;

use crate::{has_executable, MediaError, MediaResult};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScrcpyConfig {
    /// Optional ADB device serial (e.g. USB serial or `192.168.1.42:5555`).
    pub serial: Option<String>,
    /// Maximum video dimension (width or height). `0` leaves native resolution.
    pub max_size: u32,
    /// Video bit rate string understood by scrcpy (e.g. `"8M"`, `"12M"`).
    pub video_bit_rate: String,
    /// Frame rate cap (`0` leaves uncapped).
    pub max_fps: u32,
    /// Turn physical phone screen off while mirroring.
    pub turn_screen_off: bool,
    /// Keep Android device awake while plugged in / mirroring.
    pub stay_awake: bool,
    /// Disable audio forwarding.
    pub no_audio: bool,
    /// Keep window floating above others (useful in Hyprland).
    pub always_on_top: bool,
    /// Window title (also easy to match in Hyprland `windowrulev2`).
    pub window_title: String,
}

impl Default for ScrcpyConfig {
    fn default() -> Self {
        Self {
            serial: None,
            max_size: 1600,
            video_bit_rate: "8M".to_string(),
            max_fps: 60,
            turn_screen_off: false,
            stay_awake: true,
            no_audio: false,
            always_on_top: false,
            window_title: "Omarchy Connect — Phone Screen".to_string(),
        }
    }
}

/// Build the CLI argument list passed to `scrcpy`.
pub fn build_scrcpy_args(cfg: &ScrcpyConfig) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(serial) = cfg
        .serial
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        args.push("--serial".into());
        args.push(serial.to_string());
    }
    if cfg.max_size > 0 {
        args.push("--max-size".into());
        args.push(cfg.max_size.to_string());
    }
    let bitrate = cfg.video_bit_rate.trim();
    if !bitrate.is_empty() {
        args.push("--video-bit-rate".into());
        args.push(bitrate.to_string());
    }
    if cfg.max_fps > 0 {
        args.push("--max-fps".into());
        args.push(cfg.max_fps.to_string());
    }
    if cfg.turn_screen_off {
        args.push("--turn-screen-off".into());
    }
    if cfg.stay_awake {
        args.push("--stay-awake".into());
    }
    if cfg.no_audio {
        args.push("--no-audio".into());
    }
    if cfg.always_on_top {
        args.push("--always-on-top".into());
    }
    if !cfg.window_title.trim().is_empty() {
        args.push("--window-title".into());
        args.push(cfg.window_title.trim().to_string());
    }
    args
}

/// Spawn a `scrcpy` mirroring session configured for Wayland/Hyprland.
pub fn spawn_scrcpy(cfg: &ScrcpyConfig) -> MediaResult<Child> {
    if !has_executable("scrcpy") {
        return Err(MediaError::ToolMissing(
            "scrcpy (install with: sudo pacman -S scrcpy android-tools)".into(),
        ));
    }
    let args = build_scrcpy_args(cfg);
    let mut cmd = Command::new("scrcpy");
    cmd.args(&args);
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        cmd.env("SDL_VIDEODRIVER", "wayland");
    }
    info!(?args, "Launching scrcpy mirroring session");
    let child = cmd.spawn()?;
    Ok(child)
}

/// Spawn a `scrcpy` mirroring session using standard `std::process::Command` (for UI threads).
pub fn spawn_scrcpy_sync(cfg: &ScrcpyConfig) -> MediaResult<std::process::Child> {
    if !has_executable("scrcpy") {
        return Err(MediaError::ToolMissing(
            "scrcpy (install with: sudo pacman -S scrcpy android-tools)".into(),
        ));
    }
    let args = build_scrcpy_args(cfg);
    let mut cmd = std::process::Command::new("scrcpy");
    cmd.args(&args);
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        cmd.env("SDL_VIDEODRIVER", "wayland");
    }
    info!(?args, "Launching scrcpy mirroring session (UI)");
    Ok(cmd.spawn()?)
}

/// Connect `adb` to a phone over Wi-Fi (`ip:port`).
pub async fn connect_adb_wireless(addr_port: &str) -> MediaResult<String> {
    if !has_executable("adb") {
        return Err(MediaError::ToolMissing(
            "adb (install with: sudo pacman -S android-tools)".into(),
        ));
    }
    let target = addr_port.trim();
    if target.is_empty() || !target.contains(':') {
        return Err(MediaError::ToolFailed(
            "Expected ADB endpoint in host:port format (e.g. 192.168.1.42:5555)".into(),
        ));
    }
    let output = Command::new("adb")
        .arg("connect")
        .arg(target)
        .output()
        .await?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if output.status.success() {
        Ok(if stdout.is_empty() { stderr } else { stdout })
    } else {
        Err(MediaError::ToolFailed(format!(
            "adb connect failed: {stdout} {stderr}"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_expected_scrcpy_args() {
        let cfg = ScrcpyConfig {
            serial: Some("192.168.1.10:5555".into()),
            max_size: 1280,
            video_bit_rate: "6M".into(),
            max_fps: 60,
            turn_screen_off: true,
            stay_awake: true,
            no_audio: true,
            always_on_top: true,
            window_title: "Phone".into(),
        };
        let args = build_scrcpy_args(&cfg);
        assert!(args
            .windows(2)
            .any(|w| w == ["--serial", "192.168.1.10:5555"]));
        assert!(args.windows(2).any(|w| w == ["--max-size", "1280"]));
        assert!(args.contains(&"--turn-screen-off".to_string()));
        assert!(args.contains(&"--no-audio".to_string()));
        assert!(args.contains(&"--always-on-top".to_string()));
    }
}
