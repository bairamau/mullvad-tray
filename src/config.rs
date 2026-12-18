use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_SOCKET_PATH: &str = "/var/run/mullvad-vpn";

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    /// Path to Mullvad daemon's Unix domain socket.
    pub socket_path: String,
    /// Send desktop notifications on errors, leaks, and low account time.
    pub notifications: bool,
    /// Also notify on routine connect/disconnect transitions.
    pub notify_state_changes: bool,
    /// Warn when remaining account time is at or below this many days.
    pub low_time_warning_days: i64,
    /// Use monochrome (white) Mullvad tray icons instead of colored ones.
    pub monochromatic_icon: bool,
    /// Show individual relay hostnames inside city submenus.
    pub show_individual_relays: bool,
    /// Pinned favorite locations shown at the top of the Location submenu.
    pub favorites: Vec<FavoriteLocation>,
    /// Quick-launch apps excluded from VPN via `mullvad-exclude`.
    pub split_tunnel_apps: Vec<SplitTunnelApp>,
    /// Custom DNS presets available in Settings -> DNS.
    pub dns_presets: Vec<DnsPreset>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FavoriteLocation {
    pub label: String,
    pub country: String,
    pub city: Option<String>,
    pub hostname: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SplitTunnelApp {
    pub label: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DnsPreset {
    pub label: String,
    pub addresses: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            socket_path: DEFAULT_SOCKET_PATH.to_string(),
            notifications: true,
            notify_state_changes: false,
            low_time_warning_days: 7,
            monochromatic_icon: false,
            show_individual_relays: true,
            favorites: Vec::new(),
            split_tunnel_apps: default_split_tunnel_apps(),
            dns_presets: vec![
                DnsPreset {
                    label: "Cloudflare (1.1.1.1)".into(),
                    addresses: vec!["1.1.1.1".into(), "2606:4700:4700::1111".into()],
                },
                DnsPreset {
                    label: "Cloudflare Malware Block (1.1.1.2)".into(),
                    addresses: vec!["1.1.1.2".into(), "2606:4700:4700::1112".into()],
                },
                DnsPreset {
                    label: "Quad9 (9.9.9.9)".into(),
                    addresses: vec!["9.9.9.9".into(), "2620:fe::fe".into()],
                },
            ],
        }
    }
}

fn default_split_tunnel_apps() -> Vec<SplitTunnelApp> {
    let candidates = [
        ("Steam", "steam"),
        ("Discord", "discord"),
        ("Vesktop", "vesktop"),
        ("Firefox", "firefox"),
    ];
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let paths: Vec<PathBuf> = std::env::split_paths(&path_var).collect();

    candidates
        .into_iter()
        .filter(|(_, bin)| paths.iter().any(|dir| dir.join(bin).is_file()))
        .map(|(label, bin)| SplitTunnelApp {
            label: label.to_string(),
            command: bin.to_string(),
            args: Vec::new(),
        })
        .collect()
}

pub fn config_path() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return Some(PathBuf::from(xdg).join("mullvad-tray/config.toml"));
    }
    std::env::var("HOME")
        .ok()
        .map(|home| PathBuf::from(home).join(".config/mullvad-tray/config.toml"))
}

impl Config {
    pub fn load() -> Self {
        let mut cfg = Self::load_from_disk();
        if let Ok(sock) = std::env::var("MULLVAD_SOCKET")
            && !sock.is_empty()
        {
            cfg.socket_path = sock;
        }
        cfg
    }

    fn load_from_disk() -> Self {
        let Some(path) = config_path() else {
            return Self::default();
        };
        Self::load_path(&path)
    }

    pub fn load_path(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(raw) => match toml::from_str::<Config>(&raw) {
                Ok(cfg) => cfg,
                Err(err) => {
                    eprintln!(
                        "mullvad-tray: failed to parse {}: {err}; using defaults",
                        path.display()
                    );
                    Self::default()
                }
            },
            Err(_) => Self::default(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct CliArgs {
    pub socket_override: Option<String>,
    pub no_notify: bool,
    pub print_status: bool,
}

impl CliArgs {
    pub fn parse() -> Result<Self, i32> {
        let mut args = std::env::args().skip(1);
        let mut socket_override = None;
        let mut no_notify = false;
        let mut print_status = false;

        while let Some(arg) = args.next() {
            match arg.as_str() {
                "-h" | "--help" => {
                    println!(
                        "mullvad-tray {}\nUltra-lightweight Rust system tray for Mullvad VPN\n\n\
                         USAGE:\n  mullvad-tray [OPTIONS]\n\n\
                         OPTIONS:\n  \
                         --socket <PATH>   Override Mullvad daemon Unix socket (default: {DEFAULT_SOCKET_PATH})\n  \
                         --no-notify       Disable desktop notifications\n  \
                         --status          Print current daemon snapshot to stdout and exit\n  \
                         -V, --version     Print version\n  \
                         -h, --help        Print this help",
                        env!("CARGO_PKG_VERSION")
                    );
                    return Err(0);
                }
                "-V" | "--version" => {
                    println!("mullvad-tray {}", env!("CARGO_PKG_VERSION"));
                    return Err(0);
                }
                "--socket" => {
                    let Some(val) = args.next() else {
                        eprintln!("error: --socket requires a path argument");
                        return Err(2);
                    };
                    socket_override = Some(val);
                }
                "--no-notify" => no_notify = true,
                "--status" => print_status = true,
                other => {
                    eprintln!("error: unknown argument '{other}' (try --help)");
                    return Err(2);
                }
            }
        }

        Ok(Self {
            socket_override,
            no_notify,
            print_status,
        })
    }
}
