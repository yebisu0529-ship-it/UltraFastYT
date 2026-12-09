use gpui::{
    Anchor, Bounds, Context, Corners, DispatchPhase, FontWeight, HitboxBehavior,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ObjectFit, PaintQuad, ParentElement, Pixels, StatefulInteractiveElement, Styled, StyledImage,
    Window, anchored, canvas, deferred, div, fill, img, linear_color_stop, linear_gradient, point,
    prelude::FluentBuilder as _, px, rgb, size,
};
use gpui_component::tooltip::Tooltip;
use rytm_core::{AppAxis, PlaybackSnapshot, PlaybackStatus, RepeatMode, SponsorSegment, Track};
use rytm_server::EnqueueRequest;

use crate::{
    app::{ControlAction, Overlay, UltraFastApp},
    components::{SHORTCUT_CONTEXT, loading},
    http_client::sized_cover_url,
    i18n::Text,
    icons::{IconName, icon},
    state::{MusicView, PlaybackCommand},
    theme::{RytmThemePalette, mix_accent},
};

pub(crate) fn next_queued_track(pb: &PlaybackSnapshot) -> Option<&Track> {
    if let Some(next_id) = pb.next_track_id.as_deref()
        && let Some(track) = pb.queue.items.iter().find(|t| t.id == next_id)
    {
        return Some(track);
    }
    if pb.queue.shuffle || pb.queue.items.is_empty() {
        return None;
    }
    let current_idx = pb.queue.current_index.or_else(|| {
        pb.current_track
            .as_ref()
            .and_then(|cur| pb.queue.items.iter().position(|t| t.id == cur.id))
    })?;
    if current_idx + 1 < pb.queue.items.len() {
        pb.queue.items.get(current_idx + 1)
    } else if pb.queue.repeat == RepeatMode::All && pb.queue.items.len() > 1 {
        pb.queue.items.first()
    } else {
        None
    }
}

fn current_palette(app: &UltraFastApp) -> RytmThemePalette {
    let state = &app.store.playback;
    let art =
        (state.current_track.is_some() || state.current_video.is_some()).then_some(&state.palette);
    RytmThemePalette::resolve(&app.store.config, art)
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

fn rounded_quad(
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

fn render_scrub_canvas(
    app: &UltraFastApp,
    palette: &RytmThemePalette,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement {
    let pos_ms = app.store.playback_position_ms();
    let dur_ms = app.store.playback.duration_ms;
    let buf_ms = app.store.playback.buffered_ms;
    let hover_ratio = app.store.scrub_hover_ratio;
    let dragging = app.store.scrub_dragging;
    let segments: Vec<SponsorSegment> = app.store.sponsor_segments.clone();
    let ab_pair = app.store.playback.ab_loop.or_else(|| {
        app.store
            .ab_a_ms
            .map(|a| (a, app.store.ab_b_ms.unwrap_or(a)))
    });
    let accent = rgb(palette.accent);
    let accent2 = rgb(palette.secondary_accent);
    let rail_bg = rgb(palette.border);
    let buf_bg = rgb(palette.secondary_text).alpha(0.32);
    let wave_idle = rgb(palette.muted_text).alpha(0.28);
    let fg = rgb(palette.foreground);
    let is_playing = app.store.playback.status == PlaybackStatus::Playing;
    let is_loading = app.store.playback.status == PlaybackStatus::Loading;
    let anim_phase = app.store.anim_phase;
    let spectrum_peak = app.store.spectrum.peak;
    let media_seed: u64 = app
        .store
        .playback
        .current_track
        .as_ref()
        .map(|t| {
            t.id.as_bytes()
                .iter()
                .fold(17u64, |acc, b| acc.wrapping_mul(31).wrapping_add(*b as u64))
        })
        .or_else(|| {
            app.store.playback.current_video.as_ref().map(|v| {
                v.id.as_bytes()
                    .iter()
                    .fold(29u64, |acc, b| acc.wrapping_mul(31).wrapping_add(*b as u64))
            })
        })
        .unwrap_or(42);

    let entity = cx.entity().downgrade();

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
            if w <= 2.0 || h <= 2.0 {
                return;
            }
            let hovered = hitbox.is_hovered(window) || dragging;
            let rail_h = if hovered { 5.0 } else { 4.0 };
            let rail_y = bounds.origin.y + px((h - rail_h) * 0.5);

            // Subtle studio waveform silhouette behind the rail
            let bar_count = ((w / 5.0) as usize).clamp(16, 96);
            let step = w / bar_count as f32;
            let bar_w = (step * 0.48).max(1.5);
            if h >= 7.0 {
                for i in 0..bar_count {
                    let frac = (i as f32 + 0.5) / bar_count as f32;
                    let hash = media_seed
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add((i as u64).wrapping_mul(1442695040888963407));
                    let norm = ((hash >> 33) as f32) / (u32::MAX as f32);
                    let amp = (0.25 + norm * 0.75)
                        * if is_playing {
                            1.0 + spectrum_peak * 0.15
                        } else {
                            0.8
                        };
                    let Some(bar_h) = waveform_bar_height(amp, h) else {
                        continue;
                    };
                    let bx = bounds.origin.x + px(i as f32 * step + (step - bar_w) * 0.5);
                    let by = bounds.origin.y + px((h - bar_h) * 0.5);
                    let color = if frac <= display_ratio {
                        accent.alpha(if hovered { 0.36 } else { 0.22 })
                    } else {
                        wave_idle
                    };
                    window.paint_quad(rounded_quad(
                        Bounds::new(point(bx, by), size(px(bar_w), px(bar_h))),
                        px(1.0),
                        color,
                    ));
                }
            }

            // Base rail
            window.paint_quad(rounded_quad(
                Bounds::new(point(bounds.origin.x, rail_y), size(px(w), px(rail_h))),
                px(rail_h * 0.5),
                rail_bg,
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

            // SponsorBlock colored segment overlays
            if dur_ms > 0 {
                for seg in &segments {
                    let s0 = (seg.start_ms as f32 / dur_ms as f32).clamp(0.0, 1.0);
                    let s1 = (seg.end_ms as f32 / dur_ms as f32).clamp(s0, 1.0);
                    let sw = ((s1 - s0) * w).max(2.0);
                    window.paint_quad(rounded_quad(
                        Bounds::new(
                            point(bounds.origin.x + px(s0 * w), rail_y),
                            size(px(sw), px(rail_h)),
                        ),
                        px(rail_h * 0.5),
                        rgb(sponsor_color(&seg.category)).alpha(0.82),
                    ));
                }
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

            // A-B Loop highlight + tick markers
            if dur_ms > 0
                && let Some((a_ms, b_ms)) = ab_pair
            {
                let a_frac = (a_ms as f32 / dur_ms as f32).clamp(0.0, 1.0);
                let b_frac = (b_ms as f32 / dur_ms as f32).clamp(a_frac, 1.0);
                if b_frac > a_frac {
                    window.paint_quad(rounded_quad(
                        Bounds::new(
                            point(bounds.origin.x + px(a_frac * w), rail_y - px(1.0)),
                            size(px(((b_frac - a_frac) * w).max(2.0)), px(rail_h + 2.0)),
                        ),
                        px(2.0),
                        accent2.alpha(0.45),
                    ));
                }
                if h > 4.0 {
                    for frac in [a_frac, b_frac] {
                        window.paint_quad(rounded_quad(
                            Bounds::new(
                                point(
                                    bounds.origin.x + px(frac * w - 1.0),
                                    bounds.origin.y + px(2.0),
                                ),
                                size(px(2.5), px(h - 4.0)),
                            ),
                            px(1.0),
                            accent2,
                        ));
                    }
                }
            }

            // Hover seek ghost hairline
            if hovered
                && !dragging
                && h > 6.0
                && let Some(hr) = hover_ratio
            {
                let hx = bounds.origin.x + px(hr * w);
                window.paint_quad(rounded_quad(
                    Bounds::new(
                        point(hx - px(1.0), bounds.origin.y + px(3.0)),
                        size(px(2.0), px(h - 6.0)),
                    ),
                    px(1.0),
                    fg.alpha(0.55),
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

            // Mouse interaction for click/drag scrub
            let e_down = entity.clone();
            let hb_down = hitbox.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                    return;
                }
                if !hb_down.is_hovered(window) || dur_ms == 0 || w <= 1.0 {
                    return;
                }
                let x_px: f32 = (event.position.x - bounds.origin.x).into();
                let ratio = (x_px / w).clamp(0.0, 1.0);
                let target_ms = (ratio as f64 * dur_ms as f64).round() as u64;
                let _ = e_down.update(cx, |app, cx| {
                    app.store.scrub_dragging = true;
                    app.store.scrub_hover_ratio = Some(ratio);
                    app.playback(PlaybackCommand::Seek(target_ms), cx);
                    cx.notify();
                });
                cx.stop_propagation();
            });

            let e_move = entity.clone();
            let hb_move = hitbox.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || w <= 1.0 {
                    return;
                }
                let x_px: f32 = (event.position.x - bounds.origin.x).into();
                let ratio = (x_px / w).clamp(0.0, 1.0);
                let is_over = hb_move.is_hovered(window);
                let _ = e_move.update(cx, |app, cx| {
                    if app.store.scrub_dragging || is_over {
                        app.store.scrub_hover_ratio = Some(ratio);
                        cx.notify();
                    } else if app.store.scrub_hover_ratio.is_some() {
                        app.store.scrub_hover_ratio = None;
                        cx.notify();
                    }
                });
            });

            let e_up = entity;
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _window, cx| {
                if phase != DispatchPhase::Bubble || event.button != MouseButton::Left || w <= 1.0 {
                    return;
                }
                let x_px: f32 = (event.position.x - bounds.origin.x).into();
                let ratio = (x_px / w).clamp(0.0, 1.0);
                let _ = e_up.update(cx, |app, cx| {
                    if app.store.scrub_dragging {
                        app.store.scrub_dragging = false;
                        if dur_ms > 0 {
                            let target_ms = (ratio as f64 * dur_ms as f64).round() as u64;
                            app.playback(PlaybackCommand::Seek(target_ms), cx);
                        }
                        cx.notify();
                    }
                });
            });
        },
    )
    .flex_1()
    .h(px(20.0))
    .cursor_pointer()
}

fn render_volume_canvas(
    app: &UltraFastApp,
    palette: &RytmThemePalette,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement {
    let volume = if app.store.playback.muted {
        0.0
    } else {
        app.store.playback.volume.clamp(0.0, 1.0)
    };
    let accent = rgb(palette.accent);
    let rail_bg = rgb(palette.border);
    let fg = rgb(palette.foreground);
    let entity = cx.entity().downgrade();

    canvas(
        move |bounds, window, _cx| {
            let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
            (bounds, hitbox)
        },
        move |bounds, (_, hitbox), window, _cx| {
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            if w <= 2.0 || h <= 2.0 {
                return;
            }
            let hovered = hitbox.is_hovered(window);
            let rail_h = 4.0;
            let rail_y = bounds.origin.y + px((h - rail_h) * 0.5);
            window.paint_quad(rounded_quad(
                Bounds::new(point(bounds.origin.x, rail_y), size(px(w), px(rail_h))),
                px(2.0),
                rail_bg,
            ));
            if volume > 0.005 {
                window.paint_quad(rounded_quad(
                    Bounds::new(
                        point(bounds.origin.x, rail_y),
                        size(px((w * volume).max(4.0)), px(rail_h)),
                    ),
                    px(2.0),
                    accent,
                ));
            }
            let thumb_d = if hovered { 11.0 } else { 8.0 };
            if let Some(tx_offset) = thumb_center_x(volume, w, thumb_d) {
                let tx = bounds.origin.x + px(tx_offset);
                let ty = bounds.origin.y + px(h * 0.5);
                window.paint_quad(rounded_quad(
                    Bounds::new(
                        point(tx - px(thumb_d * 0.5), ty - px(thumb_d * 0.5)),
                        size(px(thumb_d), px(thumb_d)),
                    ),
                    px(thumb_d * 0.5),
                    if hovered { fg } else { accent },
                ));
            }

            let e_down = entity.clone();
            let hb_down = hitbox.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                    return;
                }
                if !hb_down.is_hovered(window) || w <= 1.0 {
                    return;
                }
                let x_px: f32 = (event.position.x - bounds.origin.x).into();
                let next_vol = (x_px / w).clamp(0.0, 1.0);
                let _ = e_down.update(cx, |app, cx| {
                    app.store.playback.volume = next_vol;
                    app.store.playback.muted = false;
                    app.run_backend(
                        move |backend| async move {
                            backend.set_volume(Some(next_vol), Some(false), None).await
                        },
                        |app, snap, _| app.store.set_playback(snap),
                        cx,
                    );
                    cx.notify();
                });
                cx.stop_propagation();
            });

            let e_move = entity;
            let hb_move = hitbox;
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || event.pressed_button != Some(MouseButton::Left)
                {
                    return;
                }
                if !hb_move.is_hovered(window) || w <= 1.0 {
                    return;
                }
                let x_px: f32 = (event.position.x - bounds.origin.x).into();
                let next_vol = (x_px / w).clamp(0.0, 1.0);
                let _ = e_move.update(cx, |app, cx| {
                    app.store.playback.volume = next_vol;
                    app.store.playback.muted = false;
                    app.run_backend(
                        move |backend| async move {
                            backend.set_volume(Some(next_vol), Some(false), None).await
                        },
                        |app, snap, _| app.store.set_playback(snap),
                        cx,
                    );
                    cx.notify();
                });
            });
        },
    )
    .w(px(76.0))
    .h(px(22.0))
    .cursor_pointer()
}

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement {
    let scale = window.scale_factor();
    let palette = current_palette(app);
    let accent = rgb(palette.accent);
    let accent2 = rgb(palette.secondary_accent);
    let on_accent = rgb(palette.on_accent);
    let bg_elevated = rgb(palette.elevated);
    let bg_panel = rgb(palette.panel);
    let bg_well = rgb(palette.well);
    let bg_hover = rgb(palette.hover);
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
        .unwrap_or_else(|| app.store.tr(Text::NothingPlaying).to_string());
    let media_sub = current_track
        .as_ref()
        .map(|t| t.artist.clone())
        .or_else(|| current_video.as_ref().map(|v| v.channel.clone()))
        .unwrap_or_else(|| app.store.t("Ready for playback", "再生待機中").to_string());
    let art_url = current_track
        .as_ref()
        .map(|t| t.thumbnail_url.as_str())
        .or_else(|| current_video.as_ref().map(|v| v.thumbnail_url.as_str()))
        .and_then(|raw| sized_cover_url(raw, 48.0, scale));
    let next_tooltip =
        next_queued_track(pb).map(|t| format!("{}: {}", app.store.t("Next", "次"), t.title));
    let media_id = current_track
        .as_ref()
        .map(|t| t.id.clone())
        .or_else(|| current_video.as_ref().map(|v| v.id.clone()));

    let is_liked = current_track
        .as_ref()
        .is_some_and(|t| t.is_liked || app.store.liked.iter().any(|l| l.id == t.id));
    let axis = app.store.axis;
    let yt_enabled = app.store.config.youtube_axis_enabled;
    let shuffle = pb.queue.shuffle;
    let repeat = pb.queue.repeat;
    let rate = pb.playback_rate;
    let muted = pb.muted || pb.volume <= 0.001;
    let vol = pb.volume;
    let ab_active = pb.ab_loop.is_some() || app.store.ab_a_ms.is_some();
    let pos_ms = app.store.playback_position_ms();
    let dur_ms = pb.duration_ms;
    let hover_pos_ms = app
        .store
        .scrub_hover_ratio
        .filter(|_| dur_ms > 0)
        .map(|r| (r as f64 * dur_ms as f64).round() as u64);

    let speed_open = app.store.speed_popover_open;
    let sleep_open = app.store.sleep_popover_open;
    let sleep_timer = app.store.sleep_timer.clone();
    let stage_active = axis == AppAxis::Music && app.store.music_view == MusicView::Stage;
    let eq_active = axis == AppAxis::Music && app.store.music_view == MusicView::Eq;
    let queue_active = app.store.queue_open;

    // LEFT ZONE: 48x48 cover art + title/artist + Like heart + Cinema handoff V
    let left_zone = div()
        .w(px(280.0))
        .flex_none()
        .min_w_0()
        .flex()
        .items_center()
        .gap_2p5()
        .child(
            div()
                .id("dock-cover-art")
                .key_context(SHORTCUT_CONTEXT)
                .w(px(48.0))
                .h(px(48.0))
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
                .on_click(cx.listener(|app, _, window, cx| {
                    app.dispatch(ControlAction::Music(MusicView::Stage), window, cx);
                }))
                .map(|box_el| {
                    if let Some(url) = art_url {
                        box_el.child(img(url).size_full().object_fit(ObjectFit::Cover))
                    } else {
                        box_el.child(icon(IconName::Disc3).size(px(20.0)).text_color(fg_muted))
                    }
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(fg)
                        .truncate()
                        .child(media_title),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(fg_muted)
                        .truncate()
                        .child(media_sub),
                ),
        )
        .child({
            let like_track = current_track.clone();
            div()
                .id("dock-like-btn")
                .key_context(SHORTCUT_CONTEXT)
                .w(px(28.0))
                .h(px(28.0))
                .flex_none()
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_color(if is_liked { accent } else { fg_muted })
                .bg(if is_liked {
                    accent.alpha(0.14)
                } else {
                    gpui::transparent_black().into()
                })
                .hover(|s| s.bg(bg_hover).text_color(accent))
                .on_click(cx.listener(move |app, _, _, cx| {
                    let Some(track) = like_track.clone() else {
                        return;
                    };
                    let tid = track.id.clone();
                    app.run_backend(
                        move |backend| async move { backend.toggle_like(track).await },
                        move |app, liked, _| {
                            if let Some(cur) = app.store.playback.current_track.as_mut()
                                && cur.id == tid
                            {
                                cur.is_liked = liked;
                            }
                            if !liked {
                                app.store.liked.retain(|t| t.id != tid);
                            }
                        },
                        cx,
                    );
                }))
                .child(icon(IconName::Heart).size(px(14.0)))
        })
        .when(yt_enabled, |left| {
            let handoff_id = media_id.clone();
            let handoff_pos = pos_ms;
            let to_axis = if axis == AppAxis::Music {
                AppAxis::YouTube
            } else {
                AppAxis::Music
            };
            left.child(
                div()
                    .id("dock-handoff-cinema")
                    .key_context(SHORTCUT_CONTEXT)
                    .h(px(26.0))
                    .px_2()
                    .flex_none()
                    .rounded(radius_sm)
                    .border_1()
                    .border_color(if axis == AppAxis::YouTube {
                        accent
                    } else {
                        border
                    })
                    .bg(if axis == AppAxis::YouTube {
                        accent.alpha(0.16)
                    } else {
                        bg_panel
                    })
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if axis == AppAxis::YouTube {
                        accent
                    } else {
                        fg_sec
                    })
                    .cursor_pointer()
                    .hover(|s| s.bg(bg_hover).text_color(fg).border_color(border_strong))
                    .on_click(cx.listener(move |app, _, window, cx| {
                        if let Some(id) = handoff_id.clone() {
                            app.run_backend(
                                move |backend| async move {
                                    backend.handoff(to_axis, Some(id), Some(handoff_pos)).await
                                },
                                |app, snap, _| {
                                    app.store.set_playback(snap);
                                    if app.store.axis == AppAxis::YouTube {
                                        app.store.yt_view = crate::state::YtView::Cinema;
                                    }
                                },
                                cx,
                            );
                        } else if to_axis == AppAxis::YouTube {
                            app.dispatch(
                                ControlAction::YouTube(crate::state::YtView::Cinema),
                                window,
                                cx,
                            );
                        } else {
                            app.dispatch(ControlAction::Music(MusicView::Home), window, cx);
                        }
                    }))
                    .child(icon(IconName::Clapperboard).size(px(12.0)))
                    .child("V"),
            )
        });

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
        .flex_1()
        .min_w_0()
        .max_w(px(620.0))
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
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_color(if shuffle { accent } else { fg_muted })
                        .bg(if shuffle {
                            accent.alpha(0.14)
                        } else {
                            gpui::transparent_black().into()
                        })
                        .hover(|s| s.bg(bg_hover).text_color(fg))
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
                        .child(icon(IconName::Shuffle).size(px(14.0))),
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
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.92))
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.dispatch(
                                ControlAction::Playback(PlaybackCommand::Toggle),
                                window,
                                cx,
                            );
                        }))
                        .child(if is_playback_loading {
                            loading::music_wave_indicator(anim_phase, palette.on_accent, 20.0, 12.0)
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
                        .when_some(next_tooltip, |btn, label| {
                            btn.tooltip(move |window, cx| {
                                Tooltip::new(label.clone()).build(window, cx)
                            })
                        })
                        .child(icon(IconName::SkipForward).size(px(16.0))),
                )
                .child(
                    div()
                        .id("dock-repeat")
                        .key_context(SHORTCUT_CONTEXT)
                        .w(px(28.0))
                        .h(px(28.0))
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
                            accent.alpha(0.14)
                        } else {
                            gpui::transparent_black().into()
                        })
                        .hover(|s| s.bg(bg_hover).text_color(fg))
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
                        .child(icon(repeat_icon).size(px(14.0))),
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
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(42.0))
                        .flex_none()
                        .text_xs()
                        .text_right()
                        .text_color(if hover_pos_ms.is_some() {
                            accent
                        } else {
                            fg_muted
                        })
                        .child(format_mmss(hover_pos_ms.unwrap_or(pos_ms))),
                )
                .child(render_scrub_canvas(app, &palette, cx))
                .child(
                    div()
                        .w(px(42.0))
                        .flex_none()
                        .text_xs()
                        .text_color(fg_muted)
                        .child(format_mmss(dur_ms)),
                ),
        );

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
                    accent.alpha(0.14)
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
                                                            accent.alpha(0.18)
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
                    accent.alpha(0.14)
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
                                            let active = (!sleep_timer.active && mode == "off")
                                                || (sleep_timer.active
                                                    && sleep_timer.mode == mode
                                                    && mins.is_none());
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
                                                    accent.alpha(0.14)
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

    let vol_icon = if muted {
        IconName::VolumeX
    } else if vol < 0.5 {
        IconName::Volume1
    } else {
        IconName::Volume2
    };

    let right_zone = div()
        .flex_none()
        .flex()
        .items_center()
        .gap_1()
        .child(speed_trigger)
        .child(sleep_trigger)
        .child(
            div()
                .id("dock-stage-btn")
                .key_context(SHORTCUT_CONTEXT)
                .w(px(28.0))
                .h(px(28.0))
                .rounded(radius_sm)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_color(if stage_active { accent } else { fg_sec })
                .bg(if stage_active {
                    accent.alpha(0.16)
                } else {
                    gpui::transparent_black().into()
                })
                .hover(|s| s.bg(bg_hover).text_color(fg))
                .on_click(cx.listener(|app, _, window, cx| {
                    app.dispatch(ControlAction::Music(MusicView::Stage), window, cx);
                }))
                .child(icon(IconName::Mic).size(px(14.0))),
        )
        .child(
            div()
                .id("dock-eq-btn")
                .key_context(SHORTCUT_CONTEXT)
                .w(px(28.0))
                .h(px(28.0))
                .rounded(radius_sm)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_color(if eq_active { accent } else { fg_sec })
                .bg(if eq_active {
                    accent.alpha(0.16)
                } else {
                    gpui::transparent_black().into()
                })
                .hover(|s| s.bg(bg_hover).text_color(fg))
                .on_click(cx.listener(|app, _, window, cx| {
                    app.dispatch(ControlAction::Music(MusicView::Eq), window, cx);
                }))
                .child(icon(IconName::SlidersHorizontal).size(px(14.0))),
        )
        .child(
            div()
                .id("dock-queue-btn")
                .key_context(SHORTCUT_CONTEXT)
                .w(px(28.0))
                .h(px(28.0))
                .rounded(radius_sm)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_color(if queue_active { accent } else { fg_sec })
                .bg(if queue_active {
                    accent.alpha(0.16)
                } else {
                    gpui::transparent_black().into()
                })
                .hover(|s| s.bg(bg_hover).text_color(fg))
                .on_click(cx.listener(|app, _, window, cx| {
                    app.store.close_popovers();
                    app.dispatch(ControlAction::Toggle(Overlay::Queue), window, cx);
                }))
                .child(icon(IconName::ListMusic).size(px(14.0))),
        )
        .child(div().w(px(1.0)).h(px(18.0)).mx_0p5().bg(border))
        .child(
            div()
                .id("dock-mute-btn")
                .key_context(SHORTCUT_CONTEXT)
                .w(px(28.0))
                .h(px(28.0))
                .rounded(radius_sm)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_color(if muted { rgb(palette.danger) } else { fg_sec })
                .hover(|s| s.bg(bg_hover).text_color(fg))
                .on_click(cx.listener(|app, _, window, cx| {
                    app.dispatch(
                        ControlAction::Playback(PlaybackCommand::ToggleMute),
                        window,
                        cx,
                    );
                }))
                .child(icon(vol_icon).size(px(15.0))),
        )
        .child(render_volume_canvas(app, &palette, cx));

    div()
        .h(px(72.0))
        .w_full()
        .flex_none()
        .px_4()
        .bg(bg_elevated.alpha(0.94))
        .border_t_1()
        .border_color(border)
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .child(left_zone)
        .child(center_zone)
        .child(right_zone)
}

#[cfg(test)]
mod tests {
    use super::{loading_sweep_width, thumb_center_x, waveform_bar_height};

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
}
