use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui;
use omarchy_connect_core::ipc::{DaemonRequest, DaemonResponse, DaemonSnapshot};
use omarchy_connect_core::AppConfig;

#[derive(Debug)]
pub enum UiEvent {
    Snapshot(Box<DaemonSnapshot>),
    DaemonOffline(String),
    CommandResult { ok: bool, message: String },
}

pub struct DaemonClient {
    cmd_tx: Sender<DaemonRequest>,
    evt_rx: Receiver<UiEvent>,
}

impl DaemonClient {
    pub fn spawn(ctx: egui::Context) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<DaemonRequest>();
        let (evt_tx, evt_rx) = mpsc::channel::<UiEvent>();

        thread::spawn(move || {
            let poll_interval = Duration::from_millis(1200);
            let mut next_poll = Instant::now();

            loop {
                // Drain any pending user commands first.
                while let Ok(req) = cmd_rx.try_recv() {
                    let is_snapshot = matches!(req, DaemonRequest::GetSnapshot);
                    match exchange(&req) {
                        Ok(DaemonResponse::Snapshot { data }) => {
                            let _ = evt_tx.send(UiEvent::Snapshot(data));
                        }
                        Ok(DaemonResponse::Ok { message }) => {
                            let _ = evt_tx.send(UiEvent::CommandResult { ok: true, message });
                            next_poll = Instant::now();
                        }
                        Ok(DaemonResponse::Error { message }) => {
                            let _ = evt_tx.send(UiEvent::CommandResult { ok: false, message });
                        }
                        Err(err) => {
                            if is_snapshot {
                                let _ = evt_tx.send(UiEvent::DaemonOffline(err));
                            } else {
                                let _ = evt_tx.send(UiEvent::CommandResult {
                                    ok: false,
                                    message: err,
                                });
                            }
                        }
                    }
                    ctx.request_repaint();
                }

                if Instant::now() >= next_poll {
                    match exchange(&DaemonRequest::GetSnapshot) {
                        Ok(DaemonResponse::Snapshot { data }) => {
                            let _ = evt_tx.send(UiEvent::Snapshot(data));
                        }
                        Ok(DaemonResponse::Error { message }) => {
                            let _ = evt_tx.send(UiEvent::DaemonOffline(message));
                        }
                        Ok(DaemonResponse::Ok { .. }) => {}
                        Err(err) => {
                            let _ = evt_tx.send(UiEvent::DaemonOffline(err));
                        }
                    }
                    ctx.request_repaint();
                    next_poll = Instant::now() + poll_interval;
                }

                thread::sleep(Duration::from_millis(80));
            }
        });

        Self { cmd_tx, evt_rx }
    }

    pub fn send(&self, req: DaemonRequest) {
        let _ = self.cmd_tx.send(req);
    }

    pub fn try_recv(&self) -> Option<UiEvent> {
        self.evt_rx.try_recv().ok()
    }
}

fn exchange(req: &DaemonRequest) -> Result<DaemonResponse, String> {
    let sock_path = AppConfig::ipc_socket_path();
    let mut stream = UnixStream::connect(&sock_path)
        .map_err(|e| format!("Daemon offline ({}): {e}", sock_path.display()))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));

    let mut payload = serde_json::to_string(req).map_err(|e| e.to_string())?;
    payload.push('\n');
    stream
        .write_all(payload.as_bytes())
        .map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())?;

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).map_err(|e| e.to_string())?;
    if line.trim().is_empty() {
        return Err("Daemon closed connection without response".into());
    }
    serde_json::from_str(line.trim()).map_err(|e| format!("Invalid IPC reply: {e}"))
}
