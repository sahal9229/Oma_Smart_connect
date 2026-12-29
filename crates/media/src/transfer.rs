use std::path::{Path, PathBuf};

use omarchy_connect_core::{
    constant_time_eq_hex, read_frame, write_frame, ConnectError, Envelope, PacketBody,
    FILE_CHUNK_SIZE, MAX_FILE_SIZE, STREAM_TAG_FILE,
};
use quinn::{Connection, RecvStream, SendStream};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::fs::{self, File};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

use crate::{MediaError, MediaResult};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferProgress {
    pub transfer_id: Uuid,
    pub filename: String,
    pub transferred_bytes: u64,
    pub total_bytes: u64,
    pub outgoing: bool,
}

#[derive(Debug, Clone)]
pub struct SentFile {
    pub transfer_id: Uuid,
    pub filename: String,
    pub size_bytes: u64,
    pub sha256_hex: String,
}

#[derive(Debug, Clone)]
pub struct ReceivedFile {
    pub transfer_id: Uuid,
    pub filename: String,
    pub size_bytes: u64,
    pub sha256_hex: String,
    pub saved_path: PathBuf,
}

/// Strip directory components, reject traversal segments, control characters, and hidden dots.
pub fn sanitize_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("received_file");
    let filtered: String = base
        .chars()
        .filter(|c| !c.is_control() && *c != '/' && *c != '\\' && *c != '\0')
        .collect();
    let trimmed = filtered.trim().trim_start_matches('.').trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return "received_file".to_string();
    }
    if trimmed.len() <= 180 {
        return trimmed.to_string();
    }
    // Truncate cleanly on a UTF-8 char boundary.
    let mut end = 180;
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    let truncated = trimmed[..end].trim_end_matches('.');
    if truncated.is_empty() {
        "received_file".to_string()
    } else {
        truncated.to_string()
    }
}

/// Pick a non-colliding file path in `dir` by appending ` (1)`, ` (2)`, etc.
pub fn unique_destination(dir: &Path, safe_name: &str) -> PathBuf {
    let candidate = dir.join(safe_name);
    if !candidate.exists() {
        return candidate;
    }
    let path = Path::new(safe_name);
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| safe_name.to_string());
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    for idx in 1..10_000u32 {
        let next = dir.join(format!("{stem} ({idx}){ext}"));
        if !next.exists() {
            return next;
        }
    }
    dir.join(format!("{stem}-{}{ext}", Uuid::new_v4().simple()))
}

/// Compute file size and lowercase hex SHA-256 hash using streaming async I/O.
pub async fn compute_file_sha256(path: &Path) -> MediaResult<(u64, String)> {
    let mut file = File::open(path).await?;
    let mut hasher = Sha256::new();
    let mut total: u64 = 0;
    let mut buf = vec![0u8; FILE_CHUNK_SIZE];
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((total, hex::encode(hasher.finalize())))
}

/// Send a local file over a dedicated bidirectional QUIC stream.
pub async fn send_file_stream<F>(
    conn: &Connection,
    sender_id: &str,
    path: &Path,
    on_progress: F,
) -> MediaResult<SentFile>
where
    F: Fn(TransferProgress) + Send + Sync,
{
    let raw_name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "file.bin".to_string());
    let filename = sanitize_filename(&raw_name);
    let (size_bytes, sha256_hex) = compute_file_sha256(path).await?;
    if size_bytes > MAX_FILE_SIZE {
        return Err(MediaError::SizeExceeded {
            actual: size_bytes,
            limit: MAX_FILE_SIZE,
        });
    }

    let transfer_id = Uuid::new_v4();
    let (mut send, mut recv) = conn
        .open_bi()
        .await
        .map_err(|e| ConnectError::Quic(e.to_string()))?;

    send.write_all(&[STREAM_TAG_FILE])
        .await
        .map_err(|e| ConnectError::Quic(e.to_string()))?;

    let offer = Envelope::new(
        sender_id,
        PacketBody::FileOffer {
            transfer_id,
            filename: filename.clone(),
            size_bytes,
            sha256_hex: sha256_hex.clone(),
            mime: None,
        },
    );
    write_frame(&mut send, &offer).await?;

    let accept_env = read_frame(&mut recv)
        .await?
        .ok_or_else(|| ConnectError::Protocol("peer closed stream before FileAccept".into()))?;
    match accept_env.body {
        PacketBody::FileAccept {
            transfer_id: id,
            accepted,
            reason,
        } if id == transfer_id => {
            if !accepted {
                return Err(MediaError::TransferRejected(
                    reason.unwrap_or_else(|| "declined by peer".into()),
                ));
            }
        }
        other => {
            return Err(
                ConnectError::Protocol(format!("expected FileAccept, got {other:?}")).into(),
            );
        }
    }

    let mut file = File::open(path).await?;
    let mut buf = vec![0u8; FILE_CHUNK_SIZE];
    let mut sent_bytes: u64 = 0;
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        send.write_all(&buf[..n])
            .await
            .map_err(|e| ConnectError::Quic(e.to_string()))?;
        sent_bytes += n as u64;
        on_progress(TransferProgress {
            transfer_id,
            filename: filename.clone(),
            transferred_bytes: sent_bytes,
            total_bytes: size_bytes,
            outgoing: true,
        });
    }
    send.finish()
        .map_err(|e| ConnectError::Quic(e.to_string()))?;

    let complete = read_frame(&mut recv)
        .await?
        .ok_or_else(|| ConnectError::Protocol("peer closed stream before FileComplete".into()))?;
    match complete.body {
        PacketBody::FileComplete { ok: true, .. } => Ok(SentFile {
            transfer_id,
            filename,
            size_bytes,
            sha256_hex,
        }),
        PacketBody::FileComplete {
            ok: false, error, ..
        } => Err(MediaError::TransferRejected(
            error.unwrap_or_else(|| "remote write failed".into()),
        )),
        other => {
            Err(ConnectError::Protocol(format!("expected FileComplete, got {other:?}")).into())
        }
    }
}

/// Receive a file offered over an already-accepted bidirectional QUIC stream
/// (after the caller has consumed `STREAM_TAG_FILE`).
pub async fn receive_file_stream<F>(
    sender_id: &str,
    send: &mut SendStream,
    recv: &mut RecvStream,
    download_dir: &Path,
    auto_accept: bool,
    on_progress: F,
) -> MediaResult<ReceivedFile>
where
    F: Fn(TransferProgress) + Send + Sync,
{
    let offer_env = read_frame(recv)
        .await?
        .ok_or_else(|| ConnectError::Protocol("empty file transfer stream".into()))?;
    let (transfer_id, raw_name, size_bytes, expected_sha) = match offer_env.body {
        PacketBody::FileOffer {
            transfer_id,
            filename,
            size_bytes,
            sha256_hex,
            ..
        } => (transfer_id, filename, size_bytes, sha256_hex),
        other => {
            return Err(
                ConnectError::Protocol(format!("expected FileOffer, got {other:?}")).into(),
            );
        }
    };

    if !auto_accept {
        let reject = Envelope::new(
            sender_id,
            PacketBody::FileAccept {
                transfer_id,
                accepted: false,
                reason: Some("auto-accept disabled".into()),
            },
        );
        write_frame(send, &reject).await?;
        let _ = send.finish();
        return Err(MediaError::TransferRejected("auto-accept disabled".into()));
    }

    if size_bytes > MAX_FILE_SIZE {
        let reject = Envelope::new(
            sender_id,
            PacketBody::FileAccept {
                transfer_id,
                accepted: false,
                reason: Some(format!("file exceeds max size ({MAX_FILE_SIZE} bytes)")),
            },
        );
        write_frame(send, &reject).await?;
        let _ = send.finish();
        return Err(MediaError::SizeExceeded {
            actual: size_bytes,
            limit: MAX_FILE_SIZE,
        });
    }

    fs::create_dir_all(download_dir).await?;
    let safe_name = sanitize_filename(&raw_name);
    let final_path = unique_destination(download_dir, &safe_name);
    let part_path = final_path.with_file_name(format!(
        ".{}.{}.part",
        final_path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "transfer".into()),
        transfer_id.simple()
    ));

    let accept = Envelope::new(
        sender_id,
        PacketBody::FileAccept {
            transfer_id,
            accepted: true,
            reason: None,
        },
    );
    write_frame(send, &accept).await?;

    let mut file = File::create(&part_path).await?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; FILE_CHUNK_SIZE];
    let mut received_bytes: u64 = 0;

    while received_bytes < size_bytes {
        let remaining = (size_bytes - received_bytes) as usize;
        let to_read = remaining.min(buf.len());
        match recv.read(&mut buf[..to_read]).await {
            Ok(Some(0)) | Ok(None) => break,
            Ok(Some(n)) => {
                file.write_all(&buf[..n]).await?;
                hasher.update(&buf[..n]);
                received_bytes += n as u64;
                on_progress(TransferProgress {
                    transfer_id,
                    filename: safe_name.clone(),
                    transferred_bytes: received_bytes,
                    total_bytes: size_bytes,
                    outgoing: false,
                });
            }
            Err(e) => {
                let _ = fs::remove_file(&part_path).await;
                return Err(ConnectError::Quic(e.to_string()).into());
            }
        }
    }

    file.flush().await?;
    drop(file);

    if received_bytes != size_bytes {
        let _ = fs::remove_file(&part_path).await;
        let msg = format!("incomplete file: expected {size_bytes} bytes, got {received_bytes}");
        let fail = Envelope::new(
            sender_id,
            PacketBody::FileComplete {
                transfer_id,
                ok: false,
                sha256_hex: None,
                error: Some(msg.clone()),
            },
        );
        let _ = write_frame(send, &fail).await;
        let _ = send.finish();
        return Err(ConnectError::Protocol(msg).into());
    }

    let actual_sha = hex::encode(hasher.finalize());
    if !constant_time_eq_hex(&actual_sha, &expected_sha) {
        let _ = fs::remove_file(&part_path).await;
        let fail = Envelope::new(
            sender_id,
            PacketBody::FileComplete {
                transfer_id,
                ok: false,
                sha256_hex: Some(actual_sha.clone()),
                error: Some("sha256 mismatch".into()),
            },
        );
        let _ = write_frame(send, &fail).await;
        let _ = send.finish();
        return Err(MediaError::IntegrityMismatch {
            expected: expected_sha,
            actual: actual_sha,
        });
    }

    fs::rename(&part_path, &final_path).await?;
    let complete = Envelope::new(
        sender_id,
        PacketBody::FileComplete {
            transfer_id,
            ok: true,
            sha256_hex: Some(actual_sha.clone()),
            error: None,
        },
    );
    write_frame(send, &complete).await?;
    let _ = send.finish();

    Ok(ReceivedFile {
        transfer_id,
        filename: safe_name,
        size_bytes,
        sha256_hex: actual_sha,
        saved_path: final_path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_blocks_path_traversal_and_hidden_files() {
        assert_eq!(sanitize_filename("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_filename("..\\..\\evil.sh"), "evil.sh");
        assert_eq!(sanitize_filename(".bashrc"), "bashrc");
        assert_eq!(sanitize_filename(".."), "received_file");
        assert_eq!(sanitize_filename("a\0b\nc.txt"), "abc.txt");
        assert_eq!(
            sanitize_filename("vacation photo.jpg"),
            "vacation photo.jpg"
        );
    }

    #[test]
    fn unique_destination_adds_numeric_suffix() {
        let dir = std::env::temp_dir().join(format!("omarchy-uniq-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = unique_destination(&dir, "note.txt");
        std::fs::write(&first, b"1").unwrap();
        let second = unique_destination(&dir, "note.txt");
        assert_eq!(second.file_name().unwrap(), "note (1).txt");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
