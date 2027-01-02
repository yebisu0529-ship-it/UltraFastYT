//! Pitch-preserving Joint-Stereo WSOLA (Waveform Similarity Overlap-Add)
//! time-stretcher for real-time playback speed control (`0.25x..=4.0x`).
//!
//! Pre-allocates all scratch and ring buffers in [`WsolaTimeStretcher::new`] so
//! steady-state audio rendering performs zero heap allocations.

use std::f64::consts::PI;

const STEREO: usize = 2;
const MIN_RATE: f64 = 0.25;
const MAX_RATE: f64 = 4.0;

// Upper bounds sized for 192 kHz so buffer sizes never exceed pre-allocated capacities.
const MAX_OVERLAP_FRAMES: usize = 2_304; // 12 ms @ 192 kHz
const MAX_HOP_OUT_FRAMES: usize = 5_376; // 28 ms @ 192 kHz
const MAX_SEEK_HALF_FRAMES: usize = 1_920; // 10 ms @ 192 kHz
const MAX_CB_FRAMES: usize = 8_192;
const PREFIX_ENERGY_CAP: usize = 2 * MAX_SEEK_HALF_FRAMES + MAX_OVERLAP_FRAMES + 1;

// Enough for 192 kHz lookbehind + search + grain + worst-case callback staging.
const IN_BUF_CAP_FRAMES: usize = 32_772;
const IN_BUF_CAP_SAMPLES: usize = IN_BUF_CAP_FRAMES * STEREO;
const OUT_BUF_CAP_FRAMES: usize = MAX_CB_FRAMES + MAX_HOP_OUT_FRAMES + MAX_OVERLAP_FRAMES;
const OUT_BUF_CAP_SAMPLES: usize = OUT_BUF_CAP_FRAMES * STEREO;

#[derive(Debug, Clone, Copy)]
struct WsolaParams {
    sample_rate: u32,
    overlap: usize,
    hop_out: usize,
    seek_half: usize,
}

impl WsolaParams {
    fn for_sample_rate(sample_rate: u32) -> Self {
        let sr = sample_rate.clamp(8_000, 192_000) as usize;
        let overlap = ((sr * 12) / 1_000).clamp(128, MAX_OVERLAP_FRAMES);
        let hop_out = ((sr * 28) / 1_000)
            .max(overlap + 16)
            .clamp(256, MAX_HOP_OUT_FRAMES);
        let seek_half = ((sr * 10) / 1_000).clamp(64, MAX_SEEK_HALF_FRAMES);
        Self {
            sample_rate: sr as u32,
            overlap,
            hop_out,
            seek_half,
        }
    }
}

/// Zero-allocation realtime Joint-Stereo WSOLA time-stretcher.
pub(crate) struct WsolaTimeStretcher {
    params: WsolaParams,
    in_buf: Vec<f32>,
    in_read_frames: usize,
    out_buf: Vec<f32>,
    out_read_frames: usize,
    prev_tail: Vec<f32>,
    prev_tail_frames: usize,
    fade_in: Vec<f32>,
    prefix_energy: Vec<f64>,
    has_prev_tail: bool,
    nominal_src_offset: f64,
    skip_frames_remaining: usize,
    eof_flushing: bool,
}

impl WsolaTimeStretcher {
    pub fn new() -> Self {
        let params = WsolaParams::for_sample_rate(48_000);
        let mut s = Self {
            params,
            in_buf: Vec::with_capacity(IN_BUF_CAP_SAMPLES),
            in_read_frames: 0,
            out_buf: Vec::with_capacity(OUT_BUF_CAP_SAMPLES),
            out_read_frames: 0,
            prev_tail: vec![0.0; MAX_OVERLAP_FRAMES * STEREO],
            prev_tail_frames: params.overlap,
            fade_in: vec![0.0; MAX_OVERLAP_FRAMES],
            prefix_energy: vec![0.0; PREFIX_ENERGY_CAP],
            has_prev_tail: false,
            nominal_src_offset: 0.0,
            skip_frames_remaining: 0,
            eof_flushing: false,
        };
        s.rebuild_window();
        s
    }

    pub fn reset(&mut self) {
        self.in_buf.clear();
        self.in_read_frames = 0;
        self.out_buf.clear();
        self.out_read_frames = 0;
        self.prev_tail.fill(0.0);
        self.prev_tail_frames = self.params.overlap;
        self.has_prev_tail = false;
        self.nominal_src_offset = 0.0;
        self.skip_frames_remaining = 0;
        self.eof_flushing = false;
    }

    pub fn has_pending(&self) -> bool {
        self.out_frames_len() > 0
            || self.in_frames_len() > 0
            || self.has_prev_tail
            || self.skip_frames_remaining > 0
    }

    pub fn in_frames_len(&self) -> usize {
        (self.in_buf.len() / STEREO).saturating_sub(self.in_read_frames)
    }

    pub fn out_frames_len(&self) -> usize {
        (self.out_buf.len() / STEREO).saturating_sub(self.out_read_frames)
    }

    pub fn max_push_frames(&self) -> usize {
        let in_free = IN_BUF_CAP_FRAMES.saturating_sub(self.in_frames_len());
        in_free.saturating_add(self.skip_frames_remaining)
    }

    /// Estimate source frames currently buffered inside the stretcher pipeline.
    pub fn pending_source_frames(&self, rate: f64) -> f64 {
        let r = rate.clamp(MIN_RATE, MAX_RATE);
        let remaining_in = self.in_frames_len() as f64 - self.nominal_src_offset.max(0.0);
        remaining_in.max(0.0) + self.out_frames_len() as f64 * r
    }

    pub fn ensure_sample_rate(&mut self, sample_rate: u32) {
        let clamped_sr = sample_rate.clamp(8_000, 192_000);
        if self.params.sample_rate != clamped_sr {
            self.params = WsolaParams::for_sample_rate(clamped_sr);
            self.rebuild_window();
        }
    }

    fn rebuild_window(&mut self) {
        let n = self.params.overlap.max(1);
        for (i, slot) in self.fade_in.iter_mut().take(n).enumerate() {
            let phase = PI * (i as f64 + 0.5) / n as f64;
            *slot = (0.5 * (1.0 - phase.cos())) as f32;
        }
    }

    fn compact_input(&mut self) {
        if self.in_read_frames == 0 {
            return;
        }
        let read_samples = self.in_read_frames * STEREO;
        let total_samples = self.in_buf.len();
        if read_samples >= total_samples {
            self.in_buf.clear();
        } else {
            self.in_buf.copy_within(read_samples..total_samples, 0);
            self.in_buf.truncate(total_samples - read_samples);
        }
        self.in_read_frames = 0;
    }

    fn compact_output(&mut self) {
        if self.out_read_frames == 0 {
            return;
        }
        let read_samples = self.out_read_frames * STEREO;
        let total_samples = self.out_buf.len();
        if read_samples >= total_samples {
            self.out_buf.clear();
        } else {
            self.out_buf.copy_within(read_samples..total_samples, 0);
            self.out_buf.truncate(total_samples - read_samples);
        }
        self.out_read_frames = 0;
    }

    /// Push interleaved stereo frames without growing capacity. Returns frames consumed.
    pub fn push_input(&mut self, interleaved: &[f32]) -> usize {
        self.eof_flushing = false;
        let avail_frames = interleaved.len() / STEREO;
        if avail_frames == 0 {
            return 0;
        }
        let mut offset_frames = 0usize;
        if self.skip_frames_remaining > 0 {
            let skip_now = self.skip_frames_remaining.min(avail_frames);
            self.skip_frames_remaining -= skip_now;
            offset_frames += skip_now;
        }
        if offset_frames >= avail_frames {
            return offset_frames;
        }
        self.compact_input();
        let cap_free_frames = (IN_BUF_CAP_SAMPLES - self.in_buf.len()) / STEREO;
        let copy_frames = cap_free_frames.min(avail_frames - offset_frames);
        if copy_frames > 0 {
            let s_start = offset_frames * STEREO;
            let s_end = (offset_frames + copy_frames) * STEREO;
            self.in_buf.extend_from_slice(&interleaved[s_start..s_end]);
        }
        offset_frames + copy_frames
    }

    pub fn pop_output(&mut self, out: &mut [f32]) -> usize {
        let req_frames = out.len() / STEREO;
        let avail = self.out_frames_len();
        let take_frames = req_frames.min(avail);
        if take_frames > 0 {
            let src_start = self.out_read_frames * STEREO;
            let src_end = (self.out_read_frames + take_frames) * STEREO;
            out[..take_frames * STEREO].copy_from_slice(&self.out_buf[src_start..src_end]);
            self.out_read_frames += take_frames;
            if self.out_read_frames >= self.out_buf.len() / STEREO {
                self.out_buf.clear();
                self.out_read_frames = 0;
            }
        }
        take_frames
    }

    pub fn process(&mut self, sample_rate: u32, rate: f64, min_output_frames: usize) {
        self.ensure_sample_rate(sample_rate);
        let rate = rate.clamp(MIN_RATE, MAX_RATE);
        let hop_out = self.params.hop_out;
        let overlap = self.params.overlap;
        let seek_half = self.params.seek_half;

        loop {
            if self.out_frames_len() >= min_output_frames && min_output_frames > 0 {
                break;
            }
            self.compact_output();
            let out_free_frames = (OUT_BUF_CAP_SAMPLES - self.out_buf.len()) / STEREO;
            if out_free_frames < hop_out {
                break;
            }
            if self.skip_frames_remaining > 0 {
                break;
            }

            let in_avail = self.in_frames_len();
            if !self.has_prev_tail {
                let first_need = hop_out + overlap;
                if in_avail < first_need {
                    break;
                }
                self.emit_first_grain(rate);
            } else {
                let nom_i = self.nominal_src_offset.round().max(0.0) as isize;
                let ideal_max_start = (nom_i + seek_half as isize).max(0) as usize;
                let steady_need = ideal_max_start + hop_out + overlap;
                if in_avail < steady_need {
                    break;
                }
                self.emit_steady_grain(rate, ideal_max_start);
            }
        }
    }

    /// Flush remaining input and `prev_tail` on EOF without losing the track ending.
    pub fn flush_eof(&mut self, sample_rate: u32, rate: f64) {
        self.ensure_sample_rate(sample_rate);
        let rate = rate.clamp(MIN_RATE, MAX_RATE);
        self.eof_flushing = true;
        let hop_out = self.params.hop_out;
        let overlap = self.params.overlap;
        let seek_half = self.params.seek_half;
        let grain_need = hop_out + overlap;

        // Synthesize full grains until either no full grain fits or out_buf needs draining first.
        loop {
            self.compact_output();
            let out_free_frames = (OUT_BUF_CAP_SAMPLES - self.out_buf.len()) / STEREO;
            if out_free_frames < hop_out || self.skip_frames_remaining > 0 {
                break;
            }
            let in_avail = self.in_frames_len();
            if !self.has_prev_tail {
                if in_avail < grain_need {
                    break;
                }
                self.emit_first_grain(rate);
            } else {
                let nom_i = self.nominal_src_offset.round().max(0.0) as isize;
                let min_start = (nom_i - seek_half as isize).max(0) as usize;
                if in_avail < min_start + grain_need {
                    break;
                }
                let ideal_max_start = (nom_i + seek_half as isize).max(0) as usize;
                let max_start = ideal_max_start.min(in_avail - grain_need);
                self.emit_steady_grain(rate, max_start);
            }
        }

        // Only flush the sub-grain tail once all full grains have finished and out_buf has room.
        if self.skip_frames_remaining == 0 {
            let in_avail = self.in_frames_len();
            let can_make_full_grain = if !self.has_prev_tail {
                in_avail >= grain_need
            } else {
                let nom_i = self.nominal_src_offset.round().max(0.0) as isize;
                let min_start = (nom_i - seek_half as isize).max(0) as usize;
                in_avail >= min_start + grain_need
            };
            if can_make_full_grain {
                return;
            }
        } else if self.out_frames_len() > 0 {
            return;
        }

        self.flush_remaining_tail();
    }

    fn flush_remaining_tail(&mut self) {
        self.compact_output();
        let out_free = (OUT_BUF_CAP_SAMPLES - self.out_buf.len()) / STEREO;
        if out_free == 0 {
            return;
        }

        if self.skip_frames_remaining > 0 {
            if self.has_prev_tail {
                let prev_n = self.prev_tail_frames.min(self.params.overlap);
                if self.out_frames_len() > 0 && prev_n > out_free {
                    return;
                }
                self.fade_out_prev_tail(out_free);
            }
            if !self.has_prev_tail {
                self.skip_frames_remaining = 0;
            }
            return;
        }

        let in_avail = self.in_frames_len();
        if !self.has_prev_tail {
            if in_avail == 0 {
                return;
            }
            let take = in_avail.min(out_free);
            let start = self.in_read_frames * STEREO;
            let end = (self.in_read_frames + take) * STEREO;
            self.out_buf.extend_from_slice(&self.in_buf[start..end]);
            self.in_read_frames += take;
            self.compact_input();
            return;
        }

        let tail_start = (self.nominal_src_offset.round().max(0.0) as usize).min(in_avail);
        let tail_frames = in_avail.saturating_sub(tail_start);
        let prev_n = self.prev_tail_frames.min(self.params.overlap);
        let total_tail = tail_frames.max(prev_n);
        if total_tail > out_free && self.out_frames_len() > 0 {
            // Wait for caller to pop out_buf so the entire sub-grain tail crossfades atomically.
            return;
        }
        if total_tail > out_free {
            self.crossfade_tail_slice(tail_start, tail_frames, prev_n, out_free);
            return;
        }
        self.crossfade_tail_slice(tail_start, tail_frames, prev_n, total_tail);
        self.has_prev_tail = false;
        self.in_buf.clear();
        self.in_read_frames = 0;
        self.nominal_src_offset = 0.0;
    }

    /// Drain queued and remaining unstretched tail smoothly so subsequent pulls
    /// at `1.0x` are bit-exact pass-through from `gapless`.
    pub fn drain_to_passthrough(&mut self, sample_rate: u32, out: &mut [f32]) -> usize {
        self.ensure_sample_rate(sample_rate);
        let req_frames = out.len() / STEREO;
        if req_frames == 0 || !self.has_pending() {
            return 0;
        }

        let mut written = self.pop_output(out);
        if written < req_frames
            && (self.has_prev_tail || self.in_frames_len() > 0 || self.skip_frames_remaining > 0)
        {
            if self.skip_frames_remaining > 0 {
                // Dropping pending skip when returning directly to 1.0x; fade out active grain tail cleanly.
                self.skip_frames_remaining = 0;
                self.in_buf.clear();
                self.in_read_frames = 0;
                self.nominal_src_offset = 0.0;
            }
            self.flush_remaining_tail();
            written += self.pop_output(&mut out[written * STEREO..]);
        }

        if !self.has_pending() {
            self.reset();
        }
        written
    }

    fn emit_first_grain(&mut self, rate: f64) {
        let hop_out = self.params.hop_out;
        let overlap = self.params.overlap;
        let base = self.in_read_frames;

        let out_start = base * STEREO;
        let out_end = (base + hop_out) * STEREO;
        self.out_buf
            .extend_from_slice(&self.in_buf[out_start..out_end]);

        let tail_start = (base + hop_out) * STEREO;
        let tail_end = (base + hop_out + overlap) * STEREO;
        self.prev_tail[..overlap * STEREO].copy_from_slice(&self.in_buf[tail_start..tail_end]);
        self.prev_tail_frames = overlap;
        self.has_prev_tail = true;

        self.nominal_src_offset = hop_out as f64 * rate;
        self.advance_input_window();
    }

    fn emit_steady_grain(&mut self, rate: f64, max_start: usize) {
        let hop_out = self.params.hop_out;
        let overlap = self.params.overlap;
        let seek_half = self.params.seek_half;

        let nom_i = self.nominal_src_offset.round().max(0.0) as isize;
        let min_start = (nom_i - seek_half as isize).max(0) as usize;
        let max_start = max_start.max(min_start);
        let nom_clamped = (nom_i.max(0) as usize).clamp(min_start, max_start);

        let best_start = self.find_best_alignment(min_start, max_start, nom_clamped);
        let in_base = self.in_read_frames + best_start;
        let prev_n = self.prev_tail_frames.min(overlap);

        for i in 0..overlap {
            let w = self.fade_in[i];
            let s_in_l = self.in_buf[(in_base + i) * STEREO];
            let s_in_r = self.in_buf[(in_base + i) * STEREO + 1];
            let (s_prev_l, s_prev_r) = if i < prev_n {
                (self.prev_tail[i * STEREO], self.prev_tail[i * STEREO + 1])
            } else {
                (0.0, 0.0)
            };
            self.out_buf.push(s_prev_l * (1.0 - w) + s_in_l * w);
            self.out_buf.push(s_prev_r * (1.0 - w) + s_in_r * w);
        }

        if hop_out > overlap {
            let mid_start = (in_base + overlap) * STEREO;
            let mid_end = (in_base + hop_out) * STEREO;
            self.out_buf
                .extend_from_slice(&self.in_buf[mid_start..mid_end]);
        }

        let new_tail_start = (in_base + hop_out) * STEREO;
        let new_tail_end = (in_base + hop_out + overlap) * STEREO;
        self.prev_tail[..overlap * STEREO]
            .copy_from_slice(&self.in_buf[new_tail_start..new_tail_end]);
        self.prev_tail_frames = overlap;
        self.has_prev_tail = true;

        // Advance along the cumulative nominal grid so tempo drift never accumulates.
        self.nominal_src_offset += hop_out as f64 * rate;
        self.advance_input_window();
    }

    fn advance_input_window(&mut self) {
        let seek_half = self.params.seek_half as isize;
        let keep_from = (self.nominal_src_offset.floor() as isize - seek_half).max(0) as usize;
        if keep_from == 0 {
            return;
        }
        let in_avail = self.in_frames_len();
        let consume_now = keep_from.min(in_avail);
        self.in_read_frames += consume_now;
        self.skip_frames_remaining += keep_from - consume_now;
        self.nominal_src_offset -= keep_from as f64;
        if self.in_read_frames >= self.in_buf.len() / STEREO {
            self.in_buf.clear();
            self.in_read_frames = 0;
        } else if self.in_read_frames >= 2048 {
            self.compact_input();
        }
    }

    fn fade_out_prev_tail(&mut self, max_frames: usize) {
        let n = self.prev_tail_frames.min(self.params.overlap);
        let take = n.min(max_frames);
        for i in 0..take {
            let g = 1.0 - (i as f32 + 0.5) / n.max(1) as f32;
            self.out_buf.push(self.prev_tail[i * STEREO] * g);
            self.out_buf.push(self.prev_tail[i * STEREO + 1] * g);
        }
        if take < n {
            let rem = n - take;
            self.prev_tail.copy_within(take * STEREO..n * STEREO, 0);
            self.prev_tail_frames = rem;
        } else {
            self.has_prev_tail = false;
            self.prev_tail_frames = 0;
        }
    }

    fn crossfade_tail_slice(
        &mut self,
        tail_start: usize,
        tail_frames: usize,
        prev_n: usize,
        emit: usize,
    ) {
        let overlap = self.params.overlap;
        let in_base = self.in_read_frames + tail_start;
        for i in 0..emit {
            if i < prev_n {
                let w = if i < overlap { self.fade_in[i] } else { 1.0 };
                let (pl, pr) = (self.prev_tail[i * STEREO], self.prev_tail[i * STEREO + 1]);
                let (tl, tr) = if i < tail_frames {
                    (
                        self.in_buf[(in_base + i) * STEREO],
                        self.in_buf[(in_base + i) * STEREO + 1],
                    )
                } else {
                    (0.0, 0.0)
                };
                self.out_buf.push(pl * (1.0 - w) + tl * w);
                self.out_buf.push(pr * (1.0 - w) + tr * w);
            } else if i < tail_frames {
                self.out_buf.push(self.in_buf[(in_base + i) * STEREO]);
                self.out_buf.push(self.in_buf[(in_base + i) * STEREO + 1]);
            }
        }
        if emit < prev_n {
            self.prev_tail
                .copy_within(emit * STEREO..prev_n * STEREO, 0);
            self.prev_tail_frames = prev_n - emit;
        } else {
            self.has_prev_tail = false;
            self.prev_tail_frames = 0;
        }
        let consumed_in = tail_start + emit.min(tail_frames);
        self.in_read_frames += consumed_in.min(self.in_frames_len());
        self.nominal_src_offset = 0.0;
        self.compact_input();
    }

    fn find_best_alignment(&mut self, min_start: usize, max_start: usize, nominal: usize) -> usize {
        let overlap = self
            .prev_tail_frames
            .min(self.params.overlap)
            .min(self.prev_tail.len() / STEREO);
        let in_avail = self.in_frames_len();
        if overlap == 0 || min_start >= max_start || in_avail < min_start + overlap {
            return nominal.clamp(min_start, max_start.max(min_start));
        }
        let max_prefix_span = self.prefix_energy.len().saturating_sub(overlap + 1);
        let max_start = max_start
            .min(in_avail - overlap)
            .min(min_start + max_prefix_span);
        let nominal = nominal.clamp(min_start, max_start);
        if min_start >= max_start {
            return nominal;
        }

        let coarse_step = (((self.params.sample_rate / 24_000).max(1) as usize) * 2).min(16);
        let mut coarse_dot_step = (coarse_step / 2).max(1);

        let mut energy_a = 0.0_f64;
        let mut energy_a_coarse = 0.0_f64;
        for i in 0..overlap {
            let l = f64::from(self.prev_tail[i * STEREO]);
            let r = f64::from(self.prev_tail[i * STEREO + 1]);
            let e = l * l + r * r;
            energy_a += e;
            if i % coarse_dot_step == 0 {
                energy_a_coarse += e;
            }
        }
        if energy_a <= 1e-12 {
            return nominal;
        }
        if energy_a_coarse <= 1e-12 {
            coarse_dot_step = 1;
            energy_a_coarse = energy_a;
        }

        let span_frames = (max_start - min_start) + overlap;
        let base_sample = (self.in_read_frames + min_start) * STEREO;
        let inp_window = &self.in_buf[base_sample..base_sample + span_frames * STEREO];
        let pref = &mut self.prefix_energy[..span_frames + 1];
        pref[0] = 0.0;
        let mut acc = 0.0_f64;
        for (k, frame) in inp_window.chunks_exact(STEREO).enumerate() {
            let bl = f64::from(frame[0]);
            let br = f64::from(frame[1]);
            acc += bl * bl + br * br;
            pref[k + 1] = acc;
        }

        let mut best_cand = nominal;
        let mut best_score = self.ncc_score_coarse(
            best_cand,
            min_start,
            overlap,
            energy_a_coarse,
            coarse_dot_step,
        );

        let mut cand = min_start;
        while cand <= max_start {
            let score =
                self.ncc_score_coarse(cand, min_start, overlap, energy_a_coarse, coarse_dot_step);
            if score > best_score + 1e-6 {
                best_score = score;
                best_cand = cand;
            }
            cand += coarse_step;
        }
        if cand - coarse_step < max_start {
            let score = self.ncc_score_coarse(
                max_start,
                min_start,
                overlap,
                energy_a_coarse,
                coarse_dot_step,
            );
            if score > best_score + 1e-6 {
                best_cand = max_start;
            }
        }

        let fine_lo = best_cand.saturating_sub(coarse_step).max(min_start);
        let fine_hi = (best_cand + coarse_step).min(max_start);
        best_score = self.ncc_score_fine(best_cand, min_start, overlap, energy_a);
        for c in fine_lo..=fine_hi {
            let score = self.ncc_score_fine(c, min_start, overlap, energy_a);
            if score > best_score + 1e-6 {
                best_score = score;
                best_cand = c;
            }
        }
        if nominal < fine_lo || nominal > fine_hi {
            let nom_score = self.ncc_score_fine(nominal, min_start, overlap, energy_a);
            if nom_score > best_score + 1e-6 {
                best_cand = nominal;
            }
        }
        best_cand
    }

    #[inline]
    fn ncc_score_coarse(
        &self,
        cand_start: usize,
        min_start: usize,
        overlap: usize,
        energy_a_coarse: f64,
        step: usize,
    ) -> f64 {
        if step <= 1 {
            return self.ncc_score_fine(cand_start, min_start, overlap, energy_a_coarse);
        }
        let sample_len = overlap * STEREO;
        let base = (self.in_read_frames + cand_start) * STEREO;
        let tail = &self.prev_tail[..sample_len];
        let inp = &self.in_buf[base..base + sample_len];
        let mut dot = 0.0_f64;
        let mut energy_b = 0.0_f64;
        let mut i = 0;
        while i < overlap {
            let idx = i * STEREO;
            let al = f64::from(tail[idx]);
            let ar = f64::from(tail[idx + 1]);
            let bl = f64::from(inp[idx]);
            let br = f64::from(inp[idx + 1]);
            dot += al * bl + ar * br;
            energy_b += bl * bl + br * br;
            i += step;
        }
        let denom = (energy_a_coarse * energy_b).sqrt();
        if denom <= 1e-12 { 0.0 } else { dot / denom }
    }

    #[inline]
    fn ncc_score_fine(
        &self,
        cand_start: usize,
        min_start: usize,
        overlap: usize,
        energy_a: f64,
    ) -> f64 {
        let rel = cand_start - min_start;
        let energy_b = (self.prefix_energy[rel + overlap] - self.prefix_energy[rel]).max(0.0);
        let denom = (energy_a * energy_b).sqrt();
        if denom <= 1e-12 {
            return 0.0;
        }
        let sample_len = overlap * STEREO;
        let base = (self.in_read_frames + cand_start) * STEREO;
        let tail = &self.prev_tail[..sample_len];
        let inp = &self.in_buf[base..base + sample_len];
        let mut dot = 0.0_f64;
        for (t, b) in tail.chunks_exact(STEREO).zip(inp.chunks_exact(STEREO)) {
            dot += f64::from(t[0]) * f64::from(b[0]) + f64::from(t[1]) * f64::from(b[1]);
        }
        dot / denom
    }

    #[cfg(test)]
    pub(crate) fn buffer_ptrs_and_caps(&self) -> (*const f32, usize, *const f32, usize) {
        (
            self.in_buf.as_ptr(),
            self.in_buf.capacity(),
            self.out_buf.as_ptr(),
            self.out_buf.capacity(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustfft::{FftPlanner, num_complex::Complex};

    fn run_offline_stretch(input: &[f32], sample_rate: u32, rate: f64) -> Vec<f32> {
        let mut ts = WsolaTimeStretcher::new();
        let total_frames = input.len() / STEREO;
        let mut cursor = 0usize;
        let mut out = Vec::new();
        let mut chunk_out = vec![0.0_f32; 1024 * STEREO];

        while cursor < total_frames {
            ts.process(sample_rate, rate, 1024);
            let popped = ts.pop_output(&mut chunk_out);
            if popped > 0 {
                out.extend_from_slice(&chunk_out[..popped * STEREO]);
                continue;
            }
            let max_push = ts.max_push_frames().min(1024).min(total_frames - cursor);
            if max_push > 0 {
                let consumed = ts.push_input(&input[cursor * STEREO..(cursor + max_push) * STEREO]);
                cursor += consumed;
            } else {
                ts.process(sample_rate, rate, 1024);
                let popped2 = ts.pop_output(&mut chunk_out);
                if popped2 > 0 {
                    out.extend_from_slice(&chunk_out[..popped2 * STEREO]);
                } else {
                    break;
                }
            }
        }

        loop {
            ts.flush_eof(sample_rate, rate);
            let popped = ts.pop_output(&mut chunk_out);
            if popped == 0 {
                if !ts.has_pending() {
                    break;
                }
                ts.flush_eof(sample_rate, rate);
                let popped2 = ts.pop_output(&mut chunk_out);
                if popped2 == 0 {
                    break;
                }
                out.extend_from_slice(&chunk_out[..popped2 * STEREO]);
            } else {
                out.extend_from_slice(&chunk_out[..popped * STEREO]);
            }
        }
        out
    }

    fn dominant_frequency_hz(interleaved: &[f32], channel: usize, sample_rate: u32) -> f64 {
        let total_frames = interleaved.len() / STEREO;
        let skip = (total_frames / 8).min(2048);
        let n = 16_384.min(total_frames.saturating_sub(skip));
        assert!(
            n >= 2048,
            "insufficient output frames ({total_frames}) for FFT check"
        );
        let mut buf: Vec<Complex<f64>> = (0..n)
            .map(|i| {
                let w = 0.5 * (1.0 - (2.0 * PI * i as f64 / n as f64).cos());
                let s = f64::from(interleaved[(skip + i) * STEREO + channel]);
                Complex::new(s * w, 0.0)
            })
            .collect();
        let mut planner = FftPlanner::<f64>::new();
        let fft = planner.plan_fft_forward(n);
        fft.process(&mut buf);

        let mut max_bin = 1usize;
        let mut max_mag = -1.0_f64;
        for (bin, c) in buf.iter().enumerate().take(n / 2).skip(1) {
            let mag = c.norm_sqr();
            if mag > max_mag {
                max_mag = mag;
                max_bin = bin;
            }
        }
        max_bin as f64 * f64::from(sample_rate) / n as f64
    }

    #[test]
    fn wsola_preserves_pitch_and_stereo_phase_at_2x_1_5x_and_0_5x() {
        let sr = 48_000_u32;
        let secs = 2.0_f64;
        let total_frames = (f64::from(sr) * secs) as usize;
        let freq = 440.0_f64;
        let phase_offset = PI / 4.0;
        let input: Vec<f32> = (0..total_frames)
            .flat_map(|i| {
                let t = i as f64 / f64::from(sr);
                let l = (2.0 * PI * freq * t).sin() as f32 * 0.7;
                let r = (2.0 * PI * freq * t + phase_offset).sin() as f32 * 0.7;
                [l, r]
            })
            .collect();

        for rate in [2.0_f64, 1.5_f64, 0.5_f64] {
            let out = run_offline_stretch(&input, sr, rate);
            let out_frames = out.len() / STEREO;
            let expected_frames = (total_frames as f64 / rate).round() as usize;
            let rel_err =
                (out_frames as f64 - expected_frames as f64).abs() / expected_frames as f64;
            assert!(
                rel_err <= 0.08,
                "rate {rate}: out_frames={out_frames} vs expected={expected_frames} (rel_err={rel_err:.3})"
            );

            assert!(
                out.iter().all(|s| s.is_finite() && s.abs() <= 1.05),
                "rate {rate}: non-finite or clipped sample"
            );

            let f_l = dominant_frequency_hz(&out, 0, sr);
            let f_r = dominant_frequency_hz(&out, 1, sr);
            assert!(
                (f_l - freq).abs() <= 15.0 && (f_r - freq).abs() <= 15.0,
                "rate {rate}: expected ~{freq} Hz, got L={f_l:.2} Hz R={f_r:.2} Hz"
            );

            // Check 45-degree stereo correlation (~cos(pi/4) = 0.707) stays preserved cleanly.
            let mid_start = out_frames / 4;
            let mid_end = (3 * out_frames) / 4;
            let mut lr_dot = 0.0_f64;
            let mut ll_e = 0.0_f64;
            let mut rr_e = 0.0_f64;
            for f in mid_start..mid_end {
                let l = f64::from(out[f * STEREO]);
                let r = f64::from(out[f * STEREO + 1]);
                lr_dot += l * r;
                ll_e += l * l;
                rr_e += r * r;
            }
            let corr = lr_dot / (ll_e * rr_e).sqrt().max(1e-12);
            assert!(
                (corr - phase_offset.cos()).abs() <= 0.12,
                "rate {rate}: stereo phase correlation drifted to {corr:.3} (expected ~{:.3})",
                phase_offset.cos()
            );
        }
    }

    #[test]
    fn wsola_handles_antiphase_stereo_without_cancellation() {
        let sr = 48_000_u32;
        let total_frames = sr as usize * 2;
        let freq = 440.0_f64;
        let input: Vec<f32> = (0..total_frames)
            .flat_map(|i| {
                let s = (2.0 * PI * freq * i as f64 / f64::from(sr)).sin() as f32 * 0.6;
                [s, -s]
            })
            .collect();

        let out = run_offline_stretch(&input, sr, 1.75);
        let f_l = dominant_frequency_hz(&out, 0, sr);
        let f_r = dominant_frequency_hz(&out, 1, sr);
        assert!(
            (f_l - freq).abs() <= 15.0 && (f_r - freq).abs() <= 15.0,
            "antiphase pitch shifted: L={f_l:.2} R={f_r:.2}"
        );

        let mut dot = 0.0_f64;
        let mut energy = 0.0_f64;
        for f in 0..(out.len() / STEREO) {
            let l = f64::from(out[f * STEREO]);
            let r = f64::from(out[f * STEREO + 1]);
            dot += l * r;
            energy += 0.5 * (l * l + r * r);
        }
        assert!(
            dot < -0.7 * energy,
            "antiphase L/R collapsed (dot={dot:.1}, energy={energy:.1})"
        );
    }

    #[test]
    fn wsola_handles_silence_short_eof_and_dynamic_rate_changes() {
        // Silence produces finite zero-bounded output without panics or NaN.
        let silence = vec![0.0_f32; 48_000 * STEREO];
        let sil_out = run_offline_stretch(&silence, 48_000, 2.0);
        assert!(sil_out.iter().all(|s| s.is_finite() && *s == 0.0));

        // Short input (< 1 WSOLA grain) flushes intact on EOF.
        let short_in: Vec<f32> = (0..600)
            .flat_map(|i| [i as f32 * 0.001, -(i as f32 * 0.001)])
            .collect();
        let short_out = run_offline_stretch(&short_in, 48_000, 1.5);
        assert_eq!(short_out, short_in);

        // Dynamic rate changes maintain buffer pointers and capacities without reallocating.
        let mut ts = WsolaTimeStretcher::new();
        let (in_ptr, in_cap, out_ptr, out_cap) = ts.buffer_ptrs_and_caps();
        let tone: Vec<f32> = (0..16_384)
            .flat_map(|i| {
                let s = (2.0 * PI * 330.0 * i as f64 / 48_000.0).sin() as f32 * 0.5;
                [s, s]
            })
            .collect();
        let mut buf = vec![0.0_f32; 2048 * STEREO];
        let mut pos = 0usize;
        for rate in [2.0_f64, 0.5_f64, 4.0_f64] {
            let take = 4096.min(tone.len() / STEREO - pos);
            pos += ts.push_input(&tone[pos * STEREO..(pos + take) * STEREO]);
            ts.process(48_000, rate, 1024);
            let _ = ts.pop_output(&mut buf);
        }
        let _ = ts.drain_to_passthrough(48_000, &mut buf);
        let (in_ptr2, in_cap2, out_ptr2, out_cap2) = ts.buffer_ptrs_and_caps();
        assert_eq!(in_ptr, in_ptr2);
        assert_eq!(in_cap, in_cap2);
        assert_eq!(out_ptr, out_ptr2);
        assert_eq!(out_cap, out_cap2);
    }

    #[test]
    fn wsola_48k_96k_192k_phase_continuity_frame_count_and_energy() {
        let freq = 440.0_f64;
        let amp = 0.65_f64;
        let phase_offset = PI / 3.0;
        let secs = 1.2_f64;

        let mut ts = WsolaTimeStretcher::new();
        let (in_ptr, in_cap, out_ptr, out_cap) = ts.buffer_ptrs_and_caps();
        let pref_ptr = ts.prefix_energy.as_ptr();
        let pref_cap = ts.prefix_energy.capacity();
        assert_eq!(ts.prefix_energy.len(), PREFIX_ENERGY_CAP);

        for sr in [48_000_u32, 96_000, 192_000] {
            let total_frames = (f64::from(sr) * secs) as usize;
            let input: Vec<f32> = (0..total_frames)
                .flat_map(|i| {
                    let t = i as f64 / f64::from(sr);
                    let l = (2.0 * PI * freq * t).sin() * amp;
                    let r = (2.0 * PI * freq * t + phase_offset).sin() * amp;
                    [l as f32, r as f32]
                })
                .collect();
            let in_mean_energy = amp * amp;
            let max_analytic_step = 2.0 * PI * freq / f64::from(sr) * amp;

            for rate in [0.5_f64, 1.5_f64, 2.0_f64] {
                ts.reset();
                let mut cursor = 0usize;
                let mut out = Vec::new();
                let mut chunk_out = vec![0.0_f32; 1024 * STEREO];
                while cursor < total_frames {
                    ts.process(sr, rate, 1024);
                    let popped = ts.pop_output(&mut chunk_out);
                    if popped > 0 {
                        out.extend_from_slice(&chunk_out[..popped * STEREO]);
                        continue;
                    }
                    let max_push = ts.max_push_frames().min(2048).min(total_frames - cursor);
                    if max_push > 0 {
                        cursor +=
                            ts.push_input(&input[cursor * STEREO..(cursor + max_push) * STEREO]);
                    } else {
                        break;
                    }
                }
                loop {
                    ts.flush_eof(sr, rate);
                    let popped = ts.pop_output(&mut chunk_out);
                    if popped == 0 {
                        break;
                    }
                    out.extend_from_slice(&chunk_out[..popped * STEREO]);
                }

                let out_frames = out.len() / STEREO;
                let expected_frames = (total_frames as f64 / rate).round() as usize;
                let rel_err =
                    (out_frames as f64 - expected_frames as f64).abs() / expected_frames as f64;
                assert!(
                    rel_err <= 0.06,
                    "sr={sr} rate={rate}: out_frames={out_frames} expected={expected_frames} rel_err={rel_err:.4}"
                );

                let f_l = dominant_frequency_hz(&out, 0, sr);
                let f_r = dominant_frequency_hz(&out, 1, sr);
                assert!(
                    (f_l - freq).abs() <= 15.0 && (f_r - freq).abs() <= 15.0,
                    "sr={sr} rate={rate}: pitch drifted L={f_l:.2} R={f_r:.2}"
                );

                let steady_lo = out_frames / 6;
                let steady_hi = (5 * out_frames) / 6;
                let mut energy_sum = 0.0_f64;
                let mut lr_dot = 0.0_f64;
                let mut ll_e = 0.0_f64;
                let mut rr_e = 0.0_f64;
                let mut max_step = 0.0_f64;
                for f in steady_lo..steady_hi {
                    let l = f64::from(out[f * STEREO]);
                    let r = f64::from(out[f * STEREO + 1]);
                    energy_sum += l * l + r * r;
                    lr_dot += l * r;
                    ll_e += l * l;
                    rr_e += r * r;
                    if f > steady_lo {
                        let pl = f64::from(out[(f - 1) * STEREO]);
                        let pr = f64::from(out[(f - 1) * STEREO + 1]);
                        max_step = max_step.max((l - pl).abs()).max((r - pr).abs());
                    }
                }
                let out_mean_energy = energy_sum / (steady_hi - steady_lo) as f64;
                let energy_ratio = out_mean_energy / in_mean_energy;
                assert!(
                    (0.92..=1.08).contains(&energy_ratio),
                    "sr={sr} rate={rate}: energy ratio {energy_ratio:.4} outside 0.92..=1.08"
                );
                assert!(
                    max_step <= max_analytic_step * 1.35,
                    "sr={sr} rate={rate}: phase discontinuity max_step={max_step:.5} > {:.5}",
                    max_analytic_step * 1.35
                );
                let corr = lr_dot / (ll_e * rr_e).sqrt().max(1e-12);
                assert!(
                    (corr - phase_offset.cos()).abs() <= 0.08,
                    "sr={sr} rate={rate}: stereo correlation {corr:.4} vs {:.4}",
                    phase_offset.cos()
                );
            }
        }

        let (in_ptr2, in_cap2, out_ptr2, out_cap2) = ts.buffer_ptrs_and_caps();
        assert_eq!(in_ptr, in_ptr2);
        assert_eq!(in_cap, in_cap2);
        assert_eq!(out_ptr, out_ptr2);
        assert_eq!(out_cap, out_cap2);
        assert_eq!(pref_ptr, ts.prefix_energy.as_ptr());
        assert_eq!(pref_cap, ts.prefix_energy.capacity());
    }

    #[test]
    fn wsola_coarse_to_fine_alignment_recovers_exact_offset_and_respects_bounds() {
        for (sr, period) in [(48_000_u32, 107_usize), (96_000, 211), (192_000, 419)] {
            let mut ts = WsolaTimeStretcher::new();
            ts.ensure_sample_rate(sr);
            let overlap = ts.params.overlap;
            let seek_half = ts.params.seek_half;
            let target_offset = seek_half + 13;
            let exact_frames = seek_half * 2 + overlap;

            let signal: Vec<f32> = (0..exact_frames + target_offset)
                .flat_map(|i| {
                    let ph = 2.0 * PI * (i as f64) / (period as f64);
                    let l = (0.6 * ph.sin() + 0.25 * (2.0 * ph).cos()) as f32;
                    let r = (0.5 * ph.cos() - 0.2 * (3.0 * ph).sin()) as f32;
                    [l, r]
                })
                .collect();

            ts.prev_tail[..overlap * STEREO].copy_from_slice(
                &signal[target_offset * STEREO..(target_offset + overlap) * STEREO],
            );
            ts.prev_tail_frames = overlap;
            let pushed = ts.push_input(&signal[..exact_frames * STEREO]);
            assert_eq!(pushed, exact_frames);

            let best = ts.find_best_alignment(0, seek_half * 2 + 64, seek_half);
            assert_eq!(
                best % period,
                target_offset % period,
                "sr={sr}: best={best} did not align with target={target_offset} mod period={period}"
            );
            assert_eq!(ts.find_best_alignment(17, 17, 17), 17);
        }
    }
}
