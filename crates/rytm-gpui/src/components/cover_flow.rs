use std::time::Instant;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Background, Bounds, BoxShadow, Context, Corners, ElementId, Hsla,
    InteractiveElement, IntoElement, MouseButton, ObjectFit, ParentElement, PathBuilder, Pixels,
    Point, RenderImage, SharedString, StatefulInteractiveElement, Styled, StyledImage, Window,
    canvas, div, img, linear_color_stop, linear_gradient, point, px, rgb, size,
};
use gpui_component::StyledExt as _;
use rytm_core::{PlaybackStatus, QueueState, RepeatMode, Track, WaveformFxMode};
use smallvec::SmallVec;

use crate::{
    app::UltraFastApp,
    components::motion::{self, CoverSlotGeometry, Spring, SpringConfig},
    icons::{IconName, icon},
    state::{PlaybackCommand, WaveformFrameSample},
    theme::RytmThemePalette,
};

mod motes;

use motes::{MoteField, MoteLayout, MoteLook};

const HERO_FRAME_ALPHA: f32 = 0.28;
const RIM_GLOW_GAIN: f32 = 0.9;

#[derive(Clone, Debug)]
struct CoverFlowState {
    pos: Spring,
    last_tick: Instant,
    hovered_offset: Option<isize>,
    hover_phase: Spring,
    pressed_offset: Option<isize>,
    press_phase: Spring,
    motes: MoteField,
    mounted: bool,
    track_key: Option<(Option<usize>, String)>,
    prev_slots: Vec<(isize, String, String)>,
    departing_cover: Option<(isize, String)>,
    pending_jump: Option<(usize, isize, Instant)>,
    nav_label: Option<(usize, usize, SharedString)>,
}

impl CoverFlowState {
    fn new(reduce_motion: bool) -> Self {
        Self {
            pos: Spring::new(SpringConfig::FLOW, 0.0, reduce_motion),
            last_tick: Instant::now(),
            hovered_offset: None,
            hover_phase: Spring::new(SpringConfig::HOVER, 0.0, reduce_motion),
            pressed_offset: None,
            press_phase: Spring::new(SpringConfig::PRESS, 0.0, reduce_motion),
            motes: MoteField::new(),
            mounted: false,
            track_key: None,
            prev_slots: Vec::new(),
            departing_cover: None,
            pending_jump: None,
            nav_label: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedSlot {
    pub offset: isize,
    pub queue_index: Option<usize>,
    pub is_ghost: bool,
}

/// Resolve the active track's index in `queue.items`, falling back to matching `current_track.id`.
pub(crate) fn resolve_current_queue_index(
    queue: &QueueState,
    current_track: Option<&Track>,
) -> Option<usize> {
    if let Some(idx) = queue.current_index
        && idx < queue.items.len()
    {
        return Some(idx);
    }
    let track = current_track?;
    queue.items.iter().position(|item| item.id == track.id)
}

/// Resolve neighbor queue indices for Cover Flow slots around `current_idx`.
pub(crate) fn resolve_neighbor_slots(
    queue: &QueueState,
    current_idx: usize,
    prev_track_id: Option<&str>,
    next_track_id: Option<&str>,
    prev_queue_index: Option<usize>,
    next_queue_index: Option<usize>,
    show_outer: bool,
) -> Vec<ResolvedSlot> {
    let len = queue.items.len();
    if len == 0 || current_idx >= len {
        return Vec::new();
    }

    let wrap_inner = queue.repeat == RepeatMode::All && len > 2;
    let wrap_outer = queue.repeat == RepeatMode::All && len > 4;

    let valid_neighbor = |idx: Option<usize>| idx.filter(|&i| i < len && i != current_idx);

    let find_matching_index = |target_id: &str| {
        queue
            .items
            .iter()
            .enumerate()
            .find(|&(idx, item)| idx != current_idx && item.id == target_id)
            .map(|(idx, _)| idx)
    };

    let pos_next = if current_idx + 1 < len {
        Some(current_idx + 1)
    } else if wrap_inner {
        Some(0)
    } else {
        None
    };
    let pos_prev = if current_idx > 0 {
        Some(current_idx - 1)
    } else if wrap_inner {
        Some(len - 1)
    } else {
        None
    };

    let resolve_neighbor = |neighbor_idx: Option<usize>,
                            track_id: Option<&str>,
                            pos_neighbor: Option<usize>|
     -> Option<usize> {
        if let Some(idx) = valid_neighbor(neighbor_idx) {
            return Some(idx);
        }
        if neighbor_idx == Some(current_idx) {
            return if queue.shuffle { None } else { pos_neighbor };
        }
        if queue.shuffle {
            return track_id.and_then(find_matching_index);
        }
        if let Some(idx) = pos_neighbor
            && track_id.is_none_or(|id| queue.items[idx].id == id)
        {
            return Some(idx);
        }
        track_id.and_then(find_matching_index).or(pos_neighbor)
    };

    let resolve_offset = |offset: isize| -> Option<usize> {
        match offset {
            0 => Some(current_idx),
            1 => resolve_neighbor(next_queue_index, next_track_id, pos_next),
            -1 => resolve_neighbor(prev_queue_index, prev_track_id, pos_prev),
            2 | -2 if show_outer => {
                let raw = current_idx as isize + offset;
                if raw >= 0 && (raw as usize) < len {
                    Some(raw as usize)
                } else if wrap_outer {
                    Some(raw.rem_euclid(len as isize) as usize)
                } else {
                    None
                }
            }
            _ => None,
        }
    };

    let mut slots = Vec::with_capacity(5);
    let offsets: &[isize] = if show_outer {
        &[-2, 2, -1, 1, 0]
    } else {
        &[-1, 1, 0]
    };

    for &offset in offsets {
        let queue_index = resolve_offset(offset);
        let is_ghost = queue_index.is_none() && offset.abs() == 1;
        if queue_index.is_some() || is_ghost {
            slots.push(ResolvedSlot {
                offset,
                queue_index,
                is_ghost,
            });
        }
    }
    slots
}

pub(crate) fn resolve_exit_slots(
    queue: &QueueState,
    current_idx: usize,
    show_outer: bool,
) -> Vec<ResolvedSlot> {
    let len = queue.items.len();
    if queue.shuffle || len == 0 || current_idx >= len {
        return Vec::new();
    }
    let (offsets, wrap_limit): ([isize; 2], usize) = if show_outer {
        ([-3, 3], 6)
    } else {
        ([-2, 2], 4)
    };
    let wrap = queue.repeat == RepeatMode::All && len > wrap_limit;
    let mut exit_slots = Vec::new();
    for offset in offsets {
        let raw = current_idx as isize + offset;
        let idx = if raw >= 0 && (raw as usize) < len {
            Some(raw as usize)
        } else if wrap {
            Some(raw.rem_euclid(len as isize) as usize)
        } else {
            None
        };
        if let Some(queue_index) = idx {
            exit_slots.push(ResolvedSlot {
                offset,
                queue_index: Some(queue_index),
                is_ghost: false,
            });
        }
    }
    exit_slots
}

/// Opacity ramp respecting 3-slot (`!show_outer`) vs 5-slot (`show_outer`) boundaries.
pub(crate) fn slot_display_opacity(base_opacity: f32, u: f32, show_outer: bool) -> f32 {
    let max_u = if show_outer { 3.0 } else { 2.0 };
    let abs_u = u.abs();
    if abs_u >= max_u {
        return 0.0;
    }
    if !show_outer && abs_u > 1.0 {
        base_opacity * (2.0 - abs_u).clamp(0.0, 1.0)
    } else {
        base_opacity
    }
}

/// Compute pairwise-disjoint horizontal hit-target rects `(offset, left, width)` for `-2..=2`.
pub(crate) fn compute_slot_hit_rects(
    slots: &[(isize, f32, f32)],
    cx_mid: f32,
    hero_half: f32,
) -> Vec<(isize, f32, f32)> {
    let hero_left = cx_mid - hero_half;
    let hero_right = cx_mid + hero_half;
    let left_of_m1 = slots
        .iter()
        .find(|(off, _, _)| *off == -1)
        .map_or(hero_left, |(_, left, _)| *left)
        .min(hero_left);
    let right_of_p1 = slots
        .iter()
        .find(|(off, _, _)| *off == 1)
        .map_or(hero_right, |(_, left, w)| left + w)
        .max(hero_right);

    let mut rects = Vec::with_capacity(slots.len());
    for &(offset, cover_left, width) in slots {
        let (x, w) = match offset {
            0 => (cover_left, width),
            -1 => {
                let right = (cover_left + width).min(hero_left);
                (cover_left, right - cover_left)
            }
            1 => {
                let left = cover_left.max(hero_right);
                let right = cover_left + width;
                (left, right - left)
            }
            -2 => {
                let right = (cover_left + width).min(left_of_m1);
                (cover_left, right - cover_left)
            }
            2 => {
                let left = cover_left.max(right_of_p1);
                let right = cover_left + width;
                (left, right - left)
            }
            _ => continue,
        };

        if offset == 0 || w >= 8.0 {
            rects.push((offset, x, w));
        }
    }
    rects
}

fn track_key_matches(
    current: &Option<(Option<usize>, String)>,
    new_idx: Option<usize>,
    new_track_id: Option<&str>,
) -> bool {
    match (current, new_track_id) {
        (Some((idx, id)), Some(tid)) => *idx == new_idx && id == tid,
        (None, None) => true,
        _ => false,
    }
}

fn reconcile_track_change_ref(
    st: &mut CoverFlowState,
    new_idx: Option<usize>,
    new_track_id: Option<&str>,
    show_outer: bool,
    is_error: bool,
    now: Instant,
) -> bool {
    if st.mounted
        && st.pending_jump.is_none()
        && track_key_matches(&st.track_key, new_idx, new_track_id)
    {
        return false;
    }
    let new_key = new_track_id.map(|id| (new_idx, id.to_owned()));
    reconcile_track_change(
        st,
        new_key,
        new_track_id,
        new_idx,
        show_outer,
        is_error,
        now,
    )
}

fn cached_nav_label(st: &mut CoverFlowState, idx_display: usize, total: usize) -> SharedString {
    if let Some((cached_idx, cached_total, ref label)) = st.nav_label
        && cached_idx == idx_display
        && cached_total == total
    {
        return label.clone();
    }
    let label = SharedString::from(format!("{idx_display} / {total}"));
    st.nav_label = Some((idx_display, total, label.clone()));
    label
}

fn collect_rest_slot_refs<'a>(
    base_slots: &[ResolvedSlot],
    queue: &'a QueueState,
    current_track: Option<&'a Track>,
    max_rest_offset: isize,
) -> SmallVec<[(isize, &'a str, &'a str); 5]> {
    let mut rest = SmallVec::new();
    for slot in base_slots {
        if !slot.is_ghost
            && slot.offset.abs() <= max_rest_offset
            && let Some(track) = slot
                .queue_index
                .and_then(|idx| queue.items.get(idx))
                .or((slot.offset == 0).then_some(current_track).flatten())
        {
            rest.push((slot.offset, track.id.as_str(), track.thumbnail_url.as_str()));
        }
    }
    rest
}

fn prev_slots_matches(
    prev_slots: &[(isize, String, String)],
    current_rest: &[(isize, &str, &str)],
) -> bool {
    prev_slots.len() == current_rest.len()
        && prev_slots
            .iter()
            .zip(current_rest)
            .all(|((o1, id1, th1), &(o2, id2, th2))| *o1 == o2 && id1 == id2 && th1 == th2)
}

fn sync_prev_slots(
    prev_slots: &mut Vec<(isize, String, String)>,
    current_rest: &[(isize, &str, &str)],
) -> bool {
    if prev_slots_matches(prev_slots, current_rest) {
        return false;
    }
    prev_slots.clear();
    prev_slots.reserve(current_rest.len());
    for &(offset, id, thumb) in current_rest {
        prev_slots.push((offset, id.to_owned(), thumb.to_owned()));
    }
    true
}

fn reconcile_track_change(
    st: &mut CoverFlowState,
    new_key: Option<(Option<usize>, String)>,
    new_track_id: Option<&str>,
    new_idx: Option<usize>,
    show_outer: bool,
    is_error: bool,
    now: Instant,
) -> bool {
    if !st.mounted {
        st.mounted = true;
        st.track_key = new_key;
        st.pos.value = 0.0;
        st.pos.target = 0.0;
        st.pos.velocity = 0.0;
        st.pos.settled = true;
        st.departing_cover = None;
        st.pending_jump = None;
        return true;
    }

    if let Some((_, _, at)) = st.pending_jump
        && (is_error || now.duration_since(at).as_secs_f32() > 1.5)
    {
        st.pending_jump = None;
        st.pos.set_target(0.0);
    }

    if st.track_key != new_key {
        let prev_track_id = st.track_key.as_ref().map(|(_, id)| id.as_str());
        if prev_track_id.is_some() && prev_track_id == new_track_id && st.pending_jump.is_none() {
            st.track_key = new_key;
            return false;
        }

        let pending_off = st.pending_jump.map(|(_, off, _)| off);
        let matched_off = new_track_id.and_then(|tid| {
            if let Some(p_off) = pending_off
                && st
                    .prev_slots
                    .iter()
                    .any(|(off, id, _)| *off == p_off && id == tid)
            {
                return Some(p_off);
            }
            [1isize, -1, 2, -2].into_iter().find(|&search_off| {
                st.prev_slots
                    .iter()
                    .any(|(off, id, _)| *off == search_off && id == tid)
            })
        });

        if let Some(off) = matched_off {
            let edge_off = if show_outer { 2isize } else { 1isize };
            let departing_dest = if off > 0 {
                -(edge_off + 1)
            } else {
                edge_off + 1
            };
            let departing_src = departing_dest + off;
            st.departing_cover = st
                .prev_slots
                .iter()
                .find(|(o, _, _)| *o == departing_src && !thumb_is_empty(o, &st.prev_slots))
                .map(|(_, _, thumb)| (departing_dest, thumb.clone()));
            st.pos.value += off as f32;
            st.pos.set_target(0.0);
        } else if new_track_id.is_some() {
            let old_idx = st.track_key.as_ref().and_then(|(idx, _)| *idx);
            let step = if let Some((_, off, _)) = st.pending_jump {
                off.signum()
            } else if let (Some(old), Some(new)) = (old_idx, new_idx) {
                if old < new { 1 } else { -1 }
            } else {
                1
            };
            let edge_off = if show_outer { 2isize } else { 1isize };
            let departing_dest = if step > 0 {
                -(edge_off + 1)
            } else {
                edge_off + 1
            };
            let departing_src = departing_dest + step;
            st.departing_cover = st
                .prev_slots
                .iter()
                .find(|(o, _, _)| *o == departing_src)
                .filter(|(_, _, thumb)| !thumb.is_empty())
                .map(|(_, _, thumb)| (departing_dest, thumb.clone()));
            st.pos.value = step as f32;
            st.pos.set_target(0.0);
        } else {
            st.pos.value = 0.0;
            st.pos.target = 0.0;
            st.pos.velocity = 0.0;
            st.pos.settled = true;
            st.departing_cover = None;
        }

        st.track_key = new_key;
        st.pending_jump = None;
        return true;
    }
    false
}

#[inline]
fn unit_f32(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

pub(crate) fn reflection_glow_multiplier(
    frame: &WaveformFrameSample,
    playing: bool,
    reduce_motion: bool,
) -> f32 {
    let fx_mode = if reduce_motion {
        WaveformFxMode::Off
    } else {
        frame.fx_mode
    };
    if !playing || fx_mode == WaveformFxMode::Off || reduce_motion {
        return 1.0;
    }
    let audio = super::cover_sparks::audio_presence(frame);
    let drive = (0.6 * unit_f32(frame.bass) + 0.4 * unit_f32(frame.energy)) * audio;
    match fx_mode {
        WaveformFxMode::Off => 1.0,
        WaveformFxMode::Subtle => 1.0 + 0.10 * drive,
        WaveformFxMode::Dynamic => 1.0 + 0.28 * drive + 0.10 * unit_f32(frame.drop_impact) * audio,
    }
}

pub(crate) fn reflection_row_alpha_modulated(
    row: usize,
    total_rows: usize,
    dark: bool,
    shadow_factor: f32,
    glow_mul: f32,
) -> f32 {
    let mul = if glow_mul.is_finite() {
        glow_mul.max(0.0)
    } else {
        1.0
    };
    (reflection_row_alpha(row, total_rows, dark, shadow_factor) * mul).clamp(0.0, 0.55)
}

pub(crate) fn climax_rim_aura_intensity(
    frame: &WaveformFrameSample,
    playing: bool,
    reduce_motion: bool,
) -> f32 {
    let fx_mode = if reduce_motion {
        WaveformFxMode::Off
    } else {
        frame.fx_mode
    };
    if !playing || fx_mode == WaveformFxMode::Off || reduce_motion {
        return 0.0;
    }
    let drop_impact = unit_f32(frame.drop_impact);
    if !frame.is_climax && drop_impact <= 0.05 {
        return 0.0;
    }
    let mode_scale = match fx_mode {
        WaveformFxMode::Dynamic => 1.0,
        WaveformFxMode::Subtle => 0.35,
        WaveformFxMode::Off => 0.0,
    };
    let climax_base = if frame.is_climax {
        0.55 + 0.25 * unit_f32(frame.energy)
    } else {
        0.0
    };
    (climax_base.max(drop_impact) * mode_scale * super::cover_sparks::audio_presence(frame))
        .clamp(0.0, 1.0)
}

/// Hero shadow stack. Offsets, blur and spread follow hover only; sound moves colour alpha alone.
fn hero_shadow_layers(
    dark: bool,
    shadow_factor: f32,
    hover_t: f32,
    luminous: Hsla,
    accent: u32,
    climax_aura: f32,
    rim_boost: f32,
) -> Vec<BoxShadow> {
    let tone = |dark_alpha: f32, light_alpha: f32| if dark { dark_alpha } else { light_alpha };
    let mut layers = vec![
        BoxShadow {
            color: gpui::black().opacity(tone(0.50, 0.22) * shadow_factor),
            offset: point(px(0.0), px(18.0)),
            blur_radius: px(44.0 + 12.0 * hover_t),
            spread_radius: px(-10.0),
            inset: false,
        },
        BoxShadow {
            color: gpui::black().opacity(tone(0.35, 0.14) * shadow_factor),
            offset: point(px(0.0), px(4.0)),
            blur_radius: px(12.0),
            spread_radius: px(-2.0),
            inset: false,
        },
        BoxShadow {
            color: luminous
                .opacity(tone(0.16, 0.10) * shadow_factor * (1.0 + RIM_GLOW_GAIN * rim_boost)),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(60.0),
            spread_radius: px(0.0),
            inset: false,
        },
    ];
    if climax_aura > 0.001 && shadow_factor > 0.01 {
        layers.push(BoxShadow {
            color: rgb(accent)
                .alpha(tone(0.34, 0.24) * climax_aura * shadow_factor)
                .into(),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(32.0),
            spread_radius: px(4.0),
            inset: false,
        });
        layers.push(BoxShadow {
            color: luminous.opacity(tone(0.22, 0.14) * climax_aura * shadow_factor),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(64.0),
            spread_radius: px(3.0),
            inset: false,
        });
    }
    layers
}

fn thumb_is_empty(off: &isize, prev: &[(isize, String, String)]) -> bool {
    prev.iter()
        .find(|(o, _, _)| o == off)
        .is_none_or(|(_, _, t)| t.is_empty())
}

/// Compute floor reflection opacity for 2px row `row` out of `total_rows`.
pub(crate) fn reflection_row_alpha(
    row: usize,
    total_rows: usize,
    dark: bool,
    shadow_factor: f32,
) -> f32 {
    if total_rows == 0 {
        return 0.0;
    }
    let max_alpha = if dark { 0.34 } else { 0.16 };
    let decay = (1.0 - (row as f32 / total_rows as f32)).clamp(0.0, 1.0);
    max_alpha * decay.powf(1.6) * shadow_factor.clamp(0.0, 1.0)
}

fn slot_bucket_px(offset: isize, hero_edge: f32) -> f32 {
    if offset.abs() <= 1 {
        hero_edge
    } else {
        (hero_edge * 0.54).round()
    }
}

fn hit_target_id(offset: isize) -> ElementId {
    match offset {
        -2 => "cf-slot-m2".into(),
        -1 => "cf-slot-m1".into(),
        0 => "cf-slot-0".into(),
        1 => "cf-slot-p1".into(),
        2 => "cf-slot-p2".into(),
        other => (
            "cover-flow-slot",
            other.unsigned_abs() * 2 + usize::from(other < 0),
        )
            .into(),
    }
}

fn gradient(angle: f32, from: Hsla, to: Hsla) -> Background {
    linear_gradient(
        angle,
        linear_color_stop(from, 0.0),
        linear_color_stop(to, 1.0),
    )
}

fn sleeve_seed(id: &str) -> u32 {
    id.bytes().fold(0x811c9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x01000193)
    })
}

pub(crate) fn missing_cover(id: &str) -> AnyElement {
    let seed = sleeve_seed(id);
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let h = f32::from(bounds.size.height);
            paint_sleeve(
                seed,
                f32::from(bounds.origin.x),
                f32::from(bounds.origin.y) + h * 0.5,
                f32::from(bounds.size.width),
                [h, h],
                window,
            );
        },
    )
    .size_full()
    .into_any_element()
}

fn paint_sleeve(
    seed: u32,
    x: f32,
    cy: f32,
    width: f32,
    [left, right]: [f32; 2],
    window: &mut Window,
) {
    const COLORS: [(u32, u32, u32, u32); 6] = [
        (0x172b58, 0xf8bfa4, 0x644f75, 0x151c39),
        (0x064663, 0xb9ead9, 0x397a82, 0x0c273c),
        (0x5b325d, 0xffb681, 0xab5256, 0x301d42),
        (0x283669, 0x8dcffe, 0x4355a3, 0x111632),
        (0x203a47, 0xf0d899, 0x5c887a, 0x112c32),
        (0x432f76, 0xe8b9ef, 0x885495, 0x271c46),
    ];
    let (sky, horizon, ridge, ink) = COLORS[seed as usize % COLORS.len()];
    let at = |u: f32, v: f32| {
        point(
            px(x + u * width),
            px(cy + (v - 0.5) * (left + (right - left) * u)),
        )
    };
    paint_quad_path(
        [at(0., 0.), at(1., 0.), at(1., 1.), at(0., 1.)],
        gradient(165., rgb(sky).into(), rgb(horizon).into()),
        window,
    );
    let sun_x = 0.26 + (seed >> 24) as f32 * (0.48 / 255.);
    let sun_y = 0.32 + ((seed >> 8) & 255) as f32 * (0.18 / 255.);
    let mut sun = PathBuilder::fill();
    sun.move_to(at(sun_x + 0.166, sun_y));
    for step in 1..48 {
        let (dy, dx) = (std::f32::consts::TAU * step as f32 / 48.).sin_cos();
        sun.line_to(at(sun_x + dx * 0.166, sun_y + dy * 0.166));
    }
    sun.close();
    if let Ok(path) = sun.build() {
        window.paint_path(
            path,
            gradient(180., rgb(0xfff4d9).into(), rgb(horizon).into()),
        );
    }
    let mirror = seed & 256 != 0;
    for (heights, color) in [
        ([0.48, 0.55, 0.52, 0.62, 0.56, 0.49, 0.44], ridge),
        ([0.53, 0.60, 0.64, 0.66, 0.72, 0.67, 0.61], sky),
        ([0.78, 0.76, 0.78, 0.72, 0.69, 0.62, 0.57], ink),
    ] {
        let mut path = PathBuilder::fill();
        path.move_to(at(0., 1.));
        for i in 0..=6 {
            path.line_to(at(i as f32 / 6., heights[if mirror { 6 - i } else { i }]));
        }
        path.line_to(at(1., 1.));
        path.close();
        if let Ok(path) = path.build() {
            window.paint_path(path, gradient(180., rgb(color).into(), rgb(ink).into()));
        }
    }
}

fn paint_quad_path(pts: [Point<Pixels>; 4], fill: impl Into<Background>, window: &mut Window) {
    let mut builder = PathBuilder::fill();
    builder.move_to(pts[0]);
    builder.line_to(pts[1]);
    builder.line_to(pts[2]);
    builder.line_to(pts[3]);
    builder.close();
    if let Ok(path) = builder.build() {
        window.paint_path(path, fill);
    }
}

fn paint_line_path(
    from: Point<Pixels>,
    to: Point<Pixels>,
    width: f32,
    color: Hsla,
    window: &mut Window,
) {
    let mut builder = PathBuilder::stroke(px(width));
    builder.move_to(from);
    builder.line_to(to);
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn active_palette(app: &UltraFastApp) -> RytmThemePalette {
    app.active_palette()
}

fn cover_edge(column: f32, pane_height: f32, stacked: bool, inline_transport: bool) -> f32 {
    if stacked {
        return (0.46 * column)
            .clamp(160.0, 240.0)
            .min(0.42 * pane_height.max(400.0))
            .round();
    }
    let controls = 332.0 + if inline_transport { 56.0 } else { 0.0 };
    let padding_and_gaps = 16.0 + 14.0 + 22.0;
    let height_limit = (pane_height - controls - padding_and_gaps) / 1.2;
    (0.78 * column)
        .clamp(180.0, 420.0)
        .min(height_limit.max(150.0))
        .floor()
}

fn slot_geometry(u: f32, edge: f32, column: f32) -> CoverSlotGeometry {
    let mut slot = motion::cover_flow_slot_geometry(u, edge);
    let outer = motion::cover_flow_slot_geometry(2.0, edge);
    let span = outer.center_x + (outer.width - edge) * 0.5;
    let available = ((column - edge) * 0.5 - 8.0).max(0.0);
    let excess = (slot.center_x.abs() + (slot.width - edge) * 0.5).max(0.0);
    slot.center_x -= u.signum() * excess * (1.0 - (available / span).min(1.0));
    slot
}

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
    luminous: Hsla,
    hero_col_w: f32,
    pane_height: f32,
    stacked: bool,
) -> AnyElement {
    let visualizer =
        super::visualizer::frame(&app.store, luminous, &active_palette(app), window, cx);
    render_with_visualizer(
        app,
        window,
        cx,
        visualizer,
        hero_col_w,
        pane_height,
        stacked,
    )
}

pub(crate) fn render_with_visualizer(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
    visualizer: super::visualizer::Frame,
    hero_col_w: f32,
    pane_height: f32,
    stacked: bool,
) -> AnyElement {
    let luminous = visualizer.accent;
    let p = active_palette(app);
    let reduce_motion = cx.reduce_motion();
    let state_entity = window.use_state(cx, |_, _| CoverFlowState::new(reduce_motion));

    let s = cover_edge(
        hero_col_w,
        pane_height,
        stacked,
        app.store.focus_mode || app.store.fullscreen,
    );
    let r = (0.20 * s).round();
    let container_h = 14.0 + s + r + 8.0;
    let cx_mid = hero_col_w * 0.5;
    let y_c = 14.0 + s * 0.5;

    let queue = &app.store.playback.queue;
    let queue_revision = queue.revision;
    let current_track = app.store.playback.current_track.as_ref();
    let current_idx = resolve_current_queue_index(queue, current_track);
    let prev_track_id = app.store.playback.prev_track_id.as_deref();
    let next_track_id = app.store.playback.next_track_id.as_deref();
    let prev_queue_index = app.store.playback.prev_queue_index;
    let next_queue_index = app.store.playback.next_queue_index;
    let show_outer = !(stacked || hero_col_w < 400.0 || queue.shuffle);
    let is_error = matches!(app.store.playback.status, PlaybackStatus::Error(_));
    let playing = app.store.playback.status == PlaybackStatus::Playing;
    let waveform_frame = app.store.waveform_frame;

    let (
        pos_val,
        hovered_offset,
        hover_t,
        pressed_offset,
        press_t,
        motes,
        animating,
        departing_cover,
        nav_label,
    ) = {
        let now = Instant::now();
        let new_track_id = current_idx
            .and_then(|idx| queue.items.get(idx))
            .or(current_track)
            .map(|t| t.id.as_str());
        let nav_counter = (queue.items.len() > 1 && current_idx.is_some())
            .then(|| (current_idx.map_or(1, |i| i + 1), queue.items.len()));

        state_entity.update(cx, |st, _| {
            st.pos.reduce_motion = reduce_motion;
            st.hover_phase.reduce_motion = reduce_motion;
            st.press_phase.reduce_motion = reduce_motion;

            let track_switched = reconcile_track_change_ref(
                st,
                current_idx,
                new_track_id,
                show_outer,
                is_error,
                now,
            );

            let dt = now
                .saturating_duration_since(st.last_tick)
                .as_secs_f32()
                .min(0.1);
            st.last_tick = now;

            st.pos.step(dt);
            st.hover_phase.step(dt);
            st.press_phase.step(dt);
            st.motes
                .step(&waveform_frame, playing, reduce_motion, track_switched, dt);

            if st.pos.is_settled() {
                st.departing_cover = None;
            }

            let is_animating = !st.pos.is_settled()
                || !st.hover_phase.is_settled()
                || !st.press_phase.is_settled();
            let nav_label =
                nav_counter.map(|(idx_display, total)| cached_nav_label(st, idx_display, total));

            (
                st.pos.value,
                st.hovered_offset,
                st.hover_phase.value,
                st.pressed_offset,
                st.press_phase.value,
                st.motes,
                is_animating,
                st.departing_cover.clone(),
                nav_label,
            )
        })
    };

    app.store.cover_flow_animating = animating;
    if animating {
        window.request_animation_frame();
    }

    // Empty fallback: no track & empty queue.
    if current_track.is_none() && queue.items.is_empty() {
        return div()
            .relative()
            .flex_none()
            .w(px(hero_col_w))
            .h(px(container_h))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(s))
                    .h(px(s))
                    .rounded(px(10.0))
                    .bg(rgb(p.well))
                    .border_1()
                    .border_color(rgb(p.border))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .text_size(px(40.0))
                            .text_color(rgb(p.muted_text).alpha(0.70))
                            .child("♪"),
                    ),
            )
            .into_any_element();
    }

    let base_slots = if let Some(idx) = current_idx {
        let mut s_list = resolve_neighbor_slots(
            queue,
            idx,
            prev_track_id,
            next_track_id,
            prev_queue_index,
            next_queue_index,
            show_outer,
        );
        if pos_val.abs() > 0.02 {
            s_list.extend(resolve_exit_slots(queue, idx, show_outer));
        }
        s_list
    } else {
        vec![ResolvedSlot {
            offset: 0,
            queue_index: None,
            is_ghost: false,
        }]
    };

    // Persist rest slot map (-2..=2 or -1..=1) with raw thumbnail URLs for smooth exit slides.
    let max_rest_offset = if show_outer { 2 } else { 1 };
    {
        let current_rest =
            collect_rest_slot_refs(&base_slots, queue, current_track, max_rest_offset);
        if !prev_slots_matches(&state_entity.read(cx).prev_slots, &current_rest) {
            state_entity.update(cx, |st, _| {
                sync_prev_slots(&mut st.prev_slots, &current_rest);
            });
        }
    }

    enum RenderSlotSource<'a> {
        Queue(ResolvedSlot),
        Departing { offset: isize, raw_thumb: &'a str },
    }

    impl RenderSlotSource<'_> {
        fn offset(&self) -> isize {
            match self {
                Self::Queue(s) => s.offset,
                Self::Departing { offset, .. } => *offset,
            }
        }
    }

    let mut render_sources: SmallVec<[RenderSlotSource<'_>; 8]> = base_slots
        .into_iter()
        .map(RenderSlotSource::Queue)
        .collect();
    if pos_val.abs() > 0.02
        && let Some((exit_off, ref thumb)) = departing_cover
        && exit_off.abs() == max_rest_offset + 1
    {
        render_sources.retain(|src| src.offset() != exit_off);
        render_sources.push(RenderSlotSource::Departing {
            offset: exit_off,
            raw_thumb: thumb.as_str(),
        });
    }

    // Sort far-to-near by |u| descending so the crossing hero stays on top mid-flight.
    render_sources.sort_by(|a, b| {
        let ua = (a.offset() as f32 + pos_val).abs();
        let ub = (b.offset() as f32 + pos_val).abs();
        ub.total_cmp(&ua)
    });

    let scale_factor = window.scale_factor();
    let pos_frac = (pos_val - pos_val.round()).abs();
    let shadow_factor = (1.0 - (2.0 * pos_frac).min(1.0)).clamp(0.0, 1.0);
    let hero_hover_t = if hovered_offset == Some(0) {
        hover_t
    } else {
        0.0
    };
    let hero_press_t = if pressed_offset == Some(0) {
        press_t
    } else {
        0.0
    };
    let hero_lift_y = -3.0 * hero_hover_t + 1.5 * hero_press_t;

    // Pre-resolve slot metadata, size-matched URLs, and cached images (with non-fetching warm fallback).
    struct PreparedSlot<'a> {
        slot: ResolvedSlot,
        u: f32,
        opacity: f32,
        g: CoverSlotGeometry,
        track: Option<&'a Track>,
        url: Option<String>,
        image: Option<std::sync::Arc<RenderImage>>,
    }

    let mut prepared_slots: SmallVec<[PreparedSlot<'_>; 8]> = SmallVec::new();
    for src in render_sources {
        let offset = src.offset();
        let u = offset as f32 + pos_val;
        let g = slot_geometry(u, s, hero_col_w);
        let opacity = slot_display_opacity(g.opacity, u, show_outer);
        if opacity <= 0.01 {
            continue;
        }
        let (slot, track, raw_thumb) = match src {
            RenderSlotSource::Queue(slot) => {
                let track = if slot.is_ghost {
                    None
                } else {
                    slot.queue_index
                        .and_then(|idx| queue.items.get(idx))
                        .or((slot.offset == 0).then_some(current_track).flatten())
                };
                (slot, track, track.map(|t| t.thumbnail_url.as_str()))
            }
            RenderSlotSource::Departing { offset, raw_thumb } => (
                ResolvedSlot {
                    offset,
                    queue_index: None,
                    is_ghost: false,
                },
                None,
                Some(raw_thumb),
            ),
        };

        let bucket_px = slot_bucket_px(offset, s);
        let primary_url = raw_thumb
            .and_then(|raw| crate::http_client::sized_cover_url(raw, bucket_px, scale_factor));
        let mut image = primary_url
            .as_deref()
            .and_then(|u_str| app.load_cached_image(u_str, window, cx));
        let mut url = primary_url;

        if image.is_none()
            && let Some(raw) = raw_thumb
        {
            let fallback_px = if offset.abs() <= 1 {
                (s * 0.54).round()
            } else {
                s
            };
            if let Some(fb_url) =
                crate::http_client::sized_cover_url(raw, fallback_px, scale_factor)
                && url.as_deref() != Some(fb_url.as_str())
                && let Some(fb_img) = app.peek_cached_image(&fb_url, cx)
            {
                url = Some(fb_url);
                image = Some(fb_img);
            }
        }

        prepared_slots.push(PreparedSlot {
            slot,
            u,
            opacity,
            g,
            track,
            url,
            image,
        });
    }

    // Pre-warm entering edge covers at rest so linear transitions never fetch cold mid-slide.
    if pos_val.abs() <= 0.02
        && let Some(idx) = current_idx
    {
        let warm_px = if show_outer {
            slot_bucket_px(2, s)
        } else {
            slot_bucket_px(1, s)
        };
        for warm_slot in resolve_exit_slots(queue, idx, show_outer) {
            if let Some(track) = warm_slot.queue_index.and_then(|qi| queue.items.get(qi))
                && let Some(warm_url) =
                    crate::http_client::sized_cover_url(&track.thumbnail_url, warm_px, scale_factor)
            {
                let _ = app.load_cached_image(&warm_url, window, cx);
            }
        }
    }

    // Choose floor reflection image from whichever active slot is closest to center (u = 0).
    let reflection_url = prepared_slots
        .iter()
        .filter(|ps| !ps.slot.is_ghost && ps.url.is_some())
        .min_by(|a, b| {
            a.u.abs()
                .total_cmp(&b.u.abs())
                .then_with(|| b.image.is_some().cmp(&a.image.is_some()))
        })
        .and_then(|ps| ps.url.clone());

    let hero_frame_t = prepared_slots
        .iter()
        .filter(|ps| !ps.slot.is_ghost)
        .map(|ps| (1.0 - ps.u.abs()).clamp(0.0, 1.0))
        .fold(0.0f32, f32::max);
    let reflection_glow_mul = reflection_glow_multiplier(&waveform_frame, playing, reduce_motion);
    let climax_aura = climax_rim_aura_intensity(&waveform_frame, playing, reduce_motion);

    // 1. Hero shadows & colour rim light behind canvases.
    let hero_shadows = div()
        .absolute()
        .left(px(cx_mid - s * 0.5))
        .top(px(14.0 + hero_lift_y))
        .w(px(s))
        .h(px(s))
        .rounded(px(10.0))
        .shadow(hero_shadow_layers(
            p.dark,
            shadow_factor,
            hero_hover_t,
            luminous,
            p.accent,
            climax_aura,
            motes.rim_boost(),
        ));

    // 2. Floor hairline at y = 14 + S + 1.
    let hairline_y = 14.0 + s + 1.0;
    let hairline_w = (s * 1.65).min(hero_col_w - 16.0).max(s);
    let hairline_left = cx_mid - hairline_w * 0.5;
    let hairline_alpha = (0.10 + 0.10 * (reflection_glow_mul - 1.0)).clamp(0.10, 0.20);
    let floor_hairline = div()
        .absolute()
        .left(px(hairline_left))
        .top(px(hairline_y))
        .w(px(hairline_w))
        .h(px(1.0))
        .flex()
        .child(div().flex_1().h_full().bg(gradient(
            90.0,
            rgb(p.foreground).alpha(0.0).into(),
            rgb(p.foreground).alpha(hairline_alpha).into(),
        )))
        .child(div().flex_1().h_full().bg(gradient(
            90.0,
            rgb(p.foreground).alpha(hairline_alpha).into(),
            rgb(p.foreground).alpha(0.0).into(),
        )));

    // 3. Hero floor reflection: R/2 horizontal 2px rows below hero.
    let n_rows = (r / 2.0).floor().max(0.0) as usize;
    let reflection_container = reflection_url.as_ref().map(|url| {
        let mut row_container = div()
            .absolute()
            .left(px(cx_mid - s * 0.5))
            .top(px(14.0 + s + 2.0))
            .w(px(s))
            .h(px(r))
            .overflow_hidden();

        for i in 0..n_rows {
            let alpha = reflection_row_alpha_modulated(
                i,
                n_rows,
                p.dark,
                shadow_factor,
                reflection_glow_mul,
            );
            if alpha <= 0.002 {
                continue;
            }
            let src_top = -(s - 2.0 * (i + 1) as f32);
            row_container = row_container.child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(2.0 * i as f32))
                    .w(px(s))
                    .h(px(2.0))
                    .overflow_hidden()
                    .opacity(alpha)
                    .child(
                        img(url.clone())
                            .absolute()
                            .left_0()
                            .top(px(src_top))
                            .size(px(s))
                            .object_fit(ObjectFit::Cover),
                    ),
            );
        }
        row_container
    });

    // 4. Build far-to-near cover canvases and collect hit-target geometry for -2..=2.
    let mut slot_layers: Vec<AnyElement> = Vec::with_capacity(prepared_slots.len() * 2);
    let mut raw_hit_slots: SmallVec<[(isize, f32, f32); 5]> = SmallVec::new();

    struct InteractiveMeta<'a> {
        offset: isize,
        queue_index: Option<usize>,
        track: Option<&'a Track>,
        lift_y: f32,
        hit_h: f32,
    }
    let mut interactive_meta: SmallVec<[InteractiveMeta<'_>; 5]> = SmallVec::new();

    for ps in &prepared_slots {
        let u = ps.u;
        let opacity = ps.opacity;
        let g = ps.g;
        let offset = ps.slot.offset;
        let is_hovered = hovered_offset == Some(offset);
        let is_pressed = pressed_offset == Some(offset);
        let slot_hover_t = if is_hovered { hover_t } else { 0.0 };
        let slot_press_t = if is_pressed { press_t } else { 0.0 };

        let (slide_x, lift_y, h_scale, fog_mul) = if offset == 0 {
            (0.0, hero_lift_y, 1.0, 1.0)
        } else {
            let max_slide = if offset.abs() >= 2 { 6.0 } else { 10.0 };
            let max_lift = if offset.abs() >= 2 { -4.0 } else { -6.0 };
            let slide = u.signum() * max_slide * slot_hover_t;
            let lift = max_lift * slot_hover_t + 4.0 * slot_press_t;
            let scale = 1.0 + 0.03 * slot_hover_t;
            let fog = (1.0 - 0.45 * slot_hover_t + 0.08 * slot_press_t).max(0.1);
            (slide, lift, scale, fog)
        };

        let cover_cx = cx_mid + g.center_x + slide_x;
        let cover_left = cover_cx - g.width * 0.5;
        let h_outer = g.h_outer * h_scale;
        let h_inner = g.h_inner * h_scale;

        if ps.slot.is_ghost {
            let ghost = div()
                .absolute()
                .inset_0()
                .size_full()
                .opacity(opacity)
                .child(
                    canvas(
                        |bounds, _, _| bounds,
                        move |bounds, _, window, _| {
                            let x0 = f32::from(bounds.origin.x) + cover_left;
                            let x1 = x0 + g.width;
                            let yc = f32::from(bounds.origin.y) + y_c;
                            let (hl, hr) = if u < 0.0 {
                                (h_outer, h_inner)
                            } else {
                                (h_inner, h_outer)
                            };
                            let pts = [
                                point(px(x0), px(yc - hl * 0.5)),
                                point(px(x1), px(yc - hr * 0.5)),
                                point(px(x1), px(yc + hr * 0.5)),
                                point(px(x0), px(yc + hl * 0.5)),
                            ];
                            paint_quad_path(pts, rgb(p.well).alpha(0.25), window);
                            let border_c: Hsla = rgb(p.border).alpha(0.50).into();
                            paint_line_path(pts[0], pts[1], 1.0, border_c, window);
                            paint_line_path(pts[1], pts[2], 1.0, border_c, window);
                            paint_line_path(pts[2], pts[3], 1.0, border_c, window);
                            paint_line_path(pts[3], pts[0], 1.0, border_c, window);
                        },
                    )
                    .size_full(),
                )
                .into_any_element();
            slot_layers.push(ghost);
            continue;
        }

        if offset != 0 {
            let max_h = h_outer.max(h_inner);
            slot_layers.push(
                div()
                    .absolute()
                    .left(px(cover_left))
                    .top(px(y_c + lift_y + max_h * 0.5 - 2.0))
                    .w(px(g.width))
                    .h(px(2.0))
                    .opacity(opacity)
                    .shadow(vec![BoxShadow {
                        color: gpui::black().opacity(0.38),
                        offset: point(px(0.0), px(8.0)),
                        blur_radius: px(16.0),
                        spread_radius: px(-4.0),
                        inset: false,
                    }])
                    .into_any_element(),
            );
        }

        let slot_image = ps.image.clone();
        let sleeve = ps
            .track
            .filter(|_| ps.url.is_none())
            .map(|track| sleeve_seed(&track.id));
        let side_t = u.abs().clamp(0.0, 1.0);

        let cover_canvas = div()
            .absolute()
            .inset_0()
            .size_full()
            .opacity(opacity)
            .child(
                canvas(
                    |bounds, _, _| bounds,
                    move |bounds, _, window, _| {
                        let x0 = f32::from(bounds.origin.x) + cover_left;
                        let x1 = x0 + g.width;
                        let yc = f32::from(bounds.origin.y) + y_c + lift_y;
                        let (hl, hr) = if u < 0.0 {
                            (h_outer, h_inner)
                        } else if u > 0.0 {
                            (h_inner, h_outer)
                        } else {
                            (h_outer, h_outer)
                        };

                        if let Some(img) = &slot_image {
                            let fsize = img.size(0);
                            let fw = (fsize.width.0.max(1)) as f32;
                            let fh = (fsize.height.0.max(1)) as f32;
                            let aspect = (fw / fh).max(1.0);
                            let img_w = g.width * aspect;
                            let img_x = x0 - (img_w - g.width) * 0.5;

                            if (h_outer - h_inner).abs() < 0.5 {
                                let cover_bounds = Bounds::new(
                                    point(px(x0), px(yc - hl * 0.5)),
                                    size(px(g.width), px(hl)),
                                );
                                let img_bounds = Bounds::new(
                                    point(px(img_x), px(yc - hl * 0.5)),
                                    size(px(img_w), px(hl)),
                                );
                                let _ = window.paint_image(
                                    cover_bounds,
                                    img_bounds,
                                    Corners::all(px(10.0)),
                                    img.clone(),
                                    0,
                                    false,
                                );
                            } else {
                                let steps = (g.width / 2.0).ceil().max(1.0) as usize;
                                for j in 0..steps {
                                    let sx = x0 + (j as f32) * 2.0;
                                    let sw = (x1 - sx).clamp(0.5, 2.0);
                                    let t = (j as f32 + 0.5) / (steps as f32);
                                    let h = hl + (hr - hl) * t;
                                    let strip_bounds = Bounds::new(
                                        point(px(sx), px(yc - h * 0.5)),
                                        size(px(sw), px(h)),
                                    );
                                    let img_bounds = Bounds::new(
                                        point(px(img_x), px(yc - h * 0.5)),
                                        size(px(img_w), px(h)),
                                    );
                                    let _ = window.paint_image(
                                        strip_bounds,
                                        img_bounds,
                                        Corners::default(),
                                        img.clone(),
                                        0,
                                        false,
                                    );
                                }
                            }
                        } else if let Some(seed) = sleeve {
                            paint_sleeve(seed, x0, yc, g.width, [hl, hr], window);
                        } else {
                            let pts = [
                                point(px(x0), px(yc - hl * 0.5)),
                                point(px(x1), px(yc - hr * 0.5)),
                                point(px(x1), px(yc + hr * 0.5)),
                                point(px(x0), px(yc + hl * 0.5)),
                            ];
                            paint_quad_path(pts, rgb(p.well), window);
                        }

                        // 3D Edge Finish & Depth Fog weighted smoothly by side_t.
                        let tl = point(px(x0), px(yc - hl * 0.5));
                        let tr = point(px(x1), px(yc - hr * 0.5));
                        let br = point(px(x1), px(yc + hr * 0.5));
                        let bl = point(px(x0), px(yc + hl * 0.5));

                        if side_t > 0.01 && (h_outer - h_inner).abs() >= 0.5 {
                            let (fog_l, fog_r) = if u < 0.0 {
                                (
                                    g.fog_outer * fog_mul * side_t,
                                    g.fog_inner * fog_mul * side_t,
                                )
                            } else {
                                (
                                    g.fog_inner * fog_mul * side_t,
                                    g.fog_outer * fog_mul * side_t,
                                )
                            };
                            paint_quad_path(
                                [tl, tr, br, bl],
                                gradient(
                                    90.0,
                                    rgb(p.canvas).alpha(fog_l.clamp(0.0, 0.95)).into(),
                                    rgb(p.canvas).alpha(fog_r.clamp(0.0, 0.95)).into(),
                                ),
                                window,
                            );

                            // 28px hero-cast shadow on +/-1 inner edge.
                            if u.abs() <= 1.5 {
                                let cast_a = (if p.dark { 0.42 } else { 0.22 }) * side_t;
                                let band = 28.0_f32.min(g.width);
                                if u < 0.0 {
                                    let t_band = ((g.width - band) / g.width).clamp(0.0, 1.0);
                                    let h_band = hl + (hr - hl) * t_band;
                                    let b_tl = point(px(x1 - band), px(yc - h_band * 0.5));
                                    let b_bl = point(px(x1 - band), px(yc + h_band * 0.5));
                                    paint_quad_path(
                                        [b_tl, tr, br, b_bl],
                                        gradient(
                                            90.0,
                                            gpui::black().opacity(0.0),
                                            gpui::black().opacity(cast_a),
                                        ),
                                        window,
                                    );
                                } else {
                                    let t_band = (band / g.width).clamp(0.0, 1.0);
                                    let h_band = hl + (hr - hl) * t_band;
                                    let b_tr = point(px(x0 + band), px(yc - h_band * 0.5));
                                    let b_br = point(px(x0 + band), px(yc + h_band * 0.5));
                                    paint_quad_path(
                                        [tl, b_tr, b_br, bl],
                                        gradient(
                                            90.0,
                                            gpui::black().opacity(cast_a),
                                            gpui::black().opacity(0.0),
                                        ),
                                        window,
                                    );
                                }
                            }

                            // 3px outer spine glint.
                            let spine_w = 3.0_f32.min(g.width);
                            let (s_top, s_bot) = if p.dark {
                                (0.26 * side_t, 0.04 * side_t)
                            } else {
                                (0.55 * side_t, 0.10 * side_t)
                            };
                            let spine_grad = gradient(
                                180.0,
                                gpui::white().opacity(s_top),
                                gpui::white().opacity(s_bot),
                            );
                            if u < 0.0 {
                                let t_s = (spine_w / g.width).clamp(0.0, 1.0);
                                let h_s = hl + (hr - hl) * t_s;
                                paint_quad_path(
                                    [
                                        tl,
                                        point(px(x0 + spine_w), px(yc - h_s * 0.5)),
                                        point(px(x0 + spine_w), px(yc + h_s * 0.5)),
                                        bl,
                                    ],
                                    spine_grad,
                                    window,
                                );
                            } else {
                                let t_s = ((g.width - spine_w) / g.width).clamp(0.0, 1.0);
                                let h_s = hl + (hr - hl) * t_s;
                                paint_quad_path(
                                    [
                                        point(px(x1 - spine_w), px(yc - h_s * 0.5)),
                                        tr,
                                        br,
                                        point(px(x1 - spine_w), px(yc + h_s * 0.5)),
                                    ],
                                    spine_grad,
                                    window,
                                );
                            }

                            // 1px top highlight & 1px bottom bevel shadow.
                            let top_a = (if p.dark { 0.18 } else { 0.55 }) * side_t;
                            let bot_a = (if p.dark { 0.40 } else { 0.16 }) * side_t;
                            paint_line_path(tl, tr, 1.0, gpui::white().opacity(top_a), window);
                            paint_line_path(bl, br, 1.0, gpui::black().opacity(bot_a), window);
                        } else if side_t < 0.25 {
                            let inner_a = 0.10 * (1.0 - side_t * 4.0).clamp(0.0, 1.0);
                            paint_line_path(
                                point(px(x0 + 8.0), px(yc - hl * 0.5 + 1.0)),
                                point(px(x1 - 8.0), px(yc - hr * 0.5 + 1.0)),
                                1.0,
                                gpui::white().opacity(inner_a),
                                window,
                            );
                        }
                    },
                )
                .size_full(),
            );
        slot_layers.push(cover_canvas.into_any_element());

        if offset.abs() <= max_rest_offset {
            raw_hit_slots.push((offset, cover_left, g.width));
            interactive_meta.push(InteractiveMeta {
                offset,
                queue_index: ps.slot.queue_index,
                track: ps.track,
                lift_y,
                hit_h: h_outer.max(h_inner),
            });
        }
    }

    // Rounded hero frame overlay (replaces square 4-line stroke).
    let hero_frame_overlay = (hero_frame_t > 0.01).then(|| {
        div()
            .absolute()
            .left(px(cx_mid - s * 0.5))
            .top(px(14.0 + hero_lift_y))
            .w(px(s))
            .h(px(s))
            .rounded(px(10.0))
            .border_1()
            .border_color(luminous.opacity(HERO_FRAME_ALPHA * hero_frame_t))
            .children(super::cover_sparks::paint(
                super::cover_sparks::Layout::Stage,
                waveform_frame.position_ms,
                if pos_frac < 0.001 {
                    (motes.rim_boost() * 1.55).min(1.0)
                } else {
                    0.0
                },
                &p,
            ))
    });

    // Motes sit above every cover but never inside the hero's column, so neighbours cannot hide them.
    let mote_presence = motes::presence(pos_frac);
    let mote_layer = MoteLayout::new(hero_col_w, container_h, s, 14.0)
        .filter(|_| mote_presence > 0.0 && !motes.is_idle())
        .map(|layout| {
            let look = MoteLook::new(luminous, rgb(p.accent), p.dark);
            div().absolute().inset_0().size_full().child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        motes::paint(window, bounds.origin, &motes, &layout, &look, mote_presence);
                    },
                )
                .size_full(),
            )
        });

    // Compute pairwise-disjoint hit rects for -2..=2.
    let hit_rects = compute_slot_hit_rects(&raw_hit_slots, cx_mid, s * 0.5);
    let mut hit_targets: Vec<AnyElement> = Vec::with_capacity(hit_rects.len());
    let mut hovered_badge: Option<AnyElement> = None;

    for (slot_offset, hit_x, hit_w) in hit_rects {
        let Some(meta) = interactive_meta.iter().find(|m| m.offset == slot_offset) else {
            continue;
        };
        let is_hero = slot_offset == 0;
        let is_hovered = hovered_offset == Some(slot_offset);
        let jump_idx = meta.queue_index;
        let state_for_hover = state_entity.clone();
        let state_for_down = state_entity.clone();
        let state_for_click = state_entity.clone();
        let state_for_err = state_entity.clone();

        let mut hit = div()
            .id(hit_target_id(slot_offset))
            .absolute()
            .left(px(hit_x))
            .top(px(y_c + meta.lift_y - meta.hit_h * 0.5))
            .w(px(hit_w))
            .h(px(meta.hit_h))
            .cursor_pointer()
            .on_hover(move |hovered, _, cx| {
                state_for_hover.update(cx, |st, state_cx| {
                    let mut changed = false;
                    if *hovered {
                        if st.hovered_offset != Some(slot_offset) {
                            st.hovered_offset = Some(slot_offset);
                            changed = true;
                        }
                        if (st.hover_phase.target - 1.0).abs() > f32::EPSILON {
                            st.hover_phase.set_target(1.0);
                            changed = true;
                        }
                    } else if st.hovered_offset == Some(slot_offset) {
                        st.hovered_offset = None;
                        st.hover_phase.set_target(0.0);
                        st.pressed_offset = None;
                        st.press_phase.set_target(0.0);
                        changed = true;
                    }
                    if changed {
                        state_cx.notify();
                    }
                });
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                state_for_down.update(cx, |st, state_cx| {
                    st.pressed_offset = Some(slot_offset);
                    st.press_phase.set_target(1.0);
                    state_cx.notify();
                });
            })
            .on_click(cx.listener(move |app, _, _, cx| {
                state_for_click.update(cx, |st, state_cx| {
                    st.pressed_offset = None;
                    st.press_phase.set_target(0.0);
                    if slot_offset != 0
                        && let Some(target_idx) = jump_idx
                    {
                        st.pending_jump = Some((target_idx, slot_offset, Instant::now()));
                        st.pos.set_target(-(slot_offset as f32));
                    }
                    state_cx.notify();
                });
                if slot_offset == 0 {
                    app.playback(PlaybackCommand::Toggle, cx);
                } else if let Some(target_idx) = jump_idx {
                    app.store.cover_flow_animating = true;
                    cx.notify();
                    let err_entity = state_for_err.clone();
                    app.playback_with_err(
                        PlaybackCommand::JumpQueue(target_idx, queue_revision),
                        move |_app, cx| {
                            err_entity.update(cx, |st, _| {
                                st.pending_jump = None;
                                st.pos.set_target(0.0);
                            });
                        },
                        cx,
                    );
                }
            }));

        if !is_hero && is_hovered && hover_t > 0.02 {
            hit = hit.flex().items_center().justify_center().child(
                div()
                    .w(px(30.0))
                    .h(px(30.0))
                    .rounded_full()
                    .bg(rgb(p.accent))
                    .opacity(hover_t)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        icon(IconName::Play)
                            .size(px(13.0))
                            .text_color(rgb(p.on_accent)),
                    ),
            );
        }

        hit_targets.push(hit.into_any_element());

        if !is_hero
            && is_hovered
            && hover_t > 0.02
            && let Some(track) = meta.track
        {
            let kicker = match slot_offset {
                1 => app.store.t("Next", "次"),
                2 => app.store.t("Later", "その次"),
                -1 => app.store.t("Previous", "前"),
                _ => app.store.t("Earlier", "2つ前"),
            };
            let max_badge_w = 240.0_f32.min(0.56 * hero_col_w).max(120.0);
            let pill_top = y_c + 0.42 * s + 12.0 + 4.0 * (1.0 - hover_t);
            let mut badge = div()
                .absolute()
                .top(px(pill_top))
                .h(px(24.0))
                .max_w(px(max_badge_w))
                .px(px(10.0))
                .rounded_full()
                .bg(rgb(p.elevated).alpha(0.96))
                .border_1()
                .border_color(rgb(p.border_strong))
                .opacity(hover_t)
                .shadow(vec![BoxShadow {
                    color: gpui::black().opacity(0.30),
                    offset: point(px(0.0), px(6.0)),
                    blur_radius: px(16.0),
                    spread_radius: px(0.0),
                    inset: false,
                }])
                .flex()
                .items_center()
                .gap(px(5.0))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.0))
                        .font_semibold()
                        .text_color(rgb(p.accent))
                        .child(kicker),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.0))
                        .text_color(rgb(p.muted_text))
                        .child("·"),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.0))
                        .font_medium()
                        .text_color(rgb(p.foreground))
                        .child(track.title.clone()),
                );
            if slot_offset < 0 {
                badge = badge.left(px(4.0));
            } else {
                badge = badge.right(px(4.0));
            }
            hovered_badge = Some(badge.into_any_element());
        }
    }

    let prev_idx = interactive_meta
        .iter()
        .find(|m| m.offset == -1)
        .and_then(|m| m.queue_index);
    let next_idx = interactive_meta
        .iter()
        .find(|m| m.offset == 1)
        .and_then(|m| m.queue_index);

    // Subtle slot counter & prev/next controls when queue has multiple tracks.
    let queue_nav = nav_label.map(|counter_label| {
        let state_prev = state_entity.clone();
        let state_prev_err = state_entity.clone();
        let state_next = state_entity.clone();
        let state_next_err = state_entity.clone();
        div()
            .absolute()
            .right(px(6.0))
            .bottom(px(0.0))
            .flex()
            .items_center()
            .gap(px(4.0))
            .px(px(6.0))
            .h(px(20.0))
            .rounded(px(crate::components::parts::corners(&p).thumb))
            .bg(rgb(p.elevated).alpha(0.72))
            .border_1()
            .border_color(rgb(p.border).alpha(0.70))
            .when_some(prev_idx, |row, target| {
                row.child(
                    div()
                        .id("cf-prev-btn")
                        .cursor_pointer()
                        .px(px(2.0))
                        .text_color(rgb(p.secondary_text))
                        .hover(|s| s.text_color(rgb(p.foreground)))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            state_prev.update(cx, |st, state_cx| {
                                st.pending_jump = Some((target, -1, Instant::now()));
                                st.pos.set_target(1.0);
                                state_cx.notify();
                            });
                            app.store.cover_flow_animating = true;
                            cx.notify();
                            let err_entity = state_prev_err.clone();
                            app.playback_with_err(
                                PlaybackCommand::JumpQueue(target, queue_revision),
                                move |_app, cx| {
                                    err_entity.update(cx, |st, _| {
                                        st.pending_jump = None;
                                        st.pos.set_target(0.0);
                                    });
                                },
                                cx,
                            );
                        }))
                        .child(icon(IconName::SkipBack).size(px(11.0))),
                )
            })
            .child(
                div()
                    .text_size(px(12.0))
                    .font_medium()
                    .text_color(rgb(p.muted_text))
                    .child(counter_label),
            )
            .when_some(next_idx, |row, target| {
                row.child(
                    div()
                        .id("cf-next-btn")
                        .cursor_pointer()
                        .px(px(2.0))
                        .text_color(rgb(p.secondary_text))
                        .hover(|s| s.text_color(rgb(p.foreground)))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            state_next.update(cx, |st, state_cx| {
                                st.pending_jump = Some((target, 1, Instant::now()));
                                st.pos.set_target(-1.0);
                                state_cx.notify();
                            });
                            app.store.cover_flow_animating = true;
                            cx.notify();
                            let err_entity = state_next_err.clone();
                            app.playback_with_err(
                                PlaybackCommand::JumpQueue(target, queue_revision),
                                move |_app, cx| {
                                    err_entity.update(cx, |st, _| {
                                        st.pending_jump = None;
                                        st.pos.set_target(0.0);
                                    });
                                },
                                cx,
                            );
                        }))
                        .child(icon(IconName::SkipForward).size(px(11.0))),
                )
            })
    });

    div()
        .id("cover-flow-carousel")
        .relative()
        .flex_none()
        .w(px(hero_col_w))
        .h(px(container_h))
        .child(hero_shadows)
        .child(floor_hairline)
        .when_some(reflection_container, |el, refl| el.child(refl))
        .children(slot_layers)
        .when_some(
            visualizer.surround(hero_col_w, s, 14.0 + hero_lift_y, mote_presence),
            |el, layer| el.child(layer),
        )
        .when_some(mote_layer, |el, layer| el.child(layer))
        .when_some(hero_frame_overlay, |el, frame| el.child(frame))
        .children(hit_targets)
        .when_some(hovered_badge, |el, badge| el.child(badge))
        .when_some(queue_nav, |el, nav| el.child(nav))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rytm_core::MediaSource;
    use std::time::Duration;

    #[test]
    fn cover_and_reflection_leave_room_for_controls_when_queue_closes() {
        for (height, transport) in [(674., false), (570., false), (700., true)] {
            let edge = cover_edge(534., height, false, transport);
            let occupied = edge + (0.2 * edge).round() + 384. + if transport { 56. } else { 0. };
            assert!(occupied <= height);
        }
        assert_eq!(cover_edge(534., 1000., false, false), 416.);
        assert_eq!(cover_edge(544., 1200., false, false), 420.);
        assert_eq!(cover_edge(534., 390., false, false), 150.);
    }

    fn sample_track(id: &str) -> Track {
        Track {
            id: id.to_string(),
            title: format!("Track {id}"),
            artist: "Artist".to_string(),
            artist_id: None,
            artists: Vec::new(),
            album: None,
            album_id: None,
            duration_ms: 180_000,
            thumbnail_url: String::new(),
            is_explicit: false,
            is_liked: false,
            is_cached: false,
            source: MediaSource::YouTubeMusic,
            local_path: None,
        }
    }

    fn sample_queue(
        count: usize,
        current_index: Option<usize>,
        repeat: RepeatMode,
        shuffle: bool,
    ) -> QueueState {
        QueueState {
            revision: 0,
            items: (0..count).map(|i| sample_track(&format!("t{i}"))).collect(),
            current_index,
            shuffle,
            repeat,
            ..QueueState::default()
        }
    }

    #[test]
    fn linear_neighbors_include_ghosts_at_edges_and_single_track_queue() {
        let q = sample_queue(4, Some(0), RepeatMode::Off, false);
        let slots = resolve_neighbor_slots(&q, 0, None, None, None, None, true);
        assert!(slots.contains(&ResolvedSlot {
            offset: -1,
            queue_index: None,
            is_ghost: true,
        }));
        assert!(slots.contains(&ResolvedSlot {
            offset: 1,
            queue_index: Some(1),
            is_ghost: false,
        }));
        assert!(slots.contains(&ResolvedSlot {
            offset: 2,
            queue_index: Some(2),
            is_ghost: false,
        }));
        assert!(!slots.iter().any(|s| s.offset == -2));

        // 1-track queue with prev/next ids matching current track must render ghosts, never self.
        let single = sample_queue(1, Some(0), RepeatMode::Off, false);
        let single_slots =
            resolve_neighbor_slots(&single, 0, Some("t0"), Some("t0"), Some(0), Some(0), true);
        assert!(single_slots.contains(&ResolvedSlot {
            offset: -1,
            queue_index: None,
            is_ghost: true,
        }));
        assert!(single_slots.contains(&ResolvedSlot {
            offset: 1,
            queue_index: None,
            is_ghost: true,
        }));
    }

    #[test]
    fn wrap_around_neighbors_with_repeat_all() {
        let q = sample_queue(5, Some(0), RepeatMode::All, false);
        let slots = resolve_neighbor_slots(&q, 0, None, None, None, None, true);
        assert!(slots.contains(&ResolvedSlot {
            offset: -1,
            queue_index: Some(4),
            is_ghost: false,
        }));
        assert!(slots.contains(&ResolvedSlot {
            offset: -2,
            queue_index: Some(3),
            is_ghost: false,
        }));
        assert!(slots.contains(&ResolvedSlot {
            offset: 1,
            queue_index: Some(1),
            is_ghost: false,
        }));
        assert!(slots.contains(&ResolvedSlot {
            offset: 2,
            queue_index: Some(2),
            is_ghost: false,
        }));
    }

    #[test]
    fn shuffle_or_narrow_hides_outer_slots_and_uses_shuffle_prev_and_next() {
        let q = sample_queue(6, Some(4), RepeatMode::Off, true);
        // After advancing in shuffle from t1 -> t4 with next t2, neither matches linear neighbors 3 / 5.
        let slots = resolve_neighbor_slots(&q, 4, Some("t1"), Some("t2"), None, None, false);
        assert!(!slots.iter().any(|s| s.offset.abs() >= 2));
        assert!(slots.contains(&ResolvedSlot {
            offset: 1,
            queue_index: Some(2),
            is_ghost: false,
        }));
        assert!(slots.contains(&ResolvedSlot {
            offset: -1,
            queue_index: Some(1),
            is_ghost: false,
        }));

        // Missing shuffle prev/next render as ghost sleeves instead of falling back to linear indices.
        let missing = resolve_neighbor_slots(&q, 4, None, None, None, None, false);
        assert!(missing.contains(&ResolvedSlot {
            offset: -1,
            queue_index: None,
            is_ghost: true,
        }));
        assert!(missing.contains(&ResolvedSlot {
            offset: 1,
            queue_index: None,
            is_ghost: true,
        }));
    }

    #[test]
    fn shuffle_duplicate_track_ids_prefer_published_queue_indices() {
        let mut q = sample_queue(0, Some(3), RepeatMode::Off, true);
        q.items = ["dup", "a", "dup", "cur", "b", "dup"]
            .into_iter()
            .map(sample_track)
            .collect();

        let slots =
            resolve_neighbor_slots(&q, 3, Some("dup"), Some("dup"), Some(2), Some(5), false);
        assert!(slots.contains(&ResolvedSlot {
            offset: -1,
            queue_index: Some(2),
            is_ghost: false,
        }));
        assert!(slots.contains(&ResolvedSlot {
            offset: 1,
            queue_index: Some(5),
            is_ghost: false,
        }));
    }

    #[test]
    fn linear_neighbors_prefer_positional_index_when_queue_has_duplicate_ids() {
        let mut q = sample_queue(0, Some(6), RepeatMode::Off, false);
        q.items = ["t1", "t2", "t3", "t4", "t5", "t2", "t6"]
            .into_iter()
            .map(sample_track)
            .collect();

        // At index 6, -1 must resolve to positional index 5 ("t2"), not first occurrence index 1.
        let from_6 = resolve_neighbor_slots(&q, 6, Some("t2"), None, None, None, false);
        assert!(from_6.contains(&ResolvedSlot {
            offset: -1,
            queue_index: Some(5),
            is_ghost: false,
        }));

        // At index 4, +1 must resolve to positional index 5 ("t2"), not first occurrence index 1.
        q.current_index = Some(4);
        let from_4 = resolve_neighbor_slots(&q, 4, Some("t4"), Some("t2"), None, None, false);
        assert!(from_4.contains(&ResolvedSlot {
            offset: 1,
            queue_index: Some(5),
            is_ghost: false,
        }));
    }

    #[test]
    fn current_index_falls_back_to_track_id() {
        let q = sample_queue(3, None, RepeatMode::Off, false);
        let t = sample_track("t2");
        assert_eq!(resolve_current_queue_index(&q, Some(&t)), Some(2));
    }

    #[test]
    fn hit_rects_are_pairwise_disjoint_across_hero_widths() {
        for hero_col_w in [338.0_f32, 448.0, 534.0, 544.0, 680.0] {
            let s = cover_edge(hero_col_w, 1300.0, false, false);
            let cx_mid = hero_col_w * 0.5;
            let raw: Vec<(isize, f32, f32)> = [-2isize, -1, 0, 1, 2]
                .into_iter()
                .map(|off| {
                    let g = slot_geometry(off as f32, s, hero_col_w);
                    assert!(g.center_x.abs() + g.width * 0.5 <= cx_mid);
                    (off, cx_mid + g.center_x - g.width * 0.5, g.width)
                })
                .collect();
            let rects = compute_slot_hit_rects(&raw, cx_mid, s * 0.5);
            assert_eq!(rects.len(), 5);
            for i in 0..rects.len() {
                let (off_a, x_a, w_a) = rects[i];
                if off_a != 0 {
                    assert!(w_a >= 8.0);
                }
                for &(off_b, x_b, w_b) in &rects[(i + 1)..] {
                    let disjoint = x_a + w_a <= x_b + 1e-4 || x_b + w_b <= x_a + 1e-4;
                    assert!(
                        disjoint,
                        "rects overlap for w={hero_col_w}: {off_a}=[{x_a}, {}] vs {off_b}=[{x_b}, {}]",
                        x_a + w_a,
                        x_b + w_b
                    );
                }
            }
        }
    }

    #[test]
    fn reconcile_track_change_handles_mount_click_wrap_shuffle_error_and_standalone() {
        let t0 = Instant::now();
        let mut st = CoverFlowState::new(false);

        // First mount snaps settled at 0.0.
        reconcile_track_change(
            &mut st,
            Some((Some(0), "a".into())),
            Some("a"),
            Some(0),
            true,
            false,
            t0,
        );
        assert!(st.mounted);
        assert_eq!(st.pos.value, 0.0);
        assert_eq!(st.pos.target, 0.0);
        assert!(st.pos.is_settled());

        // Click +1 slides smoothly from optimistic target -1.0 -> shifted +1.0 -> 0.0.
        st.prev_slots = vec![
            (0, "a".into(), "u_a".into()),
            (1, "b".into(), "u_b".into()),
            (2, "c".into(), "u_c".into()),
        ];
        st.pending_jump = Some((1, 1, t0));
        st.pos.set_target(-1.0);
        st.pos.step(0.05);
        let mid_val = st.pos.value;
        assert!(mid_val < 0.0);
        reconcile_track_change(
            &mut st,
            Some((Some(1), "b".into())),
            Some("b"),
            Some(1),
            true,
            false,
            t0 + Duration::from_millis(50),
        );
        assert!((st.pos.value - (mid_val + 1.0)).abs() < 1e-5);
        assert_eq!(st.pos.target, 0.0);
        assert!(st.pending_jump.is_none());

        // Queue edit ahead of playing track (index shift only) never triggers a spurious slide.
        st.pos.value = 0.0;
        st.pos.target = 0.0;
        st.pos.velocity = 0.0;
        st.pos.settled = true;
        reconcile_track_change(
            &mut st,
            Some((Some(0), "b".into())),
            Some("b"),
            Some(0),
            true,
            false,
            t0 + Duration::from_millis(75),
        );
        assert_eq!(st.pos.value, 0.0);
        assert!(st.pos.is_settled());

        // Repeat-all wrap (N-1 -> 0) matched in prev_slots at +1 slides forward cleanly.
        st.pos.value = 0.0;
        st.track_key = Some((Some(4), "e".into()));
        st.prev_slots = vec![
            (-1, "d".into(), "u_d".into()),
            (0, "e".into(), "u_e".into()),
            (1, "a".into(), "u_a".into()),
        ];
        reconcile_track_change(
            &mut st,
            Some((Some(0), "a".into())),
            Some("a"),
            Some(0),
            true,
            false,
            t0 + Duration::from_millis(100),
        );
        assert_eq!(st.pos.value, 1.0);
        assert_eq!(st.pos.target, 0.0);

        // Duplicate track in both -1 and +1 prefers +1 (forward) on natural advance.
        st.pos.value = 0.0;
        st.track_key = Some((Some(1), "b".into()));
        st.prev_slots = vec![
            (-1, "a".into(), "u_a".into()),
            (0, "b".into(), "u_b".into()),
            (1, "a".into(), "u_a".into()),
        ];
        reconcile_track_change(
            &mut st,
            Some((Some(2), "a".into())),
            Some("a"),
            Some(2),
            false,
            false,
            t0 + Duration::from_millis(125),
        );
        assert_eq!(st.pos.value, 1.0);
        assert_eq!(st.departing_cover, Some((-2, "u_a".into())));

        // Shuffle next_track_id matched at +1 slides forward cleanly.
        st.pos.value = 0.0;
        st.prev_slots = vec![
            (-1, "p".into(), "u_p".into()),
            (0, "a".into(), "u_a".into()),
            (1, "z".into(), "u_z".into()),
        ];
        reconcile_track_change(
            &mut st,
            Some((Some(9), "z".into())),
            Some("z"),
            Some(9),
            false,
            false,
            t0 + Duration::from_millis(150),
        );
        assert_eq!(st.pos.value, 1.0);
        assert_eq!(st.pos.target, 0.0);
        assert_eq!(st.departing_cover, Some((-2, "u_p".into())));

        // Timeout or error rolls back target to 0.0.
        st.pending_jump = Some((2, 1, t0));
        st.pos.set_target(-1.0);
        reconcile_track_change(
            &mut st,
            Some((Some(9), "z".into())),
            Some("z"),
            Some(9),
            true,
            true,
            t0 + Duration::from_millis(200),
        );
        assert!(st.pending_jump.is_none());
        assert_eq!(st.pos.target, 0.0);

        // Standalone track (current_idx == None) stays isolated.
        reconcile_track_change(
            &mut st,
            Some((None, "solo".into())),
            Some("solo"),
            None,
            true,
            false,
            t0 + Duration::from_millis(250),
        );
        assert_eq!(st.track_key, Some((None, "solo".into())));
        assert_eq!(st.pos.target, 0.0);
    }

    #[test]
    fn exit_slots_opacity_ramp_and_hero_buckets_prevent_pops_and_cold_blanks() {
        let q = sample_queue(8, Some(3), RepeatMode::All, false);
        assert_eq!(
            resolve_exit_slots(&q, 3, false)
                .into_iter()
                .map(|s| s.offset)
                .collect::<Vec<_>>(),
            vec![-2, 2]
        );
        assert_eq!(
            resolve_exit_slots(&q, 3, true)
                .into_iter()
                .map(|s| s.offset)
                .collect::<Vec<_>>(),
            vec![-3, 3]
        );
        let q_shuf = sample_queue(8, Some(3), RepeatMode::All, true);
        assert!(resolve_exit_slots(&q_shuf, 3, false).is_empty());

        assert_eq!(slot_display_opacity(1.0, 1.0, false), 1.0);
        assert!((slot_display_opacity(1.0, 1.5, false) - 0.5).abs() < 1e-5);
        assert_eq!(slot_display_opacity(1.0, 2.0, false), 0.0);
        assert_eq!(slot_display_opacity(1.0, -2.5, false), 0.0);

        assert_eq!(slot_bucket_px(0, 250.0), 250.0);
        assert_eq!(slot_bucket_px(1, 250.0), 250.0);
        assert_eq!(slot_bucket_px(-1, 250.0), 250.0);
        assert_eq!(slot_bucket_px(2, 250.0), 135.0);

        // +2 jump in 5-slot mode promotes -1 to departing exit slot -3 (departing_src = -3 + 2 = -1).
        let t0 = Instant::now();
        let mut st = CoverFlowState::new(false);
        st.mounted = true;
        st.track_key = Some((Some(2), "c".into()));
        st.prev_slots = vec![
            (-2, "a".into(), "u_a".into()),
            (-1, "b".into(), "u_b".into()),
            (0, "c".into(), "u_c".into()),
            (1, "d".into(), "u_d".into()),
            (2, "e".into(), "u_e".into()),
        ];
        st.pending_jump = Some((4, 2, t0));
        reconcile_track_change(
            &mut st,
            Some((Some(4), "e".into())),
            Some("e"),
            Some(4),
            true,
            false,
            t0 + Duration::from_millis(20),
        );
        assert_eq!(st.pos.value, 2.0);
        assert_eq!(st.departing_cover, Some((-3, "u_b".into())));
    }

    #[test]
    fn reflection_alpha_decays_monotonically_and_scales_with_theme() {
        let dark_0 = reflection_row_alpha(0, 10, true, 1.0);
        let dark_5 = reflection_row_alpha(5, 10, true, 1.0);
        let dark_9 = reflection_row_alpha(9, 10, true, 1.0);
        let light_0 = reflection_row_alpha(0, 10, false, 1.0);
        assert!((dark_0 - 0.34).abs() < 1e-5);
        assert!((light_0 - 0.16).abs() < 1e-5);
        assert!(dark_0 > dark_5 && dark_5 > dark_9 && dark_9 > 0.0);
        assert_eq!(reflection_row_alpha(0, 10, true, 0.0), 0.0);
    }

    #[test]
    fn repeat_one_with_duplicate_track_ids_uses_positional_neighbors_in_linear_and_ghosts_in_shuffle()
     {
        let dup_queue = |shuffle: bool| QueueState {
            revision: 0,
            items: vec![
                sample_track("t0"),
                sample_track("dup"),
                sample_track("t2"),
                sample_track("dup"),
            ],
            current_index: Some(1),
            repeat: RepeatMode::One,
            shuffle,
            ..QueueState::default()
        };

        // Linear mode: RepeatMode::One points prev/next to current_idx (1) with id "dup".
        // Should resolve positional neighbors (0 and 2), NOT jump to duplicate at index 3.
        let linear = resolve_neighbor_slots(
            &dup_queue(false),
            1,
            Some("dup"),
            Some("dup"),
            Some(1),
            Some(1),
            false,
        );
        assert_eq!(
            linear,
            vec![
                ResolvedSlot {
                    offset: -1,
                    queue_index: Some(0),
                    is_ghost: false,
                },
                ResolvedSlot {
                    offset: 1,
                    queue_index: Some(2),
                    is_ghost: false,
                },
                ResolvedSlot {
                    offset: 0,
                    queue_index: Some(1),
                    is_ghost: false,
                },
            ]
        );

        // Shuffle mode: RepeatMode::One points prev/next to current_idx (1) with id "dup".
        // Should render ghost slots (queue_index: None), NOT jump to duplicate at index 3.
        let shuffle = resolve_neighbor_slots(
            &dup_queue(true),
            1,
            Some("dup"),
            Some("dup"),
            Some(1),
            Some(1),
            false,
        );
        assert_eq!(
            shuffle,
            vec![
                ResolvedSlot {
                    offset: -1,
                    queue_index: None,
                    is_ghost: true,
                },
                ResolvedSlot {
                    offset: 1,
                    queue_index: None,
                    is_ghost: true,
                },
                ResolvedSlot {
                    offset: 0,
                    queue_index: Some(1),
                    is_ghost: false,
                },
            ]
        );
    }

    #[test]
    fn hero_shadow_geometry_ignores_sound_and_only_the_colour_light_answers() {
        let luminous: Hsla = rgb(0x4c8fe5).into();
        let layers =
            |aura: f32, rim: f32| hero_shadow_layers(true, 1.0, 0.0, luminous, 0xe5a94c, aura, rim);
        let geometry = |l: &BoxShadow| (l.offset, l.blur_radius, l.spread_radius, l.inset);

        let quiet = layers(0.0, 0.0);
        assert_eq!(quiet.len(), 3);
        for (aura, rim) in [(0.0, 1.0), (0.2, 0.0), (0.6, 0.5), (1.0, 1.0)] {
            let loud = layers(aura, rim);
            for (a, b) in quiet.iter().zip(&loud) {
                assert_eq!(geometry(a), geometry(b), "aura {aura} rim {rim}");
            }
        }
        let full = layers(1.0, 1.0);
        let weak = layers(0.2, 0.0);
        assert_eq!((full.len(), weak.len()), (5, 5));
        for (a, b) in full[3..].iter().zip(&weak[3..]) {
            assert_eq!(geometry(a), geometry(b));
            assert!(a.color.a > b.color.a);
        }

        let rim_alpha = |rim| layers(0.0, rim)[2].color.a;
        assert!(rim_alpha(1.0) > rim_alpha(0.5) && rim_alpha(0.5) > rim_alpha(0.0));
        assert!(
            (rim_alpha(0.0) - 0.16).abs() < 1e-5,
            "idle glow keeps its old strength"
        );

        let hovered = hero_shadow_layers(true, 1.0, 1.0, luminous, 0xe5a94c, 0.0, 0.0);
        assert!(
            hovered[0].blur_radius > quiet[0].blur_radius,
            "hover still lifts the shadow"
        );
        let sliding = hero_shadow_layers(true, 0.0, 0.0, luminous, 0xe5a94c, 1.0, 1.0);
        assert!(
            sliding.iter().all(|l| l.color.a == 0.0),
            "no glow while the hero slides"
        );
    }

    #[test]
    fn silent_tempo_grid_never_relights_the_hero_cover() {
        let mut field = MoteField::new();
        let mut frame = WaveformFrameSample {
            fx_mode: WaveformFxMode::Dynamic,
            is_climax: true,
            energy: 1.0 / 255.0,
            beat_pulse: 1.0,
            drop_impact: 1.0,
            ..Default::default()
        };
        for tick in 0..90 {
            frame.position_ms = 10_000 + tick * 17;
            frame.beat_serial = 20 + tick / 30;
            field.step(&frame, true, false, tick == 0, 0.017);
            assert!(field.is_idle());
            assert_eq!(field.rim_boost(), 0.0);
            assert_eq!(climax_rim_aura_intensity(&frame, true, false), 0.0);
            assert_eq!(reflection_glow_multiplier(&frame, true, false), 1.0);
        }
        frame.beat_serial += 1;
        frame.bass = 0.75;
        field.step(&frame, true, false, false, 0.017);
        assert!(field.rim_boost() > 0.0);
    }

    #[test]
    fn reflection_glow_and_climax_aura_respect_fx_modes_and_monotonic_decay() {
        let mut frame = WaveformFrameSample {
            bass: 0.9,
            energy: 0.8,
            drop_impact: 0.6,
            is_climax: true,
            fx_mode: WaveformFxMode::Dynamic,
            ..Default::default()
        };

        let dyn_mul = reflection_glow_multiplier(&frame, true, false);
        assert!(dyn_mul > 1.15 && dyn_mul <= 1.38);

        let a0 = reflection_row_alpha_modulated(0, 10, true, 1.0, dyn_mul);
        let a5 = reflection_row_alpha_modulated(5, 10, true, 1.0, dyn_mul);
        let a9 = reflection_row_alpha_modulated(9, 10, true, 1.0, dyn_mul);
        assert!(a0 > a5 && a5 > a9 && a9 > 0.0);

        let dyn_aura = climax_rim_aura_intensity(&frame, true, false);
        assert!(dyn_aura > 0.7);

        // Subtle mode softens aura to 35% and reduces reflection modulation.
        frame.fx_mode = WaveformFxMode::Subtle;
        frame.drop_impact = 0.0;
        let sub_mul = reflection_glow_multiplier(&frame, true, false);
        let sub_aura = climax_rim_aura_intensity(&frame, true, false);
        assert!(sub_mul > 1.0 && sub_mul < dyn_mul);
        assert!((sub_aura - (0.55 + 0.25 * 0.8) * 0.35).abs() < 1e-5);

        // Paused, Off, or reduce_motion disable aura and restore static reflection.
        assert_eq!(reflection_glow_multiplier(&frame, false, false), 1.0);
        assert_eq!(climax_rim_aura_intensity(&frame, false, false), 0.0);
        assert_eq!(reflection_glow_multiplier(&frame, true, true), 1.0);
        assert_eq!(climax_rim_aura_intensity(&frame, true, true), 0.0);

        frame.fx_mode = WaveformFxMode::Off;
        assert_eq!(reflection_glow_multiplier(&frame, true, false), 1.0);
        assert_eq!(climax_rim_aura_intensity(&frame, true, false), 0.0);
    }

    #[test]
    fn stationary_slot_helpers_preserve_exact_ids_and_avoid_steady_state_reallocations() {
        assert_eq!(hit_target_id(-2), ElementId::from("cf-slot-m2"));
        assert_eq!(hit_target_id(-1), ElementId::from("cf-slot-m1"));
        assert_eq!(hit_target_id(0), ElementId::from("cf-slot-0"));
        assert_eq!(hit_target_id(1), ElementId::from("cf-slot-p1"));
        assert_eq!(hit_target_id(2), ElementId::from("cf-slot-p2"));
        assert_eq!(
            hit_target_id(3),
            ElementId::from(("cover-flow-slot", 6usize))
        );
        assert_eq!(
            hit_target_id(-3),
            ElementId::from(("cover-flow-slot", 7usize))
        );
        assert_ne!(hit_target_id(-3), hit_target_id(3));

        let now = Instant::now();
        let mut st = CoverFlowState::new(false);
        assert!(reconcile_track_change_ref(
            &mut st,
            Some(1),
            Some("t1"),
            true,
            false,
            now
        ));
        let key_ptr = st.track_key.as_ref().unwrap().1.as_ptr();
        assert!(!reconcile_track_change_ref(
            &mut st,
            Some(1),
            Some("t1"),
            true,
            false,
            now + Duration::from_millis(16),
        ));
        assert_eq!(st.track_key.as_ref().unwrap().1.as_ptr(), key_ptr);

        let mut q = sample_queue(5, Some(2), RepeatMode::All, false);
        for (i, item) in q.items.iter_mut().enumerate() {
            item.thumbnail_url = format!("https://img.example/{i}.jpg");
        }
        let slots = resolve_neighbor_slots(&q, 2, None, None, None, None, true);
        let rest = collect_rest_slot_refs(&slots, &q, q.items.get(2), 2);
        assert!(sync_prev_slots(&mut st.prev_slots, &rest));
        let id0_ptr = st.prev_slots[0].1.as_ptr();
        let thumb0_ptr = st.prev_slots[0].2.as_ptr();
        assert!(!sync_prev_slots(&mut st.prev_slots, &rest));
        assert_eq!(st.prev_slots[0].1.as_ptr(), id0_ptr);
        assert_eq!(st.prev_slots[0].2.as_ptr(), thumb0_ptr);

        let l1 = cached_nav_label(&mut st, 3, 5);
        let l2 = cached_nav_label(&mut st, 3, 5);
        assert_eq!(l1.as_ref(), "3 / 5");
        assert_eq!(l2.as_ref(), "3 / 5");
        let h1 = cached_nav_label(&mut st, 123_456_789_012, 987_654_321_098);
        let h2 = cached_nav_label(&mut st, 123_456_789_012, 987_654_321_098);
        assert_eq!(h1.as_ref(), "123456789012 / 987654321098");
        assert_eq!(h1.as_ptr(), h2.as_ptr());
        let l3 = cached_nav_label(&mut st, 4, 5);
        assert_eq!(l3.as_ref(), "4 / 5");
    }
}
