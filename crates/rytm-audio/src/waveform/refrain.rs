use std::ops::Range;
use std::sync::{Arc, atomic::AtomicBool};

use rustfft::{Fft, FftPlanner, num_complex::Complex32};

use rytm_core::{MAX_WAVEFORM_SECTIONS, TrackWaveformMap, WaveformSection, WaveformSectionKind};

use super::{AudioError, SECTION_HOP_MS, check_cancelled, percentile_sorted};

const FFT_LEN: usize = 1024;
const FRAMES_PER_SEC: usize = 1_000 / SECTION_HOP_MS as usize;
const FIRST_BIN: usize = 80 / FRAMES_PER_SEC;
const LAST_BIN: usize = 2_200 / FRAMES_PER_SEC;

pub(super) fn mark(map: &mut TrackWaveformMap, spans: &[Range<u64>]) {
    if spans.is_empty() || map.sections.is_empty() {
        return;
    }
    let mut edges = vec![0, map.duration_ms];
    for hook in spans {
        edges.extend([hook.start, hook.end]);
    }
    for s in &map.sections {
        if spans.iter().all(|r| {
            s.start_ms.saturating_add(1_000) < r.start || s.start_ms > r.end.saturating_add(1_000)
        }) {
            edges.push(s.start_ms);
        }
    }
    edges.sort_unstable();
    edges.dedup();
    while edges.len() > MAX_WAVEFORM_SECTIONS + 1 {
        let Some(idx) = (1..edges.len() - 1)
            .filter(|&i| {
                !spans
                    .iter()
                    .any(|r| r.start == edges[i] || r.end == edges[i])
            })
            .min_by_key(|&i| (edges[i] - edges[i - 1]).min(edges[i + 1] - edges[i]))
        else {
            break;
        };
        edges.remove(idx);
    }
    let mut sections = Vec::with_capacity(edges.len() - 1);
    for pair in edges.windows(2) {
        let [start_ms, end_ms] = [pair[0], pair[1]];
        let Some(source) = map.sections.iter().max_by_key(|s| {
            end_ms
                .min(s.end_ms)
                .saturating_sub(start_ms.max(s.start_ms))
        }) else {
            continue;
        };
        let kind = if spans.iter().any(|r| r.start == start_ms) {
            WaveformSectionKind::Chorus
        } else if source.kind == WaveformSectionKind::Chorus
            || (source.kind == WaveformSectionKind::Drop && source.start_ms != start_ms)
        {
            WaveformSectionKind::Verse
        } else {
            source.kind
        };
        sections.push(WaveformSection {
            start_ms,
            end_ms,
            kind,
            intensity: source.intensity,
        });
    }
    map.climax_ms = sections
        .iter()
        .filter(|s| s.kind == WaveformSectionKind::Chorus)
        .max_by_key(|s| s.intensity)
        .map(|s| s.start_ms + (s.end_ms - s.start_ms) / 2);
    map.sections = sections;
}

type Chroma = [f32; 12];

pub(super) struct Trace {
    fft: Arc<dyn Fft<f32>>,
    fft_input: Vec<Complex32>,
    scratch: Vec<Complex32>,
    window: Vec<f32>,
    pitch: Vec<usize>,
    frames: Vec<Chroma>,
    sample_rate: usize,
    phase: usize,
    bin: usize,
    sum: f32,
    count: usize,
}

impl Trace {
    pub(super) fn new(sr: u32, capacity: usize) -> Self {
        let fft = FftPlanner::new().plan_fft_forward(FFT_LEN);
        let scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
        Self {
            fft,
            fft_input: vec![Complex32::default(); FFT_LEN],
            scratch,
            window: (0..FFT_LEN)
                .map(|k| 0.5 - 0.5 * (std::f32::consts::TAU * k as f32 / FFT_LEN as f32).cos())
                .collect(),
            pitch: (FIRST_BIN..=LAST_BIN)
                .map(|k| {
                    let hz = (k * FRAMES_PER_SEC) as f32;
                    ((hz / 440.0).log2() * 12.0).round().rem_euclid(12.0) as usize
                })
                .collect(),
            frames: Vec::with_capacity(capacity),
            sample_rate: sr as usize,
            phase: 0,
            bin: 0,
            sum: 0.0,
            count: 0,
        }
    }

    #[inline]
    pub(super) fn push(&mut self, mono: f32) {
        self.sum += mono;
        self.count += 1;
        self.phase += FFT_LEN * FRAMES_PER_SEC;
        if self.phase < self.sample_rate {
            return;
        }
        self.phase -= self.sample_rate;
        self.fft_input[self.bin] =
            Complex32::new(self.sum / self.count as f32 * self.window[self.bin], 0.);
        self.sum = 0.;
        self.count = 0;
        self.bin += 1;
        if self.bin == FFT_LEN {
            self.emit();
        }
    }

    fn emit(&mut self) {
        self.bin = 0;
        self.fft
            .process_with_scratch(&mut self.fft_input, &mut self.scratch);
        let mut chord = [0.; 12];
        for (&pc, z) in self.pitch.iter().zip(&self.fft_input[FIRST_BIN..]) {
            let power = z.norm_sqr();
            chord[pc] += (power * power.sqrt()).sqrt();
        }
        self.frames.push(normalize(chord.map(f32::sqrt), 1e-7));
    }

    pub(super) fn detect(
        mut self,
        energy: &[f32],
        cancel: &AtomicBool,
    ) -> Result<Vec<Range<u64>>, AudioError> {
        let n = self.frames.len().min(energy.len());
        if n < 30 * FRAMES_PER_SEC {
            return Ok(Vec::new());
        }
        let mut sorted = energy[..n].to_vec();
        sorted.sort_unstable_by(f32::total_cmp);
        let reference = percentile_sorted(&sorted, 93);
        if reference < 1e-5 {
            return Ok(Vec::new());
        }
        let levels: Vec<f32> = energy[..n]
            .iter()
            .map(|rms| (rms / reference).min(1.2))
            .collect();
        let frames = &mut self.frames[..n];
        let mut center = [0.; 12];
        let mut active = 0;
        for (v, &level) in frames.iter().zip(&levels) {
            if level > 0.12 {
                active += 1;
                for (x, &y) in center.iter_mut().zip(v) {
                    *x += y;
                }
            }
        }
        if active < 2 * THEME {
            return Ok(Vec::new());
        }
        for (v, &level) in frames.iter_mut().zip(&levels) {
            *v = if level < 0.08 {
                [0.; 12]
            } else {
                normalize(
                    std::array::from_fn(|i| v[i] - center[i] / active as f32),
                    0.055,
                )
            };
        }
        find_refrain(frames, &levels, cancel)
    }
}

fn normalize(v: Chroma, floor: f32) -> Chroma {
    let norm = dot(&v, &v).sqrt();
    if norm <= floor {
        [0.; 12]
    } else {
        v.map(|x| x / norm)
    }
}

#[inline]
fn dot(a: &Chroma, b: &Chroma) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

const THEME: usize = 9 * FRAMES_PER_SEC;
const LEAD: usize = 4 * FRAMES_PER_SEC;
const BODY: usize = THEME + 8 * FRAMES_PER_SEC;

fn entry_strength(levels: &[f32], i: usize) -> f32 {
    let mean = |start: usize, len: usize| {
        let end = (start + len).min(levels.len());
        levels[start..end].iter().sum::<f32>() / (end - start).max(1) as f32
    };
    let lift = mean(i, LEAD) - mean(i.saturating_sub(LEAD), LEAD);
    let attack = mean(i, FRAMES_PER_SEC) - mean(i.saturating_sub(FRAMES_PER_SEC), FRAMES_PER_SEC);
    0.2 * mean(i, THEME) + 0.52 * lift.clamp(-0.12, 0.46) + 0.37 * attack.clamp(-0.1, 0.42)
}

fn find_refrain(
    frames: &[Chroma],
    levels: &[f32],
    cancel: &AtomicBool,
) -> Result<Vec<Range<u64>>, AudioError> {
    let n = frames.len();
    for lag in FRAMES_PER_SEC..=THEME {
        let tolerance = (n - lag) / 20;
        let mismatches = (lag..n)
            .filter(|&i| {
                let j = i - lag;
                (levels[i] - levels[j]).abs() > 0.08
                    || (levels[i].max(levels[j]) > 0.08 && dot(&frames[i], &frames[j]) < 0.93)
            })
            .take(tolerance + 1)
            .count();
        if mismatches <= tolerance {
            return Ok(Vec::new());
        }
    }
    let entries: Vec<_> = (0..n).map(|i| entry_strength(levels, i)).collect();
    let min_lag = (n / 6).max(12 * FRAMES_PER_SEC);
    let mut prefix = Vec::with_capacity(n + 1);
    let mut best = None;
    let mut best_score = 0.72;
    for lag in min_lag..n - THEME {
        check_cancelled(cancel)?;
        let len = n - lag;
        prefix.clear();
        prefix.push(0.);
        let mut acc = 0.;
        for (a, b) in frames.iter().zip(&frames[lag..]) {
            acc += dot(a, b);
            prefix.push(acc);
        }
        for i in LEAD..=(len - THEME).min(n * 3 / 5) {
            let avg = |from, to| (prefix[to] - prefix[from]) / (to - from) as f32;
            let similarity = avg(i, i + THEME);
            if similarity < 0.32 {
                continue;
            }
            let head = avg(i, i + 2 * FRAMES_PER_SEC);
            let before = avg(i - LEAD, i);
            let after = (prefix[(i + BODY).min(len)] - prefix[i + THEME]) / (BODY - THEME) as f32;
            let j = i + lag;
            let position = i as f32 / n as f32;
            let intro = (0.20 - position).clamp(0., 0.11);
            let late = (position - 0.46).clamp(0., 0.11);
            let early_repeat = (0.52 - j as f32 / n as f32).clamp(0., 0.14);
            let edge = (similarity - before).clamp(0., 0.7);
            let score = 0.57 * similarity
                + 0.18 * head
                + 0.18 * after
                + 0.22 * edge
                + 0.22 * similarity.min(after).min(0.64)
                + 0.5 * (entries[i] + entries[j])
                - 2.5 * intro
                - 1.8 * late
                - 1.75 * early_repeat
                - 0.30 * (0.40 - after).max(0.);
            if score > best_score && (edge > 0.14 || entries[i].min(entries[j]) > 0.24) {
                best = Some((i, j));
                best_score = score;
            }
        }
    }
    let Some((a, b)) = best else {
        return Ok(Vec::new());
    };
    let edge_score = |i: usize| {
        let j = i + (b - a);
        let similarity = |k| dot(&frames[k], &frames[k + (b - a)]);
        let right: f32 = (i..i + 8).map(similarity).sum();
        let left: f32 = (i - 8..i).map(similarity).sum();
        (right - left) / 8.0 + 0.45 * (entries[i] + entries[j]) - 0.025 * (i.abs_diff(a) as f32)
    };
    let edge = (a.saturating_sub(12).max(8)..=a + 3)
        .max_by(|&x, &y| edge_score(x).total_cmp(&edge_score(y)))
        .unwrap_or(a);
    let (a, b) = if edge_score(edge) > edge_score(a).max(0.6) + 0.12 && edge + (b - a) + THEME <= n
    {
        (edge, edge + (b - a))
    } else {
        (a, b)
    };
    let mut starts = vec![a, b];
    let affinity = |i: usize, j: usize, len: usize| {
        frames[i..i + len]
            .iter()
            .zip(&frames[j..j + len])
            .map(|(x, y)| dot(x, y))
            .sum::<f32>()
            / len as f32
    };
    let third = (LEAD..=n - THEME)
        .filter(|&i| a.abs_diff(i) >= min_lag && b.abs_diff(i) >= min_lag)
        .map(|i| {
            let (x, y) = (affinity(i, a, THEME), affinity(i, b, THEME));
            (i, 0.65 * x.max(y) + 0.35 * x.min(y))
        })
        .filter(|&(_, similarity)| similarity >= 0.49)
        .max_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((i, _)) = third {
        starts.push(i);
        starts.sort_unstable();
    }
    let mut length = THEME;
    let limit = (32 * FRAMES_PER_SEC).min(b - a).min(n - b);
    while length + FRAMES_PER_SEC <= limit {
        let window = (3 * FRAMES_PER_SEC).min(limit - length);
        if affinity(a + length, b + length, window) < 0.23 {
            break;
        }
        length += FRAMES_PER_SEC;
    }
    Ok(starts
        .iter()
        .enumerate()
        .map(|(k, &i)| {
            let end = (i + length).min(starts.get(k + 1).copied().unwrap_or(n));
            i as u64 * SECTION_HOP_MS..end as u64 * SECTION_HOP_MS
        })
        .collect())
}
