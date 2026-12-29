use std::process::Stdio;
use std::time::Duration;

use omarchy_connect_core::transport::send_control_envelope;
use omarchy_connect_core::{sha256_hex, Envelope, PacketBody};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tracing::{debug, warn};

use crate::state::DaemonState;

const MAX_CLIPBOARD_BYTES: usize = 512 * 1024;
const POLL_INTERVAL_MS: u64 = 750;

/// Write text into the Wayland clipboard using `wl-copy` (no shell invocation) and
/// record its SHA-256 hash so the watcher does not echo it back to peers.
pub async fn set_wayland_clipboard(
    state: &DaemonState,
    text: &str,
    source_name: &str,
) -> Result<(), String> {
    let sha = sha256_hex(text.as_bytes());
    let mut child = Command::new("wl-copy")
        .arg("--type")
        .arg("text/plain;charset=utf-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("failed to launch wl-copy: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(text.as_bytes())
            .await
            .map_err(|e| format!("failed to write to wl-copy: {e}"))?;
        let _ = stdin.shutdown().await;
    }

    let status = child
        .wait()
        .await
        .map_err(|e| format!("wl-copy wait error: {e}"))?;
    if !status.success() {
        return Err(format!("wl-copy exited with status {status}"));
    }

    state
        .record_clipboard(text.to_string(), source_name.to_string(), false, sha)
        .await;
    Ok(())
}

/// Broadcast a clipboard update envelope to all connected trusted peers (or a single target).
pub async fn broadcast_clipboard(
    state: &DaemonState,
    text: &str,
    target_device_id: Option<&str>,
) -> Result<usize, String> {
    if text.len() > MAX_CLIPBOARD_BYTES {
        return Err(format!(
            "Clipboard payload exceeds {MAX_CLIPBOARD_BYTES} byte limit"
        ));
    }
    let sha = sha256_hex(text.as_bytes());
    let (local_name, targets) = {
        let inner = state.inner.read().await;
        let conns = if let Some(id) = target_device_id {
            inner
                .connections
                .get(id)
                .cloned()
                .into_iter()
                .collect::<Vec<_>>()
        } else {
            inner.connections.values().cloned().collect::<Vec<_>>()
        };
        (inner.config.device_name.clone(), conns)
    };

    state
        .record_clipboard(text.to_string(), local_name, true, sha.clone())
        .await;

    let env = Envelope::new(
        &state.identity.device_id,
        PacketBody::ClipboardUpdate {
            mime: "text/plain".into(),
            text: text.to_string(),
            sha256_hex: sha,
        },
    );

    let mut sent = 0usize;
    for conn in targets {
        match send_control_envelope(&conn, &env).await {
            Ok(()) => sent += 1,
            Err(e) => debug!(error = %e, "Failed to push clipboard update to peer"),
        }
    }
    Ok(sent)
}

/// Periodically inspect the Wayland clipboard via `wl-paste`, skipping sensitive password-manager
/// hints (`x-kde-passwordManagerHint`), and push changes to connected trusted peers.
pub async fn run_clipboard_watcher(state: DaemonState) {
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        debug!("WAYLAND_DISPLAY not set; clipboard watcher disabled");
        return;
    }

    let mut ticker = tokio::time::interval(Duration::from_millis(POLL_INTERVAL_MS));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        ticker.tick().await;

        let (enabled, has_peers, last_hash) = {
            let inner = state.inner.read().await;
            (
                inner.config.clipboard_sync,
                !inner.connections.is_empty(),
                inner.last_clipboard_hash.clone(),
            )
        };
        if !enabled || !has_peers {
            continue;
        }

        // Skip sensitive clipboard entries flagged by password managers (KeePassXC/Bitwarden).
        if let Ok(types_out) = Command::new("wl-paste")
            .arg("--list-types")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .await
        {
            if !types_out.status.success() {
                continue;
            }
            let types = String::from_utf8_lossy(&types_out.stdout);
            if types.contains("x-kde-passwordManagerHint") {
                debug!("Skipping clipboard marked with password manager hint");
                continue;
            }
            if !types.contains("text/plain") && !types.contains("UTF8_STRING") {
                continue;
            }
        } else {
            warn!("wl-paste unavailable; stopping clipboard watcher");
            return;
        }

        let Ok(out) = Command::new("wl-paste")
            .args(["--no-newline", "--type", "text/plain"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .await
        else {
            continue;
        };

        if !out.status.success() || out.stdout.is_empty() || out.stdout.len() > MAX_CLIPBOARD_BYTES
        {
            continue;
        }

        let Ok(text) = String::from_utf8(out.stdout) else {
            continue;
        };
        let sha = sha256_hex(text.as_bytes());
        if sha == last_hash {
            continue;
        }

        if let Err(e) = broadcast_clipboard(&state, &text, None).await {
            debug!(error = %e, "Clipboard broadcast skipped");
        }
    }
}
