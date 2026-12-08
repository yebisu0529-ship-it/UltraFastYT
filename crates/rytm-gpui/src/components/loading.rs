use std::f32::consts::{PI, TAU};

use gpui::{
    AnyElement, Background, Bounds, Corners, Div, FontWeight, IntoElement, PaintQuad,
    ParentElement, PathBuilder, Pixels, Point, SharedString, Styled, Window, canvas, div, fill,
    point, px, rgb, size,
};

use crate::{
    icons::{IconName, icon},
    theme::RytmThemePalette,
};

const WAVE_SAMPLES: usize = 49;
const WAVE_TRAVEL_PERIOD_S: f32 = 2.8;
const WAVE_BREATH_PERIOD_S: f32 = 4.2;
const VINYL_GLINT_PERIOD_S: f32 = 3.6;
const VIEWFINDER_BREATH_PERIOD_S: f32 = 3.2;
const SWEEP_MOVE_S: f32 = 1.6;
const SWEEP_REST_S: f32 = 1.2;
const SWEEP_CYCLE_S: f32 = SWEEP_MOVE_S + SWEEP_REST_S;
const CINEMA_DOTS_PERIOD_S: f32 = 1.26;
const CINEMA_DOT_STAGGER_S: f32 = 0.18;

fn rounded_quad(
    bounds: Bounds<Pixels>,
    radius: Pixels,
    background: impl Into<Background>,
) -> PaintQuad {
    let mut quad = fill(bounds, background);
    quad.corner_radii = Corners::all(radius);
    quad
}

fn lerp_rgb(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let ar = ((a >> 16) & 0xff) as f32;
    let ag = ((a >> 8) & 0xff) as f32;
    let ab = (a & 0xff) as f32;
    let br = ((b >> 16) & 0xff) as f32;
    let bg = ((b >> 8) & 0xff) as f32;
    let bb = (b & 0xff) as f32;
    let r = (ar + (br - ar) * t).round().clamp(0.0, 255.0) as u32;
    let g = (ag + (bg - ag) * t).round().clamp(0.0, 255.0) as u32;
    let bl = (ab + (bb - ab) * t).round().clamp(0.0, 255.0) as u32;
    (r << 16) | (g << 8) | bl
}

fn is_dark_hex(hex: u32) -> bool {
    let r = ((hex >> 16) & 0xff) as f32;
    let g = ((hex >> 8) & 0xff) as f32;
    let b = (hex & 0xff) as f32;
    (0.2126 * r + 0.7152 * g + 0.0722 * b) < 128.0
}

fn paint_trace(
    mut builder: PathBuilder,
    points: impl IntoIterator<Item = Point<Pixels>>,
    close: bool,
    color: impl Into<Background>,
    window: &mut Window,
) {
    let mut points = points.into_iter();
    let Some(first) = points.next() else {
        return;
    };
    builder.move_to(first);
    for pt in points {
        builder.line_to(pt);
    }
    if close {
        builder.close();
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn acoustic_wave_y(x: f32, width: f32, height: f32, phase: f32, amp_scale: f32) -> f32 {
    let mid = height * 0.5;
    if width <= 0.0 || height <= 0.0 {
        return mid;
    }
    let u = (x / width).clamp(0.0, 1.0);
    let amp = height * (0.22 + 0.10 * (TAU * phase / WAVE_BREATH_PERIOD_S).sin()) * amp_scale;
    let envelope = (PI * u).sin().powi(2);
    let carrier = (TAU * 1.5 * u - TAU * phase / WAVE_TRAVEL_PERIOD_S).sin();
    mid + amp * envelope * carrier
}

fn sweep_progress(phase: f32) -> Option<f32> {
    let mut t = phase.rem_euclid(SWEEP_CYCLE_S);
    if (SWEEP_CYCLE_S - t) < 1e-4 {
        t = 0.0;
    }
    if t >= SWEEP_MOVE_S {
        return None;
    }
    let u = (t / SWEEP_MOVE_S).clamp(0.0, 1.0);
    Some(0.5 - 0.5 * (PI * u).cos())
}

fn cinema_dot_alpha(phase: f32, index: usize) -> f32 {
    let t = (phase.max(0.0) - index as f32 * CINEMA_DOT_STAGGER_S).rem_euclid(CINEMA_DOTS_PERIOD_S);
    let pulse = 0.5 - 0.5 * (TAU * t / CINEMA_DOTS_PERIOD_S).cos();
    0.25 + 0.65 * pulse
}

struct LightBand {
    band_left: f32,
    band_w: f32,
    clip_left: f32,
    clip_right: f32,
    top: f32,
    height: f32,
    color: u32,
    peak_alpha: f32,
}

fn paint_horizontal_light_band(window: &mut Window, band: LightBand) {
    let LightBand {
        band_left,
        band_w,
        clip_left,
        clip_right,
        top,
        height,
        color,
        peak_alpha,
    } = band;
    let overlap_left = band_left.max(clip_left);
    let overlap_right = (band_left + band_w).min(clip_right);
    if overlap_right <= overlap_left || band_w <= 0.0 {
        return;
    }
    const SLICES: usize = 12;
    let span = overlap_right - overlap_left;
    let slice_w = span / SLICES as f32;
    for i in 0..SLICES {
        let sx = overlap_left + i as f32 * slice_w;
        let center = sx + slice_w * 0.5;
        let frac = ((center - band_left) / band_w).clamp(0.0, 1.0);
        let alpha = peak_alpha * (PI * frac).sin();
        if alpha <= 0.002 {
            continue;
        }
        window.paint_quad(fill(
            Bounds::new(point(px(sx), px(top)), size(px(slice_w + 0.5), px(height))),
            rgb(color).alpha(alpha),
        ));
    }
}

/// Picks a calm bilingual status line cycling smoothly over time without exclamation marks.
pub fn rotating_message(
    phase: f32,
    is_ja: bool,
    messages: &[(&'static str, &'static str)],
) -> &'static str {
    if messages.is_empty() {
        return "";
    }
    let idx = (phase.max(0.0) / 5.0) as usize % messages.len();
    let (en, ja) = messages[idx];
    let raw = if is_ja { ja } else { en };
    raw.trim_end_matches(['!', '！'])
}

/// Music: Breathing acoustic wave indicator with dual-depth harmonic strokes.
pub fn music_wave_indicator(phase: f32, accent: u32, width: f32, height: f32) -> Div {
    let back_phase = phase - WAVE_TRAVEL_PERIOD_S * 0.25;
    div().w(px(width)).h(px(height)).flex_none().child(
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let w = f32::from(bounds.size.width);
                let h = f32::from(bounds.size.height);
                if w <= 2.0 || h <= 2.0 {
                    return;
                }
                let ox = f32::from(bounds.origin.x);
                let oy = f32::from(bounds.origin.y);

                let back_pts = (0..WAVE_SAMPLES).map(|i| {
                    let x = w * (i as f32 / (WAVE_SAMPLES - 1) as f32);
                    let y = acoustic_wave_y(x, w, h, back_phase, 0.6);
                    point(px(ox + x), px(oy + y))
                });
                paint_trace(
                    PathBuilder::stroke(px(1.25)),
                    back_pts,
                    false,
                    rgb(accent).alpha(0.32),
                    window,
                );

                let front_pts = (0..WAVE_SAMPLES).map(|i| {
                    let x = w * (i as f32 / (WAVE_SAMPLES - 1) as f32);
                    let y = acoustic_wave_y(x, w, h, phase, 1.0);
                    point(px(ox + x), px(oy + y))
                });
                paint_trace(
                    PathBuilder::stroke(px(1.75)),
                    front_pts,
                    false,
                    rgb(accent).alpha(0.90),
                    window,
                );
            },
        )
        .size_full(),
    )
}

fn vinyl_groove_glint_with_colors(
    phase: f32,
    foreground: u32,
    accent: u32,
    is_dark: bool,
    size_px: f32,
    animated: bool,
) -> Div {
    div().size(px(size_px)).flex_none().child(
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let s = f32::from(bounds.size.width.min(bounds.size.height));
                if s <= 6.0 {
                    return;
                }
                let cx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
                let cy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;

                let rings = [(0.46 * s, 0.10), (0.36 * s, 0.08), (0.26 * s, 0.06)];
                for (radius, alpha) in rings {
                    let pts = (0..48).map(|i| {
                        let angle = TAU * i as f32 / 48.0;
                        point(px(cx + angle.cos() * radius), px(cy + angle.sin() * radius))
                    });
                    paint_trace(
                        PathBuilder::stroke(px(1.0)),
                        pts,
                        true,
                        rgb(foreground).alpha(alpha),
                        window,
                    );
                }

                let label_r = 0.12 * s;
                window.paint_quad(rounded_quad(
                    Bounds::new(
                        point(px(cx - label_r), px(cy - label_r)),
                        size(px(label_r * 2.0), px(label_r * 2.0)),
                    ),
                    px(label_r),
                    rgb(accent).alpha(0.85),
                ));

                let start_angle = if animated {
                    TAU * phase / VINYL_GLINT_PERIOD_S
                } else {
                    -70.0_f32.to_radians()
                };
                let arc_span = 42.0_f32.to_radians();
                let glint_color: Background = if is_dark {
                    gpui::white().alpha(0.55).into()
                } else {
                    rgb(accent).alpha(0.60).into()
                };
                for radius in [0.46 * s, 0.36 * s] {
                    let pts = (0..=12).map(|i| {
                        let angle = start_angle + arc_span * (i as f32 / 12.0);
                        point(px(cx + angle.cos() * radius), px(cy + angle.sin() * radius))
                    });
                    paint_trace(
                        PathBuilder::stroke(px(1.5)),
                        pts,
                        false,
                        glint_color,
                        window,
                    );
                }
            },
        )
        .size_full(),
    )
}

/// Music: Minimal vinyl groove plate with a single calm rotating glint arc.
pub fn vinyl_groove_glint(phase: f32, p: &RytmThemePalette, size_px: f32) -> Div {
    vinyl_groove_glint_with_colors(phase, p.foreground, p.accent, p.dark, size_px, true)
}

/// Music: Sleek horizontal loading card with vinyl groove glint and breathing acoustic wave.
pub fn music_loading_card(
    phase: f32,
    p: &RytmThemePalette,
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
) -> AnyElement {
    let radius = px(p.radius_large.max(8) as f32);
    div()
        .px(px(16.0))
        .py(px(14.0))
        .rounded(radius)
        .bg(rgb(p.elevated).alpha(0.92))
        .border_1()
        .border_color(rgb(p.border))
        .flex()
        .items_center()
        .gap_3p5()
        .child(vinyl_groove_glint_with_colors(
            phase,
            p.foreground,
            p.accent,
            p.dark,
            36.0,
            false,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(p.foreground))
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(p.secondary_text))
                        .child(subtitle.into()),
                ),
        )
        .child(music_wave_indicator(phase, p.accent, 96.0, 24.0))
        .into_any_element()
}

/// Cinema: 16:9 viewfinder frame with breathing corner brackets and one soft projector sweep.
pub fn cinema_viewfinder_overlay(
    phase: f32,
    _p: &RytmThemePalette,
    title: impl Into<SharedString>,
    status: impl Into<SharedString>,
) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .px_6()
        .child(
            div()
                .w_full()
                .max_w(px(520.0))
                .flex_1()
                .min_h(px(120.0))
                .max_h(px(292.5))
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, (), window, _| {
                            let avail_w = f32::from(bounds.size.width);
                            let avail_h = f32::from(bounds.size.height);
                            if avail_w <= 24.0 || avail_h <= 24.0 {
                                return;
                            }
                            let frame_w = avail_w.min(avail_h * (16.0 / 9.0));
                            let frame_h = frame_w * (9.0 / 16.0);
                            let cx = f32::from(bounds.origin.x) + avail_w * 0.5;
                            let cy = f32::from(bounds.origin.y) + avail_h * 0.5;

                            let breath =
                                0.5 - 0.5 * (TAU * phase / VIEWFINDER_BREATH_PERIOD_S).cos();
                            let scale = (1.0 + 0.025 * breath) / 1.025;
                            let left = cx - frame_w * 0.5 * scale;
                            let right = cx + frame_w * 0.5 * scale;
                            let top = cy - frame_h * 0.5 * scale;
                            let bottom = cy + frame_h * 0.5 * scale;

                            if let Some(eased) = sweep_progress(phase) {
                                let w = right - left;
                                let band_w = w * 0.18;
                                let band_left = (left - band_w) + eased * (w + band_w);
                                paint_horizontal_light_band(
                                    window,
                                    LightBand {
                                        band_left,
                                        band_w,
                                        clip_left: left,
                                        clip_right: right,
                                        top,
                                        height: bottom - top,
                                        color: 0xffffff,
                                        peak_alpha: 0.10,
                                    },
                                );
                            }

                            let arm = 22.0_f32.min(frame_w * 0.15).min(frame_h * 0.25);
                            let stroke_color = gpui::white().alpha(0.86);
                            let corners = [
                                [
                                    point(px(left + arm), px(top)),
                                    point(px(left), px(top)),
                                    point(px(left), px(top + arm)),
                                ],
                                [
                                    point(px(right - arm), px(top)),
                                    point(px(right), px(top)),
                                    point(px(right), px(top + arm)),
                                ],
                                [
                                    point(px(left + arm), px(bottom)),
                                    point(px(left), px(bottom)),
                                    point(px(left), px(bottom - arm)),
                                ],
                                [
                                    point(px(right - arm), px(bottom)),
                                    point(px(right), px(bottom)),
                                    point(px(right), px(bottom - arm)),
                                ],
                            ];
                            for pts in corners {
                                paint_trace(
                                    PathBuilder::stroke(px(2.0)),
                                    pts,
                                    false,
                                    stroke_color,
                                    window,
                                );
                            }
                        },
                    )
                    .size_full(),
                ),
        )
        .child(
            div()
                .mt(px(12.0))
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(gpui::white().alpha(0.92))
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(gpui::white().alpha(0.62))
                        .child(status.into()),
                ),
        )
        .into_any_element()
}

/// Cinema: Three gentle staggered 5px pagination dots.
pub fn cinema_dots_indicator(phase: f32, color: u32) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .children((0..3).map(|i| {
            let alpha = cinema_dot_alpha(phase, i);
            div()
                .size(px(5.0))
                .rounded_full()
                .bg(rgb(color).alpha(alpha))
        }))
}

/// Calm window-synced skeleton bar with a single unified horizontal light sweep.
pub fn shimmer_rect(
    phase: f32,
    _stagger: f32,
    base: u32,
    _accent: u32,
    width: Option<f32>,
    height: f32,
    radius: f32,
) -> impl IntoElement {
    let sheen_color = if is_dark_hex(base) {
        lerp_rgb(base, 0xffffff, 0.18)
    } else {
        lerp_rgb(base, 0xffffff, 0.65)
    };
    let c = canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let w = f32::from(bounds.size.width);
            let h = f32::from(bounds.size.height);
            if w <= 2.0 || h <= 2.0 {
                return;
            }
            let r_px = radius.min(h * 0.5);
            let r = px(r_px);
            window.paint_quad(rounded_quad(bounds, r, rgb(base)));

            if let Some(eased) = sweep_progress(phase) {
                let viewport_w = f32::from(window.viewport_size().width).max(320.0);
                let beam_w = 220.0_f32;
                let beam_left = -beam_w + eased * (viewport_w + beam_w);
                let ox = f32::from(bounds.origin.x);
                let oy = f32::from(bounds.origin.y);
                let clip_left = ox + r_px;
                let clip_right = ox + w - r_px;
                if clip_right > clip_left {
                    paint_horizontal_light_band(
                        window,
                        LightBand {
                            band_left: beam_left,
                            band_w: beam_w,
                            clip_left,
                            clip_right,
                            top: oy,
                            height: h,
                            color: sheen_color,
                            peak_alpha: 0.55,
                        },
                    );
                }
            }
        },
    )
    .h(px(height));
    match width {
        Some(w) => c.w(px(w)),
        None => c.w_full(),
    }
}

/// Static clean thumbnail placeholder rendered while images decode.
pub fn thumb_placeholder(bg: u32, border: u32, _accent: u32, kind: IconName) -> AnyElement {
    div()
        .size_full()
        .bg(rgb(bg).alpha(0.92))
        .border_1()
        .border_color(rgb(border).alpha(0.55))
        .flex()
        .items_center()
        .justify_center()
        .child(
            icon(kind)
                .size(px(16.0))
                .text_color(rgb(border).alpha(0.85)),
        )
        .into_any_element()
}

/// Calm neutral skeleton card grid for YouTube Home / Search initial loading.
pub fn youtube_skeleton_grid(
    phase: f32,
    palette: &RytmThemePalette,
    is_ja: bool,
    headline: &'static str,
    count: usize,
    card_w: f32,
) -> Div {
    let sub = rotating_message(
        phase,
        is_ja,
        &[
            (
                "Lining up fresh HD thumbnails…",
                "おすすめ動画をピックアップ中…",
            ),
            (
                "Tuning the 4K Cinema feed…",
                "4K シネマフィードを整えています…",
            ),
            ("Almost ready…", "まもなく準備が整います…"),
        ],
    );
    let r_card = palette.radius_large.max(8) as f32;
    let r_thumb = (r_card - 2.0).max(4.0);
    let inner_w = (card_w - 12.0).max(120.0);
    let thumb_h = (inner_w * 9.0 / 16.0).round();
    let title_w = (inner_w * 0.84).round();
    let meta_w = (inner_w * 0.52).round();
    div()
        .pt_3()
        .flex()
        .flex_col()
        .gap_4()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .px_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .child(cinema_dots_indicator(phase, palette.accent))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.foreground))
                                .child(headline),
                        ),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(palette.secondary_text))
                        .child(sub),
                ),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(16.0))
                .children((0..count).map(|_| {
                    div()
                        .w(px(card_w))
                        .p(px(6.0))
                        .rounded(px(r_card))
                        .overflow_hidden()
                        .border_1()
                        .border_color(rgb(palette.border))
                        .bg(rgb(palette.elevated))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(shimmer_rect(
                            phase,
                            0.0,
                            palette.well,
                            palette.accent,
                            None,
                            thumb_h,
                            r_thumb,
                        ))
                        .child(
                            div()
                                .px_0p5()
                                .pb_0p5()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .child(shimmer_rect(
                                    phase,
                                    0.0,
                                    palette.panel,
                                    palette.accent,
                                    Some(title_w),
                                    13.0,
                                    r_thumb.min(4.0),
                                ))
                                .child(shimmer_rect(
                                    phase,
                                    0.0,
                                    palette.panel,
                                    palette.accent,
                                    Some(meta_w),
                                    11.0,
                                    r_thumb.min(4.0),
                                )),
                        )
                })),
        )
}

#[cfg(test)]
mod tests {
    use super::{
        CINEMA_DOTS_PERIOD_S, SWEEP_CYCLE_S, SWEEP_MOVE_S, WAVE_SAMPLES, acoustic_wave_y,
        cinema_dot_alpha, lerp_rgb, rotating_message, sweep_progress,
    };

    #[test]
    fn rotating_message_cycles_bilingual_lines_and_strips_exclamations() {
        let msgs = [("Alpha!", "あ！"), ("Beta", "い"), ("Gamma!!", "う！！")];
        assert_eq!(rotating_message(0.0, false, &msgs), "Alpha");
        assert_eq!(rotating_message(0.0, true, &msgs), "あ");
        assert_eq!(rotating_message(5.1, true, &msgs), "い");
        assert_eq!(rotating_message(10.1, false, &msgs), "Gamma");
        assert_eq!(rotating_message(10.1, true, &msgs), "う");
        assert_eq!(rotating_message(15.1, true, &msgs), "あ");
        assert_eq!(rotating_message(0.0, false, &[]), "");
    }

    #[test]
    fn lerp_rgb_interpolates_endpoints_cleanly() {
        assert_eq!(lerp_rgb(0x102030, 0x204060, 0.0), 0x102030);
        assert_eq!(lerp_rgb(0x102030, 0x204060, 1.0), 0x204060);
        assert_eq!(lerp_rgb(0x102030, 0x204060, 0.5), 0x183048);
    }

    #[test]
    fn acoustic_wave_stays_within_bounds_and_pins_endpoints() {
        let width = 96.0;
        let height = 24.0;
        let mid = height * 0.5;
        for step in 0..20 {
            let phase = step as f32 * 0.35;
            let y_start = acoustic_wave_y(0.0, width, height, phase, 1.0);
            let y_end = acoustic_wave_y(width, width, height, phase, 1.0);
            assert!((y_start - mid).abs() < 1e-4);
            assert!((y_end - mid).abs() < 1e-4);

            for i in 0..WAVE_SAMPLES {
                let x = width * (i as f32 / (WAVE_SAMPLES - 1) as f32);
                let y = acoustic_wave_y(x, width, height, phase, 1.0);
                assert!((0.0..=height).contains(&y));
            }
        }
    }

    #[test]
    fn sweep_progress_sweeps_then_rests() {
        assert_eq!(sweep_progress(0.0), Some(0.0));
        let mid = sweep_progress(SWEEP_MOVE_S * 0.5).expect("active mid-sweep");
        assert!((mid - 0.5).abs() < 1e-4);
        assert_eq!(sweep_progress(SWEEP_MOVE_S + 0.1), None);
        assert_eq!(sweep_progress(SWEEP_CYCLE_S), Some(0.0));
    }

    #[test]
    fn cinema_dot_alpha_stays_in_calm_range() {
        for step in 0..20 {
            let phase = step as f32 * (CINEMA_DOTS_PERIOD_S / 10.0);
            for dot in 0..3 {
                let alpha = cinema_dot_alpha(phase, dot);
                assert!((0.25..=0.90).contains(&alpha));
            }
        }
    }
}
