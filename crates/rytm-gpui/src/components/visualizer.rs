use std::time::Instant;

use gpui::{
    AnyElement, Background, Bounds, Context, Hsla, IntoElement, PathBuilder, Pixels, Point, Styled,
    Window, canvas, fill, linear_color_stop, linear_gradient, point, px, rgb, size,
};
use rytm_core::{PlaybackStatus, WaveformFxMode};

use crate::{
    app::UltraFastApp,
    state::{AppStore, VisualizerMode, WaveformFrameSample},
    theme::RytmThemePalette,
};

const BINS: usize = 64;
const HISTORY: usize = 48;
const STEP: f32 = 1.0 / 24.0;
const RANGES: [std::ops::Range<usize>; 3] = [0..20, 20..46, 46..BINS];

fn unit(v: f32) -> f32 {
    if v.is_finite() { v.clamp(0., 1.) } else { 0. }
}

#[derive(Clone, Copy)]
struct Signal {
    levels: [f32; BINS],
    peaks: [f32; BINS],
    energy: [f32; 3],
    attack: [f32; 3],
    pulse: f32,
    history: [[f32; 3]; HISTORY],
}

impl Signal {
    const ZERO: Self = Self {
        levels: [0.; BINS],
        peaks: [0.; BINS],
        energy: [0.; 3],
        attack: [0.; 3],
        pulse: 0.,
        history: [[0.; 3]; HISTORY],
    };

    fn presence(&self) -> f32 {
        unit(self.energy.into_iter().fold(0., f32::max) * 4.0)
    }

    fn peak(&self, i: usize, count: usize) -> (f32, f32) {
        let from = i * BINS / count;
        let to = ((i + 1) * BINS / count).max(from + 1);
        let rms = self.levels[from..to].iter().map(|v| v * v).sum::<f32>() / (to - from) as f32;
        (
            rms.sqrt(),
            self.peaks[from..to].iter().copied().fold(0., f32::max),
        )
    }
}

struct Meter {
    short: [f32; BINS],
    long: [f32; BINS],
    signal: Signal,
    last: Instant,
    last_position: Option<u64>,
    track: String,
    since_history: f32,
}

impl Meter {
    fn new(now: Instant) -> Self {
        Self {
            short: [0.; BINS],
            long: [0.; BINS],
            signal: Signal::ZERO,
            last: now,
            last_position: None,
            track: String::new(),
            since_history: 0.,
        }
    }

    fn sample(&mut self, bands: Option<&[f32]>, map: &WaveformFrameSample, dt: f32) {
        let dt = dt.clamp(0., 0.12);
        let fast = 1. - (-dt / 0.040).exp();
        let decay = 1. - (-dt / 0.075).exp();
        let slow = 1. - (-dt / 1.75).exp();
        let fallback = [map.bass, map.mid, map.high];
        let s = &mut self.signal;
        for (k, range) in RANGES.into_iter().enumerate() {
            let (mut power, mut hit, mut strongest) = (0., 0.0_f32, 0.0_f32);
            let n = range.len() as f32;
            for i in range {
                let input = match bands {
                    Some(v) => unit(v.get(i).copied().unwrap_or_default()),
                    None if map.has_waveform => unit(fallback[k]).powi(2) * 0.22,
                    _ => 0.,
                };
                let current = input * input;
                self.short[i] +=
                    (current - self.short[i]) * if current > self.short[i] { fast } else { decay };
                if self.last_position.is_none() {
                    self.long[i] = current;
                }
                self.long[i] += (current - self.long[i]) * slow;
                let short = self.short[i].max(0.);
                let long = self.long[i].max(0.);
                let relative = (short - long) / (short + long + 1e-6);
                let loud = unit((short.max(1e-7).log10() + 6.6) / 6.6);
                let level = unit(loud * (0.78 + 0.38 * relative) + 0.16 * relative);
                s.levels[i] = level;
                s.peaks[i] = (s.peaks[i] - dt * 0.72).max(level);
                power += level * level;
                hit = hit.max(loud * relative);
                strongest = strongest.max(level);
            }
            s.energy[k] = 0.62 * (power / n).sqrt() + 0.38 * strongest;
            s.attack[k] = hit.max(s.attack[k] * (-dt * 9.).exp());
        }
        s.pulse = unit(map.beat_pulse.max(map.drop_impact)).max(s.attack[0]) * s.presence();
        self.since_history += dt;
        while self.since_history >= STEP {
            self.since_history -= STEP;
            s.history.rotate_left(1);
            s.history[HISTORY - 1] =
                std::array::from_fn(|i| unit(s.energy[i] + s.attack[i] * 0.34));
        }
        self.last_position = Some(map.position_ms);
    }

    fn update(&mut self, store: &AppStore, now: Instant, active: bool) -> Signal {
        let track = store
            .playback
            .current_track
            .as_ref()
            .map_or("", |t| t.id.as_str());
        let pos = store.waveform_frame.position_ms;
        if !active
            && store.playback.status == PlaybackStatus::Paused
            && self.track == track
            && self
                .last_position
                .is_some_and(|last| pos.abs_diff(last) < 650)
        {
            self.last = now;
            return self.signal;
        }
        if !active || track.is_empty() {
            if self.last_position.is_some() {
                *self = Self::new(now);
            }
            return Signal::ZERO;
        }
        let elapsed = now.saturating_duration_since(self.last).as_secs_f32();
        if track != self.track
            || elapsed > 0.6
            || self.last_position.is_some_and(|prev| {
                prev > pos.saturating_add(150) || pos > prev.saturating_add(650)
            })
        {
            *self = Self::new(now);
            self.track.push_str(track);
        }
        let dt = if self.last_position.is_none() {
            STEP
        } else {
            elapsed
        };
        self.last = now;
        self.sample(store.recent_spectrum(), &store.waveform_frame, dt);
        self.signal
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Frame {
    pub(crate) accent: Hsla,
    colors: [Hsla; 3],
    mode: VisualizerMode,
    signal: Signal,
    strength: f32,
    surround_active: bool,
    phase: f32,
}

pub(crate) fn frame(
    store: &AppStore,
    accent: Hsla,
    p: &RytmThemePalette,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> Frame {
    let meter =
        window.use_keyed_state("stage-live-spectrum", cx, |_, _| Meter::new(Instant::now()));
    let mode = store.visualizer_mode;
    let motion = !cx.reduce_motion() && mode != VisualizerMode::Off;
    let active = motion && store.playback.status == PlaybackStatus::Playing;
    let signal = meter.update(cx, |m, _| m.update(store, Instant::now(), active));
    let mut main = accent;
    let mut second: Hsla = rgb(p.secondary_accent).into();
    let mut high: Hsla = rgb(p.accent).into();
    if (main.h - second.h)
        .abs()
        .min(1. - (main.h - second.h).abs())
        < 0.12
    {
        second.h = (main.h + 0.18).fract();
    }
    high.h = (main.h + 0.86).fract();
    for color in [&mut main, &mut second, &mut high] {
        color.s = color.s.max(0.65);
        color.l = if p.dark {
            color.l.clamp(0.63, 0.78)
        } else {
            color.l.clamp(0.32, 0.48)
        };
    }
    Frame {
        accent,
        colors: [main, second, high],
        mode,
        signal,
        surround_active: active && store.config.waveform_fx_mode != WaveformFxMode::Off,
        strength: signal.presence()
            * if store.config.waveform_fx_mode == WaveformFxMode::Subtle {
                0.60
            } else {
                1.0
            },
        phase: (store.waveform_frame.position_ms % 1_200_000) as f32 * 0.001,
    }
}

fn gradient(angle: f32, a: Hsla, b: Hsla) -> Background {
    linear_gradient(angle, linear_color_stop(a, 0.), linear_color_stop(b, 1.))
}

fn path(
    mut builder: PathBuilder,
    points: impl IntoIterator<Item = Point<Pixels>>,
    close: bool,
    color: impl Into<Background>,
    window: &mut Window,
) {
    let mut points = points.into_iter();
    let Some(p) = points.next() else { return };
    builder.move_to(p);
    for p in points {
        builder.line_to(p);
    }
    if close {
        builder.close();
    }
    if let Ok(p) = builder.build() {
        window.paint_path(p, color);
    }
}

fn dot(pos: Point<Pixels>, r: f32, color: Hsla, window: &mut Window) {
    window.paint_quad(
        fill(
            Bounds::new(pos - point(px(r), px(r)), size(px(r * 2.), px(r * 2.))),
            color,
        )
        .corner_radii(px(r)),
    );
}

#[derive(Clone, Copy)]
struct Flank {
    inner: f32,
    reach: f32,
    top: f32,
    height: f32,
    sign: f32,
}

impl Flank {
    fn new(width: f32, edge: f32, top: f32, sign: f32) -> Option<Self> {
        let reach = (width - edge) * 0.5 - 12.;
        (reach >= 18. && edge >= 80.).then_some(Self {
            inner: width * 0.5 + sign * (edge * 0.5 + 7.),
            reach: reach.min(edge * 0.62),
            top,
            height: edge,
            sign,
        })
    }

    fn xy(&self, x: f32, y: f32) -> Point<Pixels> {
        point(
            px(self.inner + self.sign * unit(x) * self.reach),
            px(self.top + self.height * unit(y)),
        )
    }
}

impl Frame {
    pub(crate) fn surround(
        self,
        width: f32,
        edge: f32,
        top: f32,
        visibility: f32,
    ) -> Option<AnyElement> {
        let alpha = self.strength * unit(visibility);
        if !self.surround_active || alpha < 0.015 || self.mode == VisualizerMode::Off {
            return None;
        }
        let sides = [
            Flank::new(width, edge, top, -1.)?,
            Flank::new(width, edge, top, 1.)?,
        ];
        Some(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    for side in sides {
                        self.paint_side(side, bounds.origin, alpha, window);
                    }
                },
            )
            .absolute()
            .inset_0()
            .size_full()
            .into_any_element(),
        )
    }

    fn paint_side(&self, side: Flank, origin: Point<Pixels>, alpha: f32, window: &mut Window) {
        let at = |x, y| origin + side.xy(x, y);
        let s = &self.signal;
        let colors = self.colors;
        let dir = if side.sign > 0. { 90. } else { 270. };
        match self.mode {
            VisualizerMode::Aurora => {
                for (k, color) in colors.into_iter().enumerate() {
                    let q = k as f32;
                    let power = s.energy[k];
                    let lift = s.attack[k];
                    if power < 0.02 {
                        continue;
                    }
                    let contour = |i: usize, rim: bool| {
                        let t = i as f32 / 32.;
                        let envelope = (std::f32::consts::PI * t).sin();
                        let bend = (self.phase * 1.6 + 3. * t + 1.6 * q).sin();
                        let shimmer = (i as f32 * 0.29 + q * 2.2 - self.phase * 1.3).cos();
                        let local = s.history[i + HISTORY - 33][k];
                        let radius = 0.13 + 0.15 * q + 0.40 * power + lift * 0.16 + local * 0.16;
                        let x = if rim {
                            radius + bend * 0.10 + shimmer * 0.06
                        } else {
                            (radius * 0.28 + 0.09 * shimmer).max(0.)
                        };
                        at(x * envelope, 0.03 + 0.94 * t)
                    };
                    let crest = std::array::from_fn::<_, 33, _>(|i| contour(i, true));
                    let inner = (0..33).rev().map(|i| contour(i, false));
                    let intensity = alpha * (0.24 + 0.54 * power + 0.2 * lift);
                    path(
                        PathBuilder::fill(),
                        crest.into_iter().chain(inner),
                        true,
                        gradient(
                            dir,
                            color.opacity(0.025 * alpha),
                            color.opacity(intensity * 0.42),
                        ),
                        window,
                    );
                    path(
                        PathBuilder::stroke(px(1.2 + lift)),
                        crest,
                        false,
                        color.opacity(intensity.max(0.0)),
                        window,
                    );
                }
            }
            VisualizerMode::NeonBar => {
                let count = (side.height / 8.0).floor().clamp(14., 27.) as usize;
                for i in 0..count {
                    let (level, peak) = s.peak(i, count);
                    if level < 0.025 {
                        continue;
                    }
                    let y = 0.94 - 0.88 * (i as f32 + 0.5) / count as f32;
                    let c = colors[i * 3 / count];
                    let len = unit(level * (1.0 + 0.12 * s.pulse));
                    let a = at(0., y);
                    let b = at(len, y);
                    let h = px((side.height * 0.44 / count as f32).clamp(2.0, 4.));
                    let bar = Bounds::new(
                        point(a.x.min(b.x), a.y - h * 0.5),
                        size((a.x - b.x).abs(), h),
                    );
                    window.paint_quad(
                        fill(
                            bar,
                            gradient(dir, c.opacity(alpha * 0.09), c.opacity(alpha * 0.90)),
                        )
                        .corner_radii(h * 0.5),
                    );
                    dot(at(peak.max(len), y), 1.3, c.opacity(alpha), window);
                }
            }
            VisualizerMode::Radial => {
                let mut halo = PathBuilder::stroke(px(3.6));
                let mut beams = PathBuilder::stroke(px(1.4));
                for i in 0..32 {
                    let (level, peak) = s.peak(i, 32);
                    if level < 0.035 {
                        continue;
                    }
                    let v = (i as f32 - 15.5) / 16.;
                    let extent = unit(level * (1. + 0.28 * s.pulse)) * (1. - v.abs() * 0.18);
                    let a = at(0., 0.5 + v * 0.31);
                    let b = at(extent, 0.5 + v * (0.31 + 0.19 * extent));
                    for builder in [&mut halo, &mut beams] {
                        builder.move_to(a);
                        builder.line_to(b);
                    }
                    if peak > 0.24 && i % 2 == 0 {
                        let radius = unit(extent + 0.10);
                        dot(
                            at(radius, 0.5 + v * (0.31 + 0.19 * radius)),
                            0.8 + 0.9 * s.pulse,
                            colors[i * 3 / 32].opacity(alpha * 0.85),
                            window,
                        );
                    }
                }
                if let Ok(p) = halo.build() {
                    window.paint_path(p, colors[1].opacity(alpha * 0.16));
                }
                if let Ok(p) = beams.build() {
                    window.paint_path(
                        p,
                        gradient(
                            180.,
                            colors[2].opacity(alpha),
                            colors[0].opacity(alpha * 0.84),
                        ),
                    );
                }
            }
            VisualizerMode::Prism => {
                for i in 0..9 {
                    let k = i / 3;
                    let (amp, _) = s.peak(i, 9);
                    if amp < 0.025 {
                        continue;
                    }
                    let y = 0.94 - 0.104 * i as f32;
                    let c = colors[k];
                    let facet = 0.54 + 0.26 * (i as f32 * 2.7 + self.phase * 0.6).sin();
                    let tip = at(unit(0.08 + amp * facet + s.attack[k] * 0.25), y - 0.085);
                    let points = [at(0., y), tip, at(0., y - 0.16)];
                    path(
                        PathBuilder::fill(),
                        points,
                        true,
                        gradient(
                            dir,
                            c.opacity(alpha * 0.05),
                            c.opacity(alpha * (0.26 + 0.46 * amp)),
                        ),
                        window,
                    );
                    path(
                        PathBuilder::stroke(px(1.1)),
                        [at(0.0, y - 0.08), tip, at(0., y - 0.16)],
                        false,
                        c.opacity(alpha * (0.38 + 0.56 * amp)),
                        window,
                    );
                }
            }
            VisualizerMode::Off => {}
        }
    }

    pub(crate) fn analyzer(self) -> AnyElement {
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                if self.strength >= 0.01 {
                    self.paint_display(bounds, window);
                }
            },
        )
        .size_full()
        .into_any_element()
    }

    fn paint_display(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        let w = bounds.size.width - px(20.);
        let h = bounds.size.height - px(14.);
        if w <= px(8.) || h <= px(8.) {
            return;
        }
        let at = |x: f32, y: f32| {
            point(
                bounds.left() + px(10.) + w * x,
                bounds.top() + px(7.) + h * y,
            )
        };
        let s = &self.signal;
        let a = self.strength;
        let colors = self.colors;
        match self.mode {
            VisualizerMode::Aurora => {
                for (k, c) in colors.into_iter().enumerate() {
                    let ribbon = |i: usize, sign: f32| {
                        let t = i as f32 / (HISTORY - 1) as f32;
                        let loud = s.history[i][k];
                        let previous = s.history[i.saturating_sub(1)][k];
                        let next = s.history[(i + 1).min(HISTORY - 1)][k];
                        let value = 0.25 * (previous + next) + 0.5 * loud;
                        let center = 0.26
                            + 0.24 * k as f32
                            + (value - 0.4)
                                * 0.13
                                * (self.phase * 1.7 + t * 6. + k as f32 * 2.).sin();
                        at(t, center + sign * (0.012 + value * 0.20))
                    };
                    let top = std::array::from_fn::<_, HISTORY, _>(|i| ribbon(i, -1.));
                    let bottom = (0..HISTORY).rev().map(|i| ribbon(i, 1.));
                    path(
                        PathBuilder::fill(),
                        top.into_iter().chain(bottom),
                        true,
                        gradient(90., c.opacity(a * 0.06), c.opacity(a * 0.66)),
                        window,
                    );
                    path(
                        PathBuilder::stroke(px(1.55)),
                        top,
                        false,
                        gradient(90., c.opacity(a * 0.26), c.opacity(a)),
                        window,
                    );
                    dot(
                        top[HISTORY - 1],
                        1.9 + 1.3 * s.attack[k],
                        c.opacity(a),
                        window,
                    );
                }
            }
            VisualizerMode::NeonBar => {
                let pitch = w / BINS as f32;
                let bar = pitch * 0.68;
                for i in 0..BINS {
                    let k = i * 3 / BINS;
                    let x = at((i as f32 + 0.5) / BINS as f32, 0.).x - bar * 0.5;
                    let baseline = at(0., 0.98).y;
                    let level = s.levels[i];
                    let height = (h * level * 0.90).max(px(1.4));
                    let y = baseline - h * s.peaks[i] * 0.90 - px(2.5);
                    let c = colors[k];
                    window.paint_quad(
                        fill(
                            Bounds::new(point(x, baseline - height), size(bar, height)),
                            gradient(180., c.opacity(0.95 * a), c.opacity(0.25 * a)),
                        )
                        .corner_radii(bar * 0.5),
                    );
                    if s.peaks[i] > 0.06 {
                        window.paint_quad(
                            fill(Bounds::new(point(x, y), size(bar, px(1.7))), c.opacity(a))
                                .corner_radii(px(1.)),
                        );
                    }
                }
            }
            VisualizerMode::Radial => {
                for k in 0..3 {
                    let center = at((k as f32 + 0.5) / 3., 0.50);
                    let radius = h.min(w / 3.) * 0.5;
                    let r = radius * (0.25 + s.energy[k] * 0.19);
                    let c = colors[k];
                    let range = &RANGES[k];
                    let mut rays = PathBuilder::stroke(px(1.85));
                    let mut rim = PathBuilder::stroke(px(1.1));
                    for i in 0..48 {
                        let index = range.start + (i % 24) * range.len() / 24;
                        let (sin, cos) = (std::f32::consts::TAU * i as f32 / 48.
                            - std::f32::consts::FRAC_PI_2)
                            .sin_cos();
                        let along = |d: Pixels| center + point(d * cos, d * sin);
                        let tip = along(r + radius * s.levels[index] * 0.54);
                        rays.move_to(along(r));
                        rays.line_to(tip);
                        if i == 0 {
                            rim.move_to(tip);
                        } else {
                            rim.line_to(tip);
                        }
                    }
                    rim.close();
                    if let Ok(p) = rays.build() {
                        window.paint_path(p, c.opacity(a * 0.91));
                    }
                    if let Ok(p) = rim.build() {
                        window.paint_path(p, c.opacity(a * 0.35));
                    }
                    dot(
                        center,
                        1.4 + 2.3 * (s.attack[k] + s.energy[k]),
                        c.opacity(a),
                        window,
                    );
                }
            }
            VisualizerMode::Prism => {
                for i in 0..16 {
                    let x = i as f32 / 16.;
                    let k = i * 3 / 16;
                    let (level, peak) = s.peak(i, 16);
                    let tip = at(x + 0.03125, 0.51 - 0.47 * level);
                    let foot = at(x + 0.03125, 0.51 + 0.44 * peak);
                    let mid = at(x, 0.51);
                    let next = at(x + 0.0625, 0.51);
                    let c = colors[k];
                    path(
                        PathBuilder::fill(),
                        [mid, tip, next, foot],
                        true,
                        gradient(
                            132.,
                            c.opacity(0.92 * a),
                            colors[(k + 1) % 3].opacity(0.13 * a),
                        ),
                        window,
                    );
                    path(
                        PathBuilder::stroke(px(1.4)),
                        [mid, tip, foot, next],
                        false,
                        c.opacity(a * (0.49 + 0.45 * level)),
                        window,
                    );
                }
            }
            VisualizerMode::Off => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(meter: &mut Meter, input: &[f32], hz: usize, steps: usize) -> Signal {
        for _ in 0..steps {
            meter.sample(Some(input), &WaveformFrameSample::default(), 1. / hz as f32);
        }
        meter.signal
    }

    #[test]
    fn quiet_treble_and_low_fundamentals_reach_only_their_own_band() {
        for (bin, k) in [(4, 0), (30, 1), (55, 2)] {
            let mut meter = Meter::new(Instant::now());
            let mut input = [0.; 64];
            input[bin] = 0.016;
            let s = feed(&mut meter, &input, 60, 24);
            assert!(s.energy[k] > 0.15);
            assert!(s.levels[bin] > 0.30);
            assert_eq!(s.energy[(k + 1) % 3], 0.);
            assert_eq!(s.energy[(k + 2) % 3], 0.);
        }
    }

    #[test]
    fn loud_songs_retain_headroom_for_attacks_and_quiet_passages() {
        let mut meter = Meter::new(Instant::now());
        let sustained = feed(&mut meter, &[0.55; 64], 60, 180);
        let hit = feed(&mut meter, &[0.93; 64], 60, 5);
        let shade = feed(&mut meter, &[0.44; 64], 60, 13);
        assert!(sustained.energy[0] < 0.8);
        assert!(hit.energy[0] > sustained.energy[0] + 0.15);
        assert!(hit.attack[0] > 0.3);
        assert!(shade.energy[0] < sustained.energy[0] - 0.08);
        assert!(shade.peaks[0] > shade.levels[0]);
        assert!(shade.history.iter().any(|v| v[0] > 0.80));
    }

    #[test]
    fn silence_and_invalid_frames_cannot_sustain_a_light_or_relight_a_beat() {
        let mut m = Meter::new(Instant::now());
        feed(&mut m, &[0.8; 64], 60, 90);
        let map = WaveformFrameSample {
            beat_pulse: 1.,
            drop_impact: 1.,
            ..Default::default()
        };
        for _ in 0..240 {
            m.sample(Some(&[f32::NAN, -2., f32::INFINITY]), &map, 1. / 60.);
        }
        assert_eq!(m.signal.presence(), 0.);
        assert_eq!(m.signal.pulse, 0.);
        assert_eq!(m.signal.peaks, [0.; BINS]);
        assert!(m.signal.levels.into_iter().all(|s| s == 0.));
    }

    #[test]
    fn response_tracks_time_not_refresh_rate_and_falls_back_to_measured_bands() {
        let mut values = vec![];
        for hz in [30, 60, 120, 240] {
            let mut m = Meter::new(Instant::now());
            feed(&mut m, &[0.02; 64], hz, hz);
            let s = feed(&mut m, &[0.06; 64], hz, hz / 10);
            values.push(s.energy[1]);
            let mut other = Meter::new(Instant::now());
            other.sample(
                None,
                &WaveformFrameSample {
                    has_waveform: true,
                    high: 0.4,
                    ..Default::default()
                },
                0.1,
            );
            assert_eq!(other.signal.energy[0], 0.);
            assert!(other.signal.energy[2] > 0.20);
        }
        assert!(values.windows(2).all(|v| (v[0] - v[1]).abs() < 0.015));
    }

    #[test]
    fn peak_aggregation_covers_every_frequency_even_at_minimum_width() {
        for count in [14, 20, 27, 32, 64] {
            for bin in 0..BINS {
                let mut s = Signal::ZERO;
                s.levels[bin] = 0.55;
                s.peaks[bin] = 0.71;
                let buckets: Vec<_> = (0..count).map(|i| s.peak(i, count)).collect();
                assert_eq!(buckets.iter().filter(|&&(v, _)| v > 0.).count(), 1);
                assert!(buckets.iter().all(|&(v, p)| p >= v));
            }
        }
    }

    #[test]
    fn light_stays_outside_the_sleeve_including_at_narrow_widths() {
        for w in [220., 360., 480., 660., 880.] {
            for edge in [150., 185., 225., 275.] {
                for sign in [-1., 1.] {
                    let Some(side) = Flank::new(w, edge, 14., sign) else {
                        continue;
                    };
                    for x in [-1., 0., 0.5, 1., 1.5] {
                        let p = side.xy(x, 0.5);
                        assert!(p.x >= px(4.) && p.x <= px(w - 4.));
                        assert!((p.x - px(w * 0.5)).abs() >= px(edge * 0.5 + 6.9));
                    }
                }
            }
        }
    }
}
