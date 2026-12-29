pub mod config;
pub mod discovery;
pub mod error;
pub mod identity;
pub mod ipc;
pub mod protocol;
pub mod transport;

pub use config::AppConfig;
pub use discovery::{DiscoveryEvent, DiscoveryHandle, PeerRecord};
pub use error::{ConnectError, Result};
pub use identity::{
    cert_fingerprint_hex, compute_sas_code, constant_time_eq_hex, format_fingerprint_short,
    sha256_hex, DeviceIdentity, TrustStore, TrustedPeer,
};
pub use protocol::{
    decode_frame, encode_frame, now_unix_ms, read_frame, write_frame, DeviceInfo, DevicePlatform,
    Envelope, LockAction, MediaCommand, PacketBody, ShareKind,
};

/// mDNS-SD service type (must end with `._udp.local.` for `mdns-sd`).
pub const SERVICE_TYPE: &str = "_omarchy-connect._udp.local.";

/// TLS ALPN identifier negotiated over QUIC.
pub const ALPN_PROTOCOL: &[u8] = b"omarchy-connect/1";

/// Default UDP port for QUIC transport.
pub const DEFAULT_PORT: u16 = 53318;

/// Wire protocol version.
pub const PROTOCOL_VERSION: u8 = 1;

/// Hard upper bound for a single framed JSON control packet (4 MiB).
pub const MAX_FRAME_SIZE: usize = 4 * 1024 * 1024;

/// Chunk size for streaming file transfers over dedicated QUIC streams (64 KiB).
pub const FILE_CHUNK_SIZE: usize = 64 * 1024;

/// Hard upper bound for an accepted incoming file transfer (10 GiB).
pub const MAX_FILE_SIZE: u64 = 10 * 1024 * 1024 * 1024;

/// Dedicated stream type tag bytes sent first on each bidirectional/uni QUIC stream.
pub const STREAM_TAG_CONTROL: u8 = 0x01;
pub const STREAM_TAG_FILE: u8 = 0x02;
