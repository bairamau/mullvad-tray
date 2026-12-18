# mullvad-tray

An ultra-lightweight Rust system tray frontend for **Mullvad VPN** on Linux.

Talks directly to `mullvad-daemon` over its native gRPC Unix socket (`/var/run/mullvad-vpn`) and renders a native desktop tray icon & menu over D-Bus via [`ksni`](https://crates.io/crates/ksni) (`StatusNotifierItem` + `DBusMenu`) — **zero Electron, zero GPU/Vulkan context, zero polling**.

## Footprint

Measured live on Arch Linux / KDE Plasma 6 (Wayland) connected to `mullvad-daemon 2026.6`:

| Frontend | Processes | Total RSS | Private Heap (`RssAnon`) | GPU / VRAM | Binary |
| :--- | :---: | :---: | :---: | :---: | :---: |
| Official Electron app (`mullvad-vpn`) | 4 | ~430 MiB | ~350+ MiB | Active GPU process | ~38 MiB + Electron |
| **`mullvad-tray`** | **1** (2 threads) | **~7.2 MiB** | **~3.2 MiB** | **0 B** | **2.4 MiB** |

## Architecture

```text
  mullvad-tray (Rust, ~7 MiB RSS)
   ├── D-Bus (ksni / zbus) ────► Desktop Panel (KDE Plasma, Waybar, AppIndicator)
   └── gRPC (/var/run/mullvad-vpn) ──► mullvad-daemon (root, kernel WireGuard)
```

- **Real-time updates:** Subscribes to `EventsListen` gRPC stream — instant icon, tooltip, and menu updates when tunnel state, settings, relays, or device state change (including changes made via the `mullvad` CLI).
- **Auto-reconnects:** Gracefully waits with backoff if `mullvad-daemon` restarts.
- **No GUI toolkit linked:** Your desktop environment renders the tray icon, tooltip, and menu natively with your system theme and HiDPI scaling.

## Features

- **Official Mullvad Linux tray icons** (48×48 ARGB32, embedded at build time with zero runtime decoder overhead):
  - Green lock = Connected · Green lock + red dot = Connecting / Blocked / Error · Red unlocked = Disconnected / Offline · Yellow badge = Low time / Update / Leak alert · Optional `monochromatic_icon = true` white set.
- **Hover tooltip & status header:** City, country, relay hostname, exit IPv4/IPv6 (click to copy via `wl-copy`/`xclip`/`xsel`), active features, and **account days remaining + expiry date** (click to open Mullvad's auto-authenticated account extension page via `GetWwwAuthToken`).
- **Left-click** opens the tray menu; **middle-click** toggles Connect / Disconnect.
- **Location picker:** Mullvad custom lists, config favorites, recent locations, and full `Country → City → Relay` hierarchy (respecting your ownership filter, with `[Owned]` / `[Rented]` tags).
- **Settings:**
  - Server ownership (`Any` / `Mullvad-owned` / `Rented`)
  - DNS (`Mullvad Default` + ad/tracker/malware/adult/gambling/social content blockers, plus custom DNS presets like Cloudflare `1.1.1.1` and Quad9)
  - Obfuscation (`Auto`, `Off`, `WireGuard Port`, `UDP-over-TCP`, `Shadowsocks`, `QUIC`, `LWO`)
  - Toggles: `IPv6 in Tunnel`, `Quantum Resistance`, `Auto-Connect`, `LAN Sharing`, `Lockdown Mode`, `Multihop`, `DAITA`
  - `Rotate WireGuard Key`
- **Split tunneling:** Shows currently excluded processes grouped by name (click to unexclude, or clear all) + quick-launch submenu via `mullvad-exclude`.
- **Desktop notifications:** Native `org.freedesktop.Notifications` alerts on tunnel errors, potential leaks, and low account time (`≤ 7 days` by default).

## Build & Install

### Requirements
- Running `mullvad-daemon` (e.g., Arch package `mullvad-vpn-daemon`)
- Rust toolchain + `protobuf` (`protoc`) to build
- A `StatusNotifierItem`-compatible tray (KDE Plasma, Waybar, GNOME with AppIndicator, etc.)

### One-command install (any Linux distro, no `sudo`)
Builds the release binary, installs the binary, `systemd --user` service, desktop launcher, and icon into `~/.local` / `~/.config`, refreshes desktop caches, and enables + starts the tray:
```bash
git clone https://github.com/bairamau/mullvad-tray.git
cd mullvad-tray
make install
```

To uninstall cleanly (leaves `~/.config/mullvad-tray/config.toml` untouched):
```bash
make uninstall
```

### Arch Linux package (`PKGBUILD`)
To install system-wide as a `pacman`-tracked package:
```bash
cd contrib && makepkg -si
systemctl --user enable --now mullvad-tray.service
```

### Optional: remove the Electron GUI on Arch Linux
Because `mullvad-vpn-daemon` is installed as a dependency of `mullvad-vpn`, mark the daemon explicit first:
```bash
sudo pacman -D --asexplicit mullvad-vpn-daemon
sudo pacman -Rns mullvad-vpn
```

## CLI Options

```text
mullvad-tray [OPTIONS]

  --socket <PATH>   Override Mullvad daemon Unix socket (default: /var/run/mullvad-vpn)
  --no-notify       Disable desktop notifications
  --status          Print current daemon snapshot to stdout and exit
  -V, --version     Print version
  -h, --help        Print help
```

## Configuration

Copy [`contrib/config.example.toml`](contrib/config.example.toml) to `~/.config/mullvad-tray/config.toml` to customize favorites, split-tunnel app launchers, DNS presets, or notification behavior.

## Compatibility & Attribution

- Protobuf schema [`proto/management_interface.proto`](proto/management_interface.proto) and Linux tray icons in [`assets/icons/`](assets/icons/) are sourced from [`mullvad/mullvadvpn-app`](https://github.com/mullvad/mullvadvpn-app) (`2026.6`, GPL-3.0-or-later).
- Licensed under **GPL-3.0-or-later** (see [`LICENSE`](LICENSE)).
