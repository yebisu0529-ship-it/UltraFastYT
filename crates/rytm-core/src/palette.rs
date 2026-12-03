//! Perceptual cover-art palette extraction.
//!
//! [`extract_palette_from_bytes`] decodes an image from raw bytes
//! (PNG/JPEG/WebP per the workspace `image` features), downsamples it to
//! 24x24, converts every pixel linear sRGB -> Oklab (Björn Ottosson's
//! reference transform) -> Oklch and derives an [`AdaptivePalette`] of
//! `oklch(L C H)` CSS strings.
//!
//! Legibility guarantee: the returned luminance bands are clamped so a dark
//! UI never becomes unreadable, regardless of the artwork —
//! * `surface_tint` stays very dark (`L` 0.13-0.18),
//! * `ambient_primary` stays dark (`L` 0.22-0.40),
//! * `accent_luminous` stays bright (`L` 0.60-0.85) with enough chroma
//!   (`C` 0.09-0.19) to read as a colour, not grey.
//!
//! Whether the source art itself is light is reported separately through
//! `AdaptivePalette::is_light_art` (average Oklab lightness above
//! [`LIGHT_ART_THRESHOLD`]) so the shell can adapt independently.
//!
//! Unparseable input falls back to [`AdaptivePalette::default`].

use crate::types::AdaptivePalette;

/// Downsample target side length in pixels.
const SAMPLE: u32 = 24;

/// Average Oklab `L` above which artwork counts as light.
const LIGHT_ART_THRESHOLD: f32 = 0.62;

/// Hue histogram resolution for the dominant/vibrant search (10 deg bins).
const HUE_BINS: usize = 36;

/// Minimum mean chroma for a hue bucket to qualify as the vibrant accent.
const VIBRANT_MIN_CHROMA: f32 = 0.05;

/// Extract an [`AdaptivePalette`] from encoded image bytes.
/// Any decode failure yields [`AdaptivePalette::default`].
pub fn extract_palette_from_bytes(bytes: &[u8]) -> AdaptivePalette {
    extract_palette_inner(bytes).unwrap_or_default()
}

/// Extract an [`AdaptivePalette`] from encoded image bytes.
pub fn extract_palette_inner(bytes: &[u8]) -> Result<AdaptivePalette, image::ImageError> {
    let image = image::load_from_memory(bytes)?;
    let rgb = image.to_rgb8();
    let small = image::imageops::resize(
        &rgb,
        SAMPLE,
        SAMPLE,
        image::imageops::FilterType::Triangle,
    );

    let mut lab: Vec<[f32; 3]> = Vec::with_capacity((SAMPLE * SAMPLE) as usize);
    let mut lightness_sum = 0.0_f32;
    for pixel in small.pixels() {
        let image::Rgb([r, g, b]) = *pixel;
        let lab_pixel = srgb8_to_oklab(r, g, b);
        lightness_sum += lab_pixel[0];
        lab.push(lab_pixel);
    }
    if lab.is_empty() {
        return Ok(AdaptivePalette::default());
    }
    let average_lightness = lightness_sum / lab.len() as f32;
    let is_light_art = average_lightness > LIGHT_ART_THRESHOLD;

    let (dominant, vibrant) = pick_colors(&lab);
    let [dom_l, dom_c, dom_h] = dominant;
    let [acc_l, acc_c, acc_h] = vibrant.unwrap_or(dominant);

    Ok(AdaptivePalette {
        ambient_primary: oklch_css(
            dom_l.clamp(0.22, 0.40),
            dom_c.clamp(0.03, 0.12),
            dom_h,
        ),
        ambient_secondary: oklch_css(
            0.22,
            dom_c.clamp(0.04, 0.08),
            (dom_h + 150.0).rem_euclid(360.0),
        ),
        accent_luminous: oklch_css(acc_l.clamp(0.60, 0.85), acc_c.clamp(0.09, 0.19), acc_h),
        surface_tint: oklch_css(
            (dom_l * 0.55).clamp(0.13, 0.18),
            dom_c.clamp(0.02, 0.045),
            dom_h,
        ),
        is_light_art,
    })
}

/// Pick the dominant colour (largest lightness/chroma/hue bucket) and the
/// vibrant accent (best-scoring hue bucket) from the Oklab pixels.
/// Returns `(dominant_oklch, Option<vibrant_oklch>)`.
fn pick_colors(lab: &[[f32; 3]]) -> ([f32; 3], Option<[f32; 3]>) {
    let total = lab.len() as f32;

    // Dominant: 3D histogram over hue (36), lightness (5) and chroma (6)
    // buckets; the most populated bucket's mean colour wins.
    let bin_count = HUE_BINS * 5 * 6;
    let mut dom_count = vec![0_u32; bin_count];
    let mut dom_sum = vec![[0.0_f32; 3]; bin_count]; // sums of l, a, b
    for &[l, a, b] in lab {
        let [_, c, h] = oklab_to_oklch(l, a, b);
        let hue_bin = ((h / 10.0) as usize).min(HUE_BINS - 1);
        let light_bin = ((l * 5.0) as usize).min(4);
        let chroma_bin = ((c * 15.0) as usize).min(5);
        let index = (hue_bin * 5 + light_bin) * 6 + chroma_bin;
        dom_count[index] += 1;
        dom_sum[index][0] += l;
        dom_sum[index][1] += a;
        dom_sum[index][2] += b;
    }
    let mut best = 0;
    for index in 1..bin_count {
        if dom_count[index] > dom_count[best] {
            best = index;
        }
    }
    let count = dom_count[best].max(1) as f32;
    let dominant = oklab_to_oklch(
        dom_sum[best][0] / count,
        dom_sum[best][1] / count,
        dom_sum[best][2] / count,
    );

    // Vibrant: per-hue-bucket accumulation; a bucket scores by its mean
    // chroma weighted by sqrt(share of pixels) so a sizeable colourful region
    // beats both noise and an over-dominant dull background.
    let mut vib_count = vec![0_u32; HUE_BINS];
    let mut vib_sum_l = vec![0.0_f32; HUE_BINS];
    let mut vib_sum_c = vec![0.0_f32; HUE_BINS];
    let mut vib_sum_cos = vec![0.0_f32; HUE_BINS];
    let mut vib_sum_sin = vec![0.0_f32; HUE_BINS];
    for &[l, a, b] in lab {
        let [_, c, h] = oklab_to_oklch(l, a, b);
        let hue_bin = ((h / 10.0) as usize).min(HUE_BINS - 1);
        vib_count[hue_bin] += 1;
        vib_sum_l[hue_bin] += l;
        vib_sum_c[hue_bin] += c;
        vib_sum_cos[hue_bin] += h.to_radians().cos();
        vib_sum_sin[hue_bin] += h.to_radians().sin();
    }
    let mut best_score = 0.0_f32;
    let mut vibrant = None;
    for hue_bin in 0..HUE_BINS {
        if vib_count[hue_bin] == 0 {
            continue;
        }
        let count = vib_count[hue_bin] as f32;
        let mean_chroma = vib_sum_c[hue_bin] / count;
        if mean_chroma < VIBRANT_MIN_CHROMA {
            continue;
        }
        let score = mean_chroma * (count / total).sqrt();
        if score > best_score {
            best_score = score;
            let mean_hue = f32::atan2(vib_sum_sin[hue_bin], vib_sum_cos[hue_bin])
                .to_degrees()
                .rem_euclid(360.0);
            vibrant = Some([vib_sum_l[hue_bin] / count, mean_chroma, mean_hue]);
        }
    }

    (dominant, vibrant)
}

/// Convert an 8-bit sRGB triple to Oklab `[L, a, b]` via linear sRGB.
pub fn srgb8_to_oklab(r: u8, g: u8, b: u8) -> [f32; 3] {
    fn linear(channel: u8) -> f32 {
        let channel = channel as f32 / 255.0;
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    }
    let r = linear(r);
    let g = linear(g);
    let b = linear(b);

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
        assert!(surface[0] <= 0.20, "surface too light: {}", palette.surface_tint);
        let ambient = parse_oklch(&palette.ambient_primary);
        assert!(ambient[0] <= 0.42, "ambient too light: {}", palette.ambient_primary);
        let accent = parse_oklch(&palette.accent_luminous);
        assert!(accent[0] >= 0.58, "accent too dark: {}", palette.accent_luminous);
        assert!(accent[1] >= 0.085, "accent washed out: {}", palette.accent_luminous);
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
        assert!(!palette.is_light_art, "vivid orange on 64px is not light art");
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
            *pixel = if x < 48 { image::Rgb([200, 90, 20]) } else { image::Rgb([255, 255, 255]) };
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
}
