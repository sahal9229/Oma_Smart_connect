//! OS-agnostic network configuration and interface priority rules so paired devices can connect
//! across USB, Wi-Fi/hotspot, mesh VPN overlays (Tailscale, WireGuard, ZeroTier, Nebula),
//! direct peer endpoints (no mDNS required), and Bluetooth PAN (`bnep*`) as a low-bandwidth fallback.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Persistent optional config stored at `$XDG_CONFIG_HOME/smartconnect-linux/network.json`
/// (or `~/.config/smartconnect-linux/network.json`). Missing file falls back to defaults.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkConfig {
    /// Include mesh VPN / overlay interfaces (`tailscale*`, `wg*`, `zt*`, `tun*`, `tap*`, `nebula*`),
    /// including RFC 6598 CGNAT (`100.64.0.0/10`) on VPN interfaces, so devices connect over any
    /// internet link without sharing a Wi-Fi router.
    pub allow_vpn_interfaces: bool,
    /// Include Bluetooth PAN tethering interfaces (`bnep*`) as the lowest-priority fallback for
    /// control/notifications/clipboard/SMS when neither USB, Wi-Fi, nor a mesh VPN is available.
    pub allow_bluetooth_pan: bool,
    /// Extra local/forwarded/relay IPv4 addresses appended to invite `wifi` policies.
    pub extra_advertise_ips: Vec<IpAddr>,
    /// Static remote phone `/readyfor/mdns` endpoints (e.g. `100.64.0.42:52020`) dialed and probed
    /// directly without relying on mDNS multicast (which does not cross L3 VPNs or separate networks).
    pub direct_peer_endpoints: Vec<SocketAddr>,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            allow_vpn_interfaces: true,
            allow_bluetooth_pan: true,
            extra_advertise_ips: Vec::new(),
            direct_peer_endpoints: Vec::new(),
        }
    }
}

impl NetworkConfig {
    pub fn default_path() -> PathBuf {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("smartconnect-linux").join("network.json")
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn load_default() -> Self {
        Self::load(&Self::default_path())
    }

    /// Merge CLI overrides into the loaded config without mutating disk state.
    pub fn with_cli_overrides(
        mut self,
        no_vpn: bool,
        no_bt_pan: bool,
        extra_ips: &[IpAddr],
        direct_peers: &[SocketAddr],
    ) -> Self {
        if no_vpn {
            self.allow_vpn_interfaces = false;
        }
        if no_bt_pan {
            self.allow_bluetooth_pan = false;
        }
        for &ip in extra_ips {
            if !self.extra_advertise_ips.contains(&ip) {
                self.extra_advertise_ips.push(ip);
            }
        }
        for &ep in direct_peers {
            if !self.direct_peer_endpoints.contains(&ep) {
                self.direct_peer_endpoints.push(ep);
            }
        }
        self
    }
}

/// Loopback, container bridges, and VM interfaces that phones can never usefully reach.
pub fn is_container_or_loopback_iface(name: &str) -> bool {
    const ALWAYS_SKIP: &[&str] = &[
        "lo", "docker", "br-", "veth", "virbr", "vnet", "vmnet", "vboxnet", "podman", "cni", "flannel", "cali",
        "lxc", "lxd", "incus",
    ];
    ALWAYS_SKIP.iter().any(|p| name.starts_with(p))
}

/// Mesh VPN and overlay tunnel interfaces (Tailscale, WireGuard, ZeroTier, Nebula, etc.).
pub fn is_vpn_iface(name: &str) -> bool {
    const VPN_PREFIXES: &[&str] = &["tailscale", "wg", "zt", "tun", "tap", "nebula", "nordlynx", "proton", "mullvad"];
    VPN_PREFIXES.iter().any(|p| name.starts_with(p))
}

/// Bluetooth PAN (Personal Area Network / Bluetooth tethering) interface prefix.
pub fn is_bluetooth_pan_iface(name: &str) -> bool {
    name.starts_with("bnep")
}

/// RFC 6598 Shared Address Space (`100.64.0.0/10`), used by Tailscale and mesh overlays.
pub fn is_cgnat_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 100 && (o[1] & 0b1100_0000) == 64
}

/// Lower number = preferred transport order:
/// `0` USB → `1` Wi-Fi / Ethernet / Hotspot → `2` Mesh VPN / overlay → `3` Bluetooth PAN.
pub fn iface_priority(name: &str, is_usb: bool) -> u8 {
    if is_usb {
        0
    } else if is_bluetooth_pan_iface(name) {
        3
    } else if is_vpn_iface(name) {
        2
    } else {
        1
    }
}

/// Whether `(iface, ip)` should be included in Smart Connect invite policies under `cfg`.
/// Note: `100.64.0.0/10` is accepted only on VPN interfaces so ISP CGNAT Wi-Fi/cellular links
/// are never mistakenly advertised as reachable LAN addresses.
pub fn is_candidate_ipv4(name: &str, ip: Ipv4Addr, cfg: &NetworkConfig) -> bool {
    if is_container_or_loopback_iface(name) {
        return false;
    }
    if is_bluetooth_pan_iface(name) {
        return cfg.allow_bluetooth_pan && ip.is_private();
    }
    if is_vpn_iface(name) {
        return cfg.allow_vpn_interfaces && (ip.is_private() || is_cgnat_ipv4(ip));
    }
    ip.is_private()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_cgnat_tailscale_range_only() {
        assert!(is_cgnat_ipv4(Ipv4Addr::new(100, 64, 0, 1)));
        assert!(is_cgnat_ipv4(Ipv4Addr::new(100, 127, 255, 254)));
        assert!(!is_cgnat_ipv4(Ipv4Addr::new(100, 63, 255, 255)));
        assert!(!is_cgnat_ipv4(Ipv4Addr::new(100, 128, 0, 1)));
        assert!(!is_cgnat_ipv4(Ipv4Addr::new(192, 168, 1, 1)));
    }

    #[test]
    fn filters_interfaces_and_respects_flags() {
        let on = NetworkConfig::default();
        assert!(!is_candidate_ipv4("docker0", Ipv4Addr::new(172, 17, 0, 1), &on));
        assert!(!is_candidate_ipv4("lo", Ipv4Addr::new(127, 0, 0, 1), &on));
        assert!(is_candidate_ipv4("wlan0", Ipv4Addr::new(192, 168, 1, 10), &on));
        assert!(!is_candidate_ipv4("wlan0", Ipv4Addr::new(100, 64, 0, 5), &on));
        assert!(is_candidate_ipv4("tailscale0", Ipv4Addr::new(100, 88, 12, 34), &on));
        assert!(is_candidate_ipv4("wg0", Ipv4Addr::new(10, 8, 0, 2), &on));
        assert!(is_candidate_ipv4("bnep0", Ipv4Addr::new(192, 168, 44, 2), &on));

        let off = NetworkConfig { allow_vpn_interfaces: false, allow_bluetooth_pan: false, ..Default::default() };
        assert!(!is_candidate_ipv4("tailscale0", Ipv4Addr::new(100, 88, 12, 34), &off));
        assert!(!is_candidate_ipv4("wg0", Ipv4Addr::new(10, 8, 0, 2), &off));
        assert!(!is_candidate_ipv4("bnep0", Ipv4Addr::new(192, 168, 44, 2), &off));
        assert!(is_candidate_ipv4("wlan0", Ipv4Addr::new(192, 168, 1, 10), &off));
    }

    #[test]
    fn priority_orders_usb_wifi_vpn_then_bt_pan() {
        assert_eq!(iface_priority("enp4s0f3u2", true), 0);
        assert_eq!(iface_priority("wlan0", false), 1);
        assert_eq!(iface_priority("tailscale0", false), 2);
        assert_eq!(iface_priority("wg0", false), 2);
        assert_eq!(iface_priority("bnep0", false), 3);
    }

    #[test]
    fn cli_overrides_merge_without_duplicates() {
        let ip: IpAddr = "100.77.1.2".parse().unwrap();
        let peer: SocketAddr = "100.77.1.9:52020".parse().unwrap();
        let cfg = NetworkConfig {
            extra_advertise_ips: vec![ip],
            direct_peer_endpoints: vec![peer],
            ..Default::default()
        }
        .with_cli_overrides(true, true, &[ip], &[peer]);
        assert!(!cfg.allow_vpn_interfaces);
        assert!(!cfg.allow_bluetooth_pan);
        assert_eq!(cfg.extra_advertise_ips.len(), 1);
        assert_eq!(cfg.direct_peer_endpoints.len(), 1);
    }
}
