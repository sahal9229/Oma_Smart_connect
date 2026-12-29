use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use uuid::Uuid;

use crate::{ConnectError, Result, MAX_FRAME_SIZE, PROTOCOL_VERSION};

/// Current Unix epoch time in milliseconds.
pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DevicePlatform {
    Linux,
    Android,
    #[default]
    Unknown,
}

impl DevicePlatform {
    pub fn as_str(&self) -> &'static str {
        match self {
            DevicePlatform::Linux => "linux",
            DevicePlatform::Android => "android",
            DevicePlatform::Unknown => "unknown",
        }
    }

    pub fn from_txt(value: &str) -> Self {
        match value.to_ascii_lowercase().as_str() {
            "linux" | "omarchy" => DevicePlatform::Linux,
            "android" => DevicePlatform::Android,
            _ => DevicePlatform::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub platform: DevicePlatform,
    pub protocol_version: u8,
    pub fingerprint: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
}

impl DeviceInfo {
    pub fn default_linux(id: String, name: String, fingerprint: String) -> Self {
        Self {
            id,
            name,
            platform: DevicePlatform::Linux,
            protocol_version: PROTOCOL_VERSION,
            fingerprint,
            capabilities: vec![
                "clipboard".into(),
                "notifications".into(),
                "sms".into(),
                "share".into(),
                "file_transfer".into(),
                "lock".into(),
                "media".into(),
            ],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareKind {
    Url,
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaCommand {
    PlayPause,
    Next,
    Previous,
    VolumeUp,
    VolumeDown,
    Mute,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LockAction {
    Lock,
    UnlockRequest,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    pub id: Uuid,
    pub version: u8,
    pub timestamp_ms: u64,
    pub sender_id: String,
    pub body: PacketBody,
}

impl Envelope {
    pub fn new(sender_id: impl Into<String>, body: PacketBody) -> Self {
        Self {
            id: Uuid::new_v4(),
            version: PROTOCOL_VERSION,
            timestamp_ms: now_unix_ms(),
            sender_id: sender_id.into(),
            body,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PacketBody {
    Hello {
        device: DeviceInfo,
    },
    PairRequest {
        device: DeviceInfo,
        sas_code: String,
    },
    PairResponse {
        accepted: bool,
        device: DeviceInfo,
        #[serde(default)]
        reason: Option<String>,
    },
    Unpair {
        #[serde(default)]
        reason: Option<String>,
    },
    Ping {
        nonce: u64,
    },
    Pong {
        nonce: u64,
    },
    BatteryStatus {
        percent: u8,
        charging: bool,
    },
    ClipboardUpdate {
        mime: String,
        text: String,
        sha256_hex: String,
    },
    Notification {
        notification_id: String,
        app_name: String,
        title: String,
        body: String,
        #[serde(default)]
        actions: Vec<String>,
        #[serde(default = "default_true")]
        dismissible: bool,
    },
    NotificationAction {
        notification_id: String,
        action: String,
    },
    NotificationDismiss {
        notification_id: String,
    },
    SmsIncoming {
        thread_id: String,
        sender: String,
        #[serde(default)]
        display_name: Option<String>,
        body: String,
        timestamp_ms: u64,
    },
    SmsReply {
        thread_id: String,
        recipient: String,
        body: String,
    },
    Share {
        kind: ShareKind,
        content: String,
        #[serde(default)]
        title: Option<String>,
    },
    MediaControl {
        command: MediaCommand,
    },
    LockCommand {
        action: LockAction,
    },
    FileOffer {
        transfer_id: Uuid,
        filename: String,
        size_bytes: u64,
        sha256_hex: String,
        #[serde(default)]
        mime: Option<String>,
    },
    FileAccept {
        transfer_id: Uuid,
        accepted: bool,
        #[serde(default)]
        reason: Option<String>,
    },
    FileComplete {
        transfer_id: Uuid,
        ok: bool,
        #[serde(default)]
        sha256_hex: Option<String>,
        #[serde(default)]
        error: Option<String>,
    },
    Error {
        code: String,
        message: String,
    },
}

fn default_true() -> bool {
    true
}

/// Encode an envelope into a 4-byte big-endian length-prefixed JSON frame.
pub fn encode_frame(envelope: &Envelope) -> Result<Vec<u8>> {
    let payload = serde_json::to_vec(envelope)?;
    if payload.len() > MAX_FRAME_SIZE {
        return Err(ConnectError::FrameTooLarge {
            size: payload.len(),
            max: MAX_FRAME_SIZE,
        });
    }
    let len = payload.len() as u32;
    let mut buf = Vec::with_capacity(4 + payload.len());
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(&payload);
    Ok(buf)
}

/// Decode a single length-prefixed JSON frame from a complete byte slice.
pub fn decode_frame(frame: &[u8]) -> Result<Envelope> {
    if frame.len() < 4 {
        return Err(ConnectError::Protocol(
            "frame shorter than 4-byte header".into(),
        ));
    }
    let len = u32::from_be_bytes([frame[0], frame[1], frame[2], frame[3]]) as usize;
    if len == 0 {
        return Err(ConnectError::Protocol("empty frame payload".into()));
    }
    if len > MAX_FRAME_SIZE {
        return Err(ConnectError::FrameTooLarge {
            size: len,
            max: MAX_FRAME_SIZE,
        });
    }
    if frame.len() - 4 < len {
        return Err(ConnectError::Protocol(format!(
            "truncated frame: expected {len} bytes, got {}",
            frame.len() - 4
        )));
    }
    let env: Envelope = serde_json::from_slice(&frame[4..4 + len])?;
    if env.version != PROTOCOL_VERSION {
        return Err(ConnectError::Protocol(format!(
            "unsupported protocol version {} (expected {})",
            env.version, PROTOCOL_VERSION
        )));
    }
    Ok(env)
}

/// Write a length-prefixed JSON envelope to an async writer.
pub async fn write_frame<W: AsyncWrite + Unpin>(writer: &mut W, envelope: &Envelope) -> Result<()> {
    let bytes = encode_frame(envelope)?;
    writer.write_all(&bytes).await?;
    writer.flush().await?;
    Ok(())
}

/// Read a length-prefixed JSON envelope from an async reader.
/// Returns `Ok(None)` on clean EOF before the header begins.
pub async fn read_frame<R: AsyncRead + Unpin>(reader: &mut R) -> Result<Option<Envelope>> {
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 {
        return Err(ConnectError::Protocol("empty frame payload".into()));
    }
    if len > MAX_FRAME_SIZE {
        return Err(ConnectError::FrameTooLarge {
            size: len,
            max: MAX_FRAME_SIZE,
        });
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload).await?;
    let env: Envelope = serde_json::from_slice(&payload)?;
    if env.version != PROTOCOL_VERSION {
        return Err(ConnectError::Protocol(format!(
            "unsupported protocol version {} (expected {})",
            env.version, PROTOCOL_VERSION
        )));
    }
    Ok(Some(env))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_envelope_frame() {
        let env = Envelope::new(
            "laptop-01",
            PacketBody::ClipboardUpdate {
                mime: "text/plain".into(),
                text: "hello from omarchy".into(),
                sha256_hex: "deadbeef".into(),
            },
        );
        let bytes = encode_frame(&env).unwrap();
        let decoded = decode_frame(&bytes).unwrap();
        assert_eq!(env, decoded);
    }

    #[test]
    fn rejects_oversized_header() {
        let mut bad = Vec::new();
        bad.extend_from_slice(&((MAX_FRAME_SIZE as u32) + 1).to_be_bytes());
        let err = decode_frame(&bad).unwrap_err();
        assert!(matches!(err, ConnectError::FrameTooLarge { .. }));
    }

    #[test]
    fn rejects_truncated_frame() {
        let mut bad = Vec::new();
        bad.extend_from_slice(&100u32.to_be_bytes());
        bad.extend_from_slice(b"{}");
        let err = decode_frame(&bad).unwrap_err();
        assert!(matches!(err, ConnectError::Protocol(_)));
    }

    #[test]
    fn rejects_wrong_protocol_version() {
        let mut env = Envelope::new("a", PacketBody::Ping { nonce: 42 });
        env.version = 99;
        let bytes = encode_frame(&env).unwrap();
        let err = decode_frame(&bytes).unwrap_err();
        assert!(matches!(err, ConnectError::Protocol(_)));
    }

    #[tokio::test]
    async fn async_read_write_frame_and_eof() {
        let env = Envelope::new(
            "phone-01",
            PacketBody::Notification {
                notification_id: "n1".into(),
                app_name: "Messages".into(),
                title: "Alex".into(),
                body: "On my way!".into(),
                actions: vec!["reply".into()],
                dismissible: true,
            },
        );
        let mut wire = Vec::new();
        write_frame(&mut wire, &env).await.unwrap();

        let mut cursor = std::io::Cursor::new(wire);
        let got = read_frame(&mut cursor).await.unwrap();
        assert_eq!(got, Some(env));
        let eof = read_frame(&mut cursor).await.unwrap();
        assert_eq!(eof, None);
    }
}
