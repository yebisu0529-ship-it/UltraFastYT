use std::time::Instant;

use gpui::{
    Bounds, Context, Corners, DispatchPhase, FontWeight, HitboxBehavior, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, ObjectFit, PaintQuad, ParentElement, Pixels,
    StatefulInteractiveElement, Styled, StyledImage, Window, WindowControlArea, canvas, div, fill,
    img, linear_color_stop, linear_gradient, prelude::FluentBuilder as _, px, rgb, size,
};
use gpui_component::tooltip::Tooltip;
use rytm_core::PlaybackStatus;

use crate::{
    WindowAction,
    app::{ControlAction, UltraFastApp},
    components::{SHORTCUT_CONTEXT, dock::next_queued_track, motion},
    http_client::sized_cover_url,
    i18n::Text,
    icons::{IconName, icon},
    state::PlaybackCommand,
    theme::{RytmThemePalette, mix_accent},
};

struct MiniPeekState {
    hovered: bool,
    hover_spring: motion::Spring,
    last_tick: Instant,
}

fn current_palette(app: &UltraFastApp) -> RytmThemePalette {
    let state = &app.store.playback;
    let art =
        (state.current_track.is_some() || state.current_video.is_some()).then_some(&state.palette);
    RytmThemePalette::resolve(&app.store.config, art)
}

fn format_mmss(ms: u64) -> String {
    let total = ms / 1000;
    format!("{}:{:02}", total / 60, total % 60)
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

fn render_mini_progress(
    app: &UltraFastApp,
    palette: &RytmThemePalette,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement {
    let pos_ms = app.store.playback_position_ms();
    let dur_ms = app.store.playback.duration_ms;
    let ratio = if dur_ms > 0 {
        (pos_ms as f32 / dur_ms as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let accent = rgb(palette.accent);
    let rail = rgb(palette.border);
    let entity = cx.entity().downgrade();

    canvas(
        move |bounds, window, _cx| {
            let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
            (bounds, hitbox)
        },
        move |bounds, (_, hitbox), window, _cx| {
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            if w <= 1.0 || h <= 1.0 {
                return;
            }
            window.paint_quad(rounded_quad(
                Bounds::new(bounds.origin, size(px(w), px(h))),
                px(0.0),
                rail,
            ));
            if ratio > 0.002 {
                window.paint_quad(rounded_quad(
                    Bounds::new(bounds.origin, size(px((w * ratio).max(2.0)), px(h))),
                    px(0.0),
                    accent,
                ));
            }

            let e_down = entity;
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                    return;
                }
                if !hitbox.is_hovered(window) || dur_ms == 0 || w <= 1.0 {
                    return;
                }
                let x_px: f32 = (event.position.x - bounds.origin.x).into();
                let target_ratio = (x_px / w).clamp(0.0, 1.0);
                let target_ms = (target_ratio as f64 * dur_ms as f64).round() as u64;
                let _ = e_down.update(cx, |app, cx| {
                    app.playback(PlaybackCommand::Seek(target_ms), cx);
                });
                cx.stop_propagation();
            });
        },
    )
    .w_full()
    .h(px(5.0))
    .flex_none()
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
    let orb_end = rgb(mix_accent(palette.accent, palette.secondary_accent, 0.35));
    let bg_elevated = rgb(palette.elevated);
    let bg_well = rgb(palette.well);
    let bg_hover = rgb(palette.hover);
    let border = rgb(palette.border);
    let fg = rgb(palette.foreground);
    let fg_sec = rgb(palette.secondary_text);
    let fg_muted = rgb(palette.muted_text);

    let pb = &app.store.playback;
    let is_playing = matches!(pb.status, PlaybackStatus::Playing | PlaybackStatus::Loading);
    let muted = pb.muted || pb.volume <= 0.001;
    let pos_ms = app.store.playback_position_ms();
    let dur_ms = pb.duration_ms;

    let (title, artist, art) = pb
        .current_track
        .as_ref()
        .map(|t| {
            (
                t.title.clone(),
                t.artist.clone(),
                sized_cover_url(&t.thumbnail_url, 58.0, scale),
            )
        })
        .or_else(|| {
            pb.current_video.as_ref().map(|v| {
                (
                    v.title.clone(),
                    v.channel.clone(),
                    sized_cover_url(&v.thumbnail_url, 58.0, scale),
                )
            })
        })
        .unwrap_or_else(|| {
            (
                app.store.tr(Text::NothingPlaying).to_string(),
                app.store.tr(Text::App).to_string(),
                None,
            )
        });

    let next_track = next_queued_track(pb).cloned();
    let next_art = next_track
        .as_ref()
        .and_then(|t| sized_cover_url(&t.thumbnail_url, 46.0, scale));
    let next_tooltip = next_track
        .as_ref()
        .map(|t| format!("{}: {}", app.store.t("Next", "次"), t.title));

    let reduce_motion = cx.reduce_motion();
    let peek_state = window.use_state(cx, |_, _| MiniPeekState {
        hovered: false,
        hover_spring: motion::Spring::new(motion::SpringConfig::HOVER, 0.0, reduce_motion),
        last_tick: Instant::now(),
    });
    let (cover_hovered, hover_t, needs_frame) = peek_state.update(cx, |state, _| {
        state.hover_spring.reduce_motion = reduce_motion;
        let now = Instant::now();
        let dt = (now - state.last_tick).as_secs_f32().clamp(0.0, 0.1);
        state.last_tick = now;
        let target = if state.hovered && next_track.is_some() {
            1.0
        } else {
            0.0
        };
        if (state.hover_spring.target - target).abs() > 0.001 {
            state.hover_spring.set_target(target);
        }
        let active = state.hover_spring.step(dt);
        (
            state.hovered,
            state.hover_spring.value.clamp(0.0, 1.0),
            active,
        )
    });
    if needs_frame {
        window.request_animation_frame();
    }
    let peek_px = 10.0 + 6.0 * hover_t;
    let cover_block_w = if next_track.is_some() { 74.0 } else { 58.0 };
    let ending_soon = next_track.is_some() && dur_ms > 10_000 && pos_ms + 10_000 >= dur_ms;
    let show_next_sub = next_track.is_some() && (ending_soon || cover_hovered || hover_t > 0.05);

    let time_text = if dur_ms > 0 {
        format!("{} / {}", format_mmss(pos_ms), format_mmss(dur_ms))
    } else {
        app.store.tr(Text::MiniPlayer).to_string()
    };

    // Top drag strip (24px)
    let drag_bar = div()
        .h(px(24.0))
        .w_full()
        .flex_none()
        .px_2p5()
        .border_b_1()
        .border_color(border.alpha(0.6))
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .window_control_area(WindowControlArea::Drag)
        .on_mouse_down(MouseButton::Left, |_, window, _| {
            window.start_window_move();
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .min_w_0()
                .child(
                    div()
                        .w(px(14.0))
                        .h(px(14.0))
                        .rounded(px(4.0))
                        .bg(linear_gradient(
                            135.0,
                            linear_color_stop(accent, 0.0),
                            linear_color_stop(accent2, 1.0),
                        ))
                        .text_color(on_accent)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(IconName::AudioWaveform).size(px(9.0))),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(fg_muted)
                        .truncate()
                        .child(time_text),
                ),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .id("mini-expand-btn")
                        .key_context(SHORTCUT_CONTEXT)
                        .w(px(20.0))
                        .h(px(20.0))
                        .rounded(px(4.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(fg_sec)
                        .cursor_pointer()
                        .hover(|s| s.bg(bg_hover).text_color(fg))
                        .on_mouse_down(MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.dispatch(
                                ControlAction::Window(WindowAction::ToggleMini),
                                window,
                                cx,
                            );
                        }))
                        .child(icon(IconName::Maximize2).size(px(11.0))),
                )
                .child(
                    div()
                        .id("mini-close-btn")
                        .key_context(SHORTCUT_CONTEXT)
                        .w(px(20.0))
                        .h(px(20.0))
                        .rounded(px(4.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(fg_muted)
                        .cursor_pointer()
                        .hover(|s| {
                            s.bg(rgb(palette.danger).alpha(0.2))
                                .text_color(rgb(palette.danger))
                        })
                        .on_mouse_down(MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.dispatch(ControlAction::Window(WindowAction::Close), window, cx);
                        }))
                        .child(icon(IconName::X).size(px(11.0))),
                ),
        );

    // Main body (83px): Cover art + title/artist + transport + mute
    let body = div()
        .flex_1()
        .min_h_0()
        .w_full()
        .px_3()
        .flex()
        .items_center()
        .gap_3()
        .child({
            let peek_entity = peek_state.clone();
            let veil_color = rgb(palette.canvas).alpha(0.45);
            div()
                .id("mini-cover-block")
                .relative()
                .w(px(cover_block_w))
                .h(px(58.0))
                .flex_none()
                .on_hover(move |hovered, _, cx| {
                    peek_entity.update(cx, |state, cx| {
                        if state.hovered != *hovered {
                            state.hovered = *hovered;
                            cx.notify();
                        }
                    });
                })
                .when_some(next_track.as_ref(), |block, _| {
                    let sliver_left = 58.0 + peek_px - 46.0;
                    block.child(
                        div()
                            .absolute()
                            .left(px(sliver_left.round()))
                            .top(px(6.0))
                            .w(px(46.0))
                            .h(px(46.0))
                            .rounded(px(4.0))
                            .overflow_hidden()
                            .bg(bg_well)
                            .border_1()
                            .border_color(border)
                            .map(|el| {
                                if let Some(url) = next_art {
                                    el.child(img(url).size_full().object_fit(ObjectFit::Cover))
                                } else {
                                    el.child(
                                        div()
                                            .size_full()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                icon(IconName::SkipForward)
                                                    .size(px(14.0))
                                                    .text_color(fg_muted),
                                            ),
                                    )
                                }
                            })
                            .child(div().absolute().inset_0().bg(veil_color)),
                    )
                })
                .child(
                    div()
                        .id("mini-cover-art")
                        .absolute()
                        .left_0()
                        .top_0()
                        .w(px(58.0))
                        .h(px(58.0))
                        .rounded(px(8.0))
                        .overflow_hidden()
                        .bg(bg_well)
                        .border_1()
                        .border_color(border)
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .map(|el| {
                            if let Some(url) = art {
                                el.child(img(url).size_full().object_fit(ObjectFit::Cover))
                            } else {
                                el.child(icon(IconName::Disc3).size(px(22.0)).text_color(fg_muted))
                            }
                        }),
                )
                .when_some(next_track.as_ref(), |block, next_item| {
                    let tip = format!("{}: {}", app.store.t("Next", "次"), next_item.title);
                    block.child(
                        div()
                            .id("mini-next-peek")
                            .key_context(SHORTCUT_CONTEXT)
                            .absolute()
                            .left(px(58.0))
                            .top(px(6.0))
                            .w(px(16.0))
                            .h(px(46.0))
                            .cursor_pointer()
                            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.dispatch(
                                    ControlAction::Playback(PlaybackCommand::Next),
                                    window,
                                    cx,
                                );
                            })),
                    )
                })
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .justify_center()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(fg)
                                .truncate()
                                .child(title),
                        )
                        .child(if show_next_sub {
                            let next_title = next_track
                                .as_ref()
                                .map(|t| t.title.clone())
                                .unwrap_or_default();
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(accent)
                                        .flex_none()
                                        .child(format!("{} ·", app.store.t("Next", "次"))),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(fg_sec)
                                        .truncate()
                                        .child(next_title),
                                )
                                .into_any_element()
                        } else {
                            div()
                                .text_xs()
                                .text_color(fg_muted)
                                .truncate()
                                .child(artist)
                                .into_any_element()
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .id("mini-prev")
                                        .key_context(SHORTCUT_CONTEXT)
                                        .w(px(26.0))
                                        .h(px(26.0))
                                        .rounded_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_color(fg_sec)
                                        .cursor_pointer()
                                        .hover(|s| s.bg(bg_hover).text_color(fg))
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.dispatch(
                                                ControlAction::Playback(PlaybackCommand::Previous),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(icon(IconName::SkipBack).size(px(14.0))),
                                )
                                .child(
                                    div()
                                        .id("mini-play-pause")
                                        .key_context(SHORTCUT_CONTEXT)
                                        .w(px(28.0))
                                        .h(px(28.0))
                                        .rounded_full()
                                        .bg(linear_gradient(
                                            135.0,
                                            linear_color_stop(accent, 0.0),
                                            linear_color_stop(orb_end, 1.0),
                                        ))
                                        .text_color(on_accent)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.opacity(0.9))
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.dispatch(
                                                ControlAction::Playback(PlaybackCommand::Toggle),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(
                                            icon(if is_playing {
                                                IconName::Pause
                                            } else {
                                                IconName::Play
                                            })
                                            .size(px(14.0)),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("mini-next")
                                        .key_context(SHORTCUT_CONTEXT)
                                        .w(px(26.0))
                                        .h(px(26.0))
                                        .rounded_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_color(fg_sec)
                                        .cursor_pointer()
                                        .hover(|s| s.bg(bg_hover).text_color(fg))
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.dispatch(
                                                ControlAction::Playback(PlaybackCommand::Next),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .when_some(next_tooltip, |btn, tip| {
                                            btn.tooltip(move |window, cx| {
                                                Tooltip::new(tip.clone()).build(window, cx)
                                            })
                                        })
                                        .child(icon(IconName::SkipForward).size(px(14.0))),
                                ),
                        )
                        .child(
                            div()
                                .id("mini-mute")
                                .key_context(SHORTCUT_CONTEXT)
                                .w(px(26.0))
                                .h(px(26.0))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(if muted { rgb(palette.danger) } else { fg_sec })
                                .cursor_pointer()
                                .hover(|s| s.bg(bg_hover).text_color(fg))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.dispatch(
                                        ControlAction::Playback(PlaybackCommand::ToggleMute),
                                        window,
                                        cx,
                                    );
                                }))
                                .child(
                                    icon(if muted {
                                        IconName::VolumeX
                                    } else {
                                        IconName::Volume2
                                    })
                                    .size(px(13.0)),
                                ),
                        ),
                ),
        );

    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(bg_elevated)
        .border_1()
        .border_color(border)
        .child(drag_bar)
        .child(body)
        .child(render_mini_progress(app, &palette, cx))
}
