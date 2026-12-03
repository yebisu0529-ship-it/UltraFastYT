//! Programmatic KODAMA tray icon: an obsidian vinyl disc sliced by an
//! amber sound-wave, ringed with a moss-green glow — rendered entirely in
//! code as a distance-field composition with 3×3 supersampled
//! anti-aliasing, so no external PNG asset is needed and the mark stays
//! deterministic and crisp.
//!
//! Composition (bottom → top):
//! 1. rounded-square obsidian backdrop with a top→bottom gradient that
//!    drifts from a cold blue-black into moss green;
//! 2. a vinyl disc with sine-modulated grooves, a top-left specular sheen
//!    and a bottom-right inner shade;
//! 3. a moss-green rim glow hugging the disc edge (the "forest echo");
//! 4. five amber wave bars, brightest in the middle, cutting through the
//!    record — the KODAMA vinyl/wave mark.

/// KODAMA palette — obsidian base, moss accent, luminous amber wave.
mod palette {
    pub const OBSIDIAN_TOP: [f32; 3] = [0.102, 0.118, 0.157]; // #1A1E28
    pub const OBSIDIAN_MID: [f32; 3] = [0.063, 0.090, 0.070]; // #101712 (moss drift)
    pub const OBSIDIAN_BOT: [f32; 3] = [0.039, 0.051, 0.063]; // #0A0D10
    pub const VINYL_BASE: [f32; 3] = [0.133, 0.141, 0.173]; // #22242C
    pub const VINYL_RIM: [f32; 3] = [0.090, 0.098, 0.125]; // #171920
    pub const MOSS_RIM: [f32; 3] = [0.243, 0.353, 0.275]; // #3E5A46
    pub const AMBER_WAVE: [f32; 3] = [0.906, 0.635, 0.231]; // #E7A23B
    pub const AMBER_WAVE_HOT: [f32; 3] = [0.961, 0.757, 0.408]; // #F5C168
}

/// Side length of the generated tray icon in pixels.
pub const TRAY_ICON_SIZE: u32 = 32;

/// Supersampling factor per axis (3×3 samples per pixel).
const SS: u32 = 3;

// --- geometry constants (continuous coordinates, canvas is 0..32) ---
const CENTER: f32 = 16.0;
const BACKDROP_HALF: f32 = 15.5; // 0.5px inset on every side
const BACKDROP_RADIUS: f32 = 8.0;
const DISC_RADIUS: f32 = 11.0;
/// ~2.4px groove pitch — kept below the Nyquist limit of the 3×3
/// supersampler so grooves render as clean rings, not shimmer.
const GROOVE_FREQUENCY: f32 = 2.6;
const GROOVE_DEPTH: f32 = 0.05;
const SHEEN_STRENGTH: f32 = 0.30;
const SHADE_STRENGTH: f32 = 0.10;
const RIM_GLOW_STRENGTH: f32 = 0.70;
const BAR_PITCH: f32 = 3.9; // distance between bar axes
const BAR_HALF_WIDTH: f32 = 0.95;
/// Half-heights of the five wave bars (center bar tallest).
const BAR_HALF_HEIGHTS: [f32; 5] = [3.2, 5.2, 7.4, 5.2, 3.2];

/// Direction of the fake key light (top-left), normalized.
const LIGHT: (f32, f32) = (-0.552, -0.834);

/// Generates the KODAMA tray icon as tightly packed 32bpp RGBA bytes.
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
    // 1. obsidian backdrop, transparent outside the rounded square.
    let backdrop = sd_rounded_rect(px - CENTER, py - CENTER, BACKDROP_HALF, BACKDROP_HALF, BACKDROP_RADIUS);
    if backdrop >= 0.0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let mut col = backdrop_gradient(py);

    // 2. vinyl disc with grooves, sheen and shade.
    let (dx, dy) = (px - CENTER, py - CENTER);
    let r = (dx * dx + dy * dy).sqrt();
    if r < DISC_RADIUS {
        let t = r / DISC_RADIUS;
        let mut c = lerp3(&palette::VINYL_BASE, &palette::VINYL_RIM, t);
        if r < DISC_RADIUS - 1.3 {
            let groove = (r * GROOVE_FREQUENCY).sin();
            c = scale3(&c, 1.0 + groove * GROOVE_DEPTH);
        }
        let inv = 1.0 / r.max(1.0e-4);
        let (nx, ny) = (dx * inv, dy * inv);
        let ndl = nx * LIGHT.0 + ny * LIGHT.1;
        let spec = ndl.max(0.0).powi(4);
        let shade = (-ndl).max(0.0);
        c = add3(&c, spec * SHEEN_STRENGTH);
        c = scale3(&c, 1.0 - shade * SHADE_STRENGTH);

        // 3. moss-green rim glow hugging the disc edge.
        let ring = smoothstep(DISC_RADIUS - 1.4, DISC_RADIUS - 0.3, r);
        col = mix3(&c, &palette::MOSS_RIM, ring * RIM_GLOW_STRENGTH);
    }

    // 4. amber wave bars cutting through the record.
    for (i, half_height) in BAR_HALF_HEIGHTS.iter().enumerate() {
        let bar_cx = CENTER + (i as f32 - 2.0) * BAR_PITCH;
        let d = sd_rounded_rect(px - bar_cx, py - CENTER, BAR_HALF_WIDTH, *half_height, BAR_HALF_WIDTH);
        if d < 0.0 {
            let spread = (i as f32 - 2.0).abs() / 2.0;
            let base = lerp3(&palette::AMBER_WAVE_HOT, &palette::AMBER_WAVE, spread);
            let t_v = ((py - (CENTER - half_height)) / (2.0 * half_height)).clamp(0.0, 1.0);
            col = mix3(&base, &scale3(&base, 0.80), t_v * 0.5);
        }
    }

    (col[0], col[1], col[2], 1.0)
}

/// Three-stop top→bottom gradient: cold obsidian → moss-drift → deep black.
fn backdrop_gradient(py: f32) -> [f32; 3] {
    let t = ((py - 0.5) / (TRAY_ICON_SIZE as f32 - 1.0)).clamp(0.0, 1.0);
    if t < 0.5 {
        lerp3(&palette::OBSIDIAN_TOP, &palette::OBSIDIAN_MID, t * 2.0)
    } else {
        lerp3(&palette::OBSIDIAN_MID, &palette::OBSIDIAN_BOT, (t - 0.5) * 2.0)
    }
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

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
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

fn scale3(c: &[f32; 3], k: f32) -> [f32; 3] {
    [c[0] * k, c[1] * k, c[2] * k]
}

fn add3(c: &[f32; 3], k: f32) -> [f32; 3] {
    [(c[0] + k).min(1.0), (c[1] + k).min(1.0), (c[2] + k).min(1.0)]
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
