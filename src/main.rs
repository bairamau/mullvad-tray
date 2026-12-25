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
use proto::management_interface::error_state;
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
    let mut active_error_notification: Option<u32> = None;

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
        if matches!(
            plan_tunnel_notification(&snapshot, false),
            TunnelNotification::ClearError
        ) && let Some(id) = active_error_notification.take()
        {
            notify::close(id).await;
        }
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
                            let Some((effect, tunnel_notif)) = handle
                                .update(|t| {
                                    let eff = apply_daemon_event(&mut t.state, daemon_ev);
                                    let notif = if cfg.notifications
                                        && matches!(eff, EventEffect::TunnelStateChanged)
                                    {
                                        Some(plan_tunnel_notification(
                                            &t.state,
                                            cfg.notify_state_changes,
                                        ))
                                    } else {
                                        None
                                    };
                                    (eff, notif)
                                })
                                .await
                            else {
                                break 'outer;
                            };

                            match effect {
                                EventEffect::DeviceChanged => {
                                    let _ = cmd_tx.send(Command::RefreshAccountData);
                                }
                                EventEffect::LeakDetected(info) if cfg.notifications => {
                                    notify::send(
                                        "Mullvad Potential Leak",
                                        &info,
                                        "security-low",
                                        Urgency::Critical,
                                    ).await;
                                }
                                EventEffect::TunnelStateChanged => {
                                    if let Some(plan) = tunnel_notif {
                                        apply_tunnel_notification(
                                            plan,
                                            &mut active_error_notification,
                                        )
                                        .await;
                                    }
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

    if let Some(id) = active_error_notification.take() {
        notify::close(id).await;
    }
    handle.shutdown().await;
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TunnelNotification {
    /// Dismiss any active error notification without showing a new popup.
    ClearError,
    /// Show (or replace) a tunnel error notification.
    ShowError { body: String, urgency: Urgency },
    /// Dismiss any active error notification and show a routine state-change notice.
    ShowStateChange {
        summary: &'static str,
        body: String,
        icon: &'static str,
    },
}

fn plan_tunnel_notification(state: &AppState, notify_state_changes: bool) -> TunnelNotification {
    match state.status_kind() {
        TrayStatusKind::Error => {
            let Some(err) = state.error_state() else {
                return TunnelNotification::ClearError;
            };
            if err.blocking_error.is_some() {
                TunnelNotification::ShowError {
                    body: state.status_headline(),
                    urgency: Urgency::Critical,
                }
            } else if err.cause == error_state::Cause::IsOffline as i32 {
                // Expected transient state during sleep/wake or network switch:
                // traffic is safely blocked and the daemon reconnects automatically.
                TunnelNotification::ClearError
            } else {
                TunnelNotification::ShowError {
                    body: state.status_headline(),
                    urgency: Urgency::Normal,
                }
            }
        }
        TrayStatusKind::Connected if notify_state_changes => TunnelNotification::ShowStateChange {
            summary: "Mullvad Connected",
            body: state.status_headline(),
            icon: "network-vpn",
        },
        TrayStatusKind::Disconnected | TrayStatusKind::Blocked if notify_state_changes => {
            TunnelNotification::ShowStateChange {
                summary: "Mullvad Disconnected",
                body: state.status_headline(),
                icon: "network-offline",
            }
        }
        _ => TunnelNotification::ClearError,
    }
}

async fn apply_tunnel_notification(
    plan: TunnelNotification,
    active_error_notification: &mut Option<u32>,
) {
    match plan {
        TunnelNotification::ClearError => {
            if let Some(id) = active_error_notification.take() {
                notify::close(id).await;
            }
        }
        TunnelNotification::ShowError { body, urgency } => {
            let replaces_id = active_error_notification.unwrap_or(0);
            *active_error_notification = notify::send_replacing(
                replaces_id,
                "Mullvad Tunnel Error",
                &body,
                "dialog-error",
                urgency,
            )
            .await;
        }
        TunnelNotification::ShowStateChange {
            summary,
            body,
            icon,
        } => {
            if let Some(id) = active_error_notification.take() {
                notify::close(id).await;
            }
            notify::send(summary, &body, icon, Urgency::Low).await;
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::management_interface::{ErrorState, TunnelState, tunnel_state};

    fn state_with_error(cause: error_state::Cause, blocking_failed: bool) -> AppState {
        AppState {
            daemon_connected: true,
            tunnel_state: Some(TunnelState {
                state: Some(tunnel_state::State::Error(tunnel_state::Error {
                    error_state: Some(ErrorState {
                        cause: cause as i32,
                        blocking_error: blocking_failed
                            .then(error_state::FirewallPolicyError::default),
                        ..Default::default()
                    }),
                })),
            }),
            ..Default::default()
        }
    }

    #[test]
    fn suppresses_is_offline_notification_when_blocking_succeeded() {
        let st = state_with_error(error_state::Cause::IsOffline, false);
        assert_eq!(
            plan_tunnel_notification(&st, false),
            TunnelNotification::ClearError
        );
        assert_eq!(
            plan_tunnel_notification(&st, true),
            TunnelNotification::ClearError
        );
    }

    #[test]
    fn notifies_critically_when_blocking_failed_even_if_offline() {
        let st = state_with_error(error_state::Cause::IsOffline, true);
        assert_eq!(
            plan_tunnel_notification(&st, false),
            TunnelNotification::ShowError {
                body: "✖ Error — Device is offline (failed to block traffic)".into(),
                urgency: Urgency::Critical,
            }
        );
    }

    #[test]
    fn non_blocking_tunnel_errors_use_normal_urgency() {
        let st = state_with_error(error_state::Cause::AuthFailed, false);
        assert_eq!(
            plan_tunnel_notification(&st, false),
            TunnelNotification::ShowError {
                body: "✖ Error — Authentication failed".into(),
                urgency: Urgency::Normal,
            }
        );
    }

    #[test]
    fn recovery_clears_active_error_notification() {
        let connected = AppState {
            daemon_connected: true,
            tunnel_state: Some(TunnelState {
                state: Some(tunnel_state::State::Connected(
                    tunnel_state::Connected::default(),
                )),
            }),
            ..Default::default()
        };
        assert_eq!(
            plan_tunnel_notification(&connected, false),
            TunnelNotification::ClearError
        );
        assert!(matches!(
            plan_tunnel_notification(&connected, true),
            TunnelNotification::ShowStateChange {
                summary: "Mullvad Connected",
                ..
            }
        ));
    }
}
