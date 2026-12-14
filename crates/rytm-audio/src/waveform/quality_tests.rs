use super::*;
use std::f32::consts::TAU;

fn peaks_for_equal_maxima(sr: u32) -> Vec<f32> {
    let mut samples = Vec::new();
    for bin in 0..120 {
        let sustain = [0.12, 0.35, 0.55, 0.8][bin / 30];
        for i in 0..sr / 5 {
            let v = if i < sr / 1_000 { 0.99 } else { sustain };
            samples.extend([v, -v]);
        }
    }
    samples
}

#[test]
fn equally_limited_passages_keep_their_integrated_dynamics_in_both_maps() {
    let pcm = peaks_for_equal_maxima(8_000);
    let mut live = LiveWaveformAccumulator::new(8_000, 24_000);
    live.push_interleaved_stereo(&pcm);
    let offline = analyze_stereo_pcm(&pcm, 8_000, 24_000, &AtomicBool::new(false)).unwrap();
    for map in [live.snapshot(1), offline.waveform] {
        let p: Vec<u8> = [16, 76, 136, 196].map(|i| map.peaks[i]).into();
        assert!(
            p.windows(2).all(|w| w[1].saturating_sub(w[0]) > 32),
            "{p:?}"
        );
        assert!(p[3] > 225);
    }
}

#[test]
fn coarsening_preserves_energy_not_just_the_tallest_sample() {
    let mut live = LiveWaveformAccumulator::new(8_000, 0);
    let mut pcm = Vec::new();
    for i in 0..(8_000 * 64) {
        let x = if i < 8_000 * 32 && i % 4_000 >= 2_000 {
            0.0
        } else {
            0.6
        };
        pcm.extend([x, x]);
    }
    live.push_interleaved_stereo(&pcm);
    let map = live.snapshot(1);
    assert_eq!(map.bin_width_ms, 500);
    assert!(
        map.peaks[20] > 90 && map.peaks[20] < map.peaks[108] - 35,
        "{:?}",
        &map.peaks[..5]
    );
}

fn melody_fixture(sr: u32, chorus_gain: f32) -> Vec<f32> {
    let hook = [
        392., 523., 587., 494., 659., 587., 784., 440., 523., 392., 659., 494.,
    ];
    let mut pcm = Vec::with_capacity(sr as usize * 2 * 104);
    for frame in 0..sr * 104 {
        let t = frame as f32 / sr as f32;
        let chorus_at = [24., 72.]
            .into_iter()
            .find(|&start| (start..start + 16.).contains(&t));
        let note = (t * 2.) as usize;
        let (freq, gain) = if let Some(start) = chorus_at {
            let step = ((t - start) * 2.) as usize;
            let pitch = hook[(step + step / 8) % hook.len()];
            (
                pitch,
                if start == 24. {
                    chorus_gain
                } else {
                    chorus_gain * 0.91
                },
            )
        } else {
            let pitch = 205. + ((note * 23 + note * note * 13) % 167) as f32;
            (
                pitch,
                if (48.0..55.0).contains(&t) {
                    0.68
                } else {
                    0.32
                },
            )
        };
        let phase = TAU * (t % 0.5);
        let x = gain * (phase * freq).sin() + 0.07 * (phase * 90.).sin();
        pcm.extend([x, x * 0.87]);
    }
    pcm
}

#[test]
fn repeated_melody_heads_win_over_a_louder_unrelated_break() {
    for (sr, gain) in [(8_000, 0.24), (11_025, 0.32), (16_000, 0.45)] {
        let pcm = melody_fixture(sr, gain);
        let map = analyze_stereo_pcm(&pcm, sr, 112_000, &AtomicBool::new(false))
            .unwrap()
            .waveform;
        let starts: Vec<_> = map
            .sections
            .iter()
            .filter(|s| s.kind == WaveformSectionKind::Chorus)
            .map(|s| s.start_ms)
            .collect();
        assert_eq!(starts.len(), 2, "{sr}: {:?}", map.sections);
        for (actual, expected) in starts.iter().zip([24_000, 72_000]) {
            assert!(actual.abs_diff(expected) <= 600, "{sr}: {starts:?}");
        }
        assert!(
            map.sections
                .windows(2)
                .all(|p| p[0].end_ms == p[1].start_ms)
        );
        assert_eq!(map.sections.last().unwrap().end_ms, 104_000);
    }
}

#[test]
fn steady_material_has_no_fabricated_hook_or_midpoint() {
    let pcm: Vec<_> = (0..8_000 * 64)
        .flat_map(|i| [0.36 * (TAU * 330. * i as f32 / 8_000.).sin(); 2])
        .collect();
    let map = analyze_stereo_pcm(&pcm, 8_000, 64_000, &AtomicBool::new(false))
        .unwrap()
        .waveform;
    assert!(!map.sections.iter().any(|s| matches!(
        s.kind,
        WaveformSectionKind::Chorus | WaveformSectionKind::Drop
    )));
    assert_eq!(map.peak_drop_ms, None);
    assert_eq!(map.climax_ms, None);
}

#[test]
fn a_repeating_beat_under_the_entire_track_does_not_mark_a_chorus() {
    for length in [2, 4, 7] {
        let pattern: Vec<_> = (0..length * 8_000)
            .map(|i| {
                let t = i as f32 / 8_000.;
                let note = [220., 392., 330., 294.][(i / 4_000) % 4];
                0.25 * (TAU * note * t).sin()
                    + 0.5 * (-16. * (t % 0.5)).exp() * (TAU * 62. * t).sin()
            })
            .collect();
        let pcm: Vec<_> = pattern
            .iter()
            .cycle()
            .take(8_000 * 100)
            .flat_map(|&x| [x, x])
            .collect();
        let map = analyze_stereo_pcm(&pcm, 8_000, 100_000, &AtomicBool::new(false))
            .unwrap()
            .waveform;
        assert!(
            !map.sections
                .iter()
                .any(|s| s.kind == WaveformSectionKind::Chorus),
            "{length} {:?}",
            map.sections
        );
    }
}

#[test]
fn many_drops_stay_within_budget_and_cover_the_tail() {
    let rms: Vec<_> = (0..4_500)
        .map(|i| match i % 70 {
            0..=22 => 0.9,
            61..=69 => 0.05,
            _ => 0.4,
        })
        .collect();
    let seg = segment_sections(&rms, &rms, 900_000);
    assert!(
        seg.sections
            .iter()
            .any(|s| s.kind == WaveformSectionKind::Drop)
    );
    assert!(seg.sections.len() <= MAX_WAVEFORM_SECTIONS);
    assert_eq!(seg.sections.last().unwrap().end_ms, 900_000);
    assert!(
        seg.sections
            .windows(2)
            .all(|p| p[0].end_ms == p[1].start_ms)
    );
}
