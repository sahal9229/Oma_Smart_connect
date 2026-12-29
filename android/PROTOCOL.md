# Omarchy Connect Wire Protocol v1

This document specifies the exact LAN protocol implemented by `crates/core` so the Android companion (and any future clients) interoperate cleanly with `omarchy-connectd`.

## 1. Discovery (mDNS / DNS-SD)

- **Service type:** `_omarchy-connect._udp.local.` (Android `NsdManager`: `_omarchy-connect._udp.`)
- **Default port:** UDP `53318`
- **TXT records:**

| Key | Example | Description |
|-----|---------|-------------|
| `id` | `omarchy-9f31ab...` | Stable random device ID |
| `name` | `latitude-7400` | Human-readable display name |
| `ver` | `1` | Protocol version integer |
| `fp` | `a1b2c3...` (64 hex chars) | Lowercase SHA-256 hex digest of peer's X.509 leaf DER certificate |
| `platform` | `linux` \| `android` | Platform tag |

## 2. Transport & Security (QUIC + mTLS 1.3)

- **Transport:** QUIC over UDP
- **TLS:** TLS 1.3 mutual authentication (both sides present a self-signed ECDSA P-256 X.509 certificate)
- **ALPN:** `omarchy-connect/1`
- **Stream multiplexing:** The first byte of every newly opened stream identifies its type:
  - `0x01` (`STREAM_TAG_CONTROL`): Unidirectional stream carrying one length-prefixed JSON `Envelope`
  - `0x02` (`STREAM_TAG_FILE`): Bidirectional stream carrying a file transfer (`FileOffer` → `FileAccept` → raw bytes → `FileComplete`)

### Pairing (TOFU + 6-Digit SAS)

1. Initiator dials responder over QUIC/mTLS (unpaired mode).
2. Both sides compute the symmetric 6-digit Short Authentication String (SAS):
   ```text
   (first, second) = sort_asc(lowercase(fp_a), lowercase(fp_b))
   digest = SHA-256("omarchy-connect-sas-v1\0" || first || "\0" || second)
   sas_code = format("%06u", u32_be(digest[0..4]) % 1_000_000)
   ```
3. Initiator sends `hello` followed by `pair_request` (containing its `DeviceInfo` and `sas_code`).
4. Both users verify the 6-digit code matches on desktop and phone.
5. Responder sends `pair_response { accepted: true, device }`.
6. Both sides pin the **actual TLS leaf certificate SHA-256 fingerprint** (never trusting an unverified JSON field).
7. Before pairing completes, the daemon strictly rejects all non-pairing packets (`clipboard_update`, `notification`, `sms_incoming`, `share`, `media_control`, `lock_command`, `file_offer`) with `error { code: "unpaired" }`.

## 3. Framing

Each control message is encoded as:

```text
[4-byte big-endian uint32 payload length][UTF-8 JSON payload]
```

- Maximum control frame size: `4 MiB` (`4_194_304` bytes).
- Empty (`len == 0`) or oversized frames MUST be rejected immediately.

### Envelope Schema

```json
{
  "id": "550e8400-e29b-41d4-a716-446655440000",
  "version": 1,
  "timestamp_ms": 1767026000000,
  "sender_id": "android-abc123",
  "body": {
    "type": "notification",
    "notification_id": "42",
    "app_name": "Messages",
    "title": "Alex",
    "body": "On my way!",
    "actions": ["reply"],
    "dismissible": true
  }
}
```

### Supported `body.type` Variants

- `hello` — `{ device }`
- `pair_request` — `{ device, sas_code }`
- `pair_response` — `{ accepted, device, reason? }`
- `unpair` — `{ reason? }`
- `ping` / `pong` — `{ nonce }`
- `battery_status` — `{ percent, charging }`
- `clipboard_update` — `{ mime, text, sha256_hex }`
- `notification` — `{ notification_id, app_name, title, body, actions, dismissible }`
- `notification_action` — `{ notification_id, action }`
- `notification_dismiss` — `{ notification_id }`
- `sms_incoming` — `{ thread_id, sender, display_name?, body, timestamp_ms }`
- `sms_reply` — `{ thread_id, recipient, body }`
- `share` — `{ kind: "url"|"text", content, title? }`
- `media_control` — `{ command: "play_pause"|"next"|"previous"|"volume_up"|"volume_down"|"mute" }`
- `lock_command` — `{ action: "lock"|"unlock_request" }`
- `file_offer` — `{ transfer_id, filename, size_bytes, sha256_hex, mime? }`
- `file_accept` — `{ transfer_id, accepted, reason? }`
- `file_complete` — `{ transfer_id, ok, sha256_hex?, error? }`
- `error` — `{ code, message }`

## 4. File Transfer Flow (`0x02`)

1. Sender opens bidirectional QUIC stream and writes byte `0x02`.
2. Sender writes `FileOffer` frame.
3. Receiver checks trust, `size_bytes <= 10 GiB`, sanitizes filename, and replies with `FileAccept`.
4. Sender streams exactly `size_bytes` raw bytes in 64 KiB chunks and calls stream `finish()`.
5. Receiver writes to a hidden `.part` file while computing SHA-256 incrementally.
6. Receiver verifies exact byte count and constant-time SHA-256 equality, atomically renames `.part` → final destination (avoiding overwrite via ` (1)` suffix), and sends `FileComplete`.
