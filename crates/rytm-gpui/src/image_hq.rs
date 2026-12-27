use std::io::Cursor;
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use fast_image_resize::{
    FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer,
    images::{Image, ImageRef},
};
use image::{Frame, ImageReader, Limits, RgbaImage};
use smallvec::smallvec;

/// Default maximum width/height for bounded image decoding.
pub const DEFAULT_MAX_IMAGE_DIM: u32 = 4096;
/// Default maximum decoded RGBA byte budget (32 MiB).
pub const DEFAULT_MAX_DECODED_BYTES: usize = 32 * 1024 * 1024;

/// Resampling filter used by [`resize_rgba`] and [`decode_and_process_rgba`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HqFilter {
    /// 6-tap Lanczos3 convolution; crispest choice for cover downscaling.
    Lanczos3,
    /// 4-tap Catmull-Rom cubic convolution; smoother choice for upscaling.
    CatmullRom,
}

impl From<HqFilter> for ResizeAlg {
    fn from(filter: HqFilter) -> Self {
        match filter {
            HqFilter::Lanczos3 => ResizeAlg::Convolution(FilterType::Lanczos3),
            HqFilter::CatmullRom => ResizeAlg::Convolution(FilterType::CatmullRom),
        }
    }
}

/// Configuration for high-quality cover/artwork decoding, resizing, and sharpening.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HqResizeConfig {
    pub target_width: u32,
    pub target_height: u32,
    pub filter: HqFilter,
    /// When `true`, center-crops the source to match target aspect ratio (`object-fit: cover`).
    /// When `false`, resizes directly to `target_width x target_height`.
    pub fit_cover: bool,
    /// Luminance-only CAS sharpening strength in `0.0..=1.0` (0.0 disables sharpening).
    pub sharpen_strength: f32,
    /// Coring threshold in `0..=255` to suppress JPEG block noise on flat regions (e.g. 4..=8).
    pub sharpen_threshold: u8,
}

impl HqResizeConfig {
    /// Default cover-art preset (`fit_cover: true`, `Lanczos3`, mild CAS sharpening).
    pub fn cover(target_width: u32, target_height: u32) -> Self {
        Self {
            target_width,
            target_height,
            filter: HqFilter::Lanczos3,
            fit_cover: true,
            sharpen_strength: 0.30,
            sharpen_threshold: 5,
        }
    }

    /// Exact-dimension preset without cropping (`fit_cover: false`).
    pub fn exact(target_width: u32, target_height: u32, filter: HqFilter) -> Self {
        Self {
            target_width,
            target_height,
            filter,
            fit_cover: false,
            sharpen_strength: 0.0,
            sharpen_threshold: 0,
        }
    }
}

/// Validate encoded raster header dimensions and decoded RGBA byte budget
/// via [`ImageReader::into_dimensions`] without decompressing pixel data.
pub fn validate_bounded_raster_header(
    bytes: &[u8],
    max_width: u32,
    max_height: u32,
    max_decoded_bytes: usize,
) -> std::result::Result<(u32, u32), String> {
    if max_width == 0 || max_height == 0 || max_decoded_bytes == 0 {
        return Err("image decode bounds must be non-zero".to_string());
    }

    let dim_reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|err| format!("failed to detect image format: {err}"))?;
    let (width, height) = dim_reader
        .into_dimensions()
        .map_err(|err| format!("failed to read image dimensions: {err}"))?;

    if width == 0 || height == 0 {
        return Err("image has zero dimension".to_string());
    }
    if width > max_width || height > max_height {
        return Err(format!(
            "image dimensions {width}x{height} exceed limit {max_width}x{max_height}"
        ));
    }
    let decoded_bytes = u64::from(width)
        .saturating_mul(u64::from(height))
        .saturating_mul(4);
    if decoded_bytes > max_decoded_bytes as u64 {
        return Err(format!(
            "decoded RGBA size {decoded_bytes} bytes exceeds limit {max_decoded_bytes} bytes"
        ));
    }
    Ok((width, height))
}

/// Decode the first frame of encoded image bytes (JPEG/PNG/WebP) with strict
/// header dimension and memory allocation bounds.
///
/// Checks header dimensions via [`ImageReader::into_dimensions`] before
/// allocating pixel buffers, configures [`Limits`] (`max_image_width`,
/// `max_image_height`, `max_alloc`), and returns an [`RgbaImage`] of the first
/// decoded frame. Suitable for cover art and wallpaper decoding.
pub fn decode_bounded_rgba(
    bytes: &[u8],
    max_width: u32,
    max_height: u32,
    max_decoded_bytes: usize,
) -> std::result::Result<RgbaImage, String> {
    validate_bounded_raster_header(bytes, max_width, max_height, max_decoded_bytes)?;

    let mut limits = Limits::default();
    limits.max_image_width = Some(max_width);
    limits.max_image_height = Some(max_height);
    limits.max_alloc = Some(max_decoded_bytes as u64);

    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|err| format!("failed to detect image format: {err}"))?;
    reader.limits(limits);

    let dynamic = reader
        .decode()
        .map_err(|err| format!("failed to decode bounded image: {err}"))?;
    let rgba = dynamic.into_rgba8();
    if rgba.as_raw().len() > max_decoded_bytes {
        return Err(format!(
            "decoded RGBA buffer {} bytes exceeds limit {max_decoded_bytes} bytes",
            rgba.as_raw().len()
        ));
    }
    Ok(rgba)
}

/// Decode encoded image bytes (JPEG/PNG/WebP), resize with SIMD `fast_image_resize`,
/// and apply optional luminance-only Contrast Adaptive Sharpening.
pub fn decode_and_process_rgba(bytes: &[u8], cfg: HqResizeConfig) -> Result<RgbaImage> {
    let decoded = decode_bounded_rgba(
        bytes,
        DEFAULT_MAX_IMAGE_DIM,
        DEFAULT_MAX_IMAGE_DIM,
        DEFAULT_MAX_DECODED_BYTES,
    )
    .map_err(anyhow::Error::msg)?;
    enhance_image_png_or_rgba(decoded, cfg)
}

/// Resize and optionally sharpen an already-decoded [`RgbaImage`].
pub fn enhance_image_png_or_rgba(src: RgbaImage, cfg: HqResizeConfig) -> Result<RgbaImage> {
    let mut out = resize_rgba_with_fit(
        &src,
        cfg.target_width,
        cfg.target_height,
        cfg.filter,
        cfg.fit_cover,
    )?;
    if cfg.sharpen_strength > 0.0 {
        sharpen_luma_cas_inplace(&mut out, cfg.sharpen_strength, cfg.sharpen_threshold);
    }
    Ok(out)
}

/// Resize `src` to exact `dst_w x dst_h` using SIMD `fast_image_resize`.
pub fn resize_rgba(src: &RgbaImage, dst_w: u32, dst_h: u32, filter: HqFilter) -> Result<RgbaImage> {
    resize_rgba_with_fit(src, dst_w, dst_h, filter, false)
}

/// Resize `src` to `dst_w x dst_h`, optionally center-cropping (`fit_cover`) to preserve aspect ratio.
pub fn resize_rgba_with_fit(
    src: &RgbaImage,
    dst_w: u32,
    dst_h: u32,
    filter: HqFilter,
    fit_cover: bool,
) -> Result<RgbaImage> {
    let src_w = src.width();
    let src_h = src.height();
    ensure!(src_w > 0 && src_h > 0, "source image has zero dimension");
    ensure!(dst_w > 0 && dst_h > 0, "target image has zero dimension");

    if src_w == dst_w && src_h == dst_h {
        return Ok(src.clone());
    }

    let src_view = ImageRef::new(src_w, src_h, src.as_raw(), PixelType::U8x4)
        .context("invalid source RGBA buffer for fast_image_resize")?;
    let mut dst_image = Image::new(dst_w, dst_h, PixelType::U8x4);

    let mut opts = ResizeOptions::new()
        .resize_alg(filter.into())
        .use_alpha(true);

    if fit_cover {
        let (left, top, crop_w, crop_h) = compute_cover_crop(src_w, src_h, dst_w, dst_h);
        opts = opts.crop(left as f64, top as f64, crop_w as f64, crop_h as f64);
    }

    let mut resizer = Resizer::new();
    resizer
        .resize(&src_view, &mut dst_image, Some(&opts))
        .context("fast_image_resize failed")?;

    RgbaImage::from_raw(dst_w, dst_h, dst_image.into_vec()).context("resized buffer size mismatch")
}

fn compute_cover_crop(src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> (u32, u32, u32, u32) {
    let lhs = u64::from(src_w) * u64::from(dst_h);
    let rhs = u64::from(dst_w) * u64::from(src_h);
    if lhs > rhs {
        let crop_w = ((f64::from(src_h) * f64::from(dst_w)) / f64::from(dst_h))
            .round()
            .clamp(1.0, f64::from(src_w)) as u32;
        let left = (src_w - crop_w) / 2;
        (left, 0, crop_w, src_h)
    } else if lhs < rhs {
        let crop_h = ((f64::from(src_w) * f64::from(dst_h)) / f64::from(dst_w))
            .round()
            .clamp(1.0, f64::from(src_h)) as u32;
        let top = (src_h - crop_h) / 2;
        (0, top, src_w, crop_h)
    } else {
        (0, 0, src_w, src_h)
    }
}

/// Self-contained luminance-only Contrast Adaptive Sharpening (CAS).
///
/// Uses Rec.709 luminance `Y = 0.2126*R + 0.7152*G + 0.0722*B`, 3x3 neighborhood
/// `[Y_min, Y_max]` clamping to eliminate overshoot/halos, and a coring `threshold`
/// to ignore flat-region JPEG compression noise. Preserves hue and alpha.
pub fn sharpen_luma_cas_inplace(rgba: &mut RgbaImage, strength: f32, threshold: u8) {
    let w = rgba.width() as usize;
    let h = rgba.height() as usize;
    let strength = strength.clamp(0.0, 1.0);
    if strength <= 0.0 || w < 3 || h < 3 {
        return;
    }

    let raw = rgba.as_raw();
    let mut luma = Vec::with_capacity(w * h);
    for px in raw.as_chunks::<4>().0 {
        let y = 0.2126 * f32::from(px[0]) + 0.7152 * f32::from(px[1]) + 0.0722 * f32::from(px[2]);
        luma.push(y);
    }

    let thresh = f32::from(threshold);
    let raw_mut: &mut [u8] = rgba.as_mut();

    for y in 0..h {
        let y_prev = y.saturating_sub(1);
        let y_next = (y + 1).min(h - 1);
        for x in 0..w {
            let x_prev = x.saturating_sub(1);
            let x_next = (x + 1).min(w - 1);

            let yc = luma[y * w + x];
            let yn = luma[y_prev * w + x];
            let ys = luma[y_next * w + x];
            let yw = luma[y * w + x_prev];
            let ye = luma[y * w + x_next];
            let ynw = luma[y_prev * w + x_prev];
            let yne = luma[y_prev * w + x_next];
            let ysw = luma[y_next * w + x_prev];
            let yse = luma[y_next * w + x_next];

            let y_min = yc
                .min(yn)
                .min(ys)
                .min(yw)
                .min(ye)
                .min(ynw)
                .min(yne)
                .min(ysw)
                .min(yse);
            let y_max = yc
                .max(yn)
                .max(ys)
                .max(yw)
                .max(ye)
                .max(ynw)
                .max(yne)
                .max(ysw)
                .max(yse);

            let contrast = y_max - y_min;
            if contrast <= f32::EPSILON {
                continue;
            }

            let y_blur = (yn + ys + yw + ye) * 0.25;
            let diff = yc - y_blur;
            let abs_diff = diff.abs();
            if abs_diff <= thresh {
                continue;
            }

            let cored = diff.signum() * (abs_diff - thresh);
            let adaptive_gain = strength * (1.0 - (contrast / 255.0) * 0.35);
            let y_prime = (yc + adaptive_gain * cored).clamp(y_min, y_max);
            let delta = y_prime - yc;

            let idx = (y * w + x) * 4;
            raw_mut[idx] = (f32::from(raw_mut[idx]) + delta).round().clamp(0.0, 255.0) as u8;
            raw_mut[idx + 1] = (f32::from(raw_mut[idx + 1]) + delta)
                .round()
                .clamp(0.0, 255.0) as u8;
            raw_mut[idx + 2] = (f32::from(raw_mut[idx + 2]) + delta)
                .round()
                .clamp(0.0, 255.0) as u8;
            // Alpha channel (`raw_mut[idx + 3]`) is intentionally untouched.
        }
    }
}

/// Convert an [`RgbaImage`] into a GPU-ready [`gpui::RenderImage`] (BGRA byte order).
pub fn rgba_to_render_image(mut rgba: RgbaImage) -> Arc<gpui::RenderImage> {
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(gpui::RenderImage::new(smallvec![Frame::new(rgba)]))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use image::{ImageFormat, Rgba};

    use super::*;

    fn make_checker_rgba(w: u32, h: u32) -> RgbaImage {
        let mut img = RgbaImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let v = if ((x / 4) + (y / 4)) % 2 == 0 {
                    220
                } else {
                    36
                };
                img.put_pixel(x, y, Rgba([v, v.saturating_sub(10), v / 2, 200]));
            }
        }
        img
    }

    #[test]
    fn resize_downscales_and_upscales_to_requested_dimensions() {
        let src = make_checker_rgba(64, 32);

        let down = resize_rgba(&src, 24, 24, HqFilter::Lanczos3).unwrap();
        assert_eq!(down.dimensions(), (24, 24));

        let up = resize_rgba(&src, 96, 48, HqFilter::CatmullRom).unwrap();
        assert_eq!(up.dimensions(), (96, 48));

        let cover = resize_rgba_with_fit(&src, 32, 32, HqFilter::Lanczos3, true).unwrap();
        assert_eq!(cover.dimensions(), (32, 32));
    }

    #[test]
    fn decode_and_process_roundtrips_png_bytes() {
        let src = make_checker_rgba(40, 20);
        let mut png_bytes = Vec::new();
        src.write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
            .unwrap();

        let processed = decode_and_process_rgba(&png_bytes, HqResizeConfig::cover(20, 20)).unwrap();
        assert_eq!(processed.dimensions(), (20, 20));
    }

    #[test]
    fn sharpen_preserves_alpha_and_leaves_solid_colors_untouched() {
        let mut solid = RgbaImage::from_pixel(12, 12, Rgba([120, 80, 40, 173]));
        let before = solid.clone();
        sharpen_luma_cas_inplace(&mut solid, 0.8, 4);
        assert_eq!(solid.as_raw(), before.as_raw());

        let mut edge = RgbaImage::new(12, 12);
        for y in 0..12 {
            for x in 0..12 {
                let alpha = ((x + y) * 10) as u8;
                let lum = if x >= 6 { 210 } else { 40 };
                edge.put_pixel(x, y, Rgba([lum, lum, lum, alpha]));
            }
        }
        let alphas_before: Vec<u8> = edge.pixels().map(|p| p.0[3]).collect();
        sharpen_luma_cas_inplace(&mut edge, 0.5, 4);
        let alphas_after: Vec<u8> = edge.pixels().map(|p| p.0[3]).collect();
        assert_eq!(alphas_before, alphas_after);
    }

    #[test]
    fn rgba_to_render_image_swaps_red_and_blue_channels() {
        let mut img = RgbaImage::new(2, 1);
        img.put_pixel(0, 0, Rgba([10, 20, 30, 255]));
        img.put_pixel(1, 0, Rgba([200, 100, 50, 128]));

        let render = rgba_to_render_image(img);
        assert_eq!(render.frame_count(), 1);
        let bytes = render.as_bytes(0).unwrap();
        assert_eq!(&bytes[0..4], &[30, 20, 10, 255]);
        assert_eq!(&bytes[4..8], &[50, 100, 200, 128]);
    }

    #[test]
    fn decode_bounded_rgba_enforces_dimensions_and_byte_budget() {
        let src = make_checker_rgba(64, 32);
        let mut png_bytes = Vec::new();
        src.write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
            .unwrap();

        let ok = decode_bounded_rgba(&png_bytes, 64, 32, 64 * 32 * 4).unwrap();
        assert_eq!(ok.dimensions(), (64, 32));

        let too_wide = decode_bounded_rgba(&png_bytes, 32, 32, 1024 * 1024);
        assert!(too_wide.is_err());

        let too_tall = decode_bounded_rgba(&png_bytes, 64, 16, 1024 * 1024);
        assert!(too_tall.is_err());

        let too_many_bytes = decode_bounded_rgba(&png_bytes, 64, 32, 64 * 32 * 4 - 1);
        assert!(too_many_bytes.is_err());

        assert!(decode_bounded_rgba(b"not an image", 64, 64, 1024).is_err());
    }

    #[test]
    fn validate_bounded_raster_header_checks_dimensions_and_byte_budget() {
        let src = make_checker_rgba(48, 24);
        let mut png_bytes = Vec::new();
        src.write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
            .unwrap();

        assert_eq!(
            validate_bounded_raster_header(&png_bytes, 48, 24, 48 * 24 * 4).unwrap(),
            (48, 24)
        );
        assert!(validate_bounded_raster_header(&png_bytes, 0, 24, 48 * 24 * 4).is_err());
        assert!(validate_bounded_raster_header(&png_bytes, 47, 24, 48 * 24 * 4).is_err());
        assert!(validate_bounded_raster_header(&png_bytes, 48, 23, 48 * 24 * 4).is_err());
        assert!(validate_bounded_raster_header(&png_bytes, 48, 24, 48 * 24 * 4 - 1).is_err());
        assert!(validate_bounded_raster_header(b"\x89PNG\r\n\x1a\ntru", 64, 64, 4096).is_err());
        assert!(validate_bounded_raster_header(b"not an image", 64, 64, 4096).is_err());
    }
}
