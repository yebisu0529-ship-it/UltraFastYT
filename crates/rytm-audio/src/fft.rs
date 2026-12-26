//! Real-time spectrum analysis for the visualizer.
//!
//! A 2048-point Hann-windowed FFT over the mixed-down mono signal, folded into
//! 64 logarithmically spaced frequency bands between 20 Hz and 20 kHz, each
//! normalized to `0.0..=1.0`, smoothed with a fast attack / graceful decay and
//! reduced to a scalar peak.

use rustfft::{Fft, FftPlanner, num_complex::Complex};
use std::collections::VecDeque;
use std::sync::Arc;

/// FFT frame length.
pub const FFT_SIZE: usize = 2048;
/// Number of logarithmically spaced output bands.
pub const NUM_BANDS: usize = 64;
/// Lower edge of the displayed spectrum (Hz).
pub const F_MIN_HZ: f64 = 20.0;
/// Upper edge of the displayed spectrum (Hz).
pub const F_MAX_HZ: f64 = 20_000.0;
/// Multiplier applied on every band edge step (`F_MAX / F_MIN`, split in 64 bands).
const BAND_RATIO: f64 = F_MAX_HZ / F_MIN_HZ;
/// How fast a band jumps toward a new value (attack blend factor per frame).
const ATTACK_BLEND: f32 = 0.55;
/// How fast a band falls back when the signal leaves (decay multiplier per frame).
const DECAY_FACTOR: f32 = 0.80;

/// Log-spaced band index for a frequency, the inverse of the analyzer's bin
/// mapping. Useful for tests and for highlighting UI regions.
pub fn band_index_for(freq_hz: f32, sample_rate: u32) -> usize {
    let max_hz = F_MAX_HZ.min(f64::from(sample_rate) / 2.0).max(F_MIN_HZ);
    let freq = f64::from(freq_hz).clamp(F_MIN_HZ, max_hz);
    let t = freq / F_MIN_HZ;
    let raw = (NUM_BANDS as f64) * t.ln() / BAND_RATIO.ln();
    raw.clamp(0.0, (NUM_BANDS - 1) as f64) as usize
}

/// Real-time FFT spectrum analyzer.
pub struct SpectrumAnalyzer {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    /// Mixed-down mono history (bounded ring in a deque).
    mono: VecDeque<f32>,
    scratch: Vec<Complex<f32>>,
    fft_scratch: Vec<Complex<f32>>,
    channel_count: usize,
    sample_rate: u32,
    band_magnitudes: Vec<f32>,
    smoothed: Vec<f32>,
    peak: f32,
}

impl SpectrumAnalyzer {
    /// Analyzer for interleaved stereo input at `sample_rate` Hz.
    pub fn new(sample_rate: u32) -> Self {
        Self::new_with_channels(sample_rate, 2)
    }

    /// Analyzer for arbitrary interleaved input, mixed down to mono before the FFT.
    pub fn new_with_channels(sample_rate: u32, channel_count: usize) -> Self {
        let channel_count = channel_count.max(1);
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);
        let fft_scratch = vec![Complex::new(0.0, 0.0); fft.get_inplace_scratch_len()];
        let window: Vec<f32> = (0..FFT_SIZE)
            .map(|n| {
                let t = std::f64::consts::TAU * (n as f64) / ((FFT_SIZE - 1) as f64);
                (0.5 - 0.5 * t.cos()) as f32
            })
            .collect();
        SpectrumAnalyzer {
            fft,
            window,
            mono: VecDeque::with_capacity(FFT_SIZE * 2),
            scratch: vec![Complex::new(0.0, 0.0); FFT_SIZE],
            fft_scratch,
            channel_count,
            sample_rate,
            band_magnitudes: vec![0.0; NUM_BANDS],
            smoothed: vec![0.0; NUM_BANDS],
            peak: 0.0,
        }
    }

    /// Feed interleaved samples (any length); runs the FFT on every complete
    /// window with 50% overlap.
    pub fn analyze(&mut self, interleaved: &[f32]) {
        let ch = self.channel_count;
        for frame in interleaved.chunks_exact(ch) {
            let mut sum = 0.0_f32;
            for &s in frame {
                if s.is_finite() {
                    sum += s;
                }
            }
            let avg = sum / ch as f32;
            self.mono.push_back(if avg.is_finite() { avg } else { 0.0 });
        }
        while self.mono.len() > FFT_SIZE * 2 {
            self.mono.pop_front();
        }
        while self.mono.len() >= FFT_SIZE {
            self.run_window();
            for _ in 0..FFT_SIZE / 2 {
                self.mono.pop_front();
            }
        }
    }

    /// Current smoothed bands and the scalar peak, both in `0.0..=1.0`.
    pub fn spectrum(&self) -> (Vec<f32>, f32) {
        (self.smoothed.clone(), self.peak)
    }

    /// Current smoothed bands without the peak.
    pub fn bands(&self) -> &[f32] {
        &self.smoothed
    }

    /// Drop accumulated history (on seek / restart).
    pub fn reset(&mut self) {
        self.mono.clear();
        self.band_magnitudes.iter_mut().for_each(|b| *b = 0.0);
        self.smoothed.iter_mut().for_each(|b| *b = 0.0);
        self.peak = 0.0;
    }

    /// FFT over the front `FFT_SIZE` mono samples.
    fn run_window(&mut self) {
        // Copy front window, remove DC, apply the Hann window.
        let mut mean = 0.0_f64;
        for (i, v) in self.mono.iter().take(FFT_SIZE).enumerate() {
            mean += f64::from(*v);
            self.scratch[i] = Complex::new(*v, 0.0);
        }
        mean /= FFT_SIZE as f64;
        for i in 0..FFT_SIZE {
            let w = self.window[i];
            let v = self.scratch[i].re - mean as f32;
            self.scratch[i] = Complex::new(v * w, 0.0);
        }

        self.fft
            .process_with_scratch(&mut self.scratch, &mut self.fft_scratch);

        // Fold bins into log-spaced bands; keep the strongest bin per band, and
        // linearly interpolate adjacent bins when a low band is narrower than a bin.
        self.band_magnitudes.iter_mut().for_each(|b| *b = 0.0);
        let nyquist = f64::from(self.sample_rate) / 2.0;
        let f_max = F_MAX_HZ.min(nyquist * 0.95);
        let bin_hz = nyquist / (FFT_SIZE / 2) as f64;
        if bin_hz > 0.0 && f_max >= F_MIN_HZ {
            let max_bin = FFT_SIZE / 2 - 1;
            let band_step = BAND_RATIO.powf(1.0 / NUM_BANDS as f64);
            let bin_mag_sq = |idx: usize| -> f32 {
                let c = self.scratch[idx];
                c.re * c.re + c.im * c.im
            };
            let mut lo_hz = F_MIN_HZ;
            for band in 0..NUM_BANDS {
                let hi_hz = lo_hz * band_step;
                if lo_hz > f_max {
                    break;
                }
                let hi_clamped = hi_hz.min(f_max);
                let first_bin = ((lo_hz / bin_hz).ceil() as usize).max(1);
                let last_bin = ((hi_clamped / bin_hz).floor() as usize).min(max_bin);
                if first_bin <= last_bin {
                    let mut best_sq = 0.0_f32;
                    for bin in first_bin..=last_bin {
                        let mag_sq = bin_mag_sq(bin);
                        if mag_sq > best_sq {
                            best_sq = mag_sq;
                        }
                    }
                    self.band_magnitudes[band] = best_sq.sqrt();
                } else {
                    let center_bin =
                        ((lo_hz * hi_clamped).sqrt() / bin_hz).clamp(0.0, max_bin as f64);
                    let k0 = center_bin.floor() as usize;
                    let k1 = (k0 + 1).min(max_bin);
                    let frac = (center_bin - k0 as f64) as f32;
                    self.band_magnitudes[band] =
                        bin_mag_sq(k0).sqrt() * (1.0 - frac) + bin_mag_sq(k1).sqrt() * frac;
                }
                lo_hz = hi_hz;
            }
        }

        // Normalize (Hann coherent gain: full-scale centered sine -> ~1.0),
        // then smooth with fast attack / graceful decay.
        let norm = (FFT_SIZE / 4) as f32;
        let mut peak = 0.0_f32;
        for i in 0..NUM_BANDS {
            let v = (self.band_magnitudes[i] / norm).clamp(0.0, 1.0);
            let s = &mut self.smoothed[i];
            *s = if v > *s {
                *s + (v - *s) * ATTACK_BLEND
            } else {
                *s * DECAY_FACTOR
            };
            if *s > peak {
                peak = *s;
            }
        }
        self.peak = peak;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 48_000;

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
    fn detects_440hz_peak_in_expected_log_band() {
        let mut an = SpectrumAnalyzer::new(SR);
        an.analyze(&stereo_sine(440.0, 0.8, 0.30, SR));
        let (bands, peak) = an.spectrum();
        let expected = band_index_for(440.0, SR);
        let argmax = bands
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .unwrap()
            .0;
        assert!(
            argmax.abs_diff(expected) <= 1,
            "440 Hz landed in band {argmax}, expected {expected}"
        );
        assert!(peak > 0.3, "peak {peak} too small for a strong sine");
        assert!((*bands.get(argmax).unwrap()) > 0.3, "band value too small");
    }

    #[test]
    fn detects_4khz_peak_in_expected_log_band() {
        let mut an = SpectrumAnalyzer::new(SR);
        an.analyze(&stereo_sine(4000.0, 0.8, 0.30, SR));
        let (bands, peak) = an.spectrum();
        let expected = band_index_for(4000.0, SR);
        let argmax = bands
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .unwrap()
            .0;
        assert!(
            argmax.abs_diff(expected) <= 1,
            "4 kHz landed in band {argmax}, expected {expected}"
        );
        assert!(peak > 0.3, "peak {peak} too small");
        // The two tones must land in clearly different bands (log spacing works).
        assert!(expected.abs_diff(band_index_for(440.0, SR)) > 8);
    }

    #[test]
    fn silence_stays_quiet() {
        let mut an = SpectrumAnalyzer::new(SR);
        an.analyze(&vec![0.0_f32; FFT_SIZE * 4]);
        let (bands, peak) = an.spectrum();
        assert!(peak < 0.02, "silence produced peak {peak}");
        assert!(bands.iter().all(|b| *b < 0.02));
    }

    #[test]
    fn decay_falls_gracefully_after_signal_stops() {
        let mut an = SpectrumAnalyzer::new(SR);
        an.analyze(&stereo_sine(1000.0, 0.8, 0.20, SR));
        let (bands, _) = an.spectrum();
        let hot_idx = band_index_for(1000.0, SR);
        let hot = bands[hot_idx];
        assert!(hot > 0.3, "signal band not lit: {hot}");
        // Feed silence and let the decay run.
        for _ in 0..8 {
            an.analyze(&vec![0.0_f32; FFT_SIZE]);
        }
        let (bands2, _) = an.spectrum();
        assert!(
            bands2[hot_idx] < hot * 0.5,
            "band did not decay: {} -> {}",
            hot,
            bands2[hot_idx]
        );
    }

    #[test]
    fn band_mapping_is_monotonic_and_bounded() {
        let mut last = 0;
        for f in [20.0_f32, 50.0, 200.0, 1000.0, 5000.0, 12000.0, 20000.0] {
            let b = band_index_for(f, SR);
            assert!(b >= last, "band mapping not monotonic at {f}");
            assert!(b < NUM_BANDS);
            last = b;
        }
        assert_eq!(band_index_for(10.0, SR), 0);
        assert_eq!(band_index_for(40000.0, SR), NUM_BANDS - 1);
    }

    #[test]
    fn partial_feed_does_not_panic() {
        let mut an = SpectrumAnalyzer::new(SR);
        an.analyze(&stereo_sine(440.0, 0.8, 0.02, SR)); // less than one window
        let (bands, peak) = an.spectrum();
        assert_eq!(bands.len(), NUM_BANDS);
        // No full window yet: nothing should have been analyzed.
        assert!(peak < 0.02);
        assert!(an.bands().iter().all(|b| *b < 0.02));
    }

    #[test]
    fn front_window_progression_processes_earlier_half_of_batch() {
        let mut an = SpectrumAnalyzer::new(SR);
        let mut buf = Vec::with_capacity(FFT_SIZE * 4);
        for i in 0..FFT_SIZE {
            let v = (std::f32::consts::TAU * 1000.0 * (i as f32) / SR as f32).sin() * 0.8;
            buf.push(v);
            buf.push(v);
        }
        buf.resize(FFT_SIZE * 4, 0.0);
        an.analyze(&buf);
        let (bands, _) = an.spectrum();
        let idx = band_index_for(1000.0, SR);
        assert!(
            bands[idx] > 0.25,
            "1 kHz front window was skipped or overwritten: band {idx} = {}",
            bands[idx]
        );
    }

    #[test]
    fn non_finite_samples_do_not_corrupt_fft() {
        let mut an = SpectrumAnalyzer::new(SR);
        let mut bad = Vec::with_capacity(FFT_SIZE * 4);
        for i in 0..(FFT_SIZE * 2) {
            match i % 3 {
                0 => {
                    bad.push(f32::NAN);
                    bad.push(f32::INFINITY);
                }
                1 => {
                    bad.push(f32::NEG_INFINITY);
                    bad.push(f32::NAN);
                }
                _ => {
                    bad.push(0.0);
                    bad.push(0.0);
                }
            }
        }
        an.analyze(&bad);
        let (bands_bad, peak_bad) = an.spectrum();
        assert!(peak_bad.is_finite());
        assert!(bands_bad.iter().all(|b| b.is_finite()));
        assert!(peak_bad < 0.02);

        an.analyze(&stereo_sine(1000.0, 0.8, 0.20, SR));
        let (bands_ok, peak_ok) = an.spectrum();
        assert!(peak_ok.is_finite());
        assert!(bands_ok.iter().all(|b| b.is_finite()));
        assert!(bands_ok[band_index_for(1000.0, SR)] > 0.3);
    }

    #[test]
    fn low_sample_rate_does_not_panic_and_sub_bass_has_no_zero_gaps() {
        for sr in [0_u32, 1, 16, 39] {
            assert_eq!(band_index_for(20.0, sr), 0);
            assert_eq!(band_index_for(100.0, sr), 0);
            let mut an = SpectrumAnalyzer::new(sr);
            an.analyze(&vec![0.25_f32; FFT_SIZE * 2]);
            let (bands, peak) = an.spectrum();
            assert!(peak.is_finite());
            assert!(bands.iter().all(|b| b.is_finite()));
        }

        // A centered impulse has flat energy across all FFT bins; narrow sub-bass
        // bands must be populated smoothly with no dead zero gaps.
        let mut an = SpectrumAnalyzer::new(SR);
        let mut impulse = vec![0.0_f32; FFT_SIZE * 2];
        let center = (FFT_SIZE / 2) * 2;
        impulse[center] = 1.0;
        impulse[center + 1] = 1.0;
        an.analyze(&impulse);
        let (bands, _) = an.spectrum();
        assert!(
            bands[..20].iter().all(|&b| b > 0.0),
            "sub-bass bands contain zero gaps: {:?}",
            &bands[..20]
        );
    }

    #[test]
    fn reusable_fft_scratch_preserves_capacity_and_high_band_max_magnitude() {
        let mut an = SpectrumAnalyzer::new(SR);
        let expected_scratch_len = an.fft.get_inplace_scratch_len();
        let initial_ptr = an.fft_scratch.as_ptr();
        let initial_cap = an.fft_scratch.capacity();
        assert_eq!(an.fft_scratch.len(), expected_scratch_len);

        let dual_tone: Vec<f32> = stereo_sine(8_000.0, 0.25, 0.25, SR)
            .into_iter()
            .zip(stereo_sine(8_350.0, 0.70, 0.25, SR))
            .map(|(a, b)| a + b)
            .collect();
        for _ in 0..4 {
            an.analyze(&dual_tone);
        }
        assert_eq!(an.fft_scratch.len(), expected_scratch_len);
        assert_eq!(an.fft_scratch.capacity(), initial_cap);
        assert_eq!(an.fft_scratch.as_ptr(), initial_ptr);

        let mut stronger_only = SpectrumAnalyzer::new(SR);
        for _ in 0..4 {
            stronger_only.analyze(&stereo_sine(8_350.0, 0.70, 0.25, SR));
        }
        let target_band = band_index_for(8_350.0, SR);
        assert!(
            (an.bands()[target_band] - stronger_only.bands()[target_band]).abs() < 0.05,
            "multi-bin band max drifted: {} vs {}",
            an.bands()[target_band],
            stronger_only.bands()[target_band]
        );
    }
}
