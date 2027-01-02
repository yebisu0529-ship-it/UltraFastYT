//! Programmatic UltraFastYT / KODAMA tray icon: an obsidian vinyl field with
//! a central amber play triangle and flanking 4+4 wave bars inside a
//! gold-to-moss rimmed squircle — rendered deterministically in code with 3×3
//! supersampled anti-aliasing to match `assets/icon-256.png` & `ui/favicon.svg`.

/// Canonical UltraFastYT palette — gold/moss rim, obsidian field, amber mark.
mod palette {
    pub const RIM_GOLD: [f32; 3] = [0.961, 0.824, 0.553]; // #F5D28D
    pub const RIM_MOSS_MID: [f32; 3] = [0.396, 0.451, 0.392]; // #657364
    pub const RIM_MOSS_DARK: [f32; 3] = [0.188, 0.247, 0.196]; // #303F32
    pub const OBSIDIAN_TOP: [f32; 3] = [0.165, 0.196, 0.251]; // #2A3240 (cold obsidian)
    pub const OBSIDIAN_MID: [f32; 3] = [0.102, 0.118, 0.157]; // #1A1E28
    pub const OBSIDIAN_BOT: [f32; 3] = [0.063, 0.082, 0.110]; // #10151C
    pub const VINYL_GROOVE: [f32; 3] = [0.031, 0.043, 0.059]; // #080B0F
    pub const AMBER_TOP: [f32; 3] = [0.961, 0.757, 0.408]; // #F5C168
    pub const AMBER_BOT: [f32; 3] = [0.878, 0.569, 0.141]; // #E09124
}

/// Side length of the generated tray icon in pixels.
pub const TRAY_ICON_SIZE: u32 = 32;

/// Supersampling factor per axis (3×3 samples per pixel).
const SS: u32 = 3;

// --- geometry constants (continuous coordinates, canvas is 0..32) ---
const CENTER: f32 = 16.0;
const OUTER_HALF: f32 = 14.5; // 1.5px inset -> ~850 opaque pixels, transparent corners
const OUTER_RADIUS: f32 = 7.0;
const INNER_HALF: f32 = 12.6;
const INNER_RADIUS: f32 = 5.4;
const BAR_HALF_WIDTH: f32 = 0.46;
const LEFT_BARS: [(f32, f32); 4] = [(5.6, 1.1), (7.1, 2.3), (8.6, 3.6), (10.1, 1.7)];
const RIGHT_BARS: [(f32, f32); 4] = [(21.9, 1.7), (23.4, 3.6), (24.9, 2.3), (26.4, 1.1)];

/// Generates the UltraFastYT tray/window icon as tightly packed 32bpp RGBA bytes.
///
/// Returns `(rgba, width, height)` ready for
/// `tray_icon::Icon::from_rgba(rgba, width, height)`.
pub fn generate_tray_rgba_icon() -> (Vec<u8>, u32, u32) {
    let size = TRAY_ICON_SIZE;
    let mut rgba = vec![0u8; (size * size * 4) as usize];

    let samples = (SS * SS) as f32;
    for y in 0..size {
        for x in 0..size {
            let (mut r_acc, mut g_acc, mut b_acc, mut a_acc) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for sy in 0..SS {
                for sx in 0..SS {
                    let px = x as f32 + (sx as f32 + 0.5) / SS as f32;
                    let py = y as f32 + (sy as f32 + 0.5) / SS as f32;
                    let (r, g, b, a) = sample(px, py);
                    r_acc += r;
                    g_acc += g;
                    b_acc += b;
                    a_acc += a;
                }
            }
            let i = ((y * size + x) * 4) as usize;
            rgba[i] = to_byte(r_acc / samples);
            rgba[i + 1] = to_byte(g_acc / samples);
            rgba[i + 2] = to_byte(b_acc / samples);
            rgba[i + 3] = to_byte(a_acc / samples);
        }
    }

    (rgba, size, size)
}

/// Color of one sub-pixel sample: `(r, g, b, a)` each in `0.0..=1.0`.
fn sample(px: f32, py: f32) -> (f32, f32, f32, f32) {
    let outer_d = sd_rounded_rect(px - CENTER, py - CENTER, OUTER_HALF, OUTER_HALF, OUTER_RADIUS);
    if outer_d >= 0.0 {
        return (0.0, 0.0, 0.0, 0.0);
    }

    // 1. Gold-to-moss diagonal rim hugging the outer squircle.
    let diag = ((px + py - 4.0) / 56.0).clamp(0.0, 1.0);
    let mut col = if diag < 0.45 {
        lerp3(&palette::RIM_GOLD, &palette::RIM_MOSS_MID, diag / 0.45)
    } else {
        lerp3(&palette::RIM_MOSS_MID, &palette::RIM_MOSS_DARK, (diag - 0.45) / 0.55)
    };

    // 2. Dark obsidian vinyl face inside the rim with top-left cold glow + grooves.
    let inner_d = sd_rounded_rect(px - CENTER, py - CENTER, INNER_HALF, INNER_HALF, INNER_RADIUS);
    if inner_d < 0.0 {
        let (gx, gy) = (px - 11.5, py - 9.0);
        let grad_t = ((gx * gx + gy * gy).sqrt() / 22.0).clamp(0.0, 1.0);
        col = if grad_t < 0.5 {
            lerp3(&palette::OBSIDIAN_TOP, &palette::OBSIDIAN_MID, grad_t * 2.0)
        } else {
            lerp3(&palette::OBSIDIAN_MID, &palette::OBSIDIAN_BOT, (grad_t - 0.5) * 2.0)
        };

        let r = ((px - CENTER).powi(2) + (py - CENTER).powi(2)).sqrt();
        for ring_r in [7.9_f32, 9.5, 11.1] {
            let dr = (r - ring_r).abs();
            if dr < 0.32 && (py - CENTER).abs() > 4.2 {
                col = mix3(&col, &palette::VINYL_GROOVE, 1.0 - dr / 0.32);
            }
        }
    }

    // 3. Central amber play triangle: (12.6, 10.6), (12.6, 21.4), (21.1, 16.0).
    let tx0 = 12.6_f32;
    let tx1 = 21.1_f32;
    if px >= tx0 && px <= tx1 {
        let span = 5.4 * (1.0 - (px - tx0) / (tx1 - tx0));
        if (py - CENTER).abs() <= span {
            let t_v = ((py - 10.6) / 10.8).clamp(0.0, 1.0);
            col = lerp3(&palette::AMBER_TOP, &palette::AMBER_BOT, t_v);
        }
    }

    // 4. Flanking 4+4 vertical amber wave bars.
    for (bar_cx, half_height) in LEFT_BARS.iter().chain(RIGHT_BARS.iter()) {
        let d = sd_rounded_rect(px - *bar_cx, py - CENTER, BAR_HALF_WIDTH, *half_height, BAR_HALF_WIDTH);
        if d < 0.0 {
            let t_v = ((py - (CENTER - *half_height)) / (2.0 * *half_height)).clamp(0.0, 1.0);
            col = lerp3(&palette::AMBER_TOP, &palette::AMBER_BOT, t_v);
        }
    }

    (col[0], col[1], col[2], 1.0)
}

/// Signed distance to a rounded rectangle centered on the origin
/// (`negative inside`, `positive outside`).
fn sd_rounded_rect(px: f32, py: f32, half_w: f32, half_h: f32, radius: f32) -> f32 {
    let qx = px.abs() - (half_w - radius);
    let qy = py.abs() - (half_h - radius);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    outside + inside - radius
}

fn lerp3(a: &[f32; 3], b: &[f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn mix3(a: &[f32; 3], b: &[f32; 3], t: f32) -> [f32; 3] {
    lerp3(a, b, t.clamp(0.0, 1.0))
}

fn to_byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(rgba: &[u8], x: u32, y: u32) -> (u8, u8, u8, u8) {
        let i = ((y * TRAY_ICON_SIZE + x) * 4) as usize;
        (rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3])
    }

    #[test]
    fn dimensions_and_length() {
        let (rgba, w, h) = generate_tray_rgba_icon();
        assert_eq!((w, h), (32, 32));
        assert_eq!(rgba.len(), (32 * 32 * 4) as usize);
    }

    #[test]
    fn deterministic() {
        let a = generate_tray_rgba_icon();
        let b = generate_tray_rgba_icon();
        assert_eq!(a.0, b.0);
    }

    #[test]
    fn corners_transparent_center_opaque() {
        let (rgba, _, _) = generate_tray_rgba_icon();
        assert_eq!(pixel(&rgba, 0, 0).3, 0);
        assert_eq!(pixel(&rgba, 31, 31).3, 0);
        assert_eq!(pixel(&rgba, 31, 0).3, 0);
        let center = pixel(&rgba, 16, 16);
        assert_eq!(center.3, 255, "vinyl center must be fully opaque");
        // Middle wave bar is amber: r > g > b.
        assert!(center.0 > center.1 && center.1 > center.2, "center {center:?}");
    }

    #[test]
    fn palette_holds_all_three_hues() {
        let (rgba, _, _) = generate_tray_rgba_icon();
        let mut amber = false;
        let mut moss = false;
        let mut cold_blue = false;
        for chunk in rgba.chunks_exact(4) {
            let (r, g, b, a) = (chunk[0], chunk[1], chunk[2], chunk[3]);
            if a == 0 {
                continue;
            }
            amber |= r > g && g > b;
            moss |= g > r && g > b;
            cold_blue |= b > g && g > r;
        }
        assert!(amber, "amber wave bars missing");
        assert!(moss, "moss rim/gradient missing");
        assert!(cold_blue, "cold obsidian top missing");
    }

    #[test]
    fn opaque_coverage_is_sane() {
        let (rgba, _, _) = generate_tray_rgba_icon();
        let opaque = rgba.chunks_exact(4).filter(|c| c[3] > 0).count();
        assert!(
            (800..=1024).contains(&opaque),
            "opaque pixel count {opaque} out of expected rounded-rect range"
        );
    }
}
