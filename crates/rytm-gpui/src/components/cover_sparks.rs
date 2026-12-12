use gpui::{Bounds, Hsla, IntoElement, Styled, canvas, point, px, rgb, size};
use rytm_core::{AppAxis, PlaybackStatus, WaveformFxMode};

use super::dock::rounded_quad;
use crate::{
    state::{AppStore, WaveformFrameSample},
    theme::RytmThemePalette,
};

const SUBTLE_FX_SCALE: f32 = 0.35;
const MIN_ALPHA: f32 = 0.045;

fn unit(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

pub(crate) fn audio_presence(sample: &WaveformFrameSample) -> f32 {
    let energy = unit(sample.energy).max(unit(sample.bass));
    ((energy - 0.012) * 5.0).clamp(0.0, 1.0)
}

fn particle_level(playing: bool, mode: WaveformFxMode, sample: &WaveformFrameSample) -> f32 {
    if !playing || mode == WaveformFxMode::Off || sample.fx_mode == WaveformFxMode::Off {
        return 0.0;
    }
    let bass = unit(sample.bass);
    let subtle = mode == WaveformFxMode::Subtle || sample.fx_mode == WaveformFxMode::Subtle;
    let gain = if subtle { SUBTLE_FX_SCALE } else { 1.0 };
    let beat = unit(sample.beat_pulse).min(gain);
    audio_presence(sample) * ((0.42 + 0.18 * bass) * gain + 0.82 * beat).min(gain)
}

#[derive(Clone, Copy)]
pub(crate) enum Layout {
    Mini,
    Home,
    Stage,
}

impl Layout {
    fn dimensions(self) -> (usize, f32, u64) {
        match self {
            Self::Mini => (16, 1.0, 1_150),
            Self::Home => (40, 1.28, 1_900),
            Self::Stage => (42, 1.32, 900),
        }
    }
}

fn spark(i: usize, position_ms: u64, w: f32, h: f32, layout: Layout) -> (f32, f32, f32) {
    let seed = (i as u32 + 1).wrapping_mul(0x9e37_79b9);
    let period = layout.dimensions().2 + u64::from(seed >> 22);
    let age = ((position_ms % period + u64::from(seed)) % period) as f32 / period as f32;
    let phase = (seed & 255) as f32 / 255.0;
    let spread = ((seed >> 10) & 255) as f32 / 255.0;
    let trail = phase * phase + (age - 0.5) * 0.095;
    let edge = if i % 5 == 3 { 1.0 - trail } else { trail };
    let gap = match layout {
        Layout::Mini => 2.4 + 2.0 * spread + 1.9 * age,
        Layout::Home => 3.5 + 8.0 * spread + 5.0 * age,
        Layout::Stage if matches!(i % 6, 0 | 2) => 4.1 + 1.1 * spread + 2.8 * age,
        Layout::Stage => 4.0 + (10.0 + 10.0 * spread) * age,
    };
    let (x, y) = match i % 6 {
        0 | 2 => (w * edge, -gap),
        1 | 3 => (w * (1.0 - edge), h + gap),
        4 => (-gap, h * edge.clamp(0.0, 1.0)),
        _ => (w + gap, h * (1.0 - edge).clamp(0.0, 1.0)),
    };
    (x, y, 4.0 * age * (1.0 - age))
}

pub(crate) fn render(
    store: &AppStore,
    reduce_motion: bool,
    palette: &RytmThemePalette,
    layout: Layout,
) -> Option<impl IntoElement + use<>> {
    let frame = &store.waveform_frame;
    let playing = store.axis == AppAxis::Music
        && store.playback.status == PlaybackStatus::Playing
        && store.playback.current_track.is_some();
    let level = particle_level(playing, store.effective_waveform_fx(reduce_motion), frame);
    paint(layout, frame.position_ms, level, palette)
}

pub(super) fn paint(
    layout: Layout,
    position_ms: u64,
    level: f32,
    palette: &RytmThemePalette,
) -> Option<impl IntoElement + use<>> {
    if level < MIN_ALPHA {
        return None;
    }
    let mut accent = Hsla::from(rgb(palette.accent));
    let mut pearl = Hsla::from(rgb(palette.secondary_accent));
    accent.l = if palette.dark { 0.74 } else { 0.36 };
    pearl.l = if palette.dark { 0.93 } else { 0.41 };
    Some(
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let w = f32::from(bounds.size.width);
                let h = f32::from(bounds.size.height);
                let (count, scale, _) = layout.dimensions();
                for i in 0..count {
                    let (x, y, envelope) = spark(i, position_ms, w, h, layout);
                    let alpha = level * envelope;
                    if alpha < MIN_ALPHA {
                        continue;
                    }
                    let color = if i % 3 == 0 { pearl } else { accent };
                    let radius = [1.18, 0.72, 0.96, 0.82, 0.65][i % 5];
                    let center = bounds.origin + point(px(x), px(y));
                    for (r, a) in [(2.25, alpha * 0.16), (radius, alpha)] {
                        let r = px(r * scale);
                        let origin = center - point(r, r);
                        window.paint_quad(rounded_quad(
                            Bounds::new(origin, size(r * 2.0, r * 2.0)),
                            r,
                            color.alpha(a),
                        ));
                    }
                }
            },
        )
        .absolute()
        .inset_0(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn particles_need_audible_music_and_follow_the_fx_setting() {
        use WaveformFxMode::{Dynamic, Off, Subtle};

        let mut sample = WaveformFrameSample {
            energy: 0.4,
            bass: 0.45,
            fx_mode: Dynamic,
            ..Default::default()
        };
        let quiet = particle_level(true, Dynamic, &sample);
        sample.beat_pulse = 0.7;
        let beat = particle_level(true, Dynamic, &sample);
        assert!(quiet > 0.0 && beat > quiet && beat <= 1.0);
        assert_eq!(particle_level(false, Dynamic, &sample), 0.0);
        assert_eq!(particle_level(true, Off, &sample), 0.0);
        assert!(particle_level(true, Subtle, &sample) <= SUBTLE_FX_SCALE);
        sample.fx_mode = Subtle;
        sample.beat_pulse *= SUBTLE_FX_SCALE;
        assert!((particle_level(true, Subtle, &sample) - beat * SUBTLE_FX_SCALE).abs() < 1e-5);
        sample.energy = 0.0;
        sample.bass = 0.0;
        sample.drop_impact = 1.0;
        assert_eq!(particle_level(true, Subtle, &sample), 0.0);
        sample.energy = f32::NAN;
        sample.bass = f32::INFINITY;
        assert_eq!(particle_level(true, Dynamic, &sample), 0.0);
    }

    #[test]
    fn particles_and_their_halos_stay_in_the_available_margin() {
        for (w, h, layout, top, margin) in [
            (58.0, 58.0, Layout::Mini, 9.0, 9.0),
            (74.0, 58.0, Layout::Mini, 9.0, 9.0),
            (96.0, 96.0, Layout::Home, 20.0, 20.0),
            (148.0, 148.0, Layout::Home, 20.0, 20.0),
            (150.0, 150.0, Layout::Stage, 11.0, 28.0),
            (216.0, 216.0, Layout::Stage, 11.0, 28.0),
            (284.0, 284.0, Layout::Stage, 11.0, 28.0),
        ] {
            let (count, scale, _) = layout.dimensions();
            let radius = 2.25 * scale;
            for ms in (0..6_000).step_by(17).chain([u64::MAX]) {
                for i in 0..count {
                    let (x, y, a) = spark(i, ms, w, h, layout);
                    let distance = (-x).max(x - w).max(-y).max(y - h);
                    assert!(distance > radius && distance + radius <= margin);
                    assert!(y - radius >= -top);
                    assert!((0.0..=1.0).contains(&a));
                }
            }
        }
    }
}
