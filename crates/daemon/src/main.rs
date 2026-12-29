mod clipboard;
mod ipc_server;
mod server;
mod state;
mod system;

use clap::{Parser, Subcommand};
use omarchy_connect_core::ipc::{DaemonRequest, DaemonResponse};
use omarchy_connect_core::{
    format_fingerprint_short, AppConfig, DeviceIdentity, TrustStore, DEFAULT_PORT,
};
use tracing::info;
use tracing_subscriber::EnvFilter;

use crate::clipboard::run_clipboard_watcher;
use crate::ipc_server::{send_ipc_request, start_ipc_server};
use crate::server::start_network_services;
use crate::state::DaemonState;
use crate::system::start_dbus_service;

#[derive(Debug, Parser)]
#[command(
    name = "omarchy-connectd",
    version,
    about = "Omarchy Connect background daemon & CLI"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Run the background daemon (default).
    Run,
    /// Print daemon status and local identity fingerprint.
    Status,
    /// List discovered and paired peers.
    List,
    /// Initiate SAS-verified pairing with a peer by IP/host.
    Pair {
        addr: String,
        #[arg(long, default_value_t = DEFAULT_PORT)]
        port: u16,
        #[arg(long)]
        fingerprint: Option<String>,
    },
    /// Accept or decline a pending pairing request.
    Confirm {
        device_id: String,
        #[arg(long)]
        reject: bool,
    },
    /// Remove a paired device.
    Unpair { device_id: String },
    /// Send a file to a connected paired device.
    SendFile { device_id: String, path: String },
    /// Push text to connected paired devices' clipboards.
    SendClipboard {
        text: String,
        #[arg(long)]
        device_id: Option<String>,
    },
    /// Send a notification to a connected paired device.
    Notify {
        device_id: String,
        title: String,
        body: String,
    },
    /// Lock the local Omarchy session (or a remote paired device).
    Lock {
        #[arg(long)]
        device_id: Option<String>,
    },
    /// Send a QUIC ping to a connected device.
    Ping { device_id: String },
    /// Initialize or inspect the local device identity and config.
    InitIdentity,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,mdns_sd=warn,quinn=warn")),
        )
        .init();

    let cli = Cli::parse();
    match cli.command.unwrap_or(Commands::Run) {
        Commands::Run => run_daemon().await,
        Commands::InitIdentity => {
            let config = AppConfig::load_or_create()?;
            config.ensure_dirs()?;
            let identity =
                DeviceIdentity::load_or_create(&AppConfig::identity_dir(), &config.device_name)?;
            println!("Device ID:   {}", identity.device_id);
            println!("Device Name: {}", config.device_name);
            println!("Fingerprint: {}", identity.fingerprint);
            println!(
                "Short FP:    {}",
                format_fingerprint_short(&identity.fingerprint)
            );
            println!("Config:      {}", AppConfig::config_path().display());
            println!("Identity:    {}", AppConfig::identity_dir().display());
            Ok(())
        }
        Commands::Status => {
            match send_ipc_request(&DaemonRequest::GetSnapshot).await? {
                DaemonResponse::Snapshot { data } => {
                    println!(
                        "Omarchy Connect Daemon — running ({}s uptime)",
                        data.uptime_secs
                    );
                    println!("  Device:      {} ({})", data.device_name, data.device_id);
                    println!("  Listen port: {}", data.listen_port);
                    println!(
                        "  Fingerprint: {}",
                        format_fingerprint_short(&data.fingerprint)
                    );
                    println!("  Paired:      {}", data.trusted_peers.len());
                    println!("  Connected:   {}", data.connected_device_ids.len());
                    println!("  Discovered:  {}", data.discovered_peers.len());
                    println!("  Pending:     {}", data.pending_pairings.len());
                }
                DaemonResponse::Error { message } => anyhow::bail!(message),
                DaemonResponse::Ok { message } => println!("{message}"),
            }
            Ok(())
        }
        Commands::List => {
            match send_ipc_request(&DaemonRequest::GetSnapshot).await? {
                DaemonResponse::Snapshot { data } => {
                    println!("=== Discovered ===");
                    if data.discovered_peers.is_empty() {
                        println!("  (none)");
                    }
                    for p in &data.discovered_peers {
                        println!(
                            "  {} [{}] {}:{} trusted={} connected={}",
                            p.display_name, p.device_id, p.addr, p.port, p.trusted, p.connected
                        );
                    }
                    println!("=== Paired ===");
                    if data.trusted_peers.is_empty() {
                        println!("  (none)");
                    }
                    for p in &data.trusted_peers {
                        println!(
                            "  {} [{}] fp={}",
                            p.name,
                            p.device_id,
                            format_fingerprint_short(&p.fingerprint)
                        );
                    }
                }
                DaemonResponse::Error { message } => anyhow::bail!(message),
                DaemonResponse::Ok { message } => println!("{message}"),
            }
            Ok(())
        }
        Commands::Pair {
            addr,
            port,
            fingerprint,
        } => print_response(
            send_ipc_request(&DaemonRequest::PairPeer {
                addr,
                port,
                expected_fingerprint: fingerprint,
            })
            .await?,
        ),
        Commands::Confirm { device_id, reject } => print_response(
            send_ipc_request(&DaemonRequest::ConfirmPairing {
                device_id,
                accept: !reject,
            })
            .await?,
        ),
        Commands::Unpair { device_id } => {
            print_response(send_ipc_request(&DaemonRequest::UnpairPeer { device_id }).await?)
        }
        Commands::SendFile { device_id, path } => {
            print_response(send_ipc_request(&DaemonRequest::SendFile { device_id, path }).await?)
        }
        Commands::SendClipboard { text, device_id } => print_response(
            send_ipc_request(&DaemonRequest::SendClipboard { text, device_id }).await?,
        ),
        Commands::Notify {
            device_id,
            title,
            body,
        } => print_response(
            send_ipc_request(&DaemonRequest::SendNotification {
                device_id,
                title,
                body,
            })
            .await?,
        ),
        Commands::Lock { device_id } => {
            let req = match device_id {
                Some(device_id) => DaemonRequest::LockPeer { device_id },
                None => DaemonRequest::LockLocal,
            };
            print_response(send_ipc_request(&req).await?)
        }
        Commands::Ping { device_id } => {
            print_response(send_ipc_request(&DaemonRequest::PingPeer { device_id }).await?)
        }
    }
}

fn print_response(resp: DaemonResponse) -> anyhow::Result<()> {
    match resp {
        DaemonResponse::Ok { message } => {
            println!("{message}");
            Ok(())
        }
        DaemonResponse::Error { message } => anyhow::bail!(message),
        DaemonResponse::Snapshot { data } => {
            println!("{}", serde_json::to_string_pretty(&data)?);
            Ok(())
        }
    }
}

async fn run_daemon() -> anyhow::Result<()> {
    let config = AppConfig::load_or_create()?;
    config.ensure_dirs()?;
    let identity = DeviceIdentity::load_or_create(&AppConfig::identity_dir(), &config.device_name)?;
    let trust_store = TrustStore::load(&AppConfig::trust_store_path())?;

    info!(
        device = %config.device_name,
        id = %identity.device_id,
        fp = %format_fingerprint_short(&identity.fingerprint),
        "Starting omarchy-connectd"
    );

    let state = DaemonState::new(identity, config, trust_store);
    let _endpoint = start_network_services(state.clone()).await?;
    start_ipc_server(state.clone()).await?;
    let _dbus = start_dbus_service(state.clone()).await;

    let clip_state = state.clone();
    tokio::spawn(async move {
        run_clipboard_watcher(clip_state).await;
    });

    wait_for_shutdown_signal().await;
    info!("Received shutdown signal; exiting omarchy-connectd");
    let sock = AppConfig::ipc_socket_path();
    let _ = std::fs::remove_file(sock);
    Ok(())
}

#[cfg(unix)]
async fn wait_for_shutdown_signal() {
    use tokio::signal::unix::{signal, SignalKind};
    let mut sigterm = match signal(SignalKind::terminate()) {
        Ok(s) => s,
        Err(_) => {
            let _ = tokio::signal::ctrl_c().await;
            return;
        }
    };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = sigterm.recv() => {}
    }
}

#[cfg(not(unix))]
async fn wait_for_shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}
