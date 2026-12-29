use std::process::Stdio;

use notify_rust::Notification;
use omarchy_connect_core::MediaCommand;
use tokio::process::Command;
use tracing::{info, warn};
use zbus::{connection, interface};

use crate::clipboard::set_wayland_clipboard;
use crate::state::DaemonState;

/// Show a desktop notification via D-Bus (`notify-rust`), falling back to `notify-send`.
pub async fn show_desktop_notification(app_name: &str, title: &str, body: &str) {
    let app = app_name.to_string();
    let summary = title.to_string();
    let text = body.to_string();
    let res = tokio::task::spawn_blocking(move || {
        Notification::new()
            .appname(&app)
            .summary(&summary)
            .body(&text)
            .icon("phone")
            .show()
            .map(|_| ())
    })
    .await;

    let ok = matches!(res, Ok(Ok(())));
    if !ok {
        let _ = Command::new("notify-send")
            .arg("-a")
            .arg(app_name)
            .arg(title)
            .arg(body)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
    }
}

/// Lock the local Wayland/Omarchy session using `loginctl`, falling back to `hyprlock`.
pub async fn lock_local_screen() -> Result<String, String> {
    if let Ok(status) = Command::new("loginctl").arg("lock-session").status().await {
        if status.success() {
            info!("Locked local session via loginctl");
            return Ok("Locked session via loginctl".into());
        }
    }
    match Command::new("hyprlock").spawn() {
        Ok(_) => {
            info!("Launched hyprlock");
            Ok("Launched hyprlock".into())
        }
        Err(e) => Err(format!("Failed to lock screen (loginctl & hyprlock): {e}")),
    }
}

/// Execute media/volume control commands using `playerctl` or `wpctl` if installed.
pub async fn handle_media_command(cmd: MediaCommand) {
    let result = match cmd {
        MediaCommand::PlayPause => Command::new("playerctl").arg("play-pause").status().await,
        MediaCommand::Next => Command::new("playerctl").arg("next").status().await,
        MediaCommand::Previous => Command::new("playerctl").arg("previous").status().await,
        MediaCommand::VolumeUp => {
            Command::new("wpctl")
                .args(["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", "5%+"])
                .status()
                .await
        }
        MediaCommand::VolumeDown => {
            Command::new("wpctl")
                .args(["set-volume", "@DEFAULT_AUDIO_SINK@", "5%-"])
                .status()
                .await
        }
        MediaCommand::Mute => {
            Command::new("wpctl")
                .args(["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"])
                .status()
                .await
        }
    };
    if let Err(e) = result {
        warn!(?cmd, error = %e, "Media control command failed");
    }
}

struct ConnectDbusService {
    state: DaemonState,
}

#[interface(name = "org.omarchy.Connect1")]
impl ConnectDbusService {
    async fn status(&self) -> String {
        let snap = self.state.snapshot().await;
        format!(
            "running:{}:connected={}:paired={}",
            snap.device_name,
            snap.connected_device_ids.len(),
            snap.trusted_peers.len()
        )
    }

    async fn device_name(&self) -> String {
        let inner = self.state.inner.read().await;
        inner.config.device_name.clone()
    }

    async fn fingerprint(&self) -> String {
        self.state.identity.fingerprint.clone()
    }

    async fn connected_count(&self) -> u32 {
        let inner = self.state.inner.read().await;
        inner.connections.len() as u32
    }

    async fn lock_screen(&self) -> String {
        match lock_local_screen().await {
            Ok(msg) => msg,
            Err(err) => err,
        }
    }

    async fn set_clipboard(&self, text: &str) -> bool {
        set_wayland_clipboard(&self.state, text, "dbus")
            .await
            .is_ok()
    }
}

/// Start the session D-Bus interface (`org.omarchy.Connect1` at `/org/omarchy/Connect`).
pub async fn start_dbus_service(state: DaemonState) -> Option<zbus::Connection> {
    let service = ConnectDbusService { state };
    let builder = match connection::Builder::session() {
        Ok(b) => b,
        Err(e) => {
            warn!(error = %e, "Session D-Bus unavailable; skipping org.omarchy.Connect1 export");
            return None;
        }
    };
    let conn = match builder
        .name("org.omarchy.Connect1")
        .ok()?
        .serve_at("/org/omarchy/Connect", service)
        .ok()?
        .build()
        .await
    {
        Ok(c) => c,
        Err(e) => {
            warn!(error = %e, "Failed to register org.omarchy.Connect1 on session D-Bus");
            return None;
        }
    };
    info!("Registered D-Bus service org.omarchy.Connect1 at /org/omarchy/Connect");
    Some(conn)
}
