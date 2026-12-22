mod api;
mod state;
mod tray;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use clap::{Parser, Subcommand};
use tracing::{info, warn};

use crate::state::AppState;

const PI_EXTENSION_SOURCE: &str =
    include_str!("../../../extensions/pi-bloodmagic/bloodmagic.ts");

#[derive(Parser)]
#[command(
    name = "bloodmagic",
    version,
    about = "Bloodmagic — Cross-agent AI subscription value & nerf observatory"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Start the local Bloodmagic daemon and embedded Web Dashboard
    Serve {
        #[arg(long, default_value_t = 47821)]
        port: u16,
        /// Open the dashboard in the default browser on startup
        #[arg(long)]
        open: bool,
        /// Disable background quota polling (log ingestion only)
        #[arg(long)]
        no_poll: bool,
        /// Override SQLite database path
        #[arg(long)]
        db: Option<PathBuf>,
    },
    /// Run the daemon with a native Windows/Linux system tray icon
    Tray {
        #[arg(long, default_value_t = 47821)]
        port: u16,
        #[arg(long)]
        no_poll: bool,
        #[arg(long)]
        db: Option<PathBuf>,
    },
    /// Run a one-shot scan of local agent logs & print summary
    Scan {
        #[arg(long)]
        db: Option<PathBuf>,
        /// Also poll live provider quota endpoints
        #[arg(long)]
        poll: bool,
    },
    /// Print a concise CLI report of accounts, $/1% calibration, CI90, and nerf signals
    Status {
        #[arg(long)]
        db: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// Install the non-blocking Pi Coding Agent extension into ~/.pi/agent/extensions/bloodmagic.ts
    InstallPi {
        #[arg(long)]
        target: Option<PathBuf>,
    },
    /// Install a background autostart service (systemd user unit on Linux / hidden Startup tray launcher on Windows)
    InstallService {
        #[arg(long, default_value_t = 47821)]
        port: u16,
        /// Start headless (`serve`) instead of system tray (`tray`) on Windows
        #[arg(long)]
        headless: bool,
    },
    /// Remove the installed background autostart service
    UninstallService,
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,bm_daemon=info,bm_ingest=info,bm_quota=info".into()),
        )
        .init();

    let cli = Cli::parse();

    match cli.command {
        Commands::Tray { port, no_poll, db } => {
            let rt = tokio::runtime::Runtime::new()?;
            let state = AppState::initialize(db)?;
            let bg_state = state.clone();
            let handle = rt.handle().clone();
            rt.spawn(async move {
                if let Err(e) = start_server_and_loops(bg_state, port, false, no_poll).await {
                    warn!("daemon server exited: {e}");
                }
            });
            tray::run_tray_loop(port, state, handle)?;
            Ok(())
        }
        cmd => {
            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(async move { run_async_command(cmd).await })
        }
    }
}

async fn run_async_command(cmd: Commands) -> Result<()> {
    match cmd {
        Commands::Serve {
            port,
            open,
            no_poll,
            db,
        } => {
            let state = AppState::initialize(db)?;
            start_server_and_loops(state, port, open, no_poll).await
        }
        Commands::Scan { db, poll } => {
            let state = AppState::initialize(db)?;
            let report = state.scan_local_logs()?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            if poll {
                let p = state.poll_quotas().await;
                println!("{}", serde_json::to_string_pretty(&p)?);
            }
            Ok(())
        }
        Commands::Status { db, json } => {
            let state = AppState::initialize(db)?;
            let _ = state.scan_local_logs()?;
            let dash = state.build_dashboard()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&dash)?);
                return Ok(());
            }
            println!(
                "Bloodmagic Status — {} events, {} snapshots, {} account(s)\n",
                dash.total_events,
                dash.total_snapshots,
                dash.accounts.len()
            );
            for a in &dash.accounts {
                println!(
                    "• {} [{} / {}] — 30d API eq: ${:.2} (ROI: {})",
                    a.account.display_label,
                    a.account.provider.as_str(),
                    a.account.auth_kind.as_str(),
                    a.roi_30d.observed_api_value_usd,
                    a.roi_30d
                        .roi_multiplier
                        .map(|r| format!("{r:.2}x"))
                        .unwrap_or_else(|| "n/a".into())
                );
                for w in &a.windows {
                    let cal_str = w
                        .calibration
                        .calibrated_usd_per_pct
                        .map(|v| format!("${v:.2}/1%"))
                        .unwrap_or_else(|| "calibrating".into());
                    let ci_str = match (
                        w.calibration.ci90_low_usd_per_pct,
                        w.calibration.ci90_high_usd_per_pct,
                    ) {
                        (Some(lo), Some(hi)) => format!(" (90% CI ${lo:.2}–${hi:.2})"),
                        _ => String::new(),
                    };
                    println!(
                        "    - {:20} {:5.1}% used | {}{} | ext {:.1}%",
                        w.window_key,
                        w.latest_snapshot.used_percent,
                        cal_str,
                        ci_str,
                        w.calibration.external_delta_pct
                    );
                }
            }
            Ok(())
        }
        Commands::InstallPi { target } => {
            let dest = target.unwrap_or_else(|| {
                dirs::home_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join(".pi")
                    .join("agent")
                    .join("extensions")
                    .join("bloodmagic.ts")
            });
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&dest, PI_EXTENSION_SOURCE)?;
            println!("Installed Pi extension to {}", dest.display());
            Ok(())
        }
        Commands::InstallService { port, headless } => {
            let exe = std::env::current_exe()?;
            #[cfg(target_os = "linux")]
            {
                let _ = headless;
                let unit_dir = dirs::config_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("systemd")
                    .join("user");
                std::fs::create_dir_all(&unit_dir)?;
                let unit_path = unit_dir.join("bloodmagic.service");
                let unit = format!(
                    "[Unit]\nDescription=Bloodmagic Subscription Value Daemon\nAfter=network-online.target\n\n[Service]\nExecStart={} serve --port {}\nRestart=on-failure\nRestartSec=5\n\n[Install]\nWantedBy=default.target\n",
                    exe.display(),
                    port
                );
                std::fs::write(&unit_path, unit)?;
                println!("Wrote systemd user service to {}", unit_path.display());
                println!("Enable with: systemctl --user enable --now bloodmagic.service");
            }
            #[cfg(target_os = "windows")]
            {
                // Copy binary to a stable location (%LOCALAPPDATA%\Bloodmagic\bloodmagic.exe) so `cargo clean` never breaks autostart
                let install_dir = dirs::data_local_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("Bloodmagic");
                std::fs::create_dir_all(&install_dir)?;
                let installed_exe = install_dir.join("bloodmagic.exe");
                if exe != installed_exe {
                    std::fs::copy(&exe, &installed_exe)?;
                }

                let startup_dir = dirs::data_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("Microsoft")
                    .join("Windows")
                    .join("Start Menu")
                    .join("Programs")
                    .join("Startup");
                std::fs::create_dir_all(&startup_dir)?;

                // Remove legacy .cmd launcher if present
                let _ = std::fs::remove_file(startup_dir.join("bloodmagic.cmd"));

                let mode = if headless { "serve" } else { "tray" };
                let vbs_path = startup_dir.join("bloodmagic.vbs");
                let exe_escaped = installed_exe.display().to_string().replace('"', "\"\"");
                // Window style 0 = completely hidden (no black console window flash)
                let vbs = format!(
                    "Set WshShell = CreateObject(\"WScript.Shell\")\r\nWshShell.Run \"\"\"{exe_escaped}\"\" {mode} --port {port}\", 0, False\r\n"
                );
                std::fs::write(&vbs_path, vbs)?;
                println!("Installed binary to {}", installed_exe.display());
                println!("Installed hidden Windows Startup launcher to {}", vbs_path.display());
                println!("Mode: `{mode}` on http://127.0.0.1:{port} (starts automatically at next login)");
            }
            Ok(())
        }
        Commands::UninstallService => {
            #[cfg(target_os = "linux")]
            {
                let unit_path = dirs::config_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("systemd")
                    .join("user")
                    .join("bloodmagic.service");
                if unit_path.exists() {
                    std::fs::remove_file(&unit_path)?;
                    println!("Removed {}", unit_path.display());
                } else {
                    println!("No systemd user service found.");
                }
            }
            #[cfg(target_os = "windows")]
            {
                let startup_dir = dirs::data_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("Microsoft")
                    .join("Windows")
                    .join("Start Menu")
                    .join("Programs")
                    .join("Startup");
                for name in ["bloodmagic.vbs", "bloodmagic.cmd"] {
                    let p = startup_dir.join(name);
                    if p.exists() {
                        std::fs::remove_file(&p)?;
                        println!("Removed {}", p.display());
                    }
                }
            }
            Ok(())
        }
        Commands::Tray { .. } => unreachable!(),
    }
}

async fn start_server_and_loops(
    state: Arc<AppState>,
    port: u16,
    open_browser: bool,
    no_poll: bool,
) -> Result<()> {
    // Initial scan before serving
    if let Err(e) = state.scan_local_logs() {
        warn!("Initial log scan warning: {e}");
    }

    // Background incremental log scan loop (every 10 seconds)
    let scan_state = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(10));
        tick.tick().await;
        loop {
            tick.tick().await;
            if let Err(e) = scan_state.scan_local_logs() {
                warn!("Background log scan error: {e}");
            }
        }
    });

    // Background quota polling loop (initial poll + every 3 minutes)
    if !no_poll {
        let poll_state = state.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(180));
            loop {
                tick.tick().await;
                let summary = poll_state.poll_quotas().await;
                info!(snapshots = summary.total_snapshots, "background quota poll done");
            }
        });
    }

    let app = api::build_router(state);
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let url = format!("http://{addr}");
    info!("Bloodmagic daemon listening on {url}");

    if open_browser {
        let _ = open::that(&url);
    }

    axum::serve(listener, app).await?;
    Ok(())
}
