use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, RwLock as StdRwLock};
use std::time::Instant;

use omarchy_connect_core::ipc::{
    ClipboardEntry, DaemonSnapshot, NotificationView, PeerView, PendingPairView, TransferView,
};
use omarchy_connect_core::{
    now_unix_ms, AppConfig, DeviceIdentity, DeviceInfo, PeerRecord, TrustStore, TrustedPeer,
};
use quinn::Connection;
use tokio::sync::RwLock;

const MAX_NOTIFICATIONS: usize = 100;
const MAX_CLIPBOARD_HISTORY: usize = 50;
const MAX_TRANSFERS: usize = 50;

#[derive(Debug, Clone)]
pub struct PendingPairing {
    pub view: PendingPairView,
    pub conn: Option<Connection>,
}

#[derive(Debug, Clone, Default)]
pub struct BatteryState {
    pub percent: u8,
    pub charging: bool,
}

pub struct InnerState {
    pub config: AppConfig,
    pub trust_store: TrustStore,
    pub discovered: HashMap<String, PeerRecord>,
    pub connections: HashMap<String, Connection>,
    pub pending_pairings: HashMap<String, PendingPairing>,
    pub batteries: HashMap<String, BatteryState>,
    pub notifications: VecDeque<NotificationView>,
    pub clipboard_history: VecDeque<ClipboardEntry>,
    pub transfers: VecDeque<TransferView>,
    pub last_clipboard_hash: String,
}

#[derive(Clone)]
pub struct DaemonState {
    pub identity: Arc<DeviceIdentity>,
    /// Mirror of trusted certificate SHA-256 fingerprints for synchronous TLS verifier lookups.
    pub trusted_fps: Arc<StdRwLock<HashSet<String>>>,
    pub started_at: Instant,
    pub inner: Arc<RwLock<InnerState>>,
}

impl DaemonState {
    pub fn new(identity: DeviceIdentity, config: AppConfig, trust_store: TrustStore) -> Self {
        let initial_fps: HashSet<String> = trust_store
            .list()
            .into_iter()
            .map(|p| p.fingerprint.to_ascii_lowercase())
            .collect();

        Self {
            identity: Arc::new(identity),
            trusted_fps: Arc::new(StdRwLock::new(initial_fps)),
            started_at: Instant::now(),
            inner: Arc::new(RwLock::new(InnerState {
                config,
                trust_store,
                discovered: HashMap::new(),
                connections: HashMap::new(),
                pending_pairings: HashMap::new(),
                batteries: HashMap::new(),
                notifications: VecDeque::new(),
                clipboard_history: VecDeque::new(),
                transfers: VecDeque::new(),
                last_clipboard_hash: String::new(),
            })),
        }
    }

    pub async fn local_device_info(&self) -> DeviceInfo {
        let inner = self.inner.read().await;
        self.identity.device_info(&inner.config.device_name)
    }

    pub async fn is_trusted_fingerprint(&self, fp: &str) -> bool {
        let inner = self.inner.read().await;
        inner.trust_store.is_fingerprint_trusted(fp)
    }

    pub async fn find_trusted_by_fingerprint(&self, fp: &str) -> Option<TrustedPeer> {
        let inner = self.inner.read().await;
        inner.trust_store.find_by_fingerprint(fp).cloned()
    }

    pub async fn sync_trusted_fps(&self) {
        let fps: HashSet<String> = {
            let inner = self.inner.read().await;
            inner
                .trust_store
                .list()
                .into_iter()
                .map(|p| p.fingerprint.to_ascii_lowercase())
                .collect()
        };
        if let Ok(mut guard) = self.trusted_fps.write() {
            *guard = fps;
        }
    }

    pub async fn record_notification(&self, view: NotificationView) {
        let mut inner = self.inner.write().await;
        inner.notifications.push_front(view);
        while inner.notifications.len() > MAX_NOTIFICATIONS {
            inner.notifications.pop_back();
        }
    }

    pub async fn record_clipboard(
        &self,
        text: String,
        source_name: String,
        outgoing: bool,
        sha: String,
    ) {
        let mut inner = self.inner.write().await;
        inner.last_clipboard_hash = sha.clone();
        let sha256_short = sha.chars().take(12).collect();
        inner.clipboard_history.push_front(ClipboardEntry {
            text,
            source_name,
            outgoing,
            timestamp_ms: now_unix_ms(),
            sha256_short,
        });
        while inner.clipboard_history.len() > MAX_CLIPBOARD_HISTORY {
            inner.clipboard_history.pop_back();
        }
    }

    pub async fn upsert_transfer(&self, view: TransferView) {
        let mut inner = self.inner.write().await;
        if let Some(existing) = inner
            .transfers
            .iter_mut()
            .find(|t| t.transfer_id == view.transfer_id)
        {
            *existing = view;
            return;
        }
        inner.transfers.push_front(view);
        while inner.transfers.len() > MAX_TRANSFERS {
            inner.transfers.pop_back();
        }
    }

    pub async fn update_transfer_progress(&self, transfer_id: &str, bytes: u64, total: u64) {
        let mut inner = self.inner.write().await;
        if let Some(existing) = inner
            .transfers
            .iter_mut()
            .find(|t| t.transfer_id == transfer_id)
        {
            existing.transferred_bytes = bytes;
            existing.total_bytes = total;
        }
    }

    pub async fn snapshot(&self) -> DaemonSnapshot {
        let inner = self.inner.read().await;
        let trusted_peers = inner.trust_store.list();
        let connected_device_ids: Vec<String> = {
            let mut ids: Vec<String> = inner.connections.keys().cloned().collect();
            ids.sort();
            ids
        };

        let mut discovered_peers: Vec<PeerView> = inner
            .discovered
            .values()
            .map(|p| {
                let trusted = inner.trust_store.get(&p.device_id).is_some()
                    || (!p.fingerprint.is_empty()
                        && inner.trust_store.is_fingerprint_trusted(&p.fingerprint));
                let connected = inner.connections.contains_key(&p.device_id);
                let battery = inner.batteries.get(&p.device_id);
                let addr = p
                    .preferred_addr()
                    .map(|ip| ip.to_string())
                    .unwrap_or_default();
                PeerView {
                    device_id: p.device_id.clone(),
                    display_name: p.display_name.clone(),
                    platform: p.platform,
                    addr,
                    port: p.port,
                    fingerprint: p.fingerprint.clone(),
                    trusted,
                    connected,
                    battery_percent: battery.map(|b| b.percent),
                    battery_charging: battery.map(|b| b.charging),
                    last_seen_ms: p.last_seen_ms,
                }
            })
            .collect();
        discovered_peers.sort_by(|a, b| a.display_name.cmp(&b.display_name));

        let mut pending_pairings: Vec<PendingPairView> = inner
            .pending_pairings
            .values()
            .map(|p| p.view.clone())
            .collect();
        pending_pairings.sort_by_key(|p| p.created_ms);

        DaemonSnapshot {
            device_id: self.identity.device_id.clone(),
            device_name: inner.config.device_name.clone(),
            fingerprint: self.identity.fingerprint.clone(),
            listen_port: inner.config.listen_port,
            uptime_secs: self.started_at.elapsed().as_secs(),
            config: inner.config.clone(),
            discovered_peers,
            trusted_peers,
            connected_device_ids,
            pending_pairings,
            notifications: inner.notifications.iter().cloned().collect(),
            clipboard_history: inner.clipboard_history.iter().cloned().collect(),
            transfers: inner.transfers.iter().cloned().collect(),
        }
    }
}
