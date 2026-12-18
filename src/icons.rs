use crate::state::TrayStatusKind;
use ksni::Icon;
use std::sync::OnceLock;

struct IconSet {
    connected: Vec<Icon>,
    connecting: Vec<Icon>,
    error: Vec<Icon>,
    disconnected: Vec<Icon>,
}

static ICONS: OnceLock<IconSet> = OnceLock::new();

pub fn icons_for(kind: TrayStatusKind) -> Vec<Icon> {
    let set = ICONS.get_or_init(|| IconSet {
        connected: render_pair([0x44, 0xAD, 0x4D], [0x1B, 0x4D, 0x20], true),
        connecting: render_pair([0xF5, 0xB7, 0x31], [0x6E, 0x4C, 0x09], true),
        error: render_pair([0xE3, 0x40, 0x39], [0x5E, 0x16, 0x13], true),
        disconnected: render_pair([0x8C, 0x96, 0xA6], [0x36, 0x3D, 0x47], false),
    });

    match kind {
        TrayStatusKind::Connected => set.connected.clone(),
        TrayStatusKind::Connecting | TrayStatusKind::Disconnecting => set.connecting.clone(),
        TrayStatusKind::Error | TrayStatusKind::Blocked => set.error.clone(),
        TrayStatusKind::Disconnected | TrayStatusKind::DaemonOffline => set.disconnected.clone(),
    }
}

fn render_pair(fill: [u8; 3], border: [u8; 3], locked: bool) -> Vec<Icon> {
    vec![
        render_shield_icon(32, fill, border, locked),
        render_shield_icon(64, fill, border, locked),
    ]
}

/// Renders an anti-aliased shield with a padlock glyph into ARGB32 network byte order.
fn render_shield_icon(size: i32, fill: [u8; 3], border: [u8; 3], locked: bool) -> Icon {
    let s = size as usize;
    let mut data = vec![0u8; s * s * 4];

    // 4x4 supersampling for crisp edges on both 1x and HiDPI panels.
    const SS: usize = 4;
    let inv_s = 1.0 / size as f32;
    let inv_ss = 1.0 / SS as f32;

    for y in 0..s {
        for x in 0..s {
            let mut acc_a = 0.0f32;
            let mut acc_r = 0.0f32;
            let mut acc_g = 0.0f32;
            let mut acc_b = 0.0f32;

            for sy in 0..SS {
                for sx in 0..SS {
                    let u = (x as f32 + (sx as f32 + 0.5) * inv_ss) * inv_s * 2.0 - 1.0;
                    let v = (y as f32 + (sy as f32 + 0.5) * inv_ss) * inv_s * 2.0 - 1.0;

                    let sd = shield_sdf(u, v);
                    if sd <= 0.0 {
                        let [r, g, b] = if sd > -0.10 {
                            border
                        } else if in_padlock(u, v, locked) {
                            [0xFA, 0xFC, 0xFF]
                        } else {
                            fill
                        };
                        acc_a += 1.0;
                        acc_r += r as f32;
                        acc_g += g as f32;
                        acc_b += b as f32;
                    }
                }
            }

            let samples = (SS * SS) as f32;
            let idx = (y * s + x) * 4;
            if acc_a > 0.0 {
                let alpha = (acc_a / samples * 255.0).round().clamp(0.0, 255.0) as u8;
                data[idx] = alpha;
                data[idx + 1] = (acc_r / acc_a).round().clamp(0.0, 255.0) as u8;
                data[idx + 2] = (acc_g / acc_a).round().clamp(0.0, 255.0) as u8;
                data[idx + 3] = (acc_b / acc_a).round().clamp(0.0, 255.0) as u8;
            }
        }
    }

    Icon {
        width: size,
        height: size,
        data,
    }
}

/// Approximate signed distance function for a balanced heraldic shield in [-1, 1]^2.
fn shield_sdf(x: f32, y: f32) -> f32 {
    let ax = x.abs();
    let top = -0.84;
    let bottom = 0.88;
    if y < top {
        return top - y;
    }
    if y > bottom {
        return y - bottom;
    }

    // Half-width tapers smoothly from y = 0.02 down to a soft point at y = 0.88.
    let half_w = if y <= 0.02 {
        0.76
    } else {
        let t = ((y - 0.02) / (bottom - 0.02)).clamp(0.0, 1.0);
        0.76 * (1.0 - t * t).max(0.0).sqrt()
    };

    // Slight top-corner rounding.
    if y < top + 0.16 && ax > half_w - 0.16 {
        let dx = ax - (half_w - 0.16);
        let dy = (top + 0.16) - y;
        (dx * dx + dy * dy).sqrt() - 0.16
    } else {
        (ax - half_w).max(top - y).max(y - bottom)
    }
}

/// Returns true if `(x, y)` lies inside the white padlock symbol centered on the shield.
fn in_padlock(x: f32, y: f32, locked: bool) -> bool {
    // Lock body: rounded rectangle centered at (0, 0.20).
    let bx = x.abs();
    let by = y - 0.20;
    if bx <= 0.30 && by.abs() <= 0.24 {
        // Cut a small keyhole in the center of the lock body.
        let keyhole_circle = (x * x + (y - 0.16).powi(2)) < 0.065 * 0.065;
        let keyhole_stem = x.abs() < 0.032 && (0.16..=0.31).contains(&y);
        return !(keyhole_circle || keyhole_stem);
    }

    // Shackle arch above the body.
    let shackle_cx = if locked { 0.0 } else { 0.07 };
    let shackle_cy = if locked { -0.14 } else { -0.22 };
    let sx = x - shackle_cx;
    let sy = y - shackle_cy;

    let r = (sx * sx + sy * sy).sqrt();
    let in_arch = sy <= 0.0 && (0.12..=0.22).contains(&r);

    // Left and right shackle legs connecting arch to body.
    let left_leg = (sx + 0.17).abs() <= 0.05 && sy >= 0.0 && y <= -0.02;
    let right_leg = locked && (sx - 0.17).abs() <= 0.05 && sy >= 0.0 && y <= -0.02;

    in_arch || left_leg || right_leg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_argb_buffers() {
        for kind in [
            TrayStatusKind::Connected,
            TrayStatusKind::Connecting,
            TrayStatusKind::Error,
            TrayStatusKind::Disconnected,
        ] {
            let icons = icons_for(kind);
            assert_eq!(icons.len(), 2);
            assert_eq!(icons[0].width, 32);
            assert_eq!(icons[0].data.len(), 32 * 32 * 4);
            assert_eq!(icons[1].width, 64);
            assert_eq!(icons[1].data.len(), 64 * 64 * 4);
            // Ensure center of icon has opaque pixels
            let center = (16 * 32 + 16) * 4;
            assert!(icons[0].data[center] > 200);
        }
    }
}
