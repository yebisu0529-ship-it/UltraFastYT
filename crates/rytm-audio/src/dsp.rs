//! Audiophile DSP chain for `rytm-audio` (inspired by `camilladsp`, `libbs2b`,
//! and ITU-R BS.1770-4).
//!
//! Implements, in order (unless `enabled == false` or `pure_direct == true`,
//! in which case the signal passes through bit-identically):
//! 1. Loudness normalization toward −14 LUFS: static ReplayGain-style gain when
//!    per-track YouTube loudness metadata (`trackAbsoluteLoudnessLkfs`) is
//!    known, falling back to an ITU-R BS.1770-4 K-weighted stereo-linked RMS
//!    envelope follower.
//! 2. Auto-Headroom preamp attenuating positive EQ/shelf boosts to prevent
//!    internal overload.
//! 3. A 10-band `f64` stereo peaking EQ (RBJ Audio EQ Cookbook biquads) driven
//!    by [`rytm_core::EQ_FREQUENCIES_HZ`], updated click-free without state reset.
//! 4. An `f64` bass-boost low-shelf "warmth" stage.
//! 5. Complementary Bauer `bs2b` headphone crossfeed (`off`, `default`, `cmoy`,
//!    `jmeier`) with zero mono tonal coloration.
//! 6. A stereo-linked 4x Catmull-Rom block-lookahead True-Peak limiter pinned to
//!    −1.0 dBTP (plus `tanh` soft-clipping safety when disabled).

use rytm_core::{EqSettings, EQ_FREQUENCIES_HZ};

/// Quality factor for the peaking EQ bands (Audio EQ Cookbook recommends 1.0-1.2
/// for graphic EQ stages).
const PEAKING_Q: f64 = 1.1;

/// Corner frequency of the bass-boost low shelf. Frequencies well below this are
/// lifted by the full `bass_boost` amount.
const BASS_SHELF_HZ: f64 = 80.0;

/// Target integrated loudness (−14 LUFS).
const TARGET_LUFS: f64 = -14.0;

/// RMS target matching −14 LUFS (`10^(-14/20)`).
const TARGET_RMS: f64 = 0.199_526_231_496_887_97;

/// Authority limits of the loudness normalizer (±12 dB), so silence is never
/// blown up and quiet passages are not crushed.
const GAIN_MIN: f64 = 0.25;
const GAIN_MAX: f64 = 4.0;

/// Time constant of the symmetric K-weighted RMS window feeding the fallback normalizer.
const RMS_WINDOW_TAU_SECS: f64 = 0.050;
/// Gain-riding smoothing: fast up on attacks, slow back down.
const GAIN_ATTACK_TAU_SECS: f64 = 0.010;
const GAIN_RELEASE_TAU_SECS: f64 = 0.050;

/// Threshold above which the soft safety limiter engages.
const LIMITER_KNEE: f64 = 0.95;

/// True-peak ceiling (−1.0 dBTP = `10^(-1/20)`).
const TRUE_PEAK_CEILING: f64 = 0.891_250_938_133_745_6;

/// Intra-block lookahead frames for the True-Peak limiter (~1 ms at 48 kHz).
const TRUE_PEAK_LOOKAHEAD: usize = 48;

/// Release time constant for the True-Peak limiter gain recovery (60 ms).
const TRUE_PEAK_RELEASE_TAU_SECS: f64 = 0.060;

/// Smallest RMS the normalizer will react to.
const RMS_FLOOR: f64 = 1e-6;

/// Coefficients of a normalized (a0 == 1.0) digital biquad filter.
#[derive(Debug, Clone, Copy, PartialEq)]
struct BiquadCoeffs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl BiquadCoeffs {
    /// Pass-through filter (no coloration).
    const IDENTITY: BiquadCoeffs = BiquadCoeffs {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    /// RBJ Audio EQ Cookbook "peaking EQ" coefficients.
    fn peaking(f0: f64, gain_db: f64, q: f64, sample_rate: f64) -> BiquadCoeffs {
        if gain_db.abs() < 1e-6 {
            return BiquadCoeffs::IDENTITY;
        }
        let a = 10f64.powf(gain_db / 40.0);
        let w0 = std::f64::consts::TAU * f0 / sample_rate;
        let cw = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let denom = 1.0 + alpha / a;
        BiquadCoeffs {
            b0: (1.0 + alpha * a) / denom,
            b1: (-2.0 * cw) / denom,
            b2: (1.0 - alpha * a) / denom,
            a1: (-2.0 * cw) / denom,
            a2: (1.0 - alpha / a) / denom,
        }
    }

    /// RBJ Audio EQ Cookbook "low shelf" coefficients (shelf slope S = 1).
    fn low_shelf(f0: f64, gain_db: f64, sample_rate: f64) -> BiquadCoeffs {
        if gain_db.abs() < 1e-6 {
            return BiquadCoeffs::IDENTITY;
        }
        let a = 10f64.powf(gain_db / 40.0);
        let w0 = std::f64::consts::TAU * f0 / sample_rate;
        let cw = w0.cos();
        // Cookbook shelf with slope S = 1 collapses to alpha = sin(w0)/2 * sqrt(2).
        let alpha = w0.sin() / 2.0 * std::f64::consts::SQRT_2;
        let sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        let denom = (a + 1.0) + (a - 1.0) * cw + sqrt_a_alpha;
        BiquadCoeffs {
            b0: (a * ((a + 1.0) - (a - 1.0) * cw + sqrt_a_alpha)) / denom,
            b1: (2.0 * a * ((a - 1.0) - (a + 1.0) * cw)) / denom,
            b2: (a * ((a + 1.0) - (a - 1.0) * cw - sqrt_a_alpha)) / denom,
            a1: (-2.0 * ((a - 1.0) + (a + 1.0) * cw)) / denom,
            a2: ((a + 1.0) + (a - 1.0) * cw - sqrt_a_alpha) / denom,
        }
    }

    /// ITU-R BS.1770-4 Stage 1 acoustic-head high-shelf filter for arbitrary `sample_rate`.
    fn k_weight_shelf(sample_rate: f64) -> BiquadCoeffs {
        const F0: f64 = 1681.974_450_955_533;
        const GAIN_DB: f64 = 3.999_843_853_973_347;
        const Q: f64 = 0.707_175_236_955_419_6;
        let k = (std::f64::consts::PI * F0 / sample_rate).tan();
        let vh = 10f64.powf(GAIN_DB / 20.0);
        let vb = vh.powf(0.499_666_774_154_541_6);
        let a0 = 1.0 + k / Q + k * k;
        BiquadCoeffs {
            b0: (vh + vb * k / Q + k * k) / a0,
            b1: 2.0 * (k * k - vh) / a0,
            b2: (vh - vb * k / Q + k * k) / a0,
            a1: 2.0 * (k * k - 1.0) / a0,
            a2: (1.0 - k / Q + k * k) / a0,
        }
    }

    /// ITU-R BS.1770-4 Stage 2 RLB high-pass filter for arbitrary `sample_rate`.
    fn k_weight_high_pass(sample_rate: f64) -> BiquadCoeffs {
        const F0: f64 = 38.135_470_876_024_44;
        const Q: f64 = 0.500_327_037_323_877_3;
        let k = (std::f64::consts::PI * F0 / sample_rate).tan();
        let a0 = 1.0 + k / Q + k * k;
        BiquadCoeffs {
            b0: 1.0 / a0,
            b1: -2.0 / a0,
            b2: 1.0 / a0,
            a1: 2.0 * (k * k - 1.0) / a0,
            a2: (1.0 - k / Q + k * k) / a0,
        }
    }
}

/// A single biquad section (RBJ Audio EQ Cookbook, direct form I) with per-channel
/// state, kept in `f64` for numerical stability of low-frequency sections.
#[derive(Debug, Clone)]
pub struct BiquadFilter {
    coeffs: BiquadCoeffs,
    x1: f64,
    x2: f64,
    y1: f64,
    y2: f64,
}

impl Default for BiquadFilter {
    fn default() -> Self {
        Self::identity()
    }
}

impl BiquadFilter {
    /// A pass-through filter.
    pub fn identity() -> Self {
        BiquadFilter {
            coeffs: BiquadCoeffs::IDENTITY,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    /// Configure as a peaking EQ at `f0` Hz with `gain_db` (resetting state).
    pub fn set_peaking(&mut self, f0: f64, gain_db: f64, sample_rate: f64) {
        self.update_peaking(f0, gain_db, sample_rate);
        self.reset();
    }

    /// Update peaking EQ coefficients live without clearing filter delay state (click-free).
    pub fn update_peaking(&mut self, f0: f64, gain_db: f64, sample_rate: f64) {
        self.coeffs = BiquadCoeffs::peaking(f0, gain_db, PEAKING_Q, sample_rate);
    }

    /// Configure as a low shelf at `f0` Hz with `gain_db` (resetting state).
    pub fn set_low_shelf(&mut self, f0: f64, gain_db: f64, sample_rate: f64) {
        self.update_low_shelf(f0, gain_db, sample_rate);
        self.reset();
    }

    /// Update low-shelf coefficients live without clearing filter delay state (click-free).
    pub fn update_low_shelf(&mut self, f0: f64, gain_db: f64, sample_rate: f64) {
        self.coeffs = BiquadCoeffs::low_shelf(f0, gain_db, sample_rate);
    }

    /// Clear filter state (on seek / restart).
    pub fn reset(&mut self) {
        self.x1 = 0.0;
        self.x2 = 0.0;
        self.y1 = 0.0;
        self.y2 = 0.0;
    }

    /// Process one `f64` sample in place without intermediate `f32` quantization.
    #[inline]
    pub fn process_f64(&mut self, xf: f64) -> f64 {
        let b = &self.coeffs;
        let y = b.b0 * xf + b.b1 * self.x1 + b.b2 * self.x2 - b.a1 * self.y1 - b.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = xf;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }

    /// Process one `f32` sample, returning the filtered value.
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        self.process_f64(x as f64) as f32
    }
}

/// Two-stage ITU-R BS.1770-4 K-weighting filter for one channel.
#[derive(Debug, Clone)]
struct KWeighting {
    shelf: BiquadFilter,
    high_pass: BiquadFilter,
}

impl KWeighting {
    fn new(sample_rate: f64) -> Self {
        KWeighting {
            shelf: BiquadFilter {
                coeffs: BiquadCoeffs::k_weight_shelf(sample_rate),
                ..BiquadFilter::identity()
            },
            high_pass: BiquadFilter {
                coeffs: BiquadCoeffs::k_weight_high_pass(sample_rate),
                ..BiquadFilter::identity()
            },
        }
    }

    fn reset(&mut self) {
        self.shelf.reset();
        self.high_pass.reset();
    }

    #[inline]
    fn process(&mut self, x: f64) -> f64 {
        let mid = self.shelf.process_f64(x);
        self.high_pass.process_f64(mid)
    }
}

/// Headphone crossfeed curve preset (`libbs2b` profiles).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CrossfeedMode {
    Off,
    Default,
    Cmoy,
    JMeier,
}

impl CrossfeedMode {
    fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "default" | "bs2b" | "on" => Self::Default,
            "cmoy" => Self::Cmoy,
            "jmeier" | "meier" => Self::JMeier,
            _ => Self::Off,
        }
    }

    fn params(self) -> Option<(f64, f64)> {
        match self {
            Self::Off => None,
            Self::Default => Some((700.0, 4.5)),
            Self::Cmoy => Some((700.0, 6.0)),
            Self::JMeier => Some((650.0, 9.5)),
        }
    }
}

/// Complementary Bauer stereophonic-to-binaural (`bs2b`) headphone crossfeed.
///
/// Direct + crossfeed transfer functions satisfy `D(w) + X(w) == 1` identically,
/// yielding zero tonal coloration on centered / mono signals while warming
/// hard-panned stereo below `fcut`.
#[derive(Debug, Clone)]
struct Bs2bCrossfeed {
    mode: CrossfeedMode,
    x: f64,
    direct_lp_weight: f64,
    cross_lp_weight: f64,
    lp_l: f64,
    lp_r: f64,
}

impl Bs2bCrossfeed {
    fn new(sample_rate: f64, mode: CrossfeedMode) -> Self {
        let mut out = Bs2bCrossfeed {
            mode,
            x: 0.0,
            direct_lp_weight: 0.0,
            cross_lp_weight: 0.0,
            lp_l: 0.0,
            lp_r: 0.0,
        };
        out.set_mode(sample_rate, mode);
        out
    }

    fn set_mode(&mut self, sample_rate: f64, mode: CrossfeedMode) {
        self.mode = mode;
        if let Some((fcut, feed_db)) = mode.params() {
            self.x = (-std::f64::consts::TAU * fcut / sample_rate).exp();
            let k = 10f64.powf(-feed_db / 20.0);
            let s = 1.0 / (1.0 + k);
            self.direct_lp_weight = 1.0 - s;
            self.cross_lp_weight = s * k;
        } else {
            self.x = 0.0;
            self.direct_lp_weight = 0.0;
            self.cross_lp_weight = 0.0;
        }
    }

    fn reset(&mut self) {
        self.lp_l = 0.0;
        self.lp_r = 0.0;
    }

    #[inline]
    fn process_stereo(&mut self, l: f64, r: f64) -> (f64, f64) {
        if self.mode == CrossfeedMode::Off {
            return (l, r);
        }
        let one_minus_x = 1.0 - self.x;
        self.lp_l = one_minus_x * l + self.x * self.lp_l;
        self.lp_r = one_minus_x * r + self.x * self.lp_r;
        let out_l = l - self.direct_lp_weight * self.lp_l + self.cross_lp_weight * self.lp_r;
        let out_r = r - self.direct_lp_weight * self.lp_r + self.cross_lp_weight * self.lp_l;
        (out_l, out_r)
    }
}

/// Catmull-Rom cubic interpolation used to estimate 4x oversampled intersample peaks.
#[inline]
fn catmull_rom(y0: f64, y1: f64, y2: f64, y3: f64, t: f64) -> f64 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * y1)
        + (-y0 + y2) * t
        + (2.0 * y0 - 5.0 * y1 + 4.0 * y2 - y3) * t2
        + (-y0 + 3.0 * y1 - 3.0 * y2 + y3) * t3)
}

/// Stereo-linked block-lookahead True-Peak limiter pinned to −1.0 dBTP.
#[derive(Debug, Clone)]
struct TruePeakLimiter {
    hist: [[f64; 3]; 2],
    gain_env: f64,
    release_coef: f64,
    peak_scratch: Vec<f64>,
}

impl TruePeakLimiter {
    fn new(sample_rate: f64) -> Self {
        TruePeakLimiter {
            hist: [[0.0; 3]; 2],
            gain_env: 1.0,
            release_coef: smoothing_coef(TRUE_PEAK_RELEASE_TAU_SECS, sample_rate),
            peak_scratch: Vec::new(),
        }
    }

    fn reset(&mut self) {
        self.hist = [[0.0; 3]; 2];
        self.gain_env = 1.0;
    }

    #[inline]
    fn channel_true_peak(hist: &mut [f64; 3], x: f64) -> f64 {
        let y0 = hist[0];
        let y1 = hist[1];
        let y2 = hist[2];
        let y3 = x;
        let mut peak = x.abs().max(y1.abs()).max(y2.abs());
        for t in [0.25, 0.50, 0.75] {
            peak = peak.max(catmull_rom(y0, y1, y2, y3, t).abs());
        }
        hist[0] = y1;
        hist[1] = y2;
        hist[2] = y3;
        peak
    }

    /// Apply −1.0 dBTP true-peak limiting across an interleaved stereo buffer.
    fn process_stereo_f64(&mut self, work: &mut [f64]) {
        let frames = work.len() / 2;
        if frames == 0 {
            return;
        }
        self.peak_scratch.clear();
        self.peak_scratch.reserve(frames);
        for f in 0..frames {
            let lp = Self::channel_true_peak(&mut self.hist[0], work[f * 2]);
            let rp = Self::channel_true_peak(&mut self.hist[1], work[f * 2 + 1]);
            self.peak_scratch.push(lp.max(rp));
        }

        for f in 0..frames {
            let end = (f + TRUE_PEAK_LOOKAHEAD).min(frames);
            let mut max_tp = 0.0_f64;
            for &p in &self.peak_scratch[f..end] {
                if p > max_tp {
                    max_tp = p;
                }
            }
            let target_gain = if max_tp > TRUE_PEAK_CEILING {
                TRUE_PEAK_CEILING / max_tp
            } else {
                1.0
            };
            if target_gain < self.gain_env {
                // Smooth linear ramp down over the lookahead distance to catch the peak cleanly.
                let ramp = ((target_gain - self.gain_env) * 0.25).min(-1e-6);
                self.gain_env = (self.gain_env + ramp).max(target_gain);
            } else {
                self.gain_env += self.release_coef * (1.0 - self.gain_env);
            }
            // Guarantee the immediate frame never exceeds the true-peak ceiling.
            let cur_tp = self.peak_scratch[f];
            let frame_gain = if cur_tp * self.gain_env > TRUE_PEAK_CEILING {
                let capped = TRUE_PEAK_CEILING / cur_tp;
                self.gain_env = self.gain_env.min(capped);
                capped
            } else {
                self.gain_env
            };
            work[f * 2] = (work[f * 2] * frame_gain).clamp(-1.0, 1.0);
            work[f * 2 + 1] = (work[f * 2 + 1] * frame_gain).clamp(-1.0, 1.0);
        }
    }
}

/// Soft-clipping limiter: transparent below [`LIMITER_KNEE`], asymptotically
/// bounded to ±1.0 above it. Never exceeds `[-1.0, 1.0]` for any finite input.
#[inline]
fn soft_clip(x: f64) -> f64 {
    let ax = x.abs();
    if ax <= LIMITER_KNEE {
        return x;
    }
    let u = (ax - LIMITER_KNEE) / (1.0 - LIMITER_KNEE);
    let shaped = LIMITER_KNEE + (1.0 - LIMITER_KNEE) * u.tanh();
    if x < 0.0 {
        -shaped
    } else {
        shaped
    }
}

/// One-pole smoothing coefficient for an envelope with time constant `tau`.
#[inline]
fn smoothing_coef(tau_secs: f64, sample_rate: f64) -> f64 {
    1.0 - (-1.0 / (tau_secs * sample_rate)).exp()
}

/// Compute linear Auto-Headroom attenuation compensating for positive EQ/shelf boosts.
fn compute_auto_headroom_gain(bands_db: &[f32; 10], bass_boost: f32) -> f64 {
    let max_band = bands_db.iter().copied().fold(0.0_f32, f32::max);
    let total_pos_db = max_band.max(0.0) + bass_boost.max(0.0);
    if total_pos_db <= 0.1 {
        1.0
    } else {
        10f64.powf(-f64::from(total_pos_db).min(24.0) / 20.0)
    }
}

/// The complete audiophile stereo DSP chain.
#[derive(Debug, Clone)]
pub struct EqProcessor {
    sample_rate: f64,
    // 10 peaking bands, one filter per channel.
    bands: [Vec<BiquadFilter>; 2],
    // Bass-boost low shelf, one filter per channel.
    shelf: [BiquadFilter; 2],
    // ITU-R BS.1770-4 K-weighting pre-filters feeding fallback dynamic loudness.
    k_weight: [KWeighting; 2],
    // Bauer headphone crossfeed.
    crossfeed: Bs2bCrossfeed,
    // 4x oversampled True-Peak limiter (-1.0 dBTP).
    limiter: TruePeakLimiter,
    // Snapshot of the active configuration.
    enabled: bool,
    pure_direct: bool,
    bands_db: [f32; 10],
    bass_boost: f32,
    loudness_norm: bool,
    auto_headroom: bool,
    auto_headroom_gain: f64,
    true_peak_limiter: bool,
    crossfeed_raw: String,
    // Optional per-track YouTube metadata loudness (`trackAbsoluteLoudnessLkfs`).
    track_loudness_lkfs: Option<f32>,
    // Fallback K-weighted stereo-linked RMS envelope state.
    rms_window: f64,
    gain_attack: f64,
    gain_release: f64,
    rms_env: f64,
    gain_env: f64,
    // Reusable scratch buffer to avoid heap allocation inside the audio callback.
    work_f64: Vec<f64>,
}

impl EqProcessor {
    /// Create a chain for `sample_rate` Hz output.
    pub fn new(sample_rate: u32) -> Self {
        let sr = f64::from(sample_rate.max(8_000));
        let mut proc = EqProcessor {
            sample_rate: sr,
            bands: [
                (0..EQ_FREQUENCIES_HZ.len()).map(|_| BiquadFilter::identity()).collect(),
                (0..EQ_FREQUENCIES_HZ.len()).map(|_| BiquadFilter::identity()).collect(),
            ],
            shelf: [BiquadFilter::identity(), BiquadFilter::identity()],
            k_weight: [KWeighting::new(sr), KWeighting::new(sr)],
            crossfeed: Bs2bCrossfeed::new(sr, CrossfeedMode::Off),
            limiter: TruePeakLimiter::new(sr),
            enabled: false,
            pure_direct: false,
            bands_db: [0.0; 10],
            bass_boost: 0.0,
            loudness_norm: false,
            auto_headroom: true,
            auto_headroom_gain: 1.0,
            true_peak_limiter: true,
            crossfeed_raw: "off".to_string(),
            track_loudness_lkfs: None,
            rms_window: smoothing_coef(RMS_WINDOW_TAU_SECS, sr),
            gain_attack: smoothing_coef(GAIN_ATTACK_TAU_SECS, sr),
            gain_release: smoothing_coef(GAIN_RELEASE_TAU_SECS, sr),
            rms_env: 0.0,
            gain_env: 1.0,
            work_f64: Vec::new(),
        };
        proc.apply_settings(&EqSettings::default());
        proc
    }

    /// Supply static per-track loudness in LKFS (typically YouTube's
    /// `trackAbsoluteLoudnessLkfs`) so normalization uses static ReplayGain math
    /// instead of dynamic gain riding. Pass `None` when unknown.
    pub fn set_track_loudness_lkfs(&mut self, lkfs: Option<f32>) {
        self.track_loudness_lkfs = lkfs.filter(|v| v.is_finite());
    }

    /// Push new user settings; biquad coefficients update click-free without
    /// wiping active filter states.
    pub fn apply_settings(&mut self, eq: &EqSettings) {
        let bands_changed = self.bands_db != eq.bands_db;
        let bass_changed = self.bass_boost != eq.bass_boost;
        let crossfeed_changed = self.crossfeed_raw != eq.crossfeed;

        self.enabled = eq.enabled;
        self.pure_direct = eq.pure_direct;
        self.loudness_norm = eq.loudness_norm;
        self.auto_headroom = eq.auto_headroom;
        self.true_peak_limiter = eq.true_peak_limiter;

        if bands_changed {
            self.bands_db = eq.bands_db;
            let sr = self.sample_rate;
            for filters in self.bands.iter_mut() {
                for (filter, (freq, gain)) in filters
                    .iter_mut()
                    .zip(EQ_FREQUENCIES_HZ.iter().zip(eq.bands_db.iter()))
                {
                    filter.update_peaking(f64::from(*freq), f64::from(*gain), sr);
                }
            }
        }
        if bass_changed {
            self.bass_boost = eq.bass_boost;
            let sr = self.sample_rate;
            for shelf in self.shelf.iter_mut() {
                shelf.update_low_shelf(BASS_SHELF_HZ, f64::from(eq.bass_boost), sr);
            }
        }
        if bands_changed || bass_changed {
            self.auto_headroom_gain = compute_auto_headroom_gain(&self.bands_db, self.bass_boost);
        }
        if crossfeed_changed {
            self.crossfeed_raw = eq.crossfeed.clone();
            self.crossfeed.set_mode(self.sample_rate, CrossfeedMode::parse(&eq.crossfeed));
        }
    }

    /// True when the whole chain is a bit-exact pass-through (`!enabled` or `pure_direct`).
    pub fn is_bypassed(&self) -> bool {
        !self.enabled || self.pure_direct
    }

    /// Clear envelope and filter state (seek / restart / track stop).
    pub fn reset_state(&mut self) {
        for ch in 0..2 {
            for filter in self.bands[ch].iter_mut() {
                filter.reset();
            }
            self.shelf[ch].reset();
            self.k_weight[ch].reset();
        }
        self.crossfeed.reset();
        self.limiter.reset();
        self.rms_env = 0.0;
        self.gain_env = 1.0;
    }

    /// Process an interleaved stereo buffer in place.
    pub fn process(&mut self, interleaved: &mut [f32]) {
        if self.is_bypassed() {
            return;
        }
        let frames = interleaved.len() / 2;
        if frames == 0 {
            return;
        }

        let static_loudness_gain = if self.loudness_norm {
            self.track_loudness_lkfs.map(|lkfs| {
                10f64
                    .powf((TARGET_LUFS - f64::from(lkfs)) / 20.0)
                    .clamp(GAIN_MIN, GAIN_MAX)
            })
        } else {
            None
        };
        let headroom = if self.auto_headroom { self.auto_headroom_gain } else { 1.0 };

        self.work_f64.clear();
        self.work_f64.reserve(frames * 2);

        for f in 0..frames {
            let mut l = interleaved[f * 2] as f64;
            let mut r = interleaved[f * 2 + 1] as f64;

            // 1. Loudness normalization toward −14 LUFS.
            if self.loudness_norm {
                let g = if let Some(static_g) = static_loudness_gain {
                    static_g
                } else {
                    let kl = self.k_weight[0].process(l);
                    let kr = self.k_weight[1].process(r);
                    let p = 0.5 * (kl * kl + kr * kr);
                    self.rms_env += self.rms_window * (p - self.rms_env);
                    let target_gain =
                        (TARGET_RMS / self.rms_env.max(RMS_FLOOR).sqrt()).clamp(GAIN_MIN, GAIN_MAX);
                    let gcoef =
                        if target_gain > self.gain_env { self.gain_attack } else { self.gain_release };
                    self.gain_env += gcoef * (target_gain - self.gain_env);
                    self.gain_env
                };
                l *= g;
                r *= g;
            }

            // 2. Auto-Headroom preamp + 10-band f64 peaking EQ + Bass shelf.
            l *= headroom;
            r *= headroom;
            for filter in self.bands[0].iter_mut() {
                l = filter.process_f64(l);
            }
            for filter in self.bands[1].iter_mut() {
                r = filter.process_f64(r);
            }
            l = self.shelf[0].process_f64(l);
            r = self.shelf[1].process_f64(r);

            // 3. Bauer headphone crossfeed.
            let (cl, cr) = self.crossfeed.process_stereo(l, r);
            self.work_f64.push(cl);
            self.work_f64.push(cr);
        }

        // 4. Stereo-linked 4x True-Peak limiter (-1.0 dBTP) or soft safety clip.
        if self.true_peak_limiter {
            self.limiter.process_stereo_f64(&mut self.work_f64);
            for i in 0..frames * 2 {
                interleaved[i] = self.work_f64[i] as f32;
            }
        } else {
            for i in 0..frames * 2 {
                interleaved[i] = soft_clip(self.work_f64[i]) as f32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 48_000;

    fn settings(bands: [f32; 10], bass: f32, loudness: bool) -> EqSettings {
        EqSettings {
            enabled: true,
            preset: "test".into(),
            bands_db: bands,
            loudness_norm: loudness,
            crossfade_secs: 0.0,
            bass_boost: bass,
            pure_direct: false,
            true_peak_limiter: false,
            auto_headroom: false,
            crossfeed: "off".into(),
        }
    }

    /// Interleaved-stereo sine (L == R), the layout `EqProcessor` consumes.
    fn sine(freq: f32, amp: f32, secs: f32, sr: u32) -> Vec<f32> {
        let n = (sr as f32 * secs) as usize;
        let mut out = Vec::with_capacity(n * 2);
        for i in 0..n {
            let v = (2.0 * std::f32::consts::PI * freq * (i as f32) / sr as f32).sin() * amp;
            out.push(v);
            out.push(v);
        }
        out
    }

    /// Mono sine for single-filter (non-interleaved) tests.
    fn sine_mono(freq: f32, amp: f32, secs: f32, sr: u32) -> Vec<f32> {
        let n = (sr as f32 * secs) as usize;
        (0..n)
            .map(|i| (2.0 * std::f32::consts::PI * freq * (i as f32) / sr as f32).sin() * amp)
            .collect()
    }

    /// Feed a signal to the processor and return the RMS of the tail (post-transient).
    fn processed_rms(proc: &mut EqProcessor, input: &[f32]) -> f64 {
        let mut buf = input.to_vec();
        proc.process(&mut buf);
        let tail = &buf[buf.len() / 2..];
        (tail.iter().map(|s| (*s as f64) * (*s as f64)).sum::<f64>() / tail.len() as f64).sqrt()
    }

    #[test]
    fn identity_chain_is_transparent() {
        let mut proc = EqProcessor::new(SR);
        proc.apply_settings(&settings([0.0; 10], 0.0, false));
        assert!(!proc.is_bypassed());
        let input = sine(997.0, 0.5, 0.25, SR);
        let mut out = input.clone();
        proc.process(&mut out);
        for (a, b) in input.iter().zip(out.iter()) {
            assert!((a - b).abs() < 1e-5, "bypassed chain altered the signal: {a} vs {b}");
        }
    }

    #[test]
    fn peaking_boost_raises_target_band_energy() {
        // +9 dB at band 5 (1 kHz) should roughly triple the RMS of a 1 kHz sine.
        let mut bands = [0.0_f32; 10];
        bands[5] = 9.0;
        let mut boosted = EqProcessor::new(SR);
        boosted.apply_settings(&settings(bands, 0.0, false));

        // Amp 0.3 keeps the boosted peak (0.3 * 2.818 = 0.85) below the limiter
        // knee so the analytic gain is measurable.
        let input = sine(1000.0, 0.3, 0.5, SR);
        let mut flat = EqProcessor::new(SR);
        flat.apply_settings(&settings([0.0; 10], 0.0, false));
        let rms_flat = processed_rms(&mut flat, &input);
        let rms_boosted = processed_rms(&mut boosted, &input);

        let ratio = rms_boosted / rms_flat;
        let expected = 10f64.powf(9.0 / 20.0);
        assert!(
            (ratio - expected).abs() / expected < 0.05,
            "boost ratio {ratio} != expected {expected}"
        );
    }

    #[test]
    fn peaking_cut_lowered_energy_and_boost_does_not_clip() {
        // A hard clipping limiter must keep a heavily boosted signal inside bounds.
        let mut bands = [0.0_f32; 10];
        for (i, b) in bands.iter_mut().enumerate() {
            if i >= 3 {
                *b = 18.0;
            }
        }
        let mut proc = EqProcessor::new(SR);
        proc.apply_settings(&settings(bands, 12.0, false));
        let input = sine(2500.0, 0.9, 0.3, SR);
        let mut out = input.clone();
        proc.process(&mut out);
        for s in &out {
            assert!((-1.0..=1.0).contains(s), "sample {s} outside [-1, 1]");
        }
        // And a large cut at its own band center really cuts.
        let mut cut_bands = [0.0_f32; 10];
        cut_bands[5] = -12.0;
        let mut cut = EqProcessor::new(SR);
        cut.apply_settings(&settings(cut_bands, 0.0, false));
        let mut flat = EqProcessor::new(SR);
        flat.apply_settings(&settings([0.0; 10], 0.0, false));
        let input = sine(1000.0, 0.4, 0.5, SR);
        let rms_flat = processed_rms(&mut flat, &input);
        let rms_cut = processed_rms(&mut cut, &input);
        assert!(rms_cut < rms_flat * 0.5, "cut ratio too high: {rms_cut} vs {rms_flat}");
    }

    #[test]
    fn soft_limiter_bounds_extreme_inputs() {
        let mut proc = EqProcessor::new(SR);
        proc.apply_settings(&settings([0.0; 10], 0.0, false));
        let mut extreme: Vec<f32> = Vec::new();
        for amp in [-32768.0_f32, 32768.0, -1e9, 1e9, -2.5, 2.5] {
            for _ in 0..64 {
                extreme.push(amp);
            }
        }
        let mut out = extreme.clone();
        proc.process(&mut out);
        for s in &out {
            assert!((-1.0..=1.0).contains(s), "limiter leaked {s}");
        }
        // Soft knee keeps moderate values untouched.
        let mut mid = vec![0.5_f32; 256];
        proc.process(&mut mid);
        assert!((mid[128] - 0.5).abs() < 1e-5, "limiter engaged below knee: {}", mid[128]);
    }

    #[test]
    fn loudness_norm_pulls_quiet_and_loud_toward_target() {
        let target = TARGET_RMS;
        let mut quiet = EqProcessor::new(SR);
        quiet.apply_settings(&settings([0.0; 10], 0.0, true));
        let mut loud = EqProcessor::new(SR);
        loud.apply_settings(&settings([0.0; 10], 0.0, true));

        // Amplitudes chosen inside the ±12 dB authority window. For a sine the
        // RMS envelope converges to amp/sqrt(2), so quiet=0.08 -> gain 3.5, loud=0.8 -> gain 0.35.
        let quiet_out = processed_rms(&mut quiet, &sine(440.0, 0.08, 1.0, SR));
        let loud_out = processed_rms(&mut loud, &sine(440.0, 0.8, 1.0, SR));

        for (name, rms) in [("quiet", quiet_out), ("loud", loud_out)] {
            let err = (rms - target).abs() / target;
            assert!(err < 0.10, "{name} loudness off target: rms={rms} target={target}");
        }
    }

    #[test]
    fn bass_boost_lifts_low_frequencies() {
        let mut boosted = EqProcessor::new(SR);
        boosted.apply_settings(&settings([0.0; 10], 8.0, false));
        let mut flat = EqProcessor::new(SR);
        flat.apply_settings(&settings([0.0; 10], 0.0, false));

        // 25 Hz sits well inside the 80 Hz shelf pass band, so the shelf delivers
        // its full boost there.
        let input = sine(25.0, 0.4, 0.75, SR);
        let rms_flat = processed_rms(&mut flat, &input);
        let rms_boosted = processed_rms(&mut boosted, &input);
        let ratio = rms_boosted / rms_flat;
        let expected = 10f64.powf(8.0 / 20.0);
        assert!(
            (ratio - expected).abs() / expected < 0.10,
            "shelf ratio {ratio} != expected {expected}"
        );
    }

    #[test]
    fn bypassed_chain_is_identity() {
        let mut eq = EqSettings::default();
        eq.enabled = false;
        eq.bands_db[0] = 12.0;
        let mut proc = EqProcessor::new(SR);
        proc.apply_settings(&eq);
        assert!(proc.is_bypassed());
        let mut out = vec![0.3_f32, -0.7, 1.5, -1.5, 0.0];
        let input = out.clone();
        proc.process(&mut out);
        assert_eq!(input, out);
    }

    #[test]
    fn biquad_peaking_matches_analytic_gain() {
        // Feed a mono sine at the band center and compare gain.
        let mut filter = BiquadFilter::identity();
        filter.set_peaking(1000.0, 6.0, SR as f64);
        let input = sine_mono(1000.0, 0.5, 0.3, SR);
        let mut out = Vec::with_capacity(input.len());
        for s in input {
            out.push(filter.process(s));
        }
        let tail = &out[out.len() / 2..];
        let rms_out = (tail.iter().map(|s| (*s as f64) * (*s as f64)).sum::<f64>() / tail.len() as f64).sqrt();
        // RMS of a sine is amp / sqrt(2); the biquad alone must deliver the
        // full analytic boost (|H(f0)| = 10^(gain_db/20)).
        let expected = 0.5_f64 * 10f64.powf(6.0 / 20.0) / std::f64::consts::SQRT_2;
        assert!((rms_out - expected).abs() / expected < 0.05, "gain {rms_out} vs {expected}");
    }

    #[test]
    fn pure_direct_is_bit_transparent() {
        let mut eq = settings([9.0; 10], 8.0, true);
        eq.pure_direct = true;
        eq.true_peak_limiter = true;
        eq.crossfeed = "default".into();
        let mut proc = EqProcessor::new(SR);
        proc.set_track_loudness_lkfs(Some(-6.0));
        proc.apply_settings(&eq);
        assert!(proc.is_bypassed());
        let input = vec![0.42_f32, -0.17, 1.25, -1.25, 0.0, 0.99];
        let mut out = input.clone();
        proc.process(&mut out);
        assert_eq!(out, input);
    }

    #[test]
    fn auto_headroom_prevents_eq_overload() {
        let mut eq = settings([0.0; 10], 0.0, false);
        eq.bands_db[5] = 9.0;
        eq.auto_headroom = true;
        let mut proc = EqProcessor::new(SR);
        proc.apply_settings(&eq);
        let input = sine(1000.0, 0.8, 0.25, SR);
        let rms = processed_rms(&mut proc, &input);
        let input_rms = 0.8_f64 / std::f64::consts::SQRT_2;
        assert!(
            (rms - input_rms).abs() / input_rms < 0.05,
            "auto-headroom failed to match boosted gain at band center: {rms} vs {input_rms}"
        );
    }

    #[test]
    fn static_track_loudness_lkfs_applies_exact_gain_without_pumping() {
        let mut eq = settings([0.0; 10], 0.0, true);
        let mut proc = EqProcessor::new(SR);
        proc.set_track_loudness_lkfs(Some(-8.0));
        proc.apply_settings(&eq);
        // −14 − (−8) = −6 dB static attenuation across every frame.
        let expected_gain = 10f64.powf(-6.0 / 20.0);
        let mut buf = vec![0.4_f32, -0.4, 0.8, -0.8];
        let orig = buf.clone();
        proc.process(&mut buf);
        for (a, b) in orig.iter().zip(buf.iter()) {
            let expected = (*a as f64) * expected_gain;
            assert!(((*b as f64) - expected).abs() < 1e-5, "{b} != {expected}");
        }
        eq.loudness_norm = false;
        proc.apply_settings(&eq);
    }

    #[test]
    fn click_free_eq_update_preserves_filter_state() {
        let mut eq = settings([0.0; 10], 0.0, false);
        eq.bands_db[5] = 6.0;
        let mut proc = EqProcessor::new(SR);
        proc.apply_settings(&eq);

        let full = sine(1000.0, 0.3, 0.1, SR);
        let mid = full.len() / 2;
        let mut first_half = full[..mid].to_vec();
        proc.process(&mut first_half);
        let prev_l = first_half[first_half.len() - 2];

        eq.bands_db[5] = 6.2;
        proc.apply_settings(&eq);
        let mut second_half = full[mid..].to_vec();
        proc.process(&mut second_half);
        // State preserved -> continuous waveform with bounded step at 1 kHz / 48 kHz.
        let delta = (second_half[0] - prev_l).abs();
        assert!(delta < 0.12, "filter state reset caused discontinuity: {delta}");
    }

    #[test]
    fn bs2b_crossfeed_is_unity_flat_on_mono_and_crossfeeds_low_freq_only() {
        // 1. Center / mono (L == R) must have zero tonal coloration across frequencies.
        for freq in [80.0_f32, 700.0, 6000.0] {
            let mut eq = settings([0.0; 10], 0.0, false);
            eq.crossfeed = "default".into();
            let mut proc = EqProcessor::new(SR);
            proc.apply_settings(&eq);
            let input = sine(freq, 0.5, 0.2, SR);
            let mut out = input.clone();
            proc.process(&mut out);
            for (a, b) in input.iter().zip(out.iter()) {
                assert!((a - b).abs() < 1e-5, "mono coloration at {freq}Hz: {a} vs {b}");
            }
        }

        // 2. Hard-panned Left: low freq (80Hz) bleeds to Right at ~ -4.5 dB, high freq stays isolated.
        let mut eq = settings([0.0; 10], 0.0, false);
        eq.crossfeed = "default".into();
        let mut proc = EqProcessor::new(SR);
        proc.apply_settings(&eq);
        let n = SR as usize / 4;
        let mut buf = Vec::with_capacity(n * 2);
        for i in 0..n {
            buf.push((2.0 * std::f32::consts::PI * 80.0 * (i as f32) / SR as f32).sin() * 0.5);
            buf.push(0.0);
        }
        proc.process(&mut buf);
        let tail = &buf[buf.len() / 2..];
        let mut rms_l = 0.0_f64;
        let mut rms_r = 0.0_f64;
        for f in tail.chunks_exact(2) {
            rms_l += f64::from(f[0]) * f64::from(f[0]);
            rms_r += f64::from(f[1]) * f64::from(f[1]);
        }
        let ratio_db = 20.0 * (rms_l.sqrt() / rms_r.sqrt()).log10();
        assert!((ratio_db - 4.5).abs() < 0.3, "expected ~4.5 dB crossfeed separation, got {ratio_db}");
    }

    #[test]
    fn true_peak_limiter_catches_intersample_peaks_without_altering_quiet_audio() {
        let mut eq = settings([0.0; 10], 0.0, false);
        eq.true_peak_limiter = true;
        let mut proc = EqProcessor::new(SR);
        proc.apply_settings(&eq);

        // Quiet audio passes untouched.
        let quiet = sine(440.0, 0.4, 0.1, SR);
        let mut out_q = quiet.clone();
        proc.process(&mut out_q);
        for (a, b) in quiet.iter().zip(out_q.iter()) {
            assert!((a - b).abs() < 1e-6, "true-peak limiter altered quiet sample: {a} vs {b}");
        }

        // Nyquist/2 sequence with sample peak 0.88 (< 0.891), but Catmull-Rom intersample peak ~1.015 (> -1 dBTP).
        let mut proc2 = EqProcessor::new(SR);
        proc2.apply_settings(&eq);
        let pattern = [-0.20_f32, 0.88, 0.88, -0.20];
        let mut isp = Vec::with_capacity(256 * 2);
        for i in 0..256 {
            let v = pattern[i % 4];
            isp.push(v);
            isp.push(v);
        }
        proc2.process(&mut isp);
        let tail_max = isp[128..].iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
        assert!(
            tail_max < 0.87,
            "true-peak limiter did not attenuate >0 dBFS intersample peak: tail_max={tail_max}"
        );
    }
}
