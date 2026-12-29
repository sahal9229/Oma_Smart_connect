use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use quinn::{
    ClientConfig, Connection, Endpoint, IdleTimeout, RecvStream, SendStream, ServerConfig,
    TransportConfig,
};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName, Error as TlsError, SignatureScheme};

use crate::identity::{cert_fingerprint_hex, constant_time_eq_hex, DeviceIdentity};
use crate::protocol::{read_frame, write_frame, Envelope};
use crate::{ConnectError, Result, ALPN_PROTOCOL, STREAM_TAG_CONTROL};

const DEFAULT_KEEP_ALIVE_SECS: u64 = 10;
const DEFAULT_IDLE_TIMEOUT_SECS: u64 = 45;

/// Client-side certificate verifier enforcing SHA-256 fingerprint pinning when paired,
/// or allowing unverified self-signed certs solely during the initial SAS pairing handshake.
#[derive(Debug)]
struct PinningServerCertVerifier {
    expected_fingerprint: Option<String>,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl ServerCertVerifier for PinningServerCertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, TlsError> {
        if end_entity.as_ref().is_empty() {
            return Err(TlsError::General("empty server certificate".into()));
        }
        let actual_fp = cert_fingerprint_hex(end_entity.as_ref());
        if let Some(expected) = &self.expected_fingerprint {
            if !constant_time_eq_hex(&actual_fp, expected) {
                return Err(TlsError::General(format!(
                    "server certificate fingerprint mismatch (got {actual_fp})"
                )));
            }
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, TlsError> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, TlsError> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Server-side mutual-TLS client certificate verifier checking peer fingerprints against
/// the live trusted set (or allowing unpaired clients to open pairing-only streams).
#[derive(Debug)]
struct PinnedClientCertVerifier {
    trusted_fingerprints: Arc<RwLock<HashSet<String>>>,
    allow_unpaired_pairing: bool,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl ClientCertVerifier for PinnedClientCertVerifier {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> std::result::Result<ClientCertVerified, TlsError> {
        if end_entity.as_ref().is_empty() {
            return Err(TlsError::General("empty client certificate".into()));
        }
        if self.allow_unpaired_pairing {
            return Ok(ClientCertVerified::assertion());
        }
        let actual_fp = cert_fingerprint_hex(end_entity.as_ref());
        let trusted = self
            .trusted_fingerprints
            .read()
            .map_err(|_| TlsError::General("trust store lock poisoned".into()))?;
        if trusted
            .iter()
            .any(|fp| constant_time_eq_hex(fp, &actual_fp))
        {
            Ok(ClientCertVerified::assertion())
        } else {
            Err(TlsError::General(format!(
                "untrusted client certificate {actual_fp}"
            )))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, TlsError> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, TlsError> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }

    fn client_auth_mandatory(&self) -> bool {
        true
    }
}

fn default_transport_config() -> Result<Arc<TransportConfig>> {
    let mut transport = TransportConfig::default();
    transport.keep_alive_interval(Some(Duration::from_secs(DEFAULT_KEEP_ALIVE_SECS)));
    let timeout = IdleTimeout::try_from(Duration::from_secs(DEFAULT_IDLE_TIMEOUT_SECS))
        .map_err(|e| ConnectError::Quic(e.to_string()))?;
    transport.max_idle_timeout(Some(timeout));
    Ok(Arc::new(transport))
}

/// Build a QUIC server endpoint using TLS 1.3 mutual authentication.
pub fn build_server_endpoint(
    bind_addr: SocketAddr,
    identity: &DeviceIdentity,
    trusted_fingerprints: Arc<RwLock<HashSet<String>>>,
    allow_unpaired_pairing: bool,
) -> Result<Endpoint> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let client_verifier = Arc::new(PinnedClientCertVerifier {
        trusted_fingerprints,
        allow_unpaired_pairing,
        provider: Arc::clone(&provider),
    });

    let mut rustls_config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_client_cert_verifier(client_verifier)
        .with_single_cert(identity.cert_chain(), identity.private_key())?;
    rustls_config.alpn_protocols = vec![ALPN_PROTOCOL.to_vec()];

    let quic_crypto = QuicServerConfig::try_from(Arc::new(rustls_config))
        .map_err(|e| ConnectError::Quic(format!("invalid QUIC server TLS config: {e}")))?;
    let mut server_config = ServerConfig::with_crypto(Arc::new(quic_crypto));
    server_config.transport_config(default_transport_config()?);

    Endpoint::server(server_config, bind_addr).map_err(|e| ConnectError::Quic(e.to_string()))
}

/// Build a QUIC client endpoint. If `expected_fingerprint` is `Some`, strictly pin that
/// peer certificate SHA-256 fingerprint; otherwise operate in TOFU pairing mode.
pub fn build_client_endpoint(
    bind_addr: SocketAddr,
    identity: &DeviceIdentity,
    expected_fingerprint: Option<String>,
) -> Result<Endpoint> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = Arc::new(PinningServerCertVerifier {
        expected_fingerprint: expected_fingerprint.map(|s| s.to_ascii_lowercase()),
        provider: Arc::clone(&provider),
    });

    let mut rustls_config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_client_auth_cert(identity.cert_chain(), identity.private_key())?;
    rustls_config.alpn_protocols = vec![ALPN_PROTOCOL.to_vec()];

    let quic_crypto = QuicClientConfig::try_from(rustls_config)
        .map_err(|e| ConnectError::Quic(format!("invalid QUIC client TLS config: {e}")))?;
    let mut client_config = ClientConfig::new(Arc::new(quic_crypto));
    client_config.transport_config(default_transport_config()?);

    let mut endpoint =
        Endpoint::client(bind_addr).map_err(|e| ConnectError::Quic(e.to_string()))?;
    endpoint.set_default_client_config(client_config);
    Ok(endpoint)
}

/// Connect to a remote Omarchy Connect QUIC peer and return `(Connection, peer_fp_hex)`.
pub async fn connect_peer(endpoint: &Endpoint, addr: SocketAddr) -> Result<(Connection, String)> {
    let connecting = endpoint
        .connect(addr, "omarchy-connect.local")
        .map_err(|e| ConnectError::Quic(e.to_string()))?;
    let conn = connecting
        .await
        .map_err(|e| ConnectError::Quic(e.to_string()))?;
    let fp = peer_fingerprint(&conn)?;
    Ok((conn, fp))
}

/// Extract the leaf X.509 certificate SHA-256 fingerprint from an established QUIC connection.
pub fn peer_fingerprint(conn: &Connection) -> Result<String> {
    let identity = conn
        .peer_identity()
        .ok_or_else(|| ConnectError::UntrustedPeer("peer presented no TLS certificate".into()))?;
    let certs = identity
        .downcast_ref::<Vec<CertificateDer<'static>>>()
        .ok_or_else(|| ConnectError::UntrustedPeer("unexpected peer identity type".into()))?;
    let leaf = certs
        .first()
        .ok_or_else(|| ConnectError::UntrustedPeer("empty peer certificate chain".into()))?;
    Ok(cert_fingerprint_hex(leaf.as_ref()))
}

/// Open a unidirectional control stream, write the stream tag + framed envelope, and finish.
pub async fn send_control_envelope(conn: &Connection, envelope: &Envelope) -> Result<()> {
    let mut send = conn
        .open_uni()
        .await
        .map_err(|e| ConnectError::Quic(e.to_string()))?;
    send.write_all(&[STREAM_TAG_CONTROL])
        .await
        .map_err(|e| ConnectError::Quic(e.to_string()))?;
    write_frame(&mut send, envelope).await?;
    send.finish()
        .map_err(|e| ConnectError::Quic(e.to_string()))?;
    Ok(())
}

/// Write a framed envelope to an already-opened QUIC send stream.
pub async fn send_envelope(send: &mut SendStream, envelope: &Envelope) -> Result<()> {
    write_frame(send, envelope).await
}

/// Read a framed envelope from an already-opened QUIC recv stream.
pub async fn recv_envelope(recv: &mut RecvStream) -> Result<Option<Envelope>> {
    read_frame(recv).await
}
