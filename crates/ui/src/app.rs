use std::process::Command;

use eframe::egui::{self, Color32, RichText, Stroke, StrokeKind};
use omarchy_connect_core::ipc::{DaemonRequest, DaemonSnapshot};
use omarchy_connect_core::{format_fingerprint_short, AppConfig, DEFAULT_PORT};
use omarchy_connect_media::scrcpy::spawn_scrcpy_sync;
use omarchy_connect_media::webcam::spawn_scrcpy_webcam_sync;
use omarchy_connect_media::{
    modprobe_command_hint, probe_media_tools, MediaToolStatus, ScrcpyConfig, ScrcpyWebcamConfig,
};

use crate::client::{DaemonClient, UiEvent};
use crate::theme::{apply_theme, card_frame, Palette};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Overview,
    Devices,
    Clipboard,
    Notifications,
    Media,
    Transfers,
    Settings,
}

impl Tab {
    fn all() -> [Tab; 7] {
        [
            Tab::Overview,
            Tab::Devices,
            Tab::Clipboard,
            Tab::Notifications,
            Tab::Media,
            Tab::Transfers,
            Tab::Settings,
        ]
    }

    fn label(self) -> &'static str {
        match self {
            Tab::Overview => "Overview",
            Tab::Devices => "Devices",
            Tab::Clipboard => "Clipboard",
            Tab::Notifications => "Notifications",
            Tab::Media => "Media & Cam",
            Tab::Transfers => "Transfers",
            Tab::Settings => "Settings",
        }
    }
}

pub struct OmarchyConnectApp {
    client: DaemonClient,
    palette: Palette,
    active_tab: Tab,
    snapshot: Option<DaemonSnapshot>,
    daemon_online: bool,
    offline_reason: String,
    toast: Option<(bool, String)>,

    // Devices inputs
    pair_ip: String,
    pair_port: String,

    // Clipboard inputs
    clipboard_draft: String,

    // Notification / SMS reply inputs
    sms_reply_target: Option<(String, String, String)>, // (device_id, thread_id, recipient)
    sms_reply_body: String,

    // Media / scrcpy / webcam state
    media_tools: MediaToolStatus,
    adb_endpoint: String,
    scrcpy_cfg: ScrcpyConfig,
    scrcpy_max_size_text: String,
    scrcpy_fps_text: String,
    webcam_cfg: ScrcpyWebcamConfig,
    webcam_fps_text: String,

    // File transfer inputs
    selected_transfer_device: String,
    transfer_file_path: String,

    // Settings draft
    settings_draft: Option<AppConfig>,
    settings_port_text: String,
    settings_download_text: String,
    settings_scrcpy_size_text: String,
}

impl OmarchyConnectApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let palette = Palette::load_with_omarchy_override(true);
        apply_theme(&cc.egui_ctx, palette);
        let client = DaemonClient::spawn(cc.egui_ctx.clone());
        let media_tools = probe_media_tools();
        let scrcpy_cfg = ScrcpyConfig::default();
        let webcam_cfg = ScrcpyWebcamConfig::default();

        Self {
            client,
            palette,
            active_tab: Tab::Overview,
            snapshot: None,
            daemon_online: false,
            offline_reason: "Connecting to omarchy-connectd…".into(),
            toast: None,
            pair_ip: String::new(),
            pair_port: DEFAULT_PORT.to_string(),
            clipboard_draft: String::new(),
            sms_reply_target: None,
            sms_reply_body: String::new(),
            media_tools,
            adb_endpoint: String::new(),
            scrcpy_max_size_text: scrcpy_cfg.max_size.to_string(),
            scrcpy_fps_text: scrcpy_cfg.max_fps.to_string(),
            scrcpy_cfg,
            webcam_fps_text: webcam_cfg.camera_fps.to_string(),
            webcam_cfg,
            selected_transfer_device: String::new(),
            transfer_file_path: String::new(),
            settings_draft: None,
            settings_port_text: DEFAULT_PORT.to_string(),
            settings_download_text: String::new(),
            settings_scrcpy_size_text: "1600".into(),
        }
    }

    fn drain_events(&mut self, ctx: &egui::Context) {
        while let Some(evt) = self.client.try_recv() {
            match evt {
                UiEvent::Snapshot(snap) => {
                    self.daemon_online = true;
                    if self.settings_draft.is_none() {
                        let cfg = snap.config.clone();
                        self.settings_port_text = cfg.listen_port.to_string();
                        self.settings_download_text =
                            cfg.download_dir.to_string_lossy().to_string();
                        self.settings_scrcpy_size_text = cfg.preferred_scrcpy_max_size.to_string();
                        self.scrcpy_cfg.max_size = cfg.preferred_scrcpy_max_size;
                        self.scrcpy_max_size_text = cfg.preferred_scrcpy_max_size.to_string();
                        self.scrcpy_cfg.video_bit_rate = cfg.preferred_scrcpy_bitrate.clone();
                        self.webcam_cfg.v4l2_sink = cfg.preferred_v4l2_device.clone();
                        self.palette =
                            Palette::load_with_omarchy_override(cfg.follow_omarchy_theme);
                        apply_theme(ctx, self.palette);
                        self.settings_draft = Some(cfg);
                    }
                    if self.selected_transfer_device.is_empty() {
                        if let Some(first) = snap.connected_device_ids.first() {
                            self.selected_transfer_device = first.clone();
                        }
                    }
                    self.snapshot = Some(*snap);
                }
                UiEvent::DaemonOffline(reason) => {
                    self.daemon_online = false;
                    self.offline_reason = reason;
                }
                UiEvent::CommandResult { ok, message } => {
                    self.toast = Some((ok, message));
                }
            }
        }
    }

    fn set_toast(&mut self, ok: bool, message: impl Into<String>) {
        self.toast = Some((ok, message.into()));
    }
}

impl eframe::App for OmarchyConnectApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events(ctx);
        let p = self.palette;

        // Bottom toast/status strip
        egui::TopBottomPanel::bottom("status_bar")
            .exact_height(30.0)
            .frame(
                egui::Frame::new()
                    .fill(p.sidebar)
                    .stroke(Stroke::new(1.0, p.border))
                    .inner_margin(egui::Margin::symmetric(14, 5)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some((ok, msg)) = &self.toast {
                        let color = if *ok { p.success } else { p.danger };
                        ui.label(RichText::new(msg).color(color).size(12.0));
                    } else if self.daemon_online {
                        ui.label(
                            RichText::new("Ready — connected to omarchy-connectd via Unix socket")
                                .color(p.muted)
                                .size(12.0),
                        );
                    } else {
                        ui.label(
                            RichText::new(format!(
                                "Daemon offline — start with: systemctl --user start omarchy-connect  ({})",
                                self.offline_reason
                            ))
                            .color(p.warning)
                            .size(12.0),
                        );
                    }
                });
            });

        // Left sidebar
        egui::SidePanel::left("sidebar")
            .exact_width(198.0)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(p.sidebar)
                    .stroke(Stroke::new(1.0, p.border))
                    .inner_margin(egui::Margin::same(14)),
            )
            .show(ctx, |ui| {
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Omarchy Connect")
                        .size(16.0)
                        .strong()
                        .color(p.text),
                );
                ui.horizontal(|ui| {
                    let dot_color = if self.daemon_online {
                        p.success
                    } else {
                        p.warning
                    };
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                    ui.painter().circle_filled(rect.center(), 4.0, dot_color);
                    let status_text = if self.daemon_online {
                        "Daemon active"
                    } else {
                        "Daemon offline"
                    };
                    ui.label(RichText::new(status_text).size(12.0).color(p.muted));
                });

                ui.add_space(16.0);
                for tab in Tab::all() {
                    let selected = self.active_tab == tab;
                    let fill = if selected {
                        p.accent_soft
                    } else {
                        Color32::TRANSPARENT
                    };
                    let text_color = if selected { p.accent } else { p.text };
                    let btn =
                        egui::Button::new(RichText::new(tab.label()).color(text_color).size(13.5))
                            .fill(fill)
                            .stroke(if selected {
                                Stroke::new(1.0, p.accent)
                            } else {
                                Stroke::NONE
                            })
                            .min_size(egui::vec2(ui.available_width(), 34.0));
                    if ui.add(btn).clicked() {
                        self.active_tab = tab;
                    }
                }

                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    if let Some(snap) = &self.snapshot {
                        ui.label(
                            RichText::new(format_fingerprint_short(&snap.fingerprint))
                                .monospace()
                                .size(10.0)
                                .color(p.muted),
                        );
                        ui.label(RichText::new(&snap.device_name).size(12.0).color(p.text));
                    } else {
                        ui.label(RichText::new("v0.1.0 · Wayland").size(11.0).color(p.muted));
                    }
                });
            });

        // Main panel
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(p.bg)
                    .inner_margin(egui::Margin::same(18)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| match self.active_tab {
                    Tab::Overview => self.view_overview(ui),
                    Tab::Devices => self.view_devices(ui),
                    Tab::Clipboard => self.view_clipboard(ui),
                    Tab::Notifications => self.view_notifications(ui),
                    Tab::Media => self.view_media(ui),
                    Tab::Transfers => self.view_transfers(ui),
                    Tab::Settings => self.view_settings(ui, ctx),
                });
            });
    }
}

impl OmarchyConnectApp {
    fn view_overview(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        ui.label(RichText::new("Overview").size(22.0).strong().color(p.text));
        ui.label(
            RichText::new(
                "Native Smart Connect bridge for Omarchy (Arch Linux · Hyprland · Wayland)",
            )
            .size(12.5)
            .color(p.muted),
        );
        ui.add_space(12.0);

        // Pending pairing banners
        if let Some(snap) = &self.snapshot {
            for pending in &snap.pending_pairings {
                egui::Frame::new()
                    .fill(p.accent_soft)
                    .stroke(Stroke::new(1.2, p.accent))
                    .corner_radius(egui::CornerRadius::same(10))
                    .inner_margin(egui::Margin::same(14))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "Pairing request: {}",
                                        pending.display_name
                                    ))
                                    .strong()
                                    .color(p.text),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "Verify 6-digit code matches your phone:   {}",
                                        pending.sas_code
                                    ))
                                    .monospace()
                                    .size(15.0)
                                    .color(p.accent),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "FP: {}",
                                        format_fingerprint_short(&pending.fingerprint)
                                    ))
                                    .size(11.0)
                                    .color(p.muted),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.button("Decline").clicked() {
                                        self.client.send(DaemonRequest::ConfirmPairing {
                                            device_id: pending.device_id.clone(),
                                            accept: false,
                                        });
                                    }
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Accept").color(p.bg).strong(),
                                            )
                                            .fill(p.success),
                                        )
                                        .clicked()
                                    {
                                        self.client.send(DaemonRequest::ConfirmPairing {
                                            device_id: pending.device_id.clone(),
                                            accept: true,
                                        });
                                    }
                                },
                            );
                        });
                    });
                ui.add_space(10.0);
            }
        }

        // Stat cards
        let (paired, connected, discovered, transfers) = match &self.snapshot {
            Some(s) => (
                s.trusted_peers.len(),
                s.connected_device_ids.len(),
                s.discovered_peers.len(),
                s.transfers.len(),
            ),
            None => (0, 0, 0, 0),
        };

        ui.columns(4, |cols| {
            stat_card(&mut cols[0], p, "Paired", &paired.to_string(), p.accent);
            stat_card(
                &mut cols[1],
                p,
                "Connected",
                &connected.to_string(),
                p.success,
            );
            stat_card(
                &mut cols[2],
                p,
                "Nearby (mDNS)",
                &discovered.to_string(),
                p.warning,
            );
            stat_card(&mut cols[3], p, "Transfers", &transfers.to_string(), p.text);
        });

        ui.add_space(14.0);
        card_frame(p).show(ui, |ui| {
            ui.label(
                RichText::new("Quick Actions")
                    .size(15.0)
                    .strong()
                    .color(p.text),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Mirror Phone (scrcpy)").clicked() {
                    match spawn_scrcpy_sync(&self.scrcpy_cfg) {
                        Ok(_) => self.set_toast(true, "Launched scrcpy mirroring session"),
                        Err(e) => self.set_toast(false, e.to_string()),
                    }
                }
                if ui.button("Start Virtual Webcam").clicked() {
                    match spawn_scrcpy_webcam_sync(&self.webcam_cfg) {
                        Ok(_) => self.set_toast(true, "Started v4l2loopback webcam stream"),
                        Err(e) => self.set_toast(false, e.to_string()),
                    }
                }
                if ui.button("Lock Local Session").clicked() {
                    self.client.send(DaemonRequest::LockLocal);
                }
                if ui.button("Manage Devices").clicked() {
                    self.active_tab = Tab::Devices;
                }
                if ui.button("Send File").clicked() {
                    self.active_tab = Tab::Transfers;
                }
            });
        });

        ui.add_space(14.0);
        card_frame(p).show(ui, |ui| {
            ui.label(RichText::new("Host Identity").size(15.0).strong().color(p.text));
            ui.add_space(4.0);
            if let Some(snap) = &self.snapshot {
                ui.label(format!("Name: {}   ·   Port: UDP {}", snap.device_name, snap.listen_port));
                ui.label(
                    RichText::new(format!("Device ID: {}", snap.device_id))
                        .monospace()
                        .size(11.5)
                        .color(p.muted),
                );
                ui.label(
                    RichText::new(format!("SHA-256:   {}", snap.fingerprint))
                        .monospace()
                        .size(11.0)
                        .color(p.muted),
                );
            } else {
                ui.label(
                    RichText::new("Waiting for omarchy-connectd… Run `omarchy-connectd` or enable the systemd --user unit.")
                        .color(p.muted),
                );
            }
        });
    }

    fn view_devices(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        ui.label(RichText::new("Devices").size(22.0).strong().color(p.text));
        ui.add_space(10.0);

        card_frame(p).show(ui, |ui| {
            ui.label(RichText::new("Pair Manually by IP").strong().color(p.text));
            ui.horizontal(|ui| {
                ui.label("IP / Host:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.pair_ip)
                        .desired_width(180.0)
                        .hint_text("192.168.1.42"),
                );
                ui.label("Port:");
                ui.add(egui::TextEdit::singleline(&mut self.pair_port).desired_width(72.0));
                if ui.button("Send Pair Request").clicked() {
                    let port = self.pair_port.trim().parse::<u16>().unwrap_or(DEFAULT_PORT);
                    let addr = self.pair_ip.trim().to_string();
                    if addr.is_empty() {
                        self.set_toast(false, "Enter a peer IP address first");
                    } else {
                        self.client.send(DaemonRequest::PairPeer {
                            addr,
                            port,
                            expected_fingerprint: None,
                        });
                    }
                }
            });
        });

        ui.add_space(12.0);
        card_frame(p).show(ui, |ui| {
            ui.label(
                RichText::new("Discovered on LAN (mDNS)")
                    .strong()
                    .color(p.text),
            );
            ui.add_space(4.0);
            if let Some(snap) = &self.snapshot {
                if snap.discovered_peers.is_empty() {
                    ui.label(
                        RichText::new(
                            "No peers discovered yet. Keep both devices on the same Wi-Fi network.",
                        )
                        .color(p.muted),
                    );
                } else {
                    for peer in &snap.discovered_peers {
                        egui::Frame::new()
                            .fill(p.card_alt)
                            .corner_radius(egui::CornerRadius::same(8))
                            .inner_margin(egui::Margin::same(10))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(&peer.display_name)
                                                .strong()
                                                .color(p.text),
                                        );
                                        let mut meta = format!("{}:{}", peer.addr, peer.port);
                                        if let Some(bat) = peer.battery_percent {
                                            meta.push_str(&format!("  ·  Battery {bat}%"));
                                        }
                                        ui.label(RichText::new(meta).size(11.5).color(p.muted));
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if peer.trusted {
                                                let label = if peer.connected {
                                                    "Connected"
                                                } else {
                                                    "Paired"
                                                };
                                                let col = if peer.connected {
                                                    p.success
                                                } else {
                                                    p.accent
                                                };
                                                ui.label(RichText::new(label).color(col).strong());
                                            } else if ui.button("Pair").clicked() {
                                                self.client.send(DaemonRequest::PairPeer {
                                                    addr: peer.addr.clone(),
                                                    port: peer.port,
                                                    expected_fingerprint: if peer
                                                        .fingerprint
                                                        .is_empty()
                                                    {
                                                        None
                                                    } else {
                                                        Some(peer.fingerprint.clone())
                                                    },
                                                });
                                            }
                                        },
                                    );
                                });
                            });
                    }
                }
            } else {
                ui.label(RichText::new("Daemon offline").color(p.muted));
            }
        });

        ui.add_space(12.0);
        card_frame(p).show(ui, |ui| {
            ui.label(RichText::new("Paired Devices").strong().color(p.text));
            ui.add_space(4.0);
            if let Some(snap) = &self.snapshot {
                if snap.trusted_peers.is_empty() {
                    ui.label(RichText::new("No paired devices.").color(p.muted));
                } else {
                    for peer in &snap.trusted_peers {
                        let connected = snap.connected_device_ids.contains(&peer.device_id);
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(RichText::new(&peer.name).strong().color(p.text));
                                ui.label(
                                    RichText::new(format!(
                                        "{}  ·  {}",
                                        if connected { "online" } else { "offline" },
                                        format_fingerprint_short(&peer.fingerprint)
                                    ))
                                    .size(11.0)
                                    .color(if connected {
                                        p.success
                                    } else {
                                        p.muted
                                    }),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.button("Unpair").clicked() {
                                        self.client.send(DaemonRequest::UnpairPeer {
                                            device_id: peer.device_id.clone(),
                                        });
                                    }
                                    if connected && ui.button("Lock").clicked() {
                                        self.client.send(DaemonRequest::LockPeer {
                                            device_id: peer.device_id.clone(),
                                        });
                                    }
                                    if connected && ui.button("Ping").clicked() {
                                        self.client.send(DaemonRequest::PingPeer {
                                            device_id: peer.device_id.clone(),
                                        });
                                    }
                                },
                            );
                        });
                        ui.separator();
                    }
                }
            }
        });
    }

    fn view_clipboard(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        ui.label(
            RichText::new("Clipboard Sync")
                .size(22.0)
                .strong()
                .color(p.text),
        );
        ui.label(
            RichText::new("Automatic Wayland clipboard sync uses wl-paste / wl-copy and skips password-manager entries.")
                .size(12.0)
                .color(p.muted),
        );
        ui.add_space(10.0);

        card_frame(p).show(ui, |ui| {
            ui.label(RichText::new("Push Text to Connected Devices").strong());
            ui.add(
                egui::TextEdit::multiline(&mut self.clipboard_draft)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY)
                    .hint_text("Type or paste text to send immediately…"),
            );
            ui.horizontal(|ui| {
                if ui.button("Send to All Paired").clicked() {
                    let text = self.clipboard_draft.clone();
                    if !text.is_empty() {
                        self.client.send(DaemonRequest::SendClipboard {
                            text,
                            device_id: None,
                        });
                        self.clipboard_draft.clear();
                    }
                }
            });
        });

        ui.add_space(12.0);
        card_frame(p).show(ui, |ui| {
            ui.label(RichText::new("Recent History").strong());
            if let Some(snap) = &self.snapshot {
                if snap.clipboard_history.is_empty() {
                    ui.label(RichText::new("No clipboard events yet.").color(p.muted));
                } else {
                    for entry in &snap.clipboard_history {
                        ui.horizontal(|ui| {
                            let dir = if entry.outgoing { "OUT" } else { "IN" };
                            let col = if entry.outgoing { p.accent } else { p.success };
                            ui.label(RichText::new(dir).color(col).monospace().size(11.0));
                            ui.label(RichText::new(&entry.source_name).color(p.muted).size(11.0));
                            ui.label(
                                RichText::new(&entry.sha256_short)
                                    .color(p.muted)
                                    .monospace()
                                    .size(10.0),
                            );
                        });
                        let preview = if entry.text.chars().count() > 240 {
                            let truncated: String = entry.text.chars().take(240).collect();
                            format!("{truncated}…")
                        } else {
                            entry.text.clone()
                        };
                        ui.label(preview);
                        ui.separator();
                    }
                }
            }
        });
    }

    fn view_notifications(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        ui.label(
            RichText::new("Notifications & SMS")
                .size(22.0)
                .strong()
                .color(p.text),
        );
        ui.add_space(10.0);

        if let Some((dev_id, thread_id, recipient)) = self.sms_reply_target.clone() {
            card_frame(p).show(ui, |ui| {
                ui.label(RichText::new(format!("Reply SMS to {recipient}")).strong());
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.sms_reply_body)
                            .desired_width(360.0)
                            .hint_text("Write SMS reply…"),
                    );
                    if ui.button("Send SMS").clicked() && !self.sms_reply_body.trim().is_empty() {
                        self.client.send(DaemonRequest::SendSmsReply {
                            device_id: dev_id,
                            thread_id,
                            recipient,
                            body: self.sms_reply_body.trim().to_string(),
                        });
                        self.sms_reply_body.clear();
                        self.sms_reply_target = None;
                    }
                    if ui.button("Cancel").clicked() {
                        self.sms_reply_target = None;
                    }
                });
            });
            ui.add_space(10.0);
        }

        card_frame(p).show(ui, |ui| {
            if let Some(snap) = &self.snapshot {
                if snap.notifications.is_empty() {
                    ui.label(RichText::new("No mirrored notifications or SMS yet.").color(p.muted));
                } else {
                    for n in &snap.notifications {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(format!("{}  ·  {}", n.app_name, n.device_name))
                                        .size(11.0)
                                        .color(p.accent),
                                );
                                ui.label(RichText::new(&n.title).strong().color(p.text));
                                ui.label(RichText::new(&n.body).color(p.muted));
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if n.dismissible && ui.button("Dismiss").clicked() {
                                        self.client.send(DaemonRequest::DismissNotification {
                                            device_id: n.device_id.clone(),
                                            notification_id: n.id.clone(),
                                        });
                                    }
                                    if n.is_sms {
                                        if let (Some(tid), Some(sender)) =
                                            (&n.sms_thread_id, &n.sms_sender)
                                        {
                                            if ui.button("Reply").clicked() {
                                                self.sms_reply_target = Some((
                                                    n.device_id.clone(),
                                                    tid.clone(),
                                                    sender.clone(),
                                                ));
                                            }
                                        }
                                    }
                                },
                            );
                        });
                        ui.separator();
                    }
                }
            }
        });
    }

    fn view_media(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Media, Mirroring & Webcam")
                    .size(22.0)
                    .strong()
                    .color(p.text),
            );
            if ui.button("Re-scan Tools").clicked() {
                self.media_tools = probe_media_tools();
            }
        });
        ui.add_space(10.0);

        card_frame(p).show(ui, |ui| {
            ui.label(RichText::new("Host Tool Readiness").strong());
            ui.horizontal_wrapped(|ui| {
                tool_badge(ui, p, "scrcpy", self.media_tools.scrcpy);
                tool_badge(ui, p, "adb", self.media_tools.adb);
                tool_badge(ui, p, "ffmpeg", self.media_tools.ffmpeg);
                tool_badge(ui, p, "v4l2-ctl", self.media_tools.v4l2_ctl);
                tool_badge(ui, p, "wl-copy", self.media_tools.wl_copy);
                tool_badge(ui, p, "wl-paste", self.media_tools.wl_paste);
                tool_badge(ui, p, "v4l2loopback", self.media_tools.v4l2loopback_loaded);
            });
            if !self.media_tools.scrcpy || !self.media_tools.adb {
                ui.label(
                    RichText::new("Install on Omarchy: sudo pacman -S scrcpy android-tools")
                        .monospace()
                        .size(11.5)
                        .color(p.warning),
                );
            }
            if !self.media_tools.video_devices.is_empty() {
                ui.label(
                    RichText::new(format!(
                        "Detected V4L2 nodes: {}",
                        self.media_tools.video_devices.join(", ")
                    ))
                    .size(11.5)
                    .color(p.muted),
                );
            }
        });

        ui.add_space(12.0);
        card_frame(p).show(ui, |ui| {
            ui.label(RichText::new("Wireless ADB Bridge").strong());
            ui.horizontal(|ui| {
                ui.label("Phone IP:Port:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.adb_endpoint)
                        .desired_width(180.0)
                        .hint_text("192.168.1.42:5555"),
                );
                if ui.button("adb connect").clicked() {
                    let target = self.adb_endpoint.trim().to_string();
                    match Command::new("adb").arg("connect").arg(&target).output() {
                        Ok(out) => {
                            let msg = format!(
                                "{} {}",
                                String::from_utf8_lossy(&out.stdout).trim(),
                                String::from_utf8_lossy(&out.stderr).trim()
                            );
                            self.set_toast(out.status.success(), msg);
                            if out.status.success() {
                                self.scrcpy_cfg.serial = Some(target.clone());
                                self.webcam_cfg.serial = Some(target);
                            }
                        }
                        Err(e) => self.set_toast(false, format!("adb failed: {e}")),
                    }
                }
            });
        });

        ui.add_space(12.0);
        card_frame(p).show(ui, |ui| {
            ui.label(RichText::new("Screen Mirroring (scrcpy · Wayland)").strong());
            ui.horizontal(|ui| {
                ui.label("Max size:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.scrcpy_max_size_text).desired_width(64.0),
                );
                ui.label("Bitrate:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.scrcpy_cfg.video_bit_rate)
                        .desired_width(56.0),
                );
                ui.label("FPS:");
                ui.add(egui::TextEdit::singleline(&mut self.scrcpy_fps_text).desired_width(48.0));
            });
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(
                    &mut self.scrcpy_cfg.turn_screen_off,
                    "Turn phone screen off",
                );
                ui.checkbox(&mut self.scrcpy_cfg.stay_awake, "Stay awake");
                ui.checkbox(&mut self.scrcpy_cfg.no_audio, "No audio");
                ui.checkbox(&mut self.scrcpy_cfg.always_on_top, "Always on top");
            });
            if ui.button("Launch scrcpy").clicked() {
                if let Ok(v) = self.scrcpy_max_size_text.trim().parse::<u32>() {
                    self.scrcpy_cfg.max_size = v;
                }
                if let Ok(v) = self.scrcpy_fps_text.trim().parse::<u32>() {
                    self.scrcpy_cfg.max_fps = v;
                }
                match spawn_scrcpy_sync(&self.scrcpy_cfg) {
                    Ok(_) => self.set_toast(true, "scrcpy started with SDL_VIDEODRIVER=wayland"),
                    Err(e) => self.set_toast(false, e.to_string()),
                }
            }
        });

        ui.add_space(12.0);
        card_frame(p).show(ui, |ui| {
            ui.label(RichText::new("Phone as Webcam (v4l2loopback)").strong());
            ui.horizontal(|ui| {
                ui.label("Device:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.webcam_cfg.v4l2_sink).desired_width(120.0),
                );
                ui.label("Facing:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.webcam_cfg.camera_facing)
                        .desired_width(64.0),
                );
                ui.label("Size:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.webcam_cfg.camera_size)
                        .desired_width(92.0),
                );
                ui.label("FPS:");
                ui.add(egui::TextEdit::singleline(&mut self.webcam_fps_text).desired_width(48.0));
            });
            ui.label(
                RichText::new(modprobe_command_hint(10, "OmarchyPhoneCam"))
                    .monospace()
                    .size(11.0)
                    .color(p.muted),
            );
            if ui.button("Start Webcam Bridge").clicked() {
                if let Ok(v) = self.webcam_fps_text.trim().parse::<u32>() {
                    self.webcam_cfg.camera_fps = v;
                }
                match spawn_scrcpy_webcam_sync(&self.webcam_cfg) {
                    Ok(_) => self.set_toast(true, "Phone camera streaming to v4l2loopback"),
                    Err(e) => self.set_toast(false, e.to_string()),
                }
            }
        });
    }

    fn view_transfers(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        ui.label(
            RichText::new("File Transfers")
                .size(22.0)
                .strong()
                .color(p.text),
        );
        ui.add_space(10.0);

        card_frame(p).show(ui, |ui| {
            ui.label(RichText::new("Send Local File").strong());
            ui.horizontal(|ui| {
                ui.label("Device ID:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.selected_transfer_device)
                        .desired_width(200.0)
                        .hint_text("paired device id"),
                );
            });
            ui.horizontal(|ui| {
                ui.label("File path:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.transfer_file_path)
                        .desired_width(380.0)
                        .hint_text("/home/user/Downloads/example.pdf"),
                );
                if ui.button("Send").clicked() {
                    let dev = self.selected_transfer_device.trim().to_string();
                    let path = self.transfer_file_path.trim().to_string();
                    if dev.is_empty() || path.is_empty() {
                        self.set_toast(false, "Specify both device ID and local file path");
                    } else {
                        self.client.send(DaemonRequest::SendFile {
                            device_id: dev,
                            path,
                        });
                    }
                }
            });
        });

        ui.add_space(12.0);
        card_frame(p).show(ui, |ui| {
            ui.label(RichText::new("Active & Recent Transfers").strong());
            if let Some(snap) = &self.snapshot {
                if snap.transfers.is_empty() {
                    ui.label(RichText::new("No file transfers yet.").color(p.muted));
                } else {
                    for t in &snap.transfers {
                        let frac = if t.total_bytes > 0 {
                            (t.transferred_bytes as f32 / t.total_bytes as f32).clamp(0.0, 1.0)
                        } else {
                            1.0
                        };
                        ui.horizontal(|ui| {
                            let arrow = if t.outgoing { "↑" } else { "↓" };
                            ui.label(RichText::new(format!("{arrow} {}", t.filename)).strong());
                            ui.label(RichText::new(&t.state).color(p.muted).size(11.5));
                        });
                        ui.add(egui::ProgressBar::new(frac).show_percentage());
                        if let Some(saved) = &t.saved_path {
                            ui.label(
                                RichText::new(format!("Saved: {saved}"))
                                    .size(11.0)
                                    .color(p.success),
                            );
                        }
                        if let Some(err) = &t.error {
                            ui.label(RichText::new(err).size(11.0).color(p.danger));
                        }
                        ui.separator();
                    }
                }
            }
        });
    }

    fn view_settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let p = self.palette;
        ui.label(RichText::new("Settings").size(22.0).strong().color(p.text));
        ui.add_space(10.0);

        let Some(cfg) = self.settings_draft.as_mut() else {
            ui.label(RichText::new("Waiting for daemon config…").color(p.muted));
            return;
        };

        card_frame(p).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Device name:");
                ui.text_edit_singleline(&mut cfg.device_name);
            });
            ui.horizontal(|ui| {
                ui.label("UDP Listen Port (restart daemon to apply):");
                ui.add(
                    egui::TextEdit::singleline(&mut self.settings_port_text).desired_width(80.0),
                );
            });
            ui.horizontal(|ui| {
                ui.label("Download directory:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.settings_download_text)
                        .desired_width(320.0),
                );
            });
            ui.horizontal(|ui| {
                ui.label("Default scrcpy max size:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.settings_scrcpy_size_text)
                        .desired_width(72.0),
                );
                ui.label("Bitrate:");
                ui.add(
                    egui::TextEdit::singleline(&mut cfg.preferred_scrcpy_bitrate)
                        .desired_width(56.0),
                );
            });
            ui.horizontal(|ui| {
                ui.label("Default V4L2 device:");
                ui.add(
                    egui::TextEdit::singleline(&mut cfg.preferred_v4l2_device).desired_width(140.0),
                );
            });

            ui.add_space(8.0);
            ui.checkbox(
                &mut cfg.clipboard_sync,
                "Sync Wayland clipboard with paired devices",
            );
            ui.checkbox(
                &mut cfg.notification_sync,
                "Show mirrored notifications & SMS via D-Bus",
            );
            ui.checkbox(
                &mut cfg.allow_remote_lock,
                "Allow paired devices to lock this session",
            );
            ui.checkbox(
                &mut cfg.auto_accept_paired_files,
                "Auto-accept incoming files from paired devices",
            );
            ui.checkbox(
                &mut cfg.follow_omarchy_theme,
                "Follow active Omarchy colors.toml palette",
            );

            ui.add_space(10.0);
            if ui.button("Save Settings").clicked() {
                if let Ok(port) = self.settings_port_text.trim().parse::<u16>() {
                    cfg.listen_port = port;
                }
                if let Ok(sz) = self.settings_scrcpy_size_text.trim().parse::<u32>() {
                    cfg.preferred_scrcpy_max_size = sz;
                }
                cfg.download_dir = self.settings_download_text.trim().into();
                let updated = cfg.clone();
                self.palette = Palette::load_with_omarchy_override(updated.follow_omarchy_theme);
                apply_theme(ctx, self.palette);
                self.client
                    .send(DaemonRequest::UpdateConfig { config: updated });
            }
        });
    }
}

fn stat_card(ui: &mut egui::Ui, p: Palette, label: &str, value: &str, value_color: Color32) {
    card_frame(p).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.label(RichText::new(label).size(12.0).color(p.muted));
        ui.label(RichText::new(value).size(26.0).strong().color(value_color));
    });
}

fn tool_badge(ui: &mut egui::Ui, p: Palette, name: &str, present: bool) {
    let color = if present { p.success } else { p.danger };
    let text = if present {
        format!("● {name}")
    } else {
        format!("○ {name}")
    };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(108.0, 26.0), egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::same(6), p.card_alt);
    ui.painter().rect_stroke(
        rect,
        egui::CornerRadius::same(6),
        Stroke::new(1.0, color),
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(11.5),
        color,
    );
    let _ = resp;
}
