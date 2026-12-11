// Spring solver adapted from aarambh-darshan/spanda (MIT OR Apache-2.0, https://github.com/aarambh-darshan/spanda) and project-blinc/Blinc (Apache-2.0, https://github.com/project-blinc/Blinc).

/// Configuration for a damped harmonic oscillator spring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringConfig {
    pub stiffness: f32,
    pub damping: f32,
    pub mass: f32,
    pub settle_epsilon: f32,
    pub velocity_epsilon: f32,
}

impl SpringConfig {
    pub const FLOW: Self = Self::new(260.0, 25.0, 1.0);
    pub const HOVER: Self = Self::new(900.0, 60.0, 1.0);
    pub const PRESS: Self = Self::new(1600.0, 80.0, 1.0);
    pub const SCROLL: Self = Self::new(144.0, 24.0, 1.0).with_epsilons(0.25, 0.5);
    pub const BEAT_BREATH: Self = Self::new(420.0, 41.0, 1.0).with_epsilons(0.001, 0.01);

    pub const fn new(stiffness: f32, damping: f32, mass: f32) -> Self {
        Self {
            stiffness,
            damping,
            mass,
            settle_epsilon: 0.001,
            velocity_epsilon: 0.01,
        }
    }

    pub const fn with_epsilon(mut self, settle_epsilon: f32) -> Self {
        self.settle_epsilon = settle_epsilon;
        self
    }

    pub const fn with_epsilons(mut self, settle_epsilon: f32, velocity_epsilon: f32) -> Self {
        self.settle_epsilon = settle_epsilon;
        self.velocity_epsilon = velocity_epsilon;
        self
    }

    pub fn critical_damping(&self) -> f32 {
        2.0 * (self.stiffness * self.mass).sqrt()
    }
}

/// Frame-rate-independent 1D spring using 120 Hz sub-stepped semi-implicit Euler integration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub config: SpringConfig,
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    pub settled: bool,
    pub reduce_motion: bool,
}

impl Spring {
    pub fn new(config: SpringConfig, initial: f32, reduce_motion: bool) -> Self {
        Self {
            config,
            value: initial,
            velocity: 0.0,
            target: initial,
            settled: true,
            reduce_motion,
        }
    }

    pub fn set_target(&mut self, target: f32) {
        self.target = target;
        if self.reduce_motion
            || ((self.value - target).abs() < self.config.settle_epsilon
                && self.velocity.abs() < self.config.velocity_epsilon)
        {
            self.value = target;
            self.velocity = 0.0;
            self.settled = true;
        } else {
            self.settled = false;
        }
    }

    pub fn is_settled(&self) -> bool {
        self.settled
    }

    /// Injects an instantaneous velocity impulse (no-op when `reduce_motion` is enabled).
    pub fn impulse(&mut self, delta_velocity: f32) {
        if self.reduce_motion || !delta_velocity.is_finite() || delta_velocity == 0.0 {
            return;
        }
        self.velocity += delta_velocity;
        if (self.value - self.target).abs() >= self.config.settle_epsilon
            || self.velocity.abs() >= self.config.velocity_epsilon
        {
            self.settled = false;
        }
    }

    /// Advances the simulation by `dt` seconds and returns `true` while still animating.
    pub fn step(&mut self, dt: f32) -> bool {
        if self.reduce_motion || self.config.stiffness <= 0.0 {
            self.value = self.target;
            self.velocity = 0.0;
            self.settled = true;
            return false;
        }
        if self.settled {
            return false;
        }
        if !dt.is_finite() || dt <= 0.0 {
            return true;
        }

        // Clamp dt to 100 ms to prevent instability after focus/tab switches, and substep at >= 120 Hz.
        const MAX_SUBSTEP: f32 = 1.0 / 120.0;
        let mut remaining = dt.min(0.1);
        let inv_mass = 1.0 / self.config.mass.max(1e-4);

        while remaining > 0.0 {
            let h = remaining.min(MAX_SUBSTEP);
            let disp = self.value - self.target;
            let accel =
                (-self.config.stiffness * disp - self.config.damping * self.velocity) * inv_mass;
            self.velocity += accel * h;
            self.value += self.velocity * h;
            remaining -= h;
        }

        if (self.value - self.target).abs() < self.config.settle_epsilon
            && self.velocity.abs() < self.config.velocity_epsilon
        {
            self.value = self.target;
            self.velocity = 0.0;
            self.settled = true;
        }

        !self.settled
    }
}

pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let u = 1.0 - t;
    1.0 - u * u * u
}

pub fn ease_in_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

/// Perspective strip geometry for a single 3D Cover Flow slot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoverSlotGeometry {
    pub center_x: f32,
    pub width: f32,
    pub h_outer: f32,
    pub h_inner: f32,
    pub fog_outer: f32,
    pub fog_inner: f32,
    pub opacity: f32,
}

#[derive(Clone, Copy)]
struct SlotAnchor {
    cx: f32,
    width: f32,
    h_outer: f32,
    h_inner: f32,
    fog_outer: f32,
    fog_inner: f32,
    opacity: f32,
}

const COVER_FLOW_ANCHORS: [SlotAnchor; 4] = [
    SlotAnchor {
        cx: 0.0,
        width: 1.00,
        h_outer: 1.00,
        h_inner: 1.00,
        fog_outer: 0.0,
        fog_inner: 0.0,
        opacity: 1.0,
    },
    SlotAnchor {
        cx: 0.56,
        width: 0.40,
        h_outer: 0.84,
        h_inner: 0.70,
        fog_outer: 0.10,
        fog_inner: 0.46,
        opacity: 1.0,
    },
    SlotAnchor {
        cx: 0.79,
        width: 0.30,
        h_outer: 0.68,
        h_inner: 0.58,
        fog_outer: 0.34,
        fog_inner: 0.62,
        opacity: 1.0,
    },
    SlotAnchor {
        cx: 0.96,
        width: 0.22,
        h_outer: 0.56,
        h_inner: 0.48,
        fog_outer: 0.46,
        fog_inner: 0.72,
        opacity: 0.0,
    },
];

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Compute continuous 3D Cover Flow perspective geometry for slot offset `u = slot_index - pos`.
/// Negative `u` sits left of hero (outer edge is left); positive `u` sits right (outer edge is right).
pub fn cover_flow_slot_geometry(u: f32, hero_edge: f32) -> CoverSlotGeometry {
    let abs_u = u.abs().min(3.0);
    let idx = (abs_u.floor() as usize).min(2);
    let t = abs_u - idx as f32;
    let a = COVER_FLOW_ANCHORS[idx];
    let b = COVER_FLOW_ANCHORS[idx + 1];

    let cx = lerp(a.cx, b.cx, t) * hero_edge;
    let center_x = if u == 0.0 { 0.0 } else { u.signum() * cx };

    CoverSlotGeometry {
        center_x,
        width: lerp(a.width, b.width, t) * hero_edge,
        h_outer: lerp(a.h_outer, b.h_outer, t) * hero_edge,
        h_inner: lerp(a.h_inner, b.h_inner, t) * hero_edge,
        fog_outer: lerp(a.fog_outer, b.fog_outer, t),
        fog_inner: lerp(a.fog_inner, b.fog_inner, t),
        opacity: lerp(a.opacity, b.opacity, t),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_eq(a: f32, b: f32, eps: f32) -> bool {
        (a - b).abs() <= eps
    }

    #[test]
    fn presets_converge_to_target() {
        for cfg in [
            SpringConfig::FLOW,
            SpringConfig::HOVER,
            SpringConfig::PRESS,
            SpringConfig::SCROLL,
            SpringConfig::BEAT_BREATH,
        ] {
            let mut spring = Spring::new(cfg, 0.0, false);
            spring.set_target(100.0);
            assert!(!spring.is_settled());

            for _ in 0..300 {
                if !spring.step(1.0 / 60.0) {
                    break;
                }
            }

            assert!(spring.is_settled(), "preset {cfg:?} failed to settle");
            assert_eq!(spring.value, 100.0);
            assert_eq!(spring.velocity, 0.0);
        }
    }

    #[test]
    fn scroll_preset_uses_pixel_epsilon() {
        assert_eq!(SpringConfig::SCROLL.settle_epsilon, 0.25);
        assert_eq!(SpringConfig::SCROLL.velocity_epsilon, 0.5);
        assert_eq!(SpringConfig::FLOW.settle_epsilon, 0.001);
    }

    #[test]
    fn mid_flight_retarget_preserves_velocity() {
        let mut spring = Spring::new(SpringConfig::FLOW, 0.0, false);
        spring.set_target(1.0);
        for _ in 0..5 {
            spring.step(1.0 / 60.0);
        }
        let vel_before = spring.velocity;
        assert!(vel_before > 0.0);

        spring.set_target(3.0);
        assert!(!spring.is_settled());
        assert_eq!(spring.velocity, vel_before);
    }

    #[test]
    fn reduce_motion_snaps_immediately() {
        let mut spring = Spring::new(SpringConfig::FLOW, 0.0, true);
        spring.set_target(5.0);
        assert!(spring.is_settled());
        assert_eq!(spring.value, 5.0);
        assert_eq!(spring.velocity, 0.0);
        assert!(!spring.step(1.0 / 60.0));
    }

    #[test]
    fn dt_spike_is_clamped() {
        let mut clamped = Spring::new(SpringConfig::FLOW, 0.0, false);
        clamped.set_target(1.0);
        clamped.step(5.0);

        let mut at_max = Spring::new(SpringConfig::FLOW, 0.0, false);
        at_max.set_target(1.0);
        at_max.step(0.1);

        assert_eq!(clamped.value, at_max.value);
        assert_eq!(clamped.velocity, at_max.velocity);
    }

    #[test]
    fn cover_flow_geometry_exact_anchors_and_clamp() {
        let s = 200.0;

        let g0 = cover_flow_slot_geometry(0.0, s);
        assert_eq!(
            g0,
            CoverSlotGeometry {
                center_x: 0.0,
                width: s,
                h_outer: s,
                h_inner: s,
                fog_outer: 0.0,
                fog_inner: 0.0,
                opacity: 1.0,
            }
        );

        let g1 = cover_flow_slot_geometry(1.0, s);
        assert!(approx_eq(g1.center_x, 0.56 * s, 1e-4));
        assert!(approx_eq(g1.width, 0.40 * s, 1e-4));
        assert!(approx_eq(g1.h_outer, 0.84 * s, 1e-4));
        assert!(approx_eq(g1.h_inner, 0.70 * s, 1e-4));
        assert!(approx_eq(g1.fog_outer, 0.10, 1e-6));
        assert!(approx_eq(g1.fog_inner, 0.46, 1e-6));
        assert_eq!(g1.opacity, 1.0);

        let g2 = cover_flow_slot_geometry(2.0, s);
        assert!(approx_eq(g2.center_x, 0.79 * s, 1e-4));
        assert!(approx_eq(g2.width, 0.30 * s, 1e-4));
        assert!(approx_eq(g2.h_outer, 0.68 * s, 1e-4));
        assert!(approx_eq(g2.h_inner, 0.58 * s, 1e-4));
        assert!(approx_eq(g2.fog_outer, 0.34, 1e-6));
        assert!(approx_eq(g2.fog_inner, 0.62, 1e-6));
        assert_eq!(g2.opacity, 1.0);

        let g3 = cover_flow_slot_geometry(3.0, s);
        assert!(approx_eq(g3.center_x, 0.96 * s, 1e-4));
        assert!(approx_eq(g3.width, 0.22 * s, 1e-4));
        assert!(approx_eq(g3.h_outer, 0.56 * s, 1e-4));
        assert!(approx_eq(g3.h_inner, 0.48 * s, 1e-4));
        assert!(approx_eq(g3.fog_outer, 0.46, 1e-6));
        assert!(approx_eq(g3.fog_inner, 0.72, 1e-6));
        assert_eq!(g3.opacity, 0.0);

        let g4 = cover_flow_slot_geometry(4.5, s);
        assert_eq!(g4, g3);

        let g_mid = cover_flow_slot_geometry(2.5, s);
        assert!(approx_eq(g_mid.opacity, 0.5, 1e-6));
    }

    #[test]
    fn cover_flow_geometry_is_symmetric() {
        let s = 280.0;
        for u in [0.25, 1.0, 1.75, 2.5, 3.0, 4.0] {
            let pos = cover_flow_slot_geometry(u, s);
            let neg = cover_flow_slot_geometry(-u, s);
            assert!(approx_eq(pos.center_x, -neg.center_x, 1e-4));
            assert_eq!(pos.width, neg.width);
            assert_eq!(pos.h_outer, neg.h_outer);
            assert_eq!(pos.h_inner, neg.h_inner);
            assert_eq!(pos.fog_outer, neg.fog_outer);
            assert_eq!(pos.fog_inner, neg.fog_inner);
            assert_eq!(pos.opacity, neg.opacity);
        }
    }

    #[test]
    fn easing_endpoints_and_clamping() {
        assert_eq!(ease_out_cubic(-0.5), 0.0);
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert_eq!(ease_out_cubic(1.5), 1.0);
        assert!(ease_out_cubic(0.5) > 0.5);

        assert_eq!(ease_in_out_cubic(-0.5), 0.0);
        assert_eq!(ease_in_out_cubic(0.0), 0.0);
        assert!(approx_eq(ease_in_out_cubic(0.5), 0.5, 1e-6));
        assert_eq!(ease_in_out_cubic(1.0), 1.0);
        assert_eq!(ease_in_out_cubic(1.5), 1.0);
    }

    #[test]
    fn idempotent_set_target_keeps_spring_settled() {
        let mut spring = Spring::new(SpringConfig::FLOW, 0.0, false);
        assert!(spring.is_settled());
        spring.set_target(0.0);
        assert!(spring.is_settled());
        assert_eq!(spring.value, 0.0);
        assert_eq!(spring.velocity, 0.0);
    }

    #[test]
    fn beat_breath_impulse_converges_smoothly_without_ringing() {
        let mut spring = Spring::new(SpringConfig::BEAT_BREATH, 0.0, false);
        spring.impulse(1.35);
        assert!(!spring.is_settled());

        let mut peak = 0.0_f32;
        let mut min_val = f32::MAX;
        for _ in 0..180 {
            let active = spring.step(1.0 / 60.0);
            peak = peak.max(spring.value);
            min_val = min_val.min(spring.value);
            if !active {
                break;
            }
        }

        assert!(spring.is_settled(), "BEAT_BREATH failed to settle");
        assert_eq!(spring.value, 0.0);
        assert_eq!(spring.velocity, 0.0);
        assert!(peak > 0.015 && peak < 0.03, "unexpected peak: {peak}");
        assert!(min_val >= -1e-6, "BEAT_BREATH rang negative: {min_val}");
    }

    #[test]
    fn impulse_is_noop_when_reduce_motion_enabled() {
        let mut spring = Spring::new(SpringConfig::BEAT_BREATH, 0.0, true);
        spring.impulse(1.5);
        assert!(spring.is_settled());
        assert_eq!(spring.value, 0.0);
        assert_eq!(spring.velocity, 0.0);
        assert!(!spring.step(1.0 / 60.0));
    }
}
