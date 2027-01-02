//! Perceptual cover-art palette extraction.
//!
//! [`extract_palette_from_bytes`] decodes an image from raw bytes
//! (PNG/JPEG/WebP per the workspace `image` features), downsamples it to
//! 48x48, converts every pixel linear sRGB -> Oklab (Björn Ottosson's
//! reference transform) -> Oklch and derives an [`AdaptivePalette`] of
//! `oklch(L C H)` CSS strings via center-weighted Oklab K-means clustering.
//!
//! Adapted from si14/okmain (MIT OR Apache-2.0, https://github.com/si14/okmain) and SashimiEthan/tonal-oklch (MIT, https://github.com/SashimiEthan/tonal-oklch).
//!
//! Legibility guarantee: the returned luminance bands are clamped so a dark
//! UI never becomes unreadable, regardless of the artwork —
//! * `surface_tint` stays very dark (`L` 0.13-0.18),
//! * `ambient_primary` stays dark (`L` 0.22-0.40),
//! * `accent_luminous` stays bright (`L` 0.60-0.85) with enough chroma
//!   (`C` 0.09-0.19) to read as a colour, not grey, and meets WCAG AA
//!   (`>= 4.5` contrast) against `surface_tint`.
//!
//! Whether the source art itself is light is reported separately through
//! `AdaptivePalette::is_light_art` (average Oklab lightness above
//! [`LIGHT_ART_THRESHOLD`]) so the shell can adapt independently.
//!
//! Unparseable input falls back to [`AdaptivePalette::default`].

use std::sync::LazyLock;

use crate::types::AdaptivePalette;

/// Downsample target side length in pixels.
const SAMPLE: u32 = 48;

/// Average Oklab `L` above which artwork counts as light.
const LIGHT_ART_THRESHOLD: f32 = 0.62;

/// Number of initial K-means centroids.
const KMEANS_CLUSTERS: usize = 4;

/// Maximum K-means iterations.
const KMEANS_MAX_ITERS: usize = 16;

/// Squared Oklab distance below which two clusters are merged.
const CLUSTER_MERGE_DIST_SQ: f32 = 0.005;

/// Normalized radial plateau where spatial weight stays at `1.0`.
const SPATIAL_SATURATED_THRESHOLD: f32 = 0.30;

/// Minimum chroma for a cluster to qualify as a vibrant accent.
const VIBRANT_MIN_CHROMA: f32 = 0.05;

/// Minimum hue separation (degrees) for accent diversity bonus.
const ACCENT_HUE_DIVERSITY_DEG: f32 = 35.0;

/// Minimum hue separation (degrees) for secondary ambient selection.
const SECONDARY_HUE_DIST_DEG: f32 = 45.0;

/// Minimum chroma for a cluster to be treated as non-achromatic for secondary hue selection.
const SECONDARY_MIN_CHROMA: f32 = 0.02;

/// Minimum WCAG AA contrast ratio between `surface_tint` and `accent_luminous`.
const WCAG_AA_CONTRAST: f32 = 4.5;

/// Maximum cover-art width/height accepted for palette extraction.
const MAX_PALETTE_IMAGE_DIM: u32 = 4096;

/// Maximum decoded pixel allocation (32 MiB) accepted for palette extraction.
const MAX_PALETTE_DECODED_BYTES: u64 = 32 * 1024 * 1024;

/// Extract an [`AdaptivePalette`] from encoded image bytes.
/// Any decode failure yields [`AdaptivePalette::default`].
pub fn extract_palette_from_bytes(bytes: &[u8]) -> AdaptivePalette {
    extract_palette_inner(bytes).unwrap_or_default()
}

fn decode_bounded_palette_image_with_limits(
    bytes: &[u8],
    max_dim: u32,
    max_decoded_bytes: u64,
) -> Result<image::DynamicImage, image::ImageError> {
    let dim_reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(image::ImageError::IoError)?;
    let (width, height) = dim_reader.into_dimensions()?;
    if width == 0
        || height == 0
        || width > max_dim
        || height > max_dim
        || u64::from(width)
            .saturating_mul(u64::from(height))
            .saturating_mul(4)
            > max_decoded_bytes
    {
        return Err(image::ImageError::Limits(
            image::error::LimitError::from_kind(image::error::LimitErrorKind::DimensionError),
        ));
    }

    let mut limits = image::Limits::default();
    limits.max_image_width = Some(max_dim);
    limits.max_image_height = Some(max_dim);
    limits.max_alloc = Some(max_decoded_bytes);

    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(image::ImageError::IoError)?;
    reader.limits(limits);
    reader.decode()
}

fn decode_bounded_palette_image(bytes: &[u8]) -> Result<image::DynamicImage, image::ImageError> {
    decode_bounded_palette_image_with_limits(
        bytes,
        MAX_PALETTE_IMAGE_DIM,
        MAX_PALETTE_DECODED_BYTES,
    )
}

/// Extract an [`AdaptivePalette`] from encoded image bytes.
pub fn extract_palette_inner(bytes: &[u8]) -> Result<AdaptivePalette, image::ImageError> {
    let image = decode_bounded_palette_image(bytes)?;
    let small = match &image {
        image::DynamicImage::ImageRgb8(rgb) => {
            image::imageops::resize(rgb, SAMPLE, SAMPLE, image::imageops::FilterType::Triangle)
        }
        _ => image
            .resize_exact(SAMPLE, SAMPLE, image::imageops::FilterType::Triangle)
            .into_rgb8(),
    };

    let mut samples: Vec<([f32; 3], f32)> = Vec::with_capacity((SAMPLE * SAMPLE) as usize);
    let mut lightness_sum = 0.0_f32;
    for (x, y, pixel) in small.enumerate_pixels() {
        let image::Rgb([r, g, b]) = *pixel;
        let lab_pixel = srgb8_to_oklab(r, g, b);
        lightness_sum += lab_pixel[0];

        let chroma = (lab_pixel[1] * lab_pixel[1] + lab_pixel[2] * lab_pixel[2]).sqrt();
        let spatial_w = center_priority_weight(x, y, SAMPLE);
        let weight = spatial_w * (0.3 + 0.7 * (chroma / 0.25).min(1.0));
        samples.push((lab_pixel, weight));
    }
    if samples.is_empty() {
        return Ok(AdaptivePalette::default());
    }
    let average_lightness = lightness_sum / samples.len() as f32;
    let is_light_art = average_lightness > LIGHT_ART_THRESHOLD;

    let clusters = cluster_oklab(&samples);
    let (dominant, accent, secondary) = select_palette_roles(&clusters);
    let [dom_l, dom_c, dom_h] = dominant;
    let [acc_l, acc_c, acc_h] = accent;
    let [sec_l, sec_c, sec_h] = secondary;

    let mut surface_l = (dom_l * 0.55).clamp(0.13, 0.18);
    let surface_c = dom_c.clamp(0.02, 0.045);
    let mut accent_l = acc_l.clamp(0.60, 0.85);
    let accent_c = acc_c.clamp(0.09, 0.19);
    enforce_wcag_aa_contrast(
        &mut surface_l,
        surface_c,
        dom_h,
        &mut accent_l,
        accent_c,
        acc_h,
    );

    Ok(AdaptivePalette {
        ambient_primary: oklch_css(dom_l.clamp(0.22, 0.40), dom_c.clamp(0.03, 0.12), dom_h),
        ambient_secondary: oklch_css(sec_l, sec_c, sec_h),
        accent_luminous: oklch_css(accent_l, accent_c, acc_h),
        surface_tint: oklch_css(surface_l, surface_c, dom_h),
        is_light_art,
    })
}

/// Center-priority spatial weight (`1.0` inside `SPATIAL_SATURATED_THRESHOLD`,
/// decaying linearly to `0.1` at the outer edges).
fn center_priority_weight(x: u32, y: u32, side: u32) -> f32 {
    let nx = (x as f32 + 0.5) / side as f32 * 2.0 - 1.0;
    let ny = (y as f32 + 0.5) / side as f32 * 2.0 - 1.0;
    let r = ((nx * nx + ny * ny) * 0.5).sqrt();
    let t =
        ((r - SPATIAL_SATURATED_THRESHOLD) / (1.0 - SPATIAL_SATURATED_THRESHOLD)).clamp(0.0, 1.0);
    1.0 - 0.9 * t
}

fn oklab_dist_sq(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dl = a[0] - b[0];
    let da = a[1] - b[1];
    let db = a[2] - b[2];
    dl * dl + da * da + db * db
}

fn angular_hue_distance(h1: f32, h2: f32) -> f32 {
    let diff = (h1 - h2).abs().rem_euclid(360.0);
    diff.min(360.0 - diff)
}

#[derive(Clone, Copy)]
struct ColorCluster {
    oklch: [f32; 3],
    weight: f32,
}

/// Deterministic farthest-point-seeded weighted Oklab K-means (`K = 4`,
/// up to 16 iterations) with close-cluster merging (`dist^2 < 0.005`).
// Adapted from si14/okmain (MIT OR Apache-2.0) and SashimiEthan/tonal-oklch (MIT).
fn cluster_oklab(samples: &[([f32; 3], f32)]) -> Vec<ColorCluster> {
    let mut seed_idx = 0;
    let mut best_w = -1.0_f32;
    for (i, &(_, w)) in samples.iter().enumerate() {
        if w > best_w {
            best_w = w;
            seed_idx = i;
        }
    }

    let mut centroids = Vec::with_capacity(KMEANS_CLUSTERS);
    centroids.push(samples[seed_idx].0);

    for _ in 1..KMEANS_CLUSTERS {
        let mut far_idx = 0;
        let mut far_score = -1.0_f32;
        for (i, &(lab, w)) in samples.iter().enumerate() {
            let min_d2 = centroids
                .iter()
                .map(|&c| oklab_dist_sq(lab, c))
                .fold(f32::INFINITY, f32::min);
            let score = min_d2 * w;
            if score > far_score {
                far_score = score;
                far_idx = i;
            }
        }
        centroids.push(samples[far_idx].0);
    }

    let mut cluster_weights = vec![0.0_f32; KMEANS_CLUSTERS];

    for _ in 0..KMEANS_MAX_ITERS {
        let mut sums = [[0.0_f32; 3]; KMEANS_CLUSTERS];
        cluster_weights.fill(0.0);

        for &(lab, w) in samples {
            let mut best_k = 0;
            let mut best_d2 = oklab_dist_sq(lab, centroids[0]);
            for (k, &c) in centroids.iter().enumerate().skip(1) {
                let d2 = oklab_dist_sq(lab, c);
                if d2 < best_d2 {
                    best_d2 = d2;
                    best_k = k;
                }
            }
            cluster_weights[best_k] += w;
            sums[best_k][0] += lab[0] * w;
            sums[best_k][1] += lab[1] * w;
            sums[best_k][2] += lab[2] * w;
        }

        let mut max_shift = 0.0_f32;
        for k in 0..KMEANS_CLUSTERS {
            let w = cluster_weights[k];
            if w > 0.0 {
                let next = [sums[k][0] / w, sums[k][1] / w, sums[k][2] / w];
                max_shift = max_shift.max(oklab_dist_sq(centroids[k], next));
                centroids[k] = next;
            }
        }
        if max_shift < 1e-6 {
            break;
        }
    }

    let mut merged: Vec<([f32; 3], f32)> = centroids
        .into_iter()
        .zip(cluster_weights)
        .filter(|&(_, w)| w > 0.0)
        .collect();

    loop {
        let mut best_pair: Option<(usize, usize, f32)> = None;
        for i in 0..merged.len() {
            for j in (i + 1)..merged.len() {
                let d2 = oklab_dist_sq(merged[i].0, merged[j].0);
                if d2 < CLUSTER_MERGE_DIST_SQ && best_pair.is_none_or(|(_, _, cur)| d2 < cur) {
                    best_pair = Some((i, j, d2));
                }
            }
        }
        let Some((i, j, _)) = best_pair else {
            break;
        };
        let (ci, wi) = merged[i];
        let (cj, wj) = merged[j];
        let w = wi + wj;
        merged[i] = (
            [
                (ci[0] * wi + cj[0] * wj) / w,
                (ci[1] * wi + cj[1] * wj) / w,
                (ci[2] * wi + cj[2] * wj) / w,
            ],
            w,
        );
        merged.remove(j);
    }

    merged.sort_by(|a, b| b.1.total_cmp(&a.1));
    merged
        .into_iter()
        .map(|(lab, weight)| ColorCluster {
            oklch: oklab_to_oklch(lab[0], lab[1], lab[2]),
            weight,
        })
        .collect()
}

/// Select `ambient_primary`, `accent_luminous`, and `ambient_secondary` from
/// sorted Oklab clusters, preferring hue-diverse vibrant accents and distinct
/// secondary hues before falling back to a 150-degree offset on monochrome art.
fn select_palette_roles(clusters: &[ColorCluster]) -> ([f32; 3], [f32; 3], [f32; 3]) {
    let dominant = clusters[0].oklch;
    let [_, dom_c, dom_h] = dominant;
    let total_weight: f32 = clusters.iter().map(|c| c.weight).sum::<f32>().max(1e-6);

    let mut best_accent_score = 0.0_f32;
    let mut accent = dominant;
    for cluster in clusters {
        let [_, c, h] = cluster.oklch;
        if c < VIBRANT_MIN_CHROMA {
            continue;
        }
        let diversity_bonus = if angular_hue_distance(h, dom_h) >= ACCENT_HUE_DIVERSITY_DEG {
            1.5
        } else {
            1.0
        };
        let score = c * (cluster.weight / total_weight).sqrt() * diversity_bonus;
        if score > best_accent_score {
            best_accent_score = score;
            accent = cluster.oklch;
        }
    }

    let secondary_cluster = clusters.iter().skip(1).find(|cluster| {
        let [_, c, h] = cluster.oklch;
        c >= SECONDARY_MIN_CHROMA && angular_hue_distance(h, dom_h) >= SECONDARY_HUE_DIST_DEG
    });

    let secondary = match secondary_cluster {
        Some(cluster) => [
            cluster.oklch[0].clamp(0.18, 0.32),
            cluster.oklch[1].clamp(0.04, 0.08),
            cluster.oklch[2],
        ],
        None => [
            0.22,
            dom_c.clamp(0.04, 0.08),
            (dom_h + 150.0).rem_euclid(360.0),
        ],
    };

    (dominant, accent, secondary)
}

/// Ensure WCAG AA contrast (`>= 4.5`) between `surface_tint` and
/// `accent_luminous` while staying strictly within the legibility bands.
fn enforce_wcag_aa_contrast(
    surface_l: &mut f32,
    surface_c: f32,
    surface_h: f32,
    accent_l: &mut f32,
    accent_c: f32,
    accent_h: f32,
) {
    let contrast_at = |sl: f32, al: f32| {
        let s_lum = wcag_luminance(oklab_to_lrgb(oklch_to_oklab(sl, surface_c, surface_h)));
        let a_lum = wcag_luminance(oklab_to_lrgb(oklch_to_oklab(al, accent_c, accent_h)));
        wcag_contrast(s_lum, a_lum)
    };

    while contrast_at(*surface_l, *accent_l) < WCAG_AA_CONTRAST && *accent_l < 0.85 {
        *accent_l = (*accent_l + 0.01).min(0.85);
    }
    while contrast_at(*surface_l, *accent_l) < WCAG_AA_CONTRAST && *surface_l > 0.13 {
        *surface_l = (*surface_l - 0.005).max(0.13);
    }
}

/// Convert Oklch `[L, C, H]` (hue in degrees) to Oklab `[L, a, b]`.
pub fn oklch_to_oklab(l: f32, c: f32, h: f32) -> [f32; 3] {
    let rad = h.to_radians();
    [l, c * rad.cos(), c * rad.sin()]
}

/// Convert Oklab `[L, a, b]` to linear sRGB `[r, g, b]`.
// Adapted from si14/okmain (MIT OR Apache-2.0) and SashimiEthan/tonal-oklch (MIT).
#[allow(clippy::excessive_precision)]
pub fn oklab_to_lrgb(lab: [f32; 3]) -> [f32; 3] {
    let [l, a, b] = lab;
    let l_ = l + 0.3963377774 * a + 0.2158037573 * b;
    let m_ = l - 0.1055613458 * a - 0.0638541728 * b;
    let s_ = l - 0.0894841775 * a - 1.2914855480 * b;

    let l_cubed = l_ * l_ * l_;
    let m_cubed = m_ * m_ * m_;
    let s_cubed = s_ * s_ * s_;

    [
        4.0767416621 * l_cubed - 3.3077115913 * m_cubed + 0.2309699292 * s_cubed,
        -1.2684380046 * l_cubed + 2.6097574011 * m_cubed - 0.3413193965 * s_cubed,
        -0.0041960863 * l_cubed - 0.7034186147 * m_cubed + 1.7076147010 * s_cubed,
    ]
}

/// Compute WCAG 2.x relative luminance from linear sRGB `[r, g, b]`.
pub fn wcag_luminance(lrgb: [f32; 3]) -> f32 {
    0.2126 * lrgb[0].clamp(0.0, 1.0)
        + 0.7152 * lrgb[1].clamp(0.0, 1.0)
        + 0.0722 * lrgb[2].clamp(0.0, 1.0)
}

/// Compute WCAG 2.x contrast ratio between two relative luminances.
pub fn wcag_contrast(lum1: f32, lum2: f32) -> f32 {
    let (hi, lo) = if lum1 >= lum2 {
        (lum1, lum2)
    } else {
        (lum2, lum1)
    };
    (hi + 0.05) / (lo + 0.05)
}

fn srgb_channel_to_linear(channel: u8) -> f32 {
    let channel = channel as f32 / 255.0;
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

static SRGB_TO_LINEAR_LUT: LazyLock<[f32; 256]> =
    LazyLock::new(|| std::array::from_fn(|i| srgb_channel_to_linear(i as u8)));

/// Convert an 8-bit sRGB triple to Oklab `[L, a, b]` via linear sRGB.
#[allow(clippy::excessive_precision)]
pub fn srgb8_to_oklab(r: u8, g: u8, b: u8) -> [f32; 3] {
    let lut = &*SRGB_TO_LINEAR_LUT;
    let r = lut[r as usize];
    let g = lut[g as usize];
    let b = lut[b as usize];

    // Linear sRGB -> LMS (M1), cube-rooted, then LMS' -> Oklab (M2).
    let l = 0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b;
    let m = 0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b;
    let s = 0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b;

    let l_ = l.cbrt();
    let m_ = m.cbrt();
    let s_ = s.cbrt();

    [
        0.2104542553 * l_ + 0.7936177850 * m_ - 0.0040720468 * s_,
        1.9779984951 * l_ - 2.4285922050 * m_ + 0.4505937099 * s_,
        0.0259040371 * l_ + 0.7827717662 * m_ - 0.8086757660 * s_,
    ]
}

/// Convert Oklab `[L, a, b]` to Oklch `[L, C, H]` with `H` in degrees in
/// `0..360`.
pub fn oklab_to_oklch(l: f32, a: f32, b: f32) -> [f32; 3] {
    let chroma = (a * a + b * b).sqrt();
    let hue = b.atan2(a).to_degrees().rem_euclid(360.0);
    [l, chroma, hue]
}

/// Format an Oklch colour as the CSS `oklch(L C H)` functional notation.
pub fn oklch_css(l: f32, c: f32, h: f32) -> String {
    format!("oklch({:.3} {:.3} {:.1})", l, c, h.rem_euclid(360.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn png_bytes(color: [u8; 3], side: u32) -> Vec<u8> {
        let image = image::RgbImage::from_fn(side, side, |_, _| image::Rgb(color));
        let dynamic = image::DynamicImage::ImageRgb8(image);
        let mut buffer = Cursor::new(Vec::new());
        dynamic
            .write_to(&mut buffer, image::ImageFormat::Png)
            .expect("PNG encode");
        buffer.into_inner()
    }

    /// Parse one `oklch(L C H)` string back into floats.
    fn parse_oklch(css: &str) -> [f32; 3] {
        let inner = css
            .strip_prefix("oklch(")
            .and_then(|s| s.strip_suffix(')'))
            .unwrap_or_else(|| panic!("{css} is not oklch(...) notation"));
        let parts: Vec<f32> = inner
            .split_whitespace()
            .map(|part| part.parse().expect("oklch component"))
            .collect();
        assert_eq!(parts.len(), 3, "{css} must have L C H");
        parts.try_into().expect("three components")
    }

    fn assert_legible(palette: &AdaptivePalette) {
        for css in [
            &palette.ambient_primary,
            &palette.ambient_secondary,
            &palette.accent_luminous,
            &palette.surface_tint,
        ] {
            let [l, c, h] = parse_oklch(css);
            assert!(l > 0.0 && l <= 1.0, "L out of range in {css}");
            assert!(c >= 0.0, "negative chroma in {css}");
            assert!((0.0..360.0).contains(&h), "hue out of range in {css}");
        }
        let surface = parse_oklch(&palette.surface_tint);
        assert!(
            surface[0] <= 0.20,
            "surface too light: {}",
            palette.surface_tint
        );
        let ambient = parse_oklch(&palette.ambient_primary);
        assert!(
            ambient[0] <= 0.42,
            "ambient too light: {}",
            palette.ambient_primary
        );
        let accent = parse_oklch(&palette.accent_luminous);
        assert!(
            accent[0] >= 0.58,
            "accent too dark: {}",
            palette.accent_luminous
        );
        assert!(
            accent[1] >= 0.085,
            "accent washed out: {}",
            palette.accent_luminous
        );
    }

    #[test]
    fn oklab_reference_values() {
        // Reference values from Björn Ottosson's sRGB->Oklab table.
        let red = srgb8_to_oklab(255, 0, 0);
        assert!((red[0] - 0.627_955).abs() < 2e-3, "{red:?}");
        assert!((red[1] - 0.224_863).abs() < 2e-3, "{red:?}");
        assert!((red[2] - 0.125_846).abs() < 2e-3, "{red:?}");

        let green = srgb8_to_oklab(0, 255, 0);
        assert!((green[0] - 0.866_440).abs() < 2e-3, "{green:?}");
        assert!((green[1] - -0.233_888).abs() < 2e-3, "{green:?}");
        assert!((green[2] - 0.179_498).abs() < 2e-3, "{green:?}");

        let blue = srgb8_to_oklab(0, 0, 255);
        assert!((blue[0] - 0.452_014).abs() < 2e-3, "{blue:?}");
        assert!((blue[1] - -0.032_457).abs() < 2e-3, "{blue:?}");
        assert!((blue[2] - -0.311_528).abs() < 2e-3, "{blue:?}");

        let white = srgb8_to_oklab(255, 255, 255);
        assert!((white[0] - 1.0).abs() < 1e-4, "{white:?}");
        assert!(white[1].abs() < 1e-4, "{white:?}");
        assert!(white[2].abs() < 1e-4, "{white:?}");
    }

    #[test]
    fn oklch_css_format() {
        let css = oklch_css(0.28, 0.09, 285.0);
        assert_eq!(css, "oklch(0.280 0.090 285.0)");
        // Hue wraps into 0..360.
        let wrapped = oklch_css(0.5, 0.1, -45.0);
        assert_eq!(wrapped, "oklch(0.500 0.100 315.0)");
    }

    #[test]
    fn orange_cover_yields_orange_accent_and_legible_bands() {
        // Vivid but not light: Oklab L ~ 0.60, hue ~ 47 deg.
        let bytes = png_bytes([200, 90, 20], 64);
        let palette = extract_palette_from_bytes(&bytes);
        assert_legible(&palette);
        let accent = parse_oklch(&palette.accent_luminous);
        assert!(
            (25.0..100.0).contains(&accent[2]),
            "accent hue {} should be orange",
            accent[2]
        );
        let ambient = parse_oklch(&palette.ambient_primary);
        assert!(
            (25.0..100.0).contains(&ambient[2]),
            "dominant hue {} should follow the artwork",
            ambient[2]
        );
        assert!(
            !palette.is_light_art,
            "vivid orange on 64px is not light art"
        );
    }

    #[test]
    fn white_cover_reports_light_art() {
        let palette = extract_palette_from_bytes(&png_bytes([255, 255, 255], 48));
        assert!(palette.is_light_art);
        assert_legible(&palette);
    }

    #[test]
    fn dark_cover_reports_dark_art() {
        let palette = extract_palette_from_bytes(&png_bytes([8, 8, 14], 48));
        assert!(!palette.is_light_art);
        assert_legible(&palette);
    }

    #[test]
    fn two_tone_cover_keeps_dominant_hue() {
        // Left three quarters dark orange, right quarter white: the
        // consolidated orange bucket must beat the chroma-less white spread.
        let mut image = image::RgbImage::new(64, 64);
        for (x, _, pixel) in image.enumerate_pixels_mut() {
            *pixel = if x < 48 {
                image::Rgb([200, 90, 20])
            } else {
                image::Rgb([255, 255, 255])
            };
        }
        let mut buffer = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image)
            .write_to(&mut buffer, image::ImageFormat::Png)
            .expect("PNG encode");
        let palette = extract_palette_from_bytes(&buffer.into_inner());
        assert_legible(&palette);
        let ambient = parse_oklch(&palette.ambient_primary);
        assert!(
            (25.0..100.0).contains(&ambient[2]),
            "dominant hue {} should stay orange",
            ambient[2]
        );
        assert!(palette.is_light_art);
    }

    #[test]
    fn invalid_bytes_fall_back_to_default() {
        let palette = extract_palette_from_bytes(b"definitely not an image");
        assert_eq!(palette, AdaptivePalette::default());
        let empty = extract_palette_from_bytes(&[]);
        assert_eq!(empty, AdaptivePalette::default());
    }

    #[test]
    fn multi_hue_cover_separates_primary_and_secondary() {
        let mut image = image::RgbImage::new(64, 64);
        for (x, _, pixel) in image.enumerate_pixels_mut() {
            *pixel = if x < 42 {
                image::Rgb([25, 70, 210])
            } else {
                image::Rgb([220, 60, 40])
            };
        }
        let mut buffer = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image)
            .write_to(&mut buffer, image::ImageFormat::Png)
            .expect("PNG encode");
        let palette = extract_palette_from_bytes(&buffer.into_inner());
        assert_legible(&palette);

        let primary = parse_oklch(&palette.ambient_primary);
        let secondary = parse_oklch(&palette.ambient_secondary);
        assert!(
            (220.0..290.0).contains(&primary[2]),
            "primary hue {} should be blue",
            primary[2]
        );
        assert!(
            secondary[2] < 60.0 || secondary[2] > 340.0,
            "secondary hue {} should pick the red-orange region",
            secondary[2]
        );
        assert!(
            angular_hue_distance(primary[2], secondary[2]) >= 45.0,
            "primary {} and secondary {} must stay distinct",
            primary[2],
            secondary[2]
        );
    }

    #[test]
    fn monochrome_cover_falls_back_to_offset_secondary_hue() {
        let bytes = png_bytes([200, 90, 20], 64);
        let palette = extract_palette_from_bytes(&bytes);
        let primary = parse_oklch(&palette.ambient_primary);
        let secondary = parse_oklch(&palette.ambient_secondary);
        let expected_h = (primary[2] + 150.0).rem_euclid(360.0);
        assert!(
            angular_hue_distance(secondary[2], expected_h) < 1.0,
            "monochrome secondary hue {} should fall back to {}",
            secondary[2],
            expected_h
        );
    }

    #[test]
    fn wcag_aa_contrast_guaranteed_between_surface_and_accent() {
        for color in [
            [200, 90, 20],
            [20, 40, 210],
            [255, 255, 255],
            [8, 8, 14],
            [110, 30, 180],
        ] {
            let palette = extract_palette_from_bytes(&png_bytes(color, 48));
            assert_legible(&palette);
            let s = parse_oklch(&palette.surface_tint);
            let a = parse_oklch(&palette.accent_luminous);
            let s_lum = wcag_luminance(oklab_to_lrgb(oklch_to_oklab(s[0], s[1], s[2])));
            let a_lum = wcag_luminance(oklab_to_lrgb(oklch_to_oklab(a[0], a[1], a[2])));
            let contrast = wcag_contrast(s_lum, a_lum);
            assert!(
                contrast >= 4.5,
                "contrast {contrast:.2} < 4.5 for {color:?} (surface {:?}, accent {:?})",
                s,
                a
            );
        }
    }

    #[test]
    fn oversized_dimensions_are_rejected_before_decoding() {
        let bytes = png_bytes([100, 120, 140], 48);
        let err = decode_bounded_palette_image_with_limits(&bytes, 32, 1024 * 1024).unwrap_err();
        assert!(matches!(err, image::ImageError::Limits(_)));

        let alloc_err =
            decode_bounded_palette_image_with_limits(&bytes, 48, 48 * 48 * 4 - 1).unwrap_err();
        assert!(matches!(alloc_err, image::ImageError::Limits(_)));

        assert!(decode_bounded_palette_image_with_limits(&bytes, 48, 48 * 48 * 4).is_ok());
    }

    #[test]
    fn srgb_to_linear_lut_is_bit_exact_and_rgba_resize_matches_rgb() {
        for v in 0u8..=255 {
            assert_eq!(
                SRGB_TO_LINEAR_LUT[v as usize].to_bits(),
                srgb_channel_to_linear(v).to_bits(),
                "channel {v}"
            );
        }

        let mut rgb = image::RgbImage::new(96, 96);
        let mut rgba = image::RgbaImage::new(96, 96);
        for y in 0..96 {
            for x in 0..96 {
                let c = if x < 60 { [25, 70, 210] } else { [220, 60, 40] };
                rgb.put_pixel(x, y, image::Rgb(c));
                rgba.put_pixel(x, y, image::Rgba([c[0], c[1], c[2], 255]));
            }
        }
        let mut rgb_png = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(rgb)
            .write_to(&mut rgb_png, image::ImageFormat::Png)
            .expect("RGB PNG");
        let mut rgba_png = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(rgba)
            .write_to(&mut rgba_png, image::ImageFormat::Png)
            .expect("RGBA PNG");

        assert_eq!(
            extract_palette_from_bytes(&rgba_png.into_inner()),
            extract_palette_from_bytes(&rgb_png.into_inner())
        );
    }
}
