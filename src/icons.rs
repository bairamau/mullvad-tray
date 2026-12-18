use crate::state::TrayStatusKind;
use ksni::Icon;

const ICON_SIZE: i32 = 48;

const LOCK_1: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/lock_1.argb"));
const LOCK_1_NOTIF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/lock_1_notification.argb"));
const LOCK_1_WHITE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/lock_1_white.argb"));
const LOCK_1_WHITE_NOTIF: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/lock_1_white_notification.argb"));

const LOCK_9: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/lock_9.argb"));
const LOCK_9_NOTIF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/lock_9_notification.argb"));
const LOCK_9_WHITE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/lock_9_white.argb"));
const LOCK_9_WHITE_NOTIF: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/lock_9_white_notification.argb"));

const LOCK_10: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/lock_10.argb"));
const LOCK_10_NOTIF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/lock_10_notification.argb"));
const LOCK_10_WHITE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/lock_10_white.argb"));
const LOCK_10_WHITE_NOTIF: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/lock_10_white_notification.argb"));

/// Returns the official Mullvad Linux tray icon matching the tunnel state.
///
/// Mirrors `TrayIconController::targetFrame()` from `mullvad/mullvadvpn-app`:
/// - `lock-9`: secured (connected)
/// - `lock-10`: securing / blocked / error (green lock with red status dot)
/// - `lock-1`: unsecured (disconnected / daemon offline)
pub fn icons_for(kind: TrayStatusKind, monochromatic: bool, notification: bool) -> Vec<Icon> {
    let raw = match (kind, monochromatic, notification) {
        // Secured (connected)
        (TrayStatusKind::Connected, false, false) => LOCK_9,
        (TrayStatusKind::Connected, false, true) => LOCK_9_NOTIF,
        (TrayStatusKind::Connected, true, false) => LOCK_9_WHITE,
        (TrayStatusKind::Connected, true, true) => LOCK_9_WHITE_NOTIF,

        // Securing / Blocked / Error
        (
            TrayStatusKind::Connecting
            | TrayStatusKind::Disconnecting
            | TrayStatusKind::Blocked
            | TrayStatusKind::Error,
            false,
            false,
        ) => LOCK_10,
        (
            TrayStatusKind::Connecting
            | TrayStatusKind::Disconnecting
            | TrayStatusKind::Blocked
            | TrayStatusKind::Error,
            false,
            true,
        ) => LOCK_10_NOTIF,
        (
            TrayStatusKind::Connecting
            | TrayStatusKind::Disconnecting
            | TrayStatusKind::Blocked
            | TrayStatusKind::Error,
            true,
            false,
        ) => LOCK_10_WHITE,
        (
            TrayStatusKind::Connecting
            | TrayStatusKind::Disconnecting
            | TrayStatusKind::Blocked
            | TrayStatusKind::Error,
            true,
            true,
        ) => LOCK_10_WHITE_NOTIF,

        // Unsecured (disconnected / offline)
        (TrayStatusKind::Disconnected | TrayStatusKind::DaemonOffline, false, false) => LOCK_1,
        (TrayStatusKind::Disconnected | TrayStatusKind::DaemonOffline, false, true) => LOCK_1_NOTIF,
        (TrayStatusKind::Disconnected | TrayStatusKind::DaemonOffline, true, false) => LOCK_1_WHITE,
        (TrayStatusKind::Disconnected | TrayStatusKind::DaemonOffline, true, true) => {
            LOCK_1_WHITE_NOTIF
        }
    };

    vec![Icon {
        width: ICON_SIZE,
        height: ICON_SIZE,
        data: raw.to_vec(),
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_official_icons_have_valid_argb_buffers() {
        for kind in [
            TrayStatusKind::Connected,
            TrayStatusKind::Connecting,
            TrayStatusKind::Error,
            TrayStatusKind::Disconnected,
        ] {
            for mono in [false, true] {
                for notif in [false, true] {
                    let icons = icons_for(kind, mono, notif);
                    assert_eq!(icons.len(), 1);
                    assert_eq!(icons[0].width, 48);
                    assert_eq!(icons[0].height, 48);
                    assert_eq!(icons[0].data.len(), 48 * 48 * 4);
                    // Ensure icon has non-transparent pixels
                    assert!(icons[0].data.as_chunks::<4>().0.iter().any(|px| px[0] > 200));
                }
            }
        }
    }
}
