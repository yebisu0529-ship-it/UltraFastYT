use std::f32::consts::TAU;

use gpui::{
    AnyElement, Bounds, Corners, Div, FontWeight, IntoElement, PaintQuad, ParentElement, Pixels,
    SharedString, Styled, Window, canvas, div, fill, point, px, rgb, size,
};

use crate::{
    icons::{IconName, icon},
    theme::RytmThemePalette,
};

fn rounded_quad(
    bounds: Bounds<Pixels>,
    radius: Pixels,
    background: impl Into<gpui::Background>,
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

fn paint_sparkle(window: &mut Window, cx: f32, cy: f32, radius: f32, alpha: f32, color: u32) {
    if alpha <= 0.04 || radius <= 0.8 {
        return;
    }
    let tint = rgb(color).alpha(alpha.clamp(0.0, 1.0));
    let arm_len = radius * 2.0;
    let arm_thick = (radius * 0.34).max(1.4);
    window.paint_quad(rounded_quad(
        Bounds::new(
            point(px(cx - radius), px(cy - arm_thick * 0.5)),
            size(px(arm_len), px(arm_thick)),
        ),
        px(arm_thick * 0.5),
        tint,
    ));
    window.paint_quad(rounded_quad(
        Bounds::new(
            point(px(cx - arm_thick * 0.5), px(cy - radius)),
            size(px(arm_thick), px(arm_len)),
        ),
        px(arm_thick * 0.5),
        tint,
    ));
    let core = (radius * 0.62).max(2.0);
    window.paint_quad(rounded_quad(
        Bounds::new(
            point(px(cx - core * 0.5), px(cy - core * 0.5)),
            size(px(core), px(core)),
        ),
        px(core * 0.5),
        tint,
    ));
}

/// Picks an upbeat bilingual status line cycling smoothly over time.
pub fn rotating_message(
    phase: f32,
    is_ja: bool,
    messages: &[(&'static str, &'static str)],
) -> &'static str {
    if messages.is_empty() {
        return "";
    }
    let idx = (phase.max(0.0) / 2.4) as usize % messages.len();
    let (en, ja) = messages[idx];
    if is_ja { ja } else { en }
}

/// Cute bouncing equalizer pill bars driven at 60fps by `phase`.
pub fn bouncy_eq_bars(
    phase: f32,
    accent: u32,
    accent2: u32,
    bars: usize,
    width: f32,
    height: f32,
) -> impl IntoElement {
    let bars = bars.max(2);
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            if w <= 2.0 || h <= 2.0 {
                return;
            }
            let step = w / bars as f32;
            let bar_w = (step * 0.54).clamp(2.2, 6.0);
            let max_bar_h = (h - 4.0).max(4.0);
            for i in 0..bars {
                let frac = i as f32 / (bars.saturating_sub(1)).max(1) as f32;
                let w1 = (phase * 5.4 + i as f32 * 0.85).sin() * 0.5 + 0.5;
                let w2 = (phase * 9.3 - i as f32 * 1.15).cos() * 0.5 + 0.5;
                let norm = (0.20 + w1 * 0.52 + w2 * 0.28).clamp(0.20, 0.96);
                let bar_h = (norm * max_bar_h).max(bar_w);
                let bx = f32::from(bounds.origin.x) + i as f32 * step + (step - bar_w) * 0.5;
                let by = f32::from(bounds.origin.y) + (h - bar_h) * 0.5;
                let color = lerp_rgb(accent, accent2, frac);
                window.paint_quad(rounded_quad(
                    Bounds::new(point(px(bx), px(by)), size(px(bar_w), px(bar_h))),
                    px(bar_w * 0.5),
                    rgb(color),
                ));
                // Tiny floating peak sparkle bead above energized bars.
                if norm > 0.72 {
                    let dot = (bar_w * 0.75).max(2.0);
                    let dy = (by - dot - 1.5).max(f32::from(bounds.origin.y));
                    window.paint_quad(rounded_quad(
                        Bounds::new(
                            point(px(bx + (bar_w - dot) * 0.5), px(dy)),
                            size(px(dot), px(dot)),
                        ),
                        px(dot * 0.5),
                        rgb(color).alpha(0.75),
                    ));
                }
            }
        },
    )
    .w(px(width))
    .h(px(height))
}

/// Cute bouncing glowing vinyl mascot surrounded by 4 twinkling orbiting stars.
pub fn vinyl_sparkle_mascot(
    phase: f32,
    accent: u32,
    accent2: u32,
    size_px: f32,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let s: f32 = bounds.size.width.min(bounds.size.height).into();
            if s <= 8.0 {
                return;
            }
            let cx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
            let bob = (phase * 4.2).sin() * (s * 0.045);
            let cy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5 + bob;

            let pulse = (phase * 3.1).sin() * 0.5 + 0.5;
            let halo_r = s * (0.41 + pulse * 0.06);
            window.paint_quad(rounded_quad(
                Bounds::new(
                    point(px(cx - halo_r), px(cy - halo_r)),
                    size(px(halo_r * 2.0), px(halo_r * 2.0)),
                ),
                px(halo_r),
                rgb(accent).alpha(0.14 + pulse * 0.12),
            ));

            let disc_r = s * 0.34;
            window.paint_quad(rounded_quad(
                Bounds::new(
                    point(px(cx - disc_r), px(cy - disc_r)),
                    size(px(disc_r * 2.0), px(disc_r * 2.0)),
                ),
                px(disc_r),
                rgb(0x12151e),
            ));

            // Inner glowing groove ring
            let ring_r = s * 0.25;
            window.paint_quad(rounded_quad(
                Bounds::new(
                    point(px(cx - ring_r), px(cy - ring_r)),
                    size(px(ring_r * 2.0), px(ring_r * 2.0)),
                ),
                px(ring_r),
                rgb(accent2).alpha(0.24),
            ));

            // Orbiting glossy sheen highlight pill rotating around the disc rim
            let sheen_angle = phase * 3.4;
            let sheen_d = s * 0.22;
            let sx = cx + sheen_angle.cos() * sheen_d;
            let sy = cy + sheen_angle.sin() * sheen_d;
            let sheen_s = (s * 0.10).max(3.0);
            window.paint_quad(rounded_quad(
                Bounds::new(
                    point(px(sx - sheen_s * 0.5), px(sy - sheen_s * 0.5)),
                    size(px(sheen_s), px(sheen_s)),
                ),
                px(sheen_s * 0.5),
                gpui::white().alpha(0.65),
            ));

            // Center warm sticker & dark spindle dot
            let label_r = s * 0.145;
            window.paint_quad(rounded_quad(
                Bounds::new(
                    point(px(cx - label_r), px(cy - label_r)),
                    size(px(label_r * 2.0), px(label_r * 2.0)),
                ),
                px(label_r),
                rgb(accent),
            ));
            let hole_r = (s * 0.045).max(1.8);
            window.paint_quad(rounded_quad(
                Bounds::new(
                    point(px(cx - hole_r), px(cy - hole_r)),
                    size(px(hole_r * 2.0), px(hole_r * 2.0)),
                ),
                px(hole_r),
                rgb(0x0d0f14),
            ));

            // 4 twinkling orbiting stars around the mascot
            for i in 0..4 {
                let angle = phase * 1.65 + (i as f32) * (TAU * 0.25);
                let orbit = s * 0.44;
                let star_x = cx + angle.cos() * orbit;
                let star_y = cy + angle.sin() * orbit;
                let twinkle = ((phase * 4.8 + i as f32 * 1.4).sin() * 0.5 + 0.5).powf(0.8);
                let star_color = if i % 2 == 0 { accent } else { accent2 };
                paint_sparkle(
                    window,
                    star_x,
                    star_y,
                    (s * (0.065 + twinkle * 0.045)).max(2.2),
                    0.35 + twinkle * 0.65,
                    star_color,
                );
            }
        },
    )
    .size(px(size_px))
    .flex_none()
}

/// Shimmering skeleton bar that waves gently with accent highlight sweep.
pub fn shimmer_rect(
    phase: f32,
    stagger: f32,
    base: u32,
    accent: u32,
    width: Option<f32>,
    height: f32,
    radius: f32,
) -> impl IntoElement {
    let c = canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            if w <= 2.0 || h <= 2.0 {
                return;
            }
            let wave = (phase * 2.6 - stagger * 0.45).sin() * 0.5 + 0.5;
            let bg = lerp_rgb(base, accent, 0.04 + wave * 0.11);
            let r = px(radius.min(h * 0.5));
            window.paint_quad(rounded_quad(bounds, r, rgb(bg)));

            // Sweeping highlight band across the skeleton surface.
            let sweep = ((phase * 0.72 - stagger * 0.14).rem_euclid(1.4)) - 0.2;
            let sheen_w = (w * 0.28).max(24.0);
            let x0 = f32::from(bounds.origin.x) + sweep * w;
            let x1 = x0 + sheen_w;
            let left = x0.max(f32::from(bounds.origin.x));
            let right = x1.min(f32::from(bounds.origin.x) + w);
            if right > left {
                window.paint_quad(rounded_quad(
                    Bounds::new(
                        point(px(left), bounds.origin.y),
                        size(px(right - left), px(h)),
                    ),
                    r,
                    rgb(accent).alpha(0.14),
                ));
            }
        },
    )
    .h(px(height));
    match width {
        Some(w) => c.w(px(w)),
        None => c.w_full(),
    }
}

/// Smooth neon progress comet bar for indeterminate loading surfaces.
pub fn energy_progress_bar(
    phase: f32,
    accent: u32,
    accent2: u32,
    height: f32,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            if w <= 4.0 || h <= 1.0 {
                return;
            }
            let r = px(h * 0.5);
            window.paint_quad(rounded_quad(bounds, r, rgb(accent).alpha(0.14)));

            let pos = (phase * 0.65).rem_euclid(1.0);
            let comet_w = (w * 0.34).max(32.0);
            let travel = w - comet_w;
            let bounce = if pos < 0.5 { pos * 2.0 } else { (1.0 - pos) * 2.0 };
            let cx = f32::from(bounds.origin.x) + bounce * travel;
            let color = lerp_rgb(accent, accent2, bounce);
            window.paint_quad(rounded_quad(
                Bounds::new(point(px(cx), bounds.origin.y), size(px(comet_w), px(h))),
                r,
                rgb(color),
            ));
        },
    )
    .w_full()
    .h(px(height))
}

/// Lightweight placeholder rendered by `img().with_loading(...)` while decoding.
pub fn thumb_placeholder(bg: u32, border: u32, accent: u32, kind: IconName) -> AnyElement {
    div()
        .size_full()
        .bg(rgb(bg))
        .border_1()
        .border_color(rgb(border).alpha(0.65))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(30.0))
                .h(px(30.0))
                .rounded_full()
                .bg(rgb(accent).alpha(0.12))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(kind).size(px(14.0)).text_color(rgb(accent).alpha(0.85))),
        )
        .into_any_element()
}

/// Cute upbeat card combining vinyl mascot, equalizer bars, rotating copy, and progress bar.
pub fn loading_stage_card(
    phase: f32,
    palette: &RytmThemePalette,
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
) -> Div {
    let radius = px(palette.radius_large.max(10) as f32);
    div()
        .px_5()
        .py_4()
        .rounded(radius)
        .bg(rgb(palette.elevated).alpha(0.92))
        .border_1()
        .border_color(rgb(palette.border_strong).alpha(0.85))
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .items_center()
                .gap_3p5()
                .child(vinyl_sparkle_mascot(
                    phase,
                    palette.accent,
                    palette.secondary_accent,
                    48.0,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.foreground))
                                .child(title.into()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(palette.secondary_text))
                                .child(subtitle.into()),
                        ),
                )
                .child(bouncy_eq_bars(
                    phase,
                    palette.accent,
                    palette.secondary_accent,
                    7,
                    44.0,
                    26.0,
                )),
        )
        .child(energy_progress_bar(
            phase,
            palette.accent,
            palette.secondary_accent,
            4.0,
        ))
}

/// Animated skeleton card grid for YouTube Home / Search initial loading.
pub fn youtube_skeleton_grid(
    phase: f32,
    palette: &RytmThemePalette,
    is_ja: bool,
    headline: &'static str,
    count: usize,
) -> Div {
    let sub = rotating_message(
        phase,
        is_ja,
        &[
            ("Lining up fresh HD thumbnails…", "おすすめ動画をピックアップ中…"),
            ("Tuning the 4K Cinema feed…", "4K シネマフィードを整えています…"),
            ("Almost ready to roll!", "まもなく準備が整います！"),
        ],
    );
    let radius = px(palette.radius_large.max(8) as f32);
    div()
        .pt_3()
        .flex()
        .flex_col()
        .gap_4()
        .child(loading_stage_card(phase, palette, headline, sub))
        .child(
            div().flex().flex_wrap().gap_3().children((0..count).map(|i| {
                div()
                    .w(px(224.0))
                    .rounded(radius)
                    .overflow_hidden()
                    .border_1()
                    .border_color(rgb(palette.border))
                    .bg(rgb(palette.elevated))
                    .flex()
                    .flex_col()
                    .child(shimmer_rect(
                        phase,
                        i as f32,
                        palette.well,
                        palette.accent,
                        None,
                        126.0,
                        4.0,
                    ))
                    .child(
                        div()
                            .p_2()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(shimmer_rect(
                                phase,
                                i as f32 + 0.5,
                                palette.panel,
                                palette.accent,
                                Some(184.0),
                                13.0,
                                4.0,
                            ))
                            .child(shimmer_rect(
                                phase,
                                i as f32 + 1.0,
                                palette.panel,
                                palette.secondary_accent,
                                Some(112.0),
                                11.0,
                                4.0,
                            )),
                    )
            })),
        )
}

#[cfg(test)]
mod tests {
    use super::{lerp_rgb, rotating_message};

    #[test]
    fn rotating_message_cycles_bilingual_lines() {
        let msgs = [("Alpha", "あ"), ("Beta", "い"), ("Gamma", "う")];
        assert_eq!(rotating_message(0.0, false, &msgs), "Alpha");
        assert_eq!(rotating_message(2.5, true, &msgs), "い");
        assert_eq!(rotating_message(5.0, false, &msgs), "Gamma");
        assert_eq!(rotating_message(7.5, true, &msgs), "あ");
        assert_eq!(rotating_message(0.0, false, &[]), "");
    }

    #[test]
    fn lerp_rgb_interpolates_endpoints_cleanly() {
        assert_eq!(lerp_rgb(0x102030, 0x204060, 0.0), 0x102030);
        assert_eq!(lerp_rgb(0x102030, 0x204060, 1.0), 0x204060);
        assert_eq!(lerp_rgb(0x102030, 0x204060, 0.5), 0x183048);
    }
}
