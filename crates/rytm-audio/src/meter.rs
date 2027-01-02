//! Real-time ITU-R BS.1770-4 loudness & 4x oversampled True-Peak metering.
//!
//! Designed for the real-time audio callback thread:
//! * Zero heap allocations and zero locks inside [`LoudnessMeter::process_stereo`].
//! * Exact ITU-R BS.1770-4 Annex 2 48-tap (12x4 polyphase) FIR True-Peak
//!   oversampler shared with the limiter ([`TruePeak4xFir`]).
//! * Lock-free atomic snapshot publication via [`MeterTelemetry`] so UI/ticker
//!   reads never contend with the audio callback.
//! * Explicit tap point: [`METER_TAP_LABEL`] (`"post-DSP / pre-volume"`).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use rytm_core::LoudnessMeterSnapshot;

/// Explicit signal tap point for the real-time loudness meter.
pub const METER_TAP_LABEL: &str = "post-DSP / pre-volume";

/// Number of 10 ms sub-blocks in the 400 ms Momentary LUFS window.
const MOMENTARY_BLOCKS: usize = 40;
/// Number of 10 ms sub-blocks in the 3.0 s Short-Term LUFS window.
const SHORT_TERM_BLOCKS: usize = 300;
/// Hop interval between exact ring-buffer sum re-anchors to bound floating-point drift.
const REANCHOR_HOPS: u32 = 1_024;
/// Floor reading in LUFS / dBTP when the signal is silent.
const SILENCE_DB: f32 = -120.0;
/// True-peak hold duration before smooth release (seconds).
const PEAK_HOLD_SECS: f64 = 0.50;
/// True-peak release rate after hold expires (dB per second, ~20 dB/s).
const PEAK_RELEASE_TAU_SECS: f64 = 0.60;

#[derive(Debug, Clone, Copy)]
struct BiquadState {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    x1: f64,
    x2: f64,
    y1: f64,
    y2: f64,
}

impl BiquadState {
    fn k_weight_shelf(sr: f64) -> Self {
        const F0: f64 = 1681.974_450_955_533;
        const GAIN_DB: f64 = 3.999_843_853_973_347;
        const Q: f64 = 0.707_175_236_955_419_6;
        let k = (std::f64::consts::PI * F0 / sr).tan();
        let vh = 10f64.powf(GAIN_DB / 20.0);
        let vb = vh.powf(0.499_666_774_154_541_6);
        let a0 = 1.0 + k / Q + k * k;
        Self {
            b0: (vh + vb * k / Q + k * k) / a0,
            b1: 2.0 * (k * k - vh) / a0,
            b2: (vh - vb * k / Q + k * k) / a0,
            a1: 2.0 * (k * k - 1.0) / a0,
            a2: (1.0 - k / Q + k * k) / a0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    fn k_weight_high_pass(sr: f64) -> Self {
        const F0: f64 = 38.135_470_876_024_44;
        const Q: f64 = 0.500_327_037_323_877_3;
        let k = (std::f64::consts::PI * F0 / sr).tan();
        let a0 = 1.0 + k / Q + k * k;
        Self {
            b0: 1.0 / a0,
            b1: -2.0 / a0,
            b2: 1.0 / a0,
            a1: 2.0 * (k * k - 1.0) / a0,
            a2: (1.0 - k / Q + k * k) / a0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    #[inline]
    fn reset(&mut self) {
        self.x1 = 0.0;
        self.x2 = 0.0;
        self.y1 = 0.0;
        self.y2 = 0.0;
    }

    #[inline]
    fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2
            - self.a1 * self.y1
            - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

#[derive(Debug, Clone, Copy)]
struct KWeightChannel {
    shelf: BiquadState,
    hp: BiquadState,
}

impl KWeightChannel {
    fn new(sr: f64) -> Self {
        Self {
            shelf: BiquadState::k_weight_shelf(sr),
            hp: BiquadState::k_weight_high_pass(sr),
        }
    }

    #[inline]
    fn reset(&mut self) {
        self.shelf.reset();
        self.hp.reset();
    }

    #[inline]
    fn process(&mut self, x: f64) -> f64 {
        let s = self.shelf.process(x);
        self.hp.process(s)
    }
}

/// Exact ITU-R BS.1770-4 Annex 2 Table 3 48-tap (12x4 polyphase) 4x
/// oversampling FIR filter coefficients.
pub(crate) const ITU_BS1770_4X_FIR: [[f64; 12]; 4] = [
    [
        0.001_708_984_375_0,
        0.010_986_328_125_0,
        -0.019_653_320_312_5,
        0.033_203_125_000_0,
        -0.059_448_242_187_5,
        0.137_329_101_562_5,
        0.972_167_968_750_0,
        -0.102_294_921_875_0,
        0.047_607_421_875_0,
        -0.026_611_328_125_0,
        0.014_892_578_125_0,
        -0.008_300_781_250_0,
    ],
    [
        -0.029_174_804_687_5,
        0.029_296_875_000_0,
        -0.051_757_812_500_0,
        0.089_111_328_125_0,
        -0.166_503_906_250_0,
        0.465_087_890_625_0,
        0.779_785_156_250_0,
        -0.200_317_382_812_5,
        0.101_562_500_000_0,
        -0.058_227_539_062_5,
        0.033_081_054_687_5,
        -0.018_920_898_437_5,
    ],
    [
        -0.018_920_898_437_5,
        0.033_081_054_687_5,
        -0.058_227_539_062_5,
        0.101_562_500_000_0,
        -0.200_317_382_812_5,
        0.779_785_156_250_0,
        0.465_087_890_625_0,
        -0.166_503_906_250_0,
        0.089_111_328_125_0,
        -0.051_757_812_500_0,
        0.029_296_875_000_0,
        -0.029_174_804_687_5,
    ],
    [
        -0.008_300_781_250_0,
        0.014_892_578_125_0,
        -0.026_611_328_125_0,
        0.047_607_421_875_0,
        -0.102_294_921_875_0,
        0.972_167_968_750_0,
        0.137_329_101_562_5,
        -0.059_448_242_187_5,
        0.033_203_125_000_0,
        -0.019_653_320_312_5,
        0.010_986_328_125_0,
        0.001_708_984_375_0,
    ],
];

/// Zero-allocation per-channel 4x polyphase FIR True-Peak detector.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TruePeak4xFir {
    hist: [f64; 12],
}

impl Default for TruePeak4xFir {
    fn default() -> Self {
        Self::new()
    }
}

impl TruePeak4xFir {
    pub(crate) fn new() -> Self {
        Self { hist: [0.0; 12] }
    }

    pub(crate) fn reset(&mut self) {
        self.hist = [0.0; 12];
    }

    /// Push one input sample and return the 4x oversampled true peak magnitude.
    #[inline]
    pub(crate) fn process(&mut self, x: f64) -> f64 {
        self.hist.copy_within(0..11, 1);
        self.hist[0] = x;

        let mut peak = x.abs();
        for phase in &ITU_BS1770_4X_FIR {
            let mut acc = 0.0_f64;
            for k in 0..12 {
                acc += self.hist[k] * phase[k];
            }
            let ap = acc.abs();
            if ap > peak {
                peak = ap;
            }
        }
        peak
    }
}

#[inline]
fn power_to_lufs(power_sum: f64) -> f32 {
    if !power_sum.is_finite() || power_sum <= 1e-12 {
        SILENCE_DB
    } else {
        (-0.691 + 10.0 * power_sum.log10()).clamp(f64::from(SILENCE_DB), 24.0) as f32
    }
}

#[inline]
fn linear_to_dbtp(peak: f64) -> f32 {
    if !peak.is_finite() || peak <= 1e-6 {
        SILENCE_DB
    } else {
        (20.0 * peak.log10()).clamp(f64::from(SILENCE_DB), 24.0) as f32
    }
}

/// Lock-free atomic snapshot bridge between the realtime audio callback and
/// metrics readers (`AudioEngine::loudness()`).
pub struct MeterTelemetry {
    momentary_bits: AtomicU32,
    short_term_bits: AtomicU32,
    true_peak_bits: AtomicU32,
    headroom_bits: AtomicU32,
    track_lkfs_bits: AtomicU32,
    reset_requested: AtomicBool,
}

impl Default for MeterTelemetry {
    fn default() -> Self {
        Self::new()
    }
}

impl MeterTelemetry {
    pub fn new() -> Self {
        Self {
            momentary_bits: AtomicU32::new(SILENCE_DB.to_bits()),
            short_term_bits: AtomicU32::new(SILENCE_DB.to_bits()),
            true_peak_bits: AtomicU32::new(SILENCE_DB.to_bits()),
            headroom_bits: AtomicU32::new((-SILENCE_DB).to_bits()),
            track_lkfs_bits: AtomicU32::new(f32::NAN.to_bits()),
            reset_requested: AtomicBool::new(false),
        }
    }

    pub fn set_track_lkfs(&self, lkfs: Option<f32>) {
        let bits = lkfs.filter(|v| v.is_finite()).unwrap_or(f32::NAN).to_bits();
        self.track_lkfs_bits.store(bits, Ordering::Relaxed);
    }

    pub fn request_reset(&self) {
        self.momentary_bits
            .store(SILENCE_DB.to_bits(), Ordering::Relaxed);
        self.short_term_bits
            .store(SILENCE_DB.to_bits(), Ordering::Relaxed);
        self.true_peak_bits
            .store(SILENCE_DB.to_bits(), Ordering::Relaxed);
        self.headroom_bits
            .store((-SILENCE_DB).to_bits(), Ordering::Relaxed);
        self.reset_requested.store(true, Ordering::Release);
    }

    pub fn store(&self, momentary: f32, short_term: f32, true_peak: f32, headroom: f32) {
        let momentary = if momentary.is_finite() {
            momentary
        } else {
            SILENCE_DB
        };
        let short_term = if short_term.is_finite() {
            short_term
        } else {
            SILENCE_DB
        };
        let true_peak = if true_peak.is_finite() {
            true_peak
        } else {
            SILENCE_DB
        };
        let headroom = if headroom.is_finite() {
            headroom
        } else {
            -SILENCE_DB
        };
        self.momentary_bits
            .store(momentary.to_bits(), Ordering::Relaxed);
        self.short_term_bits
            .store(short_term.to_bits(), Ordering::Relaxed);
        self.true_peak_bits
            .store(true_peak.to_bits(), Ordering::Relaxed);
        self.headroom_bits
            .store(headroom.to_bits(), Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> LoudnessMeterSnapshot {
        let lkfs = f32::from_bits(self.track_lkfs_bits.load(Ordering::Relaxed));
        LoudnessMeterSnapshot {
            momentary_lufs: f32::from_bits(self.momentary_bits.load(Ordering::Relaxed)),
            short_term_lufs: f32::from_bits(self.short_term_bits.load(Ordering::Relaxed)),
            true_peak_dbtp: f32::from_bits(self.true_peak_bits.load(Ordering::Relaxed)),
            headroom_db: f32::from_bits(self.headroom_bits.load(Ordering::Relaxed)),
            track_lkfs: if lkfs.is_finite() { Some(lkfs) } else { None },
        }
    }
}

/// Real-time post-DSP / pre-volume ITU-R BS.1770-4 loudness & True-Peak meter.
///
/// Uses fixed inline 10 ms sub-block rings (400 ms Momentary, 3.0 s Short-Term)
/// so [`LoudnessMeter::process_stereo`] never allocates or locks.
pub struct LoudnessMeter {
    sample_rate: f64,
    hop_frames: usize,
    k_weight: [KWeightChannel; 2],
    // Fixed ring of 10 ms sub-block mean-square energy per channel (3.0 s total).
    blocks_l: [f64; SHORT_TERM_BLOCKS],
    blocks_r: [f64; SHORT_TERM_BLOCKS],
    write_idx: usize,
    filled_blocks: usize,
    momentary_sum: f64,
    short_term_sum: f64,
    momentary_peak_since_reanchor: f64,
    short_term_peak_since_reanchor: f64,
    hops_since_reanchor: u32,
    // Running partial 10 ms sub-block accumulator.
    cur_sum_l: f64,
    cur_sum_r: f64,
    cur_frames: usize,
    // Per-channel 48-tap (12x4 polyphase) ITU-R BS.1770-4 True-Peak state + hold/release.
    tp_fir: [TruePeak4xFir; 2],
    tp_hold_frames: usize,
    tp_hold_remaining: usize,
    tp_release_coef: f64,
    tp_peak_linear: f64,
    momentary_lufs: f32,
    short_term_lufs: f32,
    true_peak_dbtp: f32,
    headroom_db: f32,
}

impl LoudnessMeter {
    /// Construct a meter for interleaved stereo PCM at `sample_rate` Hz.
    pub fn new(sample_rate: u32) -> Self {
        let sr = f64::from(sample_rate.max(8_000));
        let hop_frames = ((sr * 0.010).round() as usize).max(1);
        let tp_hold_frames = (sr * PEAK_HOLD_SECS).round() as usize;
        let tp_release_coef = 1.0 - (-1.0 / (PEAK_RELEASE_TAU_SECS * sr)).exp();
        Self {
            sample_rate: sr,
            hop_frames,
            k_weight: [KWeightChannel::new(sr), KWeightChannel::new(sr)],
            blocks_l: [0.0; SHORT_TERM_BLOCKS],
            blocks_r: [0.0; SHORT_TERM_BLOCKS],
            write_idx: 0,
            filled_blocks: 0,
            momentary_sum: 0.0,
            short_term_sum: 0.0,
            momentary_peak_since_reanchor: 0.0,
            short_term_peak_since_reanchor: 0.0,
            hops_since_reanchor: 0,
            cur_sum_l: 0.0,
            cur_sum_r: 0.0,
            cur_frames: 0,
            tp_fir: [TruePeak4xFir::new(), TruePeak4xFir::new()],
            tp_hold_frames,
            tp_hold_remaining: 0,
            tp_release_coef,
            tp_peak_linear: 0.0,
            momentary_lufs: SILENCE_DB,
            short_term_lufs: SILENCE_DB,
            true_peak_dbtp: SILENCE_DB,
            headroom_db: -SILENCE_DB,
        }
    }

    /// Explicit tap point label for UI & diagnostics.
    pub fn tap_label(&self) -> &'static str {
        METER_TAP_LABEL
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate as u32
    }

    /// Clear all filter and window state.
    pub fn reset(&mut self) {
        self.k_weight[0].reset();
        self.k_weight[1].reset();
        self.blocks_l = [0.0; SHORT_TERM_BLOCKS];
        self.blocks_r = [0.0; SHORT_TERM_BLOCKS];
        self.write_idx = 0;
        self.filled_blocks = 0;
        self.momentary_sum = 0.0;
        self.short_term_sum = 0.0;
        self.momentary_peak_since_reanchor = 0.0;
        self.short_term_peak_since_reanchor = 0.0;
        self.hops_since_reanchor = 0;
        self.cur_sum_l = 0.0;
        self.cur_sum_r = 0.0;
        self.cur_frames = 0;
        self.tp_fir[0].reset();
        self.tp_fir[1].reset();
        self.tp_hold_remaining = 0;
        self.tp_peak_linear = 0.0;
        self.momentary_lufs = SILENCE_DB;
        self.short_term_lufs = SILENCE_DB;
        self.true_peak_dbtp = SILENCE_DB;
        self.headroom_db = -SILENCE_DB;
    }

    /// Analyze interleaved stereo samples (zero heap allocations, zero locks).
    pub fn process_stereo(&mut self, interleaved: &[f32]) {
        let frames = interleaved.len() / 2;
        if frames == 0 {
            return;
        }

        let mut hop_committed = false;

        for f in 0..frames {
            let raw_l = interleaved[f * 2];
            let raw_r = interleaved[f * 2 + 1];
            let l = if raw_l.is_finite() {
                f64::from(raw_l)
            } else {
                0.0
            };
            let r = if raw_r.is_finite() {
                f64::from(raw_r)
            } else {
                0.0
            };

            // 48-tap 4x polyphase FIR True-Peak per channel.
            let tp_l = self.tp_fir[0].process(l);
            let tp_r = self.tp_fir[1].process(r);
            let inst_tp = tp_l.max(tp_r);
            if inst_tp >= self.tp_peak_linear {
                self.tp_peak_linear = inst_tp;
                self.tp_hold_remaining = self.tp_hold_frames;
            } else if self.tp_hold_remaining > 0 {
                self.tp_hold_remaining -= 1;
            } else {
                self.tp_peak_linear += self.tp_release_coef * (inst_tp - self.tp_peak_linear);
            }

            // K-weighted energy accumulation.
            let kl = self.k_weight[0].process(l);
            let kr = self.k_weight[1].process(r);
            self.cur_sum_l += kl * kl;
            self.cur_sum_r += kr * kr;
            self.cur_frames += 1;

            if self.cur_frames >= self.hop_frames {
                if self.filled_blocks == SHORT_TERM_BLOCKS {
                    let old_slot = self.blocks_l[self.write_idx] + self.blocks_r[self.write_idx];
                    self.short_term_sum = (self.short_term_sum - old_slot).max(0.0);
                }
                if self.filled_blocks >= MOMENTARY_BLOCKS {
                    let evicted_m_idx =
                        (self.write_idx + SHORT_TERM_BLOCKS - MOMENTARY_BLOCKS) % SHORT_TERM_BLOCKS;
                    let evicted_m = self.blocks_l[evicted_m_idx] + self.blocks_r[evicted_m_idx];
                    self.momentary_sum = (self.momentary_sum - evicted_m).max(0.0);
                }

                let inv = 1.0 / self.cur_frames as f64;
                let bl = self.cur_sum_l * inv;
                let br = self.cur_sum_r * inv;
                self.blocks_l[self.write_idx] = bl;
                self.blocks_r[self.write_idx] = br;
                let block_power = bl + br;
                self.momentary_sum = (self.momentary_sum + block_power).max(0.0);
                self.short_term_sum = (self.short_term_sum + block_power).max(0.0);
                self.momentary_peak_since_reanchor =
                    self.momentary_peak_since_reanchor.max(self.momentary_sum);
                self.short_term_peak_since_reanchor =
                    self.short_term_peak_since_reanchor.max(self.short_term_sum);

                self.write_idx = (self.write_idx + 1) % SHORT_TERM_BLOCKS;
                self.filled_blocks = (self.filled_blocks + 1).min(SHORT_TERM_BLOCKS);
                self.hops_since_reanchor += 1;
                if self.hops_since_reanchor >= REANCHOR_HOPS {
                    self.reanchor_window_sums();
                    self.hops_since_reanchor = 0;
                } else {
                    if self.momentary_peak_since_reanchor > self.momentary_sum * 1e3 {
                        self.reanchor_momentary_sum();
                    }
                    if self.short_term_peak_since_reanchor > self.short_term_sum * 1e3 {
                        self.reanchor_short_term_sum();
                    }
                }
                self.cur_sum_l = 0.0;
                self.cur_sum_r = 0.0;
                self.cur_frames = 0;
                hop_committed = true;
            }
        }

        if hop_committed || self.filled_blocks == 0 {
            self.refresh_window_lufs();
        }
        self.true_peak_dbtp = linear_to_dbtp(self.tp_peak_linear);
        self.headroom_db = -self.true_peak_dbtp;
    }

    fn refresh_window_lufs(&mut self) {
        if self.filled_blocks == 0 {
            if self.cur_frames > 0 {
                let p = (self.cur_sum_l + self.cur_sum_r) / self.cur_frames as f64;
                let lufs = power_to_lufs(p);
                self.momentary_lufs = lufs;
                self.short_term_lufs = lufs;
            } else {
                self.momentary_lufs = SILENCE_DB;
                self.short_term_lufs = SILENCE_DB;
            }
            return;
        }

        let m_count = self.filled_blocks.min(MOMENTARY_BLOCKS);
        self.momentary_lufs = power_to_lufs(self.momentary_sum / m_count as f64);

        let s_count = self.filled_blocks.min(SHORT_TERM_BLOCKS);
        self.short_term_lufs = power_to_lufs(self.short_term_sum / s_count as f64);
    }

    fn reanchor_momentary_sum(&mut self) {
        let m_count = self.filled_blocks.min(MOMENTARY_BLOCKS);
        let mut sum = 0.0_f64;
        for i in 0..m_count {
            let idx = (self.write_idx + SHORT_TERM_BLOCKS - 1 - i) % SHORT_TERM_BLOCKS;
            sum += self.blocks_l[idx] + self.blocks_r[idx];
        }
        self.momentary_sum = sum.max(0.0);
        self.momentary_peak_since_reanchor = self.momentary_sum;
    }

    fn reanchor_short_term_sum(&mut self) {
        let s_count = self.filled_blocks.min(SHORT_TERM_BLOCKS);
        let mut sum = 0.0_f64;
        for i in 0..s_count {
            let idx = (self.write_idx + SHORT_TERM_BLOCKS - 1 - i) % SHORT_TERM_BLOCKS;
            sum += self.blocks_l[idx] + self.blocks_r[idx];
        }
        self.short_term_sum = sum.max(0.0);
        self.short_term_peak_since_reanchor = self.short_term_sum;
    }

    fn reanchor_window_sums(&mut self) {
        let m_count = self.filled_blocks.min(MOMENTARY_BLOCKS);
        let s_count = self.filled_blocks.min(SHORT_TERM_BLOCKS);
        let mut sum = 0.0_f64;
        for i in 0..m_count {
            let idx = (self.write_idx + SHORT_TERM_BLOCKS - 1 - i) % SHORT_TERM_BLOCKS;
            sum += self.blocks_l[idx] + self.blocks_r[idx];
        }
        self.momentary_sum = sum.max(0.0);
        self.momentary_peak_since_reanchor = self.momentary_sum;
        for i in m_count..s_count {
            let idx = (self.write_idx + SHORT_TERM_BLOCKS - 1 - i) % SHORT_TERM_BLOCKS;
            sum += self.blocks_l[idx] + self.blocks_r[idx];
        }
        self.short_term_sum = sum.max(0.0);
        self.short_term_peak_since_reanchor = self.short_term_sum;
    }

    /// Analyze interleaved stereo samples on the audio thread and publish to
    /// lock-free [`MeterTelemetry`], honoring pending reset requests.
    pub fn process_stereo_and_publish(&mut self, interleaved: &[f32], telemetry: &MeterTelemetry) {
        if telemetry.reset_requested.swap(false, Ordering::AcqRel) {
            self.reset();
        }
        self.process_stereo(interleaved);
        telemetry.store(
            self.momentary_lufs,
            self.short_term_lufs,
            self.true_peak_dbtp,
            self.headroom_db,
        );
    }

    /// Snapshot of current readings.
    pub fn snapshot(&self, track_lkfs: Option<f32>) -> LoudnessMeterSnapshot {
        LoudnessMeterSnapshot {
            momentary_lufs: self.momentary_lufs,
            short_term_lufs: self.short_term_lufs,
            true_peak_dbtp: self.true_peak_dbtp,
            headroom_db: self.headroom_db,
            track_lkfs,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 48_000;

    fn mono_in_left_sine(freq: f32, amp: f32, secs: f32, sr: u32) -> Vec<f32> {
        let frames = (sr as f32 * secs) as usize;
        let mut out = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let v = (std::f32::consts::TAU * freq * (i as f32) / sr as f32).sin() * amp;
            out.push(v);
            out.push(0.0);
        }
        out
    }

    fn stereo_sine(freq: f32, amp: f32, secs: f32, sr: u32) -> Vec<f32> {
        let frames = (sr as f32 * secs) as usize;
        let mut out = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let v = (std::f32::consts::TAU * freq * (i as f32) / sr as f32).sin() * amp;
            out.push(v);
            out.push(v);
        }
        out
    }

    #[test]
    fn ebu_sine_calibration_mono_and_stereo() {
        // 1. 500 Hz mono sine at -3.01 dBFS RMS (amp = 1.0, K-weight ~0 dB at 500 Hz)
        //    yields ~ -3.69 LUFS (-0.691 + 10*log10(0.5) = -3.70 LUFS).
        let mut m500 = LoudnessMeter::new(SR);
        assert_eq!(m500.tap_label(), "post-DSP / pre-volume");
        m500.process_stereo(&mono_in_left_sine(500.0, 1.0, 3.2, SR));
        let snap500 = m500.snapshot(None);
        assert!(
            (snap500.momentary_lufs - (-3.69)).abs() < 0.15,
            "500 Hz -3.01 dBFS RMS mono momentary LUFS = {}, expected ~ -3.69",
            snap500.momentary_lufs
        );
        assert!(
            (snap500.short_term_lufs - (-3.69)).abs() < 0.15,
            "500 Hz -3.01 dBFS RMS mono short-term LUFS = {}, expected ~ -3.69",
            snap500.short_term_lufs
        );
        assert!(
            snap500.true_peak_dbtp.abs() < 0.1,
            "expected ~0.0 dBTP, got {}",
            snap500.true_peak_dbtp
        );

        // 2. 997 Hz EBU calibration stereo sine at -3.01 dBFS peak (amp = 1/sqrt(2))
        //    sums L+R to ~ -3.05 LUFS with True-Peak at -3.01 dBTP and +3.01 dB headroom.
        let mut m997 = LoudnessMeter::new(SR);
        let amp = std::f32::consts::FRAC_1_SQRT_2;
        m997.process_stereo(&stereo_sine(997.0, amp, 3.2, SR));
        let snap997 = m997.snapshot(Some(-14.0));
        assert!(
            (snap997.momentary_lufs - (-3.05)).abs() < 0.15,
            "997 Hz stereo momentary LUFS = {}, expected ~ -3.05",
            snap997.momentary_lufs
        );
        assert!(
            (snap997.true_peak_dbtp - (-3.01)).abs() < 0.1,
            "expected -3.01 dBTP, got {}",
            snap997.true_peak_dbtp
        );
        assert!(
            (snap997.headroom_db - 3.01).abs() < 0.1,
            "expected +3.01 dB headroom, got {}",
            snap997.headroom_db
        );
        assert_eq!(snap997.track_lkfs, Some(-14.0));
    }

    #[test]
    fn true_peak_48tap_fir_symmetry_and_worst_case_nyquist_half_overshoot() {
        // Exact 48-tap linear-phase symmetry across polyphase branches.
        for k in 0..12 {
            assert_eq!(ITU_BS1770_4X_FIR[0][k], ITU_BS1770_4X_FIR[3][11 - k]);
            assert_eq!(ITU_BS1770_4X_FIR[1][k], ITU_BS1770_4X_FIR[2][11 - k]);
        }

        // Worst-case Nyquist/2 sequence [-1, +1, +1, -1]: sample peak is 0.0 dBFS,
        // steady-state 48-tap FIR intersample peak is ~1.4215 (+3.055 dBTP).
        let mut fir = TruePeak4xFir::new();
        let nyq_pat = [-1.0_f64, 1.0, 1.0, -1.0];
        let mut steady_peak = 0.0_f64;
        for i in 0..64 {
            let p = fir.process(nyq_pat[i % 4]);
            if i >= 12 {
                steady_peak = steady_peak.max(p);
            }
        }
        let steady_dbtp = 20.0 * steady_peak.log10();
        assert!(
            (steady_dbtp - 3.055).abs() < 0.05,
            "expected steady-state +3.055 dBTP on Nyquist/2, got {steady_dbtp} (linear={steady_peak})"
        );

        let mut meter_nyq = LoudnessMeter::new(SR);
        let nyq_pat_f32 = [-1.0_f32, 1.0, 1.0, -1.0];
        let mut nyq_buf = Vec::with_capacity(512 * 2);
        for i in 0..512 {
            let v = nyq_pat_f32[i % 4];
            nyq_buf.push(v);
            nyq_buf.push(v);
        }
        meter_nyq.process_stereo(&nyq_buf);
        let nyq_snap = meter_nyq.snapshot(None);
        assert!(
            nyq_snap.true_peak_dbtp >= 3.0 && nyq_snap.true_peak_dbtp < 3.8,
            "expected >= +3.0 dBTP on worst-case Nyquist/2 signal, got {}",
            nyq_snap.true_peak_dbtp
        );

        let mut meter = LoudnessMeter::new(SR);
        let pattern = [-0.20_f32, 0.88, 0.88, -0.20];
        let mut buf = Vec::with_capacity(512 * 2);
        for i in 0..512 {
            let v = pattern[i % 4];
            buf.push(v);
            buf.push(v);
        }
        meter.process_stereo(&buf);
        let snap = meter.snapshot(None);
        assert!(
            snap.true_peak_dbtp > 0.5,
            "expected BS.1770-4 FIR intersample peak > 0.5 dBTP, got {}",
            snap.true_peak_dbtp
        );
        assert!(
            snap.headroom_db < 0.0,
            "expected negative headroom on intersample over, got {}",
            snap.headroom_db
        );
    }

    #[test]
    fn momentary_decays_faster_than_short_term_after_burst() {
        let mut meter = LoudnessMeter::new(SR);
        meter.process_stereo(&stereo_sine(1_000.0, 0.5, 1.5, SR));
        let hot = meter.snapshot(None);
        assert!(hot.momentary_lufs > -10.0);

        // Feed 600 ms of silence: 400 ms momentary drops to floor, 3.0 s short-term retains history.
        meter.process_stereo(&vec![0.0_f32; (SR as usize * 6 / 10) * 2]);
        let after = meter.snapshot(None);
        assert!(
            after.momentary_lufs < -80.0,
            "400ms momentary did not drop on 600ms silence: {}",
            after.momentary_lufs
        );
        assert!(
            after.short_term_lufs > -20.0,
            "3s short-term dropped too fast: {}",
            after.short_term_lufs
        );
    }

    #[test]
    fn lock_free_telemetry_publishes_and_resets() {
        let telemetry = MeterTelemetry::new();
        telemetry.set_track_lkfs(Some(-11.5));
        let mut meter = LoudnessMeter::new(SR);
        meter.process_stereo_and_publish(&stereo_sine(997.0, 0.5, 0.5, SR), &telemetry);
        let s1 = telemetry.snapshot();
        assert!(s1.momentary_lufs > -20.0);
        assert_eq!(s1.track_lkfs, Some(-11.5));

        telemetry.request_reset();
        let s2 = telemetry.snapshot();
        assert!(s2.momentary_lufs <= -100.0);
        meter.process_stereo_and_publish(&vec![0.0_f32; 960 * 2], &telemetry);
        let s3 = telemetry.snapshot();
        assert!(s3.momentary_lufs <= -100.0);
    }

    #[test]
    fn non_finite_samples_do_not_poison_meter_or_telemetry() {
        assert_eq!(power_to_lufs(f64::NAN), SILENCE_DB);
        assert_eq!(power_to_lufs(f64::INFINITY), SILENCE_DB);
        assert_eq!(linear_to_dbtp(f64::NAN), SILENCE_DB);
        assert_eq!(linear_to_dbtp(f64::NEG_INFINITY), SILENCE_DB);

        let telemetry = MeterTelemetry::new();
        let mut meter = LoudnessMeter::new(SR);

        let mut bad = Vec::with_capacity(1024 * 2);
        for i in 0..1024 {
            match i % 4 {
                0 => {
                    bad.push(f32::NAN);
                    bad.push(f32::INFINITY);
                }
                1 => {
                    bad.push(f32::NEG_INFINITY);
                    bad.push(f32::NAN);
                }
                2 => {
                    bad.push(f32::INFINITY);
                    bad.push(0.0);
                }
                _ => {
                    bad.push(0.0);
                    bad.push(f32::NEG_INFINITY);
                }
            }
        }
        meter.process_stereo_and_publish(&bad, &telemetry);
        let bad_snap = telemetry.snapshot();
        assert!(bad_snap.momentary_lufs.is_finite());
        assert!(bad_snap.short_term_lufs.is_finite());
        assert!(bad_snap.true_peak_dbtp.is_finite());
        assert!(bad_snap.headroom_db.is_finite());
        assert_eq!(bad_snap.momentary_lufs, SILENCE_DB);
        assert_eq!(bad_snap.true_peak_dbtp, SILENCE_DB);

        let amp = std::f32::consts::FRAC_1_SQRT_2;
        meter.process_stereo_and_publish(&stereo_sine(997.0, amp, 3.2, SR), &telemetry);
        let recovered = telemetry.snapshot();
        assert!(recovered.momentary_lufs.is_finite());
        assert!(recovered.short_term_lufs.is_finite());
        assert!(recovered.true_peak_dbtp.is_finite());
        assert!(recovered.headroom_db.is_finite());
        assert!(
            (recovered.momentary_lufs - (-3.05)).abs() < 0.15,
            "recovered momentary LUFS = {}, expected ~ -3.05",
            recovered.momentary_lufs
        );
        assert!(
            (recovered.true_peak_dbtp - (-3.01)).abs() < 0.1,
            "recovered true peak dBTP = {}, expected ~ -3.01",
            recovered.true_peak_dbtp
        );
    }

    fn naive_exact_lufs(meter: &LoudnessMeter) -> (f64, f64, f32, f32) {
        if meter.filled_blocks == 0 {
            if meter.cur_frames > 0 {
                let p = (meter.cur_sum_l + meter.cur_sum_r) / meter.cur_frames as f64;
                let lufs = power_to_lufs(p);
                return (0.0, 0.0, lufs, lufs);
            }
            return (0.0, 0.0, SILENCE_DB, SILENCE_DB);
        }
        let m_count = meter.filled_blocks.min(MOMENTARY_BLOCKS);
        let mut m_sum = 0.0_f64;
        for i in 0..m_count {
            let idx = (meter.write_idx + SHORT_TERM_BLOCKS - 1 - i) % SHORT_TERM_BLOCKS;
            m_sum += meter.blocks_l[idx] + meter.blocks_r[idx];
        }
        let s_count = meter.filled_blocks.min(SHORT_TERM_BLOCKS);
        let mut s_sum = 0.0_f64;
        for i in 0..s_count {
            let idx = (meter.write_idx + SHORT_TERM_BLOCKS - 1 - i) % SHORT_TERM_BLOCKS;
            s_sum += meter.blocks_l[idx] + meter.blocks_r[idx];
        }
        (
            m_sum,
            s_sum,
            power_to_lufs(m_sum / m_count as f64),
            power_to_lufs(s_sum / s_count as f64),
        )
    }

    #[test]
    fn incremental_running_window_sums_match_naive_exact_across_2500_hops() {
        let mut meter = LoudnessMeter::new(SR);
        let total_hops = 2_500_usize;
        let total_frames = total_hops * meter.hop_frames + 120;
        let chunk_sizes = [64_usize, 137, 480, 512, 1_024, 97, 333];

        let mut cursor = 0_usize;
        let mut chunk_idx = 0_usize;
        let mut scratch = Vec::with_capacity(1_024 * 2);
        let mut saw_reanchor_wrap = false;
        let mut prev_hops_since_reanchor = 0_u32;

        while cursor < total_frames {
            let frames = chunk_sizes[chunk_idx % chunk_sizes.len()].min(total_frames - cursor);
            chunk_idx += 1;
            scratch.clear();
            for i in 0..frames {
                let frame_idx = cursor + i;
                let hop_idx = frame_idx / meter.hop_frames;
                let t = frame_idx as f64 / f64::from(SR);
                let amp = match hop_idx {
                    0..=350 => 0.92,
                    351..=720 => 0.0,
                    721..=980 => 1.5e-4,
                    981..=1_420 => 0.85,
                    1_421..=1_820 => 0.0,
                    1_821..=2_150 => 0.45,
                    _ => 0.0,
                };
                let l = (amp * (std::f64::consts::TAU * 997.0 * t).sin()) as f32;
                let r = (amp * 0.75 * (std::f64::consts::TAU * 440.0 * t).cos()) as f32;
                scratch.push(l);
                scratch.push(r);
            }
            cursor += frames;

            meter.process_stereo(&scratch);
            if meter.hops_since_reanchor < prev_hops_since_reanchor {
                saw_reanchor_wrap = true;
            }
            prev_hops_since_reanchor = meter.hops_since_reanchor;

            let (exact_m_sum, exact_s_sum, exact_m_lufs, exact_s_lufs) = naive_exact_lufs(&meter);
            let snap = meter.snapshot(None);

            assert!(
                (meter.momentary_sum - exact_m_sum).abs() <= 1e-11,
                "cursor={cursor}: momentary_sum={} vs exact={exact_m_sum}",
                meter.momentary_sum
            );
            assert!(
                (meter.short_term_sum - exact_s_sum).abs() <= 1e-11,
                "cursor={cursor}: short_term_sum={} vs exact={exact_s_sum}",
                meter.short_term_sum
            );
            assert!(
                (snap.momentary_lufs - exact_m_lufs).abs() <= 1e-4,
                "cursor={cursor}: momentary_lufs={} vs exact={exact_m_lufs}",
                snap.momentary_lufs
            );
            assert!(
                (snap.short_term_lufs - exact_s_lufs).abs() <= 1e-4,
                "cursor={cursor}: short_term_lufs={} vs exact={exact_s_lufs}",
                snap.short_term_lufs
            );
        }

        assert!(saw_reanchor_wrap, "1024-hop reanchor did not trigger");
        let final_snap = meter.snapshot(None);
        assert_eq!(final_snap.momentary_lufs, SILENCE_DB);
        assert_eq!(final_snap.short_term_lufs, SILENCE_DB);

        meter.reset();
        assert_eq!(meter.momentary_sum, 0.0);
        assert_eq!(meter.short_term_sum, 0.0);
        assert_eq!(meter.hops_since_reanchor, 0);
    }
}
