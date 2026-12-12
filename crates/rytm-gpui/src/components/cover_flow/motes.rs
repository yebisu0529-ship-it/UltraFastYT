//! Beat-reactive light motes beside the hero cover.
//!
//! `MoteField` is the only mutable state. Placement and look are pure functions of
//! (field, layout, mote index), so the effect can be checked without a window.

use std::{f32::consts::TAU, sync::OnceLock};

use gpui::{Bounds, Corners, Hsla, Pixels, Point, Rgba, Window, fill, point, px, size};
use rytm_core::WaveformFxMode;

use super::unit_f32;
use crate::state::WaveformFrameSample;

const CLUSTERS_PER_WING: usize = 4;
const CLUSTER_COUNT: usize = 2 * CLUSTERS_PER_WING;
const MOTES_PER_CLUSTER: usize = 5;
pub(super) const MOTE_COUNT: usize = CLUSTER_COUNT * MOTES_PER_CLUSTER;

/// Drift and twinkle use whole harmonics of this period, so wrapping the clock never jumps.
const DRIFT_PERIOD_S: f32 = 64.0;
const LEVEL_RISE_S: f32 = 0.06;
const LEVEL_FALL_S: f32 = 0.50;
const SPREAD_RISE_S: f32 = 0.07;
const SPREAD_FALL_S: f32 = 0.60;
const PULSE_TAU_S: f32 = 0.20;
const SEEK_BACK_MS: u64 = 250;
const SEEK_FORWARD_MS: u64 = 700;

const LEVEL_FLOOR: f32 = 0.004;
const PULSE_FLOOR: f32 = 0.01;
const FLASH_FLOOR: f32 = 0.012;
const MIN_BRIGHTNESS: f32 = 0.02;
const MIN_ALPHA: f32 = 0.006;
const AMBIENT_PEAK: f32 = 0.30;
const STRONG_BEAT: f32 = 0.8;

const MAX_CORE_RADIUS: f32 = 2.2;
const CORE_GROWTH: f32 = 0.45;
const HALO_RATIO: f32 = 2.0;
const BLOOM_RATIO: f32 = 3.0;
const MAX_HALO_RADIUS: f32 = MAX_CORE_RADIUS * (0.8 + CORE_GROWTH) * BLOOM_RATIO;

/// Layout sizes marked "px" are for a hero edge of `REFERENCE_EDGE` and scale with it.
const REFERENCE_EDGE: f32 = 283.0;
const REACH_RATIO: f32 = 0.30;
const MIN_REACH: f32 = 10.0;
const MIN_BAND: f32 = 40.0;
const BASE_REACH: f32 = 0.70;
const CLUSTER_RX_PX: f32 = 11.0;
const CLUSTER_RY_PX: f32 = 10.0;
const DRIFT_X: f32 = 0.016;
const DRIFT_Y: f32 = 0.020;
const KICK: f32 = 0.010;
const EDGE_PAD: f32 = 2.0;
/// Keeps clear of the queue pill pinned to the container's bottom right.
const BOTTOM_CLEAR: f32 = 24.0;
const HERO_CLEAR: f32 = 1.0;
const CORNER_BAND: f32 = 0.10;
const LANE_KNOTS: [f32; 4] = [0.0, 0.25, 0.75, 1.0];

#[derive(Clone, Copy, Debug, PartialEq)]
struct FxProfile {
    sensitivity: f32,
    alpha: f32,
    spread: f32,
    rim: f32,
}

impl FxProfile {
    const OFF: Self = Self {
        sensitivity: 0.0,
        alpha: 0.0,
        spread: 0.0,
        rim: 0.0,
    };
    const SUBTLE: Self = Self {
        sensitivity: 0.55,
        alpha: 0.70,
        spread: 0.50,
        rim: 0.45,
    };
    const DYNAMIC: Self = Self {
        sensitivity: 1.0,
        alpha: 1.0,
        spread: 1.0,
        rim: 1.0,
    };

    fn of(mode: WaveformFxMode) -> Self {
        match mode {
            WaveformFxMode::Off => Self::OFF,
            WaveformFxMode::Subtle => Self::SUBTLE,
            WaveformFxMode::Dynamic => Self::DYNAMIC,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wing {
    Left,
    Right,
}

impl Wing {
    fn sign(self) -> f32 {
        match self {
            Self::Left => -1.0,
            Self::Right => 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Wobble {
    amplitude: f32,
    harmonic: f32,
    phase: f32,
}

impl Wobble {
    fn at(self, clock: f32) -> f32 {
        self.amplitude * (TAU * self.harmonic * clock / DRIFT_PERIOD_S + self.phase).sin()
    }
}

/// Everything about one mote that never changes: where it lives and how it looks.
#[derive(Clone, Copy, Debug, PartialEq)]
struct MoteSpec {
    wing: Wing,
    along: f32,
    lane: f32,
    offset: (f32, f32),
    radius: f32,
    alpha: f32,
    threshold: f32,
    bloom: bool,
    tint: f32,
    decay_s: f32,
    drift_x: Wobble,
    drift_y: Wobble,
    twinkle: Wobble,
}

fn mix(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

fn hash(a: u32, b: u32) -> u32 {
    mix(a.wrapping_mul(0x9e37_79b1) ^ mix(b ^ 0x85eb_ca6b))
}

fn to_unit(h: u32) -> f32 {
    (h >> 8) as f32 * (1.0 / 16_777_216.0)
}

fn rnd(a: u32, b: u32) -> f32 {
    to_unit(hash(a, b))
}

fn hash_serial(serial: u64, salt: u32) -> u32 {
    hash((serial ^ (serial >> 32)) as u32, salt)
}

fn smoothstep(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn approach(current: f32, target: f32, dt: f32, rise_s: f32, fall_s: f32) -> f32 {
    let tau = if target > current { rise_s } else { fall_s };
    current + (target - current) * (1.0 - (-dt / tau).exp())
}

fn settle(value: f32, floor: f32) -> f32 {
    if value < floor { 0.0 } else { value }
}

fn build_spec(index: usize) -> MoteSpec {
    let i = index as u32;
    let cluster = index / MOTES_PER_CLUSTER;
    let (wing, stratum) = if cluster < CLUSTERS_PER_WING {
        (Wing::Left, cluster)
    } else {
        (Wing::Right, cluster - CLUSTERS_PER_WING)
    };
    let c = cluster as u32 + 0x40;
    let angle = TAU * rnd(i, 3);
    let distance = rnd(i, 4).sqrt();
    let wobble = |salt: u32| Wobble {
        amplitude: 0.55 + 0.45 * rnd(i, salt),
        harmonic: 3.0 + (rnd(i, salt + 1) * 8.0).floor(),
        phase: TAU * rnd(i, salt + 2),
    };
    MoteSpec {
        wing,
        along: 0.10 + 0.80 * rnd(c, 2),
        lane: (stratum as f32 + 0.5 + (rnd(c, 1) - 0.5) * 0.70) / CLUSTERS_PER_WING as f32,
        offset: (distance * angle.cos(), distance * angle.sin()),
        radius: 0.8 + (MAX_CORE_RADIUS - 0.8) * rnd(i, 5).powi(2),
        alpha: 0.45 + 0.55 * rnd(i, 6),
        threshold: 0.12 + 0.80 * rnd(i, 7).powf(1.2),
        bloom: rnd(i, 8) < 0.34,
        tint: if rnd(i, 9) < 0.62 {
            0.25 * rnd(i, 10)
        } else {
            0.55 + 0.45 * rnd(i, 10)
        },
        decay_s: 0.30 + 0.60 * rnd(i, 11),
        drift_x: wobble(12),
        drift_y: wobble(15),
        twinkle: Wobble {
            amplitude: 0.22,
            harmonic: 5.0 + (rnd(i, 18) * 10.0).floor(),
            phase: TAU * rnd(i, 19),
        },
    }
}

fn mote_spec(index: usize) -> &'static MoteSpec {
    static SPECS: OnceLock<[MoteSpec; MOTE_COUNT]> = OnceLock::new();
    &SPECS.get_or_init(|| std::array::from_fn(build_spec))[index]
}

fn beat_strength(bass: f32, energy: f32, drop: f32) -> f32 {
    (0.32 + 0.42 * bass + 0.18 * energy + 0.10 * drop).clamp(0.0, 1.0)
}

fn pick_cluster(serial: u64, last: Option<usize>) -> usize {
    let roll = hash_serial(serial, 0xc1) as usize;
    let cluster = roll % CLUSTER_COUNT;
    match last {
        Some(prev) if prev == cluster => {
            (cluster + 1 + (roll / CLUSTER_COUNT) % (CLUSTER_COUNT - 1)) % CLUSTER_COUNT
        }
        _ => cluster,
    }
}

/// The hero slide fades the motes out well before the hero leaves its rest slot.
pub(super) fn presence(pos_frac: f32) -> f32 {
    (1.0 - 4.0 * pos_frac).clamp(0.0, 1.0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct MoteField {
    flash: [f32; MOTE_COUNT],
    level: f32,
    spread: f32,
    pulse: f32,
    clock: f32,
    profile: FxProfile,
    last_serial: u64,
    last_position_ms: Option<u64>,
    last_cluster: Option<usize>,
}

impl MoteField {
    pub(super) fn new() -> Self {
        Self {
            flash: [0.0; MOTE_COUNT],
            level: 0.0,
            spread: 0.0,
            pulse: 0.0,
            clock: 0.0,
            profile: FxProfile::OFF,
            last_serial: 0,
            last_position_ms: None,
            last_cluster: None,
        }
    }

    pub(super) fn is_idle(&self) -> bool {
        self.level == 0.0 && self.pulse == 0.0 && self.flash.iter().all(|f| *f == 0.0)
    }

    /// 0..=1 drive for the thin colour light around the cover.
    pub(super) fn rim_boost(&self) -> f32 {
        (0.55 * self.level + 0.65 * self.pulse).clamp(0.0, 1.0) * self.profile.rim
    }

    fn silence(&mut self) {
        self.flash = [0.0; MOTE_COUNT];
        self.level = 0.0;
        self.spread = 0.0;
        self.pulse = 0.0;
        self.profile = FxProfile::OFF;
    }

    fn adopt(&mut self, frame: &WaveformFrameSample) {
        self.last_serial = frame.beat_serial;
        self.last_position_ms = Some(frame.position_ms);
    }

    fn is_seek(&self, position_ms: u64) -> bool {
        self.last_position_ms.is_some_and(|prev| {
            position_ms.saturating_add(SEEK_BACK_MS) < prev
                || position_ms > prev.saturating_add(SEEK_FORWARD_MS)
        })
    }

    pub(super) fn step(
        &mut self,
        frame: &WaveformFrameSample,
        playing: bool,
        reduce_motion: bool,
        track_switched: bool,
        dt: f32,
    ) {
        let mode = if reduce_motion {
            WaveformFxMode::Off
        } else {
            frame.fx_mode
        };
        let profile = FxProfile::of(mode);
        if !playing || profile == FxProfile::OFF {
            self.silence();
            self.adopt(frame);
            return;
        }
        if track_switched || self.is_seek(frame.position_ms) {
            self.silence();
            self.adopt(frame);
        }
        self.profile = profile;

        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.1)
        } else {
            0.0
        };
        let bass = unit_f32(frame.bass);
        let energy = unit_f32(frame.energy);
        let audio = super::super::cover_sparks::audio_presence(frame);
        let drop = unit_f32(frame.drop_impact) * audio;

        let loud = ((0.6 * bass + 0.4 * energy) * audio + 0.25 * drop).clamp(0.0, 1.0);
        let swell = (bass * audio + 0.4 * drop).clamp(0.0, 1.0);
        self.level = settle(
            approach(self.level, loud, dt, LEVEL_RISE_S, LEVEL_FALL_S),
            LEVEL_FLOOR,
        );
        self.spread = settle(
            approach(self.spread, swell, dt, SPREAD_RISE_S, SPREAD_FALL_S),
            LEVEL_FLOOR,
        );
        self.pulse = settle(self.pulse * (-dt / PULSE_TAU_S).exp(), PULSE_FLOOR);
        self.clock = (self.clock + dt) % DRIFT_PERIOD_S;

        for (index, flash) in self.flash.iter_mut().enumerate() {
            if *flash > 0.0 {
                let fade = (-dt / mote_spec(index).decay_s).exp();
                *flash = settle(*flash * fade, FLASH_FLOOR);
            }
        }

        let fresh = frame.beat_serial > self.last_serial;
        self.last_serial = frame.beat_serial;
        if fresh && audio > 0.0 {
            self.fire(frame.beat_serial, beat_strength(bass, energy, drop) * audio);
        }
        self.last_position_ms = Some(frame.position_ms);
    }

    fn fire(&mut self, serial: u64, strength: f32) {
        let cluster = pick_cluster(serial, self.last_cluster);
        self.last_cluster = Some(cluster);
        self.light(cluster, serial, strength);
        if strength > STRONG_BEAT {
            let other_wing = if cluster < CLUSTERS_PER_WING {
                CLUSTERS_PER_WING
            } else {
                0
            };
            let echo = other_wing + hash_serial(serial, 0xec) as usize % CLUSTERS_PER_WING;
            self.light(echo, serial.rotate_left(29) ^ 0x9e37_79b9, strength * 0.6);
        }
        self.pulse = self.pulse.max(strength);
    }

    fn light(&mut self, cluster: usize, serial: u64, strength: f32) {
        let first = cluster * MOTES_PER_CLUSTER;
        let take = 0.55 + 0.40 * strength;
        let mut shyest = (f32::MAX, first);
        let mut lit = false;
        for index in first..first + MOTES_PER_CLUSTER {
            let roll = to_unit(hash_serial(serial, index as u32 + 0x100));
            if roll < shyest.0 {
                shyest = (roll, index);
            }
            if roll < take {
                self.flash_up(index, serial, strength);
                lit = true;
            }
        }
        if !lit {
            self.flash_up(shyest.1, serial, strength);
        }
    }

    fn flash_up(&mut self, index: usize, serial: u64, strength: f32) {
        let amp = strength * (0.60 + 0.40 * to_unit(hash_serial(serial, index as u32 + 0x200)));
        self.flash[index] = self.flash[index].max(amp);
    }

    fn brightness(&self, index: usize, spec: &MoteSpec) -> f32 {
        let loud = self.level * self.profile.sensitivity;
        let ambient = smoothstep(spec.threshold, spec.threshold + 0.22, loud)
            * AMBIENT_PEAK
            * (1.0 + spec.twinkle.at(self.clock))
            * (1.0 + 0.6 * self.pulse);
        (ambient + smoothstep(0.0, 1.0, self.flash[index])).clamp(0.0, 1.0)
    }
}

/// Free margins around the hero, in container pixels. Rebuilt whenever the column changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct MoteLayout {
    center_x: f32,
    hero_center_y: f32,
    inner: f32,
    reach: f32,
    anchors: [f32; 4],
    size_scale: f32,
    cluster_rx: f32,
    cluster_ry: f32,
    drift_x: f32,
    drift_y: f32,
    kick: f32,
}

impl MoteLayout {
    /// `None` when the column is too tight to keep motes clear of the cover and the edges.
    pub(super) fn new(
        container_w: f32,
        container_h: f32,
        hero_edge: f32,
        hero_top: f32,
    ) -> Option<Self> {
        let finite = [container_w, container_h, hero_edge, hero_top]
            .iter()
            .all(|v| v.is_finite());
        if !finite || hero_edge <= 0.0 {
            return None;
        }
        let k = (hero_edge / REFERENCE_EDGE).clamp(0.55, 1.15);
        let halo = MAX_HALO_RADIUS * k;
        let (rx, ry) = (CLUSTER_RX_PX * k, CLUSTER_RY_PX * k);
        let (drift_x, drift_y, kick) = (DRIFT_X * hero_edge, DRIFT_Y * hero_edge, KICK * hero_edge);
        let center_x = container_w * 0.5;
        let inner = hero_edge * 0.5 + HERO_CLEAR + halo + rx + drift_x;
        let outer = center_x - EDGE_PAD - halo - rx - drift_x - kick;
        let reach = (REACH_RATIO * hero_edge).min(outer - inner);
        let y_lo = EDGE_PAD + halo + ry + drift_y + kick;
        let y_hi = container_h - BOTTOM_CLEAR - halo - ry - drift_y - kick;
        if reach < MIN_REACH || y_hi - y_lo < MIN_BAND {
            return None;
        }
        let corner_top = hero_top + CORNER_BAND * hero_edge;
        let corner_bottom = hero_top + (1.0 - CORNER_BAND) * hero_edge;
        let anchors = if y_lo < corner_top && corner_top < corner_bottom && corner_bottom < y_hi {
            [y_lo, corner_top, corner_bottom, y_hi]
        } else {
            let third = (y_hi - y_lo) / 3.0;
            [y_lo, y_lo + third, y_lo + 2.0 * third, y_hi]
        };
        Some(Self {
            center_x,
            hero_center_y: hero_top + hero_edge * 0.5,
            inner,
            reach,
            anchors,
            size_scale: k,
            cluster_rx: rx,
            cluster_ry: ry,
            drift_x,
            drift_y,
            kick,
        })
    }

    fn lane_y(&self, lane: f32) -> f32 {
        let lane = lane.clamp(0.0, 1.0);
        let seg = LANE_KNOTS[1..3]
            .iter()
            .filter(|knot| lane >= **knot)
            .count();
        let t = (lane - LANE_KNOTS[seg]) / (LANE_KNOTS[seg + 1] - LANE_KNOTS[seg]);
        self.anchors[seg] + (self.anchors[seg + 1] - self.anchors[seg]) * t
    }

    fn position(&self, spec: &MoteSpec, field: &MoteField, flash: f32) -> (f32, f32) {
        let spread = field.spread * field.profile.spread;
        let reach = self.reach * (BASE_REACH + (1.0 - BASE_REACH) * spread);
        let rest_x = self.center_x
            + spec.wing.sign() * (self.inner + spec.along * reach)
            + spec.offset.0 * self.cluster_rx;
        let rest_y = self.lane_y(spec.lane) + spec.offset.1 * self.cluster_ry;
        let (dx, dy) = (rest_x - self.center_x, rest_y - self.hero_center_y);
        let len = dx.hypot(dy).max(1.0);
        let push = self.kick * smoothstep(0.0, 1.0, flash);
        (
            rest_x + spec.drift_x.at(field.clock) * self.drift_x + dx / len * push,
            rest_y + spec.drift_y.at(field.clock) * self.drift_y + dy / len * push,
        )
    }

    #[cfg(test)]
    fn halo_reach(&self) -> f32 {
        MAX_HALO_RADIUS * self.size_scale
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct MoteVisual {
    pub x: f32,
    pub y: f32,
    pub core_radius: f32,
    pub core_alpha: f32,
    pub halo_radius: f32,
    pub halo_alpha: f32,
    pub bloom_radius: f32,
    pub bloom_alpha: f32,
    pub tint: f32,
}

pub(super) fn mote_visual(
    index: usize,
    field: &MoteField,
    layout: &MoteLayout,
) -> Option<MoteVisual> {
    let spec = mote_spec(index);
    let brightness = field.brightness(index, spec);
    if brightness < MIN_BRIGHTNESS {
        return None;
    }
    let gain = field.profile.alpha;
    let (x, y) = layout.position(spec, field, field.flash[index]);
    let core_radius = spec.radius * layout.size_scale * (0.8 + CORE_GROWTH * brightness);
    let bloom = if spec.bloom { 1.0 } else { 0.0 };
    Some(MoteVisual {
        x,
        y,
        core_radius,
        core_alpha: spec.alpha * brightness.powf(0.75) * gain,
        halo_radius: core_radius * HALO_RATIO,
        halo_alpha: 0.22 * brightness.powf(1.2) * gain,
        bloom_radius: core_radius * BLOOM_RATIO * bloom,
        bloom_alpha: 0.10 * brightness.powf(1.5) * gain * bloom,
        tint: spec.tint,
    })
}

/// Art colour and theme accent the motes blend between.
#[derive(Clone, Copy, Debug)]
pub(super) struct MoteLook {
    art: Rgba,
    theme: Rgba,
    dark: bool,
}

impl MoteLook {
    pub(super) fn new(art: Hsla, theme: Rgba, dark: bool) -> Self {
        Self {
            art: art.into(),
            theme,
            dark,
        }
    }

    fn base(&self, tint: f32) -> Hsla {
        let t = tint.clamp(0.0, 1.0);
        let lerp = |a: f32, b: f32| a + (b - a) * t;
        Rgba {
            r: lerp(self.art.r, self.theme.r),
            g: lerp(self.art.g, self.theme.g),
            b: lerp(self.art.b, self.theme.b),
            a: 1.0,
        }
        .into()
    }

    fn core(&self, base: Hsla) -> Hsla {
        if self.dark {
            Hsla {
                s: base.s * 0.65,
                l: base.l + (1.0 - base.l) * 0.60,
                ..base
            }
        } else {
            Hsla {
                s: (base.s * 1.1).min(1.0),
                l: base.l.min(0.55),
                ..base
            }
        }
    }

    fn alpha_gain(&self) -> f32 {
        if self.dark { 1.0 } else { 0.8 }
    }
}

/// Circle bounds on the device pixel grid so a drifting mote never changes size between frames.
fn device_circle(cx: f32, cy: f32, radius: f32, scale: f32) -> (Bounds<Pixels>, f32) {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let diameter = (2.0 * radius * scale).round().max(2.0);
    let left = (cx * scale - diameter * 0.5).round();
    let top = (cy * scale - diameter * 0.5).round();
    let side = diameter / scale;
    (
        Bounds::new(
            point(px(left / scale), px(top / scale)),
            size(px(side), px(side)),
        ),
        side * 0.5,
    )
}

pub(super) fn paint(
    window: &mut Window,
    origin: Point<Pixels>,
    field: &MoteField,
    layout: &MoteLayout,
    look: &MoteLook,
    presence: f32,
) {
    let fade = unit_f32(presence) * look.alpha_gain();
    if fade <= 0.0 || field.is_idle() {
        return;
    }
    let scale = window.scale_factor();
    let (ox, oy) = (f32::from(origin.x), f32::from(origin.y));
    for index in 0..MOTE_COUNT {
        let Some(m) = mote_visual(index, field, layout) else {
            continue;
        };
        let base = look.base(m.tint);
        let mut disc = |radius: f32, color: Hsla| {
            let (bounds, corner) = device_circle(ox + m.x, oy + m.y, radius, scale);
            window.paint_quad(fill(bounds, color).corner_radii(Corners::all(px(corner))));
        };
        if m.bloom_alpha * fade > MIN_ALPHA {
            disc(m.bloom_radius, base.opacity(m.bloom_alpha * fade));
        }
        if m.halo_alpha * fade > MIN_ALPHA {
            disc(m.halo_radius, base.opacity(m.halo_alpha * fade));
        }
        if m.core_alpha * fade > MIN_ALPHA {
            disc(m.core_radius, look.core(base).opacity(m.core_alpha * fade));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT_60: f32 = 1.0 / 60.0;

    fn frame(serial: u64, bass: f32, energy: f32) -> WaveformFrameSample {
        WaveformFrameSample {
            beat_serial: serial,
            bass,
            energy,
            position_ms: 10_000,
            fx_mode: WaveformFxMode::Dynamic,
            ..Default::default()
        }
    }

    fn layout() -> MoteLayout {
        let s = 283.0;
        MoteLayout::new(534.0, 14.0 + s + (0.2_f32 * s).round() + 8.0, s, 14.0).unwrap()
    }

    fn run(field: &mut MoteField, frame: &WaveformFrameSample, seconds: f32) {
        for _ in 0..(seconds / DT_60).round() as usize {
            field.step(frame, true, false, false, DT_60);
        }
    }

    fn mounted(serial: u64) -> MoteField {
        let mut field = MoteField::new();
        field.step(&frame(serial, 0.0, 0.0), true, false, true, DT_60);
        field
    }

    fn visuals(field: &MoteField, layout: &MoteLayout) -> Vec<(usize, MoteVisual)> {
        (0..MOTE_COUNT)
            .filter_map(|i| mote_visual(i, field, layout).map(|m| (i, m)))
            .collect()
    }

    fn lit(field: &MoteField, layout: &MoteLayout) -> Vec<usize> {
        visuals(field, layout).into_iter().map(|(i, _)| i).collect()
    }

    fn peak_alpha(field: &MoteField, layout: &MoteLayout) -> f32 {
        visuals(field, layout)
            .into_iter()
            .map(|(_, m)| m.core_alpha)
            .fold(0.0, f32::max)
    }

    #[test]
    fn nothing_is_drawn_unless_music_plays_with_motion_allowed() {
        let layout = layout();
        let loud = frame(1, 0.9, 0.8);
        for (playing, reduce_motion, mode) in [
            (false, false, WaveformFxMode::Dynamic),
            (true, true, WaveformFxMode::Dynamic),
            (true, false, WaveformFxMode::Off),
        ] {
            let mut field = mounted(1);
            run(&mut field, &loud, 1.0);
            assert!(!lit(&field, &layout).is_empty(), "setup must light motes");

            let next = WaveformFrameSample {
                fx_mode: mode,
                ..loud
            };
            field.step(&next, playing, reduce_motion, false, DT_60);
            assert!(field.is_idle(), "{playing} {reduce_motion} {mode:?}");
            assert!(lit(&field, &layout).is_empty());
            assert_eq!(field.rim_boost(), 0.0);
        }
    }

    #[test]
    fn silence_while_playing_lets_every_mote_go_dark() {
        let layout = layout();
        let mut field = mounted(1);
        run(&mut field, &frame(2, 0.9, 0.8), 1.0);
        assert!(!lit(&field, &layout).is_empty());
        run(&mut field, &frame(2, 0.0, 0.0), 6.0);
        assert!(field.is_idle());
        assert!(lit(&field, &layout).is_empty());
    }

    #[test]
    fn track_switch_and_seek_drop_the_previous_sound_at_once() {
        let layout = layout();
        for case in ["switch", "seek forward", "seek back"] {
            let mut field = mounted(4);
            run(&mut field, &frame(4, 0.9, 0.8), 0.5);
            field.step(&frame(5, 0.9, 0.8), true, false, false, DT_60);
            assert!(peak_alpha(&field, &layout) > 0.4, "{case}");

            let mut after = frame(5, 0.0, 0.0);
            after.position_ms = match case {
                "seek forward" => 90_000,
                "seek back" => 2_000,
                _ => after.position_ms,
            };
            field.step(&after, true, false, case == "switch", DT_60);
            assert!(lit(&field, &layout).is_empty(), "{case} left motes behind");
            assert_eq!(field.rim_boost(), 0.0, "{case}");
        }
    }

    #[test]
    fn small_position_jitter_is_not_a_seek() {
        let layout = layout();
        let mut field = mounted(1);
        field.step(&frame(2, 0.8, 0.8), true, false, false, DT_60);
        let before = peak_alpha(&field, &layout);
        assert!(before > 0.3);
        let mut nudged = frame(2, 0.8, 0.8);
        nudged.position_ms -= 120;
        field.step(&nudged, true, false, false, DT_60);
        assert!(peak_alpha(&field, &layout) > 0.9 * before);
    }

    #[test]
    fn mount_resume_and_unmapped_serials_never_fire_a_phantom_beat() {
        let layout = layout();
        let mut field = MoteField::new();
        field.step(&frame(40, 0.0, 0.0), true, false, true, DT_60);
        run(&mut field, &frame(40, 0.0, 0.0), 0.5);
        assert!(lit(&field, &layout).is_empty(), "mount with serial 40");

        field.step(&frame(55, 0.0, 0.0), false, false, false, DT_60);
        field.step(&frame(55, 0.0, 0.0), true, false, false, DT_60);
        assert!(lit(&field, &layout).is_empty(), "resume after pause");

        field.step(&frame(3, 0.0, 0.0), true, false, false, DT_60);
        assert!(lit(&field, &layout).is_empty(), "serial went backwards");
    }

    #[test]
    fn a_beat_lights_one_small_bundle_once() {
        let layout = layout();
        let mut field = mounted(7);
        field.step(&frame(8, 0.14, 0.22), true, false, false, DT_60);
        let bundle = lit(&field, &layout);
        assert!(
            (1..=MOTES_PER_CLUSTER).contains(&bundle.len()),
            "{bundle:?}"
        );
        let cluster = bundle[0] / MOTES_PER_CLUSTER;
        assert!(bundle.iter().all(|i| i / MOTES_PER_CLUSTER == cluster));

        let peak = peak_alpha(&field, &layout);
        field.step(&frame(8, 0.14, 0.22), true, false, false, DT_60);
        assert!(
            peak_alpha(&field, &layout) <= peak,
            "same serial fired twice"
        );
    }

    #[test]
    fn strong_beats_echo_on_the_other_wing_and_weak_ones_do_not() {
        let layout = layout();
        let wings = |bass, energy| {
            let mut field = mounted(1);
            field.step(&frame(2, bass, energy), true, false, false, DT_60);
            let mut wings: Vec<_> = lit(&field, &layout)
                .into_iter()
                .map(|i| mote_spec(i).wing)
                .collect();
            wings.dedup();
            wings.len()
        };
        assert_eq!(wings(0.0, 0.0), 0);
        assert_eq!(wings(0.14, 0.22), 1);
        let strong: usize = (2..30)
            .map(|serial| {
                let mut field = mounted(serial - 1);
                field.step(&frame(serial, 1.0, 1.0), true, false, false, DT_60);
                let lit = lit(&field, &layout);
                let wing = |i: &usize| mote_spec(*i).wing;
                usize::from(lit.iter().any(|i| wing(i) != wing(&lit[0])))
            })
            .sum();
        assert_eq!(strong, 28, "a full-strength beat always echoes across");
    }

    #[test]
    fn equal_beats_never_paint_the_same_picture() {
        let layout = layout();
        let picture = |serial: u64| {
            let mut field = mounted(serial - 1);
            field.step(&frame(serial, 0.6, 0.5), true, false, false, DT_60);
            (0..MOTE_COUNT)
                .map(|i| {
                    mote_visual(i, &field, &layout).map_or(0, |m| (m.core_alpha * 1000.0) as u32)
                })
                .collect::<Vec<_>>()
        };
        let pictures: Vec<_> = (101..=124).map(picture).collect();
        for (a, first) in pictures.iter().enumerate() {
            for second in &pictures[a + 1..] {
                assert_ne!(first, second);
            }
        }

        let mut field = mounted(0);
        let mut previous = None;
        for serial in 1..=40 {
            field.step(&frame(serial, 0.6, 0.5), true, false, false, DT_60);
            let cluster = field.last_cluster;
            assert_ne!(cluster, previous, "serial {serial} repeated a bundle");
            previous = cluster;
            run(&mut field, &frame(serial, 0.6, 0.5), 0.3);
        }
    }

    #[test]
    fn a_flash_fades_softly_and_then_is_gone() {
        let layout = layout();
        let mut field = mounted(1);
        field.step(&frame(2, 0.14, 0.22), true, false, false, DT_60);
        let mut last = peak_alpha(&field, &layout);
        assert!(last > 0.05);
        let mut seconds = 0.0;
        while !field.is_idle() {
            field.step(&frame(2, 0.0, 0.0), true, false, false, DT_60);
            seconds += DT_60;
            let now = peak_alpha(&field, &layout);
            assert!(now <= last + 1e-6, "brightness rose while fading");
            last = now;
            assert!(seconds < 6.0, "flash never vanished");
        }
        assert!(seconds > 0.5, "flash vanished abruptly after {seconds}s");
        assert!(lit(&field, &layout).is_empty());
    }

    #[test]
    fn bass_pushes_motes_outward_and_releases() {
        let layout = layout();
        let mean_gap = |field: &MoteField| {
            let mut still = *field;
            still.clock = 0.0;
            let sum: f32 = (0..MOTE_COUNT)
                .map(|i| (layout.position(mote_spec(i), &still, 0.0).0 - layout.center_x).abs())
                .sum();
            sum / MOTE_COUNT as f32
        };
        let mut field = mounted(1);
        run(&mut field, &frame(1, 0.0, 0.2), 1.0);
        let calm = mean_gap(&field);
        run(&mut field, &frame(1, 1.0, 0.8), 0.6);
        let thump = mean_gap(&field);
        assert!(thump > calm + 0.08 * layout.reach, "{calm} -> {thump}");
        run(&mut field, &frame(1, 0.0, 0.2), 3.0);
        assert!((mean_gap(&field) - calm).abs() < 0.02 * layout.reach);
    }

    #[test]
    fn subtle_is_a_gentler_version_of_dynamic() {
        let layout = layout();
        let total = |mode| {
            let mut field = mounted(1);
            let loud = WaveformFrameSample {
                fx_mode: mode,
                ..frame(1, 0.8, 0.7)
            };
            run(&mut field, &loud, 1.0);
            let alpha: f32 = visuals(&field, &layout)
                .into_iter()
                .map(|(_, m)| m.core_alpha + m.halo_alpha + m.bloom_alpha)
                .sum();
            (alpha, lit(&field, &layout).len(), field.rim_boost())
        };
        let (dyn_alpha, dyn_count, dyn_rim) = total(WaveformFxMode::Dynamic);
        let (sub_alpha, sub_count, sub_rim) = total(WaveformFxMode::Subtle);
        assert!(sub_count > 0 && sub_count < dyn_count);
        assert!(sub_alpha < 0.7 * dyn_alpha);
        assert!(sub_rim > 0.0 && sub_rim < dyn_rim);
    }

    #[test]
    fn envelopes_match_between_60_and_120_hz() {
        let at = |hz: f32| {
            let mut field = mounted(1);
            let loud = frame(1, 0.9, 0.6);
            for _ in 0..(0.8 * hz) as usize {
                field.step(&loud, true, false, false, 1.0 / hz);
            }
            (field.level, field.spread)
        };
        let (l60, s60) = at(60.0);
        let (l120, s120) = at(120.0);
        assert!((l60 - l120).abs() < 0.01 && (s60 - s120).abs() < 0.01);
    }

    #[test]
    fn rim_light_follows_the_music_and_stays_unit_range() {
        let mut field = mounted(1);
        assert_eq!(field.rim_boost(), 0.0);
        run(&mut field, &frame(1, 0.4, 0.4), 1.0);
        let calm = field.rim_boost();
        field.step(&frame(2, 1.0, 1.0), true, false, false, DT_60);
        let kick = field.rim_boost();
        assert!(calm > 0.0 && kick > calm && kick <= 1.0);
    }

    #[test]
    fn hostile_frames_stay_finite() {
        let layout = layout();
        let mut field = mounted(1);
        let bad = WaveformFrameSample {
            bass: f32::NAN,
            energy: f32::INFINITY,
            drop_impact: -3.0,
            beat_serial: u64::MAX,
            ..frame(1, 0.0, 0.0)
        };
        for dt in [f32::NAN, f32::INFINITY, -1.0, 5.0, 0.0] {
            field.step(&bad, true, false, false, dt);
            for (_, m) in visuals(&field, &layout) {
                assert!(
                    [m.x, m.y, m.core_radius, m.core_alpha]
                        .iter()
                        .all(|v| v.is_finite())
                );
            }
            assert!(field.rim_boost().is_finite());
        }
    }

    #[test]
    fn motes_stay_off_the_cover_and_inside_the_container_margins() {
        for (w, s) in [
            (534.0, 283.0),
            (534.0, 220.0),
            (400.0, 212.0),
            (340.0, 180.0),
            (700.0, 240.0),
            (900.0, 150.0),
        ] {
            let h = 14.0 + s + (0.2_f32 * s).round() + 8.0;
            let layout = MoteLayout::new(w, h, s, 14.0).expect("layout fits");
            let halo = layout.halo_reach();
            for spread in [0.0, 0.4, 1.0] {
                for flash in [0.0, 1.0] {
                    for step in 0..40 {
                        let mut field = MoteField::new();
                        field.profile = FxProfile::DYNAMIC;
                        field.spread = spread;
                        field.clock = step as f32 * DRIFT_PERIOD_S / 40.0;
                        for i in 0..MOTE_COUNT {
                            let (x, y) = layout.position(mote_spec(i), &field, flash);
                            let ctx = format!("w{w} s{s} i{i} spread{spread} flash{flash}");
                            let gap = (x - w * 0.5).abs() - halo;
                            assert!(gap >= s * 0.5, "touches the cover: {ctx} gap {gap}");
                            assert!(x + halo <= w - EDGE_PAD + 1e-3, "right edge: {ctx}");
                            assert!(x - halo >= EDGE_PAD - 1e-3, "left edge: {ctx}");
                            assert!(y - halo >= EDGE_PAD - 1e-3, "squashed on top: {ctx} y {y}");
                            assert!(y + halo <= h - BOTTOM_CLEAR + 1e-3, "bottom: {ctx} y {y}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn worst_case_placements_still_respect_the_margins() {
        let wobble = |sign: f32| Wobble {
            amplitude: 1.0,
            harmonic: 3.0,
            phase: sign * TAU * 0.25,
        };
        for (w, s) in [(534.0, 283.0), (340.0, 180.0), (700.0, 240.0)] {
            let h = 14.0 + s + (0.2_f32 * s).round() + 8.0;
            let layout = MoteLayout::new(w, h, s, 14.0).expect("layout fits");
            let halo = layout.halo_reach();
            let mut field = MoteField::new();
            field.profile = FxProfile::DYNAMIC;
            for spread in [0.0, 1.0] {
                field.spread = spread;
                for wing in [Wing::Left, Wing::Right] {
                    for (along, lane) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                        for offset in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
                            for (dx, dy) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
                                let spec = MoteSpec {
                                    wing,
                                    along,
                                    lane,
                                    offset,
                                    drift_x: wobble(dx),
                                    drift_y: wobble(dy),
                                    ..*mote_spec(0)
                                };
                                let (x, y) = layout.position(&spec, &field, 1.0);
                                let ctx = format!("w{w} s{s} {wing:?} {along}/{lane} {offset:?}");
                                let gap = (x - w * 0.5).abs() - halo;
                                assert!(gap >= s * 0.5, "touches the cover: {ctx}");
                                assert!(x + halo <= w - EDGE_PAD + 1e-3, "right edge: {ctx}");
                                assert!(x - halo >= EDGE_PAD - 1e-3, "left edge: {ctx}");
                                assert!(y - halo >= EDGE_PAD - 1e-3, "top: {ctx} y {y}");
                                assert!(y + halo <= h - BOTTOM_CLEAR + 1e-3, "bottom: {ctx} y {y}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn cramped_columns_get_no_motes_instead_of_overlap() {
        assert!(MoteLayout::new(200.0, 300.0, 180.0, 14.0).is_none());
        assert!(MoteLayout::new(f32::NAN, 300.0, 180.0, 14.0).is_none());
        assert!(MoteLayout::new(534.0, 300.0, 0.0, 14.0).is_none());
    }

    #[test]
    fn placement_is_irregular_and_not_a_ring() {
        let layout = layout();
        let field = MoteField::new();
        let cluster_lane =
            |cluster: usize| layout.lane_y(mote_spec(cluster * MOTES_PER_CLUSTER).lane);
        for first in [0, CLUSTERS_PER_WING] {
            let mut lanes: Vec<f32> = (first..first + CLUSTERS_PER_WING)
                .map(cluster_lane)
                .collect();
            lanes.sort_by(f32::total_cmp);
            let gaps: Vec<f32> = lanes.windows(2).map(|w| w[1] - w[0]).collect();
            let mean = gaps.iter().sum::<f32>() / gaps.len() as f32;
            let swing = gaps.iter().map(|g| (g - mean).abs()).fold(0.0, f32::max);
            assert!(swing > 0.12 * mean, "evenly spaced clusters: {gaps:?}");
        }

        let around: Vec<(f32, f32)> = (0..MOTE_COUNT)
            .map(|i| {
                let (x, y) = layout.position(mote_spec(i), &field, 0.0);
                let (dx, dy) = (x - layout.center_x, y - layout.hero_center_y);
                (dx.hypot(dy), dy.atan2(dx))
            })
            .collect();
        let mean = around.iter().map(|a| a.0).sum::<f32>() / MOTE_COUNT as f32;
        let var = around.iter().map(|a| (a.0 - mean).powi(2)).sum::<f32>() / MOTE_COUNT as f32;
        assert!(
            var.sqrt() > 0.05 * mean,
            "motes sit on one ring: sd {} of {mean}",
            var.sqrt()
        );

        let mut angles: Vec<f32> = around.iter().map(|a| a.1).collect();
        angles.sort_by(f32::total_cmp);
        let mut gaps: Vec<f32> = angles.windows(2).map(|w| w[1] - w[0]).collect();
        gaps.push(angles[0] + TAU - angles[MOTE_COUNT - 1]);
        let mean_gap = TAU / MOTE_COUNT as f32;
        let gap_var = gaps.iter().map(|g| (g - mean_gap).powi(2)).sum::<f32>() / gaps.len() as f32;
        assert!(
            gap_var.sqrt() > 0.5 * mean_gap,
            "motes are evenly spaced around the cover"
        );

        let mirrored = (0..CLUSTERS_PER_WING)
            .filter(|c| (cluster_lane(*c) - cluster_lane(c + CLUSTERS_PER_WING)).abs() < 3.0)
            .count();
        assert!(mirrored < CLUSTERS_PER_WING, "right wing mirrors the left");
    }

    #[test]
    fn some_motes_sit_in_the_corner_margins_clear_of_the_neighbour_covers() {
        let s = 283.0;
        let layout = layout();
        let field = MoteField::new();
        let free = |y: f32| y < 14.0 + 0.08 * s || y > 14.0 + 0.92 * s;
        let corner = (0..MOTE_COUNT)
            .filter(|i| free(layout.position(mote_spec(*i), &field, 0.0).1))
            .count();
        assert!(corner >= MOTE_COUNT / 5, "{corner} of {MOTE_COUNT}");
        assert!(corner < MOTE_COUNT, "side margins are empty");
    }

    #[test]
    fn motes_vary_in_size_opacity_bloom_colour_and_afterglow() {
        let layout = layout();
        let mut field = mounted(1);
        run(&mut field, &frame(1, 1.0, 1.0), 2.0);
        let all = visuals(&field, &layout);
        assert_eq!(all.len(), MOTE_COUNT, "full volume should light every mote");

        let span = |f: fn(&MoteVisual) -> f32| {
            let v: Vec<f32> = all.iter().map(|(_, m)| f(m)).collect();
            (
                v.iter().cloned().fold(f32::MAX, f32::min),
                v.iter().cloned().fold(f32::MIN, f32::max),
            )
        };
        let (r_lo, r_hi) = span(|m| m.core_radius);
        assert!(r_hi > 2.0 * r_lo, "sizes {r_lo}..{r_hi}");
        let (a_lo, a_hi) = span(|m| m.core_alpha);
        assert!(a_hi - a_lo > 0.15, "opacities {a_lo}..{a_hi}");
        let (t_lo, t_hi) = span(|m| m.tint);
        assert!(t_lo < 0.3 && t_hi > 0.7, "colours {t_lo}..{t_hi}");
        let bloom = all.iter().filter(|(_, m)| m.bloom_alpha > 0.0).count();
        assert!(
            (MOTE_COUNT / 5..=MOTE_COUNT / 2).contains(&bloom),
            "{bloom} of {MOTE_COUNT} motes have a soft bloom"
        );
        assert!(all.iter().all(|(_, m)| m.core_alpha > m.halo_alpha));

        let mut field = mounted(1);
        field.step(&frame(2, 1.0, 1.0), true, false, false, DT_60);
        let flashing = lit(&field, &layout);
        let mut dark_at = vec![0; MOTE_COUNT];
        for step in 1..600 {
            field.step(&frame(2, 0.0, 0.0), true, false, false, DT_60);
            for &i in &flashing {
                if dark_at[i] == 0 && mote_visual(i, &field, &layout).is_none() {
                    dark_at[i] = step;
                }
            }
        }
        let times: Vec<usize> = flashing.iter().map(|&i| dark_at[i]).collect();
        assert!(times.iter().all(|t| *t > 0), "a mote never went dark");
        let (soonest, latest) = (times.iter().min().unwrap(), times.iter().max().unwrap());
        assert!(
            *latest as f32 > 1.3 * *soonest as f32,
            "afterglow lengths {times:?}"
        );
    }

    #[test]
    fn drift_is_continuous_across_the_clock_wrap() {
        let layout = layout();
        let mut field = MoteField::new();
        field.profile = FxProfile::DYNAMIC;
        field.spread = 0.5;
        field.clock = DRIFT_PERIOD_S - 0.1;
        let mut previous: Vec<(f32, f32)> = (0..MOTE_COUNT)
            .map(|i| layout.position(mote_spec(i), &field, 0.0))
            .collect();
        let mut wrapped = false;
        for _ in 0..30 {
            let before = field.clock;
            field.clock = (field.clock + DT_60) % DRIFT_PERIOD_S;
            wrapped |= field.clock < before;
            for (i, prev) in previous.iter_mut().enumerate() {
                let now = layout.position(mote_spec(i), &field, 0.0);
                assert!(
                    (now.0 - prev.0).hypot(now.1 - prev.1) < 0.5,
                    "mote {i} jumped"
                );
                *prev = now;
            }
        }
        assert!(wrapped);
    }

    #[test]
    fn presence_fades_out_before_the_hero_leaves_its_slot() {
        assert_eq!(presence(0.0), 1.0);
        assert!(presence(0.1) < 1.0 && presence(0.1) > presence(0.2));
        assert_eq!(presence(0.25), 0.0);
        assert_eq!(presence(0.5), 0.0);
    }

    #[test]
    fn colours_blend_between_art_and_theme_and_stay_visible_on_both_grounds() {
        let art: Hsla = gpui::rgb(0x3060c0).into();
        let theme = gpui::rgb(0xe5a94c);
        let dark = MoteLook::new(art, theme, true);
        let light = MoteLook::new(art, theme, false);
        assert!((Rgba::from(dark.base(0.0)).b - Rgba::from(art).b).abs() < 1e-3);
        assert!((Rgba::from(dark.base(1.0)).r - theme.r).abs() < 1e-3);
        let base = dark.base(0.5);
        assert!(
            dark.core(base).l > base.l,
            "core must be brighter than its halo"
        );
        assert!(light.core(light.base(0.5)).l <= 0.55);
        assert!(light.alpha_gain() < dark.alpha_gain());
    }

    #[test]
    fn device_circle_keeps_its_size_while_drifting_on_any_scale() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let sizes: Vec<f32> = (0..40)
                .map(|step| {
                    let x = 100.0 + step as f32 * 0.137;
                    let (bounds, corner) = device_circle(x, 50.0, 1.4, scale);
                    assert!((f32::from(bounds.size.width) * 0.5 - corner).abs() < 1e-4);
                    f32::from(bounds.size.width)
                })
                .collect();
            assert!(
                sizes.windows(2).all(|w| (w[0] - w[1]).abs() < 1e-4),
                "scale {scale}"
            );
            assert!(sizes[0] * scale >= 2.0 - 1e-3);
        }
        let (bounds, _) = device_circle(10.0, 10.0, 3.0, f32::NAN);
        assert!(f32::from(bounds.size.width).is_finite());
    }
}
