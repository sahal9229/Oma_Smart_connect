use thiserror::Error;

pub type Result<T> = std::result::Result<T, ConnectError>;

#[derive(Debug, Error)]
pub enum ConnectError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("TOML serialization error: {0}")]
    TomlSer(#[from] toml::ser::Error),

    #[error("TOML deserialization error: {0}")]
    TomlDe(#[from] toml::de::Error),

    #[error("Certificate generation error: {0}")]
    CertGen(#[from] rcgen::Error),

    #[error("TLS error: {0}")]
    Tls(#[from] rustls::Error),

    #[error("Invalid certificate/key encoding: {0}")]
    Encoding(String),

    #[error("mDNS error: {0}")]
    Mdns(String),

    #[error("QUIC error: {0}")]
    Quic(String),

    #[error("Protocol error: {0}")]
    Protocol(String),

    #[error("Frame size {size} exceeds maximum {max}")]
    FrameTooLarge { size: usize, max: usize },

    #[error("Peer certificate verification failed: {0}")]
    UntrustedPeer(String),

    #[error("Peer not found: {0}")]
    PeerNotFound(String),

    #[error("IPC error: {0}")]
    Ipc(String),
}
