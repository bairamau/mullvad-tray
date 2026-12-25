use crate::proto::management_interface::{
    self as pb, DaitaSettings, DefaultDnsOptions, DnsOptions, GeographicLocationConstraint,
    LocationConstraint, NormalRelaySettings, Ownership, QuantumResistantState,
    RelaySettings, WireguardConstraints, daemon_event, dns_options, location_constraint,
    management_service_client::ManagementServiceClient, obfuscation_settings,
    quantum_resistant_state, relay_settings,
};
use crate::state::AppState;
use hyper_util::rt::TokioIo;
use std::path::PathBuf;
use std::time::Duration;
use tokio::net::UnixStream;
use tonic::transport::{Channel, Endpoint, Uri};
use tower::service_fn;

pub type RpcClient = ManagementServiceClient<Channel>;

#[derive(Debug, Clone)]
pub enum Command {
    Connect,
    Disconnect,
    Reconnect,
    ToggleConnect,
    SelectLocation(LocationTarget),
    SetOwnership(Ownership),
    SetAutoConnect(bool),
    SetAllowLan(bool),
    SetLockdownMode(bool),
    SetEnableIpv6(bool),
    SetQuantumResistant(bool),
    SetMultihop(bool),
    SetDaita(bool),
    SetObfuscation(obfuscation_settings::SelectedObfuscation),
    SetDefaultDns(DefaultDnsOptions),
    SetCustomDns(Vec<String>),
    RotateWireguardKey,
    RefreshSplitTunnel,
    RemoveSplitTunnelPids(Vec<i32>),
    ClearSplitTunnel,
    LaunchExcluded { command: String, args: Vec<String> },
    CopyToClipboard(String),
    ExtendSubscription { activation_token: Option<String> },
    RefreshAccountData,
    Quit,
}

#[derive(Debug, Clone)]
pub enum LocationTarget {
    Geo {
        country: String,
        city: Option<String>,
        hostname: Option<String>,
    },
    CustomList(String),
}

pub async fn connect_rpc(socket_path: &str) -> Result<RpcClient, String> {
    let path = PathBuf::from(socket_path);
    let channel = Endpoint::try_from("http://[::]:50051")
        .map_err(|e| e.to_string())?
        .connect_timeout(Duration::from_secs(5))
        .connect_with_connector(service_fn(move |_: Uri| {
            let path = path.clone();
            async move {
                let stream = UnixStream::connect(path).await?;
                Ok::<_, std::io::Error>(TokioIo::new(stream))
            }
        }))
        .await
        .map_err(|e| format!("failed to connect to {socket_path}: {e}"))?;

    Ok(ManagementServiceClient::new(channel))
}

/// Fetches a full snapshot of tunnel state, settings, relays, device, account expiry, and excluded PIDs.
pub async fn fetch_snapshot(client: &mut RpcClient) -> Result<AppState, String> {
    let mut state = AppState {
        daemon_connected: true,
        ..Default::default()
    };

    if let Ok(resp) = client.get_current_version(()).await {
        state.daemon_version = Some(resp.into_inner());
    }
    if let Ok(resp) = client.get_version_info(()).await {
        state.suggested_upgrade = resp
            .into_inner()
            .suggested_upgrade
            .map(|u| u.version)
            .filter(|v| !v.is_empty());
    }
    state.tunnel_state = Some(
        client
            .get_tunnel_state(())
            .await
            .map_err(|e| format!("get_tunnel_state: {e}"))?
            .into_inner(),
    );
    state.settings = Some(
        client
            .get_settings(())
            .await
            .map_err(|e| format!("get_settings: {e}"))?
            .into_inner(),
    );
    state.relay_list = Some(
        client
            .get_relay_locations(())
            .await
            .map_err(|e| format!("get_relay_locations: {e}"))?
            .into_inner(),
    );
    if let Ok(resp) = client.get_device(()).await {
        state.apply_device_state(&resp.into_inner());
    }
    if let Some(acct) = state.account_number.clone() {
        fetch_account_expiry(client, &acct, &mut state).await;
    }
    if let Ok(pids) = fetch_split_tunnel_pids(client).await {
        state.split_tunnel_pids = pids;
    }

    Ok(state)
}

pub async fn fetch_account_expiry(client: &mut RpcClient, account_number: &str, state: &mut AppState) {
    if let Ok(resp) = client.get_account_data(account_number.to_string()).await
        && let Some(ts) = resp.into_inner().expiry
    {
        state.account_expiry_secs = Some(ts.seconds);
    }
}

pub async fn fetch_split_tunnel_pids(client: &mut RpcClient) -> Result<Vec<i32>, String> {
    let mut stream = client
        .get_split_tunnel_processes(())
        .await
        .map_err(|e| e.to_string())?
        .into_inner();
    let mut pids = Vec::new();
    while let Some(pid) = stream.message().await.map_err(|e| e.to_string())? {
        pids.push(pid);
    }
    Ok(pids)
}

pub fn apply_daemon_event(state: &mut AppState, event: pb::DaemonEvent) -> EventEffect {
    let Some(ev) = event.event else {
        return EventEffect::None;
    };
    match ev {
        daemon_event::Event::TunnelState(ts) => {
            let prev = state.status_kind();
            let prev_err = state.error_fingerprint();
            state.tunnel_state = Some(ts);
            if state.status_kind() != crate::state::TrayStatusKind::Connected {
                state.leak_warning = None;
            }
            let next = state.status_kind();
            let next_err = state.error_fingerprint();
            if prev != next || prev_err != next_err {
                EventEffect::TunnelStateChanged
            } else {
                EventEffect::Updated
            }
        }
        daemon_event::Event::Settings(s) => {
            state.settings = Some(s);
            EventEffect::Updated
        }
        daemon_event::Event::RelayList(rl) => {
            state.relay_list = Some(rl);
            EventEffect::Updated
        }
        daemon_event::Event::VersionInfo(vi) => {
            state.suggested_upgrade = vi
                .suggested_upgrade
                .map(|u| u.version)
                .filter(|v| !v.is_empty());
            EventEffect::Updated
        }
        daemon_event::Event::Device(dev_ev) => {
            if let Some(ds) = dev_ev.new_state {
                state.apply_device_state(&ds);
            }
            EventEffect::DeviceChanged
        }
        daemon_event::Event::LeakInfo(leak) => {
            let summary = format!("{} via {}", leak.ip_addrs.join(", "), leak.interface);
            state.leak_warning = Some(summary.clone());
            EventEffect::LeakDetected(summary)
        }
        _ => EventEffect::None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventEffect {
    None,
    Updated,
    TunnelStateChanged,
    DeviceChanged,
    LeakDetected(String),
}

pub async fn execute_command(
    client: &mut RpcClient,
    state: &AppState,
    cmd: Command,
) -> Result<(), String> {
    match cmd {
        Command::Connect => {
            client.connect_tunnel(()).await.map_err(err_str)?;
        }
        Command::Disconnect => {
            client
                .disconnect_tunnel("mullvad-tray".to_string())
                .await
                .map_err(err_str)?;
        }
        Command::Reconnect => {
            client.reconnect_tunnel(()).await.map_err(err_str)?;
        }
        Command::ToggleConnect => {
            if state.is_connected_or_connecting() {
                client
                    .disconnect_tunnel("mullvad-tray".to_string())
                    .await
                    .map_err(err_str)?;
            } else {
                client.connect_tunnel(()).await.map_err(err_str)?;
            }
        }
        Command::SelectLocation(target) => {
            let mut normal = clone_or_default_normal_settings(state);
            normal.location = Some(match target {
                LocationTarget::Geo {
                    country,
                    city,
                    hostname,
                } => LocationConstraint {
                    r#type: Some(location_constraint::Type::Location(
                        GeographicLocationConstraint {
                            country,
                            city,
                            hostname,
                        },
                    )),
                },
                LocationTarget::CustomList(id) => LocationConstraint {
                    r#type: Some(location_constraint::Type::CustomList(id)),
                },
            });
            let rs = RelaySettings {
                endpoint: Some(relay_settings::Endpoint::Normal(normal)),
            };
            client.set_relay_settings(rs).await.map_err(err_str)?;
        }
        Command::SetOwnership(ownership) => {
            let mut normal = clone_or_default_normal_settings(state);
            normal.ownership = ownership as i32;
            let rs = RelaySettings {
                endpoint: Some(relay_settings::Endpoint::Normal(normal)),
            };
            client.set_relay_settings(rs).await.map_err(err_str)?;
        }
        Command::SetMultihop(enabled) => {
            let mut normal = clone_or_default_normal_settings(state);
            let mut wg = normal.wireguard_constraints.unwrap_or_default();
            wg.use_multihop = enabled;
            normal.wireguard_constraints = Some(wg);
            let rs = RelaySettings {
                endpoint: Some(relay_settings::Endpoint::Normal(normal)),
            };
            client.set_relay_settings(rs).await.map_err(err_str)?;
        }
        Command::SetAutoConnect(v) => {
            client.set_auto_connect(v).await.map_err(err_str)?;
        }
        Command::SetAllowLan(v) => {
            client.set_allow_lan(v).await.map_err(err_str)?;
        }
        Command::SetLockdownMode(v) => {
            client.set_lockdown_mode(v).await.map_err(err_str)?;
        }
        Command::SetEnableIpv6(v) => {
            client.set_enable_ipv6(v).await.map_err(err_str)?;
        }
        Command::SetQuantumResistant(enabled) => {
            let q = QuantumResistantState {
                state: if enabled {
                    quantum_resistant_state::State::On as i32
                } else {
                    quantum_resistant_state::State::Off as i32
                },
            };
            client
                .set_quantum_resistant_tunnel(q)
                .await
                .map_err(err_str)?;
        }
        Command::SetDaita(enabled) => {
            let direct_only = state
                .settings
                .as_ref()
                .and_then(|s| s.tunnel_options.as_ref())
                .and_then(|t| t.daita.as_ref())
                .map(|d| d.direct_only)
                .unwrap_or(false);
            client
                .set_daita_settings(DaitaSettings {
                    enabled,
                    direct_only,
                })
                .await
                .map_err(err_str)?;
        }
        Command::SetObfuscation(mode) => {
            let mut obfs = state
                .settings
                .as_ref()
                .and_then(|s| s.obfuscation_settings)
                .unwrap_or_default();
            obfs.selected_obfuscation = mode as i32;
            client
                .set_obfuscation_settings(obfs)
                .await
                .map_err(err_str)?;
        }
        Command::SetDefaultDns(default_opts) => {
            let existing_custom = state
                .dns_options()
                .and_then(|d| d.custom_options.clone())
                .unwrap_or_default();
            client
                .set_dns_options(DnsOptions {
                    state: dns_options::DnsState::Default as i32,
                    default_options: Some(default_opts),
                    custom_options: Some(existing_custom),
                })
                .await
                .map_err(err_str)?;
        }
        Command::SetCustomDns(addresses) => {
            let existing_default = state
                .dns_options()
                .and_then(|d| d.default_options)
                .unwrap_or_default();
            client
                .set_dns_options(DnsOptions {
                    state: dns_options::DnsState::Custom as i32,
                    default_options: Some(existing_default),
                    custom_options: Some(pb::CustomDnsOptions { addresses }),
                })
                .await
                .map_err(err_str)?;
        }
        Command::RotateWireguardKey => {
            client.rotate_wireguard_key(()).await.map_err(err_str)?;
        }
        Command::RemoveSplitTunnelPids(pids) => {
            for pid in pids {
                let _ = client.remove_split_tunnel_process(pid).await;
            }
        }
        Command::ClearSplitTunnel => {
            client
                .clear_split_tunnel_processes(())
                .await
                .map_err(err_str)?;
        }
        Command::LaunchExcluded { command, args } => {
            let mut cmd = tokio::process::Command::new("mullvad-exclude");
            cmd.arg(&command).args(&args);
            cmd.stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            cmd.spawn()
                .map_err(|e| format!("failed to launch 'mullvad-exclude {command}': {e}"))?;
        }
        Command::CopyToClipboard(text) => {
            copy_clipboard(&text).await;
        }
        Command::ExtendSubscription { activation_token } => {
            let url = match client.get_www_auth_token(()).await {
                Ok(resp) => {
                    let token = resp.into_inner();
                    if token.is_empty() {
                        "https://mullvad.net/account/".to_string()
                    } else {
                        format!("https://mullvad.net/account/?token={token}")
                    }
                }
                Err(_) => "https://mullvad.net/account/".to_string(),
            };
            open_url(&url, activation_token.as_deref())?;
        }
        Command::RefreshSplitTunnel | Command::RefreshAccountData | Command::Quit => {}
    }
    Ok(())
}

fn clone_or_default_normal_settings(state: &AppState) -> NormalRelaySettings {
    state
        .normal_relay_settings()
        .cloned()
        .unwrap_or_else(|| NormalRelaySettings {
            location: None,
            providers: Vec::new(),
            wireguard_constraints: Some(WireguardConstraints::default()),
            ownership: Ownership::Any as i32,
        })
}

async fn copy_clipboard(text: &str) {
    // Try Wayland wl-copy, then KDE klipper via qdbus/xclip as fallback.
    let candidates: &[(&str, &[&str])] = &[
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--input"]),
    ];
    for (bin, args) in candidates {
        if let Ok(mut child) = tokio::process::Command::new(bin)
            .args(*args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                use tokio::io::AsyncWriteExt;
                let _ = stdin.write_all(text.as_bytes()).await;
            }
            let _ = child.wait().await;
            return;
        }
    }
}

fn open_url(url: &str, activation_token: Option<&str>) -> Result<(), String> {
    let mut cmd = tokio::process::Command::new("xdg-open");
    cmd.arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if let Some(token) = activation_token {
        cmd.env("XDG_ACTIVATION_TOKEN", token);
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("failed to open browser via xdg-open: {e}"))
}

fn err_str(status: tonic::Status) -> String {
    format!("{}: {}", status.code(), status.message())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::management_interface::{ErrorState, TunnelState, error_state, tunnel_state};

    fn error_event(cause: error_state::Cause, blocking_failed: bool) -> pb::DaemonEvent {
        pb::DaemonEvent {
            event: Some(daemon_event::Event::TunnelState(TunnelState {
                state: Some(tunnel_state::State::Error(tunnel_state::Error {
                    error_state: Some(ErrorState {
                        cause: cause as i32,
                        blocking_error: blocking_failed
                            .then(error_state::FirewallPolicyError::default),
                        ..Default::default()
                    }),
                })),
            })),
        }
    }

    #[test]
    fn emits_tunnel_state_changed_when_error_cause_changes() {
        let mut st = AppState {
            daemon_connected: true,
            ..Default::default()
        };

        assert_eq!(
            apply_daemon_event(&mut st, error_event(error_state::Cause::IsOffline, false)),
            EventEffect::TunnelStateChanged
        );
        assert_eq!(
            apply_daemon_event(&mut st, error_event(error_state::Cause::IsOffline, false)),
            EventEffect::Updated
        );
        assert_eq!(
            apply_daemon_event(&mut st, error_event(error_state::Cause::AuthFailed, false)),
            EventEffect::TunnelStateChanged
        );
        assert_eq!(
            apply_daemon_event(&mut st, error_event(error_state::Cause::AuthFailed, true)),
            EventEffect::TunnelStateChanged
        );
    }
}
