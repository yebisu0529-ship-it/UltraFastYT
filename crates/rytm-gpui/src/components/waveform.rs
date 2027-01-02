use std::{cell::RefCell, rc::Rc};

use gpui::{
    AnyElement, Background, Bounds, Corners, ElementId, Hsla, InteractiveElement, IntoElement,
    PaintQuad, ParentElement, Pixels, Rgba, Styled, Window, canvas, div, fill, point, px, rgb,
    size,
};
use rytm_core::{WaveformFxMode, WaveformSectionKind};

use crate::{
    state::{IndexedWaveform, WaveformFrameSample},
    theme::{RytmThemePalette, mix_accent},
};

const WAVEFORM_BAR_MEMO_SLOTS: usize = 4;
pub(crate) const MAX_MINI_WAVE_BARS: usize = 48;
pub(crate) const MINI_GHOST_FALLBACK_LEVEL: f32 = 0.26;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum WaveformResampleProfile {
    DockScrub,
    MiniStrip,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ResampledWaveBar {
    pub amp: f32,
    pub low: f32,
    pub mid: f32,
    pub high: f32,
    pub measured: bool,
    pub is_climax: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct MemoizedWaveBars {
    pub heights: Rc<[f32]>,
    pub bars: Rc<[ResampledWaveBar]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WaveformBarCacheKey {
    profile: WaveformResampleProfile,
    has_waveform: bool,
    generation: u64,
    covered_ms: u64,
    duration_ms: u64,
    timeline_ms: u64,
    bins_len: usize,
    bar_count: usize,
}

#[derive(Default)]
struct WaveformBarLru {
    entries: [Option<(WaveformBarCacheKey, MemoizedWaveBars)>; WAVEFORM_BAR_MEMO_SLOTS],
}

impl WaveformBarLru {
    fn get(&mut self, key: WaveformBarCacheKey) -> Option<MemoizedWaveBars> {
        let idx = self
            .entries
            .iter()
            .position(|slot| slot.as_ref().is_some_and(|(k, _)| *k == key))?;
        let hit = self.entries[idx].as_ref().map(|(_, v)| v.clone())?;
        if idx > 0 {
            self.entries[..=idx].rotate_right(1);
        }
        Some(hit)
    }

    fn insert(&mut self, key: WaveformBarCacheKey, value: MemoizedWaveBars) {
        self.entries.rotate_right(1);
        self.entries[0] = Some((key, value));
    }
}

thread_local! {
    static WAVEFORM_BAR_MEMO: RefCell<WaveformBarLru> = RefCell::new(WaveformBarLru::default());
}

#[inline]
const fn is_climax_section(kind: WaveformSectionKind) -> bool {
    matches!(
        kind,
        WaveformSectionKind::Chorus | WaveformSectionKind::Drop
    )
}

pub(crate) fn ghost_waveform_amp(frac: f32) -> f32 {
    let u = if frac.is_finite() {
        frac.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let slow = 0.5 + 0.5 * (u * 13.5 + 0.6).sin();
    let mid = 0.5 + 0.5 * (u * 31.0 + 1.4).cos();
    let detail = 0.5 + 0.5 * (u * 67.0 + 2.3).sin();
    (0.20 + slow * 0.24 + mid * 0.14 + detail * 0.08).clamp(0.18, 0.72)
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

pub(crate) fn effective_mini_timeline_ms(
    waveform: Option<&IndexedWaveform>,
    playback_dur_ms: u64,
) -> u64 {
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

pub(crate) fn memoized_dock_bars(
    wf: Option<&IndexedWaveform>,
    dur_ms: u64,
    bar_count: usize,
) -> MemoizedWaveBars {
    if bar_count == 0 {
        return MemoizedWaveBars {
            heights: Rc::from(Vec::<f32>::new()),
            bars: Rc::from(Vec::<ResampledWaveBar>::new()),
        };
    }
    let effective_dur = if dur_ms > 0 {
        dur_ms
    } else {
        wf.map_or(0, |w| w.map.duration_ms.max(w.map.covered_ms))
    };
    let key = match wf {
        Some(w) => WaveformBarCacheKey {
            profile: WaveformResampleProfile::DockScrub,
            has_waveform: true,
            generation: w.generation,
            covered_ms: w.map.covered_ms,
            duration_ms: w.map.duration_ms,
            timeline_ms: effective_dur,
            bins_len: w.map.peaks.len(),
            bar_count,
        },
        None => WaveformBarCacheKey {
            profile: WaveformResampleProfile::DockScrub,
            has_waveform: false,
            generation: 0,
            covered_ms: 0,
            duration_ms: 0,
            timeline_ms: effective_dur,
            bins_len: 0,
            bar_count,
        },
    };
    if let Some(hit) = WAVEFORM_BAR_MEMO.with(|memo| memo.borrow_mut().get(key)) {
        return hit;
    }

    let mut heights = Vec::with_capacity(bar_count);
    let mut bars = Vec::with_capacity(bar_count);
    for bar_idx in 0..bar_count {
        let frac = ((bar_idx as f32 + 0.5) / bar_count as f32).clamp(0.0, 1.0);
        let bar = if let Some(w) = wf
            && let Some((amp, low, mid, high)) =
                w.sample_bar_channels(bar_idx, bar_count, effective_dur)
        {
            let bar_ms = ((frac as f64) * (effective_dur as f64)).round() as u64;
            let is_climax = w
                .section_at(bar_ms)
                .is_some_and(|s| is_climax_section(s.kind));
            ResampledWaveBar {
                amp,
                low,
                mid,
                high,
                measured: true,
                is_climax,
            }
        } else {
            ResampledWaveBar {
                amp: ghost_waveform_amp(frac),
                low: 0.0,
                mid: 0.0,
                high: 0.0,
                measured: false,
                is_climax: false,
            }
        };
        heights.push(bar.amp);
        bars.push(bar);
    }

    let result = MemoizedWaveBars {
        heights: Rc::from(heights),
        bars: Rc::from(bars),
    };
    WAVEFORM_BAR_MEMO.with(|memo| memo.borrow_mut().insert(key, result.clone()));
    result
}

pub(crate) fn memoized_mini_bars(
    waveform: Option<&IndexedWaveform>,
    playback_dur_ms: u64,
    requested_bars: usize,
) -> MemoizedWaveBars {
    let count = requested_bars.min(MAX_MINI_WAVE_BARS);
    if count == 0 {
        return MemoizedWaveBars {
            heights: Rc::from(Vec::<f32>::new()),
            bars: Rc::from(Vec::<ResampledWaveBar>::new()),
        };
    }
    let timeline_ms = effective_mini_timeline_ms(waveform, playback_dur_ms);
    let key = match waveform {
        Some(w) => WaveformBarCacheKey {
            profile: WaveformResampleProfile::MiniStrip,
            has_waveform: true,
            generation: w.generation,
            covered_ms: w.map.covered_ms,
            duration_ms: w.map.duration_ms,
            timeline_ms,
            bins_len: w.map.peaks.len(),
            bar_count: count,
        },
        None => WaveformBarCacheKey {
            profile: WaveformResampleProfile::MiniStrip,
            has_waveform: false,
            generation: 0,
            covered_ms: 0,
            duration_ms: 0,
            timeline_ms,
            bins_len: 0,
            bar_count: count,
        },
    };
    if let Some(hit) = WAVEFORM_BAR_MEMO.with(|memo| memo.borrow_mut().get(key)) {
        return hit;
    }

    let ghost = ResampledWaveBar {
        amp: MINI_GHOST_FALLBACK_LEVEL,
        low: 0.0,
        mid: 0.0,
        high: 0.0,
        measured: false,
        is_climax: false,
    };
    let mut heights = vec![MINI_GHOST_FALLBACK_LEVEL; count];
    let mut bars = vec![ghost; count];

    if let Some(wf) = waveform {
        let n = wf.map.peaks.len();
        if n > 0 && wf.map.covered_ms > 0 && timeline_ms > 0 {
            let covered_ms = wf.map.covered_ms;
            let complete_span_ms = wf.map.duration_ms.max(covered_ms).max(1);
            for i in 0..count {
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
                    let start =
                        (((t0_ms.min(cov) as u128 * n as u128) / cov as u128) as usize).min(n - 1);
                    let end = (((t1_ms.min(cov) as u128 * n as u128).div_ceil(cov as u128))
                        as usize)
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

                let amp = sanitize_unit(peak);
                heights[i] = amp;
                bars[i] = ResampledWaveBar {
                    amp,
                    low: sanitize_unit(low),
                    mid: sanitize_unit(mid),
                    high: sanitize_unit(high),
                    measured: true,
                    is_climax,
                };
            }
        }
    }

    let result = MemoizedWaveBars {
        heights: Rc::from(heights),
        bars: Rc::from(bars),
    };
    WAVEFORM_BAR_MEMO.with(|memo| memo.borrow_mut().insert(key, result.clone()));
    result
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
        WaveformSectionKind::Outro => {
            mix_accent(palette.muted_text, palette.secondary_accent, 0.25)
        }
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
                (0.22
                    + (0.28 + energy * 0.45)
                        * ((phase * PHASE_FREQS[i] + PHASE_OFFSETS[i]).sin() * 0.5 + 0.5)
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
    let w = if width.is_finite() {
        width.max(0.0)
    } else {
        0.0
    };
    let h = if height.is_finite() {
        height.max(0.0)
    } else {
        0.0
    };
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
    let w = if width.is_finite() {
        width.max(0.0)
    } else {
        0.0
    };
    let h = if height.is_finite() {
        height.max(0.0)
    } else {
        0.0
    };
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

    fn sample_memo_waveform(track_id: &str, covered_ms: u64, duration_ms: u64) -> IndexedWaveform {
        use rytm_core::{TrackWaveformMap, WaveformSection, WaveformUpdate};
        let bins = 120usize;
        let peaks: Vec<u8> = (0..bins).map(|i| ((i * 13 + 50) % 256) as u8).collect();
        let low: Vec<u8> = (0..bins).map(|i| ((i * 7 + 40) % 256) as u8).collect();
        let mid: Vec<u8> = (0..bins).map(|i| ((i * 11 + 60) % 256) as u8).collect();
        let high: Vec<u8> = (0..bins).map(|i| ((i * 5 + 30) % 256) as u8).collect();
        IndexedWaveform::from_update(WaveformUpdate {
            track_id: track_id.to_string(),
            playback_epoch: Some("epoch-memo".to_string()),
            map: TrackWaveformMap {
                duration_ms,
                covered_ms,
                bin_width_ms: 1_000,
                is_complete: covered_ms >= duration_ms,
                peaks,
                low,
                mid,
                high,
                vocal: vec![64; bins],
                sections: vec![WaveformSection {
                    start_ms: 20_000,
                    end_ms: 60_000,
                    kind: WaveformSectionKind::Chorus,
                    intensity: 220,
                }],
                ..Default::default()
            },
        })
    }

    #[test]
    fn bar_resampling_memo_reuses_rc_on_hit_and_recomputes_on_covered_ms_or_bar_count_change() {
        let wf = sample_memo_waveform("track-memo-1", 60_000, 120_000);
        let dock_a = memoized_dock_bars(Some(&wf), 120_000, 100);
        let dock_b = memoized_dock_bars(Some(&wf), 120_000, 100);
        assert!(Rc::ptr_eq(&dock_a.heights, &dock_b.heights));
        assert!(Rc::ptr_eq(&dock_a.bars, &dock_b.bars));

        let mini_a = memoized_mini_bars(Some(&wf), 120_000, 48);
        let mini_b = memoized_mini_bars(Some(&wf), 120_000, 48);
        assert!(Rc::ptr_eq(&mini_a.heights, &mini_b.heights));
        assert!(Rc::ptr_eq(&mini_a.bars, &mini_b.bars));
        // Coexisting Dock + Mini entries in the 4-slot LRU do not evict each other.
        assert!(Rc::ptr_eq(
            &dock_a.heights,
            &memoized_dock_bars(Some(&wf), 120_000, 100).heights
        ));

        // Changed bar_count recomputes.
        let dock_resized = memoized_dock_bars(Some(&wf), 120_000, 80);
        assert!(!Rc::ptr_eq(&dock_a.heights, &dock_resized.heights));
        assert_eq!(dock_resized.heights.len(), 80);

        // Changed covered_ms recomputes and populates newly covered bars.
        let wf_more = sample_memo_waveform("track-memo-1", 120_000, 120_000);
        let dock_more = memoized_dock_bars(Some(&wf_more), 120_000, 100);
        assert!(!Rc::ptr_eq(&dock_a.heights, &dock_more.heights));
        assert!(!dock_a.bars[75].measured);
        assert!(dock_more.bars[75].measured);

        // 4-slot LRU promotes hits and evicts only the oldest entry on 5th insert.
        let s1 = memoized_dock_bars(Some(&wf_more), 120_000, 61);
        let s2 = memoized_dock_bars(Some(&wf_more), 120_000, 62);
        let s3 = memoized_dock_bars(Some(&wf_more), 120_000, 63);
        let s4 = memoized_dock_bars(Some(&wf_more), 120_000, 64);
        // Touch s1 so s2 becomes LRU.
        assert!(Rc::ptr_eq(
            &s1.heights,
            &memoized_dock_bars(Some(&wf_more), 120_000, 61).heights
        ));
        let _s5 = memoized_dock_bars(Some(&wf_more), 120_000, 65);
        assert!(Rc::ptr_eq(
            &s1.heights,
            &memoized_dock_bars(Some(&wf_more), 120_000, 61).heights
        ));
        assert!(Rc::ptr_eq(
            &s3.heights,
            &memoized_dock_bars(Some(&wf_more), 120_000, 63).heights
        ));
        assert!(Rc::ptr_eq(
            &s4.heights,
            &memoized_dock_bars(Some(&wf_more), 120_000, 64).heights
        ));
        assert!(!Rc::ptr_eq(
            &s2.heights,
            &memoized_dock_bars(Some(&wf_more), 120_000, 62).heights
        ));
    }

    #[test]
    fn bar_resampling_memo_invalidates_on_same_revision_mid_or_high_change() {
        let wf_a = sample_memo_waveform("track-memo-gen", 120_000, 120_000);
        let mut updated_map = wf_a.map.clone();
        updated_map.mid[10] = updated_map.mid[10].saturating_add(120);
        updated_map.high[10] = updated_map.high[10].saturating_add(150);
        let wf_b = IndexedWaveform::from_update(rytm_core::WaveformUpdate {
            track_id: wf_a.track_id.clone(),
            playback_epoch: wf_a.playback_epoch.clone(),
            map: updated_map,
        });
        assert_eq!(wf_a.map.revision, wf_b.map.revision);
        assert_eq!(wf_a.map.peaks, wf_b.map.peaks);
        assert_eq!(wf_a.map.low, wf_b.map.low);
        assert_ne!(wf_a.generation, wf_b.generation);

        let dock_a1 = memoized_dock_bars(Some(&wf_a), 120_000, 60);
        let dock_a2 = memoized_dock_bars(Some(&wf_a), 120_000, 60);
        assert!(Rc::ptr_eq(&dock_a1.bars, &dock_a2.bars));

        let dock_b = memoized_dock_bars(Some(&wf_b), 120_000, 60);
        assert!(!Rc::ptr_eq(&dock_a1.bars, &dock_b.bars));
        assert!(dock_b.bars[5].mid > dock_a1.bars[5].mid);
        assert!(dock_b.bars[5].high > dock_a1.bars[5].high);

        let mini_a = memoized_mini_bars(Some(&wf_a), 120_000, 48);
        let mini_b = memoized_mini_bars(Some(&wf_b), 120_000, 48);
        assert!(!Rc::ptr_eq(&mini_a.bars, &mini_b.bars));
        assert!(mini_b.bars[4].mid > mini_a.bars[4].mid);
        assert!(mini_b.bars[4].high > mini_a.bars[4].high);
    }
}
