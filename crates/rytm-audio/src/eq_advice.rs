//! Per-song EQ advice measured from the decoder's raw PCM.
//!
//! Every [`SourceTap`](crate::gapless::SourceTap) owns one [`TonalBalance`].
//! Its decoder thread feeds it the same pre-EQ / pre-volume PCM it pushes into
//! the tap's ring, so the measurement never sees the volume, the applied EQ, a
//! crossfade, or another song. Jittered Hann windows sample a little over half
//! of the stream, each folded into the ten EQ octave bands as stereo power,
//! and sampling stops for good after ten minutes of audible audio.
//! [`TonalBalance::advice`] compares the accumulated band energy with a
//! balanced reference and proposes a smoothed, capped, quantized correction.

use std::array;
use std::f64::consts::TAU;
use std::sync::Arc;

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use rytm_core::EQ_FREQUENCIES_HZ;

const BANDS: usize = EQ_FREQUENCIES_HZ.len();
const STEREO: usize = 2;

/// Largest suggested cut.
const MAX_CUT_DB: f64 = 3.0;
/// Largest suggested boost per band. The extremes stay gentler: a weak 32 Hz
/// or 16 kHz band is usually a deliberate roll-off, and boosting it mostly
/// adds rumble or hiss.
const MAX_BOOST_DB: [f64; BANDS] = [1.0, 2.0, 3.0, 3.0, 3.0, 3.0, 3.0, 3.0, 2.0, 1.0];
/// Suggested gains are rounded to this step.
const GAIN_STEP_DB: f64 = 0.25;
/// Advice needs at least this much audible audio.
const MIN_ANALYZED_MS: f64 = 3_000.0;
/// Sampling stops after this much audible audio; a song's long-term balance
/// has settled long before.
const MAX_ANALYZED_MS: f64 = 600_000.0;
/// Analysis windows last about 170 ms (`sample_rate / 6`, rounded up to a
/// power of two). The ~6 Hz bins give the 32 Hz band four bins, which keeps
/// leakage from the much louder 64 Hz band small and alike at every rate.
const WINDOW_RATE_DIVISOR: usize = 6;
/// Windows below this mean square (-70 dBFS) are silence and count for nothing.
const SILENCE_MEAN_SQUARE: f64 = 1e-7;
/// A non-finite sample, or one beyond this magnitude, marks its window
/// corrupt. Decoders deliver PCM near ±1.
const MAX_SAMPLE_MAGNITUDE: f32 = 16.0;
/// Bands further than this below the loudest band hold no content, only
/// window leakage or noise.
const PRESENCE_RANGE_DB: f64 = 30.0;
/// Fewer bands with content than this is a tone or a narrow-band sound,
/// which no tonal-balance correction can improve.
const MIN_PRESENT_BANDS: usize = 3;
/// Share of the measured deviation the advice corrects.
const CORRECTION_STRENGTH: f64 = 0.4;
/// Deviations are clamped to this before smoothing so one outlier band
/// cannot drag its neighbours along.
const MAX_DEVIATION_DB: f64 = 9.0;
/// A band up to this far below balance may be boosted fully. Deeper deficits
/// fade to no boost at [`NO_BOOST_DEFICIT_DB`]: a band that empty is absent by
/// design (a codec low-pass, a sparse arrangement), not weak.
const FULL_BOOST_DEFICIT_DB: f64 = 6.0;
const NO_BOOST_DEFICIT_DB: f64 = 15.0;
/// Octave-band levels of a tonally balanced mix, per EQ band (dB). Music sits
/// well below pink noise above 1 kHz and in the sub-bass. Calibrated on 29
/// measured mixes, nudged slightly brighter toward commercial pop masters.
const REFERENCE_DB: [f64; BANDS] = [-10.0, 1.5, 1.0, 0.0, 0.0, -0.5, -3.5, -6.5, -9.0, -16.0];
/// Mean square of the Hann window, undoing its power loss.
const HANN_MEAN_SQUARE: f64 = 0.375;

/// A conservative 10-band EQ correction candidate for one song.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EqAdvice {
    /// Suggested gain per [`rytm_core::EQ_FREQUENCIES_HZ`] band, in 0.25 dB
    /// steps and smoothed across neighbouring bands. Cuts reach -3 dB. Boosts
    /// reach +3 dB, but only +2 dB at 64 Hz and 8 kHz, +1 dB at 32 Hz and
    /// 16 kHz, and never for a band that holds no content.
    pub bands_db: [f32; 10],
    /// Milliseconds of audible (non-silent) decoded audio the advice was
    /// sampled from.
    pub analyzed_ms: u64,
    /// The band (`0..=9`) that stands out most above the balanced reference.
    pub dominant_band: usize,
}

/// Long-term band energy in mean-square units, so it stays comparable when
/// the same song is reopened at another output rate.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct BandTotals {
    energy: [f64; BANDS],
    audible_ms: f64,
}

/// Decoder-side tonal balance of one source.
pub(crate) struct TonalBalance {
    sample_rate: u32,
    totals: BandTotals,
    stage: Stage,
}

enum Stage {
    /// No PCM yet; the FFT workspace is allocated on the first push.
    Idle,
    Sampling(Box<Sampler>),
    /// [`MAX_ANALYZED_MS`] reached: the workspace is released and pushes cost
    /// nothing.
    Saturated,
}

impl TonalBalance {
    pub(crate) fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate: sample_rate.max(8_000),
            totals: BandTotals::default(),
            stage: Stage::Idle,
        }
    }

    /// Feed interleaved stereo PCM exactly as the decoder delivered it.
    pub(crate) fn push(&mut self, interleaved: &[f32]) {
        if interleaved.len() < STEREO {
            return;
        }
        if matches!(self.stage, Stage::Idle) {
            self.stage = Stage::Sampling(Box::new(Sampler::new(self.sample_rate)));
        }
        let Stage::Sampling(sampler) = &mut self.stage else {
            return;
        };
        sampler.feed(interleaved, self.sample_rate, &mut self.totals);
        if self.totals.audible_ms >= MAX_ANALYZED_MS {
            self.stage = Stage::Saturated;
        }
    }

    /// Drop the partly filled window after a seek so no window spans the jump.
    pub(crate) fn restart_window(&mut self) {
        if let Stage::Sampling(sampler) = &mut self.stage {
            sampler.restart_window();
        }
    }

    pub(crate) fn totals(&self) -> BandTotals {
        self.totals
    }

    /// Continue the analysis another tap made of the same song.
    pub(crate) fn absorb(&mut self, earlier: BandTotals) {
        for (sum, add) in self.totals.energy.iter_mut().zip(earlier.energy) {
            *sum += add;
        }
        self.totals.audible_ms += earlier.audible_ms;
        if self.totals.audible_ms >= MAX_ANALYZED_MS {
            self.stage = Stage::Saturated;
        }
    }

    pub(crate) fn advice(&self) -> Option<EqAdvice> {
        advise(&self.totals)
    }
}

/// FFT workspace and window cursor, alive only while sampling.
struct Sampler {
    fft: Arc<dyn Fft<f32>>,
    /// Left channel in the real part, right in the imaginary part: one complex
    /// FFT yields the summed power of both channels.
    frame: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    band_bins: [(usize, usize); BANDS],
    power_scale: f64,
    cursor: Cursor,
    channel_sums: [f64; STEREO],
    corrupt: bool,
    frames_since_window: u64,
    rng: u32,
}

/// Position in the alternating gap / window sampling pattern.
#[derive(Clone, Copy)]
enum Cursor {
    Gap(usize),
    Window(usize),
}

impl Sampler {
    fn new(sample_rate: u32) -> Self {
        let len = (sample_rate as usize / WINDOW_RATE_DIVISOR)
            .next_power_of_two()
            .clamp(2_048, 32_768);
        let fft = FftPlanner::<f32>::new().plan_fft_forward(len);
        let scratch = vec![Complex::default(); fft.get_inplace_scratch_len()];
        let bin_hz = f64::from(sample_rate) / len as f64;
        let nyquist_bin = len / 2;
        let band_bins = array::from_fn(|band| {
            let (lo, hi) = band_edges_hz(band);
            let start = ((lo / bin_hz).ceil() as usize).clamp(1, nyquist_bin);
            let end = ((hi / bin_hz).ceil() as usize).clamp(start, nyquist_bin);
            (start, end)
        });
        Self {
            fft,
            frame: vec![Complex::default(); len],
            scratch,
            band_bins,
            power_scale: 1.0 / (2.0 * (len as f64).powi(2) * HANN_MEAN_SQUARE),
            cursor: Cursor::Window(0),
            channel_sums: [0.0; STEREO],
            corrupt: false,
            frames_since_window: 0,
            rng: 0x9E37_79B9,
        }
    }

    fn feed(&mut self, interleaved: &[f32], sample_rate: u32, totals: &mut BandTotals) {
        let frames = interleaved.len() / STEREO;
        let mut at = 0;
        while at < frames {
            let available = frames - at;
            match self.cursor {
                Cursor::Gap(left) => {
                    let skip = left.min(available);
                    at += skip;
                    self.frames_since_window += skip as u64;
                    self.cursor = if skip == left {
                        self.start_window();
                        Cursor::Window(0)
                    } else {
                        Cursor::Gap(left - skip)
                    };
                }
                Cursor::Window(filled) => {
                    let take = (self.frame.len() - filled).min(available);
                    let (source, _) =
                        interleaved[at * STEREO..(at + take) * STEREO].as_chunks::<STEREO>();
                    let sane = |s: f32| s.is_finite() && s.abs() <= MAX_SAMPLE_MAGNITUDE;
                    for (slot, &[l, r]) in self.frame[filled..filled + take].iter_mut().zip(source)
                    {
                        self.corrupt |= !(sane(l) && sane(r));
                        self.channel_sums[0] += f64::from(l);
                        self.channel_sums[1] += f64::from(r);
                        *slot = Complex::new(l, r);
                    }
                    at += take;
                    self.frames_since_window += take as u64;
                    if filled + take == self.frame.len() {
                        self.finish_window(sample_rate, totals);
                        self.cursor = Cursor::Gap(self.next_gap());
                        if totals.audible_ms >= MAX_ANALYZED_MS {
                            return;
                        }
                    } else {
                        self.cursor = Cursor::Window(filled + take);
                    }
                }
            }
        }
    }

    fn start_window(&mut self) {
        self.channel_sums = [0.0; STEREO];
        self.corrupt = false;
    }

    fn restart_window(&mut self) {
        if let Cursor::Window(_) = self.cursor {
            self.cursor = Cursor::Window(0);
            self.start_window();
        }
    }

    /// Add the completed window to `totals`. It claims the stretch of stream
    /// since the previous window, so silent or corrupt stretches are not
    /// counted as analyzed audio.
    fn finish_window(&mut self, sample_rate: u32, totals: &mut BandTotals) {
        let span_frames = std::mem::take(&mut self.frames_since_window);
        if self.corrupt {
            return;
        }
        let len = self.frame.len();
        let mean = Complex::new(
            (self.channel_sums[0] / len as f64) as f32,
            (self.channel_sums[1] / len as f64) as f32,
        );
        let mut square_sum = 0.0_f64;
        let step = Complex::from_polar(1.0, TAU / len as f64);
        let mut phasor = Complex::new(1.0_f64, 0.0);
        for z in &mut self.frame {
            let hann = (0.5 - 0.5 * phasor.re) as f32;
            phasor *= step;
            let centered = *z - mean;
            square_sum += f64::from(centered.norm_sqr());
            *z = centered * hann;
        }
        let mean_square = square_sum / (STEREO * len) as f64;
        if mean_square < SILENCE_MEAN_SQUARE {
            return;
        }
        self.fft
            .process_with_scratch(&mut self.frame, &mut self.scratch);
        for (energy, &(start, end)) in totals.energy.iter_mut().zip(&self.band_bins) {
            let power: f64 = (start..end)
                .map(|k| f64::from(self.frame[k].norm_sqr() + self.frame[len - k].norm_sqr()))
                .sum();
            *energy += power * self.power_scale;
        }
        totals.audible_ms += span_frames as f64 * 1_000.0 / f64::from(sample_rate);
    }

    /// Gaps vary between a quarter and one and a quarter windows so the
    /// sampling never locks onto a song's beat.
    fn next_gap(&mut self) -> usize {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        let len = self.frame.len();
        len / 4 + self.rng as usize % len
    }
}

/// Band edges sit at the geometric midpoints between EQ centre frequencies.
fn band_edges_hz(band: usize) -> (f64, f64) {
    let centre = |i: usize| f64::from(EQ_FREQUENCIES_HZ[i]);
    let lo = if band == 0 {
        centre(0) * (centre(0) / centre(1)).sqrt()
    } else {
        (centre(band - 1) * centre(band)).sqrt()
    };
    let hi = if band + 1 == BANDS {
        centre(band) * (centre(band) / centre(band - 1)).sqrt()
    } else {
        (centre(band) * centre(band + 1)).sqrt()
    };
    (lo, hi)
}

fn advise(totals: &BandTotals) -> Option<EqAdvice> {
    let total: f64 = totals.energy.iter().sum();
    if totals.audible_ms < MIN_ANALYZED_MS || !(total.is_finite() && total > 0.0) {
        return None;
    }
    let floor = total * 1e-12;
    let level: [f64; BANDS] = array::from_fn(|b| 10.0 * totals.energy[b].max(floor).log10());
    let loudest = level.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let present: [bool; BANDS] = array::from_fn(|b| level[b] >= loudest - PRESENCE_RANGE_DB);
    let deviation: [f64; BANDS] = array::from_fn(|b| level[b] - REFERENCE_DB[b]);
    let dominant_band = (1..BANDS).fold(0, |best, b| {
        if deviation[b] > deviation[best] {
            b
        } else {
            best
        }
    });
    let analyzed_ms = totals.audible_ms.round() as u64;
    if present.iter().filter(|&&p| p).count() < MIN_PRESENT_BANDS {
        return Some(EqAdvice {
            bands_db: [0.0; BANDS],
            analyzed_ms,
            dominant_band,
        });
    }

    let centre = median(
        deviation
            .iter()
            .zip(present)
            .filter_map(|(&d, p)| p.then_some(d)),
    );
    let relative: [f64; BANDS] = array::from_fn(|b| deviation[b] - centre);
    let boost_room: [f64; BANDS] = array::from_fn(|b| {
        if present[b] {
            MAX_BOOST_DB[b] * boost_evidence(relative[b])
        } else {
            0.0
        }
    });
    let wanted: [f64; BANDS] = array::from_fn(|b| {
        let correction =
            -CORRECTION_STRENGTH * relative[b].clamp(-MAX_DEVIATION_DB, MAX_DEVIATION_DB);
        if present[b] {
            correction.min(boost_room[b])
        } else {
            0.0
        }
    });
    let bands_db = array::from_fn(|b| {
        let smoothed =
            (wanted[b.saturating_sub(1)] + 2.0 * wanted[b] + wanted[(b + 1).min(BANDS - 1)]) / 4.0;
        quantize(smoothed.min(boost_room[b]))
    });
    Some(EqAdvice {
        bands_db,
        analyzed_ms,
        dominant_band,
    })
}

/// 1 while a deficit is within [`FULL_BOOST_DEFICIT_DB`], fading linearly to
/// 0 at [`NO_BOOST_DEFICIT_DB`].
fn boost_evidence(relative_db: f64) -> f64 {
    ((relative_db + NO_BOOST_DEFICIT_DB) / (NO_BOOST_DEFICIT_DB - FULL_BOOST_DEFICIT_DB))
        .clamp(0.0, 1.0)
}

fn median(values: impl Iterator<Item = f64>) -> f64 {
    let mut sorted: Vec<f64> = values.collect();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    if sorted.len().is_multiple_of(2) {
        (sorted[mid - 1] + sorted[mid]) / 2.0
    } else {
        sorted[mid]
    }
}

fn quantize(gain_db: f64) -> f32 {
    let stepped = (gain_db.max(-MAX_CUT_DB) / GAIN_STEP_DB).round() * GAIN_STEP_DB;
    // Adding 0.0 turns -0.0 into 0.0.
    stepped as f32 + 0.0
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const RATE: u32 = 48_000;
    const FLAT: [f64; BANDS] = [0.0; BANDS];
    pub(crate) const BASS_HEAVY: [f64; BANDS] = [7.0, 7.0, 5.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    pub(crate) const BRIGHT: [f64; BANDS] = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 5.0, 7.0, 7.0];

    /// Seamlessly looping stereo noise whose octave-band levels equal the
    /// balanced reference plus `offset_db`, at `rms` per channel. Every
    /// frequency takes the level of the EQ band whose centre is nearest in log
    /// frequency.
    pub(crate) fn shaped_noise(
        sample_rate: u32,
        seconds: f64,
        offset_db: [f64; BANDS],
        rms: f64,
    ) -> Vec<f32> {
        const PERIOD: usize = 1 << 17;
        let ifft = FftPlanner::<f64>::new().plan_fft_inverse(PERIOD);
        let mut seed = 0x2545_F491_u32;
        let mut channels = [
            vec![Complex::<f64>::default(); PERIOD],
            vec![Complex::<f64>::default(); PERIOD],
        ];
        for spectrum in &mut channels {
            for k in 1..PERIOD / 2 {
                let hz = k as f64 * f64::from(sample_rate) / PERIOD as f64;
                let band = (0..BANDS)
                    .min_by(|&a, &b| {
                        let distance = |i: usize| (hz / f64::from(EQ_FREQUENCIES_HZ[i])).ln().abs();
                        distance(a).total_cmp(&distance(b))
                    })
                    .expect("bands");
                let power = 10_f64.powf((REFERENCE_DB[band] + offset_db[band]) / 10.0) / hz;
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let phase = f64::from(seed) / f64::from(u32::MAX) * TAU;
                spectrum[k] = Complex::from_polar(power.sqrt(), phase);
                spectrum[PERIOD - k] = spectrum[k].conj();
            }
            ifft.process(spectrum);
            let mean_square = spectrum.iter().map(|z| z.re * z.re).sum::<f64>() / PERIOD as f64;
            let gain = rms / mean_square.sqrt();
            spectrum.iter_mut().for_each(|z| z.re *= gain);
        }
        let frames = (seconds * f64::from(sample_rate)) as usize;
        (0..frames)
            .flat_map(|i| {
                [
                    channels[0][i % PERIOD].re as f32,
                    channels[1][i % PERIOD].re as f32,
                ]
            })
            .collect()
    }

    fn sine(sample_rate: u32, seconds: f64, hz: f64, amplitude: f64) -> Vec<f32> {
        let frames = (seconds * f64::from(sample_rate)) as usize;
        (0..frames)
            .flat_map(|i| {
                let v = (amplitude * (TAU * hz * i as f64 / f64::from(sample_rate)).sin()) as f32;
                [v, v]
            })
            .collect()
    }

    fn analyze(pcm: &[f32], sample_rate: u32, chunk_frames: usize) -> TonalBalance {
        let mut balance = TonalBalance::new(sample_rate);
        for chunk in pcm.chunks(chunk_frames * STEREO) {
            balance.push(chunk);
        }
        balance
    }

    fn advice_of(pcm: &[f32]) -> Option<EqAdvice> {
        analyze(pcm, RATE, 480).advice()
    }

    #[test]
    fn balanced_mix_needs_almost_no_correction() {
        let advice = advice_of(&shaped_noise(RATE, 20.0, FLAT, 0.1)).expect("advice");
        assert!(advice.bands_db.iter().all(|g| g.abs() <= 0.5), "{advice:?}");
    }

    #[test]
    fn bass_heavy_and_bright_mixes_get_opposite_clearly_different_advice() {
        let bass = advice_of(&shaped_noise(RATE, 20.0, BASS_HEAVY, 0.1)).expect("bass advice");
        let bright = advice_of(&shaped_noise(RATE, 20.0, BRIGHT, 0.1)).expect("bright advice");

        assert!(bass.bands_db[..3].iter().all(|&g| g <= -1.5), "{bass:?}");
        assert!(bass.bands_db[5..].iter().all(|&g| g >= 0.0), "{bass:?}");
        assert!(bass.dominant_band <= 2, "{bass:?}");
        assert!(
            bright.bands_db[7..].iter().all(|&g| g <= -1.5),
            "{bright:?}"
        );
        assert!(bright.bands_db[..5].iter().all(|&g| g >= 0.0), "{bright:?}");
        assert!(bright.dominant_band >= 7, "{bright:?}");
        let distance: f32 = bass
            .bands_db
            .iter()
            .zip(bright.bands_db)
            .map(|(a, b)| (a - b).abs())
            .sum();
        assert!(distance >= 8.0, "bass {bass:?} vs bright {bright:?}");
    }

    #[test]
    fn advice_ignores_the_recording_level() {
        let loud = advice_of(&shaped_noise(RATE, 20.0, BASS_HEAVY, 0.2)).expect("loud");
        let quiet = advice_of(&shaped_noise(RATE, 20.0, BASS_HEAVY, 0.002)).expect("quiet");
        assert_eq!(loud.analyzed_ms, quiet.analyzed_ms);
        assert_eq!(loud.dominant_band, quiet.dominant_band);
        for (a, b) in loud.bands_db.iter().zip(quiet.bands_db) {
            assert!(
                (a - b).abs() <= GAIN_STEP_DB as f32,
                "{loud:?} vs {quiet:?}"
            );
        }
    }

    #[test]
    fn silence_noise_floor_and_dc_give_no_advice() {
        let frames = 10 * RATE as usize;
        assert_eq!(advice_of(&vec![0.0; frames * STEREO]), None);
        assert_eq!(advice_of(&shaped_noise(RATE, 10.0, FLAT, 1e-5)), None);
        assert_eq!(advice_of(&vec![0.3; frames * STEREO]), None);
    }

    #[test]
    fn pure_tones_boost_no_band() {
        for (hz, band) in [(64.0, 1), (1_000.0, 5), (8_000.0, 8)] {
            let advice = advice_of(&sine(RATE, 10.0, hz, 0.5)).expect("tone advice");
            assert!(
                advice.bands_db.iter().all(|&g| g <= 0.0),
                "{hz} Hz: {advice:?}"
            );
            assert_eq!(advice.dominant_band, band, "{hz} Hz: {advice:?}");
        }
    }

    #[test]
    fn non_finite_and_absurd_samples_are_skipped() {
        let clean = shaped_noise(RATE, 20.0, BRIGHT, 0.1);
        let mut corrupt = clean.clone();
        let values = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30];
        for (second, value) in values.iter().cycle().take(19).enumerate() {
            let at = (second + 1) * RATE as usize + 1_000 * second;
            corrupt[at * STEREO..(at + 300) * STEREO].fill(*value);
        }
        let expected = advice_of(&clean).expect("clean");
        let advice = advice_of(&corrupt).expect("corrupt input still advised");
        assert!(advice.analyzed_ms < expected.analyzed_ms, "{advice:?}");
        for (a, b) in advice.bands_db.iter().zip(expected.bands_db) {
            assert!(
                (a - b).abs() <= GAIN_STEP_DB as f32,
                "{advice:?} vs {expected:?}"
            );
        }
    }

    #[test]
    fn short_songs_need_three_audible_seconds() {
        assert_eq!(advice_of(&shaped_noise(RATE, 2.0, BASS_HEAVY, 0.1)), None);
        let advice = advice_of(&shaped_noise(RATE, 5.0, BASS_HEAVY, 0.1)).expect("5 s advice");
        assert!((3_000..=5_000).contains(&advice.analyzed_ms), "{advice:?}");
        assert!(advice.bands_db[0] < 0.0, "{advice:?}");
    }

    #[test]
    fn chunk_boundaries_do_not_change_the_advice() {
        let pcm = shaped_noise(RATE, 8.0, BRIGHT, 0.1);
        let reference = analyze(&pcm, RATE, 480).advice().expect("advice");
        for chunk_frames in [1, 7, 4_096, 1 << 20] {
            assert_eq!(analyze(&pcm, RATE, chunk_frames).advice(), Some(reference));
        }
    }

    #[test]
    fn gains_stay_within_three_db_in_quarter_db_steps() {
        let extreme = [24.0, -12.0, 18.0, -20.0, 0.0, 15.0, -25.0, 9.0, 30.0, -40.0];
        for offsets in [extreme, BASS_HEAVY, BRIGHT] {
            let advice = advice_of(&shaped_noise(RATE, 10.0, offsets, 0.1)).expect("advice");
            for g in advice.bands_db {
                assert!((-3.0..=3.0).contains(&g), "{advice:?}");
                assert_eq!((g * 4.0).fract(), 0.0, "{advice:?}");
            }
        }
    }

    #[test]
    fn sampling_stops_after_ten_minutes_of_audio() {
        let rate = 8_000;
        let minute = shaped_noise(rate, 60.0, BASS_HEAVY, 0.1);
        let mut balance = TonalBalance::new(rate);
        for _ in 0..11 {
            balance.push(&minute);
        }
        let saturated = balance.advice().expect("advice");
        assert!(
            (MAX_ANALYZED_MS as u64..MAX_ANALYZED_MS as u64 + 1_000)
                .contains(&saturated.analyzed_ms),
            "{saturated:?}"
        );
        balance.push(&shaped_noise(rate, 60.0, BRIGHT, 0.1));
        assert_eq!(balance.advice(), Some(saturated));
    }

    #[test]
    fn restarting_the_window_drops_audio_from_before_a_seek() {
        let mut balance = TonalBalance::new(RATE);
        balance.push(&shaped_noise(RATE, 0.04, FLAT, 0.1));
        balance.restart_window();
        balance.push(&vec![0.0; 10 * RATE as usize * STEREO]);
        assert_eq!(balance.totals().audible_ms, 0.0);
    }

    #[test]
    fn analysis_continued_at_another_rate_weighs_both_parts_alike() {
        let mut first = TonalBalance::new(44_100);
        first.push(&shaped_noise(44_100, 10.0, BASS_HEAVY, 0.1));
        let mut continued = TonalBalance::new(96_000);
        continued.absorb(first.totals());
        continued.push(&shaped_noise(96_000, 10.0, BRIGHT, 0.1));

        let mut single_rate = TonalBalance::new(RATE);
        single_rate.push(&shaped_noise(RATE, 10.0, BASS_HEAVY, 0.1));
        single_rate.push(&shaped_noise(RATE, 10.0, BRIGHT, 0.1));

        let merged = continued.advice().expect("merged");
        let expected = single_rate.advice().expect("single rate");
        assert!(
            merged.analyzed_ms.abs_diff(expected.analyzed_ms) <= 500,
            "{merged:?}"
        );
        for (a, b) in merged.bands_db.iter().zip(expected.bands_db) {
            assert!((a - b).abs() <= 0.5, "{merged:?} vs {expected:?}");
        }
    }
}
