use serde::{Deserialize, Serialize};

use crate::config::AppConfig;
use crate::identity::TrustedPeer;
use crate::protocol::DevicePlatform;

/// Requests sent from the UI or CLI over the local Unix domain socket.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum DaemonRequest {
    GetSnapshot,
    PairPeer {
        addr: String,
        port: u16,
        #[serde(default)]
        expected_fingerprint: Option<String>,
    },
    ConfirmPairing {
        device_id: String,
        accept: bool,
    },
    UnpairPeer {
        device_id: String,
    },
    SendClipboard {
        text: String,
        #[serde(default)]
        device_id: Option<String>,
    },
    SendFile {
        device_id: String,
        path: String,
    },
    SendNotification {
        device_id: String,
        title: String,
        body: String,
    },
    SendSmsReply {
        device_id: String,
        thread_id: String,
        recipient: String,
        body: String,
    },
    DismissNotification {
        device_id: String,
        notification_id: String,
    },
    LockPeer {
        device_id: String,
    },
    LockLocal,
    PingPeer {
        device_id: String,
    },
    UpdateConfig {
        config: AppConfig,
    },
    ShareText {
        device_id: String,
        content: String,
        is_url: bool,
    },
}

/// Responses returned by the daemon over the local Unix domain socket.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DaemonResponse {
    Snapshot { data: Box<DaemonSnapshot> },
    Ok { message: String },
    Error { message: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonSnapshot {
    pub device_id: String,
    pub device_name: String,
    pub fingerprint: String,
    pub listen_port: u16,
    pub uptime_secs: u64,
    pub config: AppConfig,
    pub discovered_peers: Vec<PeerView>,
    pub trusted_peers: Vec<TrustedPeer>,
    pub connected_device_ids: Vec<String>,
    pub pending_pairings: Vec<PendingPairView>,
    pub notifications: Vec<NotificationView>,
    pub clipboard_history: Vec<ClipboardEntry>,
    pub transfers: Vec<TransferView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerView {
    pub device_id: String,
    pub display_name: String,
    pub platform: DevicePlatform,
    pub addr: String,
    pub port: u16,
    pub fingerprint: String,
    pub trusted: bool,
    pub connected: bool,
    pub battery_percent: Option<u8>,
    pub battery_charging: Option<bool>,
    pub last_seen_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingPairView {
    pub device_id: String,
    pub display_name: String,
    pub platform: DevicePlatform,
    pub fingerprint: String,
    pub sas_code: String,
    pub addr: String,
    pub port: u16,
    pub incoming: bool,
    pub created_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotificationView {
    pub id: String,
    pub device_id: String,
    pub device_name: String,
    pub app_name: String,
    pub title: String,
    pub body: String,
    pub is_sms: bool,
    pub sms_thread_id: Option<String>,
    pub sms_sender: Option<String>,
    pub timestamp_ms: u64,
    pub dismissible: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardEntry {
    pub text: String,
    pub source_name: String,
    pub outgoing: bool,
    pub timestamp_ms: u64,
    pub sha256_short: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferView {
    pub transfer_id: String,
    pub device_id: String,
    pub filename: String,
    pub total_bytes: u64,
    pub transferred_bytes: u64,
    pub outgoing: bool,
    pub state: String,
    pub error: Option<String>,
    pub saved_path: Option<String>,
}
