mod hints;
mod layout;
mod output;

use std::sync::Arc;

use gpui::{
    Anchor, Background, Bounds, Context, Corners, DispatchPhase, Div, FontWeight, HitboxBehavior,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent,
    MouseUpEvent, ObjectFit, PaintQuad, ParentElement, Pixels, Rgba, StatefulInteractiveElement,
    Styled, StyledImage, Subscription, Window, anchored, canvas, deferred, div, fill, img,
    linear_color_stop, linear_gradient, point, prelude::FluentBuilder as _, px, relative, rgb,
    size,
};
use rytm_core::{
    AppAxis, GlassMode, PlaybackSnapshot, PlaybackStatus, RepeatMode, SleepTimerStatus,
    SponsorSegment, Track, WaveformFxMode, WaveformSectionKind,
};
use rytm_server::EnqueueRequest;

use self::{
    hints::Hinted as _,
    layout::{
        CENTER_MAX, COVER, DockLayout, DockRow, EDGE, ICON_BUTTON, OUTPUT_SLOT, STACKED_EDGE,
        TOOL_GAP, TRACK_GAP, VIDEO_BUTTON, ZONE_GAP, jump_label_fits,
    },
    output::OutputBadge,
};
use crate::{
    app::{ControlAction, Overlay, UltraFastApp},
    components::{
        SHORTCUT_CONTEXT, loading, names,
        track_menu::{TrackPlace, with_track_menu},
        volume, waveform,
    },
    glass::{self, Surface},
    http_client::sized_cover_url,
    i18n::{Locale, Text},
    icons::{IconName, icon},
    state::{IndexedWaveform, MusicView, PlaybackCommand, SettingsTab},
    theme::{RytmThemePalette, control_fills, glow, mix_accent, selected_fill},
    views::library,
};

pub(crate) fn next_queued_track(pb: &PlaybackSnapshot) -> Option<&Track> {
    pb.queue.items.get(next_queued_index(pb)?)
}

pub(crate) fn next_queued_index(pb: &PlaybackSnapshot) -> Option<usize> {
    let queue = &pb.queue;
    let items = &queue.items;
    if let Some(index) = pb.next_queue_index.filter(|&i| i < items.len()) {
        return Some(index);
    }
    if items.is_empty() || pb.current_video.is_some() {
        return None;
    }
    let current = queue.current_index.filter(|&i| i < items.len());
    if queue.repeat == RepeatMode::One && current.is_some() {
        return current;
    }
    let linear = current.and_then(|i| {
        if i + 1 < items.len() {
            Some(i + 1)
        } else {
            (queue.repeat == RepeatMode::All).then_some(0)
        }
    });
    if let Some(id) = pb.next_track_id.as_deref() {
        if !queue.shuffle && linear.is_some_and(|i| items[i].id == id) {
            return linear;
        }
        return items.iter().position(|item| item.id == id);
    }
    if queue.shuffle { None } else { linear }
}

fn current_palette(app: &UltraFastApp) -> RytmThemePalette {
    app.active_palette()
}

fn format_mmss(ms: u64) -> String {
    let total_secs = ms / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

fn format_rate(rate: f32) -> String {
    if ((rate * 10.0) - (rate * 10.0).round()).abs() < 0.01 {
        format!("{:.1}x", rate)
    } else {
        format!("{:.2}x", rate)
    }
}

fn sponsor_color(category: &str) -> u32 {
    match category {
        "sponsor" => 0x22c55e,
        "selfpromo" => 0xf59e0b,
        "interaction" => 0xa855f7,
        "intro" | "outro" => 0x38bdf8,
        "preview" => 0x60a5fa,
        "music_offtopic" => 0xf43f5e,
        _ => 0xec4899,
    }
}

pub(super) fn rounded_quad(
    bounds: Bounds<Pixels>,
    radius: Pixels,
    background: impl Into<gpui::Background>,
) -> PaintQuad {
    let mut quad = fill(bounds, background);
    quad.corner_radii = Corners::all(radius);
    quad
}

fn waveform_bar_height(amp: f32, canvas_h: f32) -> Option<f32> {
    if !canvas_h.is_finite() || canvas_h < 7.0 {
        return None;
    }
    let max_h = canvas_h - 4.0;
    let raw = if amp.is_finite() {
        amp.max(0.0) * (canvas_h - 6.0)
    } else {
        3.0
    };
    Some(raw.clamp(3.0, max_h))
}

fn loading_sweep_width(canvas_w: f32) -> Option<f32> {
    if !canvas_w.is_finite() || canvas_w < 24.0 {
        return None;
    }
    Some((canvas_w * 0.22).clamp(24.0, canvas_w))
}

fn thumb_center_x(ratio: f32, canvas_w: f32, thumb_d: f32) -> Option<f32> {
    if !canvas_w.is_finite() || !thumb_d.is_finite() || thumb_d <= 0.0 || canvas_w < thumb_d {
        return None;
    }
    let clamped_ratio = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let half = thumb_d * 0.5;
    Some((clamped_ratio * canvas_w).clamp(half, canvas_w - half))
}

const MAX_SCRUB_BARS: usize = 140;
const CLIMAX_MAGNET_PX: f32 = 6.0;
const DROP_APPROACH_WINDOW_MS: u64 = 15_000;

struct DockScrubState {
    canvas_w: f32,
    alt_held: bool,
    _activation: Subscription,
}

/// Marks a toggle that is on by shape, so its state does not rest on colour alone.
fn state_dot(color: Rgba) -> Div {
    const SIZE: f32 = 4.0;
    div()
        .absolute()
        .bottom(px(2.0))
        .left(px((ICON_BUTTON - SIZE) / 2.0))
        .size(px(SIZE))
        .rounded_full()
        .bg(color)
}

pub(crate) fn sleep_option_selected(
    status: &SleepTimerStatus,
    mode: &str,
    minutes: Option<u32>,
) -> bool {
    if !status.active {
        return mode == "off";
    }
    match status.mode.as_str() {
        "minutes" | "duration" | "countdown" => {
            mode == "minutes" && minutes.is_some() && minutes == status.minutes
        }
        "end_of_track" => mode == "end_of_track",
        _ => false,
    }
}

fn cancel_scrub(app: &mut UltraFastApp) -> bool {
    let dragging = std::mem::take(&mut app.store.scrub_dragging);
    let preview = app.store.scrub_hover_ratio.take();
    dragging || preview.is_some()
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct ScrubBarSample {
    amp: f32,
    low: f32,
    mid: f32,
    high: f32,
    is_measured: bool,
    is_climax: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct ScrubHoverPreview {
    target_ms: u64,
    display_ratio: f32,
    time_label: String,
    section_kind: Option<WaveformSectionKind>,
    section_label: Option<&'static str>,
    snapped_to_climax: bool,
}

fn is_climax_section(kind: WaveformSectionKind) -> bool {
    matches!(
        kind,
        WaveformSectionKind::Chorus | WaveformSectionKind::Drop
    )
}

fn active_track_waveform(app: &UltraFastApp) -> Option<&Arc<IndexedWaveform>> {
    let track_id = app.store.playback.current_track.as_ref()?.id.as_str();
    app.store
        .waveform
        .as_ref()
        .filter(|wf| wf.track_id == track_id)
}

fn scrub_bar_count(canvas_w: f32) -> usize {
    if !canvas_w.is_finite() || canvas_w <= 2.0 {
        return 0;
    }
    let max_fit = (canvas_w / 2.2).floor().max(1.0) as usize;
    ((canvas_w / 4.0).floor() as usize)
        .min(MAX_SCRUB_BARS)
        .min(max_fit)
        .max(1)
}

fn ghost_waveform_amp(frac: f32) -> f32 {
    let u = if frac.is_finite() {
        frac.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let slow = 0.5 + 0.5 * (u * 13.5 + 0.6).sin();
    let mid = 0.5 + 0.5 * (u * 31.0 + 1.4).cos();
    let detail = 0.5 + 0.5 * (u * 67.0 + 2.3).sin();
    (0.20 + slow * 0.24 + mid * 0.14 + detail * 0.08).clamp(0.18, 0.72)
}

fn sample_scrub_bar(
    wf: Option<&IndexedWaveform>,
    bar_idx: usize,
    bar_count: usize,
    dur_ms: u64,
) -> ScrubBarSample {
    if bar_count == 0 {
        return ScrubBarSample {
            amp: 0.25,
            low: 0.0,
            mid: 0.0,
            high: 0.0,
            is_measured: false,
            is_climax: false,
        };
    }

    let frac = ((bar_idx as f32 + 0.5) / bar_count as f32).clamp(0.0, 1.0);
    let effective_dur = if dur_ms > 0 {
        dur_ms
    } else {
        wf.map_or(0, |w| w.map.duration_ms.max(w.map.covered_ms))
    };

    if let Some(wf) = wf
        && let Some((amp, low, mid, high)) =
            wf.sample_bar_channels(bar_idx, bar_count, effective_dur)
    {
        let bar_ms = ((frac as f64) * (effective_dur as f64)).round() as u64;
        let is_climax = wf
            .section_at(bar_ms)
            .is_some_and(|s| is_climax_section(s.kind));
        return ScrubBarSample {
            amp,
            low,
            mid,
            high,
            is_measured: true,
            is_climax,
        };
    }

    ScrubBarSample {
        amp: ghost_waveform_amp(frac),
        low: 0.0,
        mid: 0.0,
        high: 0.0,
        is_measured: false,
        is_climax: false,
    }
}

fn snap_climax_seek_ms(
    wf: Option<&IndexedWaveform>,
    raw_ratio: f32,
    canvas_w: f32,
    dur_ms: u64,
    seek_end_ms: u64,
    alt_held: bool,
) -> (u64, Option<f32>) {
    let ratio = if raw_ratio.is_finite() {
        raw_ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if dur_ms == 0 {
        return (0, None);
    }
    let raw_ms = ((ratio as f64) * (dur_ms as f64)).round() as u64;
    if alt_held || !canvas_w.is_finite() || canvas_w <= 1.0 {
        return (raw_ms, None);
    }
    let Some(wf) = wf else {
        return (raw_ms, None);
    };

    let mut best: Option<(f32, u64, f32)> = None;
    for sec in wf.climax_jump_sections(seek_end_ms.min(dur_ms)) {
        let sec_frac = (sec.start_ms as f32 / dur_ms as f32).clamp(0.0, 1.0);
        let dist_px = ((ratio - sec_frac) * canvas_w).abs();
        if dist_px <= CLIMAX_MAGNET_PX && best.is_none_or(|(best_d, _, _)| dist_px < best_d) {
            best = Some((dist_px, sec.start_ms, sec_frac));
        }
    }

    if let Some((_, sec_ms, sec_frac)) = best {
        (sec_ms, Some(sec_frac))
    } else {
        (raw_ms, None)
    }
}

fn active_scrub_hover_ratio(
    hover_ratio: Option<f32>,
    window_hovered: bool,
    dragging: bool,
) -> Option<f32> {
    if window_hovered || dragging {
        hover_ratio
    } else {
        None
    }
}

fn resolve_scrub_hover_preview(
    wf: Option<&IndexedWaveform>,
    hover_ratio: f32,
    canvas_w: f32,
    dur_ms: u64,
    seek_end_ms: u64,
    ja: bool,
    alt_held: bool,
) -> Option<ScrubHoverPreview> {
    if dur_ms == 0 || !hover_ratio.is_finite() {
        return None;
    }
    let clamped_ratio = hover_ratio.clamp(0.0, 1.0);
    let (target_ms, snapped_ratio) =
        snap_climax_seek_ms(wf, clamped_ratio, canvas_w, dur_ms, seek_end_ms, alt_held);
    let section = wf.and_then(|w| w.section_at(target_ms));
    let section_kind = section.map(|s| s.kind);
    let section_label = section_kind.map(|k| waveform::section_label(k, ja));
    Some(ScrubHoverPreview {
        target_ms,
        display_ratio: snapped_ratio.unwrap_or(clamped_ratio),
        time_label: format_mmss(target_ms),
        section_kind,
        section_label,
        snapped_to_climax: snapped_ratio.is_some(),
    })
}

fn play_halo_metrics(playing: bool, fx_mode: WaveformFxMode, beat_pulse: f32) -> (f32, f32) {
    if !playing || fx_mode == WaveformFxMode::Off {
        return (0.0, 0.0);
    }
    let pulse = if beat_pulse.is_finite() {
        beat_pulse.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if pulse <= 0.005 {
        return (0.0, 0.0);
    }
    let effective = match fx_mode {
        WaveformFxMode::Dynamic => pulse,
        WaveformFxMode::Subtle => pulse.min(0.35),
        WaveformFxMode::Off => 0.0,
    };
    let expand_px = 1.0 + effective * 4.5;
    let alpha = (effective * 0.32).clamp(0.0, 0.32);
    (expand_px, alpha)
}

fn render_scrub_canvas(
    app: &UltraFastApp,
    palette: &RytmThemePalette,
    scrub_state: gpui::Entity<DockScrubState>,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement {
    let pos_ms = app.store.playback_position_ms();
    let dur_ms = app.store.playback.duration_ms;
    let seek_end_ms = app.store.climax_seek_end_ms();
    let buf_ms = app.store.playback.buffered_ms;
    let hover_ratio = app.store.scrub_hover_ratio;
    let dragging = app.store.scrub_dragging;
    let segments: Vec<SponsorSegment> = app.store.sponsor_segments.clone();
    let ab_pair = app.store.playback.ab_loop.or_else(|| {
        app.store
            .ab_a_ms
            .map(|a| (a, app.store.ab_b_ms.unwrap_or(a)))
    });
    let wf = active_track_waveform(app).cloned();
    let palette_copy = *palette;
    let accent = rgb(palette.accent);
    let accent2 = rgb(palette.secondary_accent);
    let rail_bg = rgb(palette.border);
    let buf_bg = rgb(palette.secondary_text).alpha(0.32);
    let ghost_unplayed = rgb(palette.muted_text).alpha(0.26);
    let fg = rgb(palette.foreground);
    let is_playing = app.store.playback.status == PlaybackStatus::Playing;
    let is_loading = app.store.playback.status == PlaybackStatus::Loading;
    let anim_phase = app.store.anim_phase;
    let fx_mode = if cx.reduce_motion() {
        WaveformFxMode::Off
    } else {
        app.store.waveform_frame.fx_mode
    };
    let alt_held = scrub_state.read(cx).alt_held;

    let entity = cx.entity().downgrade();
    let scrub_state_for_paint = scrub_state;

    let display_ratio = if dragging {
        hover_ratio.unwrap_or_else(|| {
            if dur_ms > 0 {
                (pos_ms as f32 / dur_ms as f32).clamp(0.0, 1.0)
            } else {
                0.0
            }
        })
    } else if dur_ms > 0 {
        (pos_ms as f32 / dur_ms as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let buf_ratio = if dur_ms > 0 {
        (buf_ms as f32 / dur_ms as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };

    canvas(
        move |bounds, window, _cx| {
            let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
            (bounds, hitbox)
        },
        move |bounds, (_, hitbox), window, _cx| {
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            if !w.is_finite() || !h.is_finite() || w <= 2.0 || h <= 2.0 {
                return;
            }
            let window_hovered = window.is_window_hovered();
            let hover_ratio = active_scrub_hover_ratio(hover_ratio, window_hovered, dragging);
            let hovered = (window_hovered && hitbox.is_hovered(window)) || dragging;
            let rail_h = if hovered { 3.5 } else { 2.5 };
            let rail_y = bounds.origin.y + px((h - rail_h) * 0.5);
            let effective_dur = if dur_ms > 0 {
                dur_ms
            } else {
                wf.as_deref()
                    .map_or(0, |map| map.map.duration_ms.max(map.map.covered_ms))
            };

            let (snapped_ms, snapped_ratio) = if hovered && !dragging {
                hover_ratio
                    .map(|hr| {
                        snap_climax_seek_ms(wf.as_deref(), hr, w, dur_ms, seek_end_ms, alt_held)
                    })
                    .unwrap_or((0, None))
            } else {
                (0, None)
            };

            // A-B Loop soft range wash behind waveform bars
            if dur_ms > 0
                && let Some((a_ms, b_ms)) = ab_pair
            {
                let a_frac = (a_ms as f32 / dur_ms as f32).clamp(0.0, 1.0);
                let b_frac = (b_ms as f32 / dur_ms as f32).clamp(a_frac, 1.0);
                if b_frac > a_frac && h > 8.0 {
                    let rx = bounds.origin.x + px(a_frac * w);
                    let rw = ((b_frac - a_frac) * w).max(2.0);
                    window.paint_quad(rounded_quad(
                        Bounds::new(
                            point(rx, bounds.origin.y + px(3.0)),
                            size(px(rw), px(h - 6.0)),
                        ),
                        px(2.0),
                        accent2.alpha(0.12),
                    ));
                    window.paint_quad(fill(
                        Bounds::new(point(rx, bounds.origin.y + px(3.0)), size(px(rw), px(1.5))),
                        accent2.alpha(0.55),
                    ));
                    window.paint_quad(fill(
                        Bounds::new(
                            point(rx, bounds.origin.y + px(h - 4.5)),
                            size(px(rw), px(1.5)),
                        ),
                        accent2.alpha(0.55),
                    ));
                }
            }

            // Ghost-to-Truth 3-band mirrored spectral waveform bars
            let bar_count = scrub_bar_count(w);
            if bar_count > 0 && h >= 7.0 {
                let step = w / bar_count as f32;
                let bar_w = (step * 0.56).clamp(1.0, (step - 0.5).max(1.0)).min(3.0);
                let bar_radius = px((bar_w * 0.5).min(1.5));
                let playhead_x = display_ratio * w;

                for i in 0..bar_count {
                    let frac = (i as f32 + 0.5) / bar_count as f32;
                    let sample = sample_scrub_bar(wf.as_deref(), i, bar_count, effective_dur);
                    let is_played = dur_ms > 0 && frac <= display_ratio;
                    let is_buffered = dur_ms > 0 && !is_played && frac <= buf_ratio;
                    let dist_px = (frac * w - playhead_x).abs();
                    let playhead_prox = if dur_ms > 0 && dist_px < 14.0 {
                        (1.0 - dist_px / 14.0).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };

                    let amp = if sample.is_measured {
                        let base = 0.14 + sample.amp * 0.86;
                        if is_playing && fx_mode != WaveformFxMode::Off {
                            (base + playhead_prox * 0.08).clamp(0.14, 1.0)
                        } else {
                            base
                        }
                    } else {
                        sample.amp
                    };
                    let Some(bar_h) = waveform_bar_height(amp, h) else {
                        continue;
                    };
                    let bx = bounds.origin.x + px(i as f32 * step + (step - bar_w) * 0.5);
                    let by = bounds.origin.y + px((h - bar_h) * 0.5);

                    let color: gpui::Hsla = if sample.is_measured {
                        let mut c = waveform::spectral_bar_color(
                            &palette_copy,
                            sample.low,
                            sample.mid,
                            sample.high,
                            is_played,
                            sample.is_climax,
                        );
                        if is_played {
                            if hovered {
                                c.a = (c.a + 0.04).clamp(0.0, 1.0);
                            }
                        } else if is_buffered {
                            c.a = (c.a + 0.12).clamp(0.0, 0.78);
                        } else {
                            c.a = (c.a * 0.88).clamp(0.24, 0.62);
                        }
                        if playhead_prox > 0.0 {
                            c.a = (c.a + playhead_prox * 0.20).clamp(0.0, 1.0);
                            if palette_copy.dark {
                                c.l = (c.l + playhead_prox * 0.10).clamp(0.0, 0.94);
                            } else {
                                c.l = (c.l - playhead_prox * 0.08).clamp(0.10, 1.0);
                            }
                        }
                        c
                    } else if is_played {
                        accent.alpha(if hovered { 0.36 } else { 0.28 }).into()
                    } else {
                        ghost_unplayed.into()
                    };

                    window.paint_quad(rounded_quad(
                        Bounds::new(point(bx, by), size(px(bar_w), px(bar_h))),
                        bar_radius,
                        color,
                    ));
                }
            }

            // Base rail
            window.paint_quad(rounded_quad(
                Bounds::new(point(bounds.origin.x, rail_y), size(px(w), px(rail_h))),
                px(rail_h * 0.5),
                rail_bg.alpha(0.75),
            ));

            // Buffered track range
            if buf_ratio > 0.001 {
                window.paint_quad(rounded_quad(
                    Bounds::new(
                        point(bounds.origin.x, rail_y),
                        size(px((w * buf_ratio).max(rail_h)), px(rail_h)),
                    ),
                    px(rail_h * 0.5),
                    buf_bg,
                ));
            }

            // Played accent fill
            if display_ratio > 0.001 {
                let played_w = (w * display_ratio).max(rail_h);
                window.paint_quad(rounded_quad(
                    Bounds::new(
                        point(bounds.origin.x, rail_y),
                        size(px(played_w), px(rail_h)),
                    ),
                    px(rail_h * 0.5),
                    accent,
                ));
            } else if is_loading && let Some(sweep_w) = loading_sweep_width(w) {
                let cycle = 2.8_f32;
                let move_s = 1.6_f32;
                let t = anim_phase.rem_euclid(cycle);
                if t < move_s {
                    let u = (t / move_s).clamp(0.0, 1.0);
                    let eased = 0.5 - 0.5 * (std::f32::consts::PI * u).cos();
                    let px0 = f32::from(bounds.origin.x) - sweep_w + eased * (w + sweep_w);
                    let clip_left = f32::from(bounds.origin.x);
                    let clip_right = clip_left + w;
                    let vis_left = px0.max(clip_left);
                    let vis_right = (px0 + sweep_w).min(clip_right);
                    if vis_right > vis_left {
                        window.paint_quad(rounded_quad(
                            Bounds::new(
                                point(px(vis_left), rail_y),
                                size(px(vis_right - vis_left), px(rail_h)),
                            ),
                            px(rail_h * 0.5),
                            accent.alpha(0.55),
                        ));
                    }
                }
            }

            // SponsorBlock colored segment overlays (painted above rail so played fill never hides them)
            if dur_ms > 0 {
                let sb_h = rail_h + 1.0;
                let sb_y = bounds.origin.y + px((h - sb_h) * 0.5);
                for seg in &segments {
                    let s0 = (seg.start_ms as f32 / dur_ms as f32).clamp(0.0, 1.0);
                    let s1 = (seg.end_ms as f32 / dur_ms as f32).clamp(s0, 1.0);
                    let sw = ((s1 - s0) * w).max(2.0);
                    window.paint_quad(rounded_quad(
                        Bounds::new(
                            point(bounds.origin.x + px(s0 * w), sb_y),
                            size(px(sw), px(sb_h)),
                        ),
                        px(sb_h * 0.5),
                        rgb(sponsor_color(&seg.category)).alpha(0.90),
                    ));
                }
            }

            // A-B Loop bracket ticks (non-overlapping top/bottom serifs + vertical stems)
            if dur_ms > 0
                && let Some((a_ms, b_ms)) = ab_pair
                && h > 6.0
            {
                let a_frac = (a_ms as f32 / dur_ms as f32).clamp(0.0, 1.0);
                let b_frac = (b_ms as f32 / dur_ms as f32).clamp(a_frac, 1.0);
                let stem_h = h - 5.0;
                let stem_y = bounds.origin.y + px(2.5);
                for (idx, frac) in [a_frac, b_frac].into_iter().enumerate() {
                    let bx = bounds.origin.x + px(frac * w - 1.0);
                    window.paint_quad(rounded_quad(
                        Bounds::new(point(bx, stem_y), size(px(2.0), px(stem_h))),
                        px(1.0),
                        accent2,
                    ));
                    let cap_x = if idx == 0 { bx } else { bx - px(2.5) };
                    window.paint_quad(fill(
                        Bounds::new(point(cap_x, stem_y), size(px(4.5), px(1.5))),
                        accent2,
                    ));
                    window.paint_quad(fill(
                        Bounds::new(
                            point(cap_x, stem_y + px(stem_h - 1.5)),
                            size(px(4.5), px(1.5)),
                        ),
                        accent2,
                    ));
                }
            }

            // Chorus / Drop jewel markers + subtle micro-ticks for other sections
            if effective_dur > 0
                && h >= 8.0
                && let Some(wf_ref) = wf.as_deref()
            {
                let mut jump_sections = wf_ref
                    .climax_jump_sections(seek_end_ms.min(effective_dur))
                    .peekable();
                for sec in &wf_ref.sections {
                    if sec.start_ms > effective_dur {
                        continue;
                    }
                    let sec_frac = (sec.start_ms as f32 / effective_dur as f32).clamp(0.0, 1.0);
                    let sx = bounds.origin.x + px(sec_frac * w);
                    let sec_col = waveform::section_accent_color(&palette_copy, sec.kind);
                    if jump_sections
                        .next_if(|jump| jump.start_ms == sec.start_ms)
                        .is_some()
                    {
                        let is_snapped = snapped_ratio.is_some() && snapped_ms == sec.start_ms;
                        let cap_w = if is_snapped { 5.0 } else { 3.5 };
                        let cap_h = if is_snapped { 4.0 } else { 3.0 };
                        let cap_col = sec_col.alpha(if is_snapped { 1.0 } else { 0.92 });
                        window.paint_quad(fill(
                            Bounds::new(
                                point(sx - px(0.5), bounds.origin.y + px(cap_h)),
                                size(px(1.0), px((h - cap_h * 2.0).max(0.0))),
                            ),
                            sec_col.alpha(if is_snapped { 0.45 } else { 0.18 }),
                        ));
                        window.paint_quad(rounded_quad(
                            Bounds::new(
                                point(sx - px(cap_w * 0.5), bounds.origin.y),
                                size(px(cap_w), px(cap_h)),
                            ),
                            px(1.2),
                            cap_col,
                        ));
                        window.paint_quad(rounded_quad(
                            Bounds::new(
                                point(sx - px(cap_w * 0.5), bounds.origin.y + px(h - cap_h)),
                                size(px(cap_w), px(cap_h)),
                            ),
                            px(1.2),
                            cap_col,
                        ));
                        window.paint_quad(rounded_quad(
                            Bounds::new(
                                point(sx - px(0.75), bounds.origin.y + px(0.75)),
                                size(px(1.5), px(1.5)),
                            ),
                            px(0.75),
                            fg.alpha(0.75),
                        ));
                    } else {
                        window.paint_quad(rounded_quad(
                            Bounds::new(
                                point(sx - px(0.75), bounds.origin.y),
                                size(px(1.5), px(2.5)),
                            ),
                            px(0.75),
                            sec_col.alpha(0.42),
                        ));
                    }
                }
            }

            // Hover seek ghost hairline (snaps visually to Chorus/Drop jewel when within magnet)
            if hovered
                && !dragging
                && h > 6.0
                && let Some(hr) = hover_ratio
            {
                let draw_ratio = snapped_ratio.unwrap_or(hr);
                let hx = bounds.origin.x + px(draw_ratio * w);
                let hairline_col = if let Some(sec_kind) = snapped_ratio
                    .and_then(|_| wf.as_deref().and_then(|w| w.section_at(snapped_ms)))
                    .map(|s| s.kind)
                {
                    waveform::section_accent_color(&palette_copy, sec_kind).alpha(0.9)
                } else {
                    fg.alpha(0.55).into()
                };
                window.paint_quad(rounded_quad(
                    Bounds::new(
                        point(hx - px(1.0), bounds.origin.y + px(3.0)),
                        size(px(2.0), px(h - 6.0)),
                    ),
                    px(1.0),
                    hairline_col,
                ));
            }

            // Luminous playhead thumb
            if dur_ms > 0 {
                let thumb_d = if hovered { 12.0 } else { 8.0 };
                if let Some(cx_offset) = thumb_center_x(display_ratio, w, thumb_d) {
                    let cx_pos = bounds.origin.x + px(cx_offset);
                    let cy_pos = bounds.origin.y + px(h * 0.5);
                    if hovered {
                        let halo_d = thumb_d + 6.0;
                        window.paint_quad(rounded_quad(
                            Bounds::new(
                                point(cx_pos - px(halo_d * 0.5), cy_pos - px(halo_d * 0.5)),
                                size(px(halo_d), px(halo_d)),
                            ),
                            px(halo_d * 0.5),
                            accent.alpha(0.28),
                        ));
                    }
                    window.paint_quad(rounded_quad(
                        Bounds::new(
                            point(cx_pos - px(thumb_d * 0.5), cy_pos - px(thumb_d * 0.5)),
                            size(px(thumb_d), px(thumb_d)),
                        ),
                        px(thumb_d * 0.5),
                        if hovered { fg } else { accent },
                    ));
                }
            }

            // Mouse interaction for click/drag scrub with Chorus/Drop magnet snap
            let e_down = entity.clone();
            let hb_down = hitbox.clone();
            let st_down = scrub_state_for_paint.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                    return;
                }
                if !hb_down.is_hovered(window) || dur_ms == 0 || w <= 1.0 {
                    return;
                }
                let x_px: f32 = (event.position.x - bounds.origin.x).into();
                let ratio = (x_px / w).clamp(0.0, 1.0);
                let alt = event.modifiers.alt;
                st_down.update(cx, |st, _| {
                    st.canvas_w = w;
                    st.alt_held = alt;
                });
                let _ = e_down.update(cx, |app, cx| {
                    let (_, snapped_r) = snap_climax_seek_ms(
                        active_track_waveform(app).map(Arc::as_ref),
                        ratio,
                        w,
                        dur_ms,
                        app.store.climax_seek_end_ms(),
                        alt,
                    );
                    app.store.scrub_dragging = true;
                    app.store.scrub_hover_ratio = Some(snapped_r.unwrap_or(ratio));
                    cx.notify();
                });
                cx.stop_propagation();
            });

            let e_exit = entity.clone();
            window.on_mouse_event(move |_: &MouseExitEvent, phase, _window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let _ = e_exit.update(cx, |app, cx| {
                    if !app.store.scrub_dragging && app.store.scrub_hover_ratio.take().is_some() {
                        cx.notify();
                    }
                });
            });

            let e_move = entity.clone();
            let hb_move = hitbox.clone();
            let st_move = scrub_state_for_paint.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let is_over = window.is_window_hovered() && hb_move.is_hovered(window);
                let alt = event.modifiers.alt;
                let _ = e_move.update(cx, |app, cx| {
                    if !window.is_window_active()
                        || w <= 1.0
                        || (app.store.scrub_dragging
                            && event.pressed_button != Some(MouseButton::Left))
                    {
                        if cancel_scrub(app) {
                            cx.notify();
                        }
                        return;
                    }
                    if app.store.scrub_dragging || is_over {
                        let x_px: f32 = (event.position.x - bounds.origin.x).into();
                        let ratio = (x_px / w).clamp(0.0, 1.0);
                        st_move.update(cx, |st, _| {
                            st.canvas_w = w;
                            st.alt_held = alt;
                        });
                        app.store.scrub_hover_ratio = Some(ratio);
                        cx.notify();
                    } else if app.store.scrub_hover_ratio.is_some() {
                        app.store.scrub_hover_ratio = None;
                        cx.notify();
                    }
                });
            });

            let e_up = entity;
            let hb_up = hitbox;
            let st_up = scrub_state_for_paint;
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                    return;
                }
                if !window.is_window_active() || w <= 1.0 {
                    let _ = e_up.update(cx, |app, cx| {
                        if cancel_scrub(app) {
                            cx.notify();
                        }
                    });
                    return;
                }
                let x_px: f32 = (event.position.x - bounds.origin.x).into();
                let ratio = (x_px / w).clamp(0.0, 1.0);
                let alt = event.modifiers.alt;
                let is_over = window.is_window_hovered() && hb_up.is_hovered(window);
                st_up.update(cx, |st, _| {
                    st.canvas_w = w;
                    st.alt_held = alt;
                });
                let _ = e_up.update(cx, |app, cx| {
                    if app.store.scrub_dragging {
                        app.store.scrub_dragging = false;
                        if !is_over {
                            app.store.scrub_hover_ratio = None;
                        }
                        if dur_ms > 0 {
                            let (target_ms, snapped_r) = snap_climax_seek_ms(
                                active_track_waveform(app).map(Arc::as_ref),
                                ratio,
                                w,
                                dur_ms,
                                app.store.climax_seek_end_ms(),
                                alt,
                            );
                            if is_over {
                                app.store.scrub_hover_ratio = Some(snapped_r.unwrap_or(ratio));
                            }
                            app.store.reset_clock(target_ms);
                            app.store.seed_waveform_seek(target_ms);
                            app.playback(PlaybackCommand::Seek(target_ms), cx);
                        }
                        cx.notify();
                    }
                });
            });
        },
    )
    .w_full()
    .h(px(24.0))
    .cursor_pointer()
}

pub(crate) use volume::render_volume_canvas;

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement {
    let scale = window.scale_factor();
    let viewport_w: f32 = window.viewport_size().width.into();
    let layout = DockLayout::for_width(viewport_w);
    let stacked = layout == DockLayout::Stacked;
    let navigation = layout.navigation();
    let volume_rail = layout.volume_rail();
    if volume_rail.is_none() {
        volume::cancel_drag(cx);
    }
    let cover_size = if stacked { 36.0 } else { COVER };
    let owner = cx.weak_entity();
    let scrub_state = window.use_state(cx, |window, cx| DockScrubState {
        canvas_w: 0.0,
        alt_held: false,
        _activation: cx.observe_window_activation(window, move |_, window, cx| {
            if !window.is_window_active() {
                volume::cancel_drag(cx);
                let _ = owner.update(cx, |app, cx| {
                    if cancel_scrub(app) {
                        cx.notify();
                    }
                });
            }
        }),
    });
    let palette = current_palette(app);
    let glass_mode = app.store.config.glass_mode;
    let accent = rgb(palette.accent);
    let accent2 = rgb(palette.secondary_accent);
    let on_accent = rgb(palette.on_accent);
    let bg_elevated = rgb(palette.elevated);
    let (bg_panel, bg_well, bg_hover) = control_fills(&palette, glass_mode);
    let border = rgb(palette.border);
    let border_strong = rgb(palette.border_strong);
    let fg = rgb(palette.foreground);
    let fg_sec = rgb(palette.secondary_text);
    let fg_muted = rgb(palette.muted_text);
    let radius_sm = px(palette.radius.max(5) as f32);
    let radius_lg = px(palette.radius_large.max(8) as f32);

    let pb = &app.store.playback;
    let is_playing = pb.status == PlaybackStatus::Playing;
    let is_playback_loading = pb.status == PlaybackStatus::Loading;
    let anim_phase = app.store.anim_phase;
    let current_track = pb.current_track.clone();
    let current_video = pb.current_video.clone();
    let media_title = current_track
        .as_ref()
        .map(|t| t.title.clone())
        .or_else(|| current_video.as_ref().map(|v| v.title.clone()))
        .unwrap_or_else(|| {
            if stacked {
                app.store.t("Ready", "再生待機中")
            } else {
                app.store.tr(Text::NothingPlaying)
            }
            .to_string()
        });
    let media_sub = current_track
        .as_ref()
        .map(|t| t.artist.clone())
        .or_else(|| current_video.as_ref().map(|v| v.channel.clone()))
        .filter(|subtitle| !subtitle.is_empty());
    let art_url = current_track
        .as_ref()
        .map(|t| t.thumbnail_url.as_str())
        .or_else(|| current_video.as_ref().map(|v| v.thumbnail_url.as_str()))
        .and_then(|raw| sized_cover_url(raw, cover_size, scale));
    let now_playing_hint = (current_track.is_some() || current_video.is_some()).then(|| {
        media_sub.as_ref().map_or_else(
            || media_title.clone(),
            |subtitle| format!("{media_title} · {subtitle}"),
        )
    });
    let next_hint = next_queued_track(pb).map_or_else(
        || app.store.tr(Text::Next).to_string(),
        |t| format!("{}: {}", app.store.t("Next", "次"), t.title),
    );
    let in_video = current_video.is_some() && (current_track.is_none() || pb.video_mode.is_some());

    let is_liked = current_track
        .as_ref()
        .is_some_and(|t| t.is_liked || app.store.liked.iter().any(|l| l.id == t.id));
    let axis = app.store.axis;
    let yt_enabled = app.store.config.youtube_axis_enabled
        && (in_video
            || current_track
                .as_ref()
                .is_some_and(|track| track.source != rytm_core::MediaSource::Local));
    let shuffle = pb.queue.shuffle;
    let repeat = pb.queue.repeat;
    let rate = pb.playback_rate;
    let shown_volume = volume::shown_for(cx, pb);
    let muted = shown_volume.silent();
    let ab_active = pb.ab_loop.is_some() || app.store.ab_a_ms.is_some();
    let pos_ms = app.store.playback_position_ms();
    let dur_ms = pb.duration_ms;
    let locale = app.store.locale;
    let ja = locale == Locale::Ja;
    let video_button = yt_enabled && layout.video_button();
    let output = layout
        .output_badge()
        .then(|| pb.signal_path.as_ref()?.output.as_ref())
        .flatten()
        .and_then(OutputBadge::of);
    let single_row =
        (!stacked).then(|| DockRow::plan(viewport_w, layout, video_button, output.is_some()));
    let jump_labelled =
        jump_label_fits(single_row.map_or(viewport_w - 2.0 * STACKED_EDGE, |plan| plan.center));
    let stage_hint = hints::keyed(app.store.tr(Text::Stage), Text::Stage);
    let video_hint = hints::keyed(app.store.t("Open video", "動画を開く"), Text::Cinema);
    let like_hint = current_track.is_some().then(|| {
        if is_liked {
            app.store.t("Unlike track", "高評価を取り消す")
        } else {
            app.store.t("Like track", "高評価にする")
        }
    });
    let play_hint = hints::keyed(
        app.store.tr(if is_playing || is_playback_loading {
            Text::Pause
        } else {
            Text::Play
        }),
        Text::Play,
    );
    let mute_hint = hints::keyed(
        app.store
            .tr(if pb.muted { Text::Unmute } else { Text::Mute }),
        Text::Mute,
    );
    let (scrub_canvas_w, scrub_alt_held) = {
        let st = scrub_state.read(cx);
        (st.canvas_w, st.alt_held)
    };
    let window_hovered = window.is_window_hovered();
    let dragging = app.store.scrub_dragging;
    if !window_hovered && !dragging {
        app.store.scrub_hover_ratio = None;
    }
    let active_wf = active_track_waveform(app).map(Arc::as_ref);
    let hover_preview =
        active_scrub_hover_ratio(app.store.scrub_hover_ratio, window_hovered, dragging).and_then(
            |hr| {
                resolve_scrub_hover_preview(
                    active_wf,
                    hr,
                    scrub_canvas_w,
                    dur_ms,
                    app.store.climax_seek_end_ms(),
                    ja,
                    scrub_alt_held,
                )
            },
        );
    let hover_pos_ms = hover_preview.as_ref().map(|p| p.target_ms);
    let jump = app.store.next_climax_jump();
    let jump_label = jump.map(|s| waveform::climax_jump_label(s.kind, ja));
    let next_drop_approaching =
        jump.is_some_and(|s| s.start_ms > pos_ms && s.start_ms - pos_ms <= DROP_APPROACH_WINDOW_MS);
    let effective_fx = if cx.reduce_motion() {
        WaveformFxMode::Off
    } else {
        app.store.waveform_frame.fx_mode
    };
    let (halo_expand, halo_alpha) = play_halo_metrics(
        is_playing,
        effective_fx,
        app.store.waveform_frame.beat_pulse,
    );

    let speed_open = app.store.speed_popover_open;
    let sleep_open = app.store.sleep_popover_open;
    let sleep_timer = app.store.sleep_timer.clone();
    let stage_active = axis == AppAxis::Music && app.store.music_view == MusicView::Stage;
    let eq_active = axis == AppAxis::Music && app.store.music_view == MusicView::Eq;
    let queue_active = crate::views::stage::queue_visible(&app.store, window);
    let eq_hint = hints::keyed(app.store.tr(Text::Eq), Text::Eq);
    let queue_hint = hints::keyed(
        if queue_active {
            app.store.t("Hide queue", "キューを閉じる")
        } else {
            app.store.t("Show queue", "キューを開く")
        },
        Text::Queue,
    );

    // LEFT ZONE: cover art + title/artist + Like heart + video button
    let left_zone = div()
        .map(|zone| match single_row {
            Some(plan) => zone.w(px(plan.left)).flex_none(),
            None => zone.flex_1(),
        })
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(TRACK_GAP))
        .child(
            div()
                .id("dock-cover-art")
                .key_context(SHORTCUT_CONTEXT)
                .size(px(cover_size))
                .flex_none()
                .rounded(px(8.0))
                .overflow_hidden()
                .bg(bg_well)
                .border_1()
                .border_color(border)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| s.border_color(accent))
                .hint(if in_video && yt_enabled {
                    video_hint.clone()
                } else {
                    stage_hint.clone()
                })
                .on_click(cx.listener(move |app, _, window, cx| {
                    if in_video && yt_enabled {
                        app.open_current_video(window, cx);
                    } else {
                        app.dispatch(ControlAction::Music(MusicView::Stage), window, cx);
                    }
                }))
                .map(|box_el| {
                    if let Some(url) = art_url {
                        box_el.child(img(url).size_full().object_fit(ObjectFit::Cover))
                    } else if let Some(track) = &current_track {
                        box_el.child(super::cover_flow::missing_cover(&track.id))
                    } else {
                        box_el.child(icon(IconName::Disc3).size(px(20.0)).text_color(fg_muted))
                    }
                }),
        )
        .child(
            div()
                .id("dock-now-playing")
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .when_some(now_playing_hint, |column, hint| column.hint(hint))
                .child(
                    // A cut title keeps both ends: versions of one song differ at the tail.
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(fg)
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis_middle()
                        .child(media_title),
                )
                .when_some(media_sub, |column, subtitle| {
                    let line = div().flex().min_w_0().text_xs().text_color(fg_muted);
                    column.child(match &current_track {
                        Some(track) => line.child(names::artist_names("dock-artists", track, cx)),
                        None => line.child(div().truncate().child(subtitle)),
                    })
                }),
        )
        .child({
            let like_track = current_track.clone();
            let pending = like_track
                .as_ref()
                .is_some_and(|track| library::like_pending(&track.id, cx));
            div()
                .id("dock-like-btn")
                .key_context(SHORTCUT_CONTEXT)
                .relative()
                .w(px(ICON_BUTTON))
                .h(px(ICON_BUTTON))
                .flex_none()
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_color(if is_liked { accent } else { fg_muted })
                .bg(if is_liked {
                    selected_fill(accent, glass_mode, 0.14)
                } else {
                    gpui::transparent_black().into()
                })
                .hover(|s| s.bg(bg_hover).text_color(accent))
                .when(pending, |button| button.opacity(0.65))
                .when_some(like_hint, |button, hint| button.hint(hint))
                .on_click(cx.listener(move |app, _, _, cx| {
                    let Some(track) = like_track.clone() else {
                        return;
                    };
                    library::set_liked(app, track, !is_liked, cx);
                }))
                .child(icon(IconName::Heart).size(px(14.0)))
                .when(is_liked, |button| button.child(state_dot(accent)))
        })
        .when(video_button, |left| {
            left.child(
                div()
                    .id("dock-handoff-cinema")
                    .key_context(SHORTCUT_CONTEXT)
                    .w(px(VIDEO_BUTTON))
                    .h(px(26.0))
                    .flex_none()
                    .rounded(radius_sm)
                    .border_1()
                    .border_color(if in_video { accent } else { border })
                    .bg(if in_video {
                        selected_fill(accent, glass_mode, 0.16)
                    } else {
                        bg_panel
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if in_video { accent } else { fg_sec })
                    .cursor_pointer()
                    .hover(|s| s.bg(bg_hover).text_color(fg).border_color(border_strong))
                    .hint(video_hint)
                    .on_click(cx.listener(|app, _, window, cx| app.open_current_video(window, cx)))
                    .child(icon(IconName::Clapperboard).size(px(12.0)))
                    .child(app.store.t("Video", "動画")),
            )
        });
    let left_zone = match &current_track {
        Some(track) => with_track_menu(left_zone, track, TrackPlace::List, cx),
        None => left_zone.into_any_element(),
    };

    // CENTER ZONE: Transport row + Custom GPU Canvas Scrub Bar
    let orb_grad_end = rgb(mix_accent(palette.accent, palette.secondary_accent, 0.35));
    let repeat_icon = if repeat == RepeatMode::One {
        IconName::Repeat1
    } else {
        IconName::Repeat
    };
    let next_repeat = match repeat {
        RepeatMode::Off => RepeatMode::All,
        RepeatMode::All => RepeatMode::One,
        RepeatMode::One => RepeatMode::Off,
    };

    let center_zone = div()
        .when(stacked, |zone| zone.w_full())
        .when(!stacked, |zone| zone.flex_1())
        .min_w_0()
        .max_w(px(CENTER_MAX))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(3.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .gap_2()
                .child(
                    div()
                        .id("dock-shuffle")
                        .key_context(SHORTCUT_CONTEXT)
                        .relative()
                        .w(px(ICON_BUTTON))
                        .h(px(ICON_BUTTON))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_color(if shuffle { accent } else { fg_muted })
                        .bg(if shuffle {
                            selected_fill(accent, glass_mode, 0.14)
                        } else {
                            gpui::transparent_black().into()
                        })
                        .hover(|s| s.bg(bg_hover).text_color(fg))
                        .hint(hints::shuffle(shuffle, locale))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            let next = !shuffle;
                            app.run_backend(
                                move |backend| async move {
                                    backend
                                        .enqueue(EnqueueRequest {
                                            shuffle: Some(next),
                                            ..Default::default()
                                        })
                                        .await
                                },
                                |app, q, _| app.store.playback.queue = q,
                                cx,
                            );
                        }))
                        .child(icon(IconName::Shuffle).size(px(14.0)))
                        .when(shuffle, |button| button.child(state_dot(accent))),
                )
                .child(
                    div()
                        .id("dock-prev")
                        .key_context(SHORTCUT_CONTEXT)
                        .w(px(30.0))
                        .h(px(30.0))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_color(fg_sec)
                        .hover(|s| s.bg(bg_hover).text_color(fg))
                        .hint(hints::keyed(app.store.tr(Text::Previous), Text::Previous))
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.dispatch(
                                ControlAction::Playback(PlaybackCommand::Previous),
                                window,
                                cx,
                            );
                        }))
                        .child(icon(IconName::SkipBack).size(px(16.0))),
                )
                .child(
                    div()
                        .relative()
                        .w(px(34.0))
                        .h(px(34.0))
                        .flex_none()
                        .when(halo_alpha > 0.001, |wrap| {
                            let halo_d = 34.0 + halo_expand * 2.0;
                            wrap.child(
                                div()
                                    .absolute()
                                    .left(px(-halo_expand))
                                    .top(px(-halo_expand))
                                    .w(px(halo_d))
                                    .h(px(halo_d))
                                    .rounded_full()
                                    .bg(accent.alpha(halo_alpha * 0.42))
                                    .border_1()
                                    .border_color(accent.alpha(halo_alpha)),
                            )
                        })
                        .child(
                            div()
                                .id("dock-play-pause")
                                .key_context(SHORTCUT_CONTEXT)
                                .w(px(34.0))
                                .h(px(34.0))
                                .rounded_full()
                                .bg(linear_gradient(
                                    135.0,
                                    linear_color_stop(accent, 0.0),
                                    linear_color_stop(orb_grad_end, 1.0),
                                ))
                                .text_color(on_accent)
                                .shadow_sm()
                                .when(glass_mode != GlassMode::Off, |orb| {
                                    orb.shadow(glow(accent, 0.6, 16.0))
                                        .border_1()
                                        .border_color(glass::edge(glass_mode))
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|s| s.opacity(0.92))
                                .hint(play_hint)
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.dispatch(
                                        ControlAction::Playback(PlaybackCommand::Toggle),
                                        window,
                                        cx,
                                    );
                                }))
                                .child(if is_playback_loading {
                                    loading::music_wave_indicator(
                                        anim_phase,
                                        palette.on_accent,
                                        20.0,
                                        12.0,
                                    )
                                    .into_any_element()
                                } else {
                                    icon(if is_playing {
                                        IconName::Pause
                                    } else {
                                        IconName::Play
                                    })
                                    .size(px(16.0))
                                    .into_any_element()
                                }),
                        ),
                )
                .child(
                    div()
                        .id("dock-next")
                        .key_context(SHORTCUT_CONTEXT)
                        .w(px(30.0))
                        .h(px(30.0))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_color(fg_sec)
                        .hover(|s| s.bg(bg_hover).text_color(fg))
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.dispatch(
                                ControlAction::Playback(PlaybackCommand::Next),
                                window,
                                cx,
                            );
                        }))
                        .hint(hints::keyed(&next_hint, Text::Next))
                        .child(icon(IconName::SkipForward).size(px(16.0))),
                )
                .child(
                    div()
                        .id("dock-repeat")
                        .key_context(SHORTCUT_CONTEXT)
                        .relative()
                        .w(px(ICON_BUTTON))
                        .h(px(ICON_BUTTON))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_color(if repeat != RepeatMode::Off {
                            accent
                        } else {
                            fg_muted
                        })
                        .bg(if repeat != RepeatMode::Off {
                            selected_fill(accent, glass_mode, 0.14)
                        } else {
                            gpui::transparent_black().into()
                        })
                        .hover(|s| s.bg(bg_hover).text_color(fg))
                        .hint(hints::repeat(repeat, locale))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.run_backend(
                                move |backend| async move {
                                    backend
                                        .enqueue(EnqueueRequest {
                                            repeat: Some(next_repeat),
                                            ..Default::default()
                                        })
                                        .await
                                },
                                |app, q, _| app.store.playback.queue = q,
                                cx,
                            );
                        }))
                        .child(icon(repeat_icon).size(px(14.0)))
                        .when(repeat != RepeatMode::Off, |button| {
                            button.child(state_dot(accent))
                        }),
                )
                .when(ab_active, |row| {
                    row.child(
                        div()
                            .id("dock-ab-indicator")
                            .key_context(SHORTCUT_CONTEXT)
                            .h(px(22.0))
                            .px_1p5()
                            .rounded_full()
                            .bg(accent2.alpha(0.16))
                            .border_1()
                            .border_color(accent2.alpha(0.65))
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(accent2)
                            .cursor_pointer()
                            .hover(|s| s.bg(accent2.alpha(0.28)))
                            .hint(app.store.t("Clear A-B repeat", "A-B リピートを解除"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.store.ab_a_ms = None;
                                app.store.ab_b_ms = None;
                                app.run_backend(
                                    |backend| async move {
                                        backend.set_ab_loop(None, None, true).await
                                    },
                                    |app, snap, _| app.store.set_playback(snap),
                                    cx,
                                );
                            }))
                            .child(div().w(px(5.0)).h(px(5.0)).rounded_full().bg(accent2))
                            .child("A-B"),
                    )
                }),
        )
        .child({
            div()
                .w_full()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .min_w(px(42.0))
                        .flex_none()
                        .whitespace_nowrap()
                        .text_xs()
                        .text_right()
                        .text_color(if hover_pos_ms.is_some() {
                            accent
                        } else {
                            fg_muted
                        })
                        .child(format_mmss(hover_pos_ms.unwrap_or(pos_ms))),
                )
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .child(render_scrub_canvas(app, &palette, scrub_state, cx))
                        .when_some(hover_preview, |wrap, preview| {
                            let sec_col = preview
                                .section_kind
                                .map(|k| waveform::section_accent_color(&palette, k))
                                .unwrap_or_else(|| accent.into());
                            wrap.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left(relative(preview.display_ratio))
                                    .w(px(0.0))
                                    .h(px(0.0))
                                    .child(
                                        deferred(
                                            anchored()
                                                .anchor(Anchor::BottomCenter)
                                                .offset(point(px(0.0), px(-6.0)))
                                                .snap_to_window_with_margin(px(8.0))
                                                .child(
                                                    div()
                                                        .px_2()
                                                        .py(px(3.0))
                                                        .rounded(radius_sm)
                                                        .bg(bg_elevated.alpha(0.96))
                                                        .border_1()
                                                        .border_color(
                                                            if preview.snapped_to_climax {
                                                                sec_col
                                                            } else {
                                                                border_strong.into()
                                                            },
                                                        )
                                                        .shadow_lg()
                                                        .flex()
                                                        .items_center()
                                                        .gap_1p5()
                                                        .whitespace_nowrap()
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(fg)
                                                                .child(preview.time_label),
                                                        )
                                                        .when_some(
                                                            preview.section_label,
                                                            |pill, label| {
                                                                pill.child(
                                                                    div()
                                                                        .w(px(5.0))
                                                                        .h(px(5.0))
                                                                        .rounded_full()
                                                                        .bg(sec_col),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_xs()
                                                                        .font_weight(
                                                                            FontWeight::MEDIUM,
                                                                        )
                                                                        .text_color(sec_col)
                                                                        .child(label),
                                                                )
                                                            },
                                                        ),
                                                ),
                                        )
                                        .with_priority(25),
                                    ),
                            )
                        }),
                )
                .child(
                    div()
                        .min_w(px(42.0))
                        .flex_none()
                        .whitespace_nowrap()
                        .text_xs()
                        .text_color(fg_muted)
                        .child(format_mmss(dur_ms)),
                )
                .when_some(jump_label, |row, jump_label| {
                    let pill_tint = if next_drop_approaching {
                        accent
                    } else {
                        accent2
                    };
                    row.child(
                        div()
                            .id("dock-drop-jump-btn")
                            .key_context(SHORTCUT_CONTEXT)
                            .h(px(20.0))
                            .px_2()
                            .flex_none()
                            .rounded_full()
                            .border_1()
                            .border_color(if next_drop_approaching {
                                pill_tint.alpha(0.78)
                            } else {
                                border
                            })
                            .bg(if next_drop_approaching {
                                pill_tint.alpha(0.18)
                            } else {
                                bg_panel
                            })
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if next_drop_approaching {
                                pill_tint
                            } else {
                                fg_sec
                            })
                            .cursor_pointer()
                            .hover(|s| {
                                s.bg(pill_tint.alpha(0.22))
                                    .text_color(fg)
                                    .border_color(pill_tint)
                            })
                            .hint(jump_label)
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.jump_to_next_climax(cx);
                            }))
                            .child(icon(IconName::Sparkles).size(px(11.0)).text_color(
                                if next_drop_approaching {
                                    pill_tint
                                } else {
                                    accent.alpha(0.85)
                                },
                            ))
                            .when(jump_labelled, |pill| pill.child(jump_label)),
                    )
                })
        });

    // RIGHT ZONE: Speed popover, Sleep Timer popover, Stage, EQ, Queue, Mute, Volume bar
    let speed_title = app.store.t("Playback Speed", "再生速度");
    let speed_trigger = div()
        .relative()
        .child(
            div()
                .id("dock-speed-btn")
                .key_context(SHORTCUT_CONTEXT)
                .h(px(26.0))
                .px_1p5()
                .rounded(radius_sm)
                .border_1()
                .border_color(if speed_open || (rate - 1.0).abs() > 0.01 {
                    accent.alpha(0.65)
                } else {
                    border
                })
                .bg(if speed_open || (rate - 1.0).abs() > 0.01 {
                    selected_fill(accent, glass_mode, 0.14)
                } else {
                    bg_panel
                })
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if speed_open || (rate - 1.0).abs() > 0.01 {
                    accent
                } else {
                    fg_sec
                })
                .cursor_pointer()
                .hover(|s| s.bg(bg_hover).text_color(fg))
                .when(!speed_open, |button| button.hint(speed_title))
                .on_click(cx.listener(|app, _, _, cx| {
                    let next = !app.store.speed_popover_open;
                    app.store.close_popovers();
                    app.store.speed_popover_open = next;
                    cx.notify();
                }))
                .child(format_rate(rate)),
        )
        .when(speed_open, |wrap| {
            wrap.child(
                div().absolute().bottom_full().right_0().child(
                    deferred(
                        anchored()
                            .anchor(Anchor::BottomRight)
                            .offset(point(px(0.0), px(-8.0)))
                            .snap_to_window_with_margin(px(10.0))
                            .child(
                                div()
                                    .id("dock-speed-popover")
                                    .w(px(208.0))
                                    .p_2p5()
                                    .rounded(radius_lg)
                                    .bg(bg_elevated)
                                    .border_1()
                                    .border_color(border_strong)
                                    .shadow_lg()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_mouse_down_out(cx.listener(|app, _, _, cx| {
                                        app.store.speed_popover_open = false;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(fg)
                                            .child(speed_title),
                                    )
                                    .child(
                                        div().flex().flex_wrap().gap_1().children(
                                            [0.5f32, 0.75, 0.9, 1.0, 1.15, 1.25, 1.5, 1.75, 2.0]
                                                .into_iter()
                                                .map(|preset| {
                                                    let active = (rate - preset).abs() < 0.02;
                                                    let label = format_rate(preset);
                                                    div()
                                                        .id((
                                                            "speed-opt",
                                                            (preset * 100.0) as usize,
                                                        ))
                                                        .w(px(58.0))
                                                        .h(px(26.0))
                                                        .rounded(radius_sm)
                                                        .border_1()
                                                        .border_color(if active {
                                                            accent
                                                        } else {
                                                            border
                                                        })
                                                        .bg(if active {
                                                            selected_fill(accent, glass_mode, 0.18)
                                                        } else {
                                                            bg_panel
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_xs()
                                                        .font_weight(if active {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::MEDIUM
                                                        })
                                                        .text_color(if active {
                                                            accent
                                                        } else {
                                                            fg_sec
                                                        })
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(bg_hover).text_color(fg))
                                                        .on_click(cx.listener(
                                                            move |app, _, _, cx| {
                                                                app.store.speed_popover_open =
                                                                    false;
                                                                app.run_backend(
                                                                    move |backend| async move {
                                                                        backend
                                                                            .set_volume(
                                                                                None,
                                                                                None,
                                                                                Some(preset),
                                                                            )
                                                                            .await
                                                                    },
                                                                    |app, snap, _| {
                                                                        app.store
                                                                            .set_playback(snap);
                                                                    },
                                                                    cx,
                                                                );
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(label)
                                                }),
                                        ),
                                    ),
                            ),
                    )
                    .with_priority(20),
                ),
            )
        });

    let sleep_title = app.store.t("Sleep Timer", "スリープタイマー");
    let sleep_badge = if sleep_timer.active {
        if sleep_timer.mode == "end_of_track" {
            Some(app.store.t("EOT", "曲末").to_string())
        } else {
            Some(format_mmss(sleep_timer.remaining_ms))
        }
    } else {
        None
    };

    let sleep_options: [(&'static str, &'static str, &'static str, Option<u32>); 5] = [
        ("sleep-off", app.store.t("Off", "オフ"), "off", None),
        (
            "sleep-15",
            app.store.t("15 minutes", "15分"),
            "minutes",
            Some(15),
        ),
        (
            "sleep-30",
            app.store.t("30 minutes", "30分"),
            "minutes",
            Some(30),
        ),
        (
            "sleep-60",
            app.store.t("60 minutes", "60分"),
            "minutes",
            Some(60),
        ),
        (
            "sleep-eot",
            app.store.t("End of track", "この曲の終了時"),
            "end_of_track",
            None,
        ),
    ];

    let sleep_trigger = div()
        .relative()
        .child(
            div()
                .id("dock-sleep-btn")
                .key_context(SHORTCUT_CONTEXT)
                .h(px(26.0))
                .px_1p5()
                .rounded(radius_sm)
                .border_1()
                .border_color(if sleep_open || sleep_timer.active {
                    accent.alpha(0.65)
                } else {
                    border
                })
                .bg(if sleep_open || sleep_timer.active {
                    selected_fill(accent, glass_mode, 0.14)
                } else {
                    bg_panel
                })
                .flex()
                .items_center()
                .gap_1()
                .text_xs()
                .text_color(if sleep_open || sleep_timer.active {
                    accent
                } else {
                    fg_sec
                })
                .cursor_pointer()
                .hover(|s| s.bg(bg_hover).text_color(fg))
                .when(!sleep_open, |button| button.hint(sleep_title))
                .on_click(cx.listener(|app, _, _, cx| {
                    let next = !app.store.sleep_popover_open;
                    app.store.close_popovers();
                    app.store.sleep_popover_open = next;
                    cx.notify();
                }))
                .child(icon(IconName::Timer).size(px(13.0)))
                .when_some(sleep_badge.clone(), |btn, badge| btn.child(badge)),
        )
        .when(sleep_open, |wrap| {
            wrap.child(
                div().absolute().bottom_full().right_0().child(
                    deferred(
                        anchored()
                            .anchor(Anchor::BottomRight)
                            .offset(point(px(0.0), px(-8.0)))
                            .snap_to_window_with_margin(px(10.0))
                            .child(
                                div()
                                    .id("dock-sleep-popover")
                                    .w(px(188.0))
                                    .p_2p5()
                                    .rounded(radius_lg)
                                    .bg(bg_elevated)
                                    .border_1()
                                    .border_color(border_strong)
                                    .shadow_lg()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_mouse_down_out(cx.listener(|app, _, _, cx| {
                                        app.store.sleep_popover_open = false;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .pb_1()
                                            .mb_1()
                                            .border_b_1()
                                            .border_color(border)
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(fg)
                                                    .child(sleep_title),
                                            )
                                            .when_some(sleep_badge, |hdr, b| {
                                                hdr.child(
                                                    div().text_xs().text_color(accent).child(b),
                                                )
                                            }),
                                    )
                                    .children(sleep_options.into_iter().map(
                                        |(id, label, mode, mins)| {
                                            let active =
                                                sleep_option_selected(&sleep_timer, mode, mins);
                                            div()
                                                .id(id)
                                                .px_2()
                                                .py_1()
                                                .rounded(radius_sm)
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .text_xs()
                                                .text_color(if active { accent } else { fg_sec })
                                                .bg(if active {
                                                    selected_fill(accent, glass_mode, 0.14)
                                                } else {
                                                    gpui::transparent_black().into()
                                                })
                                                .cursor_pointer()
                                                .hover(|s| s.bg(bg_hover).text_color(fg))
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    app.store.sleep_popover_open = false;
                                                    let mode_str = mode.to_string();
                                                    app.run_backend(
                                                        move |backend| async move {
                                                            backend
                                                                .set_sleep_timer(mode_str, mins)
                                                                .await
                                                        },
                                                        |app, status, _| {
                                                            app.store.sleep_timer = status;
                                                        },
                                                        cx,
                                                    );
                                                    cx.notify();
                                                }))
                                                .child(label)
                                        },
                                    )),
                            ),
                    )
                    .with_priority(20),
                ),
            )
        });

    let vol_icon = volume::icon_for(shown_volume);

    let right_zone = div()
        .flex_none()
        .when(!stacked, |zone| zone.ml_auto())
        .flex()
        .items_center()
        .gap(px(TOOL_GAP))
        .when_some(output, |zone, badge| {
            let tone = if badge.call_quality() {
                rgb(palette.warning)
            } else {
                fg_muted
            };
            zone.child(
                div()
                    .w(px(OUTPUT_SLOT))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .child(
                        div()
                            .id("dock-output-badge")
                            .key_context(SHORTCUT_CONTEXT)
                            .h(px(26.0))
                            .min_w_0()
                            .max_w_full()
                            .px_1p5()
                            .rounded(radius_sm)
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .text_color(tone)
                            .cursor_pointer()
                            .hover(|s| s.bg(bg_hover).text_color(fg))
                            .hint(badge.hint(locale))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.dispatch(
                                    ControlAction::SettingsTab(SettingsTab::Audio),
                                    window,
                                    cx,
                                );
                            }))
                            .child(icon(badge.icon()).size(px(12.0)))
                            .child(div().min_w_0().truncate().child(badge.label(locale))),
                    ),
            )
        })
        .child(speed_trigger)
        .child(sleep_trigger)
        .when(navigation, |zone| {
            zone.child(
                div()
                    .id("dock-stage-btn")
                    .key_context(SHORTCUT_CONTEXT)
                    .w(px(ICON_BUTTON))
                    .h(px(ICON_BUTTON))
                    .rounded(radius_sm)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_color(if stage_active { accent } else { fg_sec })
                    .bg(if stage_active {
                        selected_fill(accent, glass_mode, 0.16)
                    } else {
                        gpui::transparent_black().into()
                    })
                    .hover(|s| s.bg(bg_hover).text_color(fg))
                    .hint(stage_hint)
                    .on_click(cx.listener(|app, _, window, cx| {
                        app.dispatch(ControlAction::Music(MusicView::Stage), window, cx);
                    }))
                    .child(icon(IconName::Disc3).size(px(14.0))),
            )
            .child(
                div()
                    .id("dock-eq-btn")
                    .key_context(SHORTCUT_CONTEXT)
                    .w(px(ICON_BUTTON))
                    .h(px(ICON_BUTTON))
                    .rounded(radius_sm)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_color(if eq_active { accent } else { fg_sec })
                    .bg(if eq_active {
                        selected_fill(accent, glass_mode, 0.16)
                    } else {
                        gpui::transparent_black().into()
                    })
                    .hover(|s| s.bg(bg_hover).text_color(fg))
                    .hint(eq_hint)
                    .on_click(cx.listener(|app, _, window, cx| {
                        app.dispatch(ControlAction::Music(MusicView::Eq), window, cx);
                    }))
                    .child(icon(IconName::SlidersHorizontal).size(px(14.0))),
            )
        })
        .child(
            div()
                .id("dock-queue-btn")
                .key_context(SHORTCUT_CONTEXT)
                .w(px(ICON_BUTTON))
                .h(px(ICON_BUTTON))
                .rounded(radius_sm)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_color(if queue_active { accent } else { fg_sec })
                .bg(if queue_active {
                    selected_fill(accent, glass_mode, 0.16)
                } else {
                    gpui::transparent_black().into()
                })
                .hover(|s| s.bg(bg_hover).text_color(fg))
                .hint(queue_hint)
                .on_click(cx.listener(|app, _, window, cx| {
                    app.store.close_popovers();
                    app.dispatch(ControlAction::Toggle(Overlay::Queue), window, cx);
                }))
                .child(icon(IconName::ListMusic).size(px(14.0))),
        )
        .when(volume_rail == Some(volume::RailSize::Regular), |zone| {
            zone.child(div().w(px(1.0)).h(px(18.0)).mx_0p5().bg(border))
        })
        .child(
            div()
                .id("dock-mute-btn")
                .key_context(SHORTCUT_CONTEXT)
                .w(px(ICON_BUTTON))
                .h(px(ICON_BUTTON))
                .rounded(radius_sm)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_color(if muted { rgb(palette.danger) } else { fg_sec })
                .hover(|s| s.bg(bg_hover).text_color(fg))
                .hint(mute_hint)
                .on_click(cx.listener(|app, _, window, cx| {
                    app.dispatch(
                        ControlAction::Playback(PlaybackCommand::ToggleMute),
                        window,
                        cx,
                    );
                }))
                .child(icon(vol_icon).size(px(15.0))),
        )
        .when_some(volume_rail, |zone, size| {
            zone.child(render_volume_canvas(
                app,
                &palette,
                volume::WheelStep::Fine,
                size,
                cx,
            ))
        });

    let (root_bg, root_edge) = if glass_mode == GlassMode::Off {
        (Background::from(bg_elevated.alpha(0.94)), border)
    } else {
        (
            glass::surface(&palette, glass_mode, Surface::Chrome),
            glass::edge(glass_mode),
        )
    };

    let root = div()
        .w_full()
        .flex_none()
        .bg(root_bg)
        .border_t_1()
        .border_color(root_edge)
        .flex();
    if stacked {
        root.flex_col()
            .px(px(STACKED_EDGE))
            .py_1()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(left_zone)
                    .child(right_zone),
            )
            .child(center_zone)
    } else {
        // The tools' auto margin takes whatever a capped scrubber leaves, which keeps the
        // transport where `DockRow` put it.
        root.h(px(72.0))
            .px(px(EDGE))
            .items_center()
            .gap(px(ZONE_GAP))
            .child(left_zone)
            .child(center_zone)
            .child(right_zone)
    }
}

#[cfg(test)]
mod tests {
    use rytm_core::{
        TrackWaveformMap, WaveformFxMode, WaveformSection, WaveformSectionKind, WaveformUpdate,
    };

    use super::{
        MAX_SCRUB_BARS, SleepTimerStatus, active_scrub_hover_ratio, loading_sweep_width,
        play_halo_metrics, resolve_scrub_hover_preview, sample_scrub_bar, scrub_bar_count,
        sleep_option_selected, snap_climax_seek_ms, thumb_center_x, waveform_bar_height,
    };
    use crate::state::IndexedWaveform;

    #[test]
    fn the_selected_sleep_preset_does_not_change_with_the_remaining_time() {
        let mut status = SleepTimerStatus::default();
        assert!(sleep_option_selected(&status, "off", None));
        status.active = true;
        for alias in ["minutes", "duration", "countdown"] {
            status.mode = alias.into();
            for selected in [15, 30, 60] {
                status.minutes = Some(selected);
                status.remaining_ms = 26_000;
                for row in [15, 30, 60] {
                    assert_eq!(
                        sleep_option_selected(&status, "minutes", Some(row)),
                        selected == row
                    );
                }
                assert!(!sleep_option_selected(&status, "off", None));
            }
        }
        status.mode = "end_of_track".into();
        status.minutes = None;
        assert!(sleep_option_selected(&status, "end_of_track", None));
        assert!(!sleep_option_selected(&status, "minutes", Some(15)));
    }

    #[test]
    fn up_next_preserves_duplicate_positions_and_shuffle_order() {
        let mut pb = rytm_core::PlaybackSnapshot::default();
        pb.queue.items = ["same", "now", "same", "other"]
            .into_iter()
            .map(|id| rytm_core::Track {
                id: id.into(),
                ..Default::default()
            })
            .collect();
        pb.queue.current_index = Some(1);
        pb.next_track_id = Some("same".into());
        assert_eq!(super::next_queued_index(&pb), Some(2));
        pb.queue.shuffle = true;
        pb.next_queue_index = Some(2);
        assert!(std::ptr::eq(
            super::next_queued_track(&pb).unwrap(),
            &pb.queue.items[2]
        ));
        pb.next_queue_index = Some(3);
        pb.next_track_id = None;
        assert_eq!(super::next_queued_index(&pb), Some(3));
        pb.next_queue_index = None;
        assert_eq!(super::next_queued_index(&pb), None);
        pb.queue.repeat = rytm_core::RepeatMode::One;
        assert_eq!(super::next_queued_index(&pb), Some(1));
    }

    fn mk_test_waveform(is_complete: bool, covered_ms: u64) -> IndexedWaveform {
        let bin_count = 100_usize;
        let mut peaks = vec![40_u8; bin_count];
        let mut low = vec![30_u8; bin_count];
        let mut mid = vec![80_u8; bin_count];
        let mut high = vec![20_u8; bin_count];
        for i in 30..45 {
            peaks[i] = 220;
            low[i] = 200;
            mid[i] = 140;
            high[i] = 90;
        }
        IndexedWaveform::from_update(WaveformUpdate {
            track_id: "track-dock-test".to_string(),
            playback_epoch: Some("e1".to_string()),
            map: TrackWaveformMap {
                version: rytm_core::WAVEFORM_VERSION,
                revision: 1,
                duration_ms: 100_000,
                covered_ms,
                bin_width_ms: 1_000,
                is_complete,
                peaks,
                low,
                mid,
                high,
                vocal: vec![60_u8; bin_count],
                bpm: Some(128.0),
                beat_offset_ms: 0,
                beat_times_ms: vec![0, 500, 1000],
                sections: vec![
                    WaveformSection {
                        start_ms: 0,
                        end_ms: 10_000,
                        kind: WaveformSectionKind::Intro,
                        intensity: 60,
                    },
                    WaveformSection {
                        start_ms: 10_000,
                        end_ms: 30_000,
                        kind: WaveformSectionKind::Verse,
                        intensity: 110,
                    },
                    WaveformSection {
                        start_ms: 30_000,
                        end_ms: 45_000,
                        kind: WaveformSectionKind::Chorus,
                        intensity: 210,
                    },
                    WaveformSection {
                        start_ms: 60_000,
                        end_ms: 80_000,
                        kind: WaveformSectionKind::Drop,
                        intensity: 240,
                    },
                ],
                peak_drop_ms: Some(60_000),
                climax_ms: Some(30_000),
                dynamic_range_db: Some(8.5),
            },
        })
    }

    #[test]
    fn narrow_canvas_geometry_never_panics() {
        let sizes = [0.0_f32, 2.0, 6.0, 8.0, 12.0, 24.0];
        for &size in &sizes {
            let bar = waveform_bar_height(0.75, size);
            if size < 7.0 {
                assert_eq!(bar, None);
            } else {
                let h = bar.expect("waveform height above minimum");
                assert!(h >= 3.0 && h <= size - 4.0);
            }

            let sweep = loading_sweep_width(size);
            if size < 24.0 {
                assert_eq!(sweep, None);
            } else {
                assert_eq!(sweep, Some(24.0));
            }

            for thumb_d in [8.0_f32, 11.0, 12.0] {
                for ratio in [0.0_f32, 0.5, 1.0] {
                    let cx = thumb_center_x(ratio, size, thumb_d);
                    if size < thumb_d {
                        assert_eq!(cx, None);
                    } else {
                        let x = cx.expect("thumb center within canvas");
                        assert!(x >= thumb_d * 0.5 && x <= size - thumb_d * 0.5);
                    }
                }
            }
        }
    }

    #[test]
    fn scrub_bar_count_respects_cap_and_narrow_widths() {
        assert_eq!(scrub_bar_count(0.0), 0);
        assert_eq!(scrub_bar_count(2.0), 0);
        assert_eq!(scrub_bar_count(-10.0), 0);
        assert_eq!(scrub_bar_count(f32::NAN), 0);
        assert_eq!(scrub_bar_count(f32::INFINITY), 0);

        for width in [3.0_f32, 10.0, 40.0, 160.0, 480.0, 600.0, 1600.0] {
            let count = scrub_bar_count(width);
            assert!((1..=MAX_SCRUB_BARS).contains(&count));
        }
        assert_eq!(scrub_bar_count(1600.0), MAX_SCRUB_BARS);
    }

    #[test]
    fn real_waveform_bar_sampling_handles_partial_empty_and_narrow_inputs() {
        let partial = mk_test_waveform(false, 50_000);
        let bar_count = 100;

        // Inside Chorus (30s..45s), measured and marked as climax
        let chorus_bar = sample_scrub_bar(Some(&partial), 35, bar_count, 100_000);
        assert!(chorus_bar.is_measured);
        assert!(chorus_bar.is_climax);
        assert!(chorus_bar.amp > 0.7);
        assert!(chorus_bar.low > chorus_bar.high);

        let narrow = sample_scrub_bar(Some(&partial), 0, scrub_bar_count(3.0), 100_000);
        let expected = ((35.0_f32 * 40.0_f32.powi(2) + 15.0 * 220.0_f32.powi(2)) / 50.0).sqrt();
        assert!(narrow.is_measured);
        assert!((narrow.amp - expected / 255.0).abs() < 1e-6);

        // Tail past covered_ms (50s) falls back to deterministic ghost silhouette
        let tail_bar = sample_scrub_bar(Some(&partial), 70, bar_count, 100_000);
        assert!(!tail_bar.is_measured);
        assert!(tail_bar.amp.is_finite() && (0.0..=1.0).contains(&tail_bar.amp));

        // Empty map and None map stay finite and non-panicking
        let empty = IndexedWaveform::from_update(WaveformUpdate {
            track_id: "empty".to_string(),
            playback_epoch: None,
            map: TrackWaveformMap::default(),
        });
        for i in 0..10 {
            let s_empty = sample_scrub_bar(Some(&empty), i, 10, 0);
            let s_none = sample_scrub_bar(None, i, 10, 120_000);
            assert!(!s_empty.is_measured && s_empty.amp.is_finite());
            assert!(!s_none.is_measured && s_none.amp.is_finite());
        }
        let zero_count = sample_scrub_bar(Some(&partial), 0, 0, 100_000);
        assert!(!zero_count.is_measured && zero_count.amp.is_finite());
    }

    #[test]
    fn hover_section_resolution_and_climax_magnet_behave_as_specified() {
        let mut wf = mk_test_waveform(true, 100_000);
        let canvas_w = 500.0_f32;
        let dur_ms = 100_000_u64;

        // Verse hover at 0.20 (20_000ms) -> not near climax start
        let en =
            resolve_scrub_hover_preview(Some(&wf), 0.20, canvas_w, dur_ms, dur_ms, false, false)
                .expect("valid hover preview");
        assert_eq!(en.time_label, "0:20");
        assert_eq!(en.section_label, Some("Verse"));
        assert!(!en.snapped_to_climax);

        let ja =
            resolve_scrub_hover_preview(Some(&wf), 0.20, canvas_w, dur_ms, dur_ms, true, false)
                .expect("valid ja hover preview");
        assert_eq!(ja.section_label, Some("Aメロ"));

        // Near Chorus start (0.30 * 500 = 150px); 154px => ratio 0.308 (4px away <= 6px magnet)
        let snapped =
            resolve_scrub_hover_preview(Some(&wf), 0.308, canvas_w, dur_ms, dur_ms, true, false)
                .expect("snapped chorus preview");
        assert!(snapped.snapped_to_climax);
        assert_eq!(snapped.target_ms, 30_000);
        assert_eq!(snapped.time_label, "0:30");
        assert_eq!(snapped.section_label, Some("サビ"));

        // Alt held disables magnet snap
        let unsnapped =
            resolve_scrub_hover_preview(Some(&wf), 0.308, canvas_w, dur_ms, dur_ms, true, true)
                .expect("alt-held unsnapped preview");
        assert!(!unsnapped.snapped_to_climax);
        assert_eq!(unsnapped.target_ms, 30_800);

        assert_eq!(
            snap_climax_seek_ms(Some(&wf), 0.590, canvas_w, dur_ms, dur_ms, false),
            (59_000, None)
        );
        wf.sections
            .retain(|s| s.kind != WaveformSectionKind::Chorus);
        let (drop_ms, drop_ratio) =
            snap_climax_seek_ms(Some(&wf), 0.590, canvas_w, dur_ms, dur_ms, false);
        assert_eq!(drop_ms, 60_000);
        assert_eq!(drop_ratio, Some(0.6));

        // Edge inputs never panic
        assert_eq!(
            resolve_scrub_hover_preview(
                Some(&wf),
                f32::NAN,
                canvas_w,
                dur_ms,
                dur_ms,
                false,
                false
            ),
            None
        );
        assert_eq!(
            resolve_scrub_hover_preview(Some(&wf), 0.5, canvas_w, 0, 0, false, false),
            None
        );
    }

    #[test]
    fn hover_preview_suppresses_when_window_not_hovered_and_not_dragging() {
        let wf = mk_test_waveform(true, 100_000);
        let canvas_w = 500.0_f32;
        let dur_ms = 100_000_u64;

        let suppressed = active_scrub_hover_ratio(Some(0.25), false, false).and_then(|hr| {
            resolve_scrub_hover_preview(Some(&wf), hr, canvas_w, dur_ms, dur_ms, false, false)
        });
        assert_eq!(suppressed, None);

        let while_dragging = active_scrub_hover_ratio(Some(0.25), false, true).and_then(|hr| {
            resolve_scrub_hover_preview(Some(&wf), hr, canvas_w, dur_ms, dur_ms, false, false)
        });
        assert!(while_dragging.is_some());

        let while_hovered = active_scrub_hover_ratio(Some(0.25), true, false).and_then(|hr| {
            resolve_scrub_hover_preview(Some(&wf), hr, canvas_w, dur_ms, dur_ms, false, false)
        });
        assert!(while_hovered.is_some());
    }

    #[test]
    fn play_halo_metrics_respects_playback_and_fx_modes() {
        assert_eq!(
            play_halo_metrics(false, WaveformFxMode::Dynamic, 1.0),
            (0.0, 0.0)
        );
        assert_eq!(
            play_halo_metrics(true, WaveformFxMode::Off, 1.0),
            (0.0, 0.0)
        );
        assert_eq!(
            play_halo_metrics(true, WaveformFxMode::Dynamic, f32::NAN),
            (0.0, 0.0)
        );

        let (dyn_exp, dyn_alpha) = play_halo_metrics(true, WaveformFxMode::Dynamic, 1.0);
        let (sub_exp, sub_alpha) = play_halo_metrics(true, WaveformFxMode::Subtle, 0.35);
        let (sub_raw_exp, sub_raw_alpha) = play_halo_metrics(true, WaveformFxMode::Subtle, 1.0);

        assert!(dyn_exp > sub_exp && sub_exp > 0.0);
        assert!((sub_alpha - dyn_alpha * 0.35).abs() < 1e-4);
        assert!((sub_raw_exp - sub_exp).abs() < 1e-4);
        assert!((sub_raw_alpha - sub_alpha).abs() < 1e-4);
    }
}
