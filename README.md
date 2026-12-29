# Omarchy Connect

A native, lightweight, dark-mode **Smart Connect** alternative written in **Rust** specifically for **Omarchy (Arch Linux + Hyprland + Wayland)**, paired with a minimal Android companion integration skeleton.

> **Lightweight-laptop build philosophy:** No heavy local compilation required. GitHub Actions compiles, tests, and packages release binaries for `x86_64-unknown-linux-gnu` automatically on every push and `v*` tag.

---

## Architecture

```text
┌───────────────────────────┐        QUIC / mTLS 1.3 (UDP 53318)       ┌──────────────────────────┐
│   Omarchy Linux Host      │◄────────────────────────────────────────►│    Android Companion     │
│                           │        mDNS: _omarchy-connect._udp.      │   (Kotlin skeleton /     │
│  omarchy-connect (UI)     │                                          │    future cargo-ndk)     │
│  eframe + egui (Wayland)  │        USB / Wi-Fi ADB (optional)        │                          │
│         ▲                 │◄────────────────────────────────────────►│  NotificationListener    │
│         │ Unix socket     │        scrcpy + v4l2loopback             │  SmsReceiver             │
│         ▼ (0600)          │                                          │  ShareActivity           │
│  omarchy-connectd         │                                          └──────────────────────────┘
│  • mDNS-SD announce/browse│
│  • TOFU + 6-digit SAS     │   Local integrations:
│  • wl-copy / wl-paste     │   • D-Bus: org.omarchy.Connect1
│  • File transfer (SHA-256)│   • Notifications: notify-rust / notify-send
│  • Session lock           │   • Lock: loginctl lock-session / hyprlock
└───────────────────────────┘   • Media: playerctl / wpctl
```

### Workspace Layout

```text
omarchy-connect/
├── Cargo.toml                     # Workspace manifest (release tuned: thin LTO, strip, opt-level = "s")
├── .github/workflows/build.yml    # CI: fmt, check, clippy, test, release build, artifact & tag release
├── crates/
│   ├── core/                      # Wire protocol, framing, ECDSA P-256 identity, SAS pairing, mDNS, QUIC/mTLS, IPC
│   ├── daemon/                    # omarchy-connectd: systemd --user daemon, CLI, Wayland clipboard, D-Bus, lock
│   ├── media/                     # scrcpy wrapper, v4l2loopback webcam helper, streaming SHA-256 file transfer
│   └── ui/                        # omarchy-connect: dark-mode Wayland UI (eframe/glow) with live Omarchy colors.toml
├── android/
│   ├── PROTOCOL.md                # Exact wire specification matching crates/core
│   ├── README.md                  # Companion setup & cargo-ndk roadmap
│   └── app/src/main/              # AndroidManifest.xml + Kotlin skeleton (NsdManager, SAS, Notif/SMS/Share)
├── packaging/
│   ├── omarchy-connect.service    # Hardened systemd --user unit
│   ├── omarchy-connect.desktop    # Hyprland/Wayland app launcher entry
│   └── install.sh                 # Installs prebuilt release bundle into ~/.local/
└── README.md
```

---

## Building via GitHub Actions (Recommended)

Do **not** run full release builds locally on low-RAM laptops.

1. Push this repository to GitHub (`https://github.com/sahal9229/Oma_Smart_connect`).
2. GitHub Actions (`.github/workflows/build.yml`) automatically runs:
   - `cargo fmt --all -- --check` (advisory)
   - `cargo check --workspace --all-targets --target x86_64-unknown-linux-gnu`
   - `cargo clippy --workspace --all-targets` (advisory)
   - `cargo test --workspace`
   - `cargo build --release --workspace --target x86_64-unknown-linux-gnu`
   - Packages `omarchy-connect-x86_64-unknown-linux-gnu.tar.gz` + `SHA256SUMS` as a workflow artifact.
3. Pushing a tag like `git tag v0.1.0 && git push origin v0.1.0` also creates a **GitHub Release** with the tarball attached.

---

## Installation on Omarchy

1. Download `omarchy-connect-x86_64-unknown-linux-gnu.tar.gz` and `SHA256SUMS` from GitHub Actions Artifacts or Releases.
2. Verify checksum and install:

```bash
sha256sum -c SHA256SUMS
tar -xzf omarchy-connect-x86_64-unknown-linux-gnu.tar.gz
cd omarchy-connect-x86_64-unknown-linux-gnu
./packaging/install.sh
systemctl --user enable --now omarchy-connect.service
```

3. Optional runtime packages on Omarchy (for mirroring & phone-as-webcam):

```bash
# Required for screen mirroring & Android camera webcam bridge
sudo pacman -S scrcpy android-tools

# Optional: virtual webcam kernel module
sudo pacman -S v4l2loopback-dkms
sudo modprobe v4l2loopback devices=1 video_nr=10 card_label="OmarchyPhoneCam" exclusive_caps=1

# Optional: media play/pause/next/prev control from phone
sudo pacman -S playerctl
```

4. Firewall note: open **UDP 53318** (QUIC) and **UDP 5353** (mDNS) on your trusted home LAN profile if you run `ufw`:

```bash
sudo ufw allow from 192.168.0.0/16 to any port 53318 proto udp comment "Omarchy Connect QUIC"
sudo ufw allow from 192.168.0.0/16 to any port 5353 proto udp comment "Omarchy Connect mDNS"
```

---

## Hyprland Integration Examples

Add to your Hyprland config (`~/.config/hypr/bindings.conf` or `hyprland.conf`):

```ini
# Launch Omarchy Connect UI
bind = SUPER SHIFT, C, exec, omarchy-connect

# Lock desktop immediately via Omarchy Connect daemon
bind = SUPER ALT, L, exec, omarchy-connectd lock

# Floating, nicely sized rule for Omarchy Connect & scrcpy mirror window
windowrulev2 = float, class:^(omarchy-connect)$
windowrulev2 = size 1020 680, class:^(omarchy-connect)$
windowrulev2 = center, class:^(omarchy-connect)$
windowrulev2 = float, title:^(Omarchy Connect — Phone Screen)$
```

---

## CLI Usage

```bash
omarchy-connectd status
omarchy-connectd list
omarchy-connectd pair 192.168.1.42 --port 53318
omarchy-connectd confirm <device_id>
omarchy-connectd send-file <device_id> ~/Downloads/photo.jpg
omarchy-connectd send-clipboard "hello from omarchy"
omarchy-connectd notify <device_id> "Build finished" "GitHub Actions green"
omarchy-connectd lock                         # lock local session
omarchy-connectd lock --device-id <device_id> # lock paired phone
omarchy-connectd ping <device_id>
omarchy-connectd unpair <device_id>
```

---

## Security Model

- **Mutual TLS 1.3 over QUIC**: both devices generate self-signed ECDSA P-256 certificates stored with `0700` dir / `0600` key permissions in `~/.local/share/omarchy-connect/identity/`.
- **TOFU + 6-digit SAS pairing**: pairing computes a symmetric SHA-256-derived 6-digit verification code from both leaf cert fingerprints. Only the *actual TLS certificate fingerprint* is pinned in `trusted_peers.json`.
- **Default-deny pre-pairing**: before a device is paired, `omarchy-connectd` rejects every non-pairing packet (`clipboard_update`, `notification`, `sms_incoming`, `file_offer`, `lock_command`, `share`, `media_control`).
- **Safe file transfers**: incoming filenames are stripped of traversal paths, hidden leading dots, and control characters; written to a temporary `.part` file while hashing SHA-256 incrementally; renamed atomically only when byte count and digest match.
- **Clipboard privacy**: `wl-paste --list-types` is checked to skip entries flagged with `x-kde-passwordManagerHint` (KeePassXC/Bitwarden).
- **Local IPC hardening**: the Unix domain socket at `$XDG_RUNTIME_DIR/omarchy-connect.sock` is `chmod 0600`.

---

## Roadmap

- [x] Modular Rust workspace (`core`, `daemon`, `media`, `ui`)
- [x] mDNS-SD discovery + QUIC/mTLS 1.3 transport + TOFU 6-digit SAS pairing
- [x] Wayland clipboard sync (`wl-paste` / `wl-copy`) with loop & password-manager suppression
- [x] Streaming SHA-256 file transfers over dedicated bidirectional QUIC streams
- [x] D-Bus interface (`org.omarchy.Connect1`), desktop notifications, `loginctl`/`hyprlock` lock
- [x] `scrcpy` Wayland mirroring launcher & `v4l2loopback` virtual webcam helper
- [x] Dark-mode `eframe`/`egui` UI following `~/.config/omarchy/current/theme/colors.toml`
- [x] GitHub Actions CI + release tarball packaging
- [x] Android protocol spec & minimal Kotlin skeleton
- [ ] Full Android Gradle app reusing `omarchy-connect-core` via `cargo-ndk` JNI bridge
- [ ] Omarchy bar widget plugin (Quickshell) showing connected phone & battery level
- [ ] Drag-and-drop file sending and XDG portal file picker inside `omarchy-connect` UI
- [ ] Audio sink/source switching and MPRIS bidirectional media status
