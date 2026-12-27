//! Audiophile DSP chain for `rytm-audio` (inspired by `camilladsp`, `libbs2b`,
//! and ITU-R BS.1770-4).
//!
//! Implements, in order (unless `enabled == false` or `pure_direct == true`,
//! in which case the signal passes through bit-identically):
//! 1. 5 Hz single-pole DC blocker (`y[n] = x[n] - x[n-1] + R*y[n-1]`,
//!    `R = exp(-2*pi*5/fs)`).
//! 2. Loudness normalization toward −14 LUFS: static ReplayGain-style gain when
//!    per-track YouTube loudness metadata (`trackAbsoluteLoudnessLkfs`) is
//!    known, falling back to an ITU-R BS.1770-4 K-weighted stereo-linked RMS
//!    envelope follower.
//! 3. Auto-Headroom preamp attenuating positive EQ/shelf boosts to prevent
//!    internal overload.
//! 4. A 10-band `f64` stereo peaking EQ (RBJ Audio EQ Cookbook biquads) driven
//!    by [`rytm_core::EQ_FREQUENCIES_HZ`], updated click-free without state reset.
//! 5. An `f64` bass-boost low-shelf "warmth" stage.
//! 6. Complementary Bauer `bs2b` headphone crossfeed (`off`, `default`, `cmoy`,
//!    `jmeier`) with zero mono tonal coloration.
//! 7. A stereo-linked 48-tap (12x4 polyphase) ITU-R BS.1770-4 Annex 2 4x
//!    True-Peak limiter with a route-specific ceiling (plus `tanh` soft-clipping safety
//!    when disabled).

use rytm_core::{EQ_FREQUENCIES_HZ, EqSettings, SignalStage};

use crate::meter::{ITU_BS1770_4X_FIR, TruePeak4xFir};

/// Quality factor for the peaking EQ bands (Audio EQ Cookbook recommends 1.0-1.2
/// for graphic EQ stages).
const PEAKING_Q: f64 = 1.1;

/// Corner frequency of the bass-boost low shelf. Frequencies well below this are
/// lifted by the full `bass_boost` amount.
const BASS_SHELF_HZ: f64 = 80.0;

/// Target integrated loudness (−14 LUFS).
const TARGET_LUFS: f64 = -14.0;

/// RMS target matching -14.0 LUFS under BS.1770-4 (-0.691 dB calibration
/// offset and two-channel sum: `10^((-14.0 + 0.691) / 20) / sqrt(2)`).
const TARGET_RMS: f64 = 0.152_745_040_602_274_14;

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
const BLUETOOTH_CEILING: f64 = 0.794_328_234_724_281_5; // −2 dBTP before wireless encoding
const BLUETOOTH_LIMIT: f64 = BLUETOOTH_CEILING - f32::EPSILON as f64;
const TRUE_PEAK_FIR_TAPS: usize = ITU_BS1770_4X_FIR[0].len();
const TRUE_PEAK_FIR_TAIL: usize = TRUE_PEAK_FIR_TAPS - 1;
const TRUE_PEAK_EDGE_PROBE_FRAMES: usize = 2;

/// Intra-block lookahead frames for the True-Peak limiter (~1 ms at 48 kHz).
const TRUE_PEAK_LOOKAHEAD: usize = 48;

/// Maximum frames processed per internal DSP chunk so callback scratch buffers never reallocate.
const MAX_DSP_BLOCK_FRAMES: usize = 16_384;

/// Default parameter-smoothing ramp duration (10 ms) for zipper-free EQ/gain updates.
const PARAM_RAMP_SECS: f64 = 0.010;

/// Release time constant for the True-Peak limiter gain recovery (60 ms).
const TRUE_PEAK_RELEASE_TAU_SECS: f64 = 0.060;

/// Smallest RMS the normalizer will react to.
const RMS_FLOOR: f64 = 1e-6;

#[inline]
fn sanitize_sample_rate(sample_rate: f64) -> f64 {
    if sample_rate.is_finite() && sample_rate >= 8_000.0 {
        sample_rate
    } else {
        48_000.0
    }
}

#[inline]
fn param_ramp_frames(sample_rate: f64) -> usize {
    ((PARAM_RAMP_SECS * sanitize_sample_rate(sample_rate)).round() as usize).max(1)
}

/// Per-sample linear parameter ramp preventing zipper noise and clicks on live updates.
#[derive(Debug, Clone, Copy)]
struct LinearRamp {
    current: f64,
    target: f64,
    step: f64,
    remaining: usize,
}

impl LinearRamp {
    fn new(initial: f64) -> Self {
        Self {
            current: initial,
            target: initial,
            step: 0.0,
            remaining: 0,
        }
    }

    fn snap(&mut self, value: f64) {
        self.current = value;
        self.target = value;
        self.step = 0.0;
        self.remaining = 0;
    }

    fn ramp_to(&mut self, target: f64, ramp_frames: usize) {
        if (self.target - target).abs() <= 1e-12 {
            return;
        }
        if ramp_frames <= 1 || (self.current - target).abs() <= 1e-12 {
            self.snap(target);
            return;
        }
        self.target = target;
        self.step = (target - self.current) / ramp_frames as f64;
        self.remaining = ramp_frames;
    }

    #[inline]
    fn is_active(&self) -> bool {
        self.remaining > 0
    }

    #[inline]
    fn next(&mut self) -> f64 {
        if self.remaining > 0 {
            self.current += self.step;
            self.remaining -= 1;
            if self.remaining == 0 {
                self.current = self.target;
            }
        }
        self.current
    }
}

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
        let sr = sanitize_sample_rate(sample_rate);
        if !gain_db.is_finite()
            || gain_db.abs() < 1e-6
            || !f0.is_finite()
            || f0 <= 0.0
            || f0 >= sr * 0.49
        {
            return BiquadCoeffs::IDENTITY;
        }
        let a = 10f64.powf(gain_db / 40.0);
        let w0 = std::f64::consts::TAU * f0 / sr;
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
        let sr = sanitize_sample_rate(sample_rate);
        if !gain_db.is_finite()
            || gain_db.abs() < 1e-6
            || !f0.is_finite()
            || f0 <= 0.0
            || f0 >= sr * 0.49
        {
            return BiquadCoeffs::IDENTITY;
        }
        let a = 10f64.powf(gain_db / 40.0);
        let w0 = std::f64::consts::TAU * f0 / sr;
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

    /// Squared digital transfer-function magnitude `|H(e^{j w})|^2`.
    fn mag_sq_at(&self, sin_w: f64, cos_w: f64) -> f64 {
        let num_re = (self.b0 + self.b2) * cos_w + self.b1;
        let num_im = (self.b0 - self.b2) * sin_w;
        let den_re = (1.0 + self.a2) * cos_w + self.a1;
        let den_im = (1.0 - self.a2) * sin_w;
        let num_sq = num_re * num_re + num_im * num_im;
        let den_sq = (den_re * den_re + den_im * den_im).max(1e-30);
        num_sq / den_sq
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

/// A single biquad section (RBJ Audio EQ Cookbook, transposed direct form II)
/// with per-channel state, kept in `f64` for numerical stability of low-frequency sections.
#[derive(Debug, Clone)]
pub struct BiquadFilter {
    coeffs: BiquadCoeffs,
    target_coeffs: BiquadCoeffs,
    delta_coeffs: BiquadCoeffs,
    ramp_remaining: usize,
    has_processed: bool,
    z1: f64,
    z2: f64,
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
            target_coeffs: BiquadCoeffs::IDENTITY,
            delta_coeffs: BiquadCoeffs {
                b0: 0.0,
                b1: 0.0,
                b2: 0.0,
                a1: 0.0,
                a2: 0.0,
            },
            ramp_remaining: 0,
            has_processed: false,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn from_coeffs(coeffs: BiquadCoeffs) -> Self {
        BiquadFilter {
            coeffs,
            target_coeffs: coeffs,
            ..Self::identity()
        }
    }

    fn snap_coeffs(&mut self, target: BiquadCoeffs) {
        self.coeffs = target;
        self.target_coeffs = target;
        self.ramp_remaining = 0;
    }

    fn ramp_coeffs(&mut self, target: BiquadCoeffs, sample_rate: f64) {
        if !self.has_processed {
            self.snap_coeffs(target);
            return;
        }
        if self.target_coeffs == target {
            return;
        }
        let n = param_ramp_frames(sample_rate);
        let inv = 1.0 / n as f64;
        self.target_coeffs = target;
        self.delta_coeffs = BiquadCoeffs {
            b0: (target.b0 - self.coeffs.b0) * inv,
            b1: (target.b1 - self.coeffs.b1) * inv,
            b2: (target.b2 - self.coeffs.b2) * inv,
            a1: (target.a1 - self.coeffs.a1) * inv,
            a2: (target.a2 - self.coeffs.a2) * inv,
        };
        self.ramp_remaining = n;
    }

    /// Configure as a peaking EQ at `f0` Hz with `gain_db` (resetting state).
    pub fn set_peaking(&mut self, f0: f64, gain_db: f64, sample_rate: f64) {
        self.snap_coeffs(BiquadCoeffs::peaking(f0, gain_db, PEAKING_Q, sample_rate));
        self.reset();
    }

    /// Update peaking EQ coefficients smoothly per sample without clearing filter delay state (click-free).
    pub fn update_peaking(&mut self, f0: f64, gain_db: f64, sample_rate: f64) {
        self.ramp_coeffs(
            BiquadCoeffs::peaking(f0, gain_db, PEAKING_Q, sample_rate),
            sample_rate,
        );
    }

    /// Configure as a low shelf at `f0` Hz with `gain_db` (resetting state).
    pub fn set_low_shelf(&mut self, f0: f64, gain_db: f64, sample_rate: f64) {
        self.snap_coeffs(BiquadCoeffs::low_shelf(f0, gain_db, sample_rate));
        self.reset();
    }

    /// Update low-shelf coefficients smoothly per sample without clearing filter delay state (click-free).
    pub fn update_low_shelf(&mut self, f0: f64, gain_db: f64, sample_rate: f64) {
        self.ramp_coeffs(
            BiquadCoeffs::low_shelf(f0, gain_db, sample_rate),
            sample_rate,
        );
    }

    /// Clear filter state (on seek / restart).
    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
        self.has_processed = false;
        self.snap_coeffs(self.target_coeffs);
    }

    #[inline]
    fn is_settled_silent(&self) -> bool {
        self.ramp_remaining == 0
            && self.coeffs == BiquadCoeffs::IDENTITY
            && self.target_coeffs == BiquadCoeffs::IDENTITY
            && self.z1.abs() <= 1e-12
            && self.z2.abs() <= 1e-12
    }

    /// Process one `f64` sample in place without intermediate `f32` quantization.
    #[inline]
    pub fn process_f64(&mut self, xf: f64) -> f64 {
        let x = if xf.is_finite() { xf } else { 0.0 };
        if self.ramp_remaining > 0 {
            self.ramp_remaining -= 1;
            if self.ramp_remaining == 0 {
                self.coeffs = self.target_coeffs;
            } else {
                self.coeffs.b0 += self.delta_coeffs.b0;
                self.coeffs.b1 += self.delta_coeffs.b1;
                self.coeffs.b2 += self.delta_coeffs.b2;
                self.coeffs.a1 += self.delta_coeffs.a1;
                self.coeffs.a2 += self.delta_coeffs.a2;
            }
        }
        self.has_processed = true;
        let b = &self.coeffs;
        let y = b.b0 * x + self.z1;
        if !y.is_finite() {
            self.z1 = 0.0;
            self.z2 = 0.0;
            return 0.0;
        }
        let next_z1 = b.b1 * x - b.a1 * y + self.z2;
        let next_z2 = b.b2 * x - b.a2 * y;
        if next_z1.is_finite() && next_z2.is_finite() {
            self.z1 = next_z1;
            self.z2 = next_z2;
        } else {
            self.z1 = 0.0;
            self.z2 = 0.0;
        }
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
            shelf: BiquadFilter::from_coeffs(BiquadCoeffs::k_weight_shelf(sample_rate)),
            high_pass: BiquadFilter::from_coeffs(BiquadCoeffs::k_weight_high_pass(sample_rate)),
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
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("default")
            || trimmed.eq_ignore_ascii_case("bs2b")
            || trimmed.eq_ignore_ascii_case("on")
        {
            Self::Default
        } else if trimmed.eq_ignore_ascii_case("cmoy") {
            Self::Cmoy
        } else if trimmed.eq_ignore_ascii_case("jmeier") || trimmed.eq_ignore_ascii_case("meier") {
            Self::JMeier
        } else {
            Self::Off
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Default => "default",
            Self::Cmoy => "cmoy",
            Self::JMeier => "jmeier",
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
    x_ramp: LinearRamp,
    direct_ramp: LinearRamp,
    cross_ramp: LinearRamp,
    has_processed: bool,
    lp_l: f64,
    lp_r: f64,
}

impl Bs2bCrossfeed {
    fn new(sample_rate: f64, mode: CrossfeedMode) -> Self {
        let mut out = Bs2bCrossfeed {
            mode,
            x_ramp: LinearRamp::new(0.0),
            direct_ramp: LinearRamp::new(0.0),
            cross_ramp: LinearRamp::new(0.0),
            has_processed: false,
            lp_l: 0.0,
            lp_r: 0.0,
        };
        out.set_mode(sample_rate, mode);
        out
    }

    fn set_mode(&mut self, sample_rate: f64, mode: CrossfeedMode) {
        let was_off = self.mode == CrossfeedMode::Off;
        self.mode = mode;
        let (tx, td, tc) = if let Some((fcut, feed_db)) = mode.params() {
            let x = (-std::f64::consts::TAU * fcut / sanitize_sample_rate(sample_rate)).exp();
            let k = 10f64.powf(-feed_db / 20.0);
            let s = 1.0 / (1.0 + k);
            (x, 1.0 - s, s * k)
        } else {
            (0.0, 0.0, 0.0)
        };
        if !self.has_processed {
            self.x_ramp.snap(tx);
            self.direct_ramp.snap(td);
            self.cross_ramp.snap(tc);
        } else {
            let n = param_ramp_frames(sample_rate);
            if was_off && mode != CrossfeedMode::Off && !self.x_ramp.is_active() {
                self.x_ramp.snap(tx);
            } else {
                self.x_ramp.ramp_to(tx, n);
            }
            self.direct_ramp.ramp_to(td, n);
            self.cross_ramp.ramp_to(tc, n);
        }
    }

    fn reset(&mut self) {
        self.lp_l = 0.0;
        self.lp_r = 0.0;
        self.has_processed = false;
        self.x_ramp.snap(self.x_ramp.target);
        self.direct_ramp.snap(self.direct_ramp.target);
        self.cross_ramp.snap(self.cross_ramp.target);
    }

    #[inline]
    fn process_stereo(&mut self, l: f64, r: f64) -> (f64, f64) {
        self.has_processed = true;
        if self.mode == CrossfeedMode::Off
            && !self.direct_ramp.is_active()
            && !self.cross_ramp.is_active()
        {
            return (l, r);
        }
        let x = self.x_ramp.next();
        let direct_w = self.direct_ramp.next();
        let cross_w = self.cross_ramp.next();
        let one_minus_x = 1.0 - x;
        self.lp_l = one_minus_x * l + x * self.lp_l;
        self.lp_r = one_minus_x * r + x * self.lp_r;
        let out_l = l - direct_w * self.lp_l + cross_w * self.lp_r;
        let out_r = r - direct_w * self.lp_r + cross_w * self.lp_l;
        (out_l, out_r)
    }
}

/// Cutoff frequency of the single-pole DC blocker (Hz).
const DC_BLOCKER_HZ: f64 = 5.0;

/// Single-pole 5 Hz DC blocker (`y[n] = x[n] - x[n-1] + R * y[n-1]`).
#[derive(Debug, Clone, Copy)]
struct DcBlocker {
    r: f64,
    x1: f64,
    y1: f64,
}

impl DcBlocker {
    fn new(sample_rate: f64) -> Self {
        Self {
            r: (-std::f64::consts::TAU * DC_BLOCKER_HZ / sample_rate).exp(),
            x1: 0.0,
            y1: 0.0,
        }
    }

    fn reset(&mut self) {
        self.x1 = 0.0;
        self.y1 = 0.0;
    }

    #[inline]
    fn process(&mut self, x: f64) -> f64 {
        let y = x - self.x1 + self.r * self.y1;
        self.x1 = x;
        self.y1 = y;
        y
    }
}

/// Stereo-linked block-lookahead 4x ITU-R BS.1770-4 FIR True-Peak limiter with a route-specific ceiling.
#[derive(Debug, Clone)]
struct TruePeakLimiter {
    fir: [TruePeak4xFir; 2],
    input_tail: StereoFirTail,
    output_tail: StereoFirTail,
    gain_env: f64,
    tail_frame_unity: [bool; TRUE_PEAK_FIR_TAIL],
    tail_is_unity: bool,
    release_coef: f64,
    output_limit: f64,
    safe_sample_peak: f64,
    peak_scratch: Box<[f64]>,
}

type StereoFirTail = [[f64; 2]; TRUE_PEAK_FIR_TAIL];

fn remember_stereo_tail(tail: &mut StereoFirTail, work: &[[f64; 2]]) {
    let count = tail.len().min(work.len());
    tail.rotate_left(count);
    tail[TRUE_PEAK_FIR_TAIL - count..].copy_from_slice(&work[work.len() - count..]);
}

impl TruePeakLimiter {
    fn safe_peak(limit: f64) -> f64 {
        let fir_abs_sum = ITU_BS1770_4X_FIR
            .iter()
            .map(|phase| phase.iter().map(|tap| tap.abs()).sum::<f64>())
            .fold(1.0, f64::max);
        limit / fir_abs_sum
    }

    fn new(sample_rate: f64) -> Self {
        let output_limit = TRUE_PEAK_CEILING - f32::EPSILON as f64;
        TruePeakLimiter {
            fir: [TruePeak4xFir::new(), TruePeak4xFir::new()],
            input_tail: [[0.0; 2]; TRUE_PEAK_FIR_TAIL],
            output_tail: [[0.0; 2]; TRUE_PEAK_FIR_TAIL],
            gain_env: 1.0,
            tail_frame_unity: [true; TRUE_PEAK_FIR_TAIL],
            tail_is_unity: true,
            release_coef: smoothing_coef(TRUE_PEAK_RELEASE_TAU_SECS, sample_rate),
            output_limit,
            safe_sample_peak: Self::safe_peak(output_limit),
            peak_scratch: vec![0.0; MAX_DSP_BLOCK_FRAMES + TRUE_PEAK_FIR_TAIL].into_boxed_slice(),
        }
    }

    fn reset(&mut self) {
        self.fir[0].reset();
        self.fir[1].reset();
        self.input_tail.fill([0.0; 2]);
        self.output_tail.fill([0.0; 2]);
        self.gain_env = 1.0;
        self.tail_frame_unity = [true; TRUE_PEAK_FIR_TAIL];
        self.tail_is_unity = true;
    }

    /// Apply true-peak limiting across a stereo buffer.
    fn process_stereo_f64(&mut self, work: &mut [[f64; 2]]) {
        if work.is_empty() {
            return;
        }
        for (frame, peak) in work.iter_mut().zip(self.peak_scratch.iter_mut()) {
            for sample in frame.iter_mut() {
                if !sample.is_finite() {
                    *sample = 0.0;
                }
            }
            *peak = self.fir[0]
                .process(frame[0])
                .max(self.fir[1].process(frame[1]));
        }
        remember_stereo_tail(&mut self.input_tail, work);
        self.append_tail_peaks(work.len());
        let peaks = &self.peak_scratch[..work.len() + TRUE_PEAK_FIR_TAIL];

        if self.tail_is_unity
            && self.gain_env == 1.0
            && peaks.iter().copied().all(|p| p <= self.output_limit)
        {
            remember_stereo_tail(&mut self.output_tail, work);
            return;
        }

        let tail_count = TRUE_PEAK_FIR_TAIL.min(work.len());
        let tail_start = work.len() - tail_count;
        self.tail_frame_unity.rotate_left(tail_count);

        for (f, frame) in work.iter_mut().enumerate() {
            let support_end = f + TRUE_PEAK_FIR_TAIL + 1;
            let lookahead_end = (f + TRUE_PEAK_LOOKAHEAD).min(peaks.len());
            let peak_in_support = peaks[f..support_end].iter().copied().fold(0.0, f64::max);
            let peak_ahead = peaks[support_end..lookahead_end]
                .iter()
                .copied()
                .fold(peak_in_support, f64::max);
            let target_gain = (self.output_limit / peak_ahead).min(1.0);
            if target_gain < self.gain_env {
                self.gain_env += (target_gain - self.gain_env) * 0.25;
            } else {
                self.gain_env =
                    (self.gain_env + self.release_coef * (1.0 - self.gain_env)).min(target_gain);
                if target_gain == 1.0 && 1.0 - self.gain_env <= 1e-9 {
                    self.gain_env = 1.0;
                }
            }
            self.gain_env = self.gain_env.min(self.output_limit / peak_in_support);
            frame[0] *= self.gain_env;
            frame[1] *= self.gain_env;
            if f >= tail_start {
                self.tail_frame_unity[TRUE_PEAK_FIR_TAIL - tail_count + (f - tail_start)] =
                    self.gain_env == 1.0;
            }
        }

        let peak = self.output_peak_bound(work, 1.0, work.len() + TRUE_PEAK_FIR_TAIL);
        if peak > self.output_limit {
            let gain = self.output_limit / peak;
            // Only the first FIR tail overlaps samples already sent to the device.
            if self.output_peak_bound(work, gain, TRUE_PEAK_FIR_TAIL) <= self.output_limit {
                for sample in work.iter_mut().flatten() {
                    *sample *= gain;
                }
                self.tail_frame_unity[TRUE_PEAK_FIR_TAIL - tail_count..].fill(false);
            } else {
                self.enforce_output_ceiling(work, tail_start, tail_count);
            }
        }
        self.tail_is_unity = self.tail_frame_unity.iter().all(|&u| u);
        remember_stereo_tail(&mut self.output_tail, work);
    }

    fn append_tail_peaks(&mut self, frames: usize) {
        let latest = self.input_tail[TRUE_PEAK_FIR_TAIL - 1];
        let previous = self.input_tail[TRUE_PEAK_FIR_TAIL - 2];
        // After a large edge step, reserve room for two unseen samples of either sign.
        let probe: [f64; 2] = std::array::from_fn(|ch| {
            let step = (latest[ch] - previous[ch]).abs().min(latest[ch].abs());
            let mix = ((step - self.safe_sample_peak)
                / (self.output_limit + f32::EPSILON as f64 - self.safe_sample_peak))
                .clamp(0.0, 1.0);
            step * mix
        });
        for missing in 1..=TRUE_PEAK_FIR_TAIL {
            let first_unknown = missing.saturating_sub(TRUE_PEAK_EDGE_PROBE_FRAMES);
            let mut peak = 0.0_f64;
            for phase in &ITU_BS1770_4X_FIR {
                let mut l = 0.0;
                let mut r = 0.0;
                for (&tap, frame) in phase[missing..].iter().zip(self.input_tail.iter().rev()) {
                    l += tap * frame[0];
                    r += tap * frame[1];
                }
                let unknown = phase[first_unknown..missing]
                    .iter()
                    .map(|tap| tap.abs())
                    .sum::<f64>();
                peak = peak
                    .max(l.abs() + unknown * probe[0])
                    .max(r.abs() + unknown * probe[1]);
            }
            self.peak_scratch[frames + missing - 1] = peak;
        }
    }

    fn output_peak_bound(&self, work: &[[f64; 2]], gain: f64, frames: usize) -> f64 {
        if work
            .iter()
            .take(frames)
            .flatten()
            .chain(self.output_tail.iter().flatten())
            .all(|sample| sample.abs() <= self.safe_sample_peak)
        {
            return self.safe_sample_peak;
        }
        let mut fir = [TruePeak4xFir::new(); 2];
        for frame in &self.output_tail {
            fir[0].process(frame[0]);
            fir[1].process(frame[1]);
        }
        work.iter()
            .chain(std::iter::repeat_n(&[0.0; 2], TRUE_PEAK_FIR_TAIL))
            .take(frames)
            .map(|frame| {
                let left = fir[0].process(frame[0] * gain);
                let right = fir[1].process(frame[1] * gain);
                left.max(right)
            })
            .fold(0.0, f64::max)
    }

    fn enforce_output_ceiling(
        &mut self,
        work: &mut [[f64; 2]],
        tail_start: usize,
        tail_count: usize,
    ) {
        let mut pending = [[[0.0; TRUE_PEAK_FIR_TAPS]; ITU_BS1770_4X_FIR.len()]; 2];
        let advance = |pending: &mut [[f64; TRUE_PEAK_FIR_TAPS]; ITU_BS1770_4X_FIR.len()],
                       sample| {
            for (remaining, phase) in pending.iter_mut().zip(&ITU_BS1770_4X_FIR) {
                for (i, &tap) in phase.iter().enumerate().skip(1) {
                    remaining[i - 1] = remaining[i] + tap * sample;
                }
            }
        };
        for frame in self.output_tail {
            advance(&mut pending[0], frame[0]);
            advance(&mut pending[1], frame[1]);
        }
        for (f, frame) in work.iter_mut().enumerate() {
            let mut gain = 1.0_f64;
            // Keep every unfinished FIR phase safe if the following samples are silent.
            for (channel, &sample) in pending.iter().zip(frame.iter()) {
                for (remaining, phase) in channel.iter().zip(&ITU_BS1770_4X_FIR) {
                    for (&previous, &tap) in remaining.iter().zip(phase) {
                        let next = tap * sample;
                        let projected = previous + gain * next;
                        if projected.abs() > self.output_limit && projected * next > 0.0 {
                            let allowed = (self.output_limit.copysign(next) - previous) / next;
                            gain = gain.min(allowed.max(0.0));
                        }
                    }
                }
            }
            frame[0] *= gain;
            frame[1] *= gain;
            if f >= tail_start && gain != 1.0 {
                self.tail_frame_unity[TRUE_PEAK_FIR_TAIL - tail_count + (f - tail_start)] = false;
            }
            advance(&mut pending[0], frame[0]);
            advance(&mut pending[1], frame[1]);
        }
    }
}

/// Soft-clipping limiter: transparent below [`LIMITER_KNEE`], asymptotically
/// bounded to ±1.0 above it. Never exceeds `[-1.0, 1.0]` for any finite input.
#[inline]
fn soft_clip(x: f64) -> f64 {
    if !x.is_finite() {
        return if x.is_nan() { 0.0 } else { x.signum() };
    }
    let ax = x.abs();
    if ax <= LIMITER_KNEE {
        return x;
    }
    let u = (ax - LIMITER_KNEE) / (1.0 - LIMITER_KNEE);
    let shaped = LIMITER_KNEE + (1.0 - LIMITER_KNEE) * u.tanh();
    if x < 0.0 { -shaped } else { shaped }
}

/// One-pole smoothing coefficient for an envelope with time constant `tau`.
#[inline]
fn smoothing_coef(tau_secs: f64, sample_rate: f64) -> f64 {
    1.0 - (-1.0 / (tau_secs * sample_rate)).exp()
}

/// Compute linear Auto-Headroom attenuation compensating for positive EQ/shelf boosts.
fn compute_auto_headroom_gain(
    bands: &[BiquadFilter],
    shelf: &BiquadFilter,
    sample_rate: f64,
) -> f64 {
    let mut filters = [BiquadCoeffs::IDENTITY; 11];
    let mut active = 0;
    for filter in bands.iter().chain(std::iter::once(shelf)) {
        if filter.target_coeffs != BiquadCoeffs::IDENTITY {
            filters[active] = filter.target_coeffs;
            active += 1;
        }
    }
    if active == 0 {
        return 1.0;
    }

    let response_at = |freq: f64| {
        let (sin_w, cos_w) = (std::f64::consts::TAU * freq / sample_rate).sin_cos();
        filters[..active]
            .iter()
            .map(|c| c.mag_sq_at(sin_w, cos_w))
            .product::<f64>()
    };
    let nyquist = sample_rate * 0.5;
    let mut max_power = 1.0_f64.max(response_at(0.0));
    for freq in EQ_FREQUENCIES_HZ.map(f64::from) {
        if freq < nyquist {
            max_power = max_power.max(response_at(freq));
        }
    }

    let octave_step = 2.0_f64.powf(1.0 / 64.0);
    let mut freq = f64::from(EQ_FREQUENCIES_HZ[0]) * 0.5;
    while freq < nyquist {
        max_power = max_power.max(response_at(freq));
        freq *= octave_step;
    }

    let max_peak_db = 10.0 * max_power.log10();
    if max_peak_db <= 0.1 {
        1.0
    } else {
        10f64.powf(-max_peak_db.min(24.0) / 20.0)
    }
}

/// The complete audiophile stereo DSP chain.
#[derive(Debug, Clone)]
pub struct EqProcessor {
    sample_rate: f64,
    // 5 Hz single-pole DC blocker per channel (bypassed in Pure Direct).
    dc_blocker: [DcBlocker; 2],
    // 10 peaking bands, one filter per channel.
    bands: [Vec<BiquadFilter>; 2],
    // Bass-boost low shelf, one filter per channel.
    shelf: [BiquadFilter; 2],
    // ITU-R BS.1770-4 K-weighting pre-filters feeding fallback dynamic loudness.
    k_weight: [KWeighting; 2],
    // Bauer headphone crossfeed.
    crossfeed: Bs2bCrossfeed,
    // 4x oversampled True-Peak limiter.
    limiter: TruePeakLimiter,
    // Snapshot of the active configuration.
    enabled: bool,
    pure_direct: bool,
    bands_db: [f32; 10],
    bass_boost: f32,
    band_gain_active: u16,
    shelf_gain_active: bool,
    loudness_norm: bool,
    auto_headroom: bool,
    auto_headroom_gain: f64,
    true_peak_limiter: bool,
    // Optional per-track YouTube metadata loudness (`trackAbsoluteLoudnessLkfs`).
    track_loudness_lkfs: Option<f32>,
    // Optional linear track peak amplitude (0..=1+); caps positive ReplayGain boost.
    track_peak: Option<f32>,
    // Smooth 10 ms ramps for zipper-free gain, headroom, and loudness transitions.
    has_processed_audio: bool,
    static_gain: LinearRamp,
    headroom_ramp: LinearRamp,
    loudness_mix: LinearRamp,
    // Fallback K-weighted stereo-linked RMS envelope state.
    rms_window: f64,
    gain_attack: f64,
    gain_release: f64,
    rms_env: f64,
    gain_env: f64,
    // Pre-allocated scratch buffer (MAX_DSP_BLOCK_FRAMES stereo frames) for zero RT allocation.
    work_f64: Box<[[f64; 2]]>,
}

impl EqProcessor {
    /// Create a chain for `sample_rate` Hz output.
    pub fn new(sample_rate: u32) -> Self {
        let sr = f64::from(sample_rate.max(8_000));
        let mut proc = EqProcessor {
            sample_rate: sr,
            dc_blocker: [DcBlocker::new(sr), DcBlocker::new(sr)],
            bands: [
                (0..EQ_FREQUENCIES_HZ.len())
                    .map(|_| BiquadFilter::identity())
                    .collect(),
                (0..EQ_FREQUENCIES_HZ.len())
                    .map(|_| BiquadFilter::identity())
                    .collect(),
            ],
            shelf: [BiquadFilter::identity(), BiquadFilter::identity()],
            k_weight: [KWeighting::new(sr), KWeighting::new(sr)],
            crossfeed: Bs2bCrossfeed::new(sr, CrossfeedMode::Off),
            limiter: TruePeakLimiter::new(sr),
            enabled: false,
            pure_direct: false,
            bands_db: [0.0; 10],
            bass_boost: 0.0,
            band_gain_active: 0,
            shelf_gain_active: false,
            loudness_norm: false,
            auto_headroom: true,
            auto_headroom_gain: 1.0,
            true_peak_limiter: true,
            track_loudness_lkfs: None,
            track_peak: None,
            has_processed_audio: false,
            static_gain: LinearRamp::new(1.0),
            headroom_ramp: LinearRamp::new(1.0),
            loudness_mix: LinearRamp::new(0.0),
            rms_window: smoothing_coef(RMS_WINDOW_TAU_SECS, sr),
            gain_attack: smoothing_coef(GAIN_ATTACK_TAU_SECS, sr),
            gain_release: smoothing_coef(GAIN_RELEASE_TAU_SECS, sr),
            rms_env: 0.0,
            gain_env: 1.0,
            work_f64: vec![[0.0; 2]; MAX_DSP_BLOCK_FRAMES].into_boxed_slice(),
        };
        proc.apply_settings(&EqSettings::default());
        proc
    }

    /// Supply static per-track loudness in LKFS (typically YouTube's
    /// `trackAbsoluteLoudnessLkfs`) so normalization uses static ReplayGain math
    /// instead of dynamic gain riding. Pass `None` when unknown.
    ///
    /// When updated mid-stream (e.g. at a gapless seam), smoothly ramps over
    /// 10 ms to avoid clicks.
    pub fn set_track_loudness_lkfs(&mut self, lkfs: Option<f32>) {
        self.set_track_loudness_with_peak(lkfs, self.track_peak);
    }

    /// Supply optional ReplayGain linear peak amplitude (`0 < peak`), capping any
    /// positive loudness normalization boost so `gain * peak <= 1.0`.
    pub fn set_track_peak(&mut self, peak: Option<f32>) {
        let cleaned_peak = peak.filter(|p| p.is_finite() && *p > 0.0);
        self.set_track_loudness_with_peak(self.track_loudness_lkfs, cleaned_peak);
    }

    fn compute_static_loudness_gain(lkfs: f32, peak: Option<f32>) -> f64 {
        let mut gain = 10f64
            .powf((TARGET_LUFS - f64::from(lkfs)) / 20.0)
            .clamp(GAIN_MIN, GAIN_MAX);
        if let Some(p) = peak.filter(|p| p.is_finite() && *p > 0.0) {
            let peak_cap = (1.0 / f64::from(p)).clamp(GAIN_MIN, GAIN_MAX);
            gain = gain.min(peak_cap);
        }
        gain
    }

    /// Supply both static loudness (LKFS) and optional peak amplitude together.
    pub fn set_track_loudness_with_peak(&mut self, lkfs: Option<f32>, peak: Option<f32>) {
        let cleaned = lkfs.filter(|v| v.is_finite());
        let cleaned_peak = peak.filter(|p| p.is_finite() && *p > 0.0);
        let was_static = self.track_loudness_lkfs.is_some();
        self.track_loudness_lkfs = cleaned;
        self.track_peak = cleaned_peak;

        if let Some(v) = cleaned {
            let new_target = Self::compute_static_loudness_gain(v, cleaned_peak);
            if !self.has_processed_audio {
                self.static_gain.snap(new_target);
            } else {
                self.static_gain
                    .ramp_to(new_target, param_ramp_frames(self.sample_rate));
            }
        } else {
            if self.has_processed_audio && was_static {
                self.gain_env = self.static_gain.current;
            }
            self.static_gain.snap(self.gain_env);
        }
    }

    /// Current static track loudness in LKFS, if supplied.
    pub fn track_loudness_lkfs(&self) -> Option<f32> {
        self.track_loudness_lkfs
    }

    pub(crate) fn set_bluetooth_headroom(&mut self, active: bool) {
        let limit = if active {
            BLUETOOTH_LIMIT
        } else {
            TRUE_PEAK_CEILING - f32::EPSILON as f64
        };
        if self.limiter.output_limit != limit {
            self.limiter.output_limit = limit;
            self.limiter.safe_sample_peak = TruePeakLimiter::safe_peak(limit);
        }
    }

    /// Describe active DSP stages for `SignalPath` telemetry.
    pub fn describe(&self) -> Vec<SignalStage> {
        if self.is_bypassed() {
            return vec![SignalStage {
                name: "Pure Direct Bypass".to_string(),
                detail: if self.pure_direct {
                    "Bit-exact DSP bypass (Pure Direct)".to_string()
                } else {
                    "EQ & DSP disabled".to_string()
                },
                quality_tier: "lossless".to_string(),
            }];
        }

        let mut stages = Vec::new();
        if self.loudness_norm {
            let detail = match self.track_loudness_lkfs {
                Some(lkfs) => format!("ReplayGain {lkfs:.1} LKFS -> -14.0 LUFS"),
                None => "ITU-R BS.1770-4 Dynamic -> -14.0 LUFS".to_string(),
            };
            stages.push(SignalStage {
                name: "K-Weighted Loudness".to_string(),
                detail,
                quality_tier: "enhanced".to_string(),
            });
        }
        if self.auto_headroom && self.auto_headroom_gain < 0.9999 {
            let cut_db = 20.0 * self.auto_headroom_gain.log10();
            stages.push(SignalStage {
                name: "Auto-Headroom".to_string(),
                detail: format!("{cut_db:.1} dB preamp"),
                quality_tier: "enhanced".to_string(),
            });
        }
        if self.bands_db.iter().any(|g| g.abs() > 0.01) {
            let active_count = self.bands_db.iter().filter(|g| g.abs() > 0.01).count();
            stages.push(SignalStage {
                name: "10-Band f64 Parametric EQ".to_string(),
                detail: format!("{active_count} active bands (RBJ f64)"),
                quality_tier: "enhanced".to_string(),
            });
        }
        if self.bass_boost.abs() > 0.01 {
            stages.push(SignalStage {
                name: "Low-Shelf Bass Boost".to_string(),
                detail: format!("{:+.1} dB @ {BASS_SHELF_HZ:.0} Hz", self.bass_boost),
                quality_tier: "enhanced".to_string(),
            });
        }
        if self.crossfeed.mode != CrossfeedMode::Off {
            stages.push(SignalStage {
                name: "BS2B Crossfeed".to_string(),
                detail: format!("Profile: {}", self.crossfeed.mode.as_str()),
                quality_tier: "enhanced".to_string(),
            });
        }
        if self.true_peak_limiter {
            stages.push(SignalStage {
                name: if self.limiter.output_limit == BLUETOOTH_LIMIT {
                    "4x True-Peak Limiter (-2.0 dBTP)".to_string()
                } else {
                    "4x True-Peak Limiter (-1.0 dBTP)".to_string()
                },
                detail: "ITU-R BS.1770-4 48-tap FIR 4x lookahead".to_string(),
                quality_tier: "enhanced".to_string(),
            });
        }
        if stages.is_empty() {
            stages.push(SignalStage {
                name: "Unity Pass-Through".to_string(),
                detail: "Flat DSP chain (unity)".to_string(),
                quality_tier: "lossless".to_string(),
            });
        }
        stages
    }

    /// Push new user settings; biquad coefficients and gains ramp smoothly
    /// per-sample without wiping active filter states.
    pub fn apply_settings(&mut self, eq: &EqSettings) {
        let was_bypassed = self.is_bypassed();
        let bands_changed = self.bands_db != eq.bands_db;
        let bass_changed = self.bass_boost != eq.bass_boost;
        let next_crossfeed = CrossfeedMode::parse(&eq.crossfeed);
        let crossfeed_changed = self.crossfeed.mode != next_crossfeed;

        self.enabled = eq.enabled;
        self.pure_direct = eq.pure_direct;
        self.loudness_norm = eq.loudness_norm;
        self.auto_headroom = eq.auto_headroom;
        if self.true_peak_limiter != eq.true_peak_limiter {
            self.limiter.reset();
        }
        self.true_peak_limiter = eq.true_peak_limiter;

        if was_bypassed && !self.is_bypassed() {
            self.reset_state();
        }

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
            self.auto_headroom_gain =
                compute_auto_headroom_gain(&self.bands[0], &self.shelf[0], self.sample_rate);
        }
        self.refresh_gain_activity_masks();

        let target_headroom = if self.auto_headroom {
            self.auto_headroom_gain
        } else {
            1.0
        };
        let target_loudness_mix = if self.loudness_norm { 1.0 } else { 0.0 };
        if !self.has_processed_audio {
            self.headroom_ramp.snap(target_headroom);
            self.loudness_mix.snap(target_loudness_mix);
        } else {
            let n = param_ramp_frames(self.sample_rate);
            self.headroom_ramp.ramp_to(target_headroom, n);
            self.loudness_mix.ramp_to(target_loudness_mix, n);
        }

        if crossfeed_changed {
            self.crossfeed.set_mode(self.sample_rate, next_crossfeed);
        }
    }

    /// True when the whole chain is a bit-exact pass-through (`!enabled` or `pure_direct`).
    pub fn is_bypassed(&self) -> bool {
        !self.enabled || self.pure_direct
    }

    /// Clear envelope and filter state (seek / restart / track stop).
    pub fn reset_state(&mut self) {
        for ch in 0..2 {
            self.dc_blocker[ch].reset();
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
        self.has_processed_audio = false;
        let reset_static = self
            .track_loudness_lkfs
            .map(|v| Self::compute_static_loudness_gain(v, self.track_peak))
            .unwrap_or(1.0);
        self.static_gain.snap(reset_static);
        let target_headroom = if self.auto_headroom {
            self.auto_headroom_gain
        } else {
            1.0
        };
        self.headroom_ramp.snap(target_headroom);
        self.loudness_mix
            .snap(if self.loudness_norm { 1.0 } else { 0.0 });
        self.refresh_gain_activity_masks();
    }

    fn refresh_gain_activity_masks(&mut self) {
        let mut mask = 0_u16;
        for (i, &gain_db) in self.bands_db.iter().enumerate() {
            if gain_db.is_finite() && gain_db.abs() > 1e-4 {
                mask |= 1_u16 << i;
            }
        }
        self.band_gain_active = mask;
        self.shelf_gain_active = self.bass_boost.is_finite() && self.bass_boost.abs() > 1e-4;
    }

    #[inline]
    fn active_bands_mask(&self) -> u16 {
        let mut active_bands_mask: u16 = 0;
        for i in 0..EQ_FREQUENCIES_HZ.len() {
            let bit = 1_u16 << i;
            if (self.band_gain_active & bit) != 0
                || !self.bands[0][i].is_settled_silent()
                || !self.bands[1][i].is_settled_silent()
            {
                active_bands_mask |= bit;
            }
        }
        active_bands_mask
    }

    #[inline]
    fn is_shelf_active(&self) -> bool {
        self.shelf_gain_active
            || !self.shelf[0].is_settled_silent()
            || !self.shelf[1].is_settled_silent()
    }

    /// Process an interleaved stereo buffer in place.
    pub fn process(&mut self, interleaved: &mut [f32]) {
        if self.is_bypassed() {
            return;
        }
        let even_samples = interleaved.len() & !1;
        if even_samples == 0 {
            return;
        }

        if !self.has_processed_audio {
            self.has_processed_audio = true;
            for ch in 0..2 {
                for filter in self.bands[ch].iter_mut() {
                    filter.has_processed = true;
                }
                self.shelf[ch].has_processed = true;
            }
        }
        for chunk in interleaved[..even_samples].chunks_mut(MAX_DSP_BLOCK_FRAMES * 2) {
            self.process_block(chunk.as_chunks_mut::<2>().0);
        }
    }

    fn process_block(&mut self, interleaved: &mut [[f32; 2]]) {
        let has_static = self.track_loudness_lkfs.is_some();
        let active_bands_mask = self.active_bands_mask();
        let shelf_active = self.is_shelf_active();
        let work = &mut self.work_f64[..interleaved.len()];

        for (&[in_l, in_r], filtered) in interleaved.iter().zip(work.iter_mut()) {
            // 0. 5 Hz single-pole DC blocker (bypassed in Pure Direct).
            let mut l =
                self.dc_blocker[0].process(if in_l.is_finite() { in_l as f64 } else { 0.0 });
            let mut r =
                self.dc_blocker[1].process(if in_r.is_finite() { in_r as f64 } else { 0.0 });

            // 1. Loudness normalization toward −14 LUFS (smoothly ramped on toggle/seam).
            if self.loudness_norm || self.loudness_mix.is_active() {
                let raw_gain = if has_static {
                    self.static_gain.next()
                } else {
                    let kl = self.k_weight[0].process(l);
                    let kr = self.k_weight[1].process(r);
                    let p = 0.5 * (kl * kl + kr * kr);
                    self.rms_env += self.rms_window * (p - self.rms_env);
                    let target_gain =
                        (TARGET_RMS / self.rms_env.max(RMS_FLOOR).sqrt()).clamp(GAIN_MIN, GAIN_MAX);
                    let gcoef = if target_gain > self.gain_env {
                        self.gain_attack
                    } else {
                        self.gain_release
                    };
                    self.gain_env += gcoef * (target_gain - self.gain_env);
                    self.static_gain.snap(self.gain_env);
                    self.gain_env
                };
                let mix = self.loudness_mix.next();
                let g = 1.0 + mix * (raw_gain - 1.0);
                l *= g;
                r *= g;
            }

            // 2. Smooth Auto-Headroom preamp + 10-band f64 peaking EQ + Bass shelf.
            let headroom = self.headroom_ramp.next();
            l *= headroom;
            r *= headroom;
            if active_bands_mask != 0 {
                let mut mask = active_bands_mask;
                while mask != 0 {
                    let idx = mask.trailing_zeros() as usize;
                    mask &= mask - 1;
                    l = self.bands[0][idx].process_f64(l);
                    r = self.bands[1][idx].process_f64(r);
                }
            }
            if shelf_active {
                l = self.shelf[0].process_f64(l);
                r = self.shelf[1].process_f64(r);
            }

            // 3. Bauer headphone crossfeed.
            let (cl, cr) = self.crossfeed.process_stereo(l, r);
            *filtered = [cl, cr];
        }

        // 4. Stereo-linked 4x True-Peak limiter or soft safety clip.
        if self.true_peak_limiter {
            self.limiter.process_stereo_f64(work);
            for (out, frame) in interleaved.iter_mut().zip(work.iter()) {
                *out = frame.map(|sample| sample as f32);
            }
        } else {
            for (out, frame) in interleaved.iter_mut().zip(work.iter()) {
                *out = frame.map(|sample| soft_clip(sample) as f32);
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
        let rms_in = (input[input.len() / 2..]
            .iter()
            .map(|s| f64::from(*s) * f64::from(*s))
            .sum::<f64>()
            / (input.len() / 2) as f64)
            .sqrt();
        let rms_out = processed_rms(&mut proc, &input);
        assert!(
            (rms_out - rms_in).abs() < 5e-4,
            "flat chain altered AC RMS: {rms_out} vs {rms_in}"
        );
    }

    #[test]
    fn dc_blocker_rejects_dc_when_active_and_bypasses_in_pure_direct() {
        let mut active = EqProcessor::new(SR);
        active.apply_settings(&settings([0.0; 10], 0.0, false));
        let mut buf = vec![0.4_f32; SR as usize * 2]; // 1 second DC offset
        active.process(&mut buf);
        let tail_dc = buf[buf.len() - 2].abs();
        assert!(
            tail_dc < 1e-4,
            "5 Hz DC blocker did not attenuate steady DC: tail={tail_dc}"
        );

        let mut direct = EqProcessor::new(SR);
        let mut eq = settings([0.0; 10], 0.0, false);
        eq.pure_direct = true;
        direct.apply_settings(&eq);
        let input = vec![0.4_f32; 256];
        let mut out = input.clone();
        direct.process(&mut out);
        assert_eq!(
            out, input,
            "Pure Direct must bypass the DC blocker bit-exactly"
        );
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
        assert!(
            rms_cut < rms_flat * 0.5,
            "cut ratio too high: {rms_cut} vs {rms_flat}"
        );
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
        // Soft knee keeps moderate AC signals untouched in amplitude (reset after 1e9 DC step).
        proc.reset_state();
        let mid_in = sine(1000.0, 0.5, 0.1, SR);
        let rms_in = 0.5_f64 / std::f64::consts::SQRT_2;
        let rms_out = processed_rms(&mut proc, &mid_in);
        assert!(
            (rms_out - rms_in).abs() < 1e-3,
            "limiter engaged below knee: {rms_out} vs {rms_in}"
        );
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
            assert!(
                err < 0.10,
                "{name} loudness off target: rms={rms} target={target}"
            );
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
        let rms_out = (tail.iter().map(|s| (*s as f64) * (*s as f64)).sum::<f64>()
            / tail.len() as f64)
            .sqrt();
        // RMS of a sine is amp / sqrt(2); the biquad alone must deliver the
        // full analytic boost (|H(f0)| = 10^(gain_db/20)).
        let expected = 0.5_f64 * 10f64.powf(6.0 / 20.0) / std::f64::consts::SQRT_2;
        assert!(
            (rms_out - expected).abs() / expected < 0.05,
            "gain {rms_out} vs {expected}"
        );
    }

    #[test]
    fn pure_direct_is_bit_transparent() {
        let mut eq = settings([9.0; 10], 8.0, true);
        eq.pure_direct = true;
        eq.true_peak_limiter = true;
        eq.crossfeed = "default".into();
        let input = [0.42_f32, -0.17, 1.25, -1.25, 0.0, 0.99];
        for rate in [44_100, 48_000, 96_000] {
            let mut proc = EqProcessor::new(rate);
            proc.set_track_loudness_lkfs(Some(-6.0));
            proc.apply_settings(&eq);
            assert!(proc.is_bypassed());
            let mut out = input;
            proc.process(&mut out);
            assert_eq!(out, input);
        }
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
    fn auto_headroom_tracks_interband_peak_at_device_rate() {
        let mut eq = settings([0.0; 10], 0.0, false);
        eq.bands_db[8..].fill(12.0);
        eq.auto_headroom = true;

        let results = [44_100, 48_000, 96_000].map(|rate| {
            let max_ratio = (8_000..=16_000)
                .step_by(125)
                .map(|freq| {
                    let input = sine(freq as f32, 0.2, 0.08, rate);
                    let mut boosted = EqProcessor::new(rate);
                    boosted.apply_settings(&eq);
                    let mut flat = EqProcessor::new(rate);
                    flat.apply_settings(&settings([0.0; 10], 0.0, false));
                    processed_rms(&mut boosted, &input) / processed_rms(&mut flat, &input)
                })
                .fold(0.0_f64, f64::max);
            (rate, max_ratio)
        });
        assert!(
            results
                .iter()
                .all(|(_, peak)| (0.998..=1.002).contains(peak)),
            "interband peak gain by rate: {results:?}"
        );
    }

    #[test]
    fn auto_headroom_uses_shelf_endpoint_and_ignores_inactive_bands() {
        for rate in [8_000, 44_100, 48_000, 96_000] {
            let eq = settings([0.0; 10], 12.0, false);
            let mut with_headroom = EqProcessor::new(rate);
            with_headroom.apply_settings(&EqSettings {
                auto_headroom: true,
                ..eq.clone()
            });
            let mut without_headroom = EqProcessor::new(rate);
            without_headroom.apply_settings(&eq);
            let low_tone = sine(8.0, 0.05, 0.5, rate);
            let gain = processed_rms(&mut with_headroom, &low_tone)
                / processed_rms(&mut without_headroom, &low_tone);
            assert!(
                (gain - 10.0_f64.powf(-12.0 / 20.0)).abs() < 1e-5,
                "{rate} Hz: {gain}"
            );
        }
        let mut eq = settings([0.0; 10], 0.0, false);
        eq.bands_db[7..].fill(12.0);
        eq.auto_headroom = true;
        let mut boosted = EqProcessor::new(8_000);
        boosted.apply_settings(&eq);
        let mut flat = EqProcessor::new(8_000);
        flat.apply_settings(&settings([0.0; 10], 0.0, false));
        let mut input = sine(1_000.0, 0.4, 0.04, 8_000);
        let mut expected = input.clone();
        boosted.process(&mut input);
        flat.process(&mut expected);
        assert_eq!(input, expected);
    }

    #[test]
    fn static_track_loudness_lkfs_applies_exact_gain_without_pumping() {
        let eq = settings([0.0; 10], 0.0, true);
        let mut proc = EqProcessor::new(SR);
        proc.set_track_loudness_lkfs(Some(-8.0));
        proc.apply_settings(&eq);
        // −14 − (−8) = −6 dB static attenuation across the entire tone.
        let expected_gain = 10f64.powf(-6.0 / 20.0);
        let input = sine(1000.0, 0.4, 0.25, SR);
        let in_rms = 0.4_f64 / std::f64::consts::SQRT_2;
        let out_rms = processed_rms(&mut proc, &input);
        let ratio = out_rms / in_rms;
        assert!(
            (ratio - expected_gain).abs() < 1e-3,
            "gain ratio {ratio} != {expected_gain}"
        );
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
        assert!(
            delta < 0.12,
            "filter state reset caused discontinuity: {delta}"
        );
    }

    #[test]
    fn bs2b_crossfeed_is_unity_flat_on_mono_and_crossfeeds_low_freq_only() {
        // 1. Center / mono (L == R) must have zero tonal coloration across frequencies.
        for freq in [80.0_f32, 700.0, 6000.0] {
            let mut eq = settings([0.0; 10], 0.0, false);
            eq.crossfeed = "default".into();
            let mut proc = EqProcessor::new(SR);
            proc.apply_settings(&eq);
            let mut flat = EqProcessor::new(SR);
            flat.apply_settings(&settings([0.0; 10], 0.0, false));
            let input = sine(freq, 0.5, 0.2, SR);
            let mut out = input.clone();
            let mut flat_out = input.clone();
            proc.process(&mut out);
            flat.process(&mut flat_out);
            for (a, b) in flat_out.iter().zip(out.iter()) {
                assert!(
                    (a - b).abs() < 1e-5,
                    "mono coloration at {freq}Hz: {a} vs {b}"
                );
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
        assert!(
            (ratio_db - 4.5).abs() < 0.3,
            "expected ~4.5 dB crossfeed separation, got {ratio_db}"
        );
    }

    #[test]
    fn true_peak_limiter_catches_intersample_peaks_without_altering_quiet_audio() {
        let mut eq = settings([0.0; 10], 0.0, false);
        eq.true_peak_limiter = true;
        let mut proc = EqProcessor::new(SR);
        proc.apply_settings(&eq);

        // Quiet audio passes untouched vs limiter-off chain.
        let mut no_lim = EqProcessor::new(SR);
        no_lim.apply_settings(&settings([0.0; 10], 0.0, false));
        let quiet = sine(440.0, 0.4, 0.1, SR);
        let mut out_q = quiet.clone();
        let mut out_nolim = quiet.clone();
        proc.process(&mut out_q);
        no_lim.process(&mut out_nolim);
        for (a, b) in out_nolim.iter().zip(out_q.iter()) {
            assert!(
                (a - b).abs() < 1e-6,
                "true-peak limiter altered quiet sample: {a} vs {b}"
            );
        }

        // Worst-case Nyquist/2 sequence [-1.0, +1.0, +1.0, -1.0] (~+3.05 dBTP true peak)
        // must be attenuated so the output true peak never exceeds -1.0 dBTP (0.89125).
        let mut proc2 = EqProcessor::new(SR);
        proc2.apply_settings(&eq);
        let pattern = [-1.0_f32, 1.0, 1.0, -1.0];
        let mut isp = Vec::with_capacity(256 * 2);
        for i in 0..256 {
            let v = pattern[i % 4];
            isp.push(v);
            isp.push(v);
        }
        proc2.process(&mut isp);
        let tail_max = isp[128..].iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
        assert!(
            tail_max <= 0.64,
            "true-peak limiter did not attenuate worst-case Nyquist/2 intersample peak: tail_max={tail_max}"
        );
        // Verify steady-state true peak on the limiter tail (warming FIR across prefix).
        let mut verify_fir = TruePeak4xFir::new();
        let mut tail_tp = 0.0_f64;
        for (idx, &s) in isp.iter().step_by(2).enumerate() {
            let p = verify_fir.process(f64::from(s));
            if idx >= 64 {
                tail_tp = tail_tp.max(p);
            }
        }
        assert!(
            tail_tp <= TRUE_PEAK_CEILING + 1e-3,
            "limited Nyquist/2 output true peak exceeded -1.0 dBTP: {tail_tp}"
        );
    }

    fn measured_true_peak(stereo: &[f32]) -> f64 {
        let mut fir = [TruePeak4xFir::new(), TruePeak4xFir::new()];
        stereo
            .as_chunks::<2>()
            .0
            .iter()
            .chain(std::iter::repeat_n(&[0.0; 2], TRUE_PEAK_FIR_TAIL))
            .map(|frame| {
                fir[0]
                    .process(f64::from(frame[0]))
                    .max(fir[1].process(f64::from(frame[1])))
            })
            .fold(0.0, f64::max)
    }

    #[test]
    fn bluetooth_guard_limits_hot_pcm_without_ducking_quiet_audio() {
        let mut eq = settings([0.0; 10], 0.0, false);
        eq.true_peak_limiter = true;
        for rate in [44_100, 48_000, 96_000] {
            let mut wired = EqProcessor::new(rate);
            wired.apply_settings(&eq);
            let mut radio = wired.clone();
            radio.set_bluetooth_headroom(true);
            let mut soft = sine(520.0, 0.12, 0.05, rate);
            let mut reference = soft.clone();
            wired.process(&mut reference);
            radio.process(&mut soft);
            assert_eq!(soft, reference);
            for frames in [1, 57, 256, 1024] {
                radio.reset_state();
                wired.reset_state();
                let mut hot = sine(997.0, 1.0, 0.12, rate);
                for ch in hot.iter_mut().skip(1).step_by(2) {
                    *ch *= -0.5;
                }
                let mut baseline = hot.clone();
                for chunk in hot.chunks_mut(frames * 2) {
                    radio.process(chunk);
                }
                for chunk in baseline.chunks_mut(frames * 2) {
                    wired.process(chunk);
                }
                let peak = measured_true_peak(&hot);
                assert!(
                    peak <= 10_f64.powf(-2.0 / 20.0),
                    "rate={rate}, block={frames}, peak={peak}"
                );
                assert!(peak > 0.7 && measured_true_peak(&baseline) > peak * 1.1);
                assert!(hot.as_chunks::<2>().0.iter().all(|s| s[0] == -2.0 * s[1]));
            }
            assert!(
                radio
                    .describe()
                    .iter()
                    .any(|stage| stage.name.contains("-2.0 dBTP"))
            );
            radio.set_bluetooth_headroom(false);
            radio.reset_state();
            wired.reset_state();
            let mut hot = sine(940.0, 0.97, 0.1, rate);
            let mut reference = hot.clone();
            wired.process(&mut reference);
            radio.process(&mut hot);
            assert_eq!(hot, reference);
        }
    }

    #[test]
    fn bluetooth_guard_respects_bypass_and_disabled_limiter() {
        for (enabled, pure_direct, limiter) in [
            (false, false, true),
            (true, true, true),
            (true, false, false),
        ] {
            let mut p = EqProcessor::new(SR);
            let mut eq = settings([0.0; 10], 0.0, false);
            eq.enabled = enabled;
            eq.pure_direct = pure_direct;
            eq.true_peak_limiter = limiter;
            p.apply_settings(&eq);
            let mut guarded = p.clone();
            guarded.set_bluetooth_headroom(true);
            let mut out = sine(1120.0, 0.99, 0.1, SR);
            let mut reference = out.clone();
            p.process(&mut reference);
            guarded.process(&mut out);
            assert_eq!(reference, out);
            assert_eq!(guarded.describe(), p.describe());
        }
    }

    #[test]
    fn limiter_keeps_tone_crests_after_replaygain_releases_a_track_cap() {
        let mut eq = settings([0.0; 10], 0.0, true);
        eq.true_peak_limiter = true;
        let mut processor = EqProcessor::new(SR);
        processor.apply_settings(&eq);
        processor.set_track_loudness_with_peak(Some(-24.0), Some(0.8));
        let mut samples = sine(440.0, 0.5, 0.03, SR);
        let block = 2 * 512;
        samples.truncate(2 * block);
        processor.process(&mut samples[..block]);
        processor.set_track_loudness_with_peak(Some(-24.0), None);
        processor.process(&mut samples[block..]);
        let crest = samples[block..]
            .iter()
            .copied()
            .map(f32::abs)
            .fold(0.0, f32::max);
        assert!(crest > 0.85, "released peak was {crest}");
        assert!(measured_true_peak(&samples) <= TRUE_PEAK_CEILING + 1e-7);
    }

    #[test]
    fn limiter_bounds_stereo_transients_even_at_callback_edges() {
        let mut eq = settings([0.0; 10], 0.0, false);
        eq.true_peak_limiter = true;
        let edge = MAX_DSP_BLOCK_FRAMES;
        let mut input = vec![0.0_f32; (edge + 256) * 2];
        for (i, value) in [1.0, 0.93, -0.88, -0.92, 0.9, 0.87].into_iter().enumerate() {
            let f = (edge - 1 + i) * 2;
            input[f] = value;
            input[f + 1] = -0.25 * value;
        }
        for rate in [44_100, 48_000, 96_000] {
            let render = |block_frames: usize| {
                let mut proc = EqProcessor::new(rate);
                proc.apply_settings(&eq);
                let mut out = input.clone();
                for block in out.chunks_mut(block_frames * 2) {
                    proc.process(block);
                }
                out
            };
            let peaks = [edge + 256, 1, 3, 47].map(|block_frames| {
                let out = render(block_frames);
                let attack = &out[(edge - 1) * 2..(edge + 5) * 2];
                assert!(attack[0] > 0.5, "transient was delayed or muted");
                let gains: Vec<_> = attack
                    .iter()
                    .step_by(2)
                    .zip(input[(edge - 1) * 2..].iter().step_by(2))
                    .map(|(out, dry)| out / dry)
                    .collect();
                let gain_spread = gains.iter().copied().fold(f32::MIN, f32::max)
                    - gains.iter().copied().fold(f32::MAX, f32::min);
                assert!(
                    gain_spread < 0.08,
                    "{rate} Hz block {block_frames}: transient gains {gains:?}"
                );
                for frame in out.as_chunks::<2>().0 {
                    assert_eq!(frame[1], -0.25 * frame[0], "stereo gain diverged");
                }
                (block_frames, measured_true_peak(&out))
            });
            assert!(
                peaks
                    .iter()
                    .all(|(_, peak)| *peak <= TRUE_PEAK_CEILING + 1e-7),
                "{rate} Hz peak by callback length: {peaks:?}"
            );
        }
    }

    #[test]
    fn flat_quiet_audio_stays_identical_across_rates_and_short_blocks() {
        let eq = settings([0.0; 10], 0.0, false);
        for rate in [44_100, 48_000, 96_000] {
            let mut reference = EqProcessor::new(rate);
            reference.apply_settings(&eq);
            let mut input = sine(rate as f32 / 4.0, 0.4, 0.01, rate);
            for frame in input.as_chunks_mut::<2>().0 {
                frame[1] *= -0.25;
            }
            let mut expected = input.clone();
            reference.process(&mut expected);
            for block_frames in [1, 3, 47] {
                let mut protected = EqProcessor::new(rate);
                protected.apply_settings(&EqSettings {
                    auto_headroom: true,
                    true_peak_limiter: true,
                    ..eq.clone()
                });
                let mut actual = input.clone();
                for block in actual.chunks_mut(block_frames * 2) {
                    protected.process(block);
                }
                assert!(expected == actual, "{rate} Hz, block {block_frames}");
            }
        }
    }

    #[test]
    fn limiter_contains_asymmetric_transients_across_changing_block_sizes() {
        let mut eq = settings([0.0; 10], 0.0, false);
        eq.true_peak_limiter = true;
        let mut seed = 0x3870_2638_u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed as i32) as f32 / 2_147_483_648.0
        };
        let input: Vec<f32> = (0..12_000)
            .flat_map(|i| {
                let gain = if i % 143 < 12 { 3.0 } else { 0.68 };
                [noise() * gain, noise() * gain]
            })
            .collect();
        assert!(measured_true_peak(&input) > 2.0);
        for rate in [44_100, 48_000, 96_000] {
            for sizes in [&[1, 2, 11, 3, 12, 1][..], &[96, 257, 1, 511, 17, 2048]] {
                let mut output = input.clone();
                let mut processor = EqProcessor::new(rate);
                processor.apply_settings(&eq);
                let mut rest = output.as_mut_slice();
                for &frames in sizes.iter().cycle() {
                    if rest.is_empty() {
                        break;
                    }
                    let (block, tail) = rest.split_at_mut((frames * 2).min(rest.len()));
                    processor.process(block);
                    rest = tail;
                }
                assert!(output.iter().all(|sample| sample.is_finite()));
                let peak = measured_true_peak(&output);
                assert!(
                    (0.5..=TRUE_PEAK_CEILING + 1e-7).contains(&peak),
                    "{rate} Hz with {sizes:?}: {peak}"
                );
            }
        }
    }

    #[test]
    fn extreme_eq_output_remains_finite_and_true_peak_limited() {
        let mut eq = settings([12.0; 10], 12.0, false);
        eq.auto_headroom = true;
        eq.true_peak_limiter = true;
        for rate in [44_100, 48_000, 96_000] {
            let mut input = sine(47.0, 0.8, 0.08, rate);
            for (i, frame) in input.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                frame[0] += [0.2, 0.2, -0.2, -0.2][i % 4];
                frame[1] *= -0.5;
            }
            let mut proc = EqProcessor::new(rate);
            proc.apply_settings(&eq);
            for block in input.chunks_mut(14) {
                proc.process(block);
            }
            assert!(input.iter().all(|sample| sample.is_finite()));
            let peak = measured_true_peak(&input);
            assert!(
                (0.5..=TRUE_PEAK_CEILING + 1e-7).contains(&peak),
                "{rate} Hz: {peak}"
            );
        }
    }

    #[test]
    fn describe_reports_pure_direct_or_active_stages() {
        let mut proc = EqProcessor::new(SR);
        let mut eq = settings([0.0; 10], 0.0, true);
        eq.pure_direct = true;
        proc.apply_settings(&eq);
        let stages = proc.describe();
        assert_eq!(stages.len(), 1);
        assert_eq!(stages[0].name, "Pure Direct Bypass");

        eq.pure_direct = false;
        eq.bands_db[2] = 4.5;
        eq.bass_boost = 3.0;
        eq.auto_headroom = true;
        eq.true_peak_limiter = true;
        eq.crossfeed = "default".into();
        proc.set_track_loudness_lkfs(Some(-11.0));
        proc.apply_settings(&eq);
        let names: Vec<String> = proc.describe().into_iter().map(|s| s.name).collect();
        assert!(names.contains(&"K-Weighted Loudness".to_string()));
        assert!(names.contains(&"Auto-Headroom".to_string()));
        assert!(names.contains(&"10-Band f64 Parametric EQ".to_string()));
        assert!(names.contains(&"Low-Shelf Bass Boost".to_string()));
        assert!(names.contains(&"BS2B Crossfeed".to_string()));
        assert!(names.contains(&"4x True-Peak Limiter (-1.0 dBTP)".to_string()));
    }

    #[test]
    fn gapless_lkfs_update_ramps_smoothly_over_10ms() {
        let eq = settings([0.0; 10], 0.0, true);
        let mut proc = EqProcessor::new(SR);
        proc.set_track_loudness_lkfs(Some(-8.0)); // -6 dB -> ~0.5012
        proc.apply_settings(&eq);

        // Process initial AC tone block so processor is mid-stream.
        let full = sine(1000.0, 0.4, 0.025, SR);
        let split = 64 * 2;
        let mut init_buf = full[..split].to_vec();
        proc.process(&mut init_buf);
        let prev_l = init_buf[init_buf.len() - 2];

        // Seam transition to quiet track (-20 LKFS -> +6 dB -> ~1.995).
        proc.set_track_loudness_lkfs(Some(-20.0));
        let mut seam_buf = full[split..].to_vec();
        proc.process(&mut seam_buf);

        // First sample after seam must NOT jump immediately by 4x (~1.995/0.501).
        let step_at_seam = (seam_buf[0] - prev_l).abs();
        assert!(
            step_at_seam < 0.06,
            "seam jumped too sharply: {prev_l} -> {} (step={step_at_seam})",
            seam_buf[0]
        );

        // After 10 ms (480 frames), tail RMS converges to -14 LUFS (+6 dB over 0.4).
        let tail = &seam_buf[500 * 2..];
        let tail_rms = (tail
            .iter()
            .map(|s| f64::from(*s) * f64::from(*s))
            .sum::<f64>()
            / tail.len() as f64)
            .sqrt();
        let expected_rms = (0.4 * 10f64.powf(6.0 / 20.0)) / std::f64::consts::SQRT_2;
        assert!(
            (tail_rms - expected_rms).abs() < 1e-2,
            "did not converge after 10ms ramp: {tail_rms} vs {expected_rms}"
        );
    }

    #[test]
    fn non_finite_samples_are_sanitized_and_recover() {
        let mut eq = settings([0.0; 10], 3.0, true);
        eq.bands_db[5] = 6.0;
        eq.auto_headroom = true;
        eq.true_peak_limiter = true;
        eq.crossfeed = "default".into();

        let mut proc = EqProcessor::new(SR);
        proc.apply_settings(&eq);

        let mut buf = vec![f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.25];
        buf.extend(std::iter::repeat_n(0.25_f32, 256));
        proc.process(&mut buf);
        assert!(
            buf.iter().all(|s| s.is_finite()),
            "non-finite output escaped EqProcessor::process"
        );

        let mut clean = sine(1000.0, 0.25, 0.25, SR);
        proc.process(&mut clean);
        assert!(
            clean.iter().all(|s| s.is_finite()),
            "subsequent audio remained non-finite"
        );
        let tail = &clean[clean.len() / 2..];
        let tail_rms = (tail
            .iter()
            .map(|s| f64::from(*s) * f64::from(*s))
            .sum::<f64>()
            / tail.len() as f64)
            .sqrt();
        assert!(
            tail_rms > 0.05 && tail_rms.is_finite(),
            "audio did not recover cleanly after non-finite burst: tail_rms={tail_rms}"
        );

        let mut lim = TruePeakLimiter::new(SR as f64);
        let mut bad_work = [
            [f64::NAN, f64::INFINITY],
            [f64::NEG_INFINITY, 0.5],
            [0.2, 0.2],
        ];
        lim.process_stereo_f64(&mut bad_work);
        assert!(bad_work.iter().flatten().all(|s| s.is_finite()));
        assert!(!soft_clip(f64::NAN).is_nan());
        assert!(!soft_clip(f64::INFINITY).is_nan());
        assert!(!soft_clip(f64::NEG_INFINITY).is_nan());
    }

    #[test]
    fn auto_headroom_accounts_for_overlapping_adjacent_bands() {
        let mut single = [0.0_f32; 10];
        single[4] = 12.0;
        let mut eq = settings(single, 0.0, false);
        eq.auto_headroom = true;
        let mut proc = EqProcessor::new(SR);
        proc.apply_settings(&eq);
        let single_gain = proc.auto_headroom_gain;

        eq.bands_db[5] = 12.0;
        proc.apply_settings(&eq);
        let adjacent_gain = proc.auto_headroom_gain;

        assert!(
            adjacent_gain < single_gain,
            "expected adjacent +12 dB bands to attenuate more than single band: adjacent={adjacent_gain}, single={single_gain}"
        );
        let floor_gain = 10f64.powf(-24.0 / 20.0) - 1e-6;
        assert!(
            adjacent_gain >= floor_gain,
            "adjacent gain {adjacent_gain} fell below -24 dB floor {floor_gain}"
        );
    }

    #[test]
    fn large_midstream_eq_and_headroom_jump_ramps_smoothly_without_step_click() {
        let mut eq = settings([0.0; 10], 0.0, false);
        eq.auto_headroom = true;
        let mut proc = EqProcessor::new(SR);
        proc.apply_settings(&eq);

        let full = sine(1000.0, 0.4, 0.04, SR);
        let split = 256 * 2;
        let mut first = full[..split].to_vec();
        proc.process(&mut first);
        let prev_sample = first[first.len() - 2];

        // Jump band 5 by +12 dB + bass +8 dB + crossfeed simultaneously mid-stream.
        eq.bands_db[5] = 12.0;
        eq.bass_boost = 8.0;
        eq.crossfeed = "jmeier".into();
        proc.apply_settings(&eq);

        let mut second = full[split..].to_vec();
        proc.process(&mut second);

        // At sample 0 after the jump, output must stay continuous (no sudden -12 dB/+12 dB click).
        let expected_next = full[split];
        let step_vs_unboosted = (second[0] - expected_next).abs();
        assert!(
            step_vs_unboosted < 0.05,
            "first post-update sample jumped before ramping: got {}, expected near {expected_next} (prev={prev_sample})",
            second[0]
        );
        // Sample-to-sample derivative across the seam stays bounded (no discontinuity).
        let seam_delta = (second[0] - prev_sample).abs();
        let max_sine_step = 2.0 * std::f32::consts::PI * 1000.0 / SR as f32 * 0.4 + 0.04;
        assert!(
            seam_delta <= max_sine_step,
            "seam discontinuity too large: {seam_delta} > {max_sine_step}"
        );
        assert!(second.iter().all(|s| s.is_finite()));
    }

    #[test]
    fn low_sample_rate_nyquist_eq_stays_stable() {
        let mut eq = settings([12.0; 10], 12.0, false);
        eq.true_peak_limiter = true;
        let mut proc = EqProcessor::new(8_000);
        proc.apply_settings(&eq);
        let mut buf = sine(1_000.0, 0.5, 0.1, 8_000);
        proc.process(&mut buf);
        assert!(
            buf.iter()
                .all(|s| s.is_finite() && (-1.0..=1.0).contains(s))
        );
    }

    #[test]
    fn replaygain_peak_headroom_clamp_caps_excessive_boost() {
        let mut eq = settings([0.0; 10], 0.0, true);
        eq.auto_headroom = false;
        eq.true_peak_limiter = false;
        let mut proc = EqProcessor::new(SR);
        proc.apply_settings(&eq);
        // -24 LUFS wants +10 dB (3.162x), but a track peak of 0.8 caps gain at 1.25x.
        proc.set_track_loudness_with_peak(Some(-24.0), Some(0.8));

        let mut buf = sine(1_000.0, 0.8, 0.1, SR);
        proc.process(&mut buf);
        let peak_out = buf.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        assert!(
            peak_out <= 1.02,
            "ReplayGain boost with peak clamp should not clip past unity: {peak_out}"
        );
    }

    #[test]
    fn replaygain_peak_cap_persists_across_reset_state() {
        let mut eq = settings([0.0; 10], 0.0, true);
        eq.auto_headroom = false;
        eq.true_peak_limiter = false;
        let mut proc = EqProcessor::new(SR);
        proc.apply_settings(&eq);
        proc.set_track_loudness_with_peak(Some(-24.0), Some(0.8));

        let input = sine(1_000.0, 0.2, 0.05, SR);
        let mut before = input.clone();
        proc.process(&mut before);
        let peak_before = before.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));

        proc.reset_state();
        let mut after = input;
        proc.process(&mut after);
        let peak_after = after.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));

        // Expected peak is 0.2 * min(3.162, 1/0.8=1.25) ~= 0.25 (+ DC blocker settles similarly).
        assert!(
            (peak_before - peak_after).abs() < 0.01 && peak_after <= 0.28,
            "peak cap dropped on reset_state: before={peak_before}, after={peak_after}"
        );
    }

    fn measured_true_peak_f64(stereo: &[[f64; 2]]) -> f64 {
        let mut fir = [TruePeak4xFir::new(), TruePeak4xFir::new()];
        stereo
            .iter()
            .chain(std::iter::repeat_n(&[0.0; 2], TRUE_PEAK_FIR_TAIL))
            .map(|frame| fir[0].process(frame[0]).max(fir[1].process(frame[1])))
            .fold(0.0, f64::max)
    }

    #[test]
    fn true_peak_limiter_unity_fast_path_is_bit_exact_and_recovers_after_limiting() {
        let quiet_frame = |i: usize| -> [f64; 2] {
            let t = i as f64 / SR as f64;
            let l = 0.34 * (std::f64::consts::TAU * 997.0 * t).sin()
                + 0.11 * (std::f64::consts::TAU * 3_133.0 * t).cos();
            let r = -0.29 * (std::f64::consts::TAU * 1_423.0 * t).sin()
                + 0.07 * (std::f64::consts::TAU * 5_270.0 * t).cos();
            [l, r]
        };

        for block_frames in [1_usize, 3, 11, 47, 512] {
            let mut lim = TruePeakLimiter::new(SR as f64);
            assert!(lim.tail_is_unity);

            let quiet_in: Vec<[f64; 2]> = (0..1_024).map(quiet_frame).collect();
            let mut quiet_out = quiet_in.clone();
            for chunk in quiet_out.chunks_mut(block_frames) {
                lim.process_stereo_f64(chunk);
            }
            assert!(lim.tail_is_unity);
            assert_eq!(lim.gain_env, 1.0);
            for (got, want) in quiet_out.iter().zip(quiet_in.iter()) {
                assert_eq!(got[0].to_bits(), want[0].to_bits());
                assert_eq!(got[1].to_bits(), want[1].to_bits());
            }

            let isp_pattern = [-1.05_f64, 1.05, 1.05, -1.05];
            let mut stream: Vec<[f64; 2]> = Vec::with_capacity(75_000);
            stream.extend((0..256).map(|i| {
                let v = isp_pattern[i % 4];
                [v, -0.5 * v]
            }));
            let recovery_start = stream.len();
            let recovery_len = (SR as usize * 3) / 2;
            stream.extend((0..recovery_len).map(|i| quiet_frame(2_000 + i)));
            let post_quiet_start = stream.len();
            let post_quiet_in: Vec<[f64; 2]> = (0..512).map(|i| quiet_frame(100_000 + i)).collect();
            stream.extend_from_slice(&post_quiet_in);

            let mut saw_non_unity_tail = false;
            let mut unity_frames_since_gain_recovered = 0_usize;
            for (chunk_idx, chunk) in stream.chunks_mut(block_frames).enumerate() {
                lim.process_stereo_f64(chunk);
                if !lim.tail_is_unity {
                    saw_non_unity_tail = true;
                }
                if block_frames == 1 && chunk_idx >= recovery_start && chunk_idx < post_quiet_start
                {
                    if lim.gain_env == 1.0 {
                        unity_frames_since_gain_recovered += 1;
                        if unity_frames_since_gain_recovered < TRUE_PEAK_FIR_TAIL {
                            assert!(
                                !lim.tail_is_unity,
                                "tail_is_unity became true after only {unity_frames_since_gain_recovered} unity frames"
                            );
                        } else {
                            assert!(lim.tail_is_unity);
                        }
                    } else {
                        unity_frames_since_gain_recovered = 0;
                        assert!(!lim.tail_is_unity);
                    }
                }
            }

            assert!(saw_non_unity_tail);
            assert!(
                lim.tail_is_unity,
                "block={block_frames} did not recover tail_is_unity"
            );
            assert_eq!(
                lim.gain_env, 1.0,
                "block={block_frames} did not recover unity gain"
            );
            let tp = measured_true_peak_f64(&stream);
            assert!(
                tp <= lim.output_limit + 1e-12,
                "block={block_frames} exceeded true-peak limit: {tp} > {}",
                lim.output_limit
            );
            for (got, want) in stream[post_quiet_start..].iter().zip(post_quiet_in.iter()) {
                assert_eq!(
                    got[0].to_bits(),
                    want[0].to_bits(),
                    "post-recovery L not bit-exact for block={block_frames}"
                );
                assert_eq!(
                    got[1].to_bits(),
                    want[1].to_bits(),
                    "post-recovery R not bit-exact for block={block_frames}"
                );
            }
        }
    }

    fn process_block_unconditional_10band_f64(
        proc: &mut EqProcessor,
        interleaved: &[[f32; 2]],
    ) -> Vec<[f64; 2]> {
        if !proc.has_processed_audio {
            proc.has_processed_audio = true;
            for ch in 0..2 {
                for filter in proc.bands[ch].iter_mut() {
                    filter.has_processed = true;
                }
                proc.shelf[ch].has_processed = true;
            }
        }
        let has_static = proc.track_loudness_lkfs.is_some();
        let mut out = Vec::with_capacity(interleaved.len());
        for &[in_l, in_r] in interleaved {
            let mut l = proc.dc_blocker[0].process(if in_l.is_finite() {
                f64::from(in_l)
            } else {
                0.0
            });
            let mut r = proc.dc_blocker[1].process(if in_r.is_finite() {
                f64::from(in_r)
            } else {
                0.0
            });
            if proc.loudness_norm || proc.loudness_mix.is_active() {
                let raw_gain = if has_static {
                    proc.static_gain.next()
                } else {
                    let kl = proc.k_weight[0].process(l);
                    let kr = proc.k_weight[1].process(r);
                    let p = 0.5 * (kl * kl + kr * kr);
                    proc.rms_env += proc.rms_window * (p - proc.rms_env);
                    let target_gain =
                        (TARGET_RMS / proc.rms_env.max(RMS_FLOOR).sqrt()).clamp(GAIN_MIN, GAIN_MAX);
                    let gcoef = if target_gain > proc.gain_env {
                        proc.gain_attack
                    } else {
                        proc.gain_release
                    };
                    proc.gain_env += gcoef * (target_gain - proc.gain_env);
                    proc.static_gain.snap(proc.gain_env);
                    proc.gain_env
                };
                let mix = proc.loudness_mix.next();
                let g = 1.0 + mix * (raw_gain - 1.0);
                l *= g;
                r *= g;
            }
            let headroom = proc.headroom_ramp.next();
            l *= headroom;
            r *= headroom;
            for filter in proc.bands[0].iter_mut() {
                l = filter.process_f64(l);
            }
            for filter in proc.bands[1].iter_mut() {
                r = filter.process_f64(r);
            }
            l = proc.shelf[0].process_f64(l);
            r = proc.shelf[1].process_f64(r);
            let (cl, cr) = proc.crossfeed.process_stereo(l, r);
            out.push([cl, cr]);
        }
        out
    }

    #[test]
    fn flat_band_and_shelf_bypass_matches_full_evaluation_and_settles_after_ringout() {
        let block_frames = 64_usize;
        let total_blocks = 56_usize;
        let total_frames = block_frames * total_blocks;
        let signal: Vec<f32> = (0..total_frames)
            .flat_map(|i| {
                let t = i as f64 / f64::from(SR);
                let l = 0.18 * (std::f64::consts::TAU * 55.0 * t).sin()
                    + 0.15 * (std::f64::consts::TAU * 440.0 * t).cos()
                    + 0.10 * (std::f64::consts::TAU * 3_200.0 * t).sin();
                let r = 0.16 * (std::f64::consts::TAU * 62.0 * t).cos()
                    - 0.14 * (std::f64::consts::TAU * 880.0 * t).sin()
                    + 0.09 * (std::f64::consts::TAU * 4_500.0 * t).cos();
                [l as f32, r as f32]
            })
            .collect();

        let mut eq = settings([0.0; 10], 0.0, false);
        eq.auto_headroom = true;
        eq.true_peak_limiter = false;
        eq.crossfeed = "default".into();

        let mut opt = EqProcessor::new(SR);
        let mut full = EqProcessor::new(SR);
        opt.apply_settings(&eq);
        full.apply_settings(&eq);

        assert_eq!(opt.band_gain_active, 0);
        assert!(!opt.shelf_gain_active);
        assert_eq!(opt.active_bands_mask(), 0);
        assert!(!opt.is_shelf_active());

        let mut prev_out = None::<[f64; 2]>;
        let mut saw_ringout_active = false;
        let mut settled_block = None::<usize>;

        for b in 0..total_blocks {
            if b == 8 {
                eq.bands_db[1] = 7.5;
                eq.bands_db[6] = -6.5;
                eq.bass_boost = 5.0;
                opt.apply_settings(&eq);
                full.apply_settings(&eq);
                let expected_mask = (1_u16 << 1) | (1_u16 << 6);
                assert_eq!(opt.band_gain_active, expected_mask);
                assert!(opt.shelf_gain_active);
                assert_eq!(opt.active_bands_mask(), expected_mask);
                assert!(opt.is_shelf_active());
            } else if b == 24 {
                eq.bands_db = [0.0; 10];
                eq.bass_boost = 0.0;
                opt.apply_settings(&eq);
                full.apply_settings(&eq);
                assert_eq!(opt.band_gain_active, 0);
                assert!(!opt.shelf_gain_active);
                assert_eq!(opt.active_bands_mask(), (1_u16 << 1) | (1_u16 << 6));
                assert!(opt.is_shelf_active());
            } else if b == 44 {
                assert!(
                    settled_block.is_some(),
                    "active->flat transition never settled into bypass during live playback"
                );
                assert_eq!(opt.active_bands_mask(), 0);
                assert!(!opt.is_shelf_active());
                eq.bands_db[3] = 6.0;
                opt.apply_settings(&eq);
                full.apply_settings(&eq);
                assert_eq!(opt.active_bands_mask(), 1_u16 << 3);
            }

            if (24..44).contains(&b) {
                if opt.active_bands_mask() != 0 || opt.is_shelf_active() {
                    saw_ringout_active = true;
                } else if settled_block.is_none() {
                    settled_block = Some(b);
                    for ch in 0..2 {
                        for filter in &opt.bands[ch] {
                            assert!(filter.is_settled_silent());
                        }
                        assert!(opt.shelf[ch].is_settled_silent());
                    }
                }
            }

            let start = b * block_frames * 2;
            let end = start + block_frames * 2;
            let mut opt_chunk = signal[start..end].to_vec();
            let ref_frames =
                process_block_unconditional_10band_f64(&mut full, opt_chunk.as_chunks::<2>().0);
            opt.process(&mut opt_chunk);
            let opt_f64 = &opt.work_f64[..block_frames];

            for (f, (got, want)) in opt_f64.iter().zip(ref_frames.iter()).enumerate() {
                let diff_l = (got[0] - want[0]).abs();
                let diff_r = (got[1] - want[1]).abs();
                assert!(
                    diff_l < 1e-12 && diff_r < 1e-12,
                    "block={b} frame={f}: opt={got:?} vs full={want:?} (diff_l={diff_l:e}, diff_r={diff_r:e})"
                );
                if let Some(prev) = prev_out {
                    let step_l = (got[0] - prev[0]).abs();
                    let step_r = (got[1] - prev[1]).abs();
                    assert!(
                        step_l < 0.15 && step_r < 0.15,
                        "click discontinuity at block={b} frame={f}: step_l={step_l}, step_r={step_r}"
                    );
                }
                prev_out = Some(*got);
            }
        }

        assert!(saw_ringout_active);
        assert!(settled_block.is_some());
    }
}
