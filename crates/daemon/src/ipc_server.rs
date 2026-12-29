use std::fs;
use std::path::Path;

use omarchy_connect_core::ipc::{DaemonRequest, DaemonResponse};
use omarchy_connect_core::transport::send_control_envelope;
use omarchy_connect_core::{AppConfig, Envelope, LockAction, PacketBody, ShareKind};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tracing::{debug, info, warn};

use crate::clipboard::broadcast_clipboard;
use crate::server::{confirm_pairing, dial_peer, send_file_to_peer, unpair_peer};
use crate::state::DaemonState;
use crate::system::lock_local_screen;

/// Start the user-private Unix domain socket IPC server for CLI and UI communication.
pub async fn start_ipc_server(state: DaemonState) -> anyhow::Result<()> {
    let socket_path = AppConfig::ipc_socket_path();
    if let Some(parent) = socket_path.parent() {
        fs::create_dir_all(parent)?;
    }
    if socket_path.exists() {
        let _ = fs::remove_file(&socket_path);
    }

    let listener = UnixListener::bind(&socket_path)?;
    set_socket_private(&socket_path);
    info!(path = %socket_path.display(), "IPC Unix socket listening");

    tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    let st = state.clone();
                    tokio::spawn(async move {
                        if let Err(e) = handle_ipc_client(st, stream).await {
                            debug!(error = %e, "IPC client disconnected with error");
                        }
                    });
                }
                Err(e) => warn!(error = %e, "IPC accept failed"),
            }
        }
    });

    Ok(())
}

#[cfg(unix)]
fn set_socket_private(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        perms.set_mode(0o600);
        let _ = fs::set_permissions(path, perms);
    }
}

#[cfg(not(unix))]
fn set_socket_private(_path: &Path) {}

async fn handle_ipc_client(state: DaemonState, stream: UnixStream) -> anyhow::Result<()> {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let mut line = String::new();

    while reader.read_line(&mut line).await? > 0 {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            line.clear();
            continue;
        }
        let resp = match serde_json::from_str::<DaemonRequest>(trimmed) {
            Ok(req) => handle_request(state.clone(), req).await,
            Err(e) => DaemonResponse::Error {
                message: format!("Invalid IPC request: {e}"),
            },
        };
        let mut out = serde_json::to_string(&resp)?;
        out.push('\n');
        write_half.write_all(out.as_bytes()).await?;
        write_half.flush().await?;
        line.clear();
    }

    Ok(())
}

async fn handle_request(state: DaemonState, req: DaemonRequest) -> DaemonResponse {
    match req {
        DaemonRequest::GetSnapshot => DaemonResponse::Snapshot {
            data: Box::new(state.snapshot().await),
        },
        DaemonRequest::PairPeer {
            addr,
            port,
            expected_fingerprint,
        } => match dial_peer(state, addr, port, expected_fingerprint, true).await {
            Ok(message) => DaemonResponse::Ok { message },
            Err(message) => DaemonResponse::Error { message },
        },
        DaemonRequest::ConfirmPairing { device_id, accept } => {
            match confirm_pairing(state, &device_id, accept).await {
                Ok(message) => DaemonResponse::Ok { message },
                Err(message) => DaemonResponse::Error { message },
            }
        }
        DaemonRequest::UnpairPeer { device_id } => match unpair_peer(state, &device_id).await {
            Ok(message) => DaemonResponse::Ok { message },
            Err(message) => DaemonResponse::Error { message },
        },
        DaemonRequest::SendClipboard { text, device_id } => {
            match broadcast_clipboard(&state, &text, device_id.as_deref()).await {
                Ok(count) => DaemonResponse::Ok {
                    message: format!("Clipboard pushed to {count} peer(s)"),
                },
                Err(message) => DaemonResponse::Error { message },
            }
        }
        DaemonRequest::SendFile { device_id, path } => {
            match send_file_to_peer(state, &device_id, &path).await {
                Ok(message) => DaemonResponse::Ok { message },
                Err(message) => DaemonResponse::Error { message },
            }
        }
        DaemonRequest::SendNotification {
            device_id,
            title,
            body,
        } => {
            let env = Envelope::new(
                &state.identity.device_id,
                PacketBody::Notification {
                    notification_id: uuid::Uuid::new_v4().to_string(),
                    app_name: "Omarchy Connect".into(),
                    title,
                    body,
                    actions: vec![],
                    dismissible: true,
                },
            );
            send_to_peer(&state, &device_id, env, "Notification sent").await
        }
        DaemonRequest::SendSmsReply {
            device_id,
            thread_id,
            recipient,
            body,
        } => {
            let env = Envelope::new(
                &state.identity.device_id,
                PacketBody::SmsReply {
                    thread_id,
                    recipient,
                    body,
                },
            );
            send_to_peer(&state, &device_id, env, "SMS reply queued").await
        }
        DaemonRequest::DismissNotification {
            device_id,
            notification_id,
        } => {
            {
                let mut inner = state.inner.write().await;
                inner.notifications.retain(|n| n.id != notification_id);
            }
            let env = Envelope::new(
                &state.identity.device_id,
                PacketBody::NotificationDismiss { notification_id },
            );
            send_to_peer(&state, &device_id, env, "Notification dismissed").await
        }
        DaemonRequest::LockPeer { device_id } => {
            let env = Envelope::new(
                &state.identity.device_id,
                PacketBody::LockCommand {
                    action: LockAction::Lock,
                },
            );
            send_to_peer(&state, &device_id, env, "Remote lock command sent").await
        }
        DaemonRequest::LockLocal => match lock_local_screen().await {
            Ok(message) => DaemonResponse::Ok { message },
            Err(message) => DaemonResponse::Error { message },
        },
        DaemonRequest::PingPeer { device_id } => {
            let nonce = omarchy_connect_core::now_unix_ms();
            let env = Envelope::new(&state.identity.device_id, PacketBody::Ping { nonce });
            send_to_peer(&state, &device_id, env, "Ping sent").await
        }
        DaemonRequest::ShareText {
            device_id,
            content,
            is_url,
        } => {
            let env = Envelope::new(
                &state.identity.device_id,
                PacketBody::Share {
                    kind: if is_url {
                        ShareKind::Url
                    } else {
                        ShareKind::Text
                    },
                    content,
                    title: None,
                },
            );
            send_to_peer(&state, &device_id, env, "Shared with peer").await
        }
        DaemonRequest::UpdateConfig { config } => {
            if let Err(e) = config.save() {
                return DaemonResponse::Error {
                    message: format!("Failed to save config: {e}"),
                };
            }
            let mut inner = state.inner.write().await;
            inner.config = config;
            DaemonResponse::Ok {
                message: "Configuration updated".into(),
            }
        }
    }
}

async fn send_to_peer(
    state: &DaemonState,
    device_id: &str,
    env: Envelope,
    ok_msg: &str,
) -> DaemonResponse {
    let conn = {
        let inner = state.inner.read().await;
        inner.connections.get(device_id).cloned()
    };
    let Some(conn) = conn else {
        return DaemonResponse::Error {
            message: format!("Peer '{device_id}' is not connected"),
        };
    };
    match send_control_envelope(&conn, &env).await {
        Ok(()) => DaemonResponse::Ok {
            message: ok_msg.to_string(),
        },
        Err(e) => DaemonResponse::Error {
            message: format!("Failed to send packet: {e}"),
        },
    }
}

/// Client helper for CLI commands talking to the running daemon over Unix socket.
pub async fn send_ipc_request(req: &DaemonRequest) -> anyhow::Result<DaemonResponse> {
    let path = AppConfig::ipc_socket_path();
    let stream = UnixStream::connect(&path)
        .await
        .map_err(|e| anyhow::anyhow!("Cannot connect to daemon at {}: {e}", path.display()))?;
    let (read_half, mut write_half) = stream.into_split();
    let mut payload = serde_json::to_string(req)?;
    payload.push('\n');
    write_half.write_all(payload.as_bytes()).await?;
    write_half.flush().await?;

    let mut reader = BufReader::new(read_half);
    let mut line = String::new();
    reader.read_line(&mut line).await?;
    if line.trim().is_empty() {
        anyhow::bail!("Daemon closed IPC connection without a reply");
    }
    Ok(serde_json::from_str(line.trim())?)
}
