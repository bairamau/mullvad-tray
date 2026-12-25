use crate::proto::management_interface::{
    self as pb, DnsOptions, FeatureIndicator, GeoIpLocation, Ownership, RelayList, Settings,
    TunnelState, device_state, dns_options, error_state, location_constraint, obfuscation_settings,
    quantum_resistant_state, relay_settings, tunnel_state,
};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayStatusKind {
    DaemonOffline,
    Disconnected,
    Connecting,
    Connected,
    Disconnecting,
    Blocked,
    Error,
}

#[derive(Debug, Clone, Default)]
pub struct AppState {
    pub daemon_connected: bool,
    pub daemon_version: Option<String>,
    pub suggested_upgrade: Option<String>,
    pub tunnel_state: Option<TunnelState>,
    pub settings: Option<Settings>,
    pub relay_list: Option<RelayList>,
    pub device_name: Option<String>,
    pub account_number: Option<String>,
    pub account_expiry_secs: Option<i64>,
    pub logged_in: bool,
    pub split_tunnel_pids: Vec<i32>,
    pub leak_warning: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExcludedGroup {
    pub name: String,
    pub pids: Vec<i32>,
}

impl AppState {
    pub fn status_kind(&self) -> TrayStatusKind {
        if !self.daemon_connected {
            return TrayStatusKind::DaemonOffline;
        }
        if self.leak_warning.is_some() {
            return TrayStatusKind::Error;
        }
        match self.tunnel_state.as_ref().and_then(|t| t.state.as_ref()) {
            Some(tunnel_state::State::Connected(_)) => TrayStatusKind::Connected,
            Some(tunnel_state::State::Connecting(_)) => TrayStatusKind::Connecting,
            Some(tunnel_state::State::Disconnecting(_)) => TrayStatusKind::Disconnecting,
            Some(tunnel_state::State::Disconnected(d)) => {
                if d.locked_down {
                    TrayStatusKind::Blocked
                } else {
                    TrayStatusKind::Disconnected
                }
            }
            Some(tunnel_state::State::Error(_)) => TrayStatusKind::Error,
            None => TrayStatusKind::Disconnected,
        }
    }

    pub fn is_connected_or_connecting(&self) -> bool {
        matches!(
            self.status_kind(),
            TrayStatusKind::Connected | TrayStatusKind::Connecting
        )
    }

    pub fn error_state(&self) -> Option<&pb::ErrorState> {
        match self.tunnel_state.as_ref()?.state.as_ref()? {
            tunnel_state::State::Error(e) => e.error_state.as_ref(),
            _ => None,
        }
    }

    /// Distinguishes distinct tunnel error causes and whether firewall blocking failed.
    pub fn error_fingerprint(&self) -> Option<(i32, bool)> {
        self.error_state()
            .map(|e| (e.cause, e.blocking_error.is_some()))
    }

    pub fn current_location(&self) -> Option<&GeoIpLocation> {
        match self.tunnel_state.as_ref()?.state.as_ref()? {
            tunnel_state::State::Connected(c) => c.relay_info.as_ref()?.location.as_ref(),
            tunnel_state::State::Connecting(c) => c.relay_info.as_ref()?.location.as_ref(),
            tunnel_state::State::Disconnected(d) => d.disconnected_location.as_ref(),
            _ => None,
        }
    }

    pub fn current_interface(&self) -> Option<&str> {
        let info = match self.tunnel_state.as_ref()?.state.as_ref()? {
            tunnel_state::State::Connected(c) => c.relay_info.as_ref()?,
            tunnel_state::State::Connecting(c) => c.relay_info.as_ref()?,
            _ => return None,
        };
        info.tunnel_endpoint
            .as_ref()?
            .tunnel_metadata
            .as_ref()
            .map(|m| m.tunnel_interface.as_str())
            .filter(|s| !s.is_empty())
    }

    pub fn current_exit_ips(&self) -> (Option<&str>, Option<&str>) {
        match self.current_location() {
            Some(loc) => (loc.ipv4.as_deref(), loc.ipv6.as_deref()),
            None => (None, None),
        }
    }

    pub fn status_headline(&self) -> String {
        if !self.daemon_connected {
            return "Mullvad daemon offline (reconnecting…)".into();
        }
        if let Some(leak) = &self.leak_warning {
            return format!("⚠ Potential leak: {leak}");
        }
        match self.tunnel_state.as_ref().and_then(|t| t.state.as_ref()) {
            Some(tunnel_state::State::Connected(c)) => {
                let loc = c
                    .relay_info
                    .as_ref()
                    .and_then(|r| r.location.as_ref())
                    .map(format_location_short)
                    .unwrap_or_else(|| "VPN".into());
                format!("● Connected — {loc}")
            }
            Some(tunnel_state::State::Connecting(c)) => {
                let loc = c
                    .relay_info
                    .as_ref()
                    .and_then(|r| r.location.as_ref())
                    .map(format_location_short)
                    .unwrap_or_else(|| "relay".into());
                format!("◐ Connecting — {loc}")
            }
            Some(tunnel_state::State::Disconnecting(_)) => "◐ Disconnecting…".into(),
            Some(tunnel_state::State::Disconnected(d)) => {
                if d.locked_down {
                    "■ Disconnected (Lockdown active — traffic blocked)".into()
                } else {
                    "○ Disconnected".into()
                }
            }
            Some(tunnel_state::State::Error(e)) => {
                let cause = e
                    .error_state
                    .as_ref()
                    .map(format_error_cause)
                    .unwrap_or("Unknown error");
                if e.error_state
                    .as_ref()
                    .is_some_and(|es| es.blocking_error.is_some())
                {
                    format!("✖ Error — {cause} (failed to block traffic)")
                } else {
                    format!("✖ Error — {cause}")
                }
            }
            None => "○ Disconnected".into(),
        }
    }

    pub fn ip_summary_line(&self) -> Option<String> {
        let (v4, v6) = self.current_exit_ips();
        let mut parts = Vec::new();
        if let Some(ip4) = v4 {
            parts.push(ip4.to_string());
        }
        if let Some(ip6) = v6 {
            parts.push(ip6.to_string());
        }
        if parts.is_empty() {
            return None;
        }
        let mut line = format!("IP: {}", parts.join(" · "));
        if let Some(iface) = self.current_interface() {
            line.push_str(&format!(" ({iface})"));
        }
        Some(line)
    }

    pub fn active_features_line(&self) -> Option<String> {
        let indicators = match self.tunnel_state.as_ref()?.state.as_ref()? {
            tunnel_state::State::Connected(c) => c.feature_indicators.as_ref()?,
            tunnel_state::State::Connecting(c) => c.feature_indicators.as_ref()?,
            _ => return None,
        };
        if indicators.active_features.is_empty() {
            return None;
        }
        let names: Vec<&'static str> = indicators
            .active_features
            .iter()
            .filter_map(|&raw| FeatureIndicator::try_from(raw).ok())
            .map(format_feature_indicator)
            .collect();
        if names.is_empty() {
            None
        } else {
            Some(names.join(" · "))
        }
    }

    pub fn days_left(&self) -> Option<i64> {
        let expiry = self.account_expiry_secs?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
        Some(days_remaining(now, expiry))
    }

    pub fn account_summary_line(&self, low_warning_days: i64) -> String {
        if !self.daemon_connected {
            return "Account: unavailable".into();
        }
        if !self.logged_in {
            return "Account: not logged in".into();
        }
        let time_part = match self.account_expiry_secs {
            Some(expiry) => {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                let days = days_remaining(now, expiry);
                let date = format_unix_date(expiry);
                if days <= 0 {
                    format!("⚠ Expired ({date})")
                } else if days <= low_warning_days {
                    format!("⚠ {days} day{} left ({date})", plural(days))
                } else {
                    format!("{days} days left ({date})")
                }
            }
            None => "expiry unknown".into(),
        };
        match &self.device_name {
            Some(dev) if !dev.is_empty() => {
                format!("Account: {time_part} · {}", title_case_words(dev))
            }
            _ => format!("Account: {time_part}"),
        }
    }

    pub fn tooltip_title(&self) -> String {
        match self.status_kind() {
            TrayStatusKind::DaemonOffline => "Mullvad · Daemon Offline".into(),
            TrayStatusKind::Disconnected => "Mullvad · Disconnected".into(),
            TrayStatusKind::Blocked => "Mullvad · Blocked (Lockdown)".into(),
            TrayStatusKind::Connecting => "Mullvad · Connecting…".into(),
            TrayStatusKind::Disconnecting => "Mullvad · Disconnecting…".into(),
            TrayStatusKind::Connected => "Mullvad · Connected".into(),
            TrayStatusKind::Error => "Mullvad · Error".into(),
        }
    }

    pub fn tooltip_body(&self, low_warning_days: i64) -> String {
        let mut lines = Vec::new();
        if let Some(loc) = self.current_location() {
            let place = format_location_short(loc);
            if let Some(entry) = &loc.entry_hostname {
                lines.push(format!("{entry} → {place}"));
            } else {
                lines.push(place);
            }
        } else if !self.daemon_connected {
            lines.push("Waiting for mullvad-daemon…".into());
        }
        if let Some(ip_line) = self.ip_summary_line() {
            lines.push(ip_line);
        }
        if self.logged_in {
            lines.push(self.account_summary_line(low_warning_days));
        }
        if let Some(feat) = self.active_features_line() {
            lines.push(feat);
        }
        if let Some(upgrade) = &self.suggested_upgrade {
            lines.push(format!("Update available: {upgrade}"));
        }
        lines.join("\n")
    }

    pub fn apply_device_state(&mut self, ds: &pb::DeviceState) {
        let logged_in = ds.state == device_state::State::LoggedIn as i32;
        self.logged_in = logged_in;
        if logged_in && let Some(ad) = &ds.device {
            self.account_number = Some(ad.account_number.clone());
            self.device_name = ad.device.as_ref().map(|d| d.name.clone());
        } else {
            self.account_number = None;
            self.device_name = None;
            self.account_expiry_secs = None;
        }
    }

    pub fn normal_relay_settings(&self) -> Option<&pb::NormalRelaySettings> {
        match self
            .settings
            .as_ref()?
            .relay_settings
            .as_ref()?
            .endpoint
            .as_ref()?
        {
            relay_settings::Endpoint::Normal(n) => Some(n),
            relay_settings::Endpoint::Custom(_) => None,
        }
    }

    pub fn selected_ownership(&self) -> Ownership {
        self.normal_relay_settings()
            .and_then(|n| Ownership::try_from(n.ownership).ok())
            .unwrap_or(Ownership::Any)
    }

    pub fn selected_location_constraint(&self) -> Option<&pb::LocationConstraint> {
        self.normal_relay_settings()?.location.as_ref()
    }

    pub fn selected_geo_location(&self) -> Option<&pb::GeographicLocationConstraint> {
        match self.selected_location_constraint()?.r#type.as_ref()? {
            location_constraint::Type::Location(g) => Some(g),
            location_constraint::Type::CustomList(_) => None,
        }
    }

    pub fn selected_custom_list_id(&self) -> Option<&str> {
        match self.selected_location_constraint()?.r#type.as_ref()? {
            location_constraint::Type::CustomList(id) => Some(id.as_str()),
            location_constraint::Type::Location(_) => None,
        }
    }

    pub fn dns_options(&self) -> Option<&DnsOptions> {
        self.settings
            .as_ref()?
            .tunnel_options
            .as_ref()?
            .dns_options
            .as_ref()
    }

    pub fn is_custom_dns(&self) -> bool {
        self.dns_options()
            .map(|d| d.state == dns_options::DnsState::Custom as i32)
            .unwrap_or(false)
    }

    pub fn custom_dns_addresses(&self) -> &[String] {
        self.dns_options()
            .and_then(|d| d.custom_options.as_ref())
            .map(|c| c.addresses.as_slice())
            .unwrap_or(&[])
    }

    pub fn is_quantum_resistant(&self) -> bool {
        self.settings
            .as_ref()
            .and_then(|s| s.tunnel_options.as_ref())
            .and_then(|t| t.quantum_resistant.as_ref())
            .map(|q| q.state == quantum_resistant_state::State::On as i32)
            .unwrap_or(false)
    }

    pub fn is_ipv6_enabled(&self) -> bool {
        self.settings
            .as_ref()
            .and_then(|s| s.tunnel_options.as_ref())
            .map(|t| t.enable_ipv6)
            .unwrap_or(false)
    }

    pub fn is_daita_enabled(&self) -> bool {
        self.settings
            .as_ref()
            .and_then(|s| s.tunnel_options.as_ref())
            .and_then(|t| t.daita.as_ref())
            .map(|d| d.enabled)
            .unwrap_or(false)
    }

    pub fn is_multihop_enabled(&self) -> bool {
        self.normal_relay_settings()
            .and_then(|n| n.wireguard_constraints.as_ref())
            .map(|w| w.use_multihop)
            .unwrap_or(false)
    }

    pub fn selected_obfuscation(&self) -> obfuscation_settings::SelectedObfuscation {
        self.settings
            .as_ref()
            .and_then(|s| s.obfuscation_settings.as_ref())
            .and_then(|o| obfuscation_settings::SelectedObfuscation::try_from(o.selected_obfuscation).ok())
            .unwrap_or(obfuscation_settings::SelectedObfuscation::Auto)
    }

    pub fn grouped_excluded_processes(&self) -> Vec<ExcludedGroup> {
        group_pids_by_comm(&self.split_tunnel_pids)
    }
}

pub fn format_location_short(loc: &GeoIpLocation) -> String {
    let mut base = match &loc.city {
        Some(city) if !city.is_empty() => format!("{city}, {}", loc.country),
        _ => loc.country.clone(),
    };
    if let Some(host) = &loc.hostname
        && !host.is_empty()
    {
        base.push_str(&format!(" ({host})"));
    }
    base
}

pub fn format_feature_indicator(fi: FeatureIndicator) -> &'static str {
    match fi {
        FeatureIndicator::QuantumResistance => "PQ",
        FeatureIndicator::Multihop => "Multihop",
        FeatureIndicator::SplitTunneling => "Split Tunnel",
        FeatureIndicator::LockdownMode => "Lockdown",
        FeatureIndicator::WireguardPort => "WG Port",
        FeatureIndicator::Udp2Tcp => "UDP2TCP",
        FeatureIndicator::Shadowsocks => "Shadowsocks",
        FeatureIndicator::Quic => "QUIC",
        FeatureIndicator::Lwo => "LWO",
        FeatureIndicator::LanSharing => "LAN",
        FeatureIndicator::DnsContentBlockers => "DNS Blocker",
        FeatureIndicator::CustomDns => "Custom DNS",
        FeatureIndicator::ServerIpOverride => "IP Override",
        FeatureIndicator::CustomMtu => "Custom MTU",
        FeatureIndicator::Daita => "DAITA",
        FeatureIndicator::DaitaMultihop => "DAITA Multihop",
    }
}

pub fn format_error_cause(err: &pb::ErrorState) -> &'static str {
    match error_state::Cause::try_from(err.cause) {
        Ok(error_state::Cause::AuthFailed) => "Authentication failed",
        Ok(error_state::Cause::Ipv6Unavailable) => "IPv6 unavailable",
        Ok(error_state::Cause::SetFirewallPolicyError) => "Firewall policy error",
        Ok(error_state::Cause::SetDnsError) => "Failed to set DNS",
        Ok(error_state::Cause::StartTunnelError) => "Failed to start tunnel",
        Ok(error_state::Cause::CreateTunnelDevice) => "Failed to create tunnel device",
        Ok(error_state::Cause::TunnelParameterError) => "No matching relay",
        Ok(error_state::Cause::IsOffline) => "Device is offline",
        Ok(error_state::Cause::SplitTunnelError) => "Split tunnel error",
        _ => "Tunnel error",
    }
}

/// Computes whole days remaining until `expiry_secs`, rounding down when positive.
pub fn days_remaining(now_secs: i64, expiry_secs: i64) -> i64 {
    let diff = expiry_secs - now_secs;
    if diff <= 0 {
        0
    } else {
        diff / 86_400
    }
}

/// Formats a Unix timestamp (seconds) as `YYYY-MM-DD` (UTC) using Howard Hinnant's algorithm.
pub fn format_unix_date(unix_secs: i64) -> String {
    let z = unix_secs.div_euclid(86_400) + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!("{year:04}-{m:02}-{d:02}")
}

fn plural(n: i64) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn title_case_words(s: &str) -> String {
    s.split_whitespace()
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Groups Linux PIDs by their `/proc/<pid>/comm` process name, skipping exited processes.
pub fn group_pids_by_comm(pids: &[i32]) -> Vec<ExcludedGroup> {
    let mut groups: BTreeMap<String, Vec<i32>> = BTreeMap::new();
    for &pid in pids {
        if let Ok(raw) = std::fs::read_to_string(format!("/proc/{pid}/comm")) {
            let name = raw.trim().to_string();
            if !name.is_empty() {
                groups.entry(name).or_default().push(pid);
            }
        }
    }
    groups
        .into_iter()
        .map(|(name, pids)| ExcludedGroup { name, pids })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_known_unix_dates() {
        assert_eq!(format_unix_date(0), "1970-01-01");
        assert_eq!(format_unix_date(1_709_164_800), "2024-02-29"); // leap day
        assert_eq!(format_unix_date(1_801_396_048), "2027-01-31");
    }

    #[test]
    fn calculates_days_remaining() {
        assert_eq!(days_remaining(1000, 1000), 0);
        assert_eq!(days_remaining(2000, 1000), 0);
        assert_eq!(days_remaining(0, 86_400 * 44 + 3600), 44);
    }

    #[test]
    fn formats_account_summary_with_warning() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let mut st = AppState {
            daemon_connected: true,
            logged_in: true,
            device_name: Some("Grown Poodle".into()),
            account_expiry_secs: Some(now + 5 * 86_400 + 3600),
            ..Default::default()
        };
        let line = st.account_summary_line(7);
        assert!(line.contains("⚠ 5 days left"), "got: {line}");
        assert!(line.contains("Grown Poodle"));

        st.account_expiry_secs = Some(now + 44 * 86_400 + 3600);
        let line_ok = st.account_summary_line(7);
        assert!(!line_ok.contains('⚠'));
        assert!(line_ok.contains("44 days left"));
    }
}
