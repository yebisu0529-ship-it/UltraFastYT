//! Unified single-pass DSP waveform, 3-band spectral energy, BPM/beat grid,
//! section/drop segmentation, and lock-free live streaming capture.

mod lyric_hooks;
mod refrain;

pub use lyric_hooks::LyricHooks;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use rytm_core::{
    MAX_WAVEFORM_BEATS, MAX_WAVEFORM_BINS, MAX_WAVEFORM_SECTIONS, TrackWaveformMap,
    WAVEFORM_VERSION, WaveformSection, WaveformSectionKind,
};

use crate::vocal_map::{
    ANALYSIS_SAMPLE_RATE, Biquad, MAX_ANALYSIS_FRAMES, VOCAL_HOP_MS, VocalEnvelope,
    VocalStreamFilter, score_center_vocal,
};
use crate::{AudioError, DecodedSource};

const HOP_MS: u64 = VOCAL_HOP_MS as u64;
const DEFAULT_LIVE_BIN_MS: u64 = 250;
const SECTION_HOP_FRAMES: usize = 10; // 10 * 20 ms = 200 ms (5 Hz)
const SECTION_HOP_MS: u64 = HOP_MS * SECTION_HOP_FRAMES as u64;
const LIVE_ONSET_FRAMES: usize = 1_500; // 30 s rolling window at 50 Hz
const MIN_BPM: f32 = 60.0;
const MAX_BPM: f32 = 190.0;

/// Combined result of a single sequential decode pass over an audio track.
#[derive(Debug, Clone)]
pub struct TrackAnalysis {
    pub waveform: TrackWaveformMap,
    pub vocal_envelope: VocalEnvelope,
}

#[derive(Debug, Clone, Copy)]
struct ThreeBandFilter {
    low_lp1: Biquad,
    low_lp2: Biquad,
    mid_hp1: Biquad,
    mid_hp2: Biquad,
    mid_lp1: Biquad,
    mid_lp2: Biquad,
    high_hp1: Biquad,
    high_hp2: Biquad,
}

impl ThreeBandFilter {
    fn new(sample_rate: u32) -> Self {
        Self {
            low_lp1: Biquad::lowpass(250.0, sample_rate),
            low_lp2: Biquad::lowpass(250.0, sample_rate),
            mid_hp1: Biquad::highpass(250.0, sample_rate),
            mid_hp2: Biquad::highpass(250.0, sample_rate),
            mid_lp1: Biquad::lowpass(2_800.0, sample_rate),
            mid_lp2: Biquad::lowpass(2_800.0, sample_rate),
            high_hp1: Biquad::highpass(2_800.0, sample_rate),
            high_hp2: Biquad::highpass(2_800.0, sample_rate),
        }
    }

    #[inline]
    fn process_mono(&mut self, mono: f32) -> (f32, f32, f32) {
        let low = self.low_lp2.process(self.low_lp1.process(mono));
        let mid_hp = self.mid_hp2.process(self.mid_hp1.process(mono));
        let mid = self.mid_lp2.process(self.mid_lp1.process(mid_hp));
        let high = self.high_hp2.process(self.high_hp1.process(mono));
        (low, mid, high)
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct AccumBin {
    stereo_sq: f64,
    low_sq: f64,
    mid_sq: f64,
    high_sq: f64,
    vmid_sq: f64,
    vside_sq: f64,
    frames: u64,
}

impl AccumBin {
    #[inline]
    fn merge_from(&mut self, other: &Self) {
        self.stereo_sq += other.stereo_sq;
        self.low_sq += other.low_sq;
        self.mid_sq += other.mid_sq;
        self.high_sq += other.high_sq;
        self.vmid_sq += other.vmid_sq;
        self.vside_sq += other.vside_sq;
        self.frames += other.frames;
    }

    #[inline]
    fn rms(sum_sq: f64, frames: u64) -> f32 {
        if frames == 0 {
            0.0
        } else {
            (sum_sq / frames as f64).sqrt() as f32
        }
    }
}

fn initial_bin_width_ms(duration_hint_ms: u64, unknown_default_ms: u64) -> u64 {
    if duration_hint_ms > 0 {
        duration_hint_ms
            .div_ceil(MAX_WAVEFORM_BINS as u64)
            .max(HOP_MS)
    } else {
        unknown_default_ms.max(HOP_MS)
    }
}

struct NormalizedBins {
    peaks: Vec<u8>,
    low: Vec<u8>,
    mid: Vec<u8>,
    high: Vec<u8>,
    vocal: Vec<u8>,
}

#[inline]
fn compute_next_bin_frame(bin_idx: usize, bin_width_ms: u64, sample_rate: u32) -> u64 {
    if sample_rate == 0 || bin_width_ms == 0 {
        return u64::MAX;
    }
    let num = (bin_idx as u128 + 1)
        .saturating_mul(u128::from(bin_width_ms))
        .saturating_mul(u128::from(sample_rate));
    u64::try_from(num.div_ceil(1_000)).unwrap_or(u64::MAX)
}

struct BinBuffer {
    bins: Vec<AccumBin>,
    bin_count: usize,
    bin_width_ms: u64,
    total_frames: u64,
    sample_rate: u32,
    cur_bin_idx: usize,
    next_bin_frame: u64,
}

impl BinBuffer {
    fn new(sample_rate: u32, bin_width_ms: u64) -> Self {
        let mut out = Self {
            bins: vec![AccumBin::default(); MAX_WAVEFORM_BINS],
            bin_count: 0,
            bin_width_ms: bin_width_ms.max(HOP_MS),
            total_frames: 0,
            sample_rate: sample_rate.max(8_000),
            cur_bin_idx: 0,
            next_bin_frame: 0,
        };
        out.sync_cursor();
        out
    }

    fn reset(&mut self, sample_rate: u32, bin_width_ms: u64) {
        self.bins.fill(AccumBin::default());
        self.bin_count = 0;
        self.bin_width_ms = bin_width_ms.max(HOP_MS);
        self.total_frames = 0;
        self.sample_rate = sample_rate.max(8_000);
        self.sync_cursor();
    }

    #[inline]
    fn sync_cursor(&mut self) {
        let sr = u128::from(self.sample_rate.max(1));
        let t_ms = (u128::from(self.total_frames) * 1_000 / sr) as u64;
        let idx = (t_ms / self.bin_width_ms.max(1)) as usize;
        if idx < MAX_WAVEFORM_BINS {
            self.cur_bin_idx = idx;
            self.next_bin_frame = compute_next_bin_frame(idx, self.bin_width_ms, self.sample_rate);
        } else {
            self.cur_bin_idx = MAX_WAVEFORM_BINS - 1;
            self.next_bin_frame = self.total_frames;
        }
    }

    fn covered_ms(&self) -> u64 {
        (self.total_frames * 1_000) / u64::from(self.sample_rate)
    }

    fn halve_bins(&mut self) {
        self.bin_width_ms = self.bin_width_ms.saturating_mul(2);
        let new_count = self.bin_count.div_ceil(2);
        for pair in 0..new_count {
            let mut merged = self.bins[pair * 2];
            if pair * 2 + 1 < self.bin_count {
                merged.merge_from(&self.bins[pair * 2 + 1]);
            }
            self.bins[pair] = merged;
        }
        self.bins[new_count..].fill(AccumBin::default());
        self.bin_count = new_count;
        self.sync_cursor();
    }

    fn rebucket_to(&mut self, new_width_ms: u64) {
        let new_w = new_width_ms.max(HOP_MS);
        if new_w <= self.bin_width_ms {
            return;
        }
        let old_w = self.bin_width_ms;
        let old_count = self.bin_count;
        self.bin_width_ms = new_w;
        if old_count == 0 {
            self.sync_cursor();
            return;
        }
        let mut new_count = 0usize;
        for i in 0..old_count {
            let item = self.bins[i];
            self.bins[i] = AccumBin::default();
            let mid_ms = i as u64 * old_w + old_w / 2;
            let dst = ((mid_ms / new_w) as usize).min(MAX_WAVEFORM_BINS - 1);
            self.bins[dst].merge_from(&item);
            new_count = new_count.max(dst + 1);
        }
        self.bin_count = new_count;
        self.sync_cursor();
    }

    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn push_sample(
        &mut self,
        stereo_sq: f32,
        low: f32,
        mid: f32,
        high: f32,
        vmid: f32,
        vside: f32,
    ) {
        if self.total_frames >= self.next_bin_frame {
            let sr = u128::from(self.sample_rate.max(1));
            let t_ms = (u128::from(self.total_frames) * 1_000 / sr) as u64;
            let mut bin_idx = (t_ms / self.bin_width_ms) as usize;
            while bin_idx >= MAX_WAVEFORM_BINS {
                self.halve_bins();
                bin_idx = (t_ms / self.bin_width_ms) as usize;
            }
            self.cur_bin_idx = bin_idx;
            self.next_bin_frame =
                compute_next_bin_frame(bin_idx, self.bin_width_ms, self.sample_rate);
        }
        let bin_idx = self.cur_bin_idx;
        self.bin_count = self.bin_count.max(bin_idx + 1);
        let bin = &mut self.bins[bin_idx];
        bin.stereo_sq += f64::from(stereo_sq);
        bin.low_sq += f64::from(low * low);
        bin.mid_sq += f64::from(mid * mid);
        bin.high_sq += f64::from(high * high);
        bin.vmid_sq += f64::from(vmid * vmid);
        bin.vside_sq += f64::from(vside * vside);
        bin.frames += 1;
        self.total_frames += 1;
    }

    fn normalize(&self, override_vocal: Option<&[f32]>) -> NormalizedBins {
        let n = self.bin_count;
        if n == 0 {
            return NormalizedBins {
                peaks: Vec::new(),
                low: Vec::new(),
                mid: Vec::new(),
                high: Vec::new(),
                vocal: Vec::new(),
            };
        }

        let mut levels = Vec::with_capacity(n);
        let mut low_raw = Vec::with_capacity(n);
        let mut mid_raw = Vec::with_capacity(n);
        let mut high_raw = Vec::with_capacity(n);
        let mut max_band_raw = Vec::with_capacity(n);
        let mut vmid_raw = Vec::with_capacity(n);
        let mut vside_raw = Vec::with_capacity(n);

        for bin in &self.bins[..n] {
            let l = AccumBin::rms(bin.low_sq, bin.frames);
            let m = AccumBin::rms(bin.mid_sq, bin.frames);
            let h = AccumBin::rms(bin.high_sq, bin.frames);
            levels.push(AccumBin::rms(bin.stereo_sq, bin.frames));
            low_raw.push(l);
            mid_raw.push(m);
            high_raw.push(h);
            max_band_raw.push(l.max(m).max(h));
            if override_vocal.is_none() {
                vmid_raw.push(AccumBin::rms(bin.vmid_sq, bin.frames));
                vside_raw.push(AccumBin::rms(bin.vside_sq, bin.frames));
            }
        }

        let vocal_raw: Vec<f32> = if let Some(ext) = override_vocal {
            ext.iter().copied().take(n).collect()
        } else {
            let inv_n = 1.0 / n as f32;
            let mean_mid = vmid_raw.iter().copied().sum::<f32>() * inv_n;
            let mean_side = vside_raw.iter().copied().sum::<f32>() * inv_n;
            let is_mono = mean_mid > 1e-6 && mean_side < 0.08 * mean_mid;
            vmid_raw
                .iter()
                .zip(vside_raw.iter())
                .map(|(&m, &s)| score_center_vocal(m, s, is_mono))
                .collect()
        };

        // Share one scale across low/mid/high so narrow-band signals preserve spectral dominance.
        let band_scale = p98_scale(&max_band_raw, 0.0);
        let vocal_scale = p98_scale(&vocal_raw, band_scale * 0.25);

        NormalizedBins {
            peaks: waveform_heights(&levels),
            low: quantize_u8(&low_raw, band_scale),
            mid: quantize_u8(&mid_raw, band_scale),
            high: quantize_u8(&high_raw, band_scale),
            vocal: quantize_u8(&vocal_raw, vocal_scale),
        }
    }
}

fn waveform_heights(levels: &[f32]) -> Vec<u8> {
    let scale = p98_scale(levels, 0.0);
    if scale == 0.0 {
        return vec![0; levels.len()];
    }
    let mean = levels.iter().sum::<f32>() / (levels.len() as f32 * scale);
    let contrast = ((mean - 0.56) / 0.32).clamp(0.0, 1.0);
    levels
        .iter()
        .map(|&rms| {
            let x = (rms / scale).clamp(0.0, 1.0);
            (255.0 * x * (1.0 - contrast * (1.0 - x))).round() as u8
        })
        .collect()
}

fn p98_scale(values: &[f32], floor: f32) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let max_val = values.iter().copied().fold(0.0_f32, f32::max);
    if max_val <= 1e-6 {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f32::total_cmp);
    let idx = ((sorted.len() - 1) * 98) / 100;
    sorted[idx].max(max_val * 0.5).max(floor).max(1e-6)
}

fn quantize_u8(values: &[f32], scale: f32) -> Vec<u8> {
    if scale <= 1e-6 {
        return vec![0; values.len()];
    }
    let inv = 255.0 / scale;
    values
        .iter()
        .map(|&v| (v * inv).round().clamp(0.0, 255.0) as u8)
        .collect()
}

struct OnsetTracker {
    hop_samples: usize,
    in_hop: usize,
    low_sq: f32,
    full_sq: f32,
    prev_e_bass: f32,
    prev_e_full: f32,
    sec_in_frame: usize,
    sec_full_sum: f32,
    sec_low_sum: f32,
}

impl OnsetTracker {
    fn new(sample_rate: u32) -> Self {
        let hop_samples = ((sample_rate.max(8_000) as usize * HOP_MS as usize) / 1_000).max(1);
        Self {
            hop_samples,
            in_hop: 0,
            low_sq: 0.0,
            full_sq: 0.0,
            prev_e_bass: 0.0,
            prev_e_full: 0.0,
            sec_in_frame: 0,
            sec_full_sum: 0.0,
            sec_low_sum: 0.0,
        }
    }

    fn reset(&mut self, sample_rate: u32) {
        *self = Self::new(sample_rate);
    }

    /// Accumulates one stereo sample and returns `Some((flux, low_rms, full_rms))` at each 20 ms hop.
    #[inline]
    fn push_sample(&mut self, l: f32, r: f32, low_y: f32) -> Option<(f32, f32, f32)> {
        self.low_sq += low_y * low_y;
        self.full_sq += (l * l + r * r) * 0.5;
        self.in_hop += 1;
        if self.in_hop >= self.hop_samples {
            Some(self.emit_hop())
        } else {
            None
        }
    }

    fn flush_partial(&mut self) -> Option<(f32, f32, f32)> {
        if self.in_hop >= self.hop_samples / 4 {
            Some(self.emit_hop())
        } else {
            None
        }
    }

    fn emit_hop(&mut self) -> (f32, f32, f32) {
        let inv = 1.0 / self.in_hop.max(1) as f32;
        let low_rms = (self.low_sq * inv).sqrt();
        let full_rms = (self.full_sq * inv).sqrt();
        let e_bass = (1.0 + 80.0 * low_rms).ln();
        let e_full = (1.0 + 80.0 * full_rms).ln();
        let flux = 0.65 * (e_bass - self.prev_e_bass).max(0.0)
            + 0.35 * (e_full - self.prev_e_full).max(0.0);
        self.prev_e_bass = e_bass;
        self.prev_e_full = e_full;
        self.low_sq = 0.0;
        self.full_sq = 0.0;
        self.in_hop = 0;
        (flux, low_rms, full_rms)
    }

    #[inline]
    fn push_section_hop(&mut self, full_rms: f32, low_rms: f32) -> Option<(f32, f32)> {
        self.sec_full_sum += full_rms;
        self.sec_low_sum += low_rms;
        self.sec_in_frame += 1;
        if self.sec_in_frame >= SECTION_HOP_FRAMES {
            let inv = 1.0 / self.sec_in_frame as f32;
            let res = (self.sec_full_sum * inv, self.sec_low_sum * inv);
            self.sec_full_sum = 0.0;
            self.sec_low_sum = 0.0;
            self.sec_in_frame = 0;
            Some(res)
        } else {
            None
        }
    }

    fn flush_section_partial(&mut self) -> Option<(f32, f32)> {
        if self.sec_in_frame > 0 {
            let inv = 1.0 / self.sec_in_frame as f32;
            let res = (self.sec_full_sum * inv, self.sec_low_sum * inv);
            self.sec_full_sum = 0.0;
            self.sec_low_sum = 0.0;
            self.sec_in_frame = 0;
            Some(res)
        } else {
            None
        }
    }
}

#[inline]
fn sanitize_pcm_sample(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-16.0, 16.0)
    } else {
        0.0
    }
}

/// Real-time incremental waveform accumulator designed for lock-free capture on
/// `decoder_thread` with fixed pre-allocated working memory and zero per-sample allocations.
pub struct LiveWaveformAccumulator {
    sample_rate: u32,
    duration_hint_ms: u64,
    frozen: bool,
    filters: ThreeBandFilter,
    vmid_hp: Biquad,
    vmid_lp: Biquad,
    vside_hp: Biquad,
    vside_lp: Biquad,
    bins: BinBuffer,
    onset: OnsetTracker,
    onset_ring: Vec<f32>,
    onset_write: usize,
    onset_total: usize,
}

impl LiveWaveformAccumulator {
    /// Create a live accumulator with fixed pre-allocated buffers.
    pub fn new(sample_rate: u32, duration_hint_ms: u64) -> Self {
        let sr = sample_rate.max(8_000);
        let bin_width_ms = initial_bin_width_ms(duration_hint_ms, DEFAULT_LIVE_BIN_MS);
        Self {
            sample_rate: sr,
            duration_hint_ms,
            frozen: false,
            filters: ThreeBandFilter::new(sr),
            vmid_hp: Biquad::highpass(350.0, sr),
            vmid_lp: Biquad::lowpass(2_800.0, sr),
            vside_hp: Biquad::highpass(350.0, sr),
            vside_lp: Biquad::lowpass(2_800.0, sr),
            bins: BinBuffer::new(sr, bin_width_ms),
            onset: OnsetTracker::new(sr),
            onset_ring: vec![0.0; LIVE_ONSET_FRAMES],
            onset_write: 0,
            onset_total: 0,
        }
    }

    /// Returns `true` after [`LiveWaveformAccumulator::freeze_prefix`] until [`LiveWaveformAccumulator::reset`].
    pub fn is_frozen(&self) -> bool {
        self.frozen
    }

    /// Freeze captured prefix (e.g. on nonzero seek) so subsequent pushes do not corrupt earlier bins.
    pub fn freeze_prefix(&mut self) {
        self.frozen = true;
    }

    /// Reset all captured state for a fresh track or confirmed `0 ms` restart.
    pub fn reset(&mut self, sample_rate: u32, duration_hint_ms: u64) {
        let sr = sample_rate.max(8_000);
        let bin_width_ms = initial_bin_width_ms(duration_hint_ms, DEFAULT_LIVE_BIN_MS);
        self.sample_rate = sr;
        self.duration_hint_ms = duration_hint_ms;
        self.frozen = false;
        self.filters = ThreeBandFilter::new(sr);
        self.vmid_hp = Biquad::highpass(350.0, sr);
        self.vmid_lp = Biquad::lowpass(2_800.0, sr);
        self.vside_hp = Biquad::highpass(350.0, sr);
        self.vside_lp = Biquad::lowpass(2_800.0, sr);
        self.bins.reset(sr, bin_width_ms);
        self.onset.reset(sr);
        self.onset_ring.fill(0.0);
        self.onset_write = 0;
        self.onset_total = 0;
    }

    /// Update the track duration hint if a reliable duration arrives after playback starts.
    pub fn set_duration_hint(&mut self, duration_ms: u64) {
        if duration_ms == 0 {
            return;
        }
        self.duration_hint_ms = duration_ms;
        if !self.frozen {
            let target_w = initial_bin_width_ms(duration_ms, DEFAULT_LIVE_BIN_MS);
            if target_w > self.bins.bin_width_ms {
                self.bins.rebucket_to(target_w);
            }
        }
    }

    /// Media time covered so far in milliseconds.
    pub fn covered_ms(&self) -> u64 {
        self.bins.covered_ms()
    }

    /// Feed interleaved stereo samples (`[L, R, ...]`). Non-finite samples are safely zeroed,
    /// and finite samples are clamped to `[-16.0, 16.0]` to prevent accumulator overflow.
    pub fn push_interleaved_stereo(&mut self, samples: &[f32]) {
        if self.frozen {
            return;
        }
        for &[raw_l, raw_r] in samples.as_chunks::<2>().0 {
            let l = sanitize_pcm_sample(raw_l);
            let r = sanitize_pcm_sample(raw_r);
            let mono = (l + r) * 0.5;
            let side = (l - r) * 0.5;
            let stereo_sq = (l * l + r * r) * 0.5;
            let (low, mid, high) = self.filters.process_mono(mono);
            let vmid = self.vmid_lp.process(self.vmid_hp.process(mono));
            let vside = self.vside_lp.process(self.vside_hp.process(side));
            self.bins
                .push_sample(stereo_sq, low, mid, high, vmid, vside);
            if let Some((flux, _, _)) = self.onset.push_sample(l, r, low) {
                self.onset_ring[self.onset_write] = flux;
                self.onset_write = (self.onset_write + 1) % LIVE_ONSET_FRAMES;
                self.onset_total += 1;
            }
        }
    }

    /// Produce a normalized [`TrackWaveformMap`] snapshot of observed bins so far.
    pub fn snapshot(&self, revision: u32) -> TrackWaveformMap {
        let covered = self.covered_ms();
        let duration_ms = if self.duration_hint_ms > 0 {
            self.duration_hint_ms.max(covered)
        } else {
            covered
        };
        let norm = self.bins.normalize(None);

        let mut bpm = None;
        let mut beat_offset_ms = 0u32;
        let mut beat_times_ms = Vec::new();
        if covered >= 6_000 && self.onset_total >= 300 {
            let len = self.onset_total.min(LIVE_ONSET_FRAMES);
            let mut onset_slice = Vec::with_capacity(len);
            if self.onset_total <= LIVE_ONSET_FRAMES {
                onset_slice.extend_from_slice(&self.onset_ring[..len]);
            } else {
                onset_slice.extend_from_slice(&self.onset_ring[self.onset_write..]);
                onset_slice.extend_from_slice(&self.onset_ring[..self.onset_write]);
            }
            let start_ms = self.onset_total.saturating_sub(len) as u64 * HOP_MS;
            if let Some(est) = estimate_bpm_and_beats(&onset_slice, start_ms, covered, false) {
                bpm = Some(est.bpm);
                beat_offset_ms = est.beat_offset_ms;
                beat_times_ms = est.beat_times_ms;
            }
        }

        let mut map = TrackWaveformMap {
            version: WAVEFORM_VERSION,
            revision,
            duration_ms,
            covered_ms: covered,
            bin_width_ms: self.bins.bin_width_ms,
            is_complete: false,
            peaks: norm.peaks,
            low: norm.low,
            mid: norm.mid,
            high: norm.high,
            vocal: norm.vocal,
            bpm,
            beat_offset_ms,
            beat_times_ms,
            sections: Vec::new(),
            peak_drop_ms: None,
            climax_ms: None,
            dynamic_range_db: None,
        };
        map.sanitize();
        map
    }
}

struct StreamingAnalyzer {
    filters: ThreeBandFilter,
    bins: BinBuffer,
    vocal_filter: VocalStreamFilter,
    onset: OnsetTracker,
    onset_flux: Vec<f32>,
    melody: refrain::Trace,
    section_full: Vec<f32>,
    section_low: Vec<f32>,
    hop_count: usize,
    max_frames: usize,
    has_duration_hint: bool,
}

impl StreamingAnalyzer {
    fn new(sample_rate: u32, duration_hint_ms: u64) -> Self {
        Self::new_with_max_frames(sample_rate, duration_hint_ms, MAX_ANALYSIS_FRAMES)
    }

    fn new_with_max_frames(sample_rate: u32, duration_hint_ms: u64, max_frames: usize) -> Self {
        let sr = sample_rate.max(8_000);
        let max_frames = max_frames.max(1);
        let bin_width_ms = initial_bin_width_ms(duration_hint_ms, HOP_MS);
        let onset_cap = if duration_hint_ms > 0 {
            ((duration_hint_ms / HOP_MS) as usize + 2).min(max_frames)
        } else {
            1_024
        };
        let sec_cap = if duration_hint_ms > 0 {
            ((duration_hint_ms / SECTION_HOP_MS) as usize + 2)
                .min(max_frames / SECTION_HOP_FRAMES + 2)
        } else {
            128
        };
        Self {
            filters: ThreeBandFilter::new(sr),
            bins: BinBuffer::new(sr, bin_width_ms),
            vocal_filter: VocalStreamFilter::with_hint(sr, duration_hint_ms),
            onset: OnsetTracker::new(sr),
            onset_flux: Vec::with_capacity(onset_cap),
            melody: refrain::Trace::new(sr, sec_cap),
            section_full: Vec::with_capacity(sec_cap),
            section_low: Vec::with_capacity(sec_cap),
            hop_count: 0,
            max_frames,
            has_duration_hint: duration_hint_ms > 0,
        }
    }

    fn at_frame_cap(&self) -> bool {
        self.hop_count >= self.max_frames
    }

    fn push_hop(&mut self, flux: f32, low_rms: f32, full_rms: f32) {
        if !self.has_duration_hint && self.onset_flux.len() == self.onset_flux.capacity() {
            self.onset_flux.reserve_exact(2_048);
        }
        self.onset_flux.push(flux);
        self.hop_count += 1;
        if let Some((sec_full, sec_low)) = self.onset.push_section_hop(full_rms, low_rms) {
            if !self.has_duration_hint && self.section_full.len() == self.section_full.capacity() {
                self.section_full.reserve_exact(256);
                self.section_low.reserve_exact(256);
            }
            self.section_full.push(sec_full);
            self.section_low.push(sec_low);
        }
    }

    fn push_interleaved_stereo(&mut self, samples: &[f32]) {
        for &[raw_l, raw_r] in samples.as_chunks::<2>().0 {
            if self.at_frame_cap() {
                break;
            }
            let l = sanitize_pcm_sample(raw_l);
            let r = sanitize_pcm_sample(raw_r);
            let mono = (l + r) * 0.5;
            let stereo_sq = (l * l + r * r) * 0.5;
            let (low, mid, high) = self.filters.process_mono(mono);
            self.bins.push_sample(stereo_sq, low, mid, high, 0.0, 0.0);
            self.melody.push(mono);
            self.vocal_filter.push_sample_pair(l, r);
            if let Some((flux, low_rms, full_rms)) = self.onset.push_sample(l, r, low) {
                self.push_hop(flux, low_rms, full_rms);
            }
        }
    }

    fn finish(
        mut self,
        is_complete: bool,
        cancel: &AtomicBool,
    ) -> Result<TrackAnalysis, AudioError> {
        if !self.at_frame_cap()
            && let Some((flux, low_rms, full_rms)) = self.onset.flush_partial()
        {
            self.push_hop(flux, low_rms, full_rms);
        }
        if let Some((sec_full, sec_low)) = self.onset.flush_section_partial() {
            self.section_full.push(sec_full);
            self.section_low.push(sec_low);
        }

        let vocal_envelope = self.vocal_filter.finish();
        let duration_ms = self.bins.covered_ms();
        let bin_vocal = pool_vocal_to_bins(
            &vocal_envelope.samples,
            self.bins.bin_count,
            self.bins.bin_width_ms,
        );
        let norm = self.bins.normalize(Some(&bin_vocal));

        let bpm_est = estimate_bpm_and_beats(&self.onset_flux, 0, duration_ms, true);
        let seg = segment_sections(&self.section_full, &self.section_low, duration_ms);
        let hooks = if is_complete {
            self.melody.detect(&self.section_full, cancel)?
        } else {
            Vec::new()
        };
        let dynamic_range_db = compute_dynamic_range_db(&self.section_full);

        let mut waveform = TrackWaveformMap {
            version: WAVEFORM_VERSION,
            revision: 1,
            duration_ms,
            covered_ms: duration_ms,
            bin_width_ms: if self.bins.bin_count > 0 {
                self.bins.bin_width_ms
            } else {
                0
            },
            is_complete,
            peaks: norm.peaks,
            low: norm.low,
            mid: norm.mid,
            high: norm.high,
            vocal: norm.vocal,
            bpm: bpm_est.as_ref().map(|b| b.bpm),
            beat_offset_ms: bpm_est.as_ref().map_or(0, |b| b.beat_offset_ms),
            beat_times_ms: bpm_est.map_or_else(Vec::new, |b| b.beat_times_ms),
            sections: seg.sections,
            peak_drop_ms: seg.peak_drop_ms,
            climax_ms: seg.climax_ms,
            dynamic_range_db,
        };
        refrain::mark(&mut waveform, &hooks);
        waveform.sanitize();

        Ok(TrackAnalysis {
            waveform,
            vocal_envelope,
        })
    }
}

fn pool_vocal_to_bins(vocal_hops: &[f32], bin_count: usize, bin_width_ms: u64) -> Vec<f32> {
    if bin_count == 0 || vocal_hops.is_empty() {
        return vec![0.0; bin_count];
    }
    let mut out = Vec::with_capacity(bin_count);
    for b in 0..bin_count {
        let start_ms = b as u64 * bin_width_ms;
        let end_ms = (b as u64 + 1) * bin_width_ms;
        let h0 = (start_ms / HOP_MS) as usize;
        let h1 = ((end_ms.div_ceil(HOP_MS)) as usize)
            .max(h0 + 1)
            .min(vocal_hops.len());
        if h0 >= vocal_hops.len() {
            out.push(0.0);
        } else {
            let slice = &vocal_hops[h0..h1];
            let sq_mean = slice.iter().map(|&v| v * v).sum::<f32>() / slice.len() as f32;
            out.push(sq_mean.sqrt());
        }
    }
    out
}

struct BpmEstimate {
    bpm: f32,
    beat_offset_ms: u32,
    beat_times_ms: Vec<u32>,
}

fn musical_tempo_weight(bpm: f32) -> f32 {
    if (80.0..=165.0).contains(&bpm) {
        let dist = (bpm - 120.0) / 45.0;
        1.05 - 0.06 * dist * dist
    } else if bpm < 80.0 {
        (0.84 + 0.14 * ((bpm - 60.0) / 20.0).clamp(0.0, 1.0)).clamp(0.80, 0.98)
    } else {
        (0.98 - 0.16 * ((bpm - 165.0) / 25.0).clamp(0.0, 1.0)).clamp(0.80, 0.98)
    }
}

fn estimate_bpm_and_beats(
    onset_flux: &[f32],
    start_ms: u64,
    duration_ms: u64,
    generate_beats: bool,
) -> Option<BpmEstimate> {
    let n = onset_flux.len();
    if n < 200 || duration_ms < 4_000 {
        return None;
    }

    let mut max_flux = 0.0_f32;
    let mut sum_flux = 0.0_f32;
    for &v in onset_flux {
        max_flux = max_flux.max(v);
        sum_flux += v;
    }
    let mean_flux = sum_flux / n as f32;
    if max_flux <= 1e-6 || mean_flux <= 1e-7 {
        return None;
    }

    // Smooth slightly with [0.25, 0.5, 0.25] so off-grid tempos correlate across adjacent 20 ms lags.
    let mut smooth = Vec::with_capacity(n);
    for i in 0..n {
        let prev = if i > 0 {
            onset_flux[i - 1]
        } else {
            onset_flux[i]
        };
        let curr = onset_flux[i];
        let next = if i + 1 < n {
            onset_flux[i + 1]
        } else {
            onset_flux[i]
        };
        smooth.push(0.25 * prev + 0.5 * curr + 0.25 * next);
    }

    let min_lag = ((3_000.0 / MAX_BPM).floor() as usize).max(12);
    let max_lag = ((3_000.0 / MIN_BPM).ceil() as usize).min(n / 2);
    if max_lag <= min_lag + 2 {
        return None;
    }

    let zero_lag = smooth.iter().map(|&v| v * v).sum::<f32>() / n as f32;
    if zero_lag <= 1e-10 {
        return None;
    }

    let lag_count = max_lag - min_lag + 1;
    let mut unbiased = Vec::with_capacity(lag_count);
    let mut best_idx = 0usize;
    let mut best_weighted = f32::NEG_INFINITY;
    let mut sum_unbiased = 0.0_f32;

    for (idx, lag) in (min_lag..=max_lag).enumerate() {
        let overlap = n - lag;
        let dot: f32 = smooth[..overlap]
            .iter()
            .zip(&smooth[lag..])
            .map(|(&a, &b)| a * b)
            .sum();
        let u = dot / overlap as f32;
        unbiased.push(u);
        sum_unbiased += u;

        let bpm_at_lag = 3_000.0 / lag as f32;
        let weighted = u * musical_tempo_weight(bpm_at_lag);
        if weighted > best_weighted {
            best_weighted = weighted;
            best_idx = idx;
        }
    }

    let mean_unbiased = sum_unbiased / lag_count as f32;
    let best_unbiased = unbiased[best_idx];
    if best_unbiased <= mean_unbiased * 1.15 || best_unbiased <= zero_lag * 0.06 {
        return None;
    }

    let mut refined_lag = (min_lag + best_idx) as f32;
    if best_idx > 0 && best_idx + 1 < lag_count {
        let y0 = unbiased[best_idx - 1];
        let y1 = unbiased[best_idx];
        let y2 = unbiased[best_idx + 1];
        let denom = y0 - 2.0 * y1 + y2;
        if denom < -1e-9 {
            let delta = (0.5 * (y0 - y2) / denom).clamp(-0.5, 0.5);
            refined_lag += delta;
        }
    }

    let bpm = (3_000.0 / refined_lag).clamp(MIN_BPM, MAX_BPM);
    let period_ms = 60_000.0_f64 / f64::from(bpm);
    let window_ms = n as f64 * HOP_MS as f64;

    let max_phi_steps = (period_ms / 10.0).round().max(1.0) as u32;
    let mut best_phi_ms = 0u32;
    let mut best_phase_score = f32::NEG_INFINITY;
    for step in 0..max_phi_steps {
        let phi_ms = f64::from(step) * 10.0;
        let mut score = 0.0_f32;
        let mut k = 0u32;
        while k < 64 {
            let t_ms = phi_ms + f64::from(k) * period_ms;
            if t_ms >= window_ms {
                break;
            }
            let frame = (t_ms / HOP_MS as f64).round() as usize;
            if frame < n {
                score += smooth[frame];
            }
            k += 1;
        }
        if score > best_phase_score {
            best_phase_score = score;
            best_phi_ms = phi_ms.round() as u32;
        }
    }

    let beat_offset_ms = if start_ms == 0 {
        best_phi_ms
    } else {
        ((start_ms as f64 + f64::from(best_phi_ms)) % period_ms).round() as u32
    };

    let mut beat_times_ms = Vec::new();
    if generate_beats {
        let mut k = 0u64;
        loop {
            let t_ms = f64::from(beat_offset_ms) + k as f64 * period_ms;
            if t_ms >= duration_ms as f64 {
                break;
            }
            let snapped = if t_ms >= start_ms as f64 {
                let rel_idx = ((t_ms - start_ms as f64) / HOP_MS as f64).round() as usize;
                if rel_idx < n {
                    let lo = rel_idx.saturating_sub(3);
                    let hi = (rel_idx + 3).min(n - 1);
                    let mut best_j = rel_idx;
                    let mut best_val = onset_flux[rel_idx];
                    for (j, &val) in onset_flux[lo..=hi].iter().enumerate() {
                        if val > best_val {
                            best_val = val;
                            best_j = lo + j;
                        }
                    }
                    if best_val > mean_flux * 1.5 {
                        (start_ms + best_j as u64 * HOP_MS) as u32
                    } else {
                        t_ms.round() as u32
                    }
                } else {
                    t_ms.round() as u32
                }
            } else {
                t_ms.round() as u32
            };

            if beat_times_ms.last().is_none_or(|&prev| snapped > prev) {
                beat_times_ms.push(snapped);
            }
            k += 1;
        }

        if beat_times_ms.len() > MAX_WAVEFORM_BEATS {
            let len = beat_times_ms.len();
            beat_times_ms = (0..MAX_WAVEFORM_BEATS)
                .map(|i| beat_times_ms[(i * (len - 1)) / (MAX_WAVEFORM_BEATS - 1)])
                .collect();
        }
    }

    Some(BpmEstimate {
        bpm,
        beat_offset_ms,
        beat_times_ms,
    })
}

struct SegmentationResult {
    sections: Vec<WaveformSection>,
    peak_drop_ms: Option<u64>,
    climax_ms: Option<u64>,
}

fn centered_moving_avg(values: &[f32], radius: usize) -> Vec<f32> {
    let n = values.len();
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let lo = i.saturating_sub(radius);
        let hi = (i + radius + 1).min(n);
        let sum: f32 = values[lo..hi].iter().copied().sum();
        out.push(sum / (hi - lo) as f32);
    }
    out
}

fn percentile_sorted(sorted: &[f32], pct: usize) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) * pct) / 100;
    sorted[idx]
}

fn segment_sections(
    section_full: &[f32],
    section_low: &[f32],
    duration_ms: u64,
) -> SegmentationResult {
    let n = section_full.len().min(section_low.len());
    if n < 10 || duration_ms < 2_000 {
        return SegmentationResult {
            sections: Vec::new(),
            peak_drop_ms: None,
            climax_ms: None,
        };
    }

    let smooth_full = centered_moving_avg(&section_full[..n], 5); // 2.2 s window
    let smooth_low = centered_moving_avg(&section_low[..n], 5);
    let short_full = centered_moving_avg(&section_full[..n], 1); // 0.6 s window
    let short_low = centered_moving_avg(&section_low[..n], 1);

    let mut sorted_full = smooth_full.clone();
    sorted_full.sort_by(f32::total_cmp);
    let p25 = percentile_sorted(&sorted_full, 25);
    let p45 = percentile_sorted(&sorted_full, 45);
    let p60 = percentile_sorted(&sorted_full, 60);
    let p65 = percentile_sorted(&sorted_full, 65);
    let p75 = percentile_sorted(&sorted_full, 75);
    let p90 = percentile_sorted(&sorted_full, 90);
    let p95 = percentile_sorted(&sorted_full, 95);

    if p90 <= 1e-6 {
        return SegmentationResult {
            sections: Vec::new(),
            peak_drop_ms: None,
            climax_ms: None,
        };
    }

    let mut sorted_low = smooth_low.clone();
    sorted_low.sort_by(f32::total_cmp);
    let p70_low = percentile_sorted(&sorted_low, 70);

    // Flat-dynamics fallback (single steady section).
    if p90 <= p25 * 1.15 {
        let intensity = ((p75 / p95.max(1e-6)) * 255.0).round().clamp(0.0, 255.0) as u8;
        return SegmentationResult {
            sections: vec![WaveformSection {
                start_ms: 0,
                end_ms: duration_ms,
                kind: WaveformSectionKind::Verse,
                intensity,
            }],
            peak_drop_ms: None,
            climax_ms: None,
        };
    }

    // 1. Detect drops: local dip followed by explosive bass + fullband surge.
    let mut drop_candidates: Vec<(usize, f32)> = Vec::new();
    for i in 5..n.saturating_sub(5) {
        let dip_lo = i.saturating_sub(10);
        let pre_min = short_full[dip_lo..i]
            .iter()
            .copied()
            .fold(f32::INFINITY, f32::min);
        let pre_low_min = short_low[dip_lo..i]
            .iter()
            .copied()
            .fold(f32::INFINITY, f32::min);
        let post_hi = (i + 15).min(n);
        let post_full: f32 =
            short_full[i..post_hi].iter().copied().sum::<f32>() / (post_hi - i) as f32;
        let post_low: f32 =
            short_low[i..post_hi].iter().copied().sum::<f32>() / (post_hi - i) as f32;

        let earlier_lo = i.saturating_sub(30);
        let had_prior_dip = if dip_lo > earlier_lo {
            let earlier_avg = short_full[earlier_lo..dip_lo].iter().copied().sum::<f32>()
                / (dip_lo - earlier_lo) as f32;
            pre_min < earlier_avg * 0.75 && post_full >= pre_min * 2.0
        } else {
            false
        };
        let explosive_surge = post_full >= pre_min * 2.6 && post_low >= pre_low_min * 2.4;

        if post_full >= p60
            && (post_full - pre_min) > p95 * 0.20
            && (post_low >= p70_low || post_low >= pre_low_min * 1.5)
            && (had_prior_dip || explosive_surge)
        {
            // Also prefer the exact rise inflection where short_full crosses the midpoint.
            let score = (post_full - pre_min) + 0.8 * (post_low - pre_low_min).max(0.0);
            drop_candidates.push((i, score));
        }
    }

    // Non-maximum suppression: keep strongest drops spaced >= 8 s (40 frames).
    drop_candidates.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut drop_frames: Vec<(usize, f32)> = Vec::new();
    for (idx, score) in drop_candidates {
        if drop_frames
            .iter()
            .all(|&(kept, _)| idx.abs_diff(kept) >= 40)
        {
            drop_frames.push((idx, score));
            if drop_frames.len() >= MAX_WAVEFORM_SECTIONS / 3 {
                break;
            }
        }
    }
    let peak_drop_ms = drop_frames
        .first()
        .map(|&(idx, _)| (idx as u64 * SECTION_HOP_MS).min(duration_ms));

    // 2. Novelty boundary detection using a +/- 2.4 s (12-frame) sliding contrast window.
    let min_sec_frames = ((duration_ms / SECTION_HOP_MS) as usize / 18).clamp(8, 50);
    let mut novelty = vec![0.0_f32; n];
    let half_w = 12usize.min(n / 4).max(3);
    for (i, nov) in novelty
        .iter_mut()
        .enumerate()
        .take(n.saturating_sub(half_w))
        .skip(half_w)
    {
        let left_full = smooth_full[i - half_w..i].iter().copied().sum::<f32>() / half_w as f32;
        let right_full = smooth_full[i..i + half_w].iter().copied().sum::<f32>() / half_w as f32;
        let left_low = smooth_low[i - half_w..i].iter().copied().sum::<f32>() / half_w as f32;
        let right_low = smooth_low[i..i + half_w].iter().copied().sum::<f32>() / half_w as f32;
        *nov = (right_full - left_full).abs() + 0.6 * (right_low - left_low).abs();
    }

    let nov_thresh = p95 * 0.16;
    let mut nov_peaks: Vec<(usize, f32)> = Vec::new();
    for i in 1..n.saturating_sub(1) {
        if novelty[i] >= nov_thresh && novelty[i] >= novelty[i - 1] && novelty[i] >= novelty[i + 1]
        {
            nov_peaks.push((i, novelty[i]));
        }
    }
    nov_peaks.sort_by(|a, b| b.1.total_cmp(&a.1));

    let mut boundaries: Vec<usize> = vec![0, n];
    for &(drop_idx, _) in &drop_frames {
        if drop_idx >= 4 && drop_idx + 4 <= n {
            boundaries.push(drop_idx);
        }
    }
    for (idx, _) in nov_peaks {
        if idx >= min_sec_frames
            && idx + min_sec_frames <= n
            && boundaries
                .iter()
                .all(|&b| idx.abs_diff(b) >= min_sec_frames)
        {
            boundaries.push(idx);
        }
    }
    boundaries.sort_unstable();
    boundaries.dedup();

    // Enforce <= MAX_WAVEFORM_SECTIONS by merging the weakest interior boundary.
    while boundaries.len().saturating_sub(1) > MAX_WAVEFORM_SECTIONS {
        let mut best_remove = None;
        let mut min_cost = f32::INFINITY;
        for pos in 1..boundaries.len() - 1 {
            let b = boundaries[pos];
            if drop_frames.iter().any(|&(d, _)| d == b) {
                continue;
            }
            let prev = boundaries[pos - 1];
            let next = boundaries[pos + 1];
            let left_e = smooth_full[prev..b].iter().copied().sum::<f32>() / (b - prev) as f32;
            let right_e = smooth_full[b..next].iter().copied().sum::<f32>() / (next - b) as f32;
            let diff = (left_e - right_e).abs();
            if diff < min_cost {
                min_cost = diff;
                best_remove = Some(pos);
            }
        }
        let Some(pos) = best_remove else {
            break;
        };
        boundaries.remove(pos);
    }

    let seg_count = boundaries.len().saturating_sub(1);
    let mut sections = Vec::with_capacity(seg_count);
    let mut best_climax: Option<(f32, u64)> = None;
    let mut prev_high_energy = false;

    for idx in 0..seg_count {
        let sf = boundaries[idx];
        let ef = boundaries[idx + 1];
        if ef <= sf {
            continue;
        }
        let start_ms = if idx == 0 {
            0
        } else {
            (sf as u64 * SECTION_HOP_MS).min(duration_ms)
        };
        let end_ms = if idx + 1 == seg_count {
            duration_ms
        } else {
            (ef as u64 * SECTION_HOP_MS).min(duration_ms)
        };
        if end_ms <= start_ms {
            continue;
        }

        let seg_full = smooth_full[sf..ef].iter().copied().sum::<f32>() / (ef - sf) as f32;
        let intensity = ((seg_full / p95.max(1e-6)) * 255.0)
            .round()
            .clamp(0.0, 255.0) as u8;

        let starts_at_drop = drop_frames.iter().any(|&(d, _)| d == sf);
        let kind = if starts_at_drop && seg_full >= p60 {
            WaveformSectionKind::Drop
        } else if idx == 0 && seg_full < p65 && seg_count > 1 {
            WaveformSectionKind::Intro
        } else if idx + 1 == seg_count && seg_full < p65 && seg_count > 1 {
            WaveformSectionKind::Outro
        } else if idx > 0 && idx + 1 < seg_count && prev_high_energy && seg_full < p45 {
            WaveformSectionKind::Bridge
        } else {
            WaveformSectionKind::Verse
        };

        prev_high_energy = matches!(
            kind,
            WaveformSectionKind::Chorus | WaveformSectionKind::Drop
        );

        if prev_high_energy {
            let mid_ms = start_ms + (end_ms - start_ms) / 2;
            if best_climax.is_none_or(|(best_e, _)| seg_full > best_e) {
                best_climax = Some((seg_full, mid_ms));
            }
        }

        sections.push(WaveformSection {
            start_ms,
            end_ms,
            kind,
            intensity,
        });
    }

    let climax_ms = best_climax.map(|(_, ms)| ms);

    SegmentationResult {
        sections,
        peak_drop_ms,
        climax_ms,
    }
}

fn compute_dynamic_range_db(section_full: &[f32]) -> Option<f32> {
    let max_rms = section_full.iter().copied().fold(0.0_f32, f32::max);
    if max_rms <= 1e-6 {
        return None;
    }
    let threshold = (max_rms * 0.01).max(1e-6);
    let mut active: Vec<f32> = section_full
        .iter()
        .copied()
        .filter(|&v| v.is_finite() && v > threshold)
        .collect();
    if active.len() < 2 {
        return None;
    }
    active.sort_by(f32::total_cmp);
    let p95 = percentile_sorted(&active, 95);
    let median = active[active.len() / 2];
    if median <= 1e-7 {
        return None;
    }
    let db = 20.0 * (p95 / median).max(1.0).log10();
    Some(db.clamp(0.0, 60.0))
}

fn check_cancelled(cancel: &AtomicBool) -> Result<(), AudioError> {
    if cancel.load(Ordering::Relaxed) {
        Err(AudioError::Decode(
            "waveform analysis cancelled".to_string(),
        ))
    } else {
        Ok(())
    }
}

/// Analyze interleaved stereo PCM in memory in a single streaming pass.
pub fn analyze_stereo_pcm(
    samples: &[f32],
    sample_rate: u32,
    duration_hint_ms: u64,
    cancel: &AtomicBool,
) -> Result<TrackAnalysis, AudioError> {
    analyze_stereo_pcm_with_cap(
        samples,
        sample_rate,
        duration_hint_ms,
        cancel,
        MAX_ANALYSIS_FRAMES,
    )
}

fn analyze_stereo_pcm_with_cap(
    samples: &[f32],
    sample_rate: u32,
    duration_hint_ms: u64,
    cancel: &AtomicBool,
    max_frames: usize,
) -> Result<TrackAnalysis, AudioError> {
    check_cancelled(cancel)?;
    let sr = sample_rate.max(8_000);
    let effective_hint = if duration_hint_ms > 0 {
        duration_hint_ms
    } else {
        ((samples.len() / 2) as u64 * 1_000) / u64::from(sr)
    };
    let mut analyzer = StreamingAnalyzer::new_with_max_frames(sr, effective_hint, max_frames);
    let chunk_floats = 960 * 2 * 2; // 40 ms stereo chunks
    let mut hit_frame_cap = false;
    for chunk in samples.chunks(chunk_floats) {
        check_cancelled(cancel)?;
        if analyzer.at_frame_cap() {
            hit_frame_cap = true;
            break;
        }
        analyzer.push_interleaved_stereo(chunk);
        if analyzer.at_frame_cap() {
            hit_frame_cap = true;
            break;
        }
    }
    check_cancelled(cancel)?;
    analyzer.finish(!hit_frame_cap, cancel)
}

/// Open and sequentially decode a local/cached audio file once, producing both
/// [`TrackWaveformMap`] and [`VocalEnvelope`] without retaining PCM.
pub fn analyze_file(
    path: &Path,
    duration_hint_ms: u64,
    cancel: &AtomicBool,
) -> Result<TrackAnalysis, AudioError> {
    check_cancelled(cancel)?;
    let mut decoded = DecodedSource::open_file(path, ANALYSIS_SAMPLE_RATE)?;
    let effective_hint = decoded.duration_ms().max(duration_hint_ms);
    let mut analyzer = StreamingAnalyzer::new(ANALYSIS_SAMPLE_RATE, effective_hint);
    // 40 ms stereo scratch buffer (~15 KiB) reused across the entire pass.
    let mut buf = vec![0.0_f32; 960 * 2 * 2];
    let mut reached_clean_eof = false;
    loop {
        check_cancelled(cancel)?;
        if analyzer.at_frame_cap() {
            break;
        }
        let read = decoded.read(&mut buf);
        if let Some(err) = decoded.take_error() {
            return Err(err);
        }
        if read == 0 {
            reached_clean_eof = true;
            break;
        }
        analyzer.push_interleaved_stereo(&buf[..read]);
    }
    check_cancelled(cancel)?;
    analyzer.finish(reached_clean_eof, cancel)
}

#[cfg(test)]
mod quality_tests;

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;

    use super::*;

    fn synth_sine_stereo(freq_hz: f32, duration_secs: f32, sr: u32, amp: f32) -> Vec<f32> {
        let frames = (duration_secs * sr as f32) as usize;
        let mut out = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = amp * (TAU * freq_hz * i as f32 / sr as f32).sin();
            out.push(s);
            out.push(s);
        }
        out
    }

    fn mean_u8(slice: &[u8]) -> f32 {
        if slice.is_empty() {
            0.0
        } else {
            slice.iter().map(|&v| f32::from(v)).sum::<f32>() / slice.len() as f32
        }
    }

    #[test]
    fn three_band_filters_isolate_low_mid_high_frequencies() {
        let sr = 48_000u32;
        let cancel = AtomicBool::new(false);

        let low_pcm = synth_sine_stereo(100.0, 2.0, sr, 0.5);
        let low_map = analyze_stereo_pcm(&low_pcm, sr, 2_000, &cancel)
            .unwrap()
            .waveform;
        assert!(mean_u8(&low_map.low) > mean_u8(&low_map.mid) * 5.0);
        assert!(mean_u8(&low_map.low) > mean_u8(&low_map.high) * 10.0);

        let mid_pcm = synth_sine_stereo(1_000.0, 2.0, sr, 0.5);
        let mid_map = analyze_stereo_pcm(&mid_pcm, sr, 2_000, &cancel)
            .unwrap()
            .waveform;
        assert!(mean_u8(&mid_map.mid) > mean_u8(&mid_map.low) * 5.0);
        assert!(mean_u8(&mid_map.mid) > mean_u8(&mid_map.high) * 5.0);

        let high_pcm = synth_sine_stereo(8_000.0, 2.0, sr, 0.5);
        let high_map = analyze_stereo_pcm(&high_pcm, sr, 2_000, &cancel)
            .unwrap()
            .waveform;
        assert!(mean_u8(&high_map.high) > mean_u8(&high_map.mid) * 5.0);
        assert!(mean_u8(&high_map.high) > mean_u8(&high_map.low) * 10.0);
    }

    #[test]
    fn phase_inverted_stereo_cancels_center_vocal_while_in_phase_preserves_it() {
        let sr = 48_000u32;
        let frames = sr as usize * 3;
        let mut inverted = Vec::with_capacity(frames * 2);
        let mut in_phase = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = 0.5 * (TAU * 1_000.0 * i as f32 / sr as f32).sin();
            inverted.push(s);
            inverted.push(-s);
            in_phase.push(s);
            in_phase.push(s);
        }

        let cancel = AtomicBool::new(false);
        let inv_res = analyze_stereo_pcm(&inverted, sr, 3_000, &cancel).unwrap();
        assert!(inv_res.waveform.vocal.iter().all(|&v| v == 0));
        assert!(inv_res.waveform.peaks.iter().any(|&p| p > 200));

        let in_res = analyze_stereo_pcm(&in_phase, sr, 3_000, &cancel).unwrap();
        assert!(mean_u8(&in_res.waveform.vocal) > 180.0);

        // Also check LiveWaveformAccumulator produces matching center-vocal discrimination.
        let mut live_inv = LiveWaveformAccumulator::new(sr, 3_000);
        live_inv.push_interleaved_stereo(&inverted);
        let snap_inv = live_inv.snapshot(1);
        assert!(snap_inv.vocal.iter().all(|&v| v == 0));

        let mut live_in = LiveWaveformAccumulator::new(sr, 3_000);
        live_in.push_interleaved_stereo(&in_phase);
        let snap_in = live_in.snapshot(1);
        assert!(mean_u8(&snap_in.vocal) > 180.0);
    }

    #[test]
    fn synthetic_120_bpm_kick_train_recovers_bpm_and_beat_grid() {
        let sr = 48_000u32;
        let duration_secs = 16.0_f32;
        let frames = (duration_secs * sr as f32) as usize;
        let beat_period = 0.5_f32; // 120 BPM
        let mut pcm = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = i as f32 / sr as f32;
            let phase = t % beat_period;
            let s = if phase < 0.14 {
                let env = (-phase * 32.0).exp();
                let pitch = 55.0 + 90.0 * (-phase * 45.0).exp();
                0.75 * env * (TAU * pitch * phase).sin()
            } else {
                0.0
            };
            pcm.push(s);
            pcm.push(s);
        }

        let cancel = AtomicBool::new(false);
        let analysis = analyze_stereo_pcm(&pcm, sr, 16_000, &cancel).unwrap();
        let bpm = analysis.waveform.bpm.expect("expected BPM to be detected");
        assert!(
            (116.0..=124.0).contains(&bpm),
            "expected ~120 BPM, got {bpm}"
        );
        assert!(analysis.waveform.beat_times_ms.len() >= 24);
        assert!(
            analysis
                .waveform
                .beat_times_ms
                .windows(2)
                .all(|w| w[0] < w[1])
        );
        assert!(analysis.waveform.is_complete);
        assert_eq!(analysis.waveform.covered_ms, analysis.waveform.duration_ms);
    }

    #[test]
    fn sections_detect_intro_verse_drop_chorus_outro_and_climax() {
        let sr = 48_000u32;
        let duration_secs = 32.0_f32;
        let frames = (duration_secs * sr as f32) as usize;
        let mut pcm = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = i as f32 / sr as f32;
            let s = if t < 6.0 {
                // Quiet intro
                0.05 * (TAU * 440.0 * t).sin()
            } else if t < 14.0 {
                // Verse
                0.20 * (TAU * 330.0 * t).sin() + 0.08 * (TAU * 90.0 * t).sin()
            } else if t < 16.0 {
                // Pre-drop dip
                0.03 * (TAU * 660.0 * t).sin()
            } else if t < 26.0 {
                // Loud bass-heavy drop/chorus
                0.55 * (TAU * 75.0 * t).sin()
                    + 0.35 * (TAU * 440.0 * t).sin()
                    + 0.15 * (TAU * 1_200.0 * t).sin()
            } else {
                // Quiet outro
                0.05 * (TAU * 220.0 * t).sin()
            };
            pcm.push(s);
            pcm.push(s);
        }

        let cancel = AtomicBool::new(false);
        let map = analyze_stereo_pcm(&pcm, sr, 32_000, &cancel)
            .unwrap()
            .waveform;

        assert!(
            map.sections
                .iter()
                .any(|s| matches!(s.kind, WaveformSectionKind::Intro)),
            "expected Intro in {:?}",
            map.sections
        );
        assert!(
            map.sections.iter().any(|s| matches!(
                s.kind,
                WaveformSectionKind::Drop | WaveformSectionKind::Chorus
            )),
            "expected Drop or Chorus in {:?}",
            map.sections
        );
        assert!(
            map.sections
                .iter()
                .any(|s| matches!(s.kind, WaveformSectionKind::Outro)),
            "expected Outro in {:?}",
            map.sections
        );

        let peak_drop = map.peak_drop_ms.expect("expected peak_drop_ms");
        assert!(
            (14_500..=17_500).contains(&peak_drop),
            "expected peak_drop_ms near 16,000 ms, got {peak_drop}"
        );
        let climax = map.climax_ms.expect("expected climax_ms");
        assert!(
            (16_000..=26_000).contains(&climax),
            "expected climax_ms inside loud drop/chorus, got {climax}"
        );
        let dr = map.dynamic_range_db.expect("expected dynamic_range_db");
        assert!(dr > 4.0, "expected noticeable dynamic range, got {dr}");
    }

    #[test]
    fn live_accumulator_unknown_duration_coarsens_and_freeze_preserves_prefix() {
        let sr = 48_000u32;
        let mut live = LiveWaveformAccumulator::new(sr, 0);

        // Push 70 seconds in 1-second chunks (> 60s so 250ms bins > 240 triggers coarsening).
        for sec in 0..70 {
            let amp = if sec < 10 { 0.8 } else { 0.1 };
            let chunk = synth_sine_stereo(440.0, 1.0, sr, amp);
            live.push_interleaved_stereo(&chunk);
        }

        assert_eq!(live.covered_ms(), 70_000);
        let snap1 = live.snapshot(3);
        assert!(!snap1.is_complete);
        assert_eq!(snap1.revision, 3);
        assert_eq!(snap1.version, WAVEFORM_VERSION);
        assert!(snap1.peaks.len() <= MAX_WAVEFORM_BINS);
        assert!(snap1.bin_width_ms >= 500);
        let prefix_len = snap1.peaks.len();
        let first_bin_before = snap1.peaks[0];

        // Freezing prevents subsequent pushes from altering captured prefix or covered_ms.
        live.freeze_prefix();
        assert!(live.is_frozen());
        let loud_post_seek = synth_sine_stereo(440.0, 10.0, sr, 0.95);
        live.push_interleaved_stereo(&loud_post_seek);
        assert_eq!(live.covered_ms(), 70_000);
        let snap2 = live.snapshot(4);
        assert_eq!(snap2.peaks.len(), prefix_len);
        assert_eq!(snap2.peaks[0], first_bin_before);

        // Non-finite samples are safely ignored without poisoning valid peaks.
        live.reset(sr, 2_000);
        assert!(!live.is_frozen());
        live.push_interleaved_stereo(&[f32::NAN, f32::INFINITY, 0.5, 0.5, f32::NEG_INFINITY, 0.0]);
        let snap3 = live.snapshot(5);
        assert_eq!(snap3.peaks.first().copied(), Some(255));
        assert!(snap3.bpm.is_none());

        // set_duration_hint rebuckets already-captured bins into the coarser target width.
        live.reset(sr, 0);
        for _ in 0..10 {
            live.push_interleaved_stereo(&synth_sine_stereo(440.0, 1.0, sr, 0.4));
        }
        let before_hint = live.snapshot(6);
        assert_eq!(before_hint.bin_width_ms, 250);
        live.set_duration_hint(240_000);
        let after_hint = live.snapshot(7);
        assert_eq!(after_hint.bin_width_ms, 1_000);
        assert_eq!(after_hint.duration_ms, 240_000);
        assert_eq!(after_hint.covered_ms, 10_000);
        assert!(after_hint.peaks.len() <= 11);
    }

    #[test]
    fn live_accumulator_estimates_bpm_after_six_seconds() {
        let sr = 48_000u32;
        let frames = sr as usize * 8;
        let mut kick_pcm = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = i as f32 / sr as f32;
            let phase = t % 0.5;
            let s = if phase < 0.14 {
                0.75 * (-phase * 32.0).exp()
                    * (TAU * (55.0 + 90.0 * (-phase * 45.0).exp()) * phase).sin()
            } else {
                0.0
            };
            kick_pcm.push(s);
            kick_pcm.push(s);
        }

        let mut live = LiveWaveformAccumulator::new(sr, 30_000);
        live.push_interleaved_stereo(&kick_pcm[..(sr as usize * 4 * 2)]);
        assert!(
            live.snapshot(1).bpm.is_none(),
            "should not estimate BPM before 6s"
        );

        live.push_interleaved_stereo(&kick_pcm[(sr as usize * 4 * 2)..]);
        let snap = live.snapshot(2);
        let bpm = snap.bpm.expect("expected BPM after 8s");
        assert!(
            (116.0..=124.0).contains(&bpm),
            "expected ~120 BPM, got {bpm}"
        );
    }

    #[test]
    fn analyze_file_decodes_wav_once_and_produces_waveform_and_vocal_envelope() {
        let sr = 48_000u32;
        let pcm = synth_sine_stereo(1_000.0, 2.0, sr, 0.5);
        let total_frames = pcm.len() / 2;
        let data_bytes = (total_frames * 2 * 2) as u32;

        let mut wav = Vec::with_capacity(44 + data_bytes as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&2u16.to_le_bytes()); // stereo
        wav.extend_from_slice(&sr.to_le_bytes());
        wav.extend_from_slice(&(sr * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        for &s in &pcm {
            let q = (s.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
            wav.extend_from_slice(&q.to_le_bytes());
        }

        let path = std::env::temp_dir().join(format!(
            "rytm_waveform_test_{}_{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&path, &wav).unwrap();

        let cancel = AtomicBool::new(false);
        let res = analyze_file(&path, 0, &cancel);
        let _ = std::fs::remove_file(&path);

        let analysis = res.unwrap();
        assert!(analysis.waveform.is_complete);
        assert!(analysis.waveform.duration_ms >= 1_900);
        assert!(!analysis.vocal_envelope.samples.is_empty());
        assert!(mean_u8(&analysis.waveform.mid) > mean_u8(&analysis.waveform.low) * 5.0);
        assert!(mean_u8(&analysis.waveform.vocal) > 180.0);
    }

    #[test]
    fn empty_pcm_produces_valid_complete_waveform() {
        let cancel = AtomicBool::new(false);
        let analysis = analyze_stereo_pcm(&[], 48_000, 0, &cancel).unwrap();
        assert!(analysis.waveform.is_complete);
        assert_eq!(analysis.waveform.duration_ms, 0);
        assert_eq!(analysis.waveform.covered_ms, 0);
        assert!(analysis.waveform.peaks.is_empty());
        assert!(analysis.waveform.bpm.is_none());
        assert!(analysis.waveform.sections.is_empty());
        assert!(analysis.vocal_envelope.samples.is_empty());
    }

    #[test]
    fn cancellation_aborts_analysis_cleanly() {
        let sr = 48_000u32;
        let pcm = synth_sine_stereo(440.0, 2.0, sr, 0.4);
        let cancel = AtomicBool::new(true);
        let res = analyze_stereo_pcm(&pcm, sr, 2_000, &cancel);
        assert!(res.is_err());
    }

    #[test]
    fn extreme_finite_pcm_clamps_without_nan_or_inf() {
        let sr = 48_000u32;
        let frames = sr as usize * 7; // > 6s so BPM estimator runs as well
        let mut pcm = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = if i % 2 == 0 { 1e30_f32 } else { -1e30_f32 };
            pcm.push(s);
            pcm.push(s);
        }

        let cancel = AtomicBool::new(false);
        let analysis = analyze_stereo_pcm(&pcm, sr, 7_000, &cancel).unwrap();
        let wf = &analysis.waveform;
        assert!(!wf.peaks.is_empty());
        assert!(wf.bpm.is_none_or(f32::is_finite));
        assert!(wf.dynamic_range_db.is_none_or(f32::is_finite));
        assert_eq!(wf.low.len(), wf.peaks.len());
        assert_eq!(wf.mid.len(), wf.peaks.len());
        assert_eq!(wf.high.len(), wf.peaks.len());
        assert_eq!(wf.vocal.len(), wf.peaks.len());
        assert!(
            analysis
                .vocal_envelope
                .samples
                .iter()
                .all(|v| v.is_finite())
        );

        let mut live = LiveWaveformAccumulator::new(sr, 7_000);
        live.push_interleaved_stereo(&pcm);
        let snap = live.snapshot(1);
        assert!(!snap.peaks.is_empty());
        assert!(snap.bpm.is_none_or(f32::is_finite));
    }

    #[test]
    fn hitting_frame_cap_leaves_is_complete_false() {
        let sr = 48_000u32;
        let pcm = synth_sine_stereo(440.0, 2.0, sr, 0.5);
        let cancel = AtomicBool::new(false);

        let uncapped = analyze_stereo_pcm(&pcm, sr, 2_000, &cancel).unwrap();
        assert!(uncapped.waveform.is_complete);

        let capped = analyze_stereo_pcm_with_cap(&pcm, sr, 2_000, &cancel, 25).unwrap();
        assert!(
            !capped.waveform.is_complete,
            "capped analysis must not mark waveform is_complete"
        );
        assert!(!capped.waveform.peaks.is_empty());
    }

    #[test]
    fn bin_buffer_fast_path_matches_naive_division_across_halving_and_rates() {
        assert_eq!(compute_next_bin_frame(0, 20, 0), u64::MAX);
        assert_eq!(compute_next_bin_frame(0, 0, 48_000), u64::MAX);
        assert_eq!(
            compute_next_bin_frame(usize::MAX, u64::MAX, u32::MAX),
            u64::MAX
        );

        let target_ms = (MAX_WAVEFORM_BINS as u64) * HOP_MS * 2 + 500;
        for sr in [44_100_u32, 48_000, 96_000] {
            let total_test_frames = (target_ms * u64::from(sr)) / 1_000;
            let mut fast = BinBuffer::new(sr, HOP_MS);
            let mut ref_bins = vec![AccumBin::default(); MAX_WAVEFORM_BINS];
            let mut ref_count = 0_usize;
            let mut ref_width_ms = HOP_MS;

            for f in 0..total_test_frames {
                let sample_val = ((f % 97) as f32 + 1.0) * 0.01;
                fast.push_sample(
                    sample_val * sample_val,
                    sample_val,
                    sample_val * 0.5,
                    sample_val * 0.25,
                    sample_val * 0.75,
                    sample_val * 0.125,
                );

                let t_ms = (f * 1_000) / u64::from(sr);
                let mut ref_idx = (t_ms / ref_width_ms) as usize;
                while ref_idx >= MAX_WAVEFORM_BINS {
                    ref_width_ms = ref_width_ms.saturating_mul(2);
                    let new_count = ref_count.div_ceil(2);
                    for pair in 0..new_count {
                        let mut merged = ref_bins[pair * 2];
                        if pair * 2 + 1 < ref_count {
                            merged.merge_from(&ref_bins[pair * 2 + 1]);
                        }
                        ref_bins[pair] = merged;
                    }
                    ref_bins[new_count..].fill(AccumBin::default());
                    ref_count = new_count;
                    ref_idx = (t_ms / ref_width_ms) as usize;
                }
                ref_count = ref_count.max(ref_idx + 1);
                let rb = &mut ref_bins[ref_idx];
                rb.stereo_sq += f64::from(sample_val * sample_val);
                rb.low_sq += f64::from(sample_val * sample_val);
                rb.mid_sq += f64::from((sample_val * 0.5) * (sample_val * 0.5));
                rb.high_sq += f64::from((sample_val * 0.25) * (sample_val * 0.25));
                rb.vmid_sq += f64::from((sample_val * 0.75) * (sample_val * 0.75));
                rb.vside_sq += f64::from((sample_val * 0.125) * (sample_val * 0.125));
                rb.frames += 1;

                assert_eq!(fast.cur_bin_idx, ref_idx, "sr={sr} frame={f}");
                assert_eq!(fast.bin_width_ms, ref_width_ms, "sr={sr} frame={f}");
            }

            assert!(
                fast.bin_width_ms >= HOP_MS * 4,
                "expected at least two halvings"
            );
            assert_eq!(fast.bin_count, ref_count);
            for i in 0..ref_count {
                assert_eq!(fast.bins[i].frames, ref_bins[i].frames, "sr={sr} bin={i}");
                assert_eq!(
                    fast.bins[i].stereo_sq.to_bits(),
                    ref_bins[i].stereo_sq.to_bits(),
                    "sr={sr} bin={i}"
                );
            }

            fast.rebucket_to(fast.bin_width_ms * 2);
            let post_rebucket_frame = fast.total_frames;
            let expected_idx =
                (((post_rebucket_frame * 1_000) / u64::from(sr)) / fast.bin_width_ms) as usize;
            fast.push_sample(0.25, 0.5, 0.5, 0.5, 0.5, 0.5);
            assert_eq!(fast.cur_bin_idx, expected_idx);

            fast.reset(sr, 25);
            assert_eq!(fast.cur_bin_idx, 0);
            assert_eq!(fast.bin_count, 0);
            fast.push_sample(0.25, 0.5, 0.5, 0.5, 0.5, 0.5);
            assert_eq!(fast.cur_bin_idx, 0);
            assert_eq!(fast.bin_count, 1);
        }
    }
}
