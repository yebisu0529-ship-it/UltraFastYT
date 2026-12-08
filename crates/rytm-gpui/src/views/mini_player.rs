use gpui::{
    Bounds, Context, Corners, DispatchPhase, FontWeight, HitboxBehavior, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, ObjectFit, PaintQuad, ParentElement, Pixels,
    StatefulInteractiveElement, Styled, StyledImage, Window, WindowControlArea, canvas, div, fill,
    img, linear_color_stop, linear_gradient, prelude::FluentBuilder as _, px, rgb, size,
};
use rytm_core::PlaybackStatus;

use crate::{
    WindowAction,
    app::{ControlAction, UltraFastApp},
    components::SHORTCUT_CONTEXT,
    http_client::image_url,
    i18n::Text,
    icons::{IconName, icon},
    state::PlaybackCommand,
    theme::{RytmThemePalette, mix_accent},
};

fn current_palette(app: &UltraFastApp) -> RytmThemePalette {
    let state = &app.store.playback;
    let art = (state.current_track.is_some() || state.current_video.is_some())
        .then_some(&state.palette);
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
    _window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement {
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
                image_url(&t.thumbnail_url),
            )
        })
        .or_else(|| {
            pb.current_video.as_ref().map(|v| {
                (
                    v.title.clone(),
                    v.channel.clone(),
                    image_url(&v.thumbnail_url),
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
                        .hover(|s| s.bg(rgb(palette.danger).alpha(0.2)).text_color(rgb(palette.danger)))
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
        .child(
            div()
                .w(px(58.0))
                .h(px(58.0))
                .flex_none()
                .rounded(px(8.0))
                .overflow_hidden()
                .bg(bg_well)
                .border_1()
                .border_color(border)
                .flex()
                .items_center()
                .justify_center()
                .map(|el| {
                    if let Some(url) = art {
                        el.child(img(url).size_full().object_fit(ObjectFit::Cover))
                    } else {
                        el.child(icon(IconName::Disc3).size(px(22.0)).text_color(fg_muted))
                    }
                }),
        )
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
                        .child(
                            div()
                                .text_xs()
                                .text_color(fg_muted)
                                .truncate()
                                .child(artist),
                        ),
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
