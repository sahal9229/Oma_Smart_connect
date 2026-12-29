# Omarchy Connect — Android Companion (Skeleton)

Minimal Kotlin integration skeleton matching [`PROTOCOL.md`](PROTOCOL.md) and `crates/core`.

## Included Components

- `protocol/ProtocolModels.kt` — Wire format models (`Envelope`, `PacketBody` variants, framing helper)
- `net/MdnsDiscovery.kt` — Android `NsdManager` discovery for `_omarchy-connect._udp.`
- `net/PairingIdentity.kt` — SHA-256 cert fingerprint + symmetric 6-digit SAS code derivation
- `service/NotificationListener.kt` — `NotificationListenerService` hook forwarding notifications
- `receiver/SmsReceiver.kt` — `BroadcastReceiver` hook capturing incoming SMS messages
- `ShareActivity.kt` — `ACTION_SEND` share sheet target for URLs, text, and files

## Next Steps to Make It a Full APK

1. Wrap `android/` in a Gradle Android project (`minSdk = 26`, `targetSdk = 35`) with Kotlin Serialization (`kotlinx-serialization-json`).
2. Add a QUIC/TLS 1.3 client library (e.g. `cronet`/`kwik` or a thin Rust JNI bridge reusing `omarchy-connect-core` via `cargo-ndk` built in GitHub Actions!).
   - **Recommended:** Compiling `omarchy-connect-core` as a tiny `.so` via `cargo-ndk` in GitHub Actions gives identical QUIC, TLS pinning, SAS pairing, and framing logic on Android with zero protocol drift.
3. Add a Foreground Service holding the persistent QUIC connection and a lightweight Compose UI for pairing confirmation and battery/clipboard controls.
4. Keep permissions minimal:
   - `INTERNET`, `ACCESS_NETWORK_STATE`, `CHANGE_WIFI_MULTICAST_STATE`
   - `BIND_NOTIFICATION_LISTENER_SERVICE` (explicitly enabled by user in Android Settings)
   - `RECEIVE_SMS` / `SEND_SMS` (optional, only if SMS forwarding/replies are enabled)
   - `POST_NOTIFICATIONS` (Android 13+)
