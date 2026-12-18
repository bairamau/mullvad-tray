use crate::client::{Command, LocationTarget};
use crate::config::Config;
use crate::icons::icons_for;
use crate::proto::management_interface::{
    DefaultDnsOptions, Ownership, RelayListCountry, location_constraint, obfuscation_settings,
    recent,
};
use crate::state::{AppState, TrayStatusKind};
use ksni::menu::{CheckmarkItem, MenuItem, RadioGroup, RadioItem, StandardItem, SubMenu};
use ksni::{Category, Icon, Status, ToolTip};
use tokio::sync::mpsc::UnboundedSender;

pub struct MullvadTray {
    pub state: AppState,
    pub config: Config,
    pub cmd_tx: UnboundedSender<Command>,
}

impl MullvadTray {
    pub fn new(state: AppState, config: Config, cmd_tx: UnboundedSender<Command>) -> Self {
        Self {
            state,
            config,
            cmd_tx,
        }
    }

    fn send(&self, cmd: Command) {
        let _ = self.cmd_tx.send(cmd);
    }
}

impl ksni::Tray for MullvadTray {
    const MENU_ON_ACTIVATE: bool = true;

    fn id(&self) -> String {
        "mullvad-tray".into()
    }

    fn category(&self) -> Category {
        Category::Communications
    }

    fn title(&self) -> String {
        self.state.tooltip_title()
    }

    fn status(&self) -> Status {
        match self.state.status_kind() {
            TrayStatusKind::Error | TrayStatusKind::Blocked => Status::NeedsAttention,
            _ => Status::Active,
        }
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        let kind = self.state.status_kind();
        let low_time = self
            .state
            .days_left()
            .is_some_and(|d| d <= self.config.low_time_warning_days);
        let has_notification = matches!(kind, TrayStatusKind::Error)
            || self.state.leak_warning.is_some()
            || low_time
            || self.state.suggested_upgrade.is_some();
        icons_for(kind, self.config.monochromatic_icon, has_notification)
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            icon_name: String::new(),
            icon_pixmap: self.icon_pixmap(),
            title: self.state.tooltip_title(),
            description: self.state.tooltip_body(self.config.low_time_warning_days),
        }
    }

    fn secondary_activate(&mut self, _x: i32, _y: i32) {
        self.send(Command::ToggleConnect);
    }

    fn menu_about_to_show(&mut self) {
        self.send(Command::RefreshSplitTunnel);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let mut items: Vec<MenuItem<Self>> = Vec::new();

        // --- Status Header ---
        items.push(
            StandardItem {
                label: esc(&self.state.status_headline()),
                enabled: false,
                ..Default::default()
            }
            .into(),
        );

        if let Some(ip_line) = self.state.ip_summary_line() {
            let copy_val = match self.state.current_exit_ips() {
                (Some(v4), Some(v6)) => format!("{v4}\n{v6}"),
                (Some(v4), None) => v4.to_string(),
                (None, Some(v6)) => v6.to_string(),
                (None, None) => String::new(),
            };
            items.push(
                StandardItem {
                    label: esc(&format!("{ip_line}  [Copy]")),
                    enabled: !copy_val.is_empty(),
                    icon_name: "edit-copy".into(),
                    activate: Box::new(move |tray: &mut Self| {
                        tray.send(Command::CopyToClipboard(copy_val.clone()));
                    }),
                    ..Default::default()
                }
                .into(),
            );
        }

        if let Some(features) = self.state.active_features_line() {
            items.push(
                StandardItem {
                    label: esc(&format!("Active: {features}")),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
        }

        let acct_line = self
            .state
            .account_summary_line(self.config.low_time_warning_days);
        let can_extend = self.state.daemon_connected && self.state.logged_in;
        items.push(
            StandardItem {
                label: esc(&if can_extend {
                    format!("{acct_line}  [Extend…]")
                } else {
                    acct_line
                }),
                enabled: can_extend,
                icon_name: if can_extend {
                    "internet-web-browser".into()
                } else {
                    String::new()
                },
                activate: Box::new(|tray: &mut Self| {
                    let activation_token = ksni::current_xdg_activation_token();
                    tray.send(Command::ExtendSubscription { activation_token });
                }),
                ..Default::default()
            }
            .into(),
        );

        if let Some(upgrade) = &self.state.suggested_upgrade {
            items.push(
                StandardItem {
                    label: esc(&format!("Update available: Mullvad {upgrade}")),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
        }

        items.push(MenuItem::Separator);

        // --- Primary Actions ---
        let daemon_ok = self.state.daemon_connected;
        let is_up = self.state.is_connected_or_connecting();

        if is_up {
            items.push(
                StandardItem {
                    label: "Disconnect".into(),
                    icon_name: "network-disconnect".into(),
                    enabled: daemon_ok,
                    activate: Box::new(|tray: &mut Self| tray.send(Command::Disconnect)),
                    ..Default::default()
                }
                .into(),
            );
            items.push(
                StandardItem {
                    label: "Reconnect (Switch Relay)".into(),
                    icon_name: "view-refresh".into(),
                    enabled: daemon_ok,
                    activate: Box::new(|tray: &mut Self| tray.send(Command::Reconnect)),
                    ..Default::default()
                }
                .into(),
            );
        } else {
            items.push(
                StandardItem {
                    label: "Connect".into(),
                    icon_name: "network-connect".into(),
                    enabled: daemon_ok && self.state.logged_in,
                    activate: Box::new(|tray: &mut Self| tray.send(Command::Connect)),
                    ..Default::default()
                }
                .into(),
            );
        }

        items.push(MenuItem::Separator);

        // --- Submenus ---
        if daemon_ok {
            items.push(self.build_locations_menu());
            items.push(self.build_settings_menu());
            items.push(self.build_split_tunnel_menu());
            items.push(MenuItem::Separator);
        }

        // --- Quit ---
        items.push(
            StandardItem {
                label: "Quit Mullvad Tray".into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|tray: &mut Self| tray.send(Command::Quit)),
                ..Default::default()
            }
            .into(),
        );

        items
    }
}

impl MullvadTray {
    fn build_locations_menu(&self) -> MenuItem<Self> {
        let mut sub: Vec<MenuItem<Self>> = Vec::new();
        let ownership = self.state.selected_ownership();
        let selected_geo = self.state.selected_geo_location();
        let selected_list_id = self.state.selected_custom_list_id();

        // 1. Mullvad Custom Lists (from daemon settings)
        if let Some(lists) = self
            .state
            .settings
            .as_ref()
            .and_then(|s| s.custom_lists.as_ref())
            .map(|cl| &cl.custom_lists)
            && !lists.is_empty()
        {
            let mut list_items = Vec::new();
            for list in lists {
                let id = list.id.clone();
                let checked = selected_list_id == Some(id.as_str());
                list_items.push(
                    CheckmarkItem {
                        label: esc(&list.name),
                        checked,
                        activate: Box::new(move |tray: &mut Self| {
                            tray.send(Command::SelectLocation(LocationTarget::CustomList(
                                id.clone(),
                            )));
                        }),
                        ..Default::default()
                    }
                    .into(),
                );
            }
            sub.push(
                SubMenu {
                    label: "Custom Lists".into(),
                    submenu: list_items,
                    ..Default::default()
                }
                .into(),
            );
        }

        // 2. Pinned Favorites (from ~/.config/mullvad-tray/config.toml)
        if !self.config.favorites.is_empty() {
            let mut fav_items = Vec::new();
            for fav in &self.config.favorites {
                let target = LocationTarget::Geo {
                    country: fav.country.clone(),
                    city: fav.city.clone(),
                    hostname: fav.hostname.clone(),
                };
                fav_items.push(
                    StandardItem {
                        label: esc(&fav.label),
                        activate: Box::new(move |tray: &mut Self| {
                            tray.send(Command::SelectLocation(target.clone()));
                        }),
                        ..Default::default()
                    }
                    .into(),
                );
            }
            sub.push(
                SubMenu {
                    label: "Favorites".into(),
                    submenu: fav_items,
                    ..Default::default()
                }
                .into(),
            );
        }

        // 3. Recent Locations (from daemon settings)
        if let Some(recents) = self
            .state
            .settings
            .as_ref()
            .and_then(|s| s.recents.as_ref())
            .map(|r| &r.recents)
            && !recents.is_empty()
        {
            let mut recent_items = Vec::new();
            for rec in recents.iter().take(8) {
                if let Some(recent::Type::Singlehop(loc)) = &rec.r#type
                    && let Some(location_constraint::Type::Location(g)) = &loc.r#type
                {
                    let label = format_geo_constraint(g);
                    let target = LocationTarget::Geo {
                        country: g.country.clone(),
                        city: g.city.clone(),
                        hostname: g.hostname.clone(),
                    };
                    recent_items.push(
                        StandardItem {
                            label: esc(&label),
                            activate: Box::new(move |tray: &mut Self| {
                                tray.send(Command::SelectLocation(target.clone()));
                            }),
                            ..Default::default()
                        }
                        .into(),
                    );
                }
            }
            if !recent_items.is_empty() {
                sub.push(
                    SubMenu {
                        label: "Recent".into(),
                        submenu: recent_items,
                        ..Default::default()
                    }
                    .into(),
                );
            }
        }

        if !sub.is_empty() {
            sub.push(MenuItem::Separator);
        }

        // 4. All Countries -> Cities -> Relays
        if let Some(relay_list) = &self.state.relay_list {
            let mut countries: Vec<&RelayListCountry> = relay_list.countries.iter().collect();
            countries.sort_by(|a, b| a.name.cmp(&b.name));

            for country in countries {
                let mut city_menus: Vec<MenuItem<Self>> = Vec::new();
                let mut matching_relays_in_country = 0usize;

                let mut cities = country.cities.iter().collect::<Vec<_>>();
                cities.sort_by(|a, b| a.name.cmp(&b.name));

                for city in cities {
                    let active_relays: Vec<_> = city
                        .relays
                        .iter()
                        .filter(|r| r.active && relay_matches_ownership(r.owned, ownership))
                        .collect();

                    if active_relays.is_empty() {
                        continue;
                    }
                    matching_relays_in_country += active_relays.len();

                    let city_selected = selected_geo.is_some_and(|g| {
                        g.country == country.code
                            && g.city.as_deref() == Some(city.code.as_str())
                            && g.hostname.is_none()
                    });

                    if !self.config.show_individual_relays {
                        let c_code = country.code.clone();
                        let city_code = city.code.clone();
                        city_menus.push(
                            CheckmarkItem {
                                label: esc(&format!("{} ({})", city.name, active_relays.len())),
                                checked: city_selected,
                                activate: Box::new(move |tray: &mut Self| {
                                    tray.send(Command::SelectLocation(LocationTarget::Geo {
                                        country: c_code.clone(),
                                        city: Some(city_code.clone()),
                                        hostname: None,
                                    }));
                                }),
                                ..Default::default()
                            }
                            .into(),
                        );
                        continue;
                    }

                    let mut relay_items: Vec<MenuItem<Self>> = Vec::new();
                    let c_code = country.code.clone();
                    let city_code = city.code.clone();
                    relay_items.push(
                        CheckmarkItem {
                            label: esc(&format!("Any in {}", city.name)),
                            checked: city_selected,
                            activate: Box::new(move |tray: &mut Self| {
                                tray.send(Command::SelectLocation(LocationTarget::Geo {
                                    country: c_code.clone(),
                                    city: Some(city_code.clone()),
                                    hostname: None,
                                }));
                            }),
                            ..Default::default()
                        }
                        .into(),
                    );
                    relay_items.push(MenuItem::Separator);

                    for relay in &active_relays {
                        let c_code = country.code.clone();
                        let city_code = city.code.clone();
                        let host = relay.hostname.clone();
                        let tag = if relay.owned { "Owned" } else { "Rented" };
                        let checked = selected_geo
                            .is_some_and(|g| g.hostname.as_deref() == Some(host.as_str()));

                        relay_items.push(
                            CheckmarkItem {
                                label: esc(&format!("{} — {} [{}]", host, relay.provider, tag)),
                                checked,
                                activate: Box::new(move |tray: &mut Self| {
                                    tray.send(Command::SelectLocation(LocationTarget::Geo {
                                        country: c_code.clone(),
                                        city: Some(city_code.clone()),
                                        hostname: Some(host.clone()),
                                    }));
                                }),
                                ..Default::default()
                            }
                            .into(),
                        );
                    }

                    let has_selected_in_city = selected_geo.is_some_and(|g| {
                        g.country == country.code && g.city.as_deref() == Some(city.code.as_str())
                    });
                    let city_label = if has_selected_in_city {
                        format!("● {} ({})", city.name, active_relays.len())
                    } else {
                        format!("{} ({})", city.name, active_relays.len())
                    };

                    city_menus.push(
                        SubMenu {
                            label: esc(&city_label),
                            submenu: relay_items,
                            ..Default::default()
                        }
                        .into(),
                    );
                }

                if matching_relays_in_country == 0 {
                    continue;
                }

                let country_only_selected = selected_geo
                    .is_some_and(|g| g.country == country.code && g.city.is_none());
                let any_in_country_selected =
                    selected_geo.is_some_and(|g| g.country == country.code);

                let c_code = country.code.clone();
                let mut country_sub = vec![
                    CheckmarkItem {
                        label: esc(&format!("Any in {}", country.name)),
                        checked: country_only_selected,
                        activate: Box::new(move |tray: &mut Self| {
                            tray.send(Command::SelectLocation(LocationTarget::Geo {
                                country: c_code.clone(),
                                city: None,
                                hostname: None,
                            }));
                        }),
                        ..Default::default()
                    }
                    .into(),
                    MenuItem::Separator,
                ];
                country_sub.extend(city_menus);

                let country_label = if any_in_country_selected {
                    format!("● {}", country.name)
                } else {
                    country.name.clone()
                };

                sub.push(
                    SubMenu {
                        label: esc(&country_label),
                        submenu: country_sub,
                        ..Default::default()
                    }
                    .into(),
                );
            }
        } else {
            sub.push(
                StandardItem {
                    label: "Loading relay list…".into(),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
        }

        SubMenu {
            label: "Location".into(),
            icon_name: "find-location".into(),
            submenu: sub,
            ..Default::default()
        }
        .into()
    }

    fn build_settings_menu(&self) -> MenuItem<Self> {
        let settings = self.state.settings.as_ref();
        let allow_lan = settings.map(|s| s.allow_lan).unwrap_or(false);
        let lockdown = settings.map(|s| s.lockdown_mode).unwrap_or(false);
        let auto_connect = settings.map(|s| s.auto_connect).unwrap_or(false);
        let ipv6 = self.state.is_ipv6_enabled();
        let pq = self.state.is_quantum_resistant();
        let multihop = self.state.is_multihop_enabled();
        let daita = self.state.is_daita_enabled();

        let ownership_idx = match self.state.selected_ownership() {
            Ownership::Any => 0,
            Ownership::MullvadOwned => 1,
            Ownership::Rented => 2,
        };

        let ownership_menu = SubMenu {
            label: "Server Ownership".into(),
            submenu: vec![
                RadioGroup {
                    selected: ownership_idx,
                    select: Box::new(|tray: &mut Self, idx| {
                        let own = match idx {
                            1 => Ownership::MullvadOwned,
                            2 => Ownership::Rented,
                            _ => Ownership::Any,
                        };
                        tray.send(Command::SetOwnership(own));
                    }),
                    options: vec![
                        RadioItem {
                            label: "Any".into(),
                            ..Default::default()
                        },
                        RadioItem {
                            label: "Mullvad-owned only".into(),
                            ..Default::default()
                        },
                        RadioItem {
                            label: "Rented only".into(),
                            ..Default::default()
                        },
                    ],
                }
                .into(),
            ],
            ..Default::default()
        }
        .into();

        let obfs_modes = [
            (obfuscation_settings::SelectedObfuscation::Auto, "Auto"),
            (obfuscation_settings::SelectedObfuscation::Off, "Off"),
            (
                obfuscation_settings::SelectedObfuscation::WireguardPort,
                "WireGuard Port",
            ),
            (
                obfuscation_settings::SelectedObfuscation::Udp2tcp,
                "UDP-over-TCP",
            ),
            (
                obfuscation_settings::SelectedObfuscation::Shadowsocks,
                "Shadowsocks",
            ),
            (obfuscation_settings::SelectedObfuscation::Quic, "QUIC"),
            (obfuscation_settings::SelectedObfuscation::Lwo, "LWO"),
        ];
        let cur_obfs = self.state.selected_obfuscation();
        let obfs_idx = obfs_modes
            .iter()
            .position(|(m, _)| *m == cur_obfs)
            .unwrap_or(0);

        let obfs_menu = SubMenu {
            label: "Obfuscation".into(),
            submenu: vec![
                RadioGroup {
                    selected: obfs_idx,
                    select: Box::new(move |tray: &mut Self, idx| {
                        if let Some((mode, _)) = obfs_modes.get(idx) {
                            tray.send(Command::SetObfuscation(*mode));
                        }
                    }),
                    options: obfs_modes
                        .iter()
                        .map(|(_, label)| RadioItem {
                            label: (*label).into(),
                            ..Default::default()
                        })
                        .collect(),
                }
                .into(),
            ],
            ..Default::default()
        }
        .into();

        let sub = vec![
            ownership_menu,
            self.build_dns_menu(),
            obfs_menu,
            MenuItem::Separator,
            CheckmarkItem {
                label: "IPv6 in Tunnel".into(),
                checked: ipv6,
                activate: Box::new(move |tray: &mut Self| tray.send(Command::SetEnableIpv6(!ipv6))),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "Quantum Resistance".into(),
                checked: pq,
                activate: Box::new(move |tray: &mut Self| {
                    tray.send(Command::SetQuantumResistant(!pq))
                }),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "Auto-Connect".into(),
                checked: auto_connect,
                activate: Box::new(move |tray: &mut Self| {
                    tray.send(Command::SetAutoConnect(!auto_connect))
                }),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "Local Network Sharing (LAN)".into(),
                checked: allow_lan,
                activate: Box::new(move |tray: &mut Self| {
                    tray.send(Command::SetAllowLan(!allow_lan))
                }),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "Lockdown Mode (Kill Switch)".into(),
                checked: lockdown,
                activate: Box::new(move |tray: &mut Self| {
                    tray.send(Command::SetLockdownMode(!lockdown))
                }),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "Multihop".into(),
                checked: multihop,
                activate: Box::new(move |tray: &mut Self| {
                    tray.send(Command::SetMultihop(!multihop))
                }),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "DAITA (Traffic Padding)".into(),
                checked: daita,
                activate: Box::new(move |tray: &mut Self| tray.send(Command::SetDaita(!daita))),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Rotate WireGuard Key".into(),
                icon_name: "view-refresh".into(),
                activate: Box::new(|tray: &mut Self| tray.send(Command::RotateWireguardKey)),
                ..Default::default()
            }
            .into(),
        ];

        SubMenu {
            label: "Settings".into(),
            icon_name: "configure".into(),
            submenu: sub,
            ..Default::default()
        }
        .into()
    }

    fn build_dns_menu(&self) -> MenuItem<Self> {
        let is_custom = self.state.is_custom_dns();
        let custom_addrs = self.state.custom_dns_addresses();
        let def_opts = self
            .state
            .dns_options()
            .and_then(|d| d.default_options)
            .unwrap_or_default();

        let mut sub: Vec<MenuItem<Self>> = Vec::new();

        // Mullvad Default DNS option
        sub.push(
            CheckmarkItem {
                label: "Mullvad Default DNS".into(),
                checked: !is_custom,
                activate: Box::new(move |tray: &mut Self| {
                    tray.send(Command::SetDefaultDns(def_opts));
                }),
                ..Default::default()
            }
            .into(),
        );

        // Custom DNS presets from config
        let mut matched_preset = false;
        for preset in &self.config.dns_presets {
            let is_this = is_custom && custom_addrs == preset.addresses.as_slice();
            if is_this {
                matched_preset = true;
            }
            let addrs = preset.addresses.clone();
            sub.push(
                CheckmarkItem {
                    label: esc(&preset.label),
                    checked: is_this,
                    activate: Box::new(move |tray: &mut Self| {
                        tray.send(Command::SetCustomDns(addrs.clone()));
                    }),
                    ..Default::default()
                }
                .into(),
            );
        }

        if is_custom && !matched_preset && !custom_addrs.is_empty() {
            sub.push(
                CheckmarkItem {
                    label: esc(&format!("Custom: {}", custom_addrs.join(", "))),
                    checked: true,
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
        }

        sub.push(MenuItem::Separator);

        // Content blockers (apply when using Mullvad Default DNS; clicking switches to Default DNS)
        type BlockerDef = (&'static str, bool, fn(&mut DefaultDnsOptions, bool));
        let blocker_defs: &[BlockerDef] = &[
            ("Block Ads", def_opts.block_ads, |o, v| o.block_ads = v),
            ("Block Trackers", def_opts.block_trackers, |o, v| {
                o.block_trackers = v
            }),
            ("Block Malware", def_opts.block_malware, |o, v| {
                o.block_malware = v
            }),
            ("Block Adult Content", def_opts.block_adult_content, |o, v| {
                o.block_adult_content = v
            }),
            ("Block Gambling", def_opts.block_gambling, |o, v| {
                o.block_gambling = v
            }),
            ("Block Social Media", def_opts.block_social_media, |o, v| {
                o.block_social_media = v
            }),
        ];

        for &(label, checked, setter) in blocker_defs {
            let mut next = def_opts;
            setter(&mut next, !checked);
            sub.push(
                CheckmarkItem {
                    label: label.into(),
                    checked: !is_custom && checked,
                    activate: Box::new(move |tray: &mut Self| {
                        tray.send(Command::SetDefaultDns(next));
                    }),
                    ..Default::default()
                }
                .into(),
            );
        }

        SubMenu {
            label: "DNS".into(),
            submenu: sub,
            ..Default::default()
        }
        .into()
    }

    fn build_split_tunnel_menu(&self) -> MenuItem<Self> {
        let mut sub: Vec<MenuItem<Self>> = Vec::new();
        let groups = self.state.grouped_excluded_processes();

        if groups.is_empty() {
            sub.push(
                StandardItem {
                    label: "No excluded processes".into(),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
        } else {
            sub.push(
                StandardItem {
                    label: format!("Excluded Apps ({} processes) — click to unexclude:", self.state.split_tunnel_pids.len()),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
            for grp in groups {
                let pids = grp.pids.clone();
                let suffix = if pids.len() > 1 {
                    format!(" ({} procs)", pids.len())
                } else {
                    String::new()
                };
                sub.push(
                    StandardItem {
                        label: esc(&format!("× {}{}", grp.name, suffix)),
                        activate: Box::new(move |tray: &mut Self| {
                            tray.send(Command::RemoveSplitTunnelPids(pids.clone()));
                        }),
                        ..Default::default()
                    }
                    .into(),
                );
            }
            sub.push(
                StandardItem {
                    label: "Clear All Exclusions".into(),
                    icon_name: "edit-clear".into(),
                    activate: Box::new(|tray: &mut Self| tray.send(Command::ClearSplitTunnel)),
                    ..Default::default()
                }
                .into(),
            );
        }

        if !self.config.split_tunnel_apps.is_empty() {
            sub.push(MenuItem::Separator);
            let mut launchers = Vec::new();
            for app in &self.config.split_tunnel_apps {
                let command = app.command.clone();
                let args = app.args.clone();
                launchers.push(
                    StandardItem {
                        label: esc(&app.label),
                        activate: Box::new(move |tray: &mut Self| {
                            tray.send(Command::LaunchExcluded {
                                command: command.clone(),
                                args: args.clone(),
                            });
                        }),
                        ..Default::default()
                    }
                    .into(),
                );
            }
            sub.push(
                SubMenu {
                    label: "Launch Excluded".into(),
                    submenu: launchers,
                    ..Default::default()
                }
                .into(),
            );
        }

        SubMenu {
            label: "Split Tunnel".into(),
            icon_name: "network-wired".into(),
            submenu: sub,
            ..Default::default()
        }
        .into()
    }
}

fn relay_matches_ownership(owned: bool, filter: Ownership) -> bool {
    match filter {
        Ownership::Any => true,
        Ownership::MullvadOwned => owned,
        Ownership::Rented => !owned,
    }
}

fn format_geo_constraint(g: &crate::proto::management_interface::GeographicLocationConstraint) -> String {
    match (&g.city, &g.hostname) {
        (_, Some(host)) if !host.is_empty() => host.clone(),
        (Some(city), _) if !city.is_empty() => format!("{} / {}", g.country.to_uppercase(), city),
        _ => g.country.to_uppercase(),
    }
}

/// Escapes underscores for DBusMenu so KDE does not swallow them as Alt mnemonics.
fn esc(s: &str) -> String {
    s.replace('_', "__")
}
