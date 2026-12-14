use gpui::{
    AnyElement, Background, Bounds, Corners, ElementId, Hsla, InteractiveElement, IntoElement,
    PaintQuad, ParentElement, Pixels, Rgba, Styled, Window, canvas, div, fill, point, px, rgb,
    size,
};
use rytm_core::{WaveformFxMode, WaveformSectionKind};

use crate::{
    state::WaveformFrameSample,
    theme::{RytmThemePalette, mix_accent},
};

#[inline]
fn sanitize_unit(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[inline]
fn sanitize_hsla(color: Hsla) -> Hsla {
    let h = if color.h.is_finite() {
        color.h.rem_euclid(1.0)
    } else {
        0.0
    };
    Hsla {
        h,
        s: sanitize_unit(color.s),
        l: sanitize_unit(color.l),
        a: sanitize_unit(color.a),
    }
}

#[inline]
fn rounded_quad(
    bounds: Bounds<Pixels>,
    radius: Pixels,
    background: impl Into<Background>,
) -> PaintQuad {
    let mut quad = fill(bounds, background);
    quad.corner_radii = Corners::all(radius);
    quad
}

/// Blend warm bass accent, crisp mid foreground/accent, and bright treble highlight
/// harmoniously within the active `RytmThemePalette`.
pub fn spectral_bar_color(
    palette: &RytmThemePalette,
    low: f32,
    mid: f32,
    high: f32,
    played: bool,
    is_climax: bool,
) -> Hsla {
    let lo = sanitize_unit(low);
    let mi = sanitize_unit(mid);
    let hi = sanitize_unit(high);

    let total = lo + mi + hi;
    let (w_lo, w_mi, w_hi) = if total <= 1e-4 {
        (0.34, 0.44, 0.22)
    } else {
        (lo / total, mi / total, hi / total)
    };

    let bass_rgb = rgb(mix_accent(palette.accent, palette.warning, 0.22));
    let mid_rgb = if played {
        rgb(mix_accent(palette.accent, palette.foreground, 0.28))
    } else {
        rgb(mix_accent(palette.accent, palette.secondary_text, 0.45))
    };
    let treble_rgb = rgb(mix_accent(
        palette.secondary_accent,
        palette.foreground,
        0.38,
    ));

    let mut r = (w_lo * bass_rgb.r + w_mi * mid_rgb.r + w_hi * treble_rgb.r).clamp(0.0, 1.0);
    let mut g = (w_lo * bass_rgb.g + w_mi * mid_rgb.g + w_hi * treble_rgb.g).clamp(0.0, 1.0);
    let mut b = (w_lo * bass_rgb.b + w_mi * mid_rgb.b + w_hi * treble_rgb.b).clamp(0.0, 1.0);

    if !played {
        let muted = rgb(palette.muted_text);
        let blend = if is_climax { 0.45 } else { 0.58 };
        r = r * (1.0 - blend) + muted.r * blend;
        g = g * (1.0 - blend) + muted.g * blend;
        b = b * (1.0 - blend) + muted.b * blend;
    }

    let mut hsla: Hsla = Rgba {
        r: sanitize_unit(r),
        g: sanitize_unit(g),
        b: sanitize_unit(b),
        a: 1.0,
    }
    .into();

    if played {
        if is_climax {
            hsla.s = (hsla.s + 0.08).clamp(0.0, 1.0);
            hsla.l = if palette.dark {
                (hsla.l + 0.06).clamp(0.0, 0.92)
            } else {
                (hsla.l - 0.04).clamp(0.12, 1.0)
            };
            hsla.a = 0.96;
        } else {
            hsla.a = 0.90;
        }
    } else {
        hsla.a = if is_climax { 0.54 } else { 0.42 };
    }

    sanitize_hsla(hsla)
}

pub fn section_label(kind: WaveformSectionKind, ja: bool) -> &'static str {
    match (kind, ja) {
        (WaveformSectionKind::Intro, false) => "Intro",
        (WaveformSectionKind::Intro, true) => "イントロ",
        (WaveformSectionKind::Verse, false) => "Verse",
        (WaveformSectionKind::Verse, true) => "Aメロ",
        (WaveformSectionKind::Chorus, false) => "Chorus",
        (WaveformSectionKind::Chorus, true) => "サビ",
        (WaveformSectionKind::Drop, false) => "Drop",
        (WaveformSectionKind::Drop, true) => "ドロップ",
        (WaveformSectionKind::Bridge, false) => "Bridge",
        (WaveformSectionKind::Bridge, true) => "ブリッジ",
        (WaveformSectionKind::Outro, false) => "Outro",
        (WaveformSectionKind::Outro, true) => "アウトロ",
    }
}

pub(crate) fn climax_jump_label(kind: WaveformSectionKind, ja: bool) -> &'static str {
    match (kind, ja) {
        (WaveformSectionKind::Drop, true) => "ドロップへ",
        (WaveformSectionKind::Drop, false) => "To Drop",
        (_, true) => "サビへ",
        (_, false) => "To Chorus",
    }
}

pub fn section_accent_color(palette: &RytmThemePalette, kind: WaveformSectionKind) -> Hsla {
    let hex = match kind {
        WaveformSectionKind::Intro => palette.muted_text,
        WaveformSectionKind::Verse => palette.secondary_text,
        WaveformSectionKind::Chorus => palette.accent,
        WaveformSectionKind::Drop => mix_accent(palette.accent, palette.danger, 0.42),
        WaveformSectionKind::Bridge => palette.secondary_accent,
        WaveformSectionKind::Outro => mix_accent(palette.muted_text, palette.secondary_accent, 0.25),
    };
    sanitize_hsla(Hsla::from(rgb(hex)))
}

/// Crisp mini-waveform sparkline for Library/Home/Mini surfaces.
pub fn paint_sparkline(
    bounds: Bounds<Pixels>,
    peaks: &[f32],
    progress: f32,
    palette: &RytmThemePalette,
    window: &mut Window,
) {
    let w: f32 = bounds.size.width.into();
    let h: f32 = bounds.size.height.into();
    if !w.is_finite() || !h.is_finite() || w <= 2.0 || h <= 2.0 || peaks.is_empty() {
        return;
    }

    let progress = sanitize_unit(progress);
    let count = peaks.len();
    let step = w / count as f32;
    let bar_w = (step * 0.62).clamp(1.0, (step - 0.5).max(1.0));
    let min_h = (h * 0.16).clamp(1.5, h);
    let radius = px((bar_w * 0.5).min(1.5));

    let played_color = sanitize_hsla(Hsla::from(rgb(palette.accent)).alpha(0.92));
    let idle_color = sanitize_hsla(Hsla::from(rgb(palette.muted_text)).alpha(0.38));

    for (i, &raw_peak) in peaks.iter().enumerate() {
        let amp = sanitize_unit(raw_peak);
        let bar_h = (min_h + amp * (h - min_h)).clamp(min_h, h);
        let bx = bounds.origin.x + px(i as f32 * step + (step - bar_w) * 0.5);
        let by = bounds.origin.y + px((h - bar_h) * 0.5);
        let frac = (i as f32 + 0.5) / count as f32;
        let color = if progress > 0.0 && frac <= progress {
            played_color
        } else {
            idle_color
        };
        window.paint_quad(rounded_quad(
            Bounds::new(point(bx, by), size(px(bar_w), px(bar_h))),
            radius,
            color,
        ));
    }
}

/// 4-bar live energy meter for Sidebar/Library/Home; renders calm static bars when `Off` or paused.
pub fn paint_micro_bars(
    bounds: Bounds<Pixels>,
    sample: &WaveformFrameSample,
    anim_phase: f32,
    playing: bool,
    palette: &RytmThemePalette,
    window: &mut Window,
) {
    let w: f32 = bounds.size.width.into();
    let h: f32 = bounds.size.height.into();
    if !w.is_finite() || !h.is_finite() || w <= 2.0 || h <= 2.0 {
        return;
    }

    const BAR_COUNT: usize = 4;
    const CALM_HEIGHTS: [f32; BAR_COUNT] = [0.32, 0.56, 0.42, 0.26];
    const PHASE_FREQS: [f32; BAR_COUNT] = [3.1, 4.3, 3.7, 5.1];
    const PHASE_OFFSETS: [f32; BAR_COUNT] = [0.0, 1.3, 2.5, 3.8];

    let live = playing && sample.fx_mode != WaveformFxMode::Off;
    let phase = if anim_phase.is_finite() {
        anim_phase
    } else {
        0.0
    };
    let pulse_scale = if sample.fx_mode == WaveformFxMode::Subtle {
        0.35
    } else {
        1.0
    };

    let raw_bands = [
        sanitize_unit(sample.bass),
        sanitize_unit(sample.mid),
        sanitize_unit(sample.vocal),
        sanitize_unit(sample.high),
    ];
    let has_signal = raw_bands.iter().any(|&v| v > 0.015);
    let beat_boost = sanitize_unit(sample.beat_pulse) * 0.22 * pulse_scale;

    let step = w / BAR_COUNT as f32;
    let bar_w = (step * 0.58).clamp(1.5, (step - 1.0).max(1.5));
    let radius = px((bar_w * 0.5).min(1.5));
    let min_h = (h * 0.16).clamp(2.0, h);

    let bar_color = if live {
        spectral_bar_color(
            palette,
            sample.bass,
            sample.mid,
            sample.high,
            true,
            sample.is_climax,
        )
    } else if playing {
        sanitize_hsla(Hsla::from(rgb(palette.accent)).alpha(0.72))
    } else {
        sanitize_hsla(Hsla::from(rgb(palette.muted_text)).alpha(0.45))
    };

    for i in 0..BAR_COUNT {
        let level = if !live {
            CALM_HEIGHTS[i]
        } else {
            let ripple = ((phase * PHASE_FREQS[i] + PHASE_OFFSETS[i]).sin() * 0.5 + 0.5)
                * 0.12
                * pulse_scale;
            if has_signal {
                (0.18 + raw_bands[i] * 0.72 + ripple + beat_boost).clamp(0.16, 1.0)
            } else {
                let energy = sanitize_unit(sample.energy);
                (0.22 + (0.28 + energy * 0.45) * ((phase * PHASE_FREQS[i] + PHASE_OFFSETS[i]).sin() * 0.5 + 0.5)
                    + beat_boost)
                    .clamp(0.16, 1.0)
            }
        };
        let bar_h = (min_h + level * (h - min_h)).clamp(min_h, h);
        let bx = bounds.origin.x + px(i as f32 * step + (step - bar_w) * 0.5);
        let by = bounds.origin.y + px(h - bar_h);
        window.paint_quad(rounded_quad(
            Bounds::new(point(bx, by), size(px(bar_w), px(bar_h))),
            radius,
            bar_color,
        ));
    }
}

/// 3-band Low/Mid/High horizontal energy meters for EQ Studio.
pub fn paint_energy_meters(
    bounds: Bounds<Pixels>,
    low: f32,
    mid: f32,
    high: f32,
    palette: &RytmThemePalette,
    window: &mut Window,
) {
    let w: f32 = bounds.size.width.into();
    let h: f32 = bounds.size.height.into();
    if !w.is_finite() || !h.is_finite() || w <= 4.0 || h <= 4.0 {
        return;
    }

    let gap = (h * 0.14).clamp(2.0, 5.0);
    let row_h = ((h - gap * 2.0) / 3.0).max(2.0);
    let radius = px((row_h * 0.5).min(3.0));
    let track_bg = sanitize_hsla(Hsla::from(rgb(palette.border)).alpha(0.45));

    let rows = [
        (
            sanitize_unit(low),
            spectral_bar_color(palette, 1.0, 0.15, 0.0, true, false),
        ),
        (
            sanitize_unit(mid),
            spectral_bar_color(palette, 0.15, 1.0, 0.15, true, false),
        ),
        (
            sanitize_unit(high),
            spectral_bar_color(palette, 0.0, 0.15, 1.0, true, false),
        ),
    ];

    for (idx, (level, fill_color)) in rows.into_iter().enumerate() {
        let ry = bounds.origin.y + px(idx as f32 * (row_h + gap));
        window.paint_quad(rounded_quad(
            Bounds::new(point(bounds.origin.x, ry), size(px(w), px(row_h))),
            radius,
            track_bg,
        ));
        let fill_w = (w * level).clamp(0.0, w);
        if fill_w >= 1.0 {
            window.paint_quad(rounded_quad(
                Bounds::new(point(bounds.origin.x, ry), size(px(fill_w), px(row_h))),
                radius,
                fill_color,
            ));
        }
    }
}

/// Ready-to-drop GPUI 4-bar live energy meter element for Sidebar/Library/Home.
pub fn render_micro_bars_el(
    id: &'static str,
    width: f32,
    height: f32,
    sample: WaveformFrameSample,
    anim_phase: f32,
    playing: bool,
    palette: RytmThemePalette,
) -> AnyElement {
    let w = if width.is_finite() { width.max(0.0) } else { 0.0 };
    let h = if height.is_finite() { height.max(0.0) } else { 0.0 };
    div()
        .id(id)
        .w(px(w))
        .h(px(h))
        .flex_shrink_0()
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    paint_micro_bars(bounds, &sample, anim_phase, playing, &palette, window);
                },
            )
            .size_full(),
        )
        .into_any_element()
}

/// Zero-allocation fixed-array 16-bar sparkline pill element for Library/Home.
pub fn render_sparkline_el(
    id: impl Into<ElementId>,
    width: f32,
    height: f32,
    peaks: [f32; 16],
    progress: f32,
    palette: RytmThemePalette,
) -> AnyElement {
    let w = if width.is_finite() { width.max(0.0) } else { 0.0 };
    let h = if height.is_finite() { height.max(0.0) } else { 0.0 };
    div()
        .id(id)
        .w(px(w))
        .h(px(h))
        .flex_shrink_0()
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    paint_sparkline(bounds, &peaks, progress, &palette, window);
                },
            )
            .size_full(),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::THEME_REGISTRY;

    fn assert_valid_hsla(c: Hsla, ctx: &str) {
        assert!(
            c.h.is_finite() && (0.0..=1.0).contains(&c.h),
            "invalid h={} in {ctx}",
            c.h
        );
        assert!(
            c.s.is_finite() && (0.0..=1.0).contains(&c.s),
            "invalid s={} in {ctx}",
            c.s
        );
        assert!(
            c.l.is_finite() && (0.0..=1.0).contains(&c.l),
            "invalid l={} in {ctx}",
            c.l
        );
        assert!(
            c.a.is_finite() && (0.0..=1.0).contains(&c.a),
            "invalid a={} in {ctx}",
            c.a
        );
    }

    #[test]
    fn spectral_bar_color_is_finite_and_valid_across_edge_inputs_and_all_themes() {
        let edge_triples = [
            (0.0, 0.0, 0.0),
            (1.0, 0.0, 0.0),
            (0.0, 1.0, 0.0),
            (0.0, 0.0, 1.0),
            (1.0, 1.0, 1.0),
            (f32::NAN, 0.5, 0.5),
            (0.5, f32::NAN, f32::INFINITY),
            (f32::NEG_INFINITY, f32::NAN, f32::NAN),
            (-5.0, 42.0, 0.25),
        ];

        for palette in THEME_REGISTRY {
            for &(lo, mi, hi) in &edge_triples {
                for played in [false, true] {
                    for climax in [false, true] {
                        let c = spectral_bar_color(palette, lo, mi, hi, played, climax);
                        assert_valid_hsla(
                            c,
                            &format!(
                                "theme={} ({lo},{mi},{hi}) played={played} climax={climax}",
                                palette.id
                            ),
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn section_labels_and_accent_colors_cover_all_kinds() {
        let palette = &THEME_REGISTRY[0];
        let expected = [
            (WaveformSectionKind::Intro, "Intro", "イントロ"),
            (WaveformSectionKind::Verse, "Verse", "Aメロ"),
            (WaveformSectionKind::Chorus, "Chorus", "サビ"),
            (WaveformSectionKind::Drop, "Drop", "ドロップ"),
            (WaveformSectionKind::Bridge, "Bridge", "ブリッジ"),
            (WaveformSectionKind::Outro, "Outro", "アウトロ"),
        ];
        for (kind, en, ja) in expected {
            assert_eq!(section_label(kind, false), en);
            assert_eq!(section_label(kind, true), ja);
            assert_valid_hsla(section_accent_color(palette, kind), en);
        }
    }
}
