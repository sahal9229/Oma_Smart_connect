pub mod scrcpy;
pub mod transfer;
pub mod webcam;

use std::process::Command;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use scrcpy::{build_scrcpy_args, connect_adb_wireless, spawn_scrcpy, ScrcpyConfig};
pub use transfer::{
    compute_file_sha256, receive_file_stream, sanitize_filename, send_file_stream,
    unique_destination, ReceivedFile, SentFile, TransferProgress,
};
pub use webcam::{
    build_ffmpeg_bridge_args, build_webcam_args, detect_loopback_module_loaded, list_v4l2_devices,
    modprobe_command_hint, spawn_scrcpy_webcam, ScrcpyWebcamConfig,
};

pub type MediaResult<T> = std::result::Result<T, MediaError>;

#[derive(Debug, Error)]
pub enum MediaError {
    #[error("Core error: {0}")]
    Core(#[from] omarchy_connect_core::ConnectError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Required external tool not found: {0}")]
    ToolMissing(String),

    #[error("External tool failed: {0}")]
    ToolFailed(String),

    #[error("Transfer rejected: {0}")]
    TransferRejected(String),

    #[error("Transfer integrity mismatch: expected {expected}, got {actual}")]
    IntegrityMismatch { expected: String, actual: String },

    #[error("Transfer exceeded limit ({actual} > {limit} bytes)")]
    SizeExceeded { actual: u64, limit: u64 },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MediaToolStatus {
    pub scrcpy: bool,
    pub adb: bool,
    pub ffmpeg: bool,
    pub v4l2_ctl: bool,
    pub wl_copy: bool,
    pub wl_paste: bool,
    pub hyprlock: bool,
    pub v4l2loopback_loaded: bool,
    pub video_devices: Vec<String>,
}

/// Probe which optional external media and Wayland helper binaries are available on `PATH`.
pub fn probe_media_tools() -> MediaToolStatus {
    MediaToolStatus {
        scrcpy: has_executable("scrcpy"),
        adb: has_executable("adb"),
        ffmpeg: has_executable("ffmpeg"),
        v4l2_ctl: has_executable("v4l2-ctl"),
        wl_copy: has_executable("wl-copy"),
        wl_paste: has_executable("wl-paste"),
        hyprlock: has_executable("hyprlock"),
        v4l2loopback_loaded: detect_loopback_module_loaded(),
        video_devices: list_v4l2_devices(),
    }
}

pub fn has_executable(name: &str) -> bool {
    Command::new("which")
        .arg(name)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}
