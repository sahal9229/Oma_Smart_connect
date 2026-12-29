use std::collections::HashMap;
use std::net::IpAddr;

use mdns_sd::{Receiver, ServiceDaemon, ServiceEvent, ServiceInfo};
use serde::{Deserialize, Serialize};
use tracing::{debug, info};

use crate::identity::DeviceIdentity;
use crate::protocol::{now_unix_ms, DevicePlatform};
use crate::{ConnectError, Result, PROTOCOL_VERSION, SERVICE_TYPE};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PeerRecord {
    pub instance_fullname: String,
    pub device_id: String,
    pub display_name: String,
    pub platform: DevicePlatform,
    pub protocol_version: u8,
    pub fingerprint: String,
    pub addresses: Vec<IpAddr>,
    pub port: u16,
    pub last_seen_ms: u64,
}

impl PeerRecord {
    /// Prefer IPv4 LAN addresses over IPv6 link-local addresses when dialing peers.
    pub fn preferred_addr(&self) -> Option<IpAddr> {
        self.addresses
            .iter()
            .copied()
            .find(|ip| ip.is_ipv4() && !ip.is_loopback())
            .or_else(|| self.addresses.iter().copied().find(|ip| ip.is_ipv4()))
            .or_else(|| self.addresses.first().copied())
    }
}

#[derive(Debug, Clone)]
pub enum DiscoveryEvent {
    Resolved(PeerRecord),
    Removed(String),
}

pub struct DiscoveryHandle {
    daemon: ServiceDaemon,
    announced_fullname: Option<String>,
}

impl DiscoveryHandle {
    pub fn new() -> Result<Self> {
        let daemon = ServiceDaemon::new().map_err(|e| ConnectError::Mdns(e.to_string()))?;
        Ok(Self {
            daemon,
            announced_fullname: None,
        })
    }

    /// Advertise this Omarchy host on the LAN via mDNS-SD.
    pub fn announce(
        &mut self,
        identity: &DeviceIdentity,
        device_name: &str,
        port: u16,
    ) -> Result<String> {
        let instance_label = sanitize_mdns_label(device_name);
        let short_id = identity
            .device_id
            .chars()
            .rev()
            .take(6)
            .collect::<String>()
            .chars()
            .rev()
            .collect::<String>();
        let instance_name = format!("{instance_label}-{short_id}");
        let host_name = format!("{instance_label}.local.");

        let mut properties = HashMap::new();
        properties.insert("id".to_string(), identity.device_id.clone());
        properties.insert("name".to_string(), device_name.to_string());
        properties.insert("ver".to_string(), PROTOCOL_VERSION.to_string());
        properties.insert("fp".to_string(), identity.fingerprint.clone());
        properties.insert("platform".to_string(), "linux".to_string());

        let service_info = ServiceInfo::new(
            SERVICE_TYPE,
            &instance_name,
            &host_name,
            "",
            port,
            properties,
        )
        .map_err(|e| ConnectError::Mdns(e.to_string()))?
        .enable_addr_auto();

        let fullname = service_info.get_fullname().to_string();
        self.daemon
            .register(service_info)
            .map_err(|e| ConnectError::Mdns(e.to_string()))?;

        info!(%fullname, port, "Announced Omarchy Connect via mDNS");
        self.announced_fullname = Some(fullname.clone());
        Ok(fullname)
    }

    /// Start browsing for Omarchy Connect peers on the LAN.
    pub fn browse(&self) -> Result<Receiver<ServiceEvent>> {
        self.daemon
            .browse(SERVICE_TYPE)
            .map_err(|e| ConnectError::Mdns(e.to_string()))
    }

    /// Convert a raw `mdns_sd::ServiceEvent` into a domain event, skipping our own record.
    pub fn parse_event(event: ServiceEvent, self_device_id: &str) -> Option<DiscoveryEvent> {
        match event {
            ServiceEvent::ServiceResolved(info) => {
                let device_id = info.get_property_val_str("id")?.to_string();
                if device_id == self_device_id {
                    debug!("Ignoring self mDNS announcement");
                    return None;
                }
                let display_name = info
                    .get_property_val_str("name")
                    .map(ToString::to_string)
                    .unwrap_or_else(|| info.get_hostname().trim_end_matches(".local.").to_string());
                let protocol_version = info
                    .get_property_val_str("ver")
                    .and_then(|v| v.parse::<u8>().ok())
                    .unwrap_or(PROTOCOL_VERSION);
                let fingerprint = info
                    .get_property_val_str("fp")
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                let platform = info
                    .get_property_val_str("platform")
                    .map(DevicePlatform::from_txt)
                    .unwrap_or(DevicePlatform::Unknown);
                let mut addresses: Vec<IpAddr> = info.get_addresses().iter().copied().collect();
                addresses.sort_by_key(|ip| (!ip.is_ipv4(), ip.is_loopback()));

                Some(DiscoveryEvent::Resolved(PeerRecord {
                    instance_fullname: info.get_fullname().to_string(),
                    device_id,
                    display_name,
                    platform,
                    protocol_version,
                    fingerprint,
                    addresses,
                    port: info.get_port(),
                    last_seen_ms: now_unix_ms(),
                }))
            }
            ServiceEvent::ServiceRemoved(_ty, fullname) => Some(DiscoveryEvent::Removed(fullname)),
            _ => None,
        }
    }

    pub fn shutdown(self) {
        if let Some(fullname) = self.announced_fullname {
            let _ = self.daemon.unregister(&fullname);
        }
        let _ = self.daemon.shutdown();
    }
}

pub fn sanitize_mdns_label(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if (ch == '-' || ch == '_' || ch == ' ') && !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "omarchy-host".to_string()
    } else if trimmed.len() > 32 {
        trimmed[..32].trim_end_matches('-').to_string()
    } else {
        trimmed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_label_handles_spaces_and_symbols() {
        assert_eq!(
            sanitize_mdns_label("Sahal's Latitude 7400!"),
            "sahals-latitude-7400"
        );
        assert_eq!(sanitize_mdns_label("___"), "omarchy-host");
    }

    #[test]
    fn preferred_addr_prefers_lan_ipv4() {
        let peer = PeerRecord {
            instance_fullname: "p._omarchy-connect._udp.local.".into(),
            device_id: "p".into(),
            display_name: "Phone".into(),
            platform: DevicePlatform::Android,
            protocol_version: 1,
            fingerprint: String::new(),
            addresses: vec![
                "fe80::1".parse().unwrap(),
                "127.0.0.1".parse().unwrap(),
                "192.168.1.42".parse().unwrap(),
            ],
            port: 53318,
            last_seen_ms: 0,
        };
        assert_eq!(peer.preferred_addr(), Some("192.168.1.42".parse().unwrap()));
    }
}
