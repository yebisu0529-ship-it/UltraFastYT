use std::{sync::Arc, time::Instant};

use gpui::{
    App, Background, Bounds, Context, Corners, DispatchPhase, FontWeight, HitboxBehavior, Hsla,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ObjectFit, PaintQuad,
    ParentElement, Pixels, Rgba, StatefulInteractiveElement, Styled, StyledImage, Subscription,
    Window, WindowControlArea, canvas, div, fill, img, linear_color_stop, linear_gradient, point,
    prelude::FluentBuilder as _, px, rgb, size,
};
use gpui_component::tooltip::Tooltip;
use rytm_core::{AppAxis, GlassMode, PlaybackStatus, WaveformFxMode, WaveformSectionKind};

use crate::{
    WindowAction,
    app::{ControlAction, UltraFastApp},
    components::{
        SHORTCUT_CONTEXT, cover_flow, cover_sparks, dock::next_queued_track, motion, names, volume,
        waveform,
    },
    glass::{self, Surface},
    http_client::sized_cover_url,
    i18n::{Locale, Text},
    icons::{IconName, icon},
    state::{IndexedWaveform, PlaybackCommand, WaveformFrameSample},
    theme::{RytmThemePalette, control_fills, glow, mix_accent},
};

mod labels;
mod layout;
use layout::{CoverBlock, MiniLayout};

const MAX_MINI_BARS: usize = 48;
const MAX_JEWEL_TICKS: usize = rytm_core::MAX_WAVEFORM_SECTIONS;
const GHOST_FALLBACK_LEVEL: f32 = 0.26;
const GHOST_FALLBACK_ALPHA: f32 = 0.26;
const SUBTLE_FX_SCALE: f32 = 0.35;
const BADGE_MIN_WIDTH_PX: f32 = 236.0;
const BPM_MIN_WIDTH_PX: f32 = 252.0;

struct MiniPeekState {
    hovered: bool,
    hover_spring: motion::Spring,
    last_tick: Instant,
    /// Lets go of a volume drag whose release this window never saw.
    _volume_release: Subscription,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct MiniWaveBar {
    peak: f32,
    low: f32,
    mid: f32,
    high: f32,
    measured: bool,
    is_climax: bool,
}

impl MiniWaveBar {
    const fn ghost() -> Self {
        Self {
            peak: GHOST_FALLBACK_LEVEL,
            low: 0.0,
            mid: 0.0,
            high: 0.0,
            measured: false,
            is_climax: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct MiniJewelTick {
    start_ratio: f32,
    end_ratio: f32,
    kind: WaveformSectionKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MiniHeaderBadge {
    Section(WaveformSectionKind),
    Bpm(u16),
}

#[inline]
fn sanitize_unit(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[inline]
fn safe_clamp(v: f32, lo: f32, hi: f32) -> f32 {
    if !v.is_finite() || !lo.is_finite() || !hi.is_finite() {
        return 0.0;
    }
    if hi <= lo { lo } else { v.clamp(lo, hi) }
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
const fn is_climax_section(kind: WaveformSectionKind) -> bool {
    matches!(
        kind,
        WaveformSectionKind::Chorus | WaveformSectionKind::Drop
    )
}

fn current_palette(app: &UltraFastApp) -> RytmThemePalette {
    app.active_palette()
}

fn format_mmss(ms: u64) -> String {
    let total = ms / 1000;
    format!("{}:{:02}", total / 60, total % 60)
}

fn rounded_quad(
    bounds: Bounds<Pixels>,
    radius: Pixels,
    background: impl Into<gpui::Background>,
) -> PaintQuad {
    let mut quad = fill(bounds, background);
    quad.corner_radii = Corners::all(radius);
    quad
}

fn active_waveform(app: &UltraFastApp) -> Option<Arc<IndexedWaveform>> {
    let pb = &app.store.playback;
    if app.store.axis != AppAxis::Music && pb.current_track.is_none() {
        return None;
    }
    if pb.current_track.is_none() && pb.current_video.is_some() {
        return None;
    }
    let active_id = pb.current_track.as_ref().map(|t| t.id.as_str());
    app.store
        .waveform
        .as_ref()
        .filter(|wf| active_id.is_none_or(|id| wf.track_id == id))
        .cloned()
}

fn effective_timeline_ms(waveform: Option<&IndexedWaveform>, playback_dur_ms: u64) -> u64 {
    match waveform {
        Some(wf) => {
            let wf_span = wf.map.duration_ms.max(wf.map.covered_ms);
            if playback_dur_ms > 0 {
                playback_dur_ms.max(wf.map.covered_ms)
            } else {
                wf_span
            }
        }
        None => playback_dur_ms,
    }
}

fn mini_bar_count(inner_width_px: f32) -> usize {
    if !inner_width_px.is_finite() || inner_width_px <= 2.0 {
        return 0;
    }
    ((inner_width_px / 3.5).floor() as usize).clamp(1, MAX_MINI_BARS)
}

fn mean_u8_slice(bins: &[u8], start: usize, end: usize) -> f32 {
    let len = bins.len();
    let s = start.min(len);
    let e = end.min(len);
    if s >= e {
        return 0.0;
    }
    let sum: u32 = bins[s..e].iter().map(|&v| u32::from(v)).sum();
    (sum as f32 / ((e - s) as f32 * 255.0)).clamp(0.0, 1.0)
}

fn max_u8_slice(bins: &[u8], start: usize, end: usize) -> f32 {
    let len = bins.len();
    let s = start.min(len);
    let e = end.min(len);
    if s >= e {
        return 0.0;
    }
    let peak = bins[s..e].iter().copied().max().unwrap_or(0);
    (f32::from(peak) / 255.0).clamp(0.0, 1.0)
}

fn build_mini_bars(
    waveform: Option<&IndexedWaveform>,
    playback_dur_ms: u64,
    requested_bars: usize,
) -> ([MiniWaveBar; MAX_MINI_BARS], usize) {
    let count = requested_bars.min(MAX_MINI_BARS);
    let mut out = [MiniWaveBar::ghost(); MAX_MINI_BARS];
    if count == 0 {
        return (out, 0);
    }
    let Some(wf) = waveform else {
        return (out, count);
    };
    let n = wf.map.peaks.len();
    if n == 0 || wf.map.covered_ms == 0 {
        return (out, count);
    }
    let timeline_ms = effective_timeline_ms(Some(wf), playback_dur_ms);
    if timeline_ms == 0 {
        return (out, count);
    }

    let covered_ms = wf.map.covered_ms;
    let complete_span_ms = wf.map.duration_ms.max(covered_ms).max(1);

    for (i, slot) in out.iter_mut().take(count).enumerate() {
        let r0 = i as f64 / count as f64;
        let r1 = (i + 1) as f64 / count as f64;
        let rmid = (i as f64 + 0.5) / count as f64;

        let (t0_ms, t1_ms, sample_mid_ms, sec_ms) = if wf.map.is_complete {
            let s0 = ((r0 * complete_span_ms as f64).round() as u64).min(covered_ms);
            let s1 = ((r1 * complete_span_ms as f64).round() as u64)
                .min(covered_ms)
                .max(s0);
            let smid = ((rmid * complete_span_ms as f64).round() as u64).min(covered_ms);
            let section_t = (rmid * timeline_ms as f64).round() as u64;
            (s0, s1, smid, section_t)
        } else {
            let mid_timeline = (rmid * timeline_ms as f64).round() as u64;
            if mid_timeline > covered_ms {
                continue;
            }
            let s0 = ((r0 * timeline_ms as f64).round() as u64).min(covered_ms);
            let s1 = ((r1 * timeline_ms as f64).round() as u64)
                .min(covered_ms)
                .max(s0);
            (s0, s1, mid_timeline.min(covered_ms), mid_timeline)
        };

        let (b0, b1) = if wf.map.bin_width_ms > 0 {
            let bw = wf.map.bin_width_ms;
            let start = ((t0_ms / bw) as usize).min(n - 1);
            let end = (t1_ms.div_ceil(bw) as usize).max(start + 1).min(n);
            (start, end)
        } else {
            let cov = covered_ms.max(1);
            let start = (((t0_ms.min(cov) as u128 * n as u128) / cov as u128) as usize).min(n - 1);
            let end = (((t1_ms.min(cov) as u128 * n as u128).div_ceil(cov as u128)) as usize)
                .max(start + 1)
                .min(n);
            (start, end)
        };

        let (peak, low, mid, high) = if b1 - b0 >= 2 {
            (
                max_u8_slice(&wf.map.peaks, b0, b1),
                mean_u8_slice(&wf.map.low, b0, b1),
                mean_u8_slice(&wf.map.mid, b0, b1),
                mean_u8_slice(&wf.map.high, b0, b1),
            )
        } else if let Some((p, l, m, h, _)) = wf.sample_channels(sample_mid_ms) {
            (p, l, m, h)
        } else {
            (
                max_u8_slice(&wf.map.peaks, b0, b1),
                mean_u8_slice(&wf.map.low, b0, b1),
                mean_u8_slice(&wf.map.mid, b0, b1),
                mean_u8_slice(&wf.map.high, b0, b1),
            )
        };

        let is_climax = wf
            .section_at(sec_ms)
            .is_some_and(|sec| is_climax_section(sec.kind));

        *slot = MiniWaveBar {
            peak: sanitize_unit(peak),
            low: sanitize_unit(low),
            mid: sanitize_unit(mid),
            high: sanitize_unit(high),
            measured: true,
            is_climax,
        };
    }

    (out, count)
}

fn collect_jewel_ticks(
    waveform: Option<&IndexedWaveform>,
    playback_dur_ms: u64,
) -> ([MiniJewelTick; MAX_JEWEL_TICKS], usize) {
    let mut ticks = [MiniJewelTick {
        start_ratio: 0.0,
        end_ratio: 0.0,
        kind: WaveformSectionKind::Chorus,
    }; MAX_JEWEL_TICKS];

    let Some(wf) = waveform else {
        return (ticks, 0);
    };
    let timeline_ms = effective_timeline_ms(Some(wf), playback_dur_ms);
    if timeline_ms == 0 {
        return (ticks, 0);
    }

    let mut count = 0usize;
    for sec in &wf.sections {
        if !is_climax_section(sec.kind) || count >= MAX_JEWEL_TICKS {
            continue;
        }
        let start_ratio = sanitize_unit(sec.start_ms as f32 / timeline_ms as f32);
        let end_ratio = sanitize_unit(sec.end_ms as f32 / timeline_ms as f32).max(start_ratio);
        ticks[count] = MiniJewelTick {
            start_ratio,
            end_ratio,
            kind: sec.kind,
        };
        count += 1;
    }

    (ticks, count)
}

fn resolve_mini_badge(
    section_kind: Option<WaveformSectionKind>,
    bpm: Option<f32>,
    viewport_width_px: f32,
) -> Option<MiniHeaderBadge> {
    if !viewport_width_px.is_finite() || viewport_width_px < BADGE_MIN_WIDTH_PX {
        return None;
    }
    if let Some(kind) = section_kind.filter(|&k| is_climax_section(k)) {
        return Some(MiniHeaderBadge::Section(kind));
    }
    if viewport_width_px >= BPM_MIN_WIDTH_PX
        && let Some(raw_bpm) = bpm.filter(|v| v.is_finite() && (30.0..=300.0).contains(v))
    {
        return Some(MiniHeaderBadge::Bpm(raw_bpm.round() as u16));
    }
    None
}

fn beat_breath_amount(playing: bool, fx_mode: WaveformFxMode, sample: &WaveformFrameSample) -> f32 {
    if !playing || fx_mode == WaveformFxMode::Off || sample.fx_mode == WaveformFxMode::Off {
        return 0.0;
    }
    let subtle = fx_mode == WaveformFxMode::Subtle || sample.fx_mode == WaveformFxMode::Subtle;
    let mode_scale = if subtle { SUBTLE_FX_SCALE } else { 1.0 };
    // `AppStore::step_waveform_frame` pre-scales `beat_pulse` by 0.35 in `Subtle` while leaving
    // `bass` unscaled; capping `beat_pulse` to `mode_scale` also guards mid-frame config switches.
    let pulse = sanitize_unit(sample.beat_pulse).min(mode_scale);
    let bass = sanitize_unit(sample.bass) * mode_scale;
    let drop_lift = if subtle {
        0.0
    } else {
        sanitize_unit(sample.drop_impact) * 0.14
    };
    cover_sparks::audio_presence(sample)
        * safe_clamp(pulse * 0.82 + bass * 0.18 + drop_lift, 0.0, mode_scale)
}

fn breath_border_color(palette: &RytmThemePalette, breath: f32, is_climax: bool) -> Hsla {
    let b = sanitize_unit(breath);
    let base = rgb(palette.border);
    if b <= 0.001 {
        return sanitize_hsla(Hsla::from(base));
    }
    let tint_hex = if is_climax {
        mix_accent(palette.accent, palette.secondary_accent, 0.30)
    } else {
        palette.accent
    };
    let tint = rgb(tint_hex);
    let mix = safe_clamp(b * 0.36, 0.0, 0.42);
    let mut hsla: Hsla = Rgba {
        r: sanitize_unit(base.r * (1.0 - mix) + tint.r * mix),
        g: sanitize_unit(base.g * (1.0 - mix) + tint.g * mix),
        b: sanitize_unit(base.b * (1.0 - mix) + tint.b * mix),
        a: 1.0,
    }
    .into();
    if palette.dark {
        hsla.l = safe_clamp(hsla.l + b * 0.06, 0.0, 0.92);
    } else {
        hsla.l = safe_clamp(hsla.l - b * 0.04, 0.08, 1.0);
        hsla.s = safe_clamp(hsla.s + b * 0.06, 0.0, 1.0);
    }
    sanitize_hsla(hsla)
}

fn glass_edge_color(edge: Rgba, palette: &RytmThemePalette, breath: f32, is_climax: bool) -> Hsla {
    let b = sanitize_unit(breath);
    if b <= 0.001 {
        return sanitize_hsla(Hsla::from(edge));
    }
    let tint = rgb(if is_climax {
        mix_accent(palette.accent, palette.secondary_accent, 0.30)
    } else {
        palette.accent
    });
    let mix = safe_clamp(b * 0.5, 0.0, 0.55);
    sanitize_hsla(
        Rgba {
            r: sanitize_unit(edge.r * (1.0 - mix) + tint.r * mix),
            g: sanitize_unit(edge.g * (1.0 - mix) + tint.g * mix),
            b: sanitize_unit(edge.b * (1.0 - mix) + tint.b * mix),
            a: safe_clamp(edge.a + b * 0.30, 0.0, 1.0),
        }
        .into(),
    )
}

fn breath_strip_edge_color(palette: &RytmThemePalette, breath: f32, is_climax: bool) -> Hsla {
    let b = sanitize_unit(breath);
    if b <= 0.001 {
        return sanitize_hsla(Hsla::from(rgb(palette.border)).alpha(0.32));
    }
    let mut color = breath_border_color(palette, b, is_climax);
    color.a = safe_clamp(0.32 + b * 0.34, 0.0, 0.72);
    sanitize_hsla(color)
}

fn render_header_badge(
    badge: MiniHeaderBadge,
    ja: bool,
    palette: &RytmThemePalette,
) -> impl IntoElement {
    match badge {
        MiniHeaderBadge::Section(kind) => {
            let accent = waveform::section_accent_color(palette, kind);
            let label = waveform::section_label(kind, ja);
            div()
                .id("mini-section-pill")
                .flex_none()
                .h(px(15.0))
                .px_1p5()
                .rounded_full()
                .bg(accent.alpha(0.16))
                .border_1()
                .border_color(accent.alpha(0.38))
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .w(px(4.0))
                        .h(px(4.0))
                        .rounded_full()
                        .bg(accent.alpha(0.95)),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(accent)
                        .child(label),
                )
                .into_any_element()
        }
        MiniHeaderBadge::Bpm(bpm) => {
            let border = Hsla::from(rgb(palette.border)).alpha(0.55);
            let bg = Hsla::from(rgb(palette.well)).alpha(0.75);
            let text = Hsla::from(rgb(palette.secondary_text));
            div()
                .id("mini-bpm-badge")
                .flex_none()
                .h(px(15.0))
                .px_1p5()
                .rounded_full()
                .bg(bg)
                .border_1()
                .border_color(border)
                .flex()
                .items_center()
                .child(
                    div()
                        .text_size(px(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(text)
                        .child(format!("{bpm} BPM")),
                )
                .into_any_element()
        }
    }
}

fn render_mini_progress(
    app: &UltraFastApp,
    palette: RytmThemePalette,
    waveform: Option<Arc<IndexedWaveform>>,
    breath: f32,
    is_climax_now: bool,
    strip_height_px: f32,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement {
    let pos_ms = app.store.playback_position_ms();
    let dur_ms = app.store.playback.duration_ms;
    let timeline_ms = effective_timeline_ms(waveform.as_deref(), dur_ms);
    let ratio = if timeline_ms > 0 {
        sanitize_unit(pos_ms as f32 / timeline_ms as f32)
    } else {
        0.0
    };

    let (ticks, tick_count) = collect_jewel_ticks(waveform.as_deref(), dur_ms);
    let edge_color = breath_strip_edge_color(&palette, breath, is_climax_now);
    let well_bg = sanitize_hsla(Hsla::from(rgb(palette.well)).alpha(0.42));
    let ghost_unplayed =
        sanitize_hsla(Hsla::from(rgb(palette.muted_text)).alpha(GHOST_FALLBACK_ALPHA));
    let ghost_played = {
        let mut c = waveform::spectral_bar_color(&palette, 0.0, 0.0, 0.0, true, false);
        c.a = 0.72;
        sanitize_hsla(c)
    };
    let cursor_color = sanitize_hsla(Hsla::from(rgb(palette.foreground)).alpha(0.92));
    let entity = cx.entity().downgrade();

    canvas(
        move |bounds, window, _cx| {
            let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
            (bounds, hitbox)
        },
        move |bounds, (_, hitbox), window, _cx| {
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            if !w.is_finite() || !h.is_finite() || w <= 2.0 || h <= 2.0 {
                return;
            }

            window.paint_quad(rounded_quad(
                Bounds::new(bounds.origin, size(px(w), px(h))),
                px(0.0),
                well_bg,
            ));
            window.paint_quad(rounded_quad(
                Bounds::new(bounds.origin, size(px(w), px(1.0))),
                px(0.0),
                edge_color,
            ));

            let pad_x = if w > 24.0 { 6.0 } else { 0.0 };
            let inner_w = (w - pad_x * 2.0).max(1.0);
            let inner_x0 = bounds.origin.x + px(pad_x);

            let bar_count = mini_bar_count(inner_w);
            if bar_count > 0 {
                let (bars, count) = build_mini_bars(waveform.as_deref(), dur_ms, bar_count);
                let step = inner_w / count as f32;
                let bar_w = safe_clamp(step * 0.62, 1.0, (step - 0.8).max(1.0));
                let bar_radius = px(safe_clamp(bar_w * 0.5, 0.5, 1.6));
                let usable_h = (h - 3.0).max(1.5);
                let min_h = safe_clamp(usable_h * 0.20, 1.5, usable_h);
                let center_y = 1.5 + usable_h * 0.5;

                for (i, bar) in bars.iter().take(count).enumerate() {
                    let mid_frac = (i as f32 + 0.5) / count as f32;
                    let played = ratio > 0.001 && mid_frac <= ratio;
                    let amp = if bar.measured {
                        sanitize_unit(bar.peak)
                    } else {
                        GHOST_FALLBACK_LEVEL
                    };
                    let bar_h = safe_clamp(min_h + amp * (usable_h - min_h), min_h, usable_h);
                    let bx = inner_x0 + px(i as f32 * step + (step - bar_w) * 0.5);
                    let by =
                        bounds.origin.y + px(safe_clamp(center_y - bar_h * 0.5, 1.0, h - bar_h));

                    let fill_color = if bar.measured {
                        waveform::spectral_bar_color(
                            &palette,
                            bar.low,
                            bar.mid,
                            bar.high,
                            played,
                            bar.is_climax,
                        )
                    } else if played {
                        ghost_played
                    } else {
                        ghost_unplayed
                    };

                    window.paint_quad(rounded_quad(
                        Bounds::new(point(bx, by), size(px(bar_w), px(bar_h))),
                        bar_radius,
                        fill_color,
                    ));

                    if bar.measured && played && bar_h >= 4.5 && bar.low > 0.12 {
                        let bass_h = safe_clamp(
                            bar_h * (0.32 + 0.46 * bar.low),
                            1.5,
                            (bar_h - 1.0).max(1.5),
                        );
                        let bass_y = bounds.origin.y
                            + px(safe_clamp(center_y - bass_h * 0.5, 1.0, h - bass_h));
                        let mut bass_core = waveform::spectral_bar_color(
                            &palette,
                            1.0,
                            bar.mid * 0.25,
                            0.0,
                            true,
                            bar.is_climax,
                        );
                        bass_core.a = 0.38;
                        window.paint_quad(rounded_quad(
                            Bounds::new(point(bx, bass_y), size(px(bar_w), px(bass_h))),
                            bar_radius,
                            sanitize_hsla(bass_core),
                        ));
                    }
                }
            }

            if tick_count > 0 && h >= 4.0 && inner_w >= 8.0 {
                let pip_size = safe_clamp(h * 0.24, 2.0, 3.0);
                let pip_radius = px(pip_size * 0.5);
                let mut last_tick_px = -16.0_f32;

                for tick in ticks.iter().take(tick_count) {
                    let tx_rel = tick.start_ratio * inner_w;
                    if tx_rel - last_tick_px < 4.0 {
                        continue;
                    }
                    last_tick_px = tx_rel;

                    let jewel = waveform::section_accent_color(&palette, tick.kind);
                    let in_section = ratio >= tick.start_ratio && ratio < tick.end_ratio;
                    let reached = ratio >= tick.start_ratio;

                    let span_w = ((tick.end_ratio - tick.start_ratio) * inner_w).max(0.0);
                    if span_w >= 3.0 && h >= 7.0 {
                        let sx = safe_clamp(tx_rel, 0.0, (inner_w - 2.0).max(0.0));
                        let sw = safe_clamp(span_w, 2.0, (inner_w - sx).max(2.0));
                        let span_alpha = if in_section {
                            0.42
                        } else if reached {
                            0.28
                        } else {
                            0.18
                        };
                        window.paint_quad(rounded_quad(
                            Bounds::new(
                                point(inner_x0 + px(sx), bounds.origin.y + px(0.5)),
                                size(px(sw), px(1.0)),
                            ),
                            px(0.5),
                            sanitize_hsla(jewel.alpha(span_alpha)),
                        ));
                    }

                    let max_pip_x = (inner_w - pip_size).max(0.0);
                    let pip_x = safe_clamp(tx_rel - pip_size * 0.5, 0.0, max_pip_x);
                    if in_section && inner_w >= pip_size + 2.0 {
                        let halo_w = safe_clamp(pip_size + 2.0, pip_size, inner_w);
                        let halo_x =
                            safe_clamp(tx_rel - halo_w * 0.5, 0.0, (inner_w - halo_w).max(0.0));
                        window.paint_quad(rounded_quad(
                            Bounds::new(
                                point(inner_x0 + px(halo_x), bounds.origin.y + px(0.5)),
                                size(px(halo_w), px(pip_size + 1.0)),
                            ),
                            px((pip_size + 1.0) * 0.5),
                            sanitize_hsla(jewel.alpha(0.24)),
                        ));
                    }

                    let pip_alpha = if in_section {
                        1.0
                    } else if reached {
                        0.92
                    } else {
                        0.76
                    };
                    window.paint_quad(rounded_quad(
                        Bounds::new(
                            point(inner_x0 + px(pip_x), bounds.origin.y + px(1.0)),
                            size(px(pip_size), px(pip_size)),
                        ),
                        pip_radius,
                        sanitize_hsla(jewel.alpha(pip_alpha)),
                    ));
                }
            }

            if timeline_ms > 0 && ratio > 0.002 && ratio < 0.999 && h >= 4.0 {
                let needle_w = 1.5_f32;
                let nx = safe_clamp(
                    ratio * inner_w - needle_w * 0.5,
                    0.0,
                    (inner_w - needle_w).max(0.0),
                );
                let ny = 1.5_f32;
                let nh = (h - 2.5).max(1.5);
                window.paint_quad(rounded_quad(
                    Bounds::new(
                        point(inner_x0 + px(nx), bounds.origin.y + px(ny)),
                        size(px(needle_w), px(nh)),
                    ),
                    px(0.75),
                    cursor_color,
                ));
            }

            let seek_dur_ms = if dur_ms > 0 { dur_ms } else { timeline_ms };
            let e_down = entity;
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                    return;
                }
                if !hitbox.is_hovered(window) || seek_dur_ms == 0 || inner_w <= 1.0 {
                    return;
                }
                let x_px: f32 = (event.position.x - bounds.origin.x).into();
                let target_ratio = safe_clamp((x_px - pad_x) / inner_w, 0.0, 1.0);
                let target_ms = (f64::from(target_ratio) * seek_dur_ms as f64).round() as u64;
                let _ = e_down.update(cx, |app, cx| {
                    app.playback(PlaybackCommand::Seek(target_ms), cx);
                });
                cx.stop_propagation();
            });
        },
    )
    .w_full()
    .h(px(strip_height_px))
    .flex_none()
    .cursor_pointer()
}

/// Keeps a press on a button inside a drag surface from moving the window instead.
fn swallow_drag(_: &MouseDownEvent, window: &mut Window, cx: &mut App) {
    window.prevent_default();
    cx.stop_propagation();
}

/// Lets `surface` move the window. A double click goes back to the full window. Left to the
/// system, it would maximise the mini window while it stays on top of every other one.
fn drag_surface<E: InteractiveElement>(surface: E, cx: &Context<UltraFastApp>) -> E {
    surface
        .window_control_area(WindowControlArea::Drag)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|app, event: &MouseDownEvent, window, cx| {
                if event.click_count == 2 {
                    cx.stop_propagation();
                    app.dispatch(ControlAction::Window(WindowAction::ToggleMini), window, cx);
                } else {
                    window.start_window_move();
                }
            }),
        )
}

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement {
    let scale = window.scale_factor();
    let viewport = window.viewport_size();
    let raw_vw: f32 = viewport.width.into();
    let raw_vh: f32 = viewport.height.into();
    let viewport_w = if raw_vw.is_finite() && raw_vw > 0.0 {
        raw_vw
    } else {
        360.0
    };
    let viewport_h = if raw_vh.is_finite() && raw_vh > 0.0 {
        raw_vh
    } else {
        112.0
    };

    let palette = current_palette(app);
    let glass_mode = app.store.config.glass_mode;
    let accent = rgb(palette.accent);
    let accent2 = rgb(palette.secondary_accent);
    let on_accent = rgb(palette.on_accent);
    let orb_end = rgb(mix_accent(palette.accent, palette.secondary_accent, 0.35));
    let bg_elevated = rgb(palette.elevated);
    let (_, bg_well, bg_hover) = control_fills(&palette, glass_mode);
    let border = rgb(palette.border);
    let fg = rgb(palette.foreground);
    let fg_sec = rgb(palette.secondary_text);
    let fg_muted = rgb(palette.muted_text);

    let pb = &app.store.playback;
    let is_playing = matches!(pb.status, PlaybackStatus::Playing | PlaybackStatus::Loading);
    let playing_live = pb.status == PlaybackStatus::Playing
        && app.store.axis == AppAxis::Music
        && pb.current_track.is_some();
    let shown_volume = volume::shown_for(cx, pb);
    let muted = shown_volume.silent();
    let pos_ms = app.store.playback_position_ms();
    let dur_ms = pb.duration_ms;

    let (title, artist, art) = pb
        .current_track
        .as_ref()
        .map(|t| {
            (
                t.title.clone(),
                t.artist.clone(),
                sized_cover_url(&t.thumbnail_url, 58.0, scale),
            )
        })
        .or_else(|| {
            pb.current_video.as_ref().map(|v| {
                (
                    v.title.clone(),
                    v.channel.clone(),
                    sized_cover_url(&v.thumbnail_url, 58.0, scale),
                )
            })
        })
        .unwrap_or_else(|| {
            (
                app.store.tr(Text::NothingPlaying).to_string(),
                app.store.tr(Text::App).to_string(),
                None,
            )
        });

    let next_track = next_queued_track(pb).cloned();
    let next_art = next_track
        .as_ref()
        .and_then(|t| sized_cover_url(&t.thumbnail_url, 46.0, scale));
    let next_tip = next_track.as_ref().map_or_else(
        || app.store.tr(Text::Next).to_string(),
        |t| format!("{}: {}", app.store.t("Next", "次"), t.title),
    );

    let plan = MiniLayout::plan(viewport_w, viewport_h, next_track.is_some());
    if !plan.volume_rail {
        volume::cancel_drag(cx);
    }
    let locale = app.store.locale;
    let return_page =
        labels::return_target(app.store.axis, app.store.music_view, app.store.yt_view);
    let return_tip = labels::return_tooltip(locale, return_page);
    let close_tip = labels::close_tooltip(locale, app.tray_available);
    let play_tip = labels::play_tooltip(locale, is_playing);
    let mute_tip = labels::mute_tooltip(locale, pb.muted);
    let title_tip = (pb.current_track.is_some() || pb.current_video.is_some()).then(|| {
        if artist.is_empty() {
            title.clone()
        } else {
            format!("{title} · {artist}")
        }
    });

    let reduce_motion = cx.reduce_motion();
    let fx_mode = app.store.effective_waveform_fx(reduce_motion);
    let waveform = active_waveform(app);
    let section_kind = waveform
        .as_deref()
        .and_then(|wf| wf.section_at(pos_ms))
        .map(|s| s.kind)
        .or_else(|| {
            app.store
                .waveform_frame
                .section_kind
                .filter(|_| waveform.is_some())
        });
    let is_climax_now = section_kind.is_some_and(is_climax_section);
    let bpm = waveform.as_deref().and_then(|wf| wf.map.bpm);
    let header_badge = resolve_mini_badge(section_kind, bpm, viewport_w);
    let breath = beat_breath_amount(playing_live, fx_mode, &app.store.waveform_frame);
    let outer_border_color = if glass_mode == GlassMode::Off {
        breath_border_color(&palette, breath, is_climax_now)
    } else {
        glass_edge_color(glass::edge(glass_mode), &palette, breath, is_climax_now)
    };
    let drag_divider_color = if breath > 0.001 {
        let mut c = outer_border_color;
        c.a = safe_clamp(0.60 + breath * 0.22, 0.0, 0.88);
        sanitize_hsla(c)
    } else {
        sanitize_hsla(Hsla::from(border).alpha(0.6))
    };

    let owner = cx.weak_entity();
    let peek_state = window.use_state(cx, |window, cx| MiniPeekState {
        hovered: false,
        hover_spring: motion::Spring::new(motion::SpringConfig::HOVER, 0.0, reduce_motion),
        last_tick: Instant::now(),
        _volume_release: cx.observe_window_activation(window, move |_, window, cx| {
            if !window.is_window_active() {
                volume::cancel_drag(cx);
                let _ = owner.update(cx, |_, cx| cx.notify());
            }
        }),
    });
    let (cover_hovered, hover_t, needs_frame) = peek_state.update(cx, |state, _| {
        state.hover_spring.reduce_motion = reduce_motion;
        let now = Instant::now();
        let dt = now
            .saturating_duration_since(state.last_tick)
            .as_secs_f32()
            .clamp(0.0, 0.1);
        state.last_tick = now;
        let target = if state.hovered && next_track.is_some() {
            1.0
        } else {
            0.0
        };
        if (state.hover_spring.target - target).abs() > 0.001 {
            state.hover_spring.set_target(target);
        }
        let active = state.hover_spring.step(dt);
        (
            state.hovered,
            state.hover_spring.value.clamp(0.0, 1.0),
            active,
        )
    });
    if needs_frame {
        window.request_animation_frame();
    }
    let peek_px = 10.0 + 6.0 * hover_t;
    let ending_soon = next_track.is_some() && dur_ms > 10_000 && pos_ms + 10_000 >= dur_ms;
    let show_next_sub = next_track.is_some() && (ending_soon || cover_hovered || hover_t > 0.05);

    let time_text = if dur_ms > 0 {
        format!("{} / {}", format_mmss(pos_ms), format_mmss(dur_ms))
    } else {
        app.store.tr(Text::MiniPlayer).to_string()
    };
    let ja = locale == Locale::Ja;

    let return_button = div()
        .id("mini-expand-btn")
        .key_context(SHORTCUT_CONTEXT)
        .h_full()
        .flex_none()
        .px(px(layout::RETURN_PAD_X))
        .rounded(px(6.0))
        .flex()
        .items_center()
        .gap(px(layout::RETURN_GAP))
        .text_color(fg_sec)
        .cursor_pointer()
        .hover(|s| s.bg(bg_hover).text_color(fg))
        .on_mouse_down(MouseButton::Left, swallow_drag)
        .on_click(cx.listener(|app, _, window, cx| {
            app.dispatch(ControlAction::Window(WindowAction::ToggleMini), window, cx);
        }))
        .tooltip(move |window, cx| Tooltip::new(return_tip.clone()).build(window, cx))
        .child(
            div()
                .w(px(layout::RETURN_CHIP))
                .h(px(layout::RETURN_CHIP))
                .flex_none()
                .rounded(px(4.0))
                .bg(linear_gradient(
                    135.0,
                    linear_color_stop(accent, 0.0),
                    linear_color_stop(accent2, 1.0),
                ))
                .text_color(on_accent)
                .flex()
                .items_center()
                .justify_center()
                .child(icon(IconName::Maximize2).size(px(10.0))),
        )
        .when_some(plan.return_label_w, |button, label_w| {
            button.child(
                div()
                    .max_w(px(label_w))
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .truncate()
                    .child(app.store.tr(return_page)),
            )
        });

    let close_button = div()
        .id("mini-close-btn")
        .key_context(SHORTCUT_CONTEXT)
        .w(px(layout::CLOSE_W))
        .h_full()
        .flex_none()
        .rounded(px(6.0))
        .flex()
        .items_center()
        .justify_center()
        .text_color(fg_muted)
        .cursor_pointer()
        .hover(|s| {
            s.bg(rgb(palette.danger).alpha(0.2))
                .text_color(rgb(palette.danger))
        })
        .on_mouse_down(MouseButton::Left, swallow_drag)
        .on_click(cx.listener(|app, _, window, cx| {
            app.dispatch(ControlAction::Window(WindowAction::Close), window, cx);
        }))
        .tooltip(move |window, cx| Tooltip::new(close_tip.clone()).build(window, cx))
        .child(icon(IconName::X).size(px(12.0)));

    let drag_bar = drag_surface(
        div()
            .h(px(layout::HEADER_H))
            .w_full()
            .flex_none()
            .px(px(layout::HEADER_PAD_X))
            .border_b_1()
            .border_color(drag_divider_color)
            .flex()
            .items_center()
            .gap_2()
            .overflow_hidden(),
        cx,
    )
    .child(return_button)
    .child(
        // End-aligned, so a header too narrow for both cuts the badge before the time.
        div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_end()
            .gap_2()
            .when_some(header_badge, |row, badge| {
                row.child(render_header_badge(badge, ja, &palette))
            })
            .child(
                div()
                    .flex_none()
                    .text_xs()
                    .font_features(super::stage::tabular_nums())
                    .text_color(fg_muted)
                    .whitespace_nowrap()
                    .child(time_text),
            ),
    )
    .child(close_button);

    let cover_border_color = if breath > 0.001 {
        breath_border_color(&palette, breath * 0.65, is_climax_now)
    } else {
        sanitize_hsla(Hsla::from(border))
    };

    let prev_tip = app.store.tr(Text::Previous);
    let round_button = |id: &'static str, side: f32, color: Rgba| {
        div()
            .id(id)
            .key_context(SHORTCUT_CONTEXT)
            .w(px(side))
            .h(px(side))
            .flex_none()
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(color)
            .cursor_pointer()
            .hover(|s| s.bg(bg_hover).text_color(fg))
    };

    let body = div()
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(layout::BODY_PAD_X))
        .flex()
        .items_center()
        .gap(px(layout::BODY_GAP))
        .overflow_hidden()
        .when(plan.cover != CoverBlock::Hidden, |row| {
            let peek_entity = peek_state.clone();
            let veil_color = rgb(palette.canvas).alpha(0.45);
            let peek_track = if plan.cover == CoverBlock::Peek {
                next_track.as_ref()
            } else {
                None
            };
            row.child(
                div()
                    .id("mini-cover-block")
                    .relative()
                    .w(px(plan.cover.width()))
                    .h(px(layout::COVER))
                    .flex_none()
                    .children(cover_sparks::render(
                        &app.store,
                        reduce_motion,
                        &palette,
                        cover_sparks::Layout::Mini,
                    ))
                    .on_hover(move |hovered, _, cx| {
                        peek_entity.update(cx, |state, cx| {
                            if state.hovered != *hovered {
                                state.hovered = *hovered;
                                cx.notify();
                            }
                        });
                    })
                    .when_some(peek_track, |block, _| {
                        let sliver_left = layout::COVER + peek_px - 46.0;
                        block.child(
                            div()
                                .absolute()
                                .left(px(sliver_left.round()))
                                .top(px(6.0))
                                .w(px(46.0))
                                .h(px(46.0))
                                .rounded(px(4.0))
                                .overflow_hidden()
                                .bg(bg_well)
                                .border_1()
                                .border_color(border)
                                .map(|el| {
                                    if let Some(url) = next_art {
                                        el.child(img(url).size_full().object_fit(ObjectFit::Cover))
                                    } else {
                                        el.child(
                                            div()
                                                .size_full()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(
                                                    icon(IconName::SkipForward)
                                                        .size(px(14.0))
                                                        .text_color(fg_muted),
                                                ),
                                        )
                                    }
                                })
                                .child(div().absolute().inset_0().bg(veil_color)),
                        )
                    })
                    .child(
                        div()
                            .id("mini-cover-art")
                            .absolute()
                            .left_0()
                            .top_0()
                            .w(px(layout::COVER))
                            .h(px(layout::COVER))
                            .rounded(px(8.0))
                            .overflow_hidden()
                            .bg(bg_well)
                            .border_1()
                            .border_color(cover_border_color)
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .map(|el| {
                                if let Some(url) = art {
                                    el.child(img(url).size_full().object_fit(ObjectFit::Cover))
                                } else if let Some(track) = &pb.current_track {
                                    el.child(cover_flow::missing_cover(&track.id))
                                } else {
                                    el.child(
                                        icon(IconName::Disc3).size(px(22.0)).text_color(fg_muted),
                                    )
                                }
                            }),
                    )
                    .when_some(peek_track, |block, next_item| {
                        let tip = format!("{}: {}", app.store.t("Next", "次"), next_item.title);
                        block.child(
                            div()
                                .id("mini-next-peek")
                                .key_context(SHORTCUT_CONTEXT)
                                .absolute()
                                .left(px(layout::COVER))
                                .top(px(6.0))
                                .w(px(layout::PEEK_W))
                                .h(px(46.0))
                                .cursor_pointer()
                                .tooltip(move |window, cx| {
                                    Tooltip::new(tip.clone()).build(window, cx)
                                })
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.dispatch(
                                        ControlAction::Playback(PlaybackCommand::Next),
                                        window,
                                        cx,
                                    );
                                })),
                        )
                    }),
            )
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(layout::TEXT_ROW_GAP))
                .child(
                    drag_surface(div().id("mini-title").min_w_0().flex().flex_col(), cx)
                        .when_some(title_tip, |block, tip| {
                            block.tooltip(move |window, cx| {
                                Tooltip::new(tip.clone()).build(window, cx)
                            })
                        })
                        .child(
                            div()
                                .text_size(px(13.0))
                                .line_height(px(layout::TITLE_LINE_H))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(fg)
                                .min_w_0()
                                .truncate()
                                .child(title),
                        )
                        .child(
                            div()
                                .h(px(layout::SUB_LINE_H))
                                .min_w_0()
                                .text_xs()
                                .line_height(px(layout::SUB_LINE_H))
                                .map(|line| {
                                    if show_next_sub {
                                        let next_title = next_track
                                            .as_ref()
                                            .map(|t| t.title.clone())
                                            .unwrap_or_default();
                                        line.flex()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(accent)
                                                    .flex_none()
                                                    .child(format!(
                                                        "{} ·",
                                                        app.store.t("Next", "次")
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_color(fg_sec)
                                                    .min_w_0()
                                                    .truncate()
                                                    .child(next_title),
                                            )
                                    } else if let Some(track) = &pb.current_track {
                                        // The text around it moves the window. The name does not.
                                        line.flex().text_color(fg_muted).child(
                                            names::artist_names("mini-artists", track, cx)
                                                .occlude(),
                                        )
                                    } else {
                                        line.text_color(fg_muted).truncate().child(artist)
                                    }
                                }),
                        ),
                )
                .child(
                    div()
                        .h(px(layout::PLAY_BTN))
                        .min_w_0()
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(layout::TRANSPORT_GAP))
                                .child(
                                    round_button("mini-prev", layout::SIDE_BTN, fg_sec)
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.dispatch(
                                                ControlAction::Playback(PlaybackCommand::Previous),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(prev_tip).build(window, cx)
                                        })
                                        .child(icon(IconName::SkipBack).size(px(15.0))),
                                )
                                .child(
                                    div()
                                        .id("mini-play-pause")
                                        .key_context(SHORTCUT_CONTEXT)
                                        .w(px(layout::PLAY_BTN))
                                        .h(px(layout::PLAY_BTN))
                                        .flex_none()
                                        .rounded_full()
                                        .bg(linear_gradient(
                                            135.0,
                                            linear_color_stop(accent, 0.0),
                                            linear_color_stop(orb_end, 1.0),
                                        ))
                                        .text_color(on_accent)
                                        .when(glass_mode != GlassMode::Off, |orb| {
                                            orb.shadow(glow(accent, 0.55, 12.0))
                                                .border_1()
                                                .border_color(glass::edge(glass_mode))
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.opacity(0.9))
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.dispatch(
                                                ControlAction::Playback(PlaybackCommand::Toggle),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(play_tip.clone()).build(window, cx)
                                        })
                                        .child(
                                            icon(if is_playing {
                                                IconName::Pause
                                            } else {
                                                IconName::Play
                                            })
                                            .size(px(16.0)),
                                        ),
                                )
                                .child(
                                    round_button("mini-next", layout::SIDE_BTN, fg_sec)
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.dispatch(
                                                ControlAction::Playback(PlaybackCommand::Next),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(next_tip.clone()).build(window, cx)
                                        })
                                        .child(icon(IconName::SkipForward).size(px(15.0))),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(layout::VOLUME_GAP))
                                .child(
                                    round_button(
                                        "mini-mute",
                                        layout::MUTE_BTN,
                                        if muted { rgb(palette.danger) } else { fg_sec },
                                    )
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.dispatch(
                                            ControlAction::Playback(PlaybackCommand::ToggleMute),
                                            window,
                                            cx,
                                        );
                                    }))
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(mute_tip.clone()).build(window, cx)
                                    })
                                    .child(icon(volume::icon_for(shown_volume)).size(px(14.0))),
                                )
                                .when(plan.volume_rail, |cluster| {
                                    cluster.child(volume::render_volume_canvas(
                                        app,
                                        &palette,
                                        volume::WheelStep::Fine,
                                        volume::RailSize::Regular,
                                        cx,
                                    ))
                                }),
                        ),
                ),
        );

    let root_bg = if glass_mode == GlassMode::Off {
        Background::from(bg_elevated)
    } else {
        glass::surface(&palette, glass_mode, Surface::Chrome)
    };

    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(root_bg)
        .border_1()
        .border_color(outer_border_color)
        .child(drag_bar)
        .child(body)
        .child(render_mini_progress(
            app,
            palette,
            waveform,
            breath,
            is_climax_now,
            plan.strip_h,
            cx,
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::THEME_REGISTRY;
    use rytm_core::{TrackWaveformMap, WaveformSection, WaveformUpdate};

    fn sample_waveform(is_complete: bool, covered_ms: u64, duration_ms: u64) -> IndexedWaveform {
        let bins = if is_complete { 120 } else { 30 };
        let mut peaks = Vec::with_capacity(bins);
        let mut low = Vec::with_capacity(bins);
        let mut mid = Vec::with_capacity(bins);
        let mut high = Vec::with_capacity(bins);
        for i in 0..bins {
            peaks.push(((i * 7 + 80) % 256) as u8);
            low.push(((i * 11 + 40) % 256) as u8);
            mid.push(((i * 5 + 90) % 256) as u8);
            high.push(((i * 9 + 30) % 256) as u8);
        }
        IndexedWaveform::from_update(WaveformUpdate {
            track_id: "track-mini".to_string(),
            playback_epoch: Some("epoch-1".to_string()),
            map: TrackWaveformMap {
                duration_ms,
                covered_ms,
                bin_width_ms: 1_000,
                is_complete,
                peaks,
                low,
                mid,
                high,
                vocal: vec![64; bins],
                bpm: Some(128.4),
                sections: vec![
                    WaveformSection {
                        start_ms: 0,
                        end_ms: 20_000,
                        kind: WaveformSectionKind::Intro,
                        intensity: 70,
                    },
                    WaveformSection {
                        start_ms: 20_000,
                        end_ms: 55_000,
                        kind: WaveformSectionKind::Chorus,
                        intensity: 210,
                    },
                    WaveformSection {
                        start_ms: 75_000,
                        end_ms: 105_000,
                        kind: WaveformSectionKind::Drop,
                        intensity: 245,
                    },
                ],
                ..Default::default()
            },
        })
    }

    #[test]
    fn unavailable_waveform_falls_back_to_26_percent_ghost_bars() {
        let (bars, count) = build_mini_bars(None, 180_000, MAX_MINI_BARS);
        assert_eq!(count, MAX_MINI_BARS);
        for bar in bars.iter().take(count) {
            assert!(!bar.measured);
            assert!((bar.peak - GHOST_FALLBACK_LEVEL).abs() < 1e-6);
        }
    }

    #[test]
    fn partial_waveform_marks_unmeasured_tail_as_26_percent_ghost() {
        let wf = sample_waveform(false, 30_000, 120_000);
        let (bars, count) = build_mini_bars(Some(&wf), 120_000, MAX_MINI_BARS);
        assert_eq!(count, MAX_MINI_BARS);

        let measured_prefix = bars.iter().take(count).take_while(|b| b.measured).count();
        assert_eq!(measured_prefix, 12);
        for bar in &bars[..measured_prefix] {
            assert!(bar.measured);
            assert!((0.0..=1.0).contains(&bar.peak));
            assert!((0.0..=1.0).contains(&bar.low));
            assert!((0.0..=1.0).contains(&bar.mid));
            assert!((0.0..=1.0).contains(&bar.high));
        }
        for bar in &bars[measured_prefix..count] {
            assert!(!bar.measured);
            assert!((bar.peak - GHOST_FALLBACK_LEVEL).abs() < 1e-6);
        }
    }

    #[test]
    fn complete_waveform_populates_all_48_bars_and_climax_flags_and_jewel_ticks() {
        let wf = sample_waveform(true, 120_000, 120_000);
        let (bars, count) = build_mini_bars(Some(&wf), 120_800, MAX_MINI_BARS);
        assert_eq!(count, MAX_MINI_BARS);
        assert!(bars.iter().take(count).all(|b| b.measured));
        assert!(bars.iter().take(count).any(|b| b.is_climax));
        assert!(bars.iter().take(count).any(|b| !b.is_climax));

        let (ticks, tick_count) = collect_jewel_ticks(Some(&wf), 120_000);
        assert_eq!(tick_count, 2);
        assert_eq!(ticks[0].kind, WaveformSectionKind::Chorus);
        assert_eq!(ticks[1].kind, WaveformSectionKind::Drop);
        assert!(ticks[0].start_ratio < ticks[1].start_ratio);
    }

    #[test]
    fn header_badge_prioritizes_climax_section_then_bpm_and_hides_when_narrow() {
        assert_eq!(
            resolve_mini_badge(Some(WaveformSectionKind::Chorus), Some(128.0), 360.0),
            Some(MiniHeaderBadge::Section(WaveformSectionKind::Chorus))
        );
        assert_eq!(
            resolve_mini_badge(Some(WaveformSectionKind::Drop), Some(140.0), 240.0),
            Some(MiniHeaderBadge::Section(WaveformSectionKind::Drop))
        );
        assert_eq!(
            resolve_mini_badge(Some(WaveformSectionKind::Verse), Some(128.4), 360.0),
            Some(MiniHeaderBadge::Bpm(128))
        );
        assert_eq!(
            resolve_mini_badge(Some(WaveformSectionKind::Chorus), Some(128.0), 180.0),
            None
        );
        assert_eq!(resolve_mini_badge(None, Some(f32::NAN), 360.0), None);
    }

    #[test]
    fn silent_beats_in_a_tempo_grid_do_not_flash_the_mini_border() {
        let frame = WaveformFrameSample {
            beat_serial: 21,
            beat_pulse: 1.0,
            drop_impact: 0.8,
            has_waveform: true,
            energy: 1.0 / 255.0,
            fx_mode: WaveformFxMode::Dynamic,
            ..Default::default()
        };
        assert_eq!(
            beat_breath_amount(true, WaveformFxMode::Dynamic, &frame),
            0.0
        );
    }

    #[test]
    fn beat_breath_scales_35_percent_in_subtle_and_stays_static_when_paused_or_off() {
        let dynamic_sample = WaveformFrameSample {
            beat_pulse: 0.8,
            bass: 0.5,
            fx_mode: WaveformFxMode::Dynamic,
            ..Default::default()
        };
        let subtle_sample = WaveformFrameSample {
            beat_pulse: 0.8 * SUBTLE_FX_SCALE,
            bass: 0.5,
            fx_mode: WaveformFxMode::Subtle,
            ..Default::default()
        };

        let dyn_breath = beat_breath_amount(true, WaveformFxMode::Dynamic, &dynamic_sample);
        let sub_breath = beat_breath_amount(true, WaveformFxMode::Subtle, &subtle_sample);
        assert!(dyn_breath > 0.0);
        assert!((sub_breath - dyn_breath * SUBTLE_FX_SCALE).abs() < 1e-5);

        assert_eq!(
            beat_breath_amount(false, WaveformFxMode::Dynamic, &dynamic_sample),
            0.0
        );
        assert_eq!(
            beat_breath_amount(true, WaveformFxMode::Off, &dynamic_sample),
            0.0
        );

        for palette in THEME_REGISTRY {
            let static_border = breath_border_color(palette, 0.0, false);
            let live_border = breath_border_color(palette, dyn_breath, true);
            assert!(static_border.l.is_finite() && live_border.l.is_finite());
            assert_ne!(static_border, live_border);
        }
    }

    #[test]
    fn glass_edge_keeps_the_shared_rim_at_rest_and_warms_toward_the_accent_on_the_beat() {
        for mode in [GlassMode::Clear, GlassMode::Dark] {
            let edge = glass::edge(mode);
            for palette in THEME_REGISTRY {
                let rest = glass_edge_color(edge, palette, 0.0, false);
                assert_eq!(rest, Hsla::from(edge));
                assert_eq!(glass_edge_color(edge, palette, f32::NAN, true), rest);

                let beat = glass_edge_color(edge, palette, 1.0, false);
                let climax = glass_edge_color(edge, palette, 1.0, true);
                assert!(beat.a > rest.a, "{}", palette.id);
                assert_ne!(beat, rest, "{}", palette.id);
                assert_ne!(beat, climax, "{}", palette.id);
                for color in [beat, climax] {
                    assert!(
                        [color.h, color.s, color.l, color.a]
                            .into_iter()
                            .all(|v| v.is_finite() && (0.0..=1.0).contains(&v))
                    );
                }
            }
        }
    }

    #[test]
    fn narrow_and_degenerate_dimensions_never_panic() {
        for w in [
            f32::NAN,
            f32::NEG_INFINITY,
            -20.0,
            0.0,
            0.5,
            2.0,
            2.1,
            3.5,
            12.0,
            120.0,
            360.0,
            f32::INFINITY,
        ] {
            let count = mini_bar_count(w);
            assert!(count <= MAX_MINI_BARS);
            let _ = build_mini_bars(None, 0, count);
            let _ = resolve_mini_badge(Some(WaveformSectionKind::Drop), Some(125.0), w);
        }
        assert_eq!(safe_clamp(5.0, 10.0, 2.0), 10.0);
        assert_eq!(safe_clamp(f32::NAN, 0.0, 1.0), 0.0);
    }
}
