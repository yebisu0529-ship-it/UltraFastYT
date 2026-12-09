//! ITU-R BS.775 positional multichannel-to-stereo downmix helpers.

use symphonia::core::audio::Channels;

/// Downmix interleaved `channels`-count PCM frames into interleaved stereo `out`
/// using default SMPTE/WAV positional speaker assignment.
pub fn downmix_interleaved_to_stereo(samples: &[f32], channels: usize, out: &mut Vec<f32>) {
    use std::f32::consts::FRAC_1_SQRT_2;

    if channels == 0 || samples.len() < channels {
        return;
    }
    let frames = samples.len() / channels;
    out.reserve(frames * 2);

    match channels {
        1 => {
            for &v in &samples[..frames] {
                out.push(v);
                out.push(v);
            }
        }
        2 => {
            out.extend_from_slice(&samples[..frames * 2]);
        }
        // 3.0 (FL, FR, FC)
        3 => {
            let norm = 1.0_f32 / (1.0 + FRAC_1_SQRT_2);
            for frame in samples[..frames * 3].as_chunks::<3>().0 {
                let c = frame[2] * FRAC_1_SQRT_2;
                out.push((frame[0] + c) * norm);
                out.push((frame[1] + c) * norm);
            }
        }
        // Quad (FL, FR, BL, BR)
        4 => {
            let norm = 1.0_f32 / (1.0 + FRAC_1_SQRT_2);
            for frame in samples[..frames * 4].as_chunks::<4>().0 {
                out.push((frame[0] + frame[2] * FRAC_1_SQRT_2) * norm);
                out.push((frame[1] + frame[3] * FRAC_1_SQRT_2) * norm);
            }
        }
        // 5.0 (FL, FR, FC, SL, SR)
        5 => {
            let norm = 1.0_f32 / (1.0 + 2.0 * FRAC_1_SQRT_2);
            for frame in samples[..frames * 5].as_chunks::<5>().0 {
                let c = frame[2] * FRAC_1_SQRT_2;
                out.push((frame[0] + c + frame[3] * FRAC_1_SQRT_2) * norm);
                out.push((frame[1] + c + frame[4] * FRAC_1_SQRT_2) * norm);
            }
        }
        // 5.1 (FL, FR, FC, LFE, SL, SR) — LFE excluded per ITU-R BS.775
        6 => {
            let norm = 1.0_f32 / (1.0 + 2.0 * FRAC_1_SQRT_2);
            for frame in samples[..frames * 6].as_chunks::<6>().0 {
                let c = frame[2] * FRAC_1_SQRT_2;
                out.push((frame[0] + c + frame[4] * FRAC_1_SQRT_2) * norm);
                out.push((frame[1] + c + frame[5] * FRAC_1_SQRT_2) * norm);
            }
        }
        // 7.1 (FL, FR, FC, LFE, BL, BR, SL, SR) — LFE excluded per ITU-R BS.775
        8 => {
            let norm = 1.0_f32 / (1.0 + 3.0 * FRAC_1_SQRT_2);
            for frame in samples[..frames * 8].as_chunks::<8>().0 {
                let c = frame[2] * FRAC_1_SQRT_2;
                out.push((frame[0] + c + (frame[4] + frame[6]) * FRAC_1_SQRT_2) * norm);
                out.push((frame[1] + c + (frame[5] + frame[7]) * FRAC_1_SQRT_2) * norm);
            }
        }
        // Arbitrary odd/multi-ch (>6 excluding 8): balanced left/right/center fold.
        n => {
            let l_count = n.div_ceil(2);
            let r_count = n / 2;
            let l_scale = 1.0_f32 / l_count as f32;
            let r_scale = 1.0_f32 / r_count.max(1) as f32;
            for frame in samples[..frames * n].chunks_exact(n) {
                let mut l = 0.0_f32;
                let mut r = 0.0_f32;
                for (ch, &sample) in frame.iter().enumerate() {
                    if ch % 2 == 0 {
                        l += sample;
                    } else {
                        r += sample;
                    }
                }
                out.push(l * l_scale);
                out.push(r * r_scale);
            }
        }
    }
}

fn channel_lr_gains(ch: Channels) -> (f32, f32) {
    use std::f32::consts::FRAC_1_SQRT_2;

    if ch.intersects(Channels::LFE1 | Channels::LFE2) {
        return (0.0, 0.0);
    }
    if ch == Channels::FRONT_LEFT {
        return (1.0, 0.0);
    }
    if ch == Channels::FRONT_RIGHT {
        return (0.0, 1.0);
    }
    if ch.intersects(
        Channels::FRONT_CENTRE
            | Channels::REAR_CENTRE
            | Channels::TOP_FRONT_CENTRE
            | Channels::FRONT_CENTRE_HIGH,
    ) {
        return (FRAC_1_SQRT_2, FRAC_1_SQRT_2);
    }
    if ch.intersects(
        Channels::REAR_LEFT
            | Channels::SIDE_LEFT
            | Channels::FRONT_LEFT_CENTRE
            | Channels::FRONT_LEFT_WIDE
            | Channels::FRONT_LEFT_HIGH
            | Channels::TOP_FRONT_LEFT
            | Channels::TOP_REAR_LEFT
            | Channels::REAR_LEFT_CENTRE,
    ) {
        return (FRAC_1_SQRT_2, 0.0);
    }
    if ch.intersects(
        Channels::REAR_RIGHT
            | Channels::SIDE_RIGHT
            | Channels::FRONT_RIGHT_CENTRE
            | Channels::FRONT_RIGHT_WIDE
            | Channels::FRONT_RIGHT_HIGH
            | Channels::TOP_FRONT_RIGHT
            | Channels::TOP_REAR_RIGHT
            | Channels::REAR_RIGHT_CENTRE,
    ) {
        return (0.0, FRAC_1_SQRT_2);
    }
    (FRAC_1_SQRT_2, FRAC_1_SQRT_2)
}

/// Downmix interleaved PCM frames into stereo using Symphonia's explicit
/// speaker-position `Channels` bitmask so layouts such as 2.1 (`FL | FR | LFE1`)
/// exclude LFE rather than mistaking it for front-center.
pub fn downmix_interleaved_with_channels(
    samples: &[f32],
    channels: Channels,
    out: &mut Vec<f32>,
) {
    let ch_count = channels.count();
    if ch_count == 0 || samples.len() < ch_count {
        return;
    }
    let frames = samples.len() / ch_count;
    out.reserve(frames * 2);

    if ch_count == 1 && !channels.intersects(Channels::LFE1 | Channels::LFE2) {
        for &v in &samples[..frames] {
            out.push(v);
            out.push(v);
        }
        return;
    }
    if ch_count == 2 && channels == (Channels::FRONT_LEFT | Channels::FRONT_RIGHT) {
        out.extend_from_slice(&samples[..frames * 2]);
        return;
    }

    let mut gains = [(0.0_f32, 0.0_f32); 32];
    let mut mapped = 0usize;
    let mut sum_l = 0.0_f32;
    let mut sum_r = 0.0_f32;
    for ch in channels.iter() {
        if mapped >= gains.len() {
            break;
        }
        let (gl, gr) = channel_lr_gains(ch);
        gains[mapped] = (gl, gr);
        sum_l += gl;
        sum_r += gr;
        mapped += 1;
    }
    if mapped != ch_count {
        downmix_interleaved_to_stereo(samples, ch_count, out);
        return;
    }
    let norm_l = 1.0_f32 / sum_l.max(1.0);
    let norm_r = 1.0_f32 / sum_r.max(1.0);

    for frame in samples[..frames * ch_count].chunks_exact(ch_count) {
        let mut l = 0.0_f32;
        let mut r = 0.0_f32;
        for (i, &s) in frame.iter().enumerate() {
            l += s * gains[i].0;
            r += s * gains[i].1;
        }
        out.push(l * norm_l);
        out.push(r * norm_r);
    }
}

#[cfg(test)]
mod tests {
    use super::downmix_interleaved_to_stereo;

    #[test]
    fn downmix_handles_mono_and_stereo() {
        let mut out = Vec::new();
        downmix_interleaved_to_stereo(&[0.25, -0.5], 1, &mut out);
        assert_eq!(out, vec![0.25, 0.25, -0.5, -0.5]);

        out.clear();
        downmix_interleaved_to_stereo(&[0.1, 0.2, 0.3, 0.4], 2, &mut out);
        assert_eq!(out, vec![0.1, 0.2, 0.3, 0.4]);
    }

    #[test]
    fn downmix_5_1_excludes_lfe_applies_center_minus_3db_and_normalizes_unity() {
        let mut out = Vec::new();
        // LFE only -> silent stereo output
        downmix_interleaved_to_stereo(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0], 6, &mut out);
        assert_eq!(out, vec![0.0, 0.0]);

        // Center only -> equal L/R at FL*FRAC_1_SQRT_2 ratio vs FL-only
        out.clear();
        downmix_interleaved_to_stereo(&[1.0, 0.0, 0.0, 0.0, 0.0, 0.0], 6, &mut out);
        let fl_only_l = out[0];
        out.clear();
        downmix_interleaved_to_stereo(&[0.0, 0.0, 1.0, 0.0, 0.0, 0.0], 6, &mut out);
        assert!((out[0] - out[1]).abs() < 1e-6);
        assert!(((out[0] / fl_only_l) - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5);

        // Full unity across all channels never exceeds 1.0
        out.clear();
        downmix_interleaved_to_stereo(&[1.0; 6], 6, &mut out);
        assert!(out.iter().all(|s| (-1.0..=1.0 + 1e-6).contains(s)));
    }

    #[test]
    fn downmix_7_1_routes_back_and_side_without_clipping() {
        let mut out = Vec::new();
        // BL=1.0 -> left only; BR=1.0 -> right only
        downmix_interleaved_to_stereo(&[0.0, 0.0, 0.0, 0.9, 1.0, 0.0, 0.0, 0.0], 8, &mut out);
        assert!(out[0] > 0.2);
        assert_eq!(out[1], 0.0);

        out.clear();
        downmix_interleaved_to_stereo(&[1.0; 8], 8, &mut out);
        assert!(out.iter().all(|&s| s <= 1.0 + 1e-6));
    }

    #[test]
    fn downmix_with_channels_distinguishes_2_1_lfe_from_3_0_center() {
        use super::downmix_interleaved_with_channels;
        use symphonia::core::audio::Channels;

        let ch_2_1 = Channels::FRONT_LEFT | Channels::FRONT_RIGHT | Channels::LFE1;
        let ch_3_0 = Channels::FRONT_LEFT | Channels::FRONT_RIGHT | Channels::FRONT_CENTRE;

        let mut out_2_1 = Vec::new();
        downmix_interleaved_with_channels(&[0.5, -0.25, 0.9], ch_2_1, &mut out_2_1);
        assert_eq!(
            out_2_1,
            vec![0.5, -0.25],
            "2.1 LFE must be excluded and leave FL/FR unattenuated"
        );

        let mut out_3_0 = Vec::new();
        downmix_interleaved_with_channels(&[0.0, 0.0, 1.0], ch_3_0, &mut out_3_0);
        assert!((out_3_0[0] - out_3_0[1]).abs() < 1e-6);
        assert!(out_3_0[0] > 0.35, "3.0 FC must mix into L/R");
    }
}
