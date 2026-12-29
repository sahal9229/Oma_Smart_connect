mod app;
mod client;
mod theme;

use eframe::egui;
use tracing_subscriber::EnvFilter;

use crate::app::OmarchyConnectApp;

fn main() -> eframe::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Omarchy Connect")
            .with_app_id("omarchy-connect")
            .with_inner_size([1020.0, 680.0])
            .with_min_inner_size([760.0, 500.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Omarchy Connect",
        native_options,
        Box::new(|cc| Ok(Box::new(OmarchyConnectApp::new(cc)))),
    )
}
