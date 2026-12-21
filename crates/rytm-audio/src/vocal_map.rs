//! Fast center-vocal (`350-2800 Hz`) envelope analysis and per-line lyric curve mapping.
//!
//! Decodes a cached or local audio file sequentially using ~60 KiB of working
//! memory (`DecodedSource::open_file`), separates center-panned vocal energy
//! (`mid - side` weighted by `mid / side`) from wide stereo accompaniment, and
//! fits a 17-point (`0/16 ..= 16/16`) progress curve for each synced lyric line.

use std::{
    f32::consts::TAU,
    path::Path,
};

use rytm_core::{LyricLine, LyricsBundle};

use crate::{AudioError, DecodedSource};

/// Number of uniformly spaced vocal-progress samples (`0/16 ..= 16/16`) per line.
pub const VOCAL_CURVE_POINTS: usize = 17;
/// Frame hop in milliseconds (`20 ms` = 50 Hz envelope).
pub const VOCAL_HOP_MS: u32 = 20;

/// Matches Opus native 48 kHz so cached YouTube `.webm` audio decodes with zero resampling.
pub(crate) const ANALYSIS_SAMPLE_RATE: u32 = 48_000;
/// Cap analysis at 15 minutes (`45,000` frames) for bounded memory and runtime.
pub(crate) const MAX_ANALYSIS_FRAMES: usize = (15 * 60 * 1000) / VOCAL_HOP_MS as usize;
const BUTTERWORTH_Q: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// Downsampled center-vocal amplitude envelope (`hop_ms` per sample).
#[derive(Debug, Clone)]
pub struct VocalEnvelope {
    pub hop_ms: u32,
    pub samples: Vec<f32>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl Biquad {
    pub(crate) fn highpass(fc_hz: f32, sample_rate: u32) -> Self {
        let sr = (sample_rate.max(8_000)) as f32;
        let fc = fc_hz.clamp(10.0, sr * 0.45);
        let w0 = TAU * fc / sr;
        let (sin_w, cos_w) = w0.sin_cos();
        let alpha = sin_w / (2.0 * BUTTERWORTH_Q);
        let a0 = 1.0 + alpha;
        let b0 = (1.0 + cos_w) * 0.5 / a0;
        let b1 = -(1.0 + cos_w) / a0;
        let b2 = (1.0 + cos_w) * 0.5 / a0;
        let a1 = (-2.0 * cos_w) / a0;
        let a2 = (1.0 - alpha) / a0;
        Self {
            b0,
            b1,
            b2,
            a1,
            a2,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    pub(crate) fn lowpass(fc_hz: f32, sample_rate: u32) -> Self {
        let sr = (sample_rate.max(8_000)) as f32;
        let fc = fc_hz.clamp(10.0, sr * 0.45);
        let w0 = TAU * fc / sr;
        let (sin_w, cos_w) = w0.sin_cos();
        let alpha = sin_w / (2.0 * BUTTERWORTH_Q);
        let a0 = 1.0 + alpha;
        let b0 = (1.0 - cos_w) * 0.5 / a0;
        let b1 = (1.0 - cos_w) / a0;
        let b2 = (1.0 - cos_w) * 0.5 / a0;
        let a1 = (-2.0 * cos_w) / a0;
        let a2 = (1.0 - alpha) / a0;
        Self {
            b0,
            b1,
            b2,
            a1,
            a2,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    #[inline]
    pub(crate) fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2
            - self.a1 * self.y1
            - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = if y.is_finite() { y } else { 0.0 };
        self.y1
    }
}

#[inline]
pub(crate) fn score_center_vocal(mid_rms: f32, side_rms: f32, is_mono: bool) -> f32 {
    if is_mono {
        mid_rms
    } else {
        let raw = (mid_rms - side_rms).max(0.0);
        let ratio = mid_rms / (side_rms + 1e-4);
        let center_boost = ((ratio - 1.15) / 1.0).clamp(0.15, 1.0);
        raw * center_boost
    }
}

pub(crate) struct VocalStreamFilter {
    mid_hp: Biquad,
    mid_lp: Biquad,
    side_hp: Biquad,
    side_lp: Biquad,
    hop_samples: usize,
    mid_sq: f32,
    side_sq: f32,
    in_hop: usize,
    mid_rms: Vec<f32>,
    side_rms: Vec<f32>,
}

impl VocalStreamFilter {
    pub(crate) fn new(sample_rate: u32) -> Self {
        Self::with_hint(sample_rate, 0)
    }

    pub(crate) fn with_hint(sample_rate: u32, duration_hint_ms: u64) -> Self {
        let hop_samples = ((sample_rate as usize * VOCAL_HOP_MS as usize) / 1000).max(1);
        let cap = if duration_hint_ms > 0 {
            ((duration_hint_ms / u64::from(VOCAL_HOP_MS)) as usize + 2).min(MAX_ANALYSIS_FRAMES)
        } else {
            1024
        };
        Self {
            mid_hp: Biquad::highpass(350.0, sample_rate),
            mid_lp: Biquad::lowpass(2_800.0, sample_rate),
            side_hp: Biquad::highpass(350.0, sample_rate),
            side_lp: Biquad::lowpass(2_800.0, sample_rate),
            hop_samples,
            mid_sq: 0.0,
            side_sq: 0.0,
            in_hop: 0,
            mid_rms: Vec::with_capacity(cap),
            side_rms: Vec::with_capacity(cap),
        }
    }

    pub(crate) fn frame_count(&self) -> usize {
        self.mid_rms.len()
    }

    #[inline]
    pub(crate) fn push_sample_pair(&mut self, raw_l: f32, raw_r: f32) {
        if self.mid_rms.len() >= MAX_ANALYSIS_FRAMES {
            return;
        }
        let l = if raw_l.is_finite() { raw_l } else { 0.0 };
        let r = if raw_r.is_finite() { raw_r } else { 0.0 };
        let mid = (l + r) * 0.5;
        let side = (l - r) * 0.5;
        let mb_hp = self.mid_hp.process(mid);
        let mb = self.mid_lp.process(mb_hp);
        let sb_hp = self.side_hp.process(side);
        let sb = self.side_lp.process(sb_hp);
        self.mid_sq += mb * mb;
        self.side_sq += sb * sb;
        self.in_hop += 1;
        if self.in_hop >= self.hop_samples {
            let inv = 1.0 / self.in_hop as f32;
            if self.mid_rms.len() == self.mid_rms.capacity() {
                self.mid_rms.reserve_exact(2048);
                self.side_rms.reserve_exact(2048);
            }
            self.mid_rms.push((self.mid_sq * inv).sqrt());
            self.side_rms.push((self.side_sq * inv).sqrt());
            self.mid_sq = 0.0;
            self.side_sq = 0.0;
            self.in_hop = 0;
        }
    }

    pub(crate) fn push_stereo(&mut self, interleaved: &[f32]) {
        for &[l, r] in interleaved.as_chunks::<2>().0 {
            if self.mid_rms.len() >= MAX_ANALYSIS_FRAMES {
                break;
            }
            self.push_sample_pair(l, r);
        }
    }

    pub(crate) fn finish(mut self) -> VocalEnvelope {
        if self.mid_rms.len() < MAX_ANALYSIS_FRAMES && self.in_hop >= self.hop_samples / 4 {
            let inv = 1.0 / self.in_hop as f32;
            self.mid_rms.push((self.mid_sq * inv).sqrt());
            self.side_rms.push((self.side_sq * inv).sqrt());
        }
        let n = self.mid_rms.len();
        if n == 0 {
            return VocalEnvelope {
                hop_ms: VOCAL_HOP_MS,
                samples: Vec::new(),
            };
        }
        let inv_n = 1.0 / n as f32;
        let mean_mid: f32 = self.mid_rms.iter().copied().sum::<f32>() * inv_n;
        let mean_side: f32 = self.side_rms.iter().copied().sum::<f32>() * inv_n;
        let is_mono = mean_mid > 1e-6 && mean_side < 0.08 * mean_mid;

        let mut env = Vec::with_capacity(n);
        for (&m, &s) in self.mid_rms.iter().zip(self.side_rms.iter()) {
            env.push(score_center_vocal(m, s, is_mono));
        }

        // Smooth with a 5-frame (100 ms) centered moving average.
        let mut smoothed = Vec::with_capacity(n);
        for i in 0..n {
            let lo = i.saturating_sub(2);
            let hi = (i + 3).min(n);
            let sum: f32 = env[lo..hi].iter().copied().sum();
            smoothed.push(sum / (hi - lo) as f32);
        }

        VocalEnvelope {
            hop_ms: VOCAL_HOP_MS,
            samples: smoothed,
        }
    }
}

/// Extract a 50 Hz center-vocal envelope from interleaved stereo PCM samples.
pub fn extract_vocal_envelope_from_stereo(interleaved: &[f32], sample_rate: u32) -> VocalEnvelope {
    let mut filter = VocalStreamFilter::new(sample_rate);
    filter.push_stereo(interleaved);
    filter.finish()
}

/// Sequentially decode a local/cached audio file and extract its center-vocal envelope
/// without retaining the full PCM waveform in memory.
pub fn analyze_vocal_envelope_from_path(path: &Path) -> Result<VocalEnvelope, AudioError> {
    let mut decoded = DecodedSource::open_file(path, ANALYSIS_SAMPLE_RATE)?;
    let mut filter = VocalStreamFilter::new(ANALYSIS_SAMPLE_RATE);
    // ~8 hops (160 ms) of stereo samples per read = ~61 KiB working buffer.
    let mut buf = vec![0.0_f32; 960 * 2 * 8];
    loop {
        if filter.frame_count() >= MAX_ANALYSIS_FRAMES {
            break;
        }
        let read = decoded.read(&mut buf);
        if read == 0 {
            if let Some(err) = decoded.take_error()
                && filter.frame_count() == 0
            {
                return Err(err);
            }
            break;
        }
        filter.push_stereo(&buf[..read]);
    }
    Ok(filter.finish())
}

fn clean_vocal_activity_mask(active: &mut [bool]) {
    let len = active.len();
    if len == 0 {
        return;
    }

    // Bridge short dips <= 8 frames (160 ms) between voiced syllables so unvoiced
    // consonants stay part of the same sung phrase.
    let mut prev_on: Option<usize> = None;
    let mut idx = 0;
    while idx < len {
        if active[idx] {
            if let Some(prev) = prev_on
                && idx > prev + 1
                && idx - prev - 1 <= 8
            {
                active[(prev + 1)..idx].fill(true);
            }
            prev_on = Some(idx);
        }
        idx += 1;
    }

    // Strip isolated transient spikes < 4 frames (80 ms) whenever at least one
    // genuine phrase run exists, preventing stray accompaniment hits during
    // an instrumental tail from stretching the line curve.
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut start: Option<usize> = None;
    for (i, &on) in active.iter().enumerate() {
        match (start, on) {
            (None, true) => start = Some(i),
            (Some(s), false) => {
                runs.push((s, i));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        runs.push((s, len));
    }
    if runs.iter().any(|&(s, e)| e - s >= 4) {
        for (s, e) in runs {
            if e - s < 4 {
                active[s..e].fill(false);
            }
        }
    }
}

fn fit_line_vocal_curve(
    line: &LyricLine,
    next_start: Option<u64>,
    envelope: &VocalEnvelope,
    p20: f32,
) -> Option<Vec<u32>> {
    let hop = u64::from(envelope.hop_ms);
    let t1 = line.time_ms;
    let char_count = line.text.chars().filter(|c| !c.is_whitespace()).count().max(1) as u64;
    let fallback_end = t1.saturating_add(char_count.saturating_mul(280).clamp(2_400, 7_200));
    let t2 = next_start
        .or(line.end_ms)
        .unwrap_or(fallback_end)
        .min(t1.saturating_add(15_000));
    if t2 <= t1 {
        return None;
    }

    let f1 = (t1 / hop) as usize;
    let f2 = ((t2 / hop) as usize).min(envelope.samples.len());
    if f2 <= f1 + 4 {
        return None;
    }

    let seg = &envelope.samples[f1..f2];
    let line_peak = seg.iter().copied().fold(0.0_f32, f32::max);
    if line_peak < p20 * 1.3 {
        return None;
    }

    let thr = (p20 * 1.45).max(line_peak * 0.24);
    let mut active: Vec<bool> = seg.iter().map(|&v| v >= thr).collect();
    clean_vocal_activity_mask(&mut active);

    let first_act = active.iter().position(|&on| on)?;
    let last_act = active.iter().rposition(|&on| on)?;

    let start_idx = first_act.min((seg.len() * 60) / 100);
    let min_frames = ((char_count * 120).clamp(400, 1_800) / hop) as usize;
    let end_idx = (last_act + 5)
        .min(seg.len())
        .max((start_idx + min_frames).min(seg.len()));
    if end_idx <= start_idx {
        return None;
    }

    let span_frames = end_idx - start_idx;
    let mut cum = Vec::with_capacity(span_frames + 1);
    cum.push(0.0_f32);
    let mut acc = 0.0_f32;
    for j in start_idx..end_idx {
        let w = if active[j] {
            (seg[j] - thr * 0.4).max(line_peak * 0.08)
        } else {
            line_peak * 0.04
        };
        acc += w;
        cum.push(acc);
    }
    let total_mass = acc;
    if total_mass <= 0.0 {
        return None;
    }

    let max_offset_ms = (t2 - t1).min(60_000) as u32;
    let mut curve = Vec::with_capacity(VOCAL_CURVE_POINTS);
    let mut prev_ms = 0u32;
    let mut search_idx = 0usize;
    for k in 0..VOCAL_CURVE_POINTS {
        let pos = if k == 0 {
            start_idx as f32
        } else if k + 1 == VOCAL_CURVE_POINTS {
            end_idx as f32
        } else {
            let target = total_mass * (k as f32 / (VOCAL_CURVE_POINTS - 1) as f32);
            while search_idx + 1 < cum.len() && cum[search_idx + 1] < target {
                search_idx += 1;
            }
            if search_idx + 1 >= cum.len() {
                end_idx as f32
            } else {
                let c0 = cum[search_idx];
                let c1 = cum[search_idx + 1];
                let frac = ((target - c0) / (c1 - c0).max(1e-6)).clamp(0.0, 1.0);
                start_idx as f32 + search_idx as f32 + frac
            }
        };
        let raw_ms = (pos * envelope.hop_ms as f32).round().max(0.0) as u32;
        let ms = raw_ms.clamp(prev_ms, max_offset_ms);
        prev_ms = ms;
        curve.push(ms);
    }

    Some(curve)
}

/// Apply an extracted [`VocalEnvelope`] to all eligible synced lines in `bundle`.
/// Returns `true` if at least one line received a vocal curve.
pub fn apply_vocal_map_to_lyrics(bundle: &mut LyricsBundle, envelope: &VocalEnvelope) -> bool {
    if !bundle.synced || bundle.lines.is_empty() || envelope.samples.is_empty() || envelope.hop_ms == 0 {
        return false;
    }

    let mut sorted = envelope.samples.clone();
    sorted.sort_by(f32::total_cmp);
    let n = sorted.len();
    let p20 = sorted[(n * 20) / 100];
    let p80 = sorted[(n * 80) / 100];
    if p80 <= 1e-4 {
        return false;
    }

    let starts: Vec<u64> = bundle.lines.iter().map(|line| line.time_ms).collect();
    let mut applied = false;
    for (i, line) in bundle.lines.iter_mut().enumerate() {
        if !line.words.is_empty() || line.text.trim().is_empty() {
            continue;
        }
        let next_start = starts.get(i + 1).copied();
        if let Some(curve) = fit_line_vocal_curve(line, next_start, envelope, p20) {
            line.vocal_curve_ms = curve;
            applied = true;
        }
    }
    applied
}

/// Analyze a local/cached audio file and populate `vocal_curve_ms` across synced lines.
pub fn analyze_file_and_apply(path: &Path, bundle: &mut LyricsBundle) -> Result<bool, AudioError> {
    let envelope = analyze_vocal_envelope_from_path(path)?;
    Ok(apply_vocal_map_to_lyrics(bundle, &envelope))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synth_accompaniment_sample(t: f32) -> (f32, f32) {
        // Wide out-of-phase stereo 900 Hz pad + centered 80 Hz sub-bass.
        let pad = 0.12 * (TAU * 900.0 * t).sin();
        let bass = 0.14 * (TAU * 80.0 * t).sin();
        (bass + pad, bass - pad)
    }

    fn synth_center_vocal_sample(t: f32) -> f32 {
        0.24 * (TAU * 600.0 * t).sin() + 0.14 * (TAU * 1_200.0 * t).sin()
    }

    #[test]
    fn center_vocal_signal_trims_trailing_stereo_accompaniment() {
        let sr = 48_000u32;
        let total_samples = sr as usize * 6;
        let mut pcm = Vec::with_capacity(total_samples * 2);
        for i in 0..total_samples {
            let t = i as f32 / sr as f32;
            let (mut l, mut r) = synth_accompaniment_sample(t);
            if (0.2..2.6).contains(&t) {
                let v = synth_center_vocal_sample(t);
                l += v;
                r += v;
            }
            pcm.push(l);
            pcm.push(r);
        }

        let env = extract_vocal_envelope_from_stereo(&pcm, sr);
        let mut bundle = LyricsBundle {
            track_id: "test-tail".to_owned(),
            synced: true,
            instrumental: false,
            source: "lrclib:get".to_owned(),
            lines: vec![LyricLine {
                time_ms: 0,
                end_ms: Some(6_000),
                text: "きみに渡せたらいい".to_owned(),
                translation: None,
                words: Vec::new(),
                vocal_curve_ms: Vec::new(),
            }],
            plain: None,
        };

        assert!(apply_vocal_map_to_lyrics(&mut bundle, &env));
        let curve = &bundle.lines[0].vocal_curve_ms;
        assert_eq!(curve.len(), VOCAL_CURVE_POINTS);
        assert!(curve[0] <= 450, "expected onset <= 450ms, got {}", curve[0]);
        assert!(
            curve[16] < 3_300,
            "expected trailing accompaniment cut < 3300ms, got {}",
            curve[16]
        );
        assert!(curve.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn mid_line_breath_pause_slows_curve_progression() {
        let sr = 48_000u32;
        let total_samples = sr as usize * 4;
        let mut pcm = Vec::with_capacity(total_samples * 2);
        for i in 0..total_samples {
            let t = i as f32 / sr as f32;
            let (mut l, mut r) = synth_accompaniment_sample(t);
            if (0.0..1.5).contains(&t) || (2.5..4.0).contains(&t) {
                let v = synth_center_vocal_sample(t);
                l += v;
                r += v;
            }
            pcm.push(l);
            pcm.push(r);
        }

        let env = extract_vocal_envelope_from_stereo(&pcm, sr);
        let mut bundle = LyricsBundle {
            track_id: "test-pause".to_owned(),
            synced: true,
            instrumental: false,
            source: "lrclib:get".to_owned(),
            lines: vec![LyricLine {
                time_ms: 0,
                end_ms: Some(4_000),
                text: "僕もそんなふうに 軽やかでいられたら".to_owned(),
                translation: None,
                words: Vec::new(),
                vocal_curve_ms: Vec::new(),
            }],
            plain: None,
        };

        assert!(apply_vocal_map_to_lyrics(&mut bundle, &env));
        let curve = &bundle.lines[0].vocal_curve_ms;
        assert_eq!(curve.len(), VOCAL_CURVE_POINTS);
        assert!(
            (1_300..=2_700).contains(&curve[8]),
            "expected midpoint near 1.5s..2.5s pause, got {}ms ({curve:?})",
            curve[8]
        );
        assert!(curve.windows(2).all(|w| w[0] <= w[1]));
    }
}
