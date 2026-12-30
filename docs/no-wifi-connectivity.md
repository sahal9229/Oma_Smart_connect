# Connecting Without Common Wi-Fi

`smartconnectd` automatically discovers and prioritizes reachable IPv4 links in this order:

1. **USB cable (`0`)** — `cdc_ncm` / `rndis_host` / `cdc_ether` (fastest; zero Wi-Fi/BT required)
2. **Wi-Fi / Ethernet / Hotspot (`1`)** — shared router, phone hotspot (`svc 13`), or laptop hotspot (`scripts/pc-hotspot.sh`)
3. **Mesh VPN / Overlay (`2`)** — `tailscale*` (including `100.64.0.0/10`), `wg*`, `zt*`, `tun*`, `tap*`, `nebula*` (works over **any internet connection**, e.g. phone on 4G/5G + laptop on home Wi-Fi)
4. **Bluetooth PAN (`3`)** — `bnep*` Bluetooth tethering (low-bandwidth fallback great for clipboard, notifications, SMS, Cross Control, and lock)

Loopback, Docker/container bridges, and VM bridges (`lo`, `docker*`, `br-*`, `veth*`, `virbr*`, `podman*`, etc.) remain excluded.

## Connecting Over Any Internet Connection (Recommended: Tailscale)

The stock Motorola Smart Connect Android app connects directly to IP addresses listed in invites, so devices on separate cellular/home NATs need a mesh VPN such as **Tailscale** (free, encrypted WireGuard, no port-forwarding):

1. Install and sign in to Tailscale on both **Omarchy** and **Android**.
2. Allow Smart Connect over `tailscale0` in `ufw` (if active):
   ```bash
   sudo ufw allow in on tailscale0 to any port 52020 proto tcp
   sudo ufw allow in on tailscale0 to any port 2049 proto tcp
   ```
3. Optional — create `~/.config/smartconnect-linux/network.json` so `smartconnectd` proactively reaches your phone even without mDNS multicast:
   ```json
   {
     "allow_vpn_interfaces": true,
     "allow_bluetooth_pan": true,
     "extra_advertise_ips": [],
     "direct_peer_endpoints": ["100.xx.yy.zz:52020"]
   }
   ```
   (Or pass `--peer 100.xx.yy.zz:52020` to `smartconnectd`.)

Once the control WebSocket connects over your VPN IP (`100.x.y.z`), `smartconnect-mirror`, `smartconnect-display`, `smartconnect-webcam`, and `smartconnect-files` automatically pin WebRTC/ICE traffic to that exact `pcAddress`.

## Offline Same-Room Alternatives

- **USB cable:** plug in phone and enable Smart Connect USB / USB tethering.
- **Phone Hotspot:** tap the **Hotspot** tile on the phone (PC joins via `nmcli`).
- **Laptop Hotspot:** run `./scripts/pc-hotspot.sh start`, join the Wi-Fi from your phone, then run `smartconnectd connect`.
- **Bluetooth PAN (tethering):** enable **Bluetooth tethering** on Android and connect from BlueZ/NetworkManager (`bnep0`); `smartconnectd` automatically picks it up as the lowest-priority fallback.

## CLI Opt-Out Flags

- `--no-vpn` — exclude mesh VPN/overlay interfaces
- `--no-bt-pan` — exclude Bluetooth PAN (`bnep*`) interfaces
- `--extra-ip <IP>` — append an extra advertised IP (repeatable)
- `--peer <IP:PORT>` — dial/probe a phone endpoint directly without mDNS (repeatable)
