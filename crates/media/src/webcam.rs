use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use tokio::process::{Child, Command};
use tracing::info;

use crate::{has_executable, MediaError, MediaResult};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScrcpyWebcamConfig {
    /// Optional ADB device serial.
    pub serial: Option<String>,
    /// Target v4l2loopback node (e.g. `"/dev/video10"`).
    pub v4l2_sink: String,
    /// `"back"` or `"front"`.
    pub camera_facing: String,
    /// Resolution string such as `"1920x1080"` or `"1280x720"`.
    pub camera_size: String,
    /// Target camera frame rate.
    pub camera_fps: u32,
}

impl Default for ScrcpyWebcamConfig {
    fn default() -> Self {
        Self {
            serial: None,
            v4l2_sink: "/dev/video10".to_string(),
            camera_facing: "back".to_string(),
            camera_size: "1280x720".to_string(),
            camera_fps: 30,
        }
    }
}

/// Enumerate `/dev/video*` device nodes sorted naturally.
pub fn list_v4l2_devices() -> Vec<String> {
    let mut devices = Vec::new();
    if let Ok(entries) = fs::read_dir("/dev") {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("video") {
                devices.push(format!("/dev/{name}"));
            }
        }
    }
    devices.sort();
    devices
}

/// Check whether the `v4l2loopback` kernel module is currently loaded.
pub fn detect_loopback_module_loaded() -> bool {
    Path::new("/sys/module/v4l2loopback").exists()
}

/// Return the command the user can run to load `v4l2loopback` on Arch/Omarchy.
pub fn modprobe_command_hint(video_nr: u32, label: &str) -> String {
    format!(
        "sudo modprobe v4l2loopback devices=1 video_nr={video_nr} card_label=\"{label}\" exclusive_caps=1"
    )
}

/// Build `scrcpy` arguments to stream the Android camera (Android 12+) into a v4l2loopback node.
pub fn build_webcam_args(cfg: &ScrcpyWebcamConfig) -> Vec<String> {
    let mut args = vec!["--video-source=camera".to_string()];
    if let Some(serial) = cfg
        .serial
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        args.push("--serial".into());
        args.push(serial.to_string());
    }
    args.push(format!("--camera-facing={}", cfg.camera_facing.trim()));
    if !cfg.camera_size.trim().is_empty() {
        args.push(format!("--camera-size={}", cfg.camera_size.trim()));
    }
    if cfg.camera_fps > 0 {
        args.push(format!("--camera-fps={}", cfg.camera_fps));
    }
    args.push(format!("--v4l2-sink={}", cfg.v4l2_sink.trim()));
    args.push("--no-window".into());
    args.push("--no-audio".into());
    args
}

/// Launch `scrcpy` camera-to-v4l2loopback streaming (async).
pub fn spawn_scrcpy_webcam(cfg: &ScrcpyWebcamConfig) -> MediaResult<Child> {
    ensure_webcam_prerequisites(&cfg.v4l2_sink)?;
    let args = build_webcam_args(cfg);
    info!(?args, "Launching scrcpy v4l2loopback webcam bridge");
    Ok(Command::new("scrcpy").args(&args).spawn()?)
}

/// Launch `scrcpy` camera-to-v4l2loopback streaming (sync, for UI threads).
pub fn spawn_scrcpy_webcam_sync(cfg: &ScrcpyWebcamConfig) -> MediaResult<std::process::Child> {
    ensure_webcam_prerequisites(&cfg.v4l2_sink)?;
    let args = build_webcam_args(cfg);
    info!(?args, "Launching scrcpy v4l2loopback webcam bridge (UI)");
    Ok(std::process::Command::new("scrcpy").args(&args).spawn()?)
}

fn ensure_webcam_prerequisites(v4l2_sink: &str) -> MediaResult<()> {
    if !has_executable("scrcpy") {
        return Err(MediaError::ToolMissing(
            "scrcpy (install with: sudo pacman -S scrcpy android-tools)".into(),
        ));
    }
    if !Path::new(v4l2_sink).exists() {
        return Err(MediaError::ToolMissing(format!(
            "{v4l2_sink} not found. Load v4l2loopback first:\n{}",
            modprobe_command_hint(10, "OmarchyPhoneCam")
        )));
    }
    Ok(())
}

/// Build `ffmpeg` arguments to relay an MJPEG/RTSP phone camera stream into `/dev/videoN`.
pub fn build_ffmpeg_bridge_args(input_url: &str, v4l2_sink: &str) -> Vec<String> {
    vec![
        "-re".into(),
        "-i".into(),
        input_url.trim().to_string(),
        "-vf".into(),
        "format=yuv420p".into(),
        "-f".into(),
        "v4l2".into(),
        v4l2_sink.trim().to_string(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_scrcpy_webcam_args() {
        let cfg = ScrcpyWebcamConfig::default();
        let args = build_webcam_args(&cfg);
        assert!(args.contains(&"--video-source=camera".to_string()));
        assert!(args.contains(&"--v4l2-sink=/dev/video10".to_string()));
        assert!(args.contains(&"--no-window".to_string()));
        assert!(args.contains(&"--camera-facing=back".to_string()));
    }

    #[test]
    fn builds_ffmpeg_bridge_args() {
        let args = build_ffmpeg_bridge_args("http://192.168.1.42:8080/video", "/dev/video10");
        assert_eq!(args[0], "-re");
        assert_eq!(args.last().map(String::as_str), Some("/dev/video10"));
    }
}
