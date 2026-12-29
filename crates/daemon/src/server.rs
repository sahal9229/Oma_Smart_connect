use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;

use omarchy_connect_core::ipc::{NotificationView, PendingPairView, TransferView};
use omarchy_connect_core::transport::{
    build_client_endpoint, build_server_endpoint, connect_peer, peer_fingerprint,
    send_control_envelope,
};
use omarchy_connect_core::{
    compute_sas_code, now_unix_ms, read_frame, DiscoveryEvent, DiscoveryHandle, Envelope,
    LockAction, PacketBody, ShareKind, TrustedPeer, STREAM_TAG_CONTROL, STREAM_TAG_FILE,
};
use omarchy_connect_media::{receive_file_stream, send_file_stream};
use quinn::{Connection, Endpoint};
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use crate::clipboard::set_wayland_clipboard;
use crate::state::{BatteryState, DaemonState, PendingPairing};
use crate::system::{handle_media_command, lock_local_screen, show_desktop_notification};

/// Start the QUIC listener and mDNS advertiser/browser background tasks.
pub async fn start_network_services(state: DaemonState) -> anyhow::Result<Endpoint> {
    let (listen_port, device_name) = {
        let inner = state.inner.read().await;
        (inner.config.listen_port, inner.config.device_name.clone())
    };
    let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), listen_port);
    let server_endpoint = build_server_endpoint(
        bind_addr,
        &state.identity,
        state.trusted_fps.clone(),
        // Allow unpaired clients to open pairing-only streams; all other packets check trust.
        true,
    )?;
    info!(%bind_addr, fingerprint = %state.identity.fingerprint, "QUIC server listening");

    // Spawn QUIC accept loop.
    let accept_ep = server_endpoint.clone();
    let accept_state = state.clone();
    tokio::spawn(async move {
        while let Some(incoming) = accept_ep.accept().await {
            let st = accept_state.clone();
            tokio::spawn(async move {
                match incoming.await {
                    Ok(conn) => {
                        if let Err(e) = handle_connection(st, conn, None).await {
                            debug!(error = %e, "Incoming QUIC connection ended");
                        }
                    }
                    Err(e) => debug!(error = %e, "Failed to accept incoming QUIC connection"),
                }
            });
        }
    });

    // Spawn mDNS discovery announcer and browser.
    match DiscoveryHandle::new() {
        Ok(mut mdns) => {
            if let Err(e) = mdns.announce(&state.identity, &device_name, listen_port) {
                warn!(error = %e, "Failed to advertise mDNS service");
            }
            match mdns.browse() {
                Ok(rx) => {
                    let (tx, mut mrx) = mpsc::channel::<DiscoveryEvent>(64);
                    let self_id = state.identity.device_id.clone();
                    std::thread::spawn(move || {
                        while let Ok(event) = rx.recv() {
                            if let Some(parsed) = DiscoveryHandle::parse_event(event, &self_id) {
                                if tx.blocking_send(parsed).is_err() {
                                    break;
                                }
                            }
                        }
                        mdns.shutdown();
                    });

                    let mdns_state = state.clone();
                    tokio::spawn(async move {
                        while let Some(evt) = mrx.recv().await {
                            match evt {
                                DiscoveryEvent::Resolved(record) => {
                                    debug!(
                                        peer = %record.display_name,
                                        id = %record.device_id,
                                        port = record.port,
                                        "Discovered mDNS peer"
                                    );
                                    let should_autoconnect = {
                                        let mut inner = mdns_state.inner.write().await;
                                        let dev_id = record.device_id.clone();
                                        let trusted = inner.trust_store.get(&dev_id).is_some();
                                        let connected = inner.connections.contains_key(&dev_id);
                                        inner.discovered.insert(dev_id, record.clone());
                                        trusted && !connected
                                    };
                                    if should_autoconnect {
                                        if let Some(ip) = record.preferred_addr() {
                                            let st = mdns_state.clone();
                                            let fp = if record.fingerprint.is_empty() {
                                                None
                                            } else {
                                                Some(record.fingerprint.clone())
                                            };
                                            tokio::spawn(async move {
                                                if let Err(e) = dial_peer(
                                                    st,
                                                    ip.to_string(),
                                                    record.port,
                                                    fp,
                                                    false,
                                                )
                                                .await
                                                {
                                                    debug!(error = %e, "Auto-connect to trusted peer failed");
                                                }
                                            });
                                        }
                                    }
                                }
                                DiscoveryEvent::Removed(fullname) => {
                                    let mut inner = mdns_state.inner.write().await;
                                    inner
                                        .discovered
                                        .retain(|_, v| v.instance_fullname != fullname);
                                }
                            }
                        }
                    });
                }
                Err(e) => {
                    warn!(error = %e, "Failed to start mDNS browser");
                    mdns.shutdown();
                }
            }
        }
        Err(e) => warn!(error = %e, "mDNS unavailable; manual IP pairing remains available"),
    }

    Ok(server_endpoint)
}

/// Dial a remote peer by IP/host and port, optionally initiating a SAS pairing request.
pub async fn dial_peer(
    state: DaemonState,
    addr: String,
    port: u16,
    expected_fp: Option<String>,
    initiate_pairing: bool,
) -> Result<String, String> {
    let target: SocketAddr = format!("{addr}:{port}")
        .parse()
        .map_err(|e| format!("invalid peer address '{addr}:{port}': {e}"))?;
    let local_bind = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0);
    let client_ep = build_client_endpoint(local_bind, &state.identity, expected_fp)
        .map_err(|e| e.to_string())?;
    let (conn, peer_fp) = connect_peer(&client_ep, target)
        .await
        .map_err(|e| e.to_string())?;

    let local_info = state.local_device_info().await;
    let hello = Envelope::new(
        &state.identity.device_id,
        PacketBody::Hello {
            device: local_info.clone(),
        },
    );
    send_control_envelope(&conn, &hello)
        .await
        .map_err(|e| e.to_string())?;

    let sas = compute_sas_code(&state.identity.fingerprint, &peer_fp);
    if initiate_pairing {
        let req = Envelope::new(
            &state.identity.device_id,
            PacketBody::PairRequest {
                device: local_info,
                sas_code: sas.clone(),
            },
        );
        send_control_envelope(&conn, &req)
            .await
            .map_err(|e| e.to_string())?;
    }

    let known_id = state
        .find_trusted_by_fingerprint(&peer_fp)
        .await
        .map(|p| p.device_id);
    if let Some(id) = known_id.clone() {
        let mut inner = state.inner.write().await;
        inner.connections.insert(id, conn.clone());
    }

    let st = state.clone();
    tokio::spawn(async move {
        // Keep the client endpoint alive for the lifetime of this outgoing connection.
        let _keep_alive_ep = client_ep;
        if let Err(e) = handle_connection(st, conn, known_id).await {
            debug!(error = %e, "Outgoing QUIC connection closed");
        }
    });

    if initiate_pairing {
        Ok(format!(
            "Pairing request sent to {target}. Verify 6-digit code: {sas}"
        ))
    } else {
        Ok(format!("Connected to {target}"))
    }
}

/// Confirm or decline a pending pairing request by device ID.
pub async fn confirm_pairing(
    state: DaemonState,
    device_id: &str,
    accept: bool,
) -> Result<String, String> {
    let pending = {
        let mut inner = state.inner.write().await;
        inner.pending_pairings.remove(device_id)
    }
    .ok_or_else(|| format!("No pending pairing request for '{device_id}'"))?;

    let local_info = state.local_device_info().await;
    let resp = Envelope::new(
        &state.identity.device_id,
        PacketBody::PairResponse {
            accepted: accept,
            device: local_info,
            reason: if accept {
                None
            } else {
                Some("declined by user".into())
            },
        },
    );

    if let Some(conn) = &pending.conn {
        let _ = send_control_envelope(conn, &resp).await;
    }

    if accept {
        let trusted = TrustedPeer {
            device_id: pending.view.device_id.clone(),
            name: pending.view.display_name.clone(),
            platform: pending.view.platform,
            fingerprint: pending.view.fingerprint.to_ascii_lowercase(),
            paired_at_ms: now_unix_ms(),
            last_addr: Some(pending.view.addr.clone()),
            last_port: Some(pending.view.port),
        };
        {
            let mut inner = state.inner.write().await;
            inner
                .trust_store
                .upsert(trusted.clone())
                .map_err(|e| e.to_string())?;
            if let Some(conn) = pending.conn {
                inner.connections.insert(trusted.device_id.clone(), conn);
            }
        }
        state.sync_trusted_fps().await;
        Ok(format!(
            "Paired with {} (SAS {})",
            trusted.name, pending.view.sas_code
        ))
    } else {
        if let Some(conn) = pending.conn {
            conn.close(0u32.into(), b"pairing declined");
        }
        Ok(format!(
            "Declined pairing with {}",
            pending.view.display_name
        ))
    }
}

/// Remove a paired device and close any active connection.
pub async fn unpair_peer(state: DaemonState, device_id: &str) -> Result<String, String> {
    let conn_to_close = {
        let mut inner = state.inner.write().await;
        let removed = inner
            .trust_store
            .remove(device_id)
            .map_err(|e| e.to_string())?;
        if removed.is_none() {
            return Err(format!("Device '{device_id}' is not paired"));
        }
        inner.connections.remove(device_id)
    };
    state.sync_trusted_fps().await;
    if let Some(conn) = conn_to_close {
        let env = Envelope::new(
            &state.identity.device_id,
            PacketBody::Unpair {
                reason: Some("unpaired on Omarchy host".into()),
            },
        );
        let _ = send_control_envelope(&conn, &env).await;
        conn.close(0u32.into(), b"unpaired");
    }
    Ok(format!("Unpaired device {device_id}"))
}

/// Send a local file to a connected trusted peer over a dedicated bidirectional QUIC stream.
pub async fn send_file_to_peer(
    state: DaemonState,
    device_id: &str,
    path_str: &str,
) -> Result<String, String> {
    let conn = {
        let inner = state.inner.read().await;
        inner.connections.get(device_id).cloned()
    }
    .ok_or_else(|| format!("Peer '{device_id}' is not currently connected"))?;

    let path = Path::new(path_str);
    if !path.is_file() {
        return Err(format!("File not found: {path_str}"));
    }

    let st_prog = state.clone();
    let dev_id = device_id.to_string();
    let filename_hint = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".into());
    let total_hint = tokio::fs::metadata(path)
        .await
        .map(|m| m.len())
        .unwrap_or(0);

    let sent = send_file_stream(&conn, &state.identity.device_id, path, move |prog| {
        let st = st_prog.clone();
        let d = dev_id.clone();
        let tid = prog.transfer_id.to_string();
        let fname = prog.filename.clone();
        tokio::spawn(async move {
            st.upsert_transfer(TransferView {
                transfer_id: tid,
                device_id: d,
                filename: fname,
                total_bytes: prog.total_bytes,
                transferred_bytes: prog.transferred_bytes,
                outgoing: true,
                state: if prog.transferred_bytes >= prog.total_bytes {
                    "completed".into()
                } else {
                    "sending".into()
                },
                error: None,
                saved_path: None,
            })
            .await;
        });
    })
    .await
    .map_err(|e| {
        let msg = e.to_string();
        let st = state.clone();
        let d = device_id.to_string();
        let f = filename_hint.clone();
        let err_copy = msg.clone();
        tokio::spawn(async move {
            st.upsert_transfer(TransferView {
                transfer_id: uuid::Uuid::new_v4().to_string(),
                device_id: d,
                filename: f,
                total_bytes: total_hint,
                transferred_bytes: 0,
                outgoing: true,
                state: "failed".into(),
                error: Some(err_copy),
                saved_path: None,
            })
            .await;
        });
        msg
    })?;

    Ok(format!(
        "Sent '{}' ({} bytes, sha256 {}...)",
        sent.filename,
        sent.size_bytes,
        &sent.sha256_hex[..sent.sha256_hex.len().min(12)]
    ))
}

async fn handle_connection(
    state: DaemonState,
    conn: Connection,
    initial_device_id: Option<String>,
) -> anyhow::Result<()> {
    let peer_fp = peer_fingerprint(&conn)?;
    let remote = conn.remote_address();
    let mut device_id = initial_device_id;

    if let Some(trusted) = state.find_trusted_by_fingerprint(&peer_fp).await {
        device_id = Some(trusted.device_id.clone());
        let mut inner = state.inner.write().await;
        inner
            .connections
            .insert(trusted.device_id.clone(), conn.clone());
        let mut updated = trusted;
        updated.last_addr = Some(remote.ip().to_string());
        updated.last_port = Some(remote.port());
        let _ = inner.trust_store.upsert(updated);
    }

    loop {
        tokio::select! {
            uni = conn.accept_uni() => {
                let mut recv = uni?;
                let mut tag = [0u8; 1];
                if recv.read_exact(&mut tag).await.is_err() {
                    continue;
                }
                if tag[0] == STREAM_TAG_CONTROL {
                    match read_frame(&mut recv).await {
                        Ok(Some(env)) => {
                            let new_id = dispatch_control_packet(
                                &state,
                                &conn,
                                &peer_fp,
                                remote,
                                env,
                            ).await;
                            if new_id.is_some() {
                                device_id = new_id;
                            }
                        }
                        Ok(None) => {}
                        Err(e) => warn!(error = %e, "Malformed control frame"),
                    }
                }
            }
            bi = conn.accept_bi() => {
                let (mut send, mut recv) = bi?;
                let mut tag = [0u8; 1];
                if recv.read_exact(&mut tag).await.is_err() {
                    continue;
                }
                if tag[0] == STREAM_TAG_FILE {
                    if !state.is_trusted_fingerprint(&peer_fp).await {
                        warn!(%peer_fp, "Rejected file transfer from untrusted peer");
                        let _ = send.finish();
                        continue;
                    }
                    let st = state.clone();
                    let sender_label = device_id
                        .clone()
                        .unwrap_or_else(|| peer_fp.chars().take(12).collect());
                    tokio::spawn(async move {
                        let (download_dir, auto_accept) = {
                            let inner = st.inner.read().await;
                            (
                                inner.config.download_dir.clone(),
                                inner.config.auto_accept_paired_files,
                            )
                        };
                        let st_prog = st.clone();
                        let s_label = sender_label.clone();
                        match receive_file_stream(
                            &st.identity.device_id,
                            &mut send,
                            &mut recv,
                            &download_dir,
                            auto_accept,
                            move |prog| {
                                let st2 = st_prog.clone();
                                let d2 = s_label.clone();
                                let tid = prog.transfer_id.to_string();
                                let fname = prog.filename.clone();
                                tokio::spawn(async move {
                                    st2.upsert_transfer(TransferView {
                                        transfer_id: tid,
                                        device_id: d2,
                                        filename: fname,
                                        total_bytes: prog.total_bytes,
                                        transferred_bytes: prog.transferred_bytes,
                                        outgoing: false,
                                        state: "receiving".into(),
                                        error: None,
                                        saved_path: None,
                                    })
                                    .await;
                                });
                            },
                        )
                        .await
                        {
                            Ok(file) => {
                                let saved = file.saved_path.to_string_lossy().to_string();
                                st.upsert_transfer(TransferView {
                                    transfer_id: file.transfer_id.to_string(),
                                    device_id: sender_label,
                                    filename: file.filename.clone(),
                                    total_bytes: file.size_bytes,
                                    transferred_bytes: file.size_bytes,
                                    outgoing: false,
                                    state: "completed".into(),
                                    error: None,
                                    saved_path: Some(saved.clone()),
                                })
                                .await;
                                show_desktop_notification(
                                    "Omarchy Connect",
                                    "File received",
                                    &format!("{} ({} bytes) → {}", file.filename, file.size_bytes, saved),
                                )
                                .await;
                            }
                            Err(e) => {
                                warn!(error = %e, "Incoming file transfer failed");
                            }
                        }
                    });
                }
            }
        }
    }

    #[allow(unreachable_code)]
    Ok(())
}

async fn dispatch_control_packet(
    state: &DaemonState,
    conn: &Connection,
    peer_fp: &str,
    remote: SocketAddr,
    env: Envelope,
) -> Option<String> {
    let trusted_peer = state.find_trusted_by_fingerprint(peer_fp).await;
    let is_trusted = trusted_peer.is_some();
    let peer_name = trusted_peer
        .as_ref()
        .map(|p| p.name.clone())
        .unwrap_or_else(|| env.sender_id.clone());

    match env.body {
        PacketBody::Hello { device } => {
            info!(peer = %device.name, id = %device.id, trusted = is_trusted, "Received Hello");
            if is_trusted {
                let mut inner = state.inner.write().await;
                inner.connections.insert(device.id.clone(), conn.clone());
            }
            return Some(device.id);
        }
        PacketBody::PairRequest { device, sas_code } => {
            let expected_sas = compute_sas_code(&state.identity.fingerprint, peer_fp);
            if sas_code != expected_sas {
                warn!(
                    peer = %device.name,
                    got = %sas_code,
                    expected = %expected_sas,
                    "SAS mismatch on incoming PairRequest; displaying locally computed code"
                );
            }
            let view = PendingPairView {
                device_id: device.id.clone(),
                display_name: device.name.clone(),
                platform: device.platform,
                fingerprint: peer_fp.to_ascii_lowercase(),
                sas_code: expected_sas.clone(),
                addr: remote.ip().to_string(),
                port: remote.port(),
                incoming: true,
                created_ms: now_unix_ms(),
            };
            {
                let mut inner = state.inner.write().await;
                inner.pending_pairings.insert(
                    device.id.clone(),
                    PendingPairing {
                        view,
                        conn: Some(conn.clone()),
                    },
                );
            }
            show_desktop_notification(
                "Omarchy Connect",
                &format!("Pairing request from {}", device.name),
                &format!("Verify code {expected_sas} in Omarchy Connect UI or run `omarchy-connectd confirm {}`", device.id),
            )
            .await;
            return Some(device.id);
        }
        PacketBody::PairResponse {
            accepted,
            device,
            reason,
        } => {
            if accepted {
                let trusted = TrustedPeer::from_device_info(
                    &device,
                    Some(remote.ip().to_string()),
                    Some(remote.port()),
                );
                // Always pin the actual TLS certificate fingerprint, never an unverified body field.
                let mut pinned = trusted;
                pinned.fingerprint = peer_fp.to_ascii_lowercase();
                {
                    let mut inner = state.inner.write().await;
                    let _ = inner.trust_store.upsert(pinned);
                    inner.pending_pairings.remove(&device.id);
                    inner.connections.insert(device.id.clone(), conn.clone());
                }
                state.sync_trusted_fps().await;
                show_desktop_notification(
                    "Omarchy Connect",
                    "Device paired",
                    &format!("Successfully paired with {}", device.name),
                )
                .await;
            } else {
                let mut inner = state.inner.write().await;
                inner.pending_pairings.remove(&device.id);
                show_desktop_notification(
                    "Omarchy Connect",
                    "Pairing declined",
                    &format!(
                        "{}: {}",
                        device.name,
                        reason.unwrap_or_else(|| "rejected".into())
                    ),
                )
                .await;
            }
            return Some(device.id);
        }
        PacketBody::Ping { nonce } => {
            let pong = Envelope::new(&state.identity.device_id, PacketBody::Pong { nonce });
            let _ = send_control_envelope(conn, &pong).await;
            return None;
        }
        PacketBody::Pong { nonce } => {
            debug!(%peer_name, nonce, "Received Pong");
            return None;
        }
        PacketBody::Error { code, message } => {
            warn!(%peer_name, %code, %message, "Received error packet from peer");
            return None;
        }
        other => {
            if !is_trusted {
                warn!(%peer_fp, "Blocked non-pairing packet from untrusted peer");
                let err = Envelope::new(
                    &state.identity.device_id,
                    PacketBody::Error {
                        code: "unpaired".into(),
                        message: "pair this device before sending commands".into(),
                    },
                );
                let _ = send_control_envelope(conn, &err).await;
                return None;
            }

            match other {
                PacketBody::Unpair { .. } => {
                    let id = env.sender_id;
                    {
                        let mut inner = state.inner.write().await;
                        let _ = inner.trust_store.remove(&id);
                        inner.connections.remove(&id);
                    }
                    state.sync_trusted_fps().await;
                    conn.close(0u32.into(), b"peer unpaired");
                }
                PacketBody::BatteryStatus { percent, charging } => {
                    let mut inner = state.inner.write().await;
                    inner
                        .batteries
                        .insert(env.sender_id, BatteryState { percent, charging });
                }
                PacketBody::ClipboardUpdate { text, .. } => {
                    let sync_enabled = state.inner.read().await.config.clipboard_sync;
                    if sync_enabled {
                        if let Err(e) = set_wayland_clipboard(state, &text, &peer_name).await {
                            warn!(error = %e, "Failed to apply incoming clipboard update");
                        }
                    }
                }
                PacketBody::Notification {
                    notification_id,
                    app_name,
                    title,
                    body,
                    dismissible,
                    ..
                } => {
                    let enabled = state.inner.read().await.config.notification_sync;
                    state
                        .record_notification(NotificationView {
                            id: notification_id,
                            device_id: env.sender_id,
                            device_name: peer_name.clone(),
                            app_name: app_name.clone(),
                            title: title.clone(),
                            body: body.clone(),
                            is_sms: false,
                            sms_thread_id: None,
                            sms_sender: None,
                            timestamp_ms: env.timestamp_ms,
                            dismissible,
                        })
                        .await;
                    if enabled {
                        show_desktop_notification(
                            &format!("{app_name} ({peer_name})"),
                            &title,
                            &body,
                        )
                        .await;
                    }
                }
                PacketBody::SmsIncoming {
                    thread_id,
                    sender,
                    display_name,
                    body,
                    timestamp_ms,
                } => {
                    let title = display_name.unwrap_or_else(|| sender.clone());
                    let enabled = state.inner.read().await.config.notification_sync;
                    state
                        .record_notification(NotificationView {
                            id: env.id.to_string(),
                            device_id: env.sender_id,
                            device_name: peer_name.clone(),
                            app_name: "SMS".into(),
                            title: title.clone(),
                            body: body.clone(),
                            is_sms: true,
                            sms_thread_id: Some(thread_id),
                            sms_sender: Some(sender),
                            timestamp_ms,
                            dismissible: true,
                        })
                        .await;
                    if enabled {
                        show_desktop_notification(&format!("SMS ({peer_name})"), &title, &body)
                            .await;
                    }
                }
                PacketBody::Share {
                    kind,
                    content,
                    title,
                } => {
                    let header = title.unwrap_or_else(|| match kind {
                        ShareKind::Url => "Shared link".into(),
                        ShareKind::Text => "Shared text".into(),
                    });
                    let _ = set_wayland_clipboard(state, &content, &peer_name).await;
                    show_desktop_notification(&format!("Share ({peer_name})"), &header, &content)
                        .await;
                }
                PacketBody::MediaControl { command } => {
                    handle_media_command(command).await;
                }
                PacketBody::LockCommand {
                    action: LockAction::Lock,
                } => {
                    let allowed = state.inner.read().await.config.allow_remote_lock;
                    if allowed {
                        let _ = lock_local_screen().await;
                    } else {
                        warn!(%peer_name, "Ignored remote lock command (disabled in config)");
                    }
                }
                _ => {}
            }
        }
    }
    None
}
