mod client;
mod config;
mod icons;
mod notify;
mod proto;
mod state;
mod tray;

use client::{
    Command, EventEffect, apply_daemon_event, connect_rpc, execute_command, fetch_account_expiry,
    fetch_snapshot, fetch_split_tunnel_pids,
};
use config::{CliArgs, Config};
use ksni::TrayMethods;
use notify::Urgency;
use state::{AppState, TrayStatusKind};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tray::MullvadTray;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let cli = match CliArgs::parse() {
        Ok(c) => c,
        Err(code) => std::process::exit(code),
    };

    let mut cfg = Config::load();
    if let Some(sock) = cli.socket_override {
        cfg.socket_path = sock;
    }
    if cli.no_notify {
        cfg.notifications = false;
    }

    if cli.print_status {
        std::process::exit(run_status_once(&cfg).await);
    }

    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<Command>();
    let tray = MullvadTray::new(AppState::default(), cfg.clone(), cmd_tx.clone());

    let handle = match tray.spawn().await {
        Ok(h) => h,
        Err(err) => {
            eprintln!("mullvad-tray: failed to register system tray: {err:?}");
            std::process::exit(1);
        }
    };

    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("install SIGTERM handler");
    let mut account_refresh = tokio::time::interval(Duration::from_secs(6 * 3600));
    account_refresh.tick().await; // consume immediate first tick

    let mut backoff = Duration::from_secs(1);
    let mut last_low_time_notice: Option<Instant> = None;

    'outer: loop {
        let mut rpc = match connect_rpc(&cfg.socket_path).await {
            Ok(c) => {
                backoff = Duration::from_secs(1);
                c
            }
            Err(err) => {
                eprintln!("mullvad-tray: {err}; retrying in {}s", backoff.as_secs());
                handle
                    .update(|t| {
                        t.state.daemon_connected = false;
                    })
                    .await;

                tokio::select! {
                    _ = tokio::time::sleep(backoff) => {}
                    _ = tokio::signal::ctrl_c() => break 'outer,
                    _ = sigterm.recv() => break 'outer,
                    Some(cmd) = cmd_rx.recv() => {
                        if matches!(cmd, Command::Quit) {
                            break 'outer;
                        }
                    }
                }
                backoff = (backoff * 2).min(Duration::from_secs(15));
                continue;
            }
        };

        let snapshot = match fetch_snapshot(&mut rpc).await {
            Ok(s) => s,
            Err(err) => {
                eprintln!("mullvad-tray: snapshot failed: {err}");
                tokio::time::sleep(backoff).await;
                continue;
            }
        };

        maybe_notify_low_time(&cfg, &snapshot, &mut last_low_time_notice).await;
        handle
            .update(|t| {
                t.state = snapshot;
            })
            .await;

        let mut events = match rpc.events_listen(()).await {
            Ok(resp) => resp.into_inner(),
            Err(err) => {
                eprintln!("mullvad-tray: events_listen failed: {err}");
                tokio::time::sleep(backoff).await;
                continue;
            }
        };

        loop {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => break 'outer,
                _ = sigterm.recv() => break 'outer,
                _ = account_refresh.tick() => {
                    let _ = cmd_tx.send(Command::RefreshAccountData);
                }
                msg = events.message() => {
                    match msg {
                        Ok(Some(daemon_ev)) => {
                            let effect = handle
                                .update(|t| apply_daemon_event(&mut t.state, daemon_ev))
                                .await;

                            match effect {
                                Some(EventEffect::DeviceChanged) => {
                                    let _ = cmd_tx.send(Command::RefreshAccountData);
                                }
                                Some(EventEffect::LeakDetected(info)) if cfg.notifications => {
                                    notify::send(
                                        "Mullvad Potential Leak",
                                        &info,
                                        "security-low",
                                        Urgency::Critical,
                                    ).await;
                                }
                                Some(EventEffect::TunnelStateChanged(kind)) if cfg.notifications => {
                                    handle_state_notification(&cfg, &handle, kind).await;
                                }
                                _ => {}
                            }
                        }
                        Ok(None) => {
                            eprintln!("mullvad-tray: daemon event stream closed; reconnecting");
                            break;
                        }
                        Err(err) => {
                            eprintln!("mullvad-tray: event stream error: {err}; reconnecting");
                            break;
                        }
                    }
                }
                Some(cmd) = cmd_rx.recv() => {
                    match cmd {
                        Command::Quit => break 'outer,
                        Command::RefreshSplitTunnel => {
                            if let Ok(pids) = fetch_split_tunnel_pids(&mut rpc).await {
                                handle.update(|t| {
                                    t.state.split_tunnel_pids = pids;
                                }).await;
                            }
                        }
                        Command::RefreshAccountData => {
                            let acct = handle.update(|t| t.state.account_number.clone()).await.flatten();
                            if let Some(acct) = acct {
                                let mut tmp = AppState::default();
                                fetch_account_expiry(&mut rpc, &acct, &mut tmp).await;
                                if let Some(exp) = tmp.account_expiry_secs {
                                    let snap = handle.update(|t| {
                                        t.state.account_expiry_secs = Some(exp);
                                        t.state.clone()
                                    }).await;
                                    if let Some(s) = snap {
                                        maybe_notify_low_time(&cfg, &s, &mut last_low_time_notice).await;
                                    }
                                }
                            }
                        }
                        other => {
                            let current_state = match handle.update(|t| t.state.clone()).await {
                                Some(s) => s,
                                None => break 'outer,
                            };
                            if let Err(err) = execute_command(&mut rpc, &current_state, other).await {
                                eprintln!("mullvad-tray: command failed: {err}");
                                if cfg.notifications {
                                    notify::send("Mullvad Error", &err, "dialog-error", Urgency::Normal).await;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    handle.shutdown().await;
}

async fn handle_state_notification(
    cfg: &Config,
    handle: &ksni::Handle<MullvadTray>,
    kind: TrayStatusKind,
) {
    let Some(headline) = handle.update(|t| t.state.status_headline()).await else {
        return;
    };
    match kind {
        TrayStatusKind::Error => {
            notify::send("Mullvad Tunnel Error", &headline, "dialog-error", Urgency::Critical).await;
        }
        TrayStatusKind::Connected if cfg.notify_state_changes => {
            notify::send("Mullvad Connected", &headline, "network-vpn", Urgency::Low).await;
        }
        TrayStatusKind::Disconnected | TrayStatusKind::Blocked if cfg.notify_state_changes => {
            notify::send("Mullvad Disconnected", &headline, "network-offline", Urgency::Low).await;
        }
        _ => {}
    }
}

async fn maybe_notify_low_time(
    cfg: &Config,
    state: &AppState,
    last_notified: &mut Option<Instant>,
) {
    if !cfg.notifications || !state.logged_in {
        return;
    }
    let Some(days) = state.days_left() else {
        return;
    };
    if days > cfg.low_time_warning_days {
        return;
    }
    let cooldown = Duration::from_secs(24 * 3600);
    if last_notified.is_some_and(|t| t.elapsed() < cooldown) {
        return;
    }
    *last_notified = Some(Instant::now());

    let msg = state.account_summary_line(cfg.low_time_warning_days);
    let urgency = if days <= 1 {
        Urgency::Critical
    } else {
        Urgency::Normal
    };
    notify::send("Mullvad Account Low on Time", &msg, "dialog-warning", urgency).await;
}

async fn run_status_once(cfg: &Config) -> i32 {
    let mut rpc = match connect_rpc(&cfg.socket_path).await {
        Ok(c) => c,
        Err(err) => {
            eprintln!("{err}");
            return 1;
        }
    };
    match fetch_snapshot(&mut rpc).await {
        Ok(st) => {
            println!("{}", st.status_headline());
            if let Some(ip) = st.ip_summary_line() {
                println!("{ip}");
            }
            if let Some(feat) = st.active_features_line() {
                println!("Features: {feat}");
            }
            println!("{}", st.account_summary_line(cfg.low_time_warning_days));
            if let Some(ver) = &st.daemon_version {
                println!("Daemon: {ver}");
            }
            let excluded = st.grouped_excluded_processes();
            if !excluded.is_empty() {
                let names: Vec<String> = excluded
                    .into_iter()
                    .map(|g| format!("{} ({})", g.name, g.pids.len()))
                    .collect();
                println!("Split-tunneled: {}", names.join(", "));
            }
            0
        }
        Err(err) => {
            eprintln!("failed to query daemon: {err}");
            1
        }
    }
}
