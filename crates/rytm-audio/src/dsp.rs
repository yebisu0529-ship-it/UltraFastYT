//! Audiophile DSP chain for `rytm-audio`.
//!
//! Implements, in order:
//! 1. A 10-band stereo peaking EQ (RBJ Audio EQ Cookbook biquads) driven by
//!    [`rytm_core::EQ_FREQUENCIES_HZ`].
//! 2. A bass-boost low-shelf "warmth" stage.
//! 3. A loudness normalizer: a per-sample RMS envelope follower smoothed with
//!    fast attack / slow release, driving the signal toward an RMS target that
//!    approximates −14 LUFS.
//! 4. A `tanh` soft-clipping limiter that guarantees the output never exceeds
//!    `[-1.0, 1.0]`.

use rytm_core::{EqSettings, EQ_FREQUENCIES_HZ};

/// Quality factor for the peaking EQ bands (Audio EQ Cookbook recommends 1.0-1.2
/// for graphic EQ stages).
const PEAKING_Q: f64 = 1.1;

/// Corner frequency of the bass-boost low shelf. Frequencies well below this are
/// lifted by the full `bass_boost` amount.
const BASS_SHELF_HZ: f64 = 80.0;

/// RMS target approximating an integrated loudness of −14 LUFS. True LUFS uses
/// K-weighting; an unweighted RMS level of `10^(-14/20)` is the standard first
/// order approximation. (`10^-0.7`, precomputed because `powf` is not `const`.)
const TARGET_RMS: f64 = 0.199_526_231_496_887_97;

/// Authority limits of the loudness normalizer (±12 dB), so silence is never
/// blown up and quiet passages are not crushed.
const GAIN_MIN: f64 = 0.25;
const GAIN_MAX: f64 = 4.0;

/// Time constant of the symmetric RMS level window feeding the normalizer.
const RMS_WINDOW_TAU_SECS: f64 = 0.050;
/// Gain-riding smoothing: fast up on attacks, slow back down.
const GAIN_ATTACK_TAU_SECS: f64 = 0.010;
const GAIN_RELEASE_TAU_SECS: f64 = 0.050;

/// Threshold above which the soft limiter engages (transparent below this).
const LIMITER_KNEE: f64 = 0.95;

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

    /// Configure as a peaking EQ at `f0` Hz with `gain_db` (may be negative).
    pub fn set_peaking(&mut self, f0: f64, gain_db: f64, sample_rate: f64) {
        self.coeffs = BiquadCoeffs::peaking(f0, gain_db, PEAKING_Q, sample_rate);
        self.reset();
    }

    /// Configure as a low shelf at `f0` Hz with `gain_db`.
    pub fn set_low_shelf(&mut self, f0: f64, gain_db: f64, sample_rate: f64) {
        self.coeffs = BiquadCoeffs::low_shelf(f0, gain_db, sample_rate);
        self.reset();
    }

    /// Clear filter state (on seek / restart).
    pub fn reset(&mut self) {
        self.x1 = 0.0;
        self.x2 = 0.0;
        self.y1 = 0.0;
        self.y2 = 0.0;
    }

    /// Process one sample, returning the filtered value.
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let b = &self.coeffs;
        let xf = x as f64;
        let y = b.b0 * xf + b.b1 * self.x1 + b.b2 * self.x2 - b.a1 * self.y1 - b.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = xf;
        self.y2 = self.y1;
        self.y1 = y;
        y as f32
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

/// The complete stereo EQ / loudness / limiter chain.
#[derive(Debug, Clone)]
pub struct EqProcessor {
    sample_rate: f64,
    // 10 peaking bands, one filter per channel.
    bands: [Vec<BiquadFilter>; 2],
    // Bass-boost low shelf, one filter per channel.
    shelf: [BiquadFilter; 2],
    // Snapshot of the active configuration.
    enabled: bool,
    bands_db: [f32; 10],
    bass_boost: f32,
    loudness_norm: bool,
    // Loudness envelope state.
    rms_window: f64,
    gain_attack: f64,
    gain_release: f64,
    rms_env: f64,
    gain_env: f64,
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
            enabled: false,
            bands_db: [0.0; 10],
            bass_boost: 0.0,
            loudness_norm: false,
            rms_window: smoothing_coef(RMS_WINDOW_TAU_SECS, sr),
            gain_attack: smoothing_coef(GAIN_ATTACK_TAU_SECS, sr),
            gain_release: smoothing_coef(GAIN_RELEASE_TAU_SECS, sr),
            rms_env: 0.0,
            gain_env: 1.0,
        };
        proc.apply_settings(&EqSettings::default());
        proc
    }

    /// Push new user settings; biquad coefficients are recomputed when anything
    /// relevant changed.
    pub fn apply_settings(&mut self, eq: &EqSettings) {
        let changed = self.enabled != eq.enabled
            || self.bands_db != eq.bands_db
            || self.bass_boost != eq.bass_boost
            || self.loudness_norm != eq.loudness_norm;
        self.enabled = eq.enabled;
        self.bands_db = eq.bands_db;
        self.bass_boost = eq.bass_boost;
        self.loudness_norm = eq.loudness_norm;
        if changed {
            let sr = self.sample_rate;
            for filters in self.bands.iter_mut() {
                for (filter, (freq, gain)) in filters
                    .iter_mut()
                    .zip(EQ_FREQUENCIES_HZ.iter().zip(eq.bands_db.iter()))
                {
                    filter.set_peaking(f64::from(*freq), f64::from(*gain), sr);
                }
            }
            for shelf in self.shelf.iter_mut() {
                shelf.set_low_shelf(BASS_SHELF_HZ, f64::from(eq.bass_boost), sr);
            }
            self.reset_state();
        }
    }

    /// True when the whole chain is a pass-through.
    pub fn is_bypassed(&self) -> bool {
        !self.enabled
    }

    /// Clear envelope and filter state (seek / restart).
    pub fn reset_state(&mut self) {
        for ch in 0..2 {
            for filter in self.bands[ch].iter_mut() {
                filter.reset();
            }
            self.shelf[ch].reset();
        }
        self.rms_env = 0.0;
        self.gain_env = 1.0;
    }

    /// Process an interleaved stereo buffer in place.
    pub fn process(&mut self, interleaved: &mut [f32]) {
        if self.is_bypassed() {
            return;
        }
        for i in 0..interleaved.len() {
            let ch = i & 1;
            let mut x = interleaved[i] as f64;

            // 1. Ten peaking bands.
            for filter in self.bands[ch].iter_mut() {
                x = filter.process(x as f32) as f64;
            }
            // 2. Bass boost shelf.
            x = self.shelf[ch].process(x as f32) as f64;

            // 3. Loudness normalization toward the −14 LUFS RMS approximation.
            // The level estimate is a symmetric one-pole RMS window (50 ms),
            // unbiased on sustained tones; the applied gain is smoothed
            // asymmetrically (fast up, slow down) so the ride is click-free.
            if self.loudness_norm {
                let p = x * x;
                self.rms_env += self.rms_window * (p - self.rms_env);
                // rms_env tracks mean square; the gain is TARGET_RMS / RMS.
                let target_gain =
                    (TARGET_RMS / self.rms_env.max(RMS_FLOOR).sqrt()).clamp(GAIN_MIN, GAIN_MAX);
                let gcoef =
                    if target_gain > self.gain_env { self.gain_attack } else { self.gain_release };
                self.gain_env += gcoef * (target_gain - self.gain_env);
                x *= self.gain_env;
            }

            // 4. Soft-clipping limiter: never leaves [-1.0, 1.0].
            interleaved[i] = soft_clip(x) as f32;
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
}
