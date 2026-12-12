use std::{
    cell::Cell,
    f32::consts::TAU,
    rc::Rc,
    sync::{Arc, LazyLock},
    time::Instant,
};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Background, Bounds, BoxShadow, ClickEvent, Context, DispatchPhase, FontFeatures,
    FontWeight, HighlightStyle, HitboxBehavior, Hsla, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, ObjectFit, ParentElement, PathBuilder, Pixels, Point, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement, Styled, StyledImage, StyledText, WeakEntity, Window,
    canvas, div, fill, img, linear_color_stop, linear_gradient, point, px, rgb, size, svg,
    uniform_list,
};
use gpui_component::{
    ActiveTheme, Disableable, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    scroll::Scrollbar,
    tooltip::Tooltip,
};
use rytm_core::{
    AppAxis, GlassMode, LyricLine, LyricWord, LyricsBundle, PlaybackStatus, Track, WaveformFxMode,
    WaveformSectionKind,
};

use crate::{
    WindowAction,
    app::{ControlAction, UltraFastApp},
    components::{loading, motion, waveform},
    glass::{Surface, glass_bevel, glass_mode, glass_plate},
    i18n::Text,
    icons::{IconName, icon},
    state::{
        AppStore, IndexedWaveform, LyricsDisplayMode, PlaybackCommand, VisualizerMode,
        WaveformFrameSample,
    },
    theme::RytmThemePalette,
};

pub(crate) mod queue_filter;

const TRASH2: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18M19 6v14a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V6m3 0V4a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v2m-6 4v7m4-7v7"/></svg>"#;
const CROSSHAIR: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><line x1="22" y1="12" x2="18" y2="12"/><line x1="6" y1="12" x2="2" y2="12"/><line x1="12" y1="6" x2="12" y2="2"/><line x1="12" y1="22" x2="12" y2="18"/></svg>"#;
const ROTATE_CCW: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/></svg>"#;

pub(super) fn tabular_nums() -> FontFeatures {
    static TNUM: LazyLock<FontFeatures> =
        LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)])));
    TNUM.clone()
}

fn queue_fits_beside_player(viewport_width: f32, immersive: bool) -> bool {
    !immersive && viewport_width >= crate::components::sidebar::SIDEBAR_WIDTH + 1080.0
}

pub(crate) fn can_dock_queue(store: &AppStore, window: &Window) -> bool {
    store.axis == AppAxis::Music
        && store.music_view == crate::state::MusicView::Stage
        && !store.mini_mode
        && queue_fits_beside_player(
            f32::from(window.viewport_size().width),
            store.focus_mode || window.is_fullscreen(),
        )
}

pub(crate) fn queue_visible(store: &AppStore, window: &Window) -> bool {
    store.queue_open || (store.stage_queue_open && can_dock_queue(store, window))
}

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let track = app.store.playback.current_track.clone();
    load_lyrics(app, track.as_ref(), cx);
    let p = active_palette(app);
    let glass = glass_mode(app);
    let scale_factor = window.scale_factor();
    let art = track.as_ref().and_then(|track| {
        crate::http_client::sized_cover_url(&track.thumbnail_url, 120.0, scale_factor)
    });
    let art_palette = &app.store.playback.palette;
    let primary = art_color(&art_palette.ambient_primary, p.accent);
    let secondary = art_color(&art_palette.ambient_secondary, p.secondary_accent);
    let luminous = art_color(&art_palette.accent_luminous, p.accent);
    let sidebar = if app.store.focus_mode || app.store.fullscreen {
        0.0
    } else {
        crate::components::sidebar::SIDEBAR_WIDTH
    };
    let viewport = window.viewport_size();
    let width = (f32::from(viewport.width) - sidebar).max(320.0);
    let stage_h = f32::from(viewport.height).max(360.0);
    let stacked = width < 740.0;
    let inline_queue =
        !app.store.queue_open && app.store.stage_queue_open && can_dock_queue(&app.store, window);
    let pad = if width < 1080.0 { 16.0 } else { 20.0 };
    let queue_w = if inline_queue { 296.0 } else { 0.0 };
    let has_timed_lyrics = track.as_ref().is_some_and(|t| {
        app.store
            .lyrics
            .as_ref()
            .is_some_and(|b| b.track_id == t.id && b.synced && !b.lines.is_empty())
    });
    let full_kinetic_focus = !stacked
        && (app.store.focus_mode || app.store.fullscreen)
        && app.store.active_lyrics_display_mode() == LyricsDisplayMode::Kinetic
        && has_timed_lyrics;

    let stage_pad = if full_kinetic_focus { 0.0 } else { pad };
    let inner = (width - 2.0 * stage_pad - queue_w).max(320.0);
    let container_w = if full_kinetic_focus {
        inner
    } else {
        inner.min(1680.0)
    };
    let lyrics_col_w = if stacked || full_kinetic_focus {
        container_w
    } else {
        ((container_w - 24.0) * 0.48).clamp(300.0, 720.0)
    };
    let left_pane_w = if stacked {
        container_w
    } else {
        (container_w - 24.0 - lyrics_col_w).max(340.0)
    };
    let hero_col_w = if stacked {
        container_w
    } else {
        left_pane_w.clamp(340.0, 534.0)
    };
    let track_scroll = window
        .use_state(cx, |_, _| ScrollHandle::default())
        .read(cx)
        .clone();
    let chrome_est = if app.store.focus_mode || app.store.fullscreen {
        0.0
    } else {
        118.0
    };
    let measured_pane_h = f32::from(track_scroll.bounds().size.height);
    let pane_h = if measured_pane_h > 64.0 {
        measured_pane_h
    } else {
        (stage_h - chrome_est - 2.0 * pad).max(320.0)
    };
    let lyrics_col_h = if full_kinetic_focus {
        stage_h.max(280.0)
    } else if stacked {
        320.0
    } else {
        pane_h.max(280.0)
    };
    let lyrics = render_lyrics(
        app,
        window,
        cx,
        LyricsRenderLayout {
            stacked,
            lyrics_col_w,
            lyrics_col_h,
            has_track: track.is_some(),
            fill_width: full_kinetic_focus,
            primary,
            secondary,
            luminous,
        },
    );
    let track_panel = (!full_kinetic_focus).then(|| {
        render_track(
            app,
            window,
            cx,
            track.clone(),
            TrackPanelLayout {
                luminous,
                hero_col_w,
                pane_h,
                stacked,
                track_scroll,
            },
        )
    });
    let kinetic_hud =
        full_kinetic_focus.then(|| render_kinetic_focus_hud(app, window, cx, track.as_ref()));
    let queue_panel = inline_queue.then(|| {
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .gap_3()
            .p_3()
            .border_1()
            .map(|panel| match glass {
                Some(mode) => {
                    glass_plate(panel, mode, &p, Surface::Card).shadow(glass_bevel(mode).to_vec())
                }
                None => panel
                    .bg(rgb(p.panel).alpha(0.88))
                    .border_color(rgb(p.border)),
            })
            .rounded(px(f32::from(p.radius_large)))
            .w(px(280.0))
            .flex_none()
            .child(queue_heading(app, cx))
            .child(render_queue_drawer(app, window, cx))
    });
    let main_inner = div()
        .relative()
        .flex()
        .gap(if full_kinetic_focus {
            px(0.0)
        } else {
            px(24.0)
        })
        .min_h_0()
        .min_w_0()
        .when(stacked || full_kinetic_focus, |view| view.flex_col())
        .when(stacked, |view| view.w_full().flex_none())
        .when(full_kinetic_focus, |view| view.w_full().h_full())
        .when(!stacked && !full_kinetic_focus, |view| {
            view.w(px(container_w)).max_w_full().h_full()
        })
        .children(track_panel)
        .child(lyrics)
        .children(kinetic_hud);
    let main = if stacked {
        main_inner
    } else {
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .justify_center()
            .child(main_inner)
    };
    let art_alpha = if p.dark { 0.12 } else { 0.06 };
    let (art_alpha, ambient) = match glass {
        Some(GlassMode::Clear) => (art_alpha * 0.5, 0.15),
        Some(GlassMode::Dark) => (art_alpha * 0.5, 0.4),
        _ => (art_alpha, 1.0),
    };
    div()
        .relative()
        .size_full()
        .overflow_hidden()
        .when(glass.is_none(), |view| view.bg(rgb(p.canvas)))
        .text_color(rgb(p.foreground))
        .when_some(art.filter(|_| !full_kinetic_focus), |view, art| {
            view.child(
                img(art)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .opacity(art_alpha),
            )
        })
        .when(!full_kinetic_focus, |view| {
            view.child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        paint_ambient(bounds, primary, secondary, luminous, ambient, window);
                    },
                )
                .absolute()
                .inset_0()
                .size_full(),
            )
        })
        .child(
            div()
                .id("lyrics-stage")
                .relative()
                .size_full()
                .p(px(stage_pad))
                .flex()
                .gap(px(if inline_queue { 16.0 } else { 0.0 }))
                .when(stacked, |view| view.flex_col().overflow_y_scroll())
                .child(main)
                .children(queue_panel),
        )
}

fn load_lyrics(app: &mut UltraFastApp, track: Option<&Track>, cx: &mut Context<UltraFastApp>) {
    let Some(track) = track else {
        app.store.lyrics_loading_for = None;
        return;
    };
    if app.store.lyrics_loading_for.as_ref() == Some(&track.id)
        || app
            .store
            .lyrics
            .as_ref()
            .is_some_and(|bundle| bundle.track_id == track.id)
    {
        return;
    }
    app.store.lyrics_loading_for = Some(track.id.clone());
    let Track {
        id,
        title,
        artist,
        duration_ms,
        ..
    } = track.clone();
    let request_id = id.clone();
    app.run_backend(
        move |backend| async move {
            Ok(backend
                .lyrics(id, Some(title), Some(artist), Some(duration_ms))
                .await)
        },
        move |app, result, _| {
            let store = &mut app.store;
            if store.lyrics_loading_for.as_ref() != Some(&request_id) {
                return;
            }
            store.lyrics_loading_for = None;
            if store
                .playback
                .current_track
                .as_ref()
                .is_some_and(|track| track.id == request_id)
            {
                store.lyrics = Some(result.unwrap_or_else(|_| LyricsBundle {
                    track_id: request_id,
                    synced: false,
                    source: String::new(),
                    lines: Vec::new(),
                    plain: None,
                }));
            }
        },
        cx,
    );
}

fn pill(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    selected: bool,
) -> Button {
    Button::new(id)
        .label(label)
        .small()
        .compact()
        .rounded_full()
        .when(selected, Button::primary)
}

struct TrackPanelLayout {
    luminous: Hsla,
    hero_col_w: f32,
    pane_h: f32,
    stacked: bool,
    track_scroll: ScrollHandle,
}

fn render_track(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
    track: Option<Track>,
    layout: TrackPanelLayout,
) -> AnyElement {
    let TrackPanelLayout {
        luminous,
        hero_col_w,
        pane_h,
        stacked,
        track_scroll,
    } = layout;
    let p = active_palette(app);
    let glass = glass_mode(app);
    let cover_flow = crate::components::cover_flow::render(
        app, window, cx, luminous, hero_col_w, pane_h, stacked,
    );
    let store = &app.store;
    let title = track.as_ref().map_or_else(
        || store.tr(Text::NothingPlaying).to_owned(),
        |track| track.title.clone(),
    );
    let artist = track.as_ref().map(|track| track.artist.clone());
    let album = track
        .as_ref()
        .and_then(|track| track.album.clone())
        .filter(|album| !album.is_empty());
    let dock_hidden = app.store.focus_mode || app.store.fullscreen;
    let is_playing = matches!(
        app.store.playback.status,
        PlaybackStatus::Playing | PlaybackStatus::Loading
    );
    let pos_ms = app.store.playback_position_ms();
    let dur_ms = app
        .store
        .playback
        .duration_ms
        .max(track.as_ref().map_or(0, |t| t.duration_ms));
    let focus_exit_label = if app.store.fullscreen {
        app.store.t("Exit Fullscreen", "全画面を終了")
    } else {
        app.store.t("Exit Focus", "集中モードを終了")
    };
    let was_fullscreen = app.store.fullscreen;
    let inline_transport = dock_hidden.then(|| {
        div()
            .id("stage-inline-transport")
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .w_full()
            .min_w_0()
            .px(px(10.0))
            .py(px(6.0))
            .rounded(px(9.0))
            .border_1()
            .border_color(rgb(p.border))
            .bg(rgb(p.panel).alpha(0.85))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        Button::new("stage-inline-prev")
                            .ghost()
                            .small()
                            .compact()
                            .icon(icon(IconName::SkipBack))
                            .accessibility_label(app.store.tr(Text::Previous))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.dispatch(
                                    ControlAction::Playback(PlaybackCommand::Previous),
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("stage-inline-play-pause")
                            .primary()
                            .small()
                            .compact()
                            .rounded_full()
                            .icon(icon(if is_playing {
                                IconName::Pause
                            } else {
                                IconName::Play
                            }))
                            .accessibility_label(app.store.tr(if is_playing {
                                Text::Pause
                            } else {
                                Text::Play
                            }))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.dispatch(
                                    ControlAction::Playback(PlaybackCommand::Toggle),
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("stage-inline-next")
                            .ghost()
                            .small()
                            .compact()
                            .icon(icon(IconName::SkipForward))
                            .accessibility_label(app.store.tr(Text::Next))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.dispatch(
                                    ControlAction::Playback(PlaybackCommand::Next),
                                    window,
                                    cx,
                                );
                            })),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .font_features(tabular_nums())
                    .text_color(rgb(p.secondary_text))
                    .child(format!("{} / {}", timestamp(pos_ms), timestamp(dur_ms))),
            )
            .child(
                pill("stage-inline-exit-focus", focus_exit_label, false).on_click(cx.listener(
                    move |app, _, window, cx| {
                        if was_fullscreen {
                            app.dispatch(
                                ControlAction::Window(WindowAction::ToggleFullscreen),
                                window,
                                cx,
                            );
                        } else {
                            app.store.focus_mode = false;
                            cx.notify();
                        }
                    },
                )),
            )
    });
    let owner = cx.weak_entity();
    let visualizer = window.use_state(cx, |_, _| Visualizer {
        owner,
        frame: Spectrum {
            smooth: [0.0; 64],
            peaks: [0.0; 64],
        },
        last: Instant::now(),
    });
    let mode = store.visualizer_mode;
    let modes = VisualizerMode::ALL
        .into_iter()
        .enumerate()
        .map(|(index, item)| {
            let label = match item {
                VisualizerMode::Aurora => store.t("Aurora", "オーロラ"),
                VisualizerMode::NeonBar => store.t("Neon Bar", "ネオンバー"),
                VisualizerMode::Radial => store.t("Radial", "放射"),
                VisualizerMode::Prism => store.t("Prism", "プリズム"),
                VisualizerMode::Off => store.t("Off", "オフ"),
            };
            pill(("stage-mode", index), label, mode == item).on_click(cx.listener(
                move |app, _, window, cx| {
                    app.dispatch(ControlAction::Visualizer(item), window, cx);
                },
            ))
        });
    let meta_and_visualizer = div()
        .flex()
        .flex_col()
        .flex_none()
        .w_full()
        .max_w(px(hero_col_w))
        .gap(px(14.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(20.0))
                                .line_height(px(26.0))
                                .font_semibold()
                                .truncate()
                                .child(title),
                        )
                        .when_some(track, |view, track| {
                            let label = if track.is_liked {
                                store.t("Unlike track", "高評価を取り消す")
                            } else {
                                store.t("Like track", "高評価にする")
                            };
                            view.child(
                                Button::new("stage-like")
                                    .small()
                                    .ghost()
                                    .icon(icon(IconName::Heart).text_color(rgb(
                                        if track.is_liked {
                                            p.danger
                                        } else {
                                            p.secondary_text
                                        },
                                    )))
                                    .accessibility_label(label)
                                    .tooltip(label)
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        let track = track.clone();
                                        app.run_backend(
                                            move |backend| async move {
                                                backend.toggle_like(track).await
                                            },
                                            |_, _, _| {},
                                            cx,
                                        );
                                    })),
                            )
                        }),
                )
                .when_some(artist, |view, artist| {
                    view.child(
                        div()
                            .text_size(px(13.0))
                            .line_height(px(18.0))
                            .text_color(rgb(p.secondary_text))
                            .truncate()
                            .child(artist),
                    )
                })
                .when_some(album, |view, album| {
                    view.child(
                        div()
                            .mt(px(2.0))
                            .self_start()
                            .max_w_full()
                            .truncate()
                            .rounded_full()
                            .map(|pill| match glass {
                                Some(mode) => glass_plate(pill, mode, &p, Surface::Card).border_1(),
                                None => pill.bg(rgb(p.panel)),
                            })
                            .text_color(rgb(p.secondary_text))
                            .text_size(px(11.0))
                            .line_height(px(15.0))
                            .px_2()
                            .py(px(2.0))
                            .child(album),
                    )
                }),
        )
        .children(inline_transport)
        .child(loop_controls(app, cx))
        .children(render_song_arc(app, cx, SongArcVariant::StagePane))
        .child(
            div()
                .relative()
                .w_full()
                .h(px(72.0))
                .rounded(px(9.0))
                .overflow_hidden()
                .border_1()
                .border_color(rgb(p.border))
                .bg(rgb(p.well).alpha(0.8))
                .child(visualizer),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .justify_center()
                .gap_1()
                .children(modes),
        );

    let hero_stack = div()
        .w(px(hero_col_w))
        .max_w_full()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(14.0))
        .child(cover_flow)
        .child(meta_and_visualizer);

    if stacked {
        div()
            .id("stage-track")
            .flex()
            .flex_col()
            .min_h_0()
            .w_full()
            .flex_none()
            .items_center()
            .child(hero_stack)
            .into_any_element()
    } else {
        div()
            .id("stage-track")
            .flex_1()
            .min_w(px(340.0))
            .h_full()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&track_scroll)
            .child(
                div()
                    .w_full()
                    .min_h(px((pane_h - 1.0).max(0.0)))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .py(px(8.0))
                    .child(hero_stack),
            )
            .into_any_element()
    }
}

fn loop_controls(app: &UltraFastApp, cx: &Context<UltraFastApp>) -> impl IntoElement + use<> {
    let store = &app.store;
    let p = active_palette(app);
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .w_full()
        .min_w_0()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .flex_none()
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(p.secondary_text))
                        .mr(px(2.0))
                        .child(store.t("A-B", "A-B")),
                )
                .child(
                    pill(
                        "stage-loop-a",
                        store.t("Set A", "A を設定"),
                        store.ab_a_ms.is_some(),
                    )
                    .disabled(store.playback.current_track.is_none())
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.store.ab_a_ms = Some(app.store.playback_position_ms());
                        app.store.ab_b_ms = None;
                        cx.notify();
                    })),
                )
                .child(
                    pill(
                        "stage-loop-b",
                        store.t("Set B", "B を設定"),
                        store.ab_b_ms.is_some(),
                    )
                    .disabled(store.ab_a_ms.is_none())
                    .on_click(cx.listener(|app, _, _, cx| {
                        let Some(a) = app.store.ab_a_ms else { return };
                        let b = app.store.playback_position_ms();
                        if a == b {
                            return;
                        }
                        app.run_backend(
                            move |backend| async move {
                                backend
                                    .set_ab_loop(Some(a.min(b)), Some(a.max(b)), false)
                                    .await
                            },
                            |app, snapshot, _| {
                                (app.store.ab_a_ms, app.store.ab_b_ms) = snapshot
                                    .ab_loop
                                    .map_or((None, None), |(a, b)| (Some(a), Some(b)));
                            },
                            cx,
                        );
                    })),
                )
                .child(
                    pill("stage-loop-clear", store.t("Clear", "解除"), false)
                        .disabled(store.ab_a_ms.is_none())
                        .on_click(cx.listener(|app, _, _, cx| {
                            if app.store.playback.ab_loop.is_some() {
                                app.run_backend(
                                    |backend| async move {
                                        backend.set_ab_loop(None, None, true).await
                                    },
                                    |app, _, _| {
                                        app.store.ab_a_ms = None;
                                        app.store.ab_b_ms = None;
                                    },
                                    cx,
                                );
                            } else {
                                app.store.ab_a_ms = None;
                                app.store.ab_b_ms = None;
                                cx.notify();
                            }
                        })),
                ),
        )
        .when_some(store.ab_a_ms, |view, a| {
            view.child(
                div()
                    .text_size(px(11.0))
                    .font_features(tabular_nums())
                    .text_color(rgb(p.accent))
                    .truncate()
                    .child(match store.ab_b_ms {
                        Some(b) => format!("{} → {}", timestamp(a), timestamp(b)),
                        None => format!("{} → …", timestamp(a)),
                    }),
            )
        })
}

struct LyricScroll {
    handle: ScrollHandle,
    spring: motion::Spring,
    last_step: Instant,
    manual_at: Rc<Cell<Option<Instant>>>,
    offset_flash_at: Rc<Cell<Option<Instant>>>,
    row_flash: Rc<Cell<Option<(usize, Instant)>>>,
    adjust_open: Rc<Cell<bool>>,
    track_id: Option<String>,
}

impl LyricScroll {
    fn new(reduce_motion: bool) -> Self {
        Self {
            handle: ScrollHandle::default(),
            spring: motion::Spring::new(motion::SpringConfig::SCROLL, 0.0, reduce_motion),
            last_step: Instant::now(),
            manual_at: Rc::new(Cell::new(None)),
            offset_flash_at: Rc::new(Cell::new(None)),
            row_flash: Rc::new(Cell::new(None)),
            adjust_open: Rc::new(Cell::new(false)),
            track_id: None,
        }
    }
}

impl Default for LyricScroll {
    fn default() -> Self {
        Self::new(false)
    }
}

fn lyric_clock_from_parts(position_ms: u64, offset: &crate::state::LyricsOffsetState) -> u64 {
    offset.adjusted_position(position_ms.saturating_add(60))
}

pub(crate) fn lyric_clock_ms(store: &AppStore) -> u64 {
    lyric_clock_from_parts(store.playback_position_ms(), &store.lyrics_offset)
}

fn word_progress(word: &LyricWord, line_end_ms: Option<u64>, clock_ms: u64) -> f32 {
    if clock_ms <= word.start_ms {
        return 0.0;
    }
    let fallback_end = word.start_ms.saturating_add(1_500);
    let end_ms = word
        .end_ms
        .or_else(|| line_end_ms.map(|end| end.min(fallback_end)))
        .unwrap_or(fallback_end);
    if end_ms <= word.start_ms || clock_ms >= end_ms {
        return 1.0;
    }
    ((clock_ms - word.start_ms) as f32 / (end_ms - word.start_ms) as f32).clamp(0.0, 1.0)
}

fn blend_lyric_glow(fg_hex: u32, glow: Hsla, glow_mix: f32, alpha: f32, dark: bool) -> Hsla {
    let base: gpui::Rgba = rgb(fg_hex);
    let mut glow_rgb = gpui::Rgba::from(glow);
    if dark {
        // Lift deep or saturated cover hues toward pearl light so dark themes keep contrast.
        glow_rgb = glow_rgb.blend(rgb(0xffffff).alpha(0.35));
    }
    glow_rgb.a = glow_mix.clamp(0.0, 1.0);
    let mut out = base.blend(glow_rgb);
    out.a = alpha.clamp(0.0, 1.0);
    Hsla::from(out)
}

fn modulate_vocal_glow(glow: Hsla, luma_boost: f32, dark: bool) -> Hsla {
    let boost = safe_unit(luma_boost);
    if boost <= 1e-4 {
        return glow;
    }
    let mut out = glow;
    if dark {
        out.l = (out.l + boost).clamp(0.0, 0.94);
        out.s = (out.s + boost * 0.35).clamp(0.0, 1.0);
    } else {
        out.l = (out.l - boost * 0.45).clamp(0.18, 0.92);
        out.s = (out.s + boost * 0.55).clamp(0.0, 1.0);
    }
    out
}

#[cfg_attr(not(test), allow(dead_code))]
fn build_word_highlight_runs(
    words: &[LyricWord],
    line_end_ms: Option<u64>,
    clock_ms: u64,
    fg_hex: u32,
) -> (String, Vec<(std::ops::Range<usize>, HighlightStyle)>) {
    build_word_highlight_runs_with_vocal(
        words,
        line_end_ms,
        clock_ms,
        fg_hex,
        rgb(fg_hex).into(),
        true,
        1.0,
        0.0,
    )
}

pub(super) fn is_combining_or_extender(ch: char) -> bool {
    matches!(
        ch,
        '\u{0300}'..='\u{036F}'
            | '\u{1AB0}'..='\u{1AFF}'
            | '\u{1DC0}'..='\u{1DFF}'
            | '\u{20D0}'..='\u{20FF}'
            | '\u{FE20}'..='\u{FE2F}'
            | '\u{0E31}'
            | '\u{0E34}'..='\u{0E3A}'
            | '\u{0E47}'..='\u{0E4E}'
            | '\u{0EB1}'
            | '\u{0EB4}'..='\u{0EBC}'
            | '\u{0EC8}'..='\u{0ECD}'
            | '\u{1160}'..='\u{11FF}'
            | '\u{3099}'..='\u{309A}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{E0100}'..='\u{E01EF}'
            | '\u{1F3FB}'..='\u{1F3FF}'
            | '\u{200D}'
    )
}

pub(super) fn grapheme_unit_ranges(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    let mut iter = text.char_indices().peekable();
    while let Some((start, first)) = iter.next() {
        let mut end = start + first.len_utf8();
        let mut prev_was_zwj = first == '\u{200D}';
        // Bind Thai/Lao preposed vowels to the following consonant cluster so
        // leading vowel + consonant + combining tone/vowel marks stay together.
        if matches!(first, '\u{0E40}'..='\u{0E44}')
            && let Some(&(_, next_ch)) = iter.peek()
            && matches!(next_ch, '\u{0E01}'..='\u{0E2E}')
        {
            let (ci, ch) = iter.next().expect("peeked char");
            end = ci + ch.len_utf8();
        } else if matches!(first, '\u{0EC0}'..='\u{0EC4}')
            && let Some(&(_, next_ch)) = iter.peek()
            && matches!(next_ch, '\u{0E81}'..='\u{0EAE}')
        {
            let (ci, ch) = iter.next().expect("peeked char");
            end = ci + ch.len_utf8();
        }
        while let Some(&(ci, next_ch)) = iter.peek() {
            if prev_was_zwj {
                iter.next();
                end = ci + next_ch.len_utf8();
                prev_was_zwj = next_ch == '\u{200D}';
                continue;
            }
            if is_combining_or_extender(next_ch) {
                iter.next();
                end = ci + next_ch.len_utf8();
                prev_was_zwj = next_ch == '\u{200D}';
            } else {
                break;
            }
        }
        ranges.push(start..end);
    }
    ranges
}

fn snap_offset_to_grapheme_end(
    unit_ranges: &[std::ops::Range<usize>],
    byte_offset: usize,
) -> usize {
    if byte_offset == 0 {
        return 0;
    }
    for range in unit_ranges {
        if byte_offset <= range.start {
            return range.start;
        }
        if byte_offset <= range.end {
            return range.end;
        }
    }
    unit_ranges.last().map_or(0, |r| r.end)
}

#[allow(clippy::too_many_arguments)]
fn build_word_highlight_runs_inner(
    words: &[LyricWord],
    line_end_ms: Option<u64>,
    clock_ms: u64,
    fg_hex: u32,
    glow: Hsla,
    dark: bool,
    glow_mix_scale: f32,
    glow_luma_boost: f32,
    unsung_alpha: f32,
    sung_glow_mix: f32,
    active_glow_weight: f32,
) -> (String, Vec<(std::ops::Range<usize>, HighlightStyle)>) {
    let mix_scale = if glow_mix_scale.is_finite() {
        glow_mix_scale.clamp(0.5, 1.6)
    } else {
        1.0
    };
    let active_glow = modulate_vocal_glow(glow, glow_luma_boost, dark);
    let mut full_text = String::new();
    let mut raw_spans = Vec::with_capacity(words.len());
    for word in words {
        let start = full_text.len();
        full_text.push_str(&word.text);
        let end = full_text.len();
        if start < end {
            let prog = word_progress(word, line_end_ms, clock_ms).clamp(0.0, 1.0);
            let (word_glow, glow_mix, alpha) = if prog > 0.0 && prog < 1.0 {
                let ramp = if unsung_alpha < 0.36 {
                    prog.sqrt()
                } else {
                    prog
                };
                (
                    active_glow,
                    (active_glow_weight * (1.0 - (prog - 0.5).abs()) * mix_scale).clamp(0.0, 0.94),
                    unsung_alpha + (1.0 - unsung_alpha) * ramp,
                )
            } else if prog >= 1.0 {
                (glow, sung_glow_mix, 1.0)
            } else {
                (glow, 0.0, unsung_alpha)
            };
            let color = blend_lyric_glow(fg_hex, word_glow, glow_mix, alpha, dark);
            raw_spans.push((start, end, color));
        }
    }
    let unit_ranges = grapheme_unit_ranges(&full_text);
    let mut highlights = Vec::with_capacity(raw_spans.len());
    let mut cursor = 0usize;
    for (raw_start, raw_end, color) in raw_spans {
        let start = raw_start.max(cursor);
        let end = snap_offset_to_grapheme_end(&unit_ranges, raw_end).max(start);
        if start < end {
            highlights.push((
                start..end,
                HighlightStyle {
                    color: Some(color),
                    ..Default::default()
                },
            ));
            cursor = end;
        }
    }
    (full_text, highlights)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_word_highlight_runs_with_vocal(
    words: &[LyricWord],
    line_end_ms: Option<u64>,
    clock_ms: u64,
    fg_hex: u32,
    glow: Hsla,
    dark: bool,
    glow_mix_scale: f32,
    glow_luma_boost: f32,
) -> (String, Vec<(std::ops::Range<usize>, HighlightStyle)>) {
    build_word_highlight_runs_inner(
        words,
        line_end_ms,
        clock_ms,
        fg_hex,
        glow,
        dark,
        glow_mix_scale,
        glow_luma_boost,
        0.44,
        0.14,
        0.50,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_kinetic_word_highlight_runs_with_vocal(
    words: &[LyricWord],
    line_end_ms: Option<u64>,
    clock_ms: u64,
    fg_hex: u32,
    glow: Hsla,
    dark: bool,
    glow_mix_scale: f32,
    glow_luma_boost: f32,
) -> (String, Vec<(std::ops::Range<usize>, HighlightStyle)>) {
    let unsung_alpha = if dark { 0.28 } else { 0.34 };
    build_word_highlight_runs_inner(
        words,
        line_end_ms,
        clock_ms,
        fg_hex,
        glow,
        dark,
        glow_mix_scale,
        glow_luma_boost,
        unsung_alpha,
        0.08,
        0.58,
    )
}

fn eval_vocal_curve(line: &LyricLine, clock_ms: u64) -> Option<f32> {
    let curve = &line.vocal_curve_ms;
    if curve.len() < 2 {
        return None;
    }
    let rel_ms = clock_ms.saturating_sub(line.time_ms).min(u32::MAX as u64) as u32;
    if rel_ms <= curve[0] {
        return Some(0.0);
    }
    let last_idx = curve.len() - 1;
    if rel_ms >= curve[last_idx] {
        return Some(1.0);
    }
    for idx in 0..last_idx {
        let a = curve[idx];
        let b = curve[idx + 1];
        if b >= rel_ms {
            let frac = (rel_ms.saturating_sub(a) as f32) / (b.saturating_sub(a).max(1) as f32);
            return Some(((idx as f32 + frac) / last_idx as f32).clamp(0.0, 1.0));
        }
    }
    Some(1.0)
}

pub(super) fn line_sweep_progress(
    line: &LyricLine,
    next_line_time_ms: Option<u64>,
    clock_ms: u64,
) -> f32 {
    if clock_ms <= line.time_ms {
        return 0.0;
    }
    if let Some(vocal_prog) = eval_vocal_curve(line, clock_ms) {
        return vocal_prog;
    }
    let char_count = line
        .text
        .chars()
        .filter(|c| !c.is_whitespace())
        .count()
        .max(1) as u64;
    let natural_cap_ms = char_count.saturating_mul(280).clamp(2_400, 7_200);
    let span = match next_line_time_ms
        .or(line.end_ms)
        .map(|end_ms| end_ms.saturating_sub(line.time_ms))
    {
        Some(gap) => (gap.saturating_mul(90) / 100)
            .max(gap.min(400))
            .min(natural_cap_ms),
        None => natural_cap_ms,
    };
    if span == 0 {
        return 1.0;
    }
    ((clock_ms - line.time_ms) as f32 / span as f32).clamp(0.0, 1.0)
}

fn char_sweep_weight(c: char) -> f32 {
    if c.is_whitespace()
        || matches!(
            c,
            '、' | '。' | ',' | '.' | '!' | '?' | '！' | '？' | '…' | '・'
        )
    {
        0.25
    } else if c.is_ascii_alphanumeric() {
        0.55
    } else {
        1.0
    }
}

#[cfg_attr(not(test), allow(dead_code))]
fn build_line_sweep_highlight_runs(
    text: &str,
    progress: f32,
    fg_hex: u32,
    glow: Hsla,
    dark: bool,
) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    build_line_sweep_highlight_runs_with_vocal(text, progress, fg_hex, glow, dark, 1.0, 0.0)
}

#[allow(clippy::too_many_arguments)]
fn build_line_sweep_highlight_runs_inner(
    text: &str,
    progress: f32,
    fg_hex: u32,
    glow: Hsla,
    dark: bool,
    glow_mix_scale: f32,
    glow_luma_boost: f32,
    unsung_alpha: f32,
    sung_glow_mix: f32,
    kinetic_contrast: bool,
) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let unit_ranges = grapheme_unit_ranges(text);
    if unit_ranges.is_empty() {
        return Vec::new();
    }
    let mix_scale = if glow_mix_scale.is_finite() {
        glow_mix_scale.clamp(0.5, 1.6)
    } else {
        1.0
    };
    let active_glow = modulate_vocal_glow(glow, glow_luma_boost, dark);
    let n = unit_ranges.len();
    let byte_at = |i: usize| {
        if i >= n {
            text.len()
        } else {
            unit_ranges[i].start
        }
    };
    let mut cum_w = Vec::with_capacity(n + 1);
    cum_w.push(0.0_f32);
    let mut total_w = 0.0_f32;
    for range in &unit_ranges {
        let ch = text[range.clone()].chars().next().unwrap_or(' ');
        total_w += char_sweep_weight(ch);
        cum_w.push(total_w);
    }
    let avg_w = (total_w / n as f32).max(0.25);
    let cursor_w = progress.clamp(0.0, 1.0) * (total_w + 1.5 * avg_w);
    let (lead, frac) = if cursor_w < total_w {
        let mut idx = 0usize;
        while idx + 1 < n && cum_w[idx + 1] <= cursor_w {
            idx += 1;
        }
        let span = (cum_w[idx + 1] - cum_w[idx]).max(1e-6);
        (idx, ((cursor_w - cum_w[idx]) / span).clamp(0.0, 1.0))
    } else if cursor_w < total_w + avg_w {
        (n, ((cursor_w - total_w) / avg_w).clamp(0.0, 1.0))
    } else {
        (n + 1, 0.0)
    };

    let mut runs = Vec::with_capacity(5);
    let push_run = |runs: &mut Vec<(std::ops::Range<usize>, HighlightStyle)>,
                    start: usize,
                    end: usize,
                    color: Hsla| {
        if start < end {
            runs.push((
                start..end,
                HighlightStyle {
                    color: Some(color),
                    ..Default::default()
                },
            ));
        }
    };

    let prefix_end = byte_at(lead.saturating_sub(1).min(n));
    push_run(
        &mut runs,
        0,
        prefix_end,
        blend_lyric_glow(fg_hex, glow, sung_glow_mix, 1.0, dark),
    );

    if let Some(prev_idx) = lead.checked_sub(1).filter(|&i| i < n) {
        let edge_base = if kinetic_contrast { 0.58 } else { 0.54 };
        let mix = (edge_base * (1.0 - 0.55 * frac) * mix_scale).clamp(0.0, 0.94);
        push_run(
            &mut runs,
            byte_at(prev_idx),
            byte_at(prev_idx + 1),
            blend_lyric_glow(fg_hex, active_glow, mix, 1.0, dark),
        );
    }

    if lead < n {
        let (mix, lead_alpha) = if kinetic_contrast {
            (
                ((0.30 + 0.52 * frac) * mix_scale).clamp(0.0, 0.96),
                (unsung_alpha + (1.0 - unsung_alpha) * (0.45 + 0.55 * frac))
                    .clamp(unsung_alpha, 1.0),
            )
        } else {
            (
                ((0.20 + 0.44 * frac) * mix_scale).clamp(0.0, 0.92),
                0.72 + 0.28 * frac,
            )
        };
        push_run(
            &mut runs,
            byte_at(lead),
            byte_at(lead + 1),
            blend_lyric_glow(fg_hex, active_glow, mix, lead_alpha, dark),
        );
    }

    if lead + 1 < n {
        let (mix, next_alpha) = if kinetic_contrast {
            (
                (0.20 * frac * mix_scale).clamp(0.0, 0.92),
                (unsung_alpha + 0.22 * frac).clamp(unsung_alpha, 1.0),
            )
        } else {
            (
                (0.18 * frac * mix_scale).clamp(0.0, 0.92),
                unsung_alpha + 0.30 * frac,
            )
        };
        push_run(
            &mut runs,
            byte_at(lead + 1),
            byte_at(lead + 2),
            blend_lyric_glow(fg_hex, active_glow, mix, next_alpha, dark),
        );
    }

    let suffix_start = byte_at((lead + 2).min(n));
    push_run(
        &mut runs,
        suffix_start,
        text.len(),
        rgb(fg_hex).alpha(unsung_alpha).into(),
    );

    runs
}

pub(super) fn build_line_sweep_highlight_runs_with_vocal(
    text: &str,
    progress: f32,
    fg_hex: u32,
    glow: Hsla,
    dark: bool,
    glow_mix_scale: f32,
    glow_luma_boost: f32,
) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let unsung_alpha = if dark { 0.40 } else { 0.44 };
    build_line_sweep_highlight_runs_inner(
        text,
        progress,
        fg_hex,
        glow,
        dark,
        glow_mix_scale,
        glow_luma_boost,
        unsung_alpha,
        0.14,
        false,
    )
}

pub(super) fn build_kinetic_line_sweep_highlight_runs_with_vocal(
    text: &str,
    progress: f32,
    fg_hex: u32,
    glow: Hsla,
    dark: bool,
    glow_mix_scale: f32,
    glow_luma_boost: f32,
) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let unsung_alpha = if dark { 0.28 } else { 0.34 };
    build_line_sweep_highlight_runs_inner(
        text,
        progress,
        fg_hex,
        glow,
        dark,
        glow_mix_scale,
        glow_luma_boost,
        unsung_alpha,
        0.08,
        true,
    )
}

fn lyric_follow_target_y(
    viewport_top: f32,
    viewport_h: f32,
    line_center_y: f32,
    max_offset_y: f32,
) -> f32 {
    (viewport_top + viewport_h * 0.36 - line_center_y).clamp(-max_offset_y.max(0.0), 0.0)
}

pub(super) fn lyric_seek_ms(line_time_ms: u64, offset_ms: i64) -> u64 {
    (line_time_ms as i128 - offset_ms as i128 - 60).clamp(0, u64::MAX as i128) as u64
}

fn sync_offset_delta_ms(line_time_ms: u64, base_ms: u64) -> i64 {
    (line_time_ms as i128 - base_ms as i128).clamp(-30_000, 30_000) as i64
}

fn tap_sync_offset_math(
    bundle: &LyricsBundle,
    playback_pos_ms: u64,
    current_offset_ms: i64,
) -> Option<(usize, i64)> {
    if !bundle.synced || bundle.lines.is_empty() {
        return None;
    }
    let base_ms = playback_pos_ms.saturating_add(60);
    let clock_ms = base_ms.saturating_add_signed(current_offset_ms);
    let active = active_line(bundle, clock_ms);
    let candidates = match active {
        Some(idx) => [Some(idx), (idx + 1 < bundle.lines.len()).then_some(idx + 1)],
        None => {
            let next = bundle
                .lines
                .partition_point(|line| line.time_ms <= clock_ms);
            [
                next.checked_sub(1),
                (next < bundle.lines.len()).then_some(next),
            ]
        }
    };
    let target_idx = candidates
        .into_iter()
        .flatten()
        .min_by_key(|&idx| bundle.lines[idx].time_ms.abs_diff(clock_ms))?;
    let new_offset = sync_offset_delta_ms(bundle.lines[target_idx].time_ms, base_ms);
    Some((target_idx, new_offset))
}

struct SourcePillSpec {
    dot_color: u32,
    text_color: u32,
    label: String,
    tooltip: Option<&'static str>,
}

fn source_pill_spec(
    store: &AppStore,
    p: &RytmThemePalette,
    bundle: &LyricsBundle,
    is_timed: bool,
) -> SourcePillSpec {
    if !is_timed {
        return SourcePillSpec {
            dot_color: p.muted_text,
            text_color: p.secondary_text,
            label: store.t("Plain", "プレーン").to_owned(),
            tooltip: None,
        };
    }
    let has_words = bundle.lines.iter().any(|line| !line.words.is_empty());
    let has_vocal_map = !has_words
        && bundle
            .lines
            .iter()
            .any(|line| line.vocal_curve_ms.len() >= 2);
    let src = bundle.source.trim();
    let lower = src.to_ascii_lowercase();
    let (dot_color, text_color, mut label, mut tooltip) =
        if lower == "ytmusic" || lower.starts_with("ytmusic:") {
            (
                p.secondary_accent,
                p.secondary_text,
                store.t("YTM Synced", "YTM 同期").to_owned(),
                None,
            )
        } else if lower == "lrclib:get" || lower == "lrclib" {
            (
                p.secondary_accent,
                p.secondary_text,
                store.t("LRCLIB Synced", "LRCLIB 同期").to_owned(),
                None,
            )
        } else if lower == "lrclib:search" {
            (
                p.warning,
                p.warning,
                store.t("LRCLIB · Search", "LRCLIB · 検索").to_owned(),
                Some(store.t(
                    "Timing off? Open adjustments and choose Sync Here.",
                    "歌詞がずれたら、調整メニューで「今ここで同期」を選べます。",
                )),
            )
        } else if lower == "youtube:captions" || lower.starts_with("youtube") {
            (
                p.secondary_accent,
                p.secondary_text,
                store.t("YouTube Captions", "YouTube 字幕").to_owned(),
                None,
            )
        } else if !src.is_empty() && lower != "none" {
            (
                p.secondary_accent,
                p.secondary_text,
                src.to_ascii_uppercase(),
                None,
            )
        } else {
            (
                p.secondary_accent,
                p.secondary_text,
                store.t("Synced", "同期").to_owned(),
                None,
            )
        };
    if has_words {
        label.push_str(" · Word");
    } else if has_vocal_map {
        label.push_str(store.t(" · Vocal", " · 声同期"));
        if tooltip.is_none() {
            tooltip = Some(store.t(
                "Timing refined from vocal frequencies (350-2800 Hz)",
                "ボーカル帯域(350-2800Hz)から自動生成した歌唱マップで同期中",
            ));
        }
    }
    SourcePillSpec {
        dot_color,
        text_color,
        label,
        tooltip,
    }
}

#[derive(Clone, Copy)]
struct LyricsRenderLayout {
    stacked: bool,
    lyrics_col_w: f32,
    lyrics_col_h: f32,
    has_track: bool,
    fill_width: bool,
    primary: Hsla,
    secondary: Hsla,
    luminous: Hsla,
}

struct KineticLyricState {
    track_id: Option<String>,
    last_active: Option<usize>,
    entered_at: Instant,
    cut_energy: f32,
    cut_section_kind: Option<WaveformSectionKind>,
    cut_is_climax: bool,
}

impl Default for KineticLyricState {
    fn default() -> Self {
        Self {
            track_id: None,
            last_active: None,
            entered_at: Instant::now(),
            cut_energy: 0.0,
            cut_section_kind: None,
            cut_is_climax: false,
        }
    }
}

impl KineticLyricState {
    fn sync_cut(
        &mut self,
        track_id: Option<&String>,
        active: Option<usize>,
        energy: f32,
        section_kind: Option<WaveformSectionKind>,
        is_climax: bool,
    ) -> (f32, f32, Option<WaveformSectionKind>, bool) {
        if track_id != self.track_id.as_ref() || active != self.last_active {
            self.track_id = track_id.cloned();
            self.last_active = active;
            self.entered_at = Instant::now();
            self.cut_energy = energy;
            self.cut_section_kind = section_kind;
            self.cut_is_climax = is_climax;
        }
        (
            self.entered_at.elapsed().as_secs_f32(),
            self.cut_energy,
            self.cut_section_kind,
            self.cut_is_climax,
        )
    }
}

const PRE_DROP_ANTICIPATION_MS: u64 = 400;

fn effective_waveform_frame(store: &AppStore, reduce_motion: bool) -> WaveformFrameSample {
    let mut sample = store.waveform_frame;
    sample.fx_mode = store.effective_waveform_fx(reduce_motion);
    sample
}

fn pre_drop_anticipation(
    next_drop_ms: Option<u64>,
    fx_mode: WaveformFxMode,
    playing: bool,
    reduce_motion: bool,
) -> f32 {
    if !playing || reduce_motion || fx_mode != WaveformFxMode::Dynamic {
        return 0.0;
    }
    match next_drop_ms {
        Some(rem) if rem <= PRE_DROP_ANTICIPATION_MS => {
            (1.0 - rem as f32 / PRE_DROP_ANTICIPATION_MS as f32).clamp(0.0, 1.0)
        }
        _ => 0.0,
    }
}

fn safe_unit(val: f32) -> f32 {
    if val.is_finite() {
        val.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct StageChoreography {
    pub(super) effective_fx: WaveformFxMode,
    pub(super) anticipation: f32,
    pub(super) drop_impact: f32,
    pub(super) beat_pulse: f32,
    pub(super) energy: f32,
    pub(super) bass: f32,
    pub(super) vocal: f32,
    pub(super) backdrop_dim: f32,
    pub(super) hero_offset_y: f32,
    pub(super) hero_ghost_offset_px: f32,
    pub(super) hero_ghost_alpha_boost: f32,
    pub(super) hero_shadow_alpha_boost: f32,
    pub(super) hero_shadow_blur: f32,
    pub(super) hero_rim_alpha: f32,
    pub(super) vocal_glow_mix_scale: f32,
    pub(super) vocal_glow_luma_boost: f32,
    pub(super) calm_energy: f32,
    pub(super) calm_vocal: f32,
    pub(super) calm_static: bool,
}

impl StageChoreography {
    fn from_frame(sample: &WaveformFrameSample, playing: bool, reduce_motion: bool) -> Self {
        let effective_fx = if reduce_motion {
            WaveformFxMode::Off
        } else {
            sample.fx_mode
        };
        let calm_static = reduce_motion || effective_fx == WaveformFxMode::Off;
        if !playing || calm_static {
            return Self {
                effective_fx,
                anticipation: 0.0,
                drop_impact: 0.0,
                beat_pulse: 0.0,
                energy: 0.0,
                bass: 0.0,
                vocal: 0.0,
                backdrop_dim: 0.0,
                hero_offset_y: 0.0,
                hero_ghost_offset_px: 0.0,
                hero_ghost_alpha_boost: 0.0,
                hero_shadow_alpha_boost: 0.0,
                hero_shadow_blur: 28.0,
                hero_rim_alpha: 0.0,
                vocal_glow_mix_scale: 1.0,
                vocal_glow_luma_boost: 0.0,
                calm_energy: 0.0,
                calm_vocal: 0.0,
                calm_static,
            };
        }

        let raw_energy = safe_unit(sample.energy);
        let raw_bass = safe_unit(sample.bass);
        let raw_vocal = safe_unit(sample.vocal);
        let raw_beat = safe_unit(sample.beat_pulse);
        let raw_drop = safe_unit(sample.drop_impact);

        let calm_energy = ((raw_energy * 0.55 + raw_vocal * 0.45).clamp(0.0, 1.0)) * 0.35;
        let calm_vocal = raw_vocal * 0.35;

        match effective_fx {
            WaveformFxMode::Off => unreachable!(),
            WaveformFxMode::Subtle => {
                let vocal_env = (0.68 * raw_vocal + 0.32 * raw_energy).clamp(0.0, 1.0);
                let energy = (raw_energy * 0.45).clamp(0.0, 0.45);
                let vocal = (raw_vocal * 0.55).clamp(0.0, 0.55);
                Self {
                    effective_fx,
                    anticipation: 0.0,
                    drop_impact: 0.0,
                    beat_pulse: (raw_beat * 0.35).clamp(0.0, 0.35),
                    energy,
                    bass: (raw_bass * 0.45).clamp(0.0, 0.45),
                    vocal,
                    backdrop_dim: 0.0,
                    hero_offset_y: 0.0,
                    hero_ghost_offset_px: 0.0,
                    hero_ghost_alpha_boost: 0.0,
                    hero_shadow_alpha_boost: (0.14 * vocal + 0.08 * energy).clamp(0.0, 0.20),
                    hero_shadow_blur: 28.0,
                    hero_rim_alpha: 0.0,
                    vocal_glow_mix_scale: 0.90 + 0.25 * vocal_env,
                    vocal_glow_luma_boost: 0.06 * vocal_env,
                    calm_energy,
                    calm_vocal,
                    calm_static: false,
                }
            }
            WaveformFxMode::Dynamic => {
                let anticipation = pre_drop_anticipation(
                    sample.next_drop_ms,
                    effective_fx,
                    playing,
                    reduce_motion,
                );
                let anticipation_only = anticipation * (1.0 - raw_drop);
                let backdrop_dim = (0.06 * anticipation_only).clamp(0.0, 0.06);
                let hero_offset_y = (2.5 * anticipation_only
                    - 1.8 * raw_beat * (1.0 - 0.5 * anticipation)
                    - 4.5 * raw_drop)
                    .clamp(-6.5, 3.0);
                let hero_ghost_offset_px = (-1.5 * anticipation_only
                    + 1.2 * raw_beat * (1.0 - 0.5 * anticipation)
                    + 3.0 * raw_drop)
                    .clamp(-1.5, 4.2);
                let hero_ghost_alpha_boost =
                    (-0.03 * anticipation_only + 0.05 * raw_beat + 0.10 * raw_drop)
                        .clamp(-0.03, 0.16);
                let hero_shadow_alpha_boost = (-0.05 * anticipation_only
                    + 0.16 * raw_vocal
                    + 0.08 * raw_energy
                    + 0.16 * raw_beat
                    + 0.26 * raw_drop)
                    .clamp(-0.05, 0.44);
                let hero_shadow_blur =
                    (28.0 - 6.0 * anticipation_only + 10.0 * raw_beat + 20.0 * raw_drop)
                        .clamp(22.0, 58.0);
                let hero_rim_alpha =
                    (0.12 * anticipation_only + 0.10 * raw_beat + 0.46 * raw_drop).clamp(0.0, 0.48);
                let vocal_env = (0.70 * raw_vocal + 0.30 * raw_energy).clamp(0.0, 1.0);
                Self {
                    effective_fx,
                    anticipation,
                    drop_impact: raw_drop,
                    beat_pulse: raw_beat,
                    energy: raw_energy,
                    bass: raw_bass,
                    vocal: raw_vocal,
                    backdrop_dim,
                    hero_offset_y,
                    hero_ghost_offset_px,
                    hero_ghost_alpha_boost,
                    hero_shadow_alpha_boost,
                    hero_shadow_blur,
                    hero_rim_alpha,
                    vocal_glow_mix_scale: 0.78 + 0.62 * vocal_env,
                    vocal_glow_luma_boost: 0.14 * vocal_env,
                    calm_energy,
                    calm_vocal,
                    calm_static: false,
                }
            }
        }
    }
}

fn calm_energy_bar_metrics(progress: f32, calm_vocal: f32) -> (f32, f32) {
    let prog = safe_unit(progress);
    let vocal = safe_unit(calm_vocal).min(0.35);
    if vocal <= 1e-4 {
        return (prog, 0.0);
    }
    let norm = (vocal / 0.35).clamp(0.0, 1.0);
    let height_frac = (prog + 0.14 * norm * (1.0 - prog * 0.65)).clamp(0.0, 1.0);
    let luma_boost = 0.09 * norm;
    (height_frac, luma_boost)
}

struct KineticLyricsParams {
    active: Option<usize>,
    clock_ms: u64,
    offset_ms: i64,
    scale: f32,
    lyrics_col_w: f32,
    lyrics_col_h: f32,
    full_bleed: bool,
    primary: Hsla,
    secondary: Hsla,
    luminous: Hsla,
}

fn render_kinetic_lyrics_body(
    app: &UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
    bundle: &LyricsBundle,
    params: KineticLyricsParams,
) -> AnyElement {
    let p = active_palette(app);
    let store = &app.store;
    let reduce_motion = cx.reduce_motion();
    let is_playing = store.playback.status == PlaybackStatus::Playing;
    let current_track = store.playback.current_track.as_ref();
    let track_id = current_track.map(|track| &track.id);

    // Raw playback waveform_frame owns beats, anticipation, sections, and drop impact;
    // offset-adjusted params.clock_ms owns active lines and sweep progress.
    let wf_sample = effective_waveform_frame(store, reduce_motion);
    let choreo = StageChoreography::from_frame(&wf_sample, is_playing, reduce_motion);

    let wf = current_track.and_then(|t| store.waveform.as_ref().filter(|w| w.track_id == t.id));
    let bpm = wf.and_then(|w| w.map.bpm);
    let section_kind = wf_sample
        .section_kind
        .or_else(|| wf.and_then(|w| w.section_at(store.playback_position_ms()).map(|s| s.kind)));
    let is_climax = wf_sample.is_climax
        || matches!(
            section_kind,
            Some(WaveformSectionKind::Chorus | WaveformSectionKind::Drop)
        );

    let kinetic_state = window.use_state(cx, |_, _| KineticLyricState::default());
    let (entered_elapsed_s, cut_energy, cut_section_kind, cut_is_climax) =
        kinetic_state.update(cx, |st, _| {
            st.sync_cut(
                track_id,
                params.active,
                choreo.energy,
                section_kind,
                is_climax,
            )
        });

    let active_line_ref = params.active.and_then(|idx| bundle.lines.get(idx));
    let next_raw_time_ms = params
        .active
        .and_then(|idx| bundle.lines.get(idx + 1).map(|l| l.time_ms));
    let prev_line = params.active.and_then(|idx| {
        bundle.lines[..idx]
            .iter()
            .rev()
            .find(|line| !line.text.trim().is_empty())
    });
    let next_search_start = params.active.map_or_else(
        || {
            bundle
                .lines
                .partition_point(|line| line.time_ms <= params.clock_ms)
        },
        |idx| idx + 1,
    );
    let next_line = bundle
        .lines
        .get(next_search_start..)
        .and_then(|rest| rest.iter().find(|line| !line.text.trim().is_empty()));

    let interlude_label = store.t("INSTRUMENTAL", "INSTRUMENTAL · 間奏");

    super::kinetic_pv::render_jizura_kinetic_stage(
        window,
        cx,
        super::kinetic_pv::JizuraStageInput {
            track_id: track_id.map(String::as_str),
            track_title: current_track.map(|t| t.title.as_str()),
            track_artist: current_track.map(|t| t.artist.as_str()),
            active_index: params.active,
            active_line: active_line_ref,
            prev_line,
            next_line,
            next_raw_time_ms,
            clock_ms: params.clock_ms,
            offset_ms: params.offset_ms,
            elapsed_s: entered_elapsed_s,
            choreo,
            bpm,
            section_kind,
            is_climax,
            cut_energy,
            cut_section_kind,
            cut_is_climax,
            spectrum_smooth: &store.spectrum_smooth,
            stage_w: params.lyrics_col_w,
            stage_h: params.lyrics_col_h,
            user_scale: params.scale,
            is_playing,
            reduce_motion,
            full_bleed: params.full_bleed,
            palette: p,
            primary: params.primary,
            secondary: params.secondary,
            luminous: params.luminous,
            interlude_label,
        },
    )
}

pub(super) fn seek_stage_to(
    app: &mut UltraFastApp,
    target_ms: u64,
    cx: &mut Context<UltraFastApp>,
) {
    let dur_ms = app.store.playback.duration_ms.max(
        app.store
            .playback
            .current_track
            .as_ref()
            .map_or(0, |track| track.duration_ms),
    );
    let clamped = if dur_ms > 0 {
        target_ms.min(dur_ms)
    } else {
        target_ms
    };
    app.store.reset_clock(clamped);
    app.store.seed_waveform_seek(clamped);
    app.playback(PlaybackCommand::Seek(clamped), cx);
    cx.notify();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SongArcVariant {
    StagePane,
    KineticHud,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SongArcPin {
    start_ms: u64,
    kind: WaveformSectionKind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct SongArcBar {
    peak: f32,
    low: f32,
    mid: f32,
    high: f32,
    is_climax: bool,
    covered: bool,
}

fn is_climax_section(kind: WaveformSectionKind) -> bool {
    matches!(
        kind,
        WaveformSectionKind::Chorus | WaveformSectionKind::Drop
    )
}

fn collect_song_arc_pins(wf: &IndexedWaveform, dur_ms: u64) -> Vec<SongArcPin> {
    let mut raw: Vec<SongArcPin> = wf
        .sections
        .iter()
        .filter(|sec| is_climax_section(sec.kind))
        .map(|sec| SongArcPin {
            start_ms: sec.start_ms,
            kind: sec.kind,
        })
        .collect();
    if raw.is_empty() {
        if let Some(ms) = wf.map.peak_drop_ms {
            raw.push(SongArcPin {
                start_ms: ms,
                kind: WaveformSectionKind::Drop,
            });
        }
        if let Some(ms) = wf.map.climax_ms {
            raw.push(SongArcPin {
                start_ms: ms,
                kind: WaveformSectionKind::Chorus,
            });
        }
    }
    if raw.is_empty() {
        return raw;
    }
    raw.sort_by_key(|pin| pin.start_ms);

    let min_gap_ms = ((dur_ms as f64 * 0.03) as u64).max(2_000);
    let mut deduped: Vec<SongArcPin> = Vec::with_capacity(raw.len().min(8));
    for pin in raw {
        if let Some(prev) = deduped.last_mut()
            && pin.start_ms.saturating_sub(prev.start_ms) < min_gap_ms
        {
            if pin.kind == WaveformSectionKind::Drop && prev.kind != WaveformSectionKind::Drop {
                *prev = pin;
            }
            continue;
        }
        deduped.push(pin);
        if deduped.len() >= 8 {
            break;
        }
    }
    deduped
}

fn song_arc_bpm_section_label(
    wf: Option<&IndexedWaveform>,
    sample: &WaveformFrameSample,
    pos_ms: u64,
    ja: bool,
) -> (String, Option<WaveformSectionKind>) {
    let bpm = wf
        .and_then(|w| w.map.bpm)
        .filter(|b| b.is_finite() && (20.0..=300.0).contains(b))
        .map(|b| b.round() as u32);
    let section = sample
        .section_kind
        .or_else(|| wf.and_then(|w| w.section_at(pos_ms).map(|s| s.kind)));
    let label = match (bpm, section) {
        (Some(bpm), Some(kind)) => format!("{bpm} BPM · {}", waveform::section_label(kind, ja)),
        (None, Some(kind)) => waveform::section_label(kind, ja).to_owned(),
        (Some(bpm), None) => format!("{bpm} BPM"),
        (None, None) => String::new(),
    };
    (label, section)
}

fn sample_arc_bar(
    wf: &IndexedWaveform,
    bar_idx: usize,
    bar_count: usize,
    span_ms: u64,
) -> SongArcBar {
    let n = wf.map.peaks.len();
    if n == 0 || bar_count == 0 || span_ms == 0 || wf.map.covered_ms == 0 {
        return SongArcBar {
            peak: 0.0,
            low: 0.0,
            mid: 0.0,
            high: 0.0,
            is_climax: false,
            covered: false,
        };
    }
    let bar_count_f = bar_count as f64;
    let t0_ms = ((bar_idx as f64 / bar_count_f) * span_ms as f64) as u64;
    let t1_ms = ((((bar_idx + 1) as f64) / bar_count_f) * span_ms as f64) as u64;
    let t_mid_ms = t0_ms.saturating_add(t1_ms.saturating_sub(t0_ms) / 2);
    let covered = t_mid_ms <= wf.map.covered_ms;
    let is_climax = wf
        .section_at(t_mid_ms)
        .is_some_and(|sec| is_climax_section(sec.kind));
    if !covered {
        return SongArcBar {
            peak: 0.0,
            low: 0.0,
            mid: 0.0,
            high: 0.0,
            is_climax,
            covered: false,
        };
    }

    let (i0, i1) = if wf.map.bin_width_ms > 0 {
        let bw = wf.map.bin_width_ms as f64;
        let s = ((t0_ms as f64 / bw).floor() as usize).min(n - 1);
        let e = (((t1_ms as f64 / bw).ceil() as usize).max(s + 1)).min(n);
        (s, e)
    } else {
        let map_span = wf.map.duration_ms.max(wf.map.covered_ms).max(1) as f64;
        let s = (((t0_ms as f64 / map_span) * n as f64).floor() as usize).min(n - 1);
        let e = ((((t1_ms as f64 / map_span) * n as f64).ceil() as usize).max(s + 1)).min(n);
        (s, e)
    };

    let mut peak_u8 = 0_u8;
    let mut low_sum = 0_u32;
    let mut mid_sum = 0_u32;
    let mut high_sum = 0_u32;
    let count = (i1 - i0).max(1) as f32;
    for i in i0..i1 {
        peak_u8 = peak_u8.max(wf.map.peaks[i]);
        low_sum += u32::from(wf.map.low.get(i).copied().unwrap_or(0));
        mid_sum += u32::from(wf.map.mid.get(i).copied().unwrap_or(0));
        high_sum += u32::from(wf.map.high.get(i).copied().unwrap_or(0));
    }

    SongArcBar {
        peak: (f32::from(peak_u8) / 255.0).clamp(0.0, 1.0),
        low: ((low_sum as f32 / count) / 255.0).clamp(0.0, 1.0),
        mid: ((mid_sum as f32 / count) / 255.0).clamp(0.0, 1.0),
        high: ((high_sum as f32 / count) / 255.0).clamp(0.0, 1.0),
        is_climax,
        covered: true,
    }
}

fn collect_upcoming_lyric_ticks(
    bundle: Option<&LyricsBundle>,
    offset_ms: i64,
    pos_ms: u64,
    dur_ms: u64,
) -> Vec<(f32, bool)> {
    let Some(bundle) = bundle.filter(|b| b.synced && !b.lines.is_empty()) else {
        return Vec::new();
    };
    if dur_ms == 0 {
        return Vec::new();
    }
    let mut ticks = Vec::with_capacity(bundle.lines.len().min(128));
    let mut last_frac = -1.0_f32;
    for line in &bundle.lines {
        if line.text.trim().is_empty() {
            continue;
        }
        let raw_ms = lyric_seek_ms(line.time_ms, offset_ms);
        if raw_ms > dur_ms {
            continue;
        }
        let frac = (raw_ms as f32 / dur_ms as f32).clamp(0.0, 1.0);
        if frac - last_frac < 0.006 {
            continue;
        }
        last_frac = frac;
        ticks.push((frac, raw_ms >= pos_ms));
    }
    ticks
}

fn render_song_arc(
    app: &UltraFastApp,
    cx: &Context<UltraFastApp>,
    variant: SongArcVariant,
) -> Option<AnyElement> {
    let store = &app.store;
    let track = store.playback.current_track.as_ref()?;
    let p = active_palette(app);
    let glass = glass_mode(app);
    let ja = store.t("en", "ja") == "ja";
    let reduce_motion = cx.reduce_motion();
    let is_playing = store.playback.status == PlaybackStatus::Playing;

    let wf = store
        .waveform
        .as_ref()
        .filter(|w| w.track_id == track.id)
        .cloned();
    let pos_ms = store.playback_position_ms();
    let dur_ms = store.playback.duration_ms.max(track.duration_ms).max(
        wf.as_ref()
            .map_or(0, |w| w.map.duration_ms.max(w.map.covered_ms)),
    );
    let progress = if dur_ms > 0 {
        (pos_ms as f32 / dur_ms as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let wf_sample = effective_waveform_frame(store, reduce_motion);
    let choreo = StageChoreography::from_frame(&wf_sample, is_playing, reduce_motion);
    let (pill_label, cur_section) =
        song_arc_bpm_section_label(wf.as_deref(), &wf_sample, pos_ms, ja);
    let dot_color = cur_section.map_or_else(
        || Hsla::from(rgb(p.accent)),
        |kind| waveform::section_accent_color(&p, kind),
    );
    let has_climax = wf.as_deref().is_some_and(|w| {
        !w.climax_starts.is_empty() || w.map.peak_drop_ms.is_some() || w.map.climax_ms.is_some()
    });
    let pins = wf
        .as_deref()
        .map(|w| collect_song_arc_pins(w, dur_ms))
        .unwrap_or_default();

    let bundle = store
        .lyrics
        .as_ref()
        .filter(|b| b.track_id == track.id && b.synced && !b.lines.is_empty());
    let lyric_ticks =
        collect_upcoming_lyric_ticks(bundle, store.lyrics_offset.offset_ms, pos_ms, dur_ms);

    let (pill_id, pin_id_prefix, canvas_h, pin_rail_h) = match variant {
        SongArcVariant::StagePane => ("stage-arc-climax-pill", "stage-arc-pin", 28.0_f32, 12.0_f32),
        SongArcVariant::KineticHud => ("stage-hud-climax-pill", "stage-hud-pin", 18.0_f32, 9.0_f32),
    };

    let jump_tip: SharedString = if has_climax {
        store
            .t("Jump to next Chorus / Drop", "次のサビ・ドロップへジャンプ")
            .into()
    } else {
        store
            .t("Current tempo & section", "現在のテンポとセクション")
            .into()
    };

    let show_pill = has_climax || !pill_label.is_empty();
    let pill_label = if has_climax && pill_label.is_empty() {
        store.t("Next highlight", "次の見せ場へ").to_owned()
    } else {
        pill_label
    };
    let pill_h = px(20.0);
    let climax_pill = div()
        .id(pill_id)
        .flex_none()
        .h(pill_h)
        .px(px(7.0))
        .rounded_full()
        .bg(dot_color.opacity(if has_climax { 0.16 } else { 0.10 }))
        .border_1()
        .border_color(dot_color.opacity(if has_climax { 0.44 } else { 0.24 }))
        .flex()
        .items_center()
        .gap(px(5.0))
        .when(has_climax, |el| {
            el.cursor_pointer()
                .hover(|s| s.bg(dot_color.opacity(0.28)))
                .on_click(cx.listener(|app, _, _, cx| {
                    app.jump_to_next_climax(cx);
                }))
        })
        .tooltip(move |window, cx| Tooltip::new(jump_tip.clone()).build(window, cx))
        .child(div().size(px(6.0)).rounded_full().bg(dot_color))
        .child(
            div()
                .text_size(px(10.5))
                .font_semibold()
                .font_features(tabular_nums())
                .text_color(rgb(if has_climax {
                    p.foreground
                } else {
                    p.secondary_text
                }))
                .whitespace_nowrap()
                .child(pill_label),
        );

    let pin_rail = (!pins.is_empty() && dur_ms > 0).then(|| {
        div()
            .relative()
            .w_full()
            .h(px(pin_rail_h))
            .children(pins.iter().enumerate().map(|(ix, pin)| {
                let frac = (pin.start_ms as f32 / dur_ms as f32).clamp(0.02, 0.98);
                let pin_color = waveform::section_accent_color(&p, pin.kind);
                let target_ms = pin.start_ms;
                let tip: SharedString = format!(
                    "{} · {}",
                    waveform::section_label(pin.kind, ja),
                    timestamp(pin.start_ms)
                )
                .into();
                let is_drop = pin.kind == WaveformSectionKind::Drop;
                div()
                    .id((pin_id_prefix, ix))
                    .absolute()
                    .top_0()
                    .left(gpui::relative(frac))
                    .ml(px(-pin_rail_h * 0.5))
                    .w(px(pin_rail_h))
                    .h(px(pin_rail_h))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(pin_color.opacity(0.24)).rounded_full())
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |app, _, _, cx| {
                        cx.stop_propagation();
                        seek_stage_to(app, target_ms, cx);
                    }))
                    .child(
                        div()
                            .size(px(if is_drop { 6.0 } else { 5.0 }))
                            .rounded(px(if is_drop { 1.5 } else { 99.0 }))
                            .bg(pin_color)
                            .border_1()
                            .border_color(rgb(p.panel).alpha(0.85)),
                    )
            }))
    });

    let entity = cx.entity().downgrade();
    let wf_paint = wf.clone();
    let pins_paint = pins;
    let ticks_paint = lyric_ticks;
    let beat_halo = if choreo.effective_fx == WaveformFxMode::Dynamic {
        choreo.beat_pulse.max(choreo.drop_impact)
    } else {
        0.0
    };
    let luminous = art_color(&store.playback.palette.accent_luminous, p.accent);

    let wave_canvas = canvas(
        move |bounds, window, _cx| {
            let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
            (bounds, hitbox)
        },
        move |bounds, (_, hitbox), window, _cx| {
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            if !w.is_finite() || !h.is_finite() || w <= 4.0 || h <= 4.0 {
                return;
            }

            let tick_band_h = if ticks_paint.is_empty() { 0.0 } else { 4.5 };
            let wave_h = (h - tick_band_h).max(8.0);
            let wave_top = bounds.origin.y;

            if let Some(wf_ref) = wf_paint.as_deref()
                && dur_ms > 0
            {
                for sec in &wf_ref.sections {
                    if !is_climax_section(sec.kind) {
                        continue;
                    }
                    let s0 = (sec.start_ms as f32 / dur_ms as f32).clamp(0.0, 1.0);
                    let s1 = (sec.end_ms as f32 / dur_ms as f32).clamp(s0, 1.0);
                    let sw = ((s1 - s0) * w).max(2.0);
                    let sec_color = waveform::section_accent_color(&p, sec.kind);
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(bounds.origin.x + px(s0 * w), wave_top),
                                size(px(sw), px(wave_h)),
                            ),
                            sec_color.opacity(if p.dark { 0.11 } else { 0.09 }),
                        )
                        .corner_radii(px(2.0)),
                    );
                }
            }

            let bar_count = ((w / 4.5).round() as usize).clamp(64, 96);
            let step = w / bar_count as f32;
            let bar_w = (step * 0.64).clamp(1.2, (step - 0.5).max(1.2));
            let min_h = (wave_h * 0.14).clamp(2.0, wave_h);
            let radius = px((bar_w * 0.5).min(1.5));
            let idle_placeholder = Hsla::from(rgb(p.muted_text)).opacity(0.24);

            for i in 0..bar_count {
                let frac = (i as f32 + 0.5) / bar_count as f32;
                let played = dur_ms > 0 && frac <= progress;
                let (bar_h, color) = if let Some(wf_ref) = wf_paint.as_deref() {
                    let bar = sample_arc_bar(wf_ref, i, bar_count, dur_ms);
                    if bar.covered {
                        let bh = (min_h + bar.peak * (wave_h - min_h)).clamp(min_h, wave_h);
                        let c = waveform::spectral_bar_color(
                            &p,
                            bar.low,
                            bar.mid,
                            bar.high,
                            played,
                            bar.is_climax,
                        );
                        (bh, c)
                    } else {
                        (min_h, idle_placeholder)
                    }
                } else {
                    let c = if played {
                        Hsla::from(rgb(p.accent)).opacity(0.55)
                    } else {
                        idle_placeholder
                    };
                    (min_h, c)
                };

                let bx = bounds.origin.x + px(i as f32 * step + (step - bar_w) * 0.5);
                let by = wave_top + px((wave_h - bar_h) * 0.5);
                window.paint_quad(
                    fill(
                        Bounds::new(point(bx, by), size(px(bar_w), px(bar_h))),
                        color,
                    )
                    .corner_radii(radius),
                );
            }

            if dur_ms > 0 {
                for pin in &pins_paint {
                    let frac = (pin.start_ms as f32 / dur_ms as f32).clamp(0.0, 1.0);
                    let px_x = bounds.origin.x + px(frac * w);
                    let pin_color = waveform::section_accent_color(&p, pin.kind);
                    window.paint_quad(fill(
                        Bounds::new(point(px_x - px(0.5), wave_top), size(px(1.0), px(wave_h))),
                        pin_color.opacity(0.42),
                    ));
                }
            }

            if !ticks_paint.is_empty() {
                let tick_y = bounds.origin.y + px(h - 3.5);
                let mut marked_next = false;
                for &(frac, upcoming) in &ticks_paint {
                    let tx = bounds.origin.x + px(frac * w);
                    let (tick_color, tick_w, tick_h) = if upcoming && !marked_next {
                        marked_next = true;
                        (luminous.opacity(0.92), 2.0_f32, 3.5_f32)
                    } else if upcoming {
                        (
                            Hsla::from(rgb(p.foreground)).opacity(0.45),
                            1.5_f32,
                            3.0_f32,
                        )
                    } else {
                        (
                            Hsla::from(rgb(p.muted_text)).opacity(0.24),
                            1.2_f32,
                            2.5_f32,
                        )
                    };
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(tx - px(tick_w * 0.5), tick_y + px(3.5 - tick_h)),
                                size(px(tick_w), px(tick_h)),
                            ),
                            tick_color,
                        )
                        .corner_radii(px(0.75)),
                    );
                }
            }

            if dur_ms > 0 {
                let head_x = bounds.origin.x + px((progress * w).clamp(1.0, (w - 1.0).max(1.0)));
                if beat_halo > 0.02 {
                    let halo_w = 4.0 + 4.0 * beat_halo;
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(head_x - px(halo_w * 0.5), wave_top),
                                size(px(halo_w), px(wave_h)),
                            ),
                            luminous.opacity((0.26 * beat_halo).clamp(0.0, 0.30)),
                        )
                        .corner_radii(px(halo_w * 0.5)),
                    );
                }
                window.paint_quad(
                    fill(
                        Bounds::new(point(head_x - px(1.0), wave_top), size(px(2.0), px(wave_h))),
                        Hsla::from(rgb(p.foreground)).opacity(0.96),
                    )
                    .corner_radii(px(1.0)),
                );
            }

            let e_down = entity;
            let hb_down = hitbox;
            let pins_click = pins_paint;
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                    return;
                }
                if !hb_down.is_hovered(window) || dur_ms == 0 || w <= 1.0 {
                    return;
                }
                let x_px: f32 = (event.position.x - bounds.origin.x).into();
                let ratio = (x_px / w).clamp(0.0, 1.0);
                let snapped_pin = pins_click.iter().find(|pin| {
                    let pin_x = (pin.start_ms as f32 / dur_ms as f32).clamp(0.0, 1.0) * w;
                    (x_px - pin_x).abs() <= 6.0
                });
                let target_ms = snapped_pin.map_or_else(
                    || (ratio as f64 * dur_ms as f64).round() as u64,
                    |pin| pin.start_ms,
                );
                let _ = e_down.update(cx, |app, cx| {
                    seek_stage_to(app, target_ms, cx);
                });
                cx.stop_propagation();
            });
        },
    )
    .w_full()
    .h(px(canvas_h))
    .cursor_pointer();

    let arc_track = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(1.0))
        .when(
            variant == SongArcVariant::StagePane && pin_rail.is_none(),
            |el| el.child(div().h(px(pin_rail_h))),
        )
        .children(pin_rail)
        .child(wave_canvas);

    match variant {
        SongArcVariant::StagePane => Some(
            div()
                .id("stage-song-arc")
                .w_full()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(9.0))
                .border_1()
                .map(|arc| match glass {
                    Some(mode) => glass_plate(arc, mode, &p, Surface::Card),
                    None => arc.border_color(rgb(p.border)).bg(rgb(p.well).alpha(0.76)),
                })
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .min_h(pill_h)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .font_medium()
                                .text_color(rgb(p.muted_text))
                                .child(store.t("Song structure", "曲の流れ")),
                        )
                        .when(show_pill, |el| el.child(climax_pill)),
                )
                .child(arc_track)
                .into_any_element(),
        ),
        SongArcVariant::KineticHud => Some(
            div()
                .id("stage-hud-song-arc")
                .flex_1()
                .min_w(px(110.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(arc_track)
                .when(show_pill, |el| el.child(climax_pill))
                .into_any_element(),
        ),
    }
}

fn render_kinetic_focus_hud(
    app: &UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
    track: Option<&Track>,
) -> AnyElement {
    let p = active_palette(app);
    let store = &app.store;
    let scale_factor = window.scale_factor();
    let art = track
        .and_then(|t| crate::http_client::sized_cover_url(&t.thumbnail_url, 40.0, scale_factor));
    let title = track.map_or_else(
        || store.tr(Text::NothingPlaying).to_owned(),
        |t| t.title.clone(),
    );
    let is_playing = matches!(
        store.playback.status,
        PlaybackStatus::Playing | PlaybackStatus::Loading
    );
    let pos_ms = store.playback_position_ms();
    let dur_ms = store
        .playback
        .duration_ms
        .max(track.map_or(0, |t| t.duration_ms));
    let exit_label = if store.fullscreen {
        store.t("Exit", "終了")
    } else {
        store.t("Exit Focus", "集中モードを終了")
    };
    let was_fullscreen = store.fullscreen;
    let song_arc = render_song_arc(app, cx, SongArcVariant::KineticHud);
    let glass_bg = if p.dark {
        rgb(0x0b0d13).alpha(0.62)
    } else {
        rgb(p.panel).alpha(0.62)
    };
    let glass_border = if p.dark {
        rgb(0xffffff).alpha(0.14)
    } else {
        rgb(p.border).alpha(0.70)
    };

    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom(px(18.0))
        .px(px(20.0))
        .flex()
        .justify_center()
        .child(
            div()
                .id("stage-kinetic-hud")
                .w_full()
                .max_w(px(760.0))
                .px(px(12.0))
                .py(px(6.0))
                .rounded_full()
                .border_1()
                .border_color(glass_border)
                .bg(glass_bg)
                .shadow(vec![BoxShadow {
                    color: rgb(0x000000).alpha(if p.dark { 0.42 } else { 0.16 }).into(),
                    offset: point(px(0.0), px(10.0)),
                    blur_radius: px(28.0),
                    spread_radius: px(-4.0),
                    inset: false,
                }])
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_none()
                        .max_w(px(136.0))
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .child(
                            div()
                                .size(px(26.0))
                                .flex_none()
                                .rounded_full()
                                .overflow_hidden()
                                .bg(rgb(p.well))
                                .when_some(art, |view, art| {
                                    view.child(img(art).size_full().object_fit(ObjectFit::Cover))
                                }),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .font_semibold()
                                .text_color(rgb(p.foreground).alpha(0.92))
                                .child(title),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        .child(
                            Button::new("stage-hud-prev")
                                .ghost()
                                .small()
                                .compact()
                                .rounded_full()
                                .icon(icon(IconName::SkipBack))
                                .accessibility_label(store.tr(Text::Previous))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.dispatch(
                                        ControlAction::Playback(PlaybackCommand::Previous),
                                        window,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new("stage-hud-play-pause")
                                .primary()
                                .small()
                                .compact()
                                .rounded_full()
                                .icon(icon(if is_playing {
                                    IconName::Pause
                                } else {
                                    IconName::Play
                                }))
                                .accessibility_label(store.tr(if is_playing {
                                    Text::Pause
                                } else {
                                    Text::Play
                                }))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.dispatch(
                                        ControlAction::Playback(PlaybackCommand::Toggle),
                                        window,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new("stage-hud-next")
                                .ghost()
                                .small()
                                .compact()
                                .rounded_full()
                                .icon(icon(IconName::SkipForward))
                                .accessibility_label(store.tr(Text::Next))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.dispatch(
                                        ControlAction::Playback(PlaybackCommand::Next),
                                        window,
                                        cx,
                                    );
                                })),
                        ),
                )
                .children(song_arc)
                .child(
                    div()
                        .flex_none()
                        .text_size(px(10.5))
                        .font_features(tabular_nums())
                        .text_color(rgb(p.secondary_text).alpha(0.88))
                        .child(format!("{} / {}", timestamp(pos_ms), timestamp(dur_ms))),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            pill("stage-hud-calm", store.t("Calm", "しっぽり"), false).on_click(
                                cx.listener(|app, _, _, cx| {
                                    app.store
                                        .set_active_lyrics_display_mode(LyricsDisplayMode::Calm);
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(pill("stage-hud-exit-focus", exit_label, false).on_click(
                            cx.listener(move |app, _, window, cx| {
                                if was_fullscreen {
                                    app.dispatch(
                                        ControlAction::Window(WindowAction::ToggleFullscreen),
                                        window,
                                        cx,
                                    );
                                } else {
                                    app.store.focus_mode = false;
                                    cx.notify();
                                }
                            }),
                        )),
                ),
        )
        .into_any_element()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LyricsContent<'a> {
    NoTrack,
    Loading,
    Timed(&'a LyricsBundle),
    Plain(&'a LyricsBundle),
    Missing,
}

impl<'a> LyricsContent<'a> {
    fn resolve(has_track: bool, bundle: Option<&'a LyricsBundle>) -> Self {
        let Some(bundle) = bundle else {
            return if has_track {
                Self::Loading
            } else {
                Self::NoTrack
            };
        };
        if bundle.synced && !bundle.lines.is_empty() {
            return Self::Timed(bundle);
        }
        let has_text = bundle
            .plain
            .as_ref()
            .is_some_and(|text| !text.trim().is_empty())
            || bundle.lines.iter().any(|line| !line.text.trim().is_empty());
        if has_text {
            Self::Plain(bundle)
        } else {
            Self::Missing
        }
    }
}

/// Below this lyric-column width the font-size control joins the Adjust row, so the mode
/// switch, Adjust, focus and queue buttons always fit beside the source pill.
const LYRICS_TOOLBAR_ROOMY_W: f32 = 460.0;
const LYRICS_TOOLBAR_TITLE_W: f32 = 560.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LyricsToolbarPlan {
    compact: bool,
    /// Loading counts as timed so the toolbar keeps its shape across track changes.
    timing: bool,
    font: bool,
}

impl LyricsToolbarPlan {
    fn new(content: LyricsContent<'_>, lyrics_col_w: f32) -> Self {
        let timing = matches!(content, LyricsContent::Timed(_) | LyricsContent::Loading);
        Self {
            compact: lyrics_col_w < LYRICS_TOOLBAR_ROOMY_W,
            timing,
            font: timing || matches!(content, LyricsContent::Plain(_)),
        }
    }

    fn font_in_bar(self) -> bool {
        self.font && !self.compact
    }

    fn font_in_adjust(self) -> bool {
        self.font && self.compact
    }

    fn adjust(self) -> bool {
        self.timing || self.font_in_adjust()
    }

    fn offset_badge(self, offset_ms: i64) -> Option<String> {
        (self.timing && offset_ms != 0).then(|| lyric_offset_label(offset_ms))
    }
}

fn lyric_offset_label(offset_ms: i64) -> String {
    format!("{:+.2}s", offset_ms as f32 / 1000.0)
}

/// Dropping the empty result makes `load_lyrics` fetch the current track again on the next render.
fn clear_missing_lyrics(lyrics: &mut Option<LyricsBundle>, track_id: Option<&str>) -> bool {
    let missing = lyrics.as_ref().is_some_and(|bundle| {
        Some(bundle.track_id.as_str()) == track_id
            && LyricsContent::resolve(true, Some(bundle)) == LyricsContent::Missing
    });
    if missing {
        *lyrics = None;
    }
    missing
}

fn lyrics_panel(
    p: &RytmThemePalette,
    layout: LyricsRenderLayout,
    is_kinetic: bool,
    glass: Option<GlassMode>,
    toolbar: AnyElement,
    body: AnyElement,
    overlay: Option<AnyElement>,
) -> AnyElement {
    let LyricsRenderLayout {
        stacked,
        lyrics_col_w,
        fill_width,
        ..
    } = layout;
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .min_h_0()
        .p(px(if is_kinetic { 8.0 } else { 14.0 }))
        .when(stacked, |view| view.flex_none().w_full().h(px(360.0)))
        .when(!stacked && fill_width, |view| view.flex_1().w_full())
        .when(!stacked && !fill_width, |view| {
            view.w(px(lyrics_col_w)).min_w(px(280.0)).flex_none()
        })
        .rounded(px(f32::from(p.radius_large).max(10.0)))
        .border_1()
        .map(|panel| match glass {
            Some(mode) => {
                glass_plate(panel, mode, p, Surface::Card).shadow(glass_bevel(mode).to_vec())
            }
            None => panel
                .border_color(rgb(p.border).alpha(if is_kinetic { 0.35 } else { 0.8 }))
                .bg(rgb(p.panel).alpha(if is_kinetic { 0.42 } else { 0.78 })),
        })
        .child(toolbar)
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(body)
                .children(overlay),
        )
        .into_any_element()
}

fn render_lyrics(
    app: &UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
    layout: LyricsRenderLayout,
) -> AnyElement {
    let LyricsRenderLayout {
        stacked,
        lyrics_col_w,
        lyrics_col_h,
        has_track,
        fill_width,
        primary,
        secondary,
        luminous,
    } = layout;
    let p = active_palette(app);
    let store = &app.store;
    let track_id = store.playback.current_track.as_ref().map(|track| &track.id);
    let bundle = store
        .lyrics
        .as_ref()
        .filter(|bundle| Some(&bundle.track_id) == track_id);
    let content = LyricsContent::resolve(has_track, bundle);
    let timed = match content {
        LyricsContent::Timed(bundle) => Some(bundle),
        _ => None,
    };
    let is_kinetic =
        store.active_lyrics_display_mode() == LyricsDisplayMode::Kinetic && timed.is_some();
    let full_bleed = fill_width && is_kinetic;
    let clock_ms = lyric_clock_ms(store);
    let active = timed.and_then(|bundle| active_line(bundle, clock_ms));
    let reduce_motion = cx.reduce_motion();
    let scroll_entity = window.use_state(cx, |_, _| LyricScroll::new(reduce_motion));
    let (manual_at, offset_flash_at, row_flash, adjust_open, scroll_handle) =
        scroll_entity.update(cx, |scroll, inner_cx| {
            if track_id != scroll.track_id.as_ref() {
                *scroll = LyricScroll {
                    track_id: track_id.cloned(),
                    adjust_open: scroll.adjust_open.clone(),
                    ..LyricScroll::new(reduce_motion)
                };
            }
            if !is_kinetic {
                follow_lyrics(scroll, active, window, inner_cx);
            }
            (
                scroll.manual_at.clone(),
                scroll.offset_flash_at.clone(),
                scroll.row_flash.clone(),
                scroll.adjust_open.clone(),
                scroll.handle.clone(),
            )
        });

    let manual_paused = manual_at
        .get()
        .is_some_and(|at| at.elapsed().as_secs_f32() < 4.0);

    let offset_ms = store.lyrics_offset.offset_ms;
    let offset_flash_alpha = offset_flash_at
        .get()
        .and_then(|at| {
            let elapsed = at.elapsed().as_secs_f32();
            (!reduce_motion && elapsed < 0.6).then(|| {
                window.request_animation_frame();
                0.22 * (1.0 - elapsed / 0.6)
            })
        })
        .unwrap_or(0.0);

    let plan = LyricsToolbarPlan::new(content, lyrics_col_w);
    let source_bundle = match content {
        LyricsContent::Timed(bundle) | LyricsContent::Plain(bundle) => Some(bundle),
        _ => None,
    };
    let source_pill = source_bundle.map(|bundle| {
        let spec = source_pill_spec(store, &p, bundle, timed.is_some());
        let tooltip = spec
            .tooltip
            .map(SharedString::from)
            .or_else(|| plan.compact.then(|| SharedString::from(spec.label.clone())));
        let pill_el = div()
            .id("stage-lyrics-source")
            .min_w_0()
            .h(px(22.0))
            .px(px(8.0))
            .rounded_full()
            .bg(rgb(p.well))
            .flex()
            .items_center()
            .gap(px(5.0))
            .child(
                div()
                    .flex_none()
                    .size(px(6.0))
                    .rounded_full()
                    .bg(rgb(spec.dot_color)),
            )
            .child(
                div()
                    .min_w_0()
                    .text_size(px(11.0))
                    .font_medium()
                    .text_color(rgb(spec.text_color))
                    .truncate()
                    .child(spec.label),
            );
        if let Some(tip) = tooltip {
            pill_el.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        } else {
            pill_el
        }
    });

    let nudge_btn = |ix: usize,
                     label: &'static str,
                     delta_ms: i64,
                     tip: SharedString,
                     cx: &mut Context<UltraFastApp>| {
        let flash = offset_flash_at.clone();
        let disabled = timed.is_none();
        div()
            .id(("stage-offset", ix))
            .h(px(22.0))
            .px(px(6.0))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(11.0))
            .font_features(tabular_nums())
            .text_color(rgb(if disabled { p.muted_text } else { p.foreground }))
            .when(!disabled, |el| {
                el.cursor_pointer()
                    .hover(|s| s.bg(rgb(p.hover).alpha(0.75)))
                    .on_click(cx.listener(move |app, event: &ClickEvent, _, cx| {
                        let step = if event.modifiers().shift {
                            delta_ms * 5
                        } else {
                            delta_ms
                        };
                        let next =
                            (app.store.lyrics_offset.offset_ms + step).clamp(-30_000, 30_000);
                        app.save_lyrics_offset(next, cx);
                        flash.set(Some(Instant::now()));
                    }))
            })
            .when(disabled, |el| el.opacity(0.4))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .child(label)
    };

    let later_tip: SharedString = store
        .t(
            "Lyrics later (-0.1s / Shift: -0.5s)",
            "歌詞を遅らせる (-0.1s / Shift: -0.5s)",
        )
        .into();
    let earlier_tip: SharedString = store
        .t(
            "Lyrics earlier (+0.1s / Shift: +0.5s)",
            "歌詞を早める (+0.1s / Shift: +0.5s)",
        )
        .into();
    let reset_tip: SharedString = store
        .t("Reset offset (0s)", "オフセットをリセット (0s)")
        .into();
    let sync_here_tip: SharedString = store
        .t(
            "Anchor nearest lyric line to current playback",
            "最も近い歌詞行を現在の再生位置に同期",
        )
        .into();

    let reset_disabled = timed.is_none() || offset_ms == 0;
    let reset_flash = offset_flash_at.clone();
    let reset_btn = div()
        .id("stage-offset-reset")
        .size(px(22.0))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .opacity(if offset_ms == 0 { 0.4 } else { 0.9 })
        .when(!reset_disabled, |el| {
            el.cursor_pointer()
                .hover(|s| s.bg(rgb(p.hover).alpha(0.75)))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.save_lyrics_offset(0, cx);
                    reset_flash.set(Some(Instant::now()));
                }))
        })
        .tooltip(move |window, cx| Tooltip::new(reset_tip.clone()).build(window, cx))
        .child(
            svg()
                .data(ROTATE_CCW)
                .size(px(12.0))
                .text_color(rgb(p.secondary_text)),
        );

    let sync_here_disabled = timed.is_none();
    let sync_here_flash = offset_flash_at.clone();
    let sync_here_row_flash = row_flash.clone();
    let sync_here_btn = div()
        .id("stage-sync-here")
        .h(px(22.0))
        .px(px(if full_bleed { 6.0 } else { 8.0 }))
        .rounded_full()
        .flex()
        .items_center()
        .gap(px(4.0))
        .bg(rgb(p.accent).alpha(if full_bleed { 0.12 } else { 0.16 }))
        .border_1()
        .border_color(rgb(p.accent).alpha(if full_bleed { 0.30 } else { 0.45 }))
        .text_size(px(11.0))
        .font_semibold()
        .text_color(rgb(p.accent))
        .whitespace_nowrap()
        .when(!sync_here_disabled, |el| {
            el.cursor_pointer()
                .hover(|s| s.bg(rgb(p.accent).alpha(0.26)))
                .on_click(cx.listener(move |app, _, _, cx| {
                    let track_id = app
                        .store
                        .playback
                        .current_track
                        .as_ref()
                        .map(|track| &track.id);
                    let Some(bundle) = app
                        .store
                        .lyrics
                        .as_ref()
                        .filter(|bundle| Some(&bundle.track_id) == track_id)
                    else {
                        return;
                    };
                    let pos_ms = app.store.playback_position_ms();
                    let cur_off = app.store.lyrics_offset.offset_ms;
                    if let Some((idx, new_offset)) = tap_sync_offset_math(bundle, pos_ms, cur_off) {
                        app.save_lyrics_offset(new_offset, cx);
                        let now = Instant::now();
                        sync_here_flash.set(Some(now));
                        sync_here_row_flash.set(Some((idx, now)));
                    }
                }))
        })
        .when(sync_here_disabled, |el| el.opacity(0.4))
        .tooltip(move |window, cx| Tooltip::new(sync_here_tip.clone()).build(window, cx))
        .child(
            svg()
                .data(CROSSHAIR)
                .size(px(12.0))
                .text_color(rgb(p.accent)),
        )
        .when(!full_bleed, |el| {
            el.child(store.t("Sync Here", "今ここで同期"))
        });

    let minus_nudge = nudge_btn(0, "-0.1s", -100, later_tip, cx);
    let plus_nudge = nudge_btn(1, "+0.1s", 100, earlier_tip, cx);

    let sync_capsule = div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(if full_bleed { 24.0 } else { 26.0 }))
        .px(px(if full_bleed { 2.0 } else { 3.0 }))
        .gap(px(2.0))
        .rounded_full()
        .when(!full_bleed, |el| {
            el.bg(rgb(p.well).alpha(0.7))
                .border_1()
                .border_color(rgb(p.border))
        })
        .child(minus_nudge)
        .child(
            div()
                .min_w(px(if full_bleed { 44.0 } else { 52.0 }))
                .h(px(22.0))
                .px(px(if full_bleed { 4.0 } else { 6.0 }))
                .rounded_full()
                .when(offset_flash_alpha > 0.0, |el| {
                    el.bg(rgb(p.accent).alpha(offset_flash_alpha))
                })
                .flex()
                .items_center()
                .justify_center()
                .gap(px(4.0))
                .when(offset_ms != 0, |el| {
                    el.child(div().size(px(5.0)).rounded_full().bg(rgb(p.accent)))
                })
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_semibold()
                        .font_features(tabular_nums())
                        .text_color(rgb(if offset_ms == 0 {
                            p.muted_text
                        } else {
                            p.accent
                        }))
                        .child(lyric_offset_label(offset_ms)),
                ),
        )
        .child(plus_nudge)
        .when(!full_bleed || offset_ms != 0, |el| el.child(reset_btn));

    let font_control = div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(24.0))
        .rounded_full()
        .when(!full_bleed, |el| {
            el.bg(rgb(p.well).alpha(0.7))
                .border_1()
                .border_color(rgb(p.border))
        })
        .overflow_hidden()
        .children(
            [("A-", -0.1_f32), ("A+", 0.1_f32)]
                .into_iter()
                .enumerate()
                .map(|(ix, (label, delta))| {
                    let tip: SharedString = if ix == 0 {
                        store.t("Decrease lyric size", "歌詞を小さくする").into()
                    } else {
                        store.t("Increase lyric size", "歌詞を大きくする").into()
                    };
                    div()
                        .id(("stage-font", ix))
                        .w(px(22.0))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(11.0))
                        .font_medium()
                        .text_color(rgb(p.secondary_text))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(p.hover).alpha(0.75)).text_color(rgb(p.foreground)))
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.store.lyrics_font_scale =
                                (app.store.lyrics_font_scale + delta).clamp(0.75, 1.75);
                            cx.notify();
                        }))
                        .child(label)
                }),
        );

    let display_mode = store.active_lyrics_display_mode();
    let mode_switch = div()
        .id("stage-lyrics-style")
        .flex()
        .flex_none()
        .items_center()
        .h(px(24.0))
        .rounded_full()
        .when(!full_bleed, |el| {
            el.bg(rgb(p.well).alpha(0.7))
                .border_1()
                .border_color(rgb(p.border))
        })
        .overflow_hidden()
        .children(
            [
                (
                    LyricsDisplayMode::Calm,
                    store.t("Calm", "しっぽり"),
                    store.t("Calm scrolling lyrics", "しっぽり歌詞リスト表示"),
                ),
                (
                    LyricsDisplayMode::Kinetic,
                    store.t("Kinetic", "モーション"),
                    store.t(
                        "Motion-graphics hero lyrics",
                        "モーショングラフィックス表示",
                    ),
                ),
            ]
            .into_iter()
            .enumerate()
            .map(|(ix, (item_mode, label, tip))| {
                let selected = display_mode == item_mode;
                let tip: SharedString = tip.into();
                div()
                    .id(("stage-lyrics-mode", ix))
                    .h_full()
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.0))
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .bg(rgb(p.accent).alpha(if selected { 0.22 } else { 0.0 }))
                    .text_color(rgb(if selected { p.accent } else { p.secondary_text }))
                    .cursor_pointer()
                    .hover(|s| {
                        if selected {
                            s
                        } else {
                            s.bg(rgb(p.hover).alpha(0.75)).text_color(rgb(p.foreground))
                        }
                    })
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.store.set_active_lyrics_display_mode(item_mode);
                        cx.notify();
                    }))
                    .child(label)
            }),
        );

    let was_fullscreen = store.fullscreen;
    let focus_label = if was_fullscreen {
        store.t("Exit Fullscreen", "全画面を終了")
    } else if store.focus_mode {
        store.t("Exit Focus", "集中モードを終了")
    } else {
        store.t("Focus Mode", "集中モード")
    };
    let queue_label = if queue_visible(store, window) {
        store.t("Hide queue (Q)", "キューを閉じる (Q)")
    } else {
        store.t("Show queue (Q)", "キューを開く (Q)")
    };
    let focus_button = Button::new("stage-focus")
        .ghost()
        .small()
        .compact()
        .size(px(24.0))
        .rounded_full()
        .when(store.focus_mode && !full_bleed, Button::primary)
        .icon(
            icon(if store.focus_mode || was_fullscreen {
                IconName::Minimize2
            } else {
                IconName::Maximize2
            })
            .size(px(13.0)),
        )
        .accessibility_label(focus_label)
        .tooltip(focus_label)
        .on_click(cx.listener(move |app, _, window, cx| {
            if was_fullscreen {
                app.dispatch(
                    ControlAction::Window(WindowAction::ToggleFullscreen),
                    window,
                    cx,
                );
            } else {
                app.store.focus_mode = !app.store.focus_mode;
                cx.notify();
            }
        }));
    let queue_button = Button::new("stage-queue-toggle")
        .ghost()
        .small()
        .compact()
        .size(px(24.0))
        .rounded_full()
        .when(queue_visible(store, window), Button::primary)
        .icon(icon(IconName::ListMusic).size(px(13.0)))
        .accessibility_label(queue_label)
        .tooltip(queue_label)
        .on_click(cx.listener(|app, _, window, cx| {
            app.dispatch(
                ControlAction::Toggle(crate::app::Overlay::Queue),
                window,
                cx,
            );
        }));
    let toolbar: AnyElement = if full_bleed {
        let ghost_bg = if p.dark {
            rgb(0x0b0d13).alpha(0.38)
        } else {
            rgb(p.panel).alpha(0.46)
        };
        let ghost_hover_bg = if p.dark {
            rgb(0x0b0d13).alpha(0.76)
        } else {
            rgb(p.panel).alpha(0.84)
        };
        let ghost_border = if p.dark {
            rgb(0xffffff).alpha(0.08)
        } else {
            rgb(p.border).alpha(0.40)
        };
        let ghost_hover_border = if p.dark {
            rgb(0xffffff).alpha(0.18)
        } else {
            rgb(p.border).alpha(0.75)
        };
        let sep = || {
            div()
                .w(px(1.0))
                .h(px(12.0))
                .bg(rgb(p.foreground).alpha(if p.dark { 0.14 } else { 0.16 }))
        };
        div()
            .id("stage-lyrics-toolbar")
            .absolute()
            .top(px(12.0))
            .right(px(18.0))
            .flex()
            .items_center()
            .gap(px(4.0))
            .px(px(6.0))
            .py(px(3.0))
            .rounded_full()
            .bg(ghost_bg)
            .border_1()
            .border_color(ghost_border)
            .opacity(0.42)
            .hover(move |s| {
                s.opacity(1.0)
                    .bg(ghost_hover_bg)
                    .border_color(ghost_hover_border)
            })
            .child(mode_switch)
            .child(sep())
            .child(font_control)
            .child(sep())
            .child(sync_capsule.child(sync_here_btn))
            .child(sep())
            .child(queue_button)
            .child(focus_button)
            .into_any_element()
    } else {
        let adjust_expanded = plan.adjust() && adjust_open.get();
        let adjust_toggle = plan.adjust().then(|| {
            let badge = plan.offset_badge(offset_ms);
            let tip: SharedString = if !plan.timing {
                store.t("Lyric size", "文字サイズ")
            } else if plan.font_in_adjust() {
                store.t("Adjust sync and lyric size", "同期と文字サイズを調整")
            } else {
                store.t("Adjust lyric sync", "歌詞の同期を調整")
            }
            .into();
            let toggle = adjust_open.clone();
            div()
                .id("stage-lyrics-adjust")
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .h(px(24.0))
                .min_w(px(24.0))
                .when(badge.is_some(), |el| el.px(px(7.0)))
                .rounded_full()
                .text_color(rgb(if adjust_expanded || badge.is_some() {
                    p.accent
                } else {
                    p.secondary_text
                }))
                .when(adjust_expanded, |el| el.bg(rgb(p.accent).alpha(0.22)))
                .cursor_pointer()
                .hover(|s| {
                    if adjust_expanded {
                        s.bg(rgb(p.accent).alpha(0.30))
                    } else {
                        s.bg(rgb(p.hover).alpha(0.75))
                    }
                })
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .on_click(cx.listener(move |_, _, _, cx| {
                    toggle.set(!toggle.get());
                    cx.notify();
                }))
                .map(|el| match badge {
                    Some(label) => el.child(
                        div()
                            .text_size(px(11.0))
                            .font_semibold()
                            .font_features(tabular_nums())
                            .child(label),
                    ),
                    None => el.child(icon(IconName::SlidersHorizontal).size(px(13.0))),
                })
        });
        let (font_in_bar, font_in_adjust) = if plan.font_in_bar() {
            (Some(font_control), None)
        } else if plan.font_in_adjust() {
            (None, Some(font_control))
        } else {
            (None, None)
        };
        let adjust_row = adjust_expanded.then(|| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .children(font_in_adjust)
                .when(plan.timing, |row| {
                    row.child(sync_capsule).child(sync_here_btn)
                })
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(6.0))
            .mb(px(8.0))
            .child(
                div()
                    .id("stage-lyrics-toolbar")
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(30.0))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(6.0))
                            .overflow_hidden()
                            .when(lyrics_col_w >= LYRICS_TOOLBAR_TITLE_W, |left| {
                                left.child(
                                    div()
                                        .flex_none()
                                        .text_size(px(13.0))
                                        .font_semibold()
                                        .child(store.tr(Text::Lyrics)),
                                )
                            })
                            .children(source_pill),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(4.0))
                            .when(plan.timing, |right| right.child(mode_switch))
                            .children(font_in_bar)
                            .children(adjust_toggle)
                            .child(focus_button)
                            .child(queue_button),
                    ),
            )
            .children(adjust_row)
            .into_any_element()
    };

    let scale = store.lyrics_font_scale;
    if is_kinetic && let Some(timed_bundle) = timed {
        let body = render_kinetic_lyrics_body(
            app,
            window,
            cx,
            timed_bundle,
            KineticLyricsParams {
                active,
                clock_ms,
                offset_ms,
                scale,
                lyrics_col_w,
                lyrics_col_h,
                full_bleed,
                primary,
                secondary,
                luminous,
            },
        );
        if full_bleed {
            return div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .w_full()
                .h_full()
                .child(body)
                .child(toolbar)
                .into_any_element();
        }
        return lyrics_panel(&p, layout, true, None, toolbar, body, None);
    }

    let list_h =
        f32::from(scroll_handle.bounds().size.height).max(if stacked { 290.0 } else { 420.0 });
    let top_spacer_h = (list_h * 0.36 - 20.0).max(0.0);
    let bottom_spacer_h = (list_h * 0.64 - 20.0).max(0.0);

    let on_scroll_manual_at = manual_at.clone();
    let mut lines = div()
        .id("stage-lyric-lines")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .gap(px(2.0))
        .overflow_y_scroll()
        .track_scroll(&scroll_handle)
        .on_scroll(move |_, _, _| on_scroll_manual_at.set(Some(Instant::now())));

    if let LyricsContent::Timed(bundle) = content {
        let is_playing = store.playback.status == PlaybackStatus::Playing;
        let wf_sample = effective_waveform_frame(store, reduce_motion);
        let calm_choreo = StageChoreography::from_frame(&wf_sample, is_playing, reduce_motion);
        let calm_glow_mix_scale = 1.0 + 0.42 * calm_choreo.calm_vocal;
        let calm_glow_luma_boost = 0.16 * calm_choreo.calm_vocal;

        let next_count_in_idx = if active.is_none() {
            let idx = bundle
                .lines
                .partition_point(|line| line.time_ms <= clock_ms);
            (idx < bundle.lines.len()).then_some(idx)
        } else {
            None
        };
        let flash_info = row_flash.get().and_then(|(idx, at)| {
            let elapsed = at.elapsed().as_secs_f32();
            (!reduce_motion && elapsed < 0.5).then(|| {
                window.request_animation_frame();
                (idx, elapsed)
            })
        });

        lines = lines
            .child(div().flex_none().h(px(top_spacer_h)))
            .children(bundle.lines.iter().enumerate().map(|(index, line)| {
                let current = Some(index) == active;
                let current_non_empty = current && !line.text.trim().is_empty();
                let time = line.time_ms;
                let next_line_time = bundle.lines.get(index + 1).map(|l| l.time_ms);

                let mut text_alpha: f32 = if let Some(active_idx) = active {
                    if index == active_idx {
                        1.0
                    } else {
                        let dist = index.abs_diff(active_idx);
                        let base = match dist {
                            1 => 0.64,
                            2 => 0.48,
                            3 => 0.36,
                            4 => 0.28,
                            _ => 0.22,
                        };
                        if index < active_idx {
                            base * 0.85
                        } else {
                            base
                        }
                    }
                } else {
                    0.48
                };
                if manual_paused {
                    text_alpha = text_alpha.max(0.64);
                }

                let bar_fill_progress: Option<f32> = if current {
                    Some(line_sweep_progress(line, next_line_time, clock_ms))
                } else if next_count_in_idx == Some(index) {
                    let gap = line.time_ms.saturating_sub(clock_ms);
                    if gap <= 3_000 {
                        Some(((3_000 - gap) as f32 / 3_000.0).clamp(0.0, 1.0))
                    } else {
                        None
                    }
                } else {
                    None
                };

                let base_row_alpha: f32 = if current {
                    if p.dark { 0.09 } else { 0.07 }
                } else {
                    0.0
                };
                let row_bg_alpha = if let Some((flash_idx, elapsed)) = flash_info {
                    if flash_idx == index {
                        let t = (elapsed / 0.5).clamp(0.0, 1.0);
                        0.28 + (base_row_alpha.max(0.09) - 0.28) * t
                    } else {
                        base_row_alpha
                    }
                } else {
                    base_row_alpha
                };

                let calm_border_alpha = if current_non_empty {
                    let base = if p.dark { 0.16 } else { 0.14 };
                    (base + 0.34 * calm_choreo.calm_energy + 0.14 * calm_choreo.calm_vocal)
                        .clamp(0.0, 0.34)
                } else {
                    0.0
                };
                let calm_shadow_alpha = if current_non_empty {
                    (0.22 + 0.24 * calm_choreo.calm_energy + 0.12 * calm_choreo.calm_vocal)
                        .clamp(0.22, 0.34)
                } else {
                    0.22
                };
                let calm_shadow_blur = if current_non_empty {
                    22.0 + 12.0 * calm_choreo.calm_energy
                } else {
                    22.0
                };

                let line_end = line.end_ms.or(next_line_time);
                let main_text: AnyElement = if current && !line.words.is_empty() {
                    let (full_text, highlights) = build_word_highlight_runs_with_vocal(
                        &line.words,
                        line_end,
                        clock_ms,
                        p.foreground,
                        luminous,
                        p.dark,
                        if current_non_empty {
                            calm_glow_mix_scale
                        } else {
                            1.0
                        },
                        if current_non_empty {
                            calm_glow_luma_boost
                        } else {
                            0.0
                        },
                    );
                    if full_text.is_empty() {
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .text_color(rgb(p.foreground).alpha(text_alpha))
                            .child(line.text.clone())
                            .into_any_element()
                    } else {
                        div()
                            .w_full()
                            .min_w_0()
                            .child(StyledText::new(full_text).with_highlights(highlights))
                            .into_any_element()
                    }
                } else if current_non_empty && !reduce_motion {
                    let sweep = line_sweep_progress(line, next_line_time, clock_ms);
                    let highlights = build_line_sweep_highlight_runs_with_vocal(
                        &line.text,
                        sweep,
                        p.foreground,
                        luminous,
                        p.dark,
                        calm_glow_mix_scale,
                        calm_glow_luma_boost,
                    );
                    div()
                        .w_full()
                        .min_w_0()
                        .child(StyledText::new(line.text.clone()).with_highlights(highlights))
                        .into_any_element()
                } else {
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .text_color(rgb(p.foreground).alpha(text_alpha))
                        .child(line.text.clone())
                        .into_any_element()
                };

                let sync_line_tip: SharedString = store
                    .t("This line starts now", "この行を今に合わせる")
                    .into();
                let row_flash_cell = row_flash.clone();
                let off_flash_cell = offset_flash_at.clone();

                div()
                    .id(("stage-lyric", index))
                    .group("lyric-row")
                    .flex_none()
                    .w_full()
                    .py(px(6.0))
                    .px(px(10.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(if calm_border_alpha > 0.0 {
                        luminous.opacity(calm_border_alpha)
                    } else {
                        Hsla::from(rgb(p.accent)).opacity(0.0)
                    })
                    .cursor_pointer()
                    .when(row_bg_alpha > 0.0, |row| {
                        row.bg(rgb(p.accent).alpha(row_bg_alpha))
                    })
                    .when(current && p.dark, |row| {
                        row.shadow(vec![BoxShadow {
                            color: rgb(p.accent).alpha(calm_shadow_alpha).into(),
                            offset: point(px(0.0), px(0.0)),
                            blur_radius: px(calm_shadow_blur),
                            spread_radius: px(-6.0),
                            inset: false,
                        }])
                    })
                    .hover(|s| s.bg(rgb(p.hover).alpha(0.5)))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        let seek_ms = lyric_seek_ms(time, offset_ms);
                        seek_stage_to(app, seek_ms, cx);
                    }))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_start()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(3.0))
                                    .h(px(26.0 * scale))
                                    .rounded(px(2.0))
                                    .overflow_hidden()
                                    .when_some(bar_fill_progress, |bar, prog| {
                                        let (bar_h_frac, bar_luma_boost) = if current_non_empty {
                                            calm_energy_bar_metrics(prog, calm_choreo.calm_vocal)
                                        } else {
                                            (prog, 0.0)
                                        };
                                        let bar_color = modulate_vocal_glow(
                                            Hsla::from(rgb(p.accent)),
                                            bar_luma_boost,
                                            p.dark,
                                        );
                                        let bar_alpha =
                                            if current_non_empty && calm_choreo.calm_vocal > 1e-4 {
                                                (0.84 + 0.16 * (calm_choreo.calm_vocal / 0.35))
                                                    .clamp(0.84, 1.0)
                                            } else {
                                                1.0
                                            };
                                        bar.bg(rgb(p.accent).alpha(0.22)).child(
                                            div()
                                                .w_full()
                                                .h(gpui::relative(bar_h_frac))
                                                .rounded(px(2.0))
                                                .bg(bar_color.opacity(bar_alpha)),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .text_size(px(18.0 * scale))
                                            .line_height(px(26.0 * scale))
                                            .font_semibold()
                                            .child(main_text),
                                    )
                                    .when_some(
                                        line.translation.as_ref().filter(|t| !t.trim().is_empty()),
                                        |col, text| {
                                            col.child(
                                                div()
                                                    .whitespace_normal()
                                                    .text_size(px(13.0 * scale))
                                                    .line_height(px(18.0 * scale))
                                                    .text_color(
                                                        rgb(p.muted_text)
                                                            .alpha(text_alpha.max(0.55)),
                                                    )
                                                    .child(text.clone()),
                                            )
                                        },
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .h(px(26.0 * scale))
                                    .opacity(0.0)
                                    .group_hover("lyric-row", |s| s.opacity(1.0))
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .font_features(tabular_nums())
                                            .text_color(rgb(p.muted_text))
                                            .child(timestamp(time)),
                                    )
                                    .child(
                                        div()
                                            .id(("stage-lyric-sync", index))
                                            .size(px(22.0))
                                            .rounded_full()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(rgb(p.accent).alpha(0.20)))
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(sync_line_tip.clone())
                                                    .build(window, cx)
                                            })
                                            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                cx.stop_propagation();
                                                let base_ms = app
                                                    .store
                                                    .playback_position_ms()
                                                    .saturating_add(60);
                                                let new_offset =
                                                    sync_offset_delta_ms(time, base_ms);
                                                app.save_lyrics_offset(new_offset, cx);
                                                let now = Instant::now();
                                                off_flash_cell.set(Some(now));
                                                row_flash_cell.set(Some((index, now)));
                                            }))
                                            .child(
                                                svg()
                                                    .data(CROSSHAIR)
                                                    .size(px(12.0))
                                                    .text_color(rgb(p.accent)),
                                            ),
                                    ),
                            ),
                    )
            }))
            .child(div().flex_none().h(px(bottom_spacer_h)));
    } else if let LyricsContent::Plain(bundle) = content
        && let Some(plain) = plain_lyrics(bundle)
    {
        lines = lines.child(
            div()
                .flex_none()
                .px(px(10.0))
                .py(px(6.0))
                .whitespace_normal()
                .text_size(px(17.0 * scale))
                .line_height(px(27.0 * scale))
                .text_color(rgb(p.foreground).alpha(0.88))
                .child(plain),
        );
    } else if content == LyricsContent::Loading {
        let phase = store.anim_phase;
        let caption = store.t("Loading lyrics", "歌詞を読み込み中");
        lines = lines.child(
            div()
                .flex_1()
                .min_h(px(140.0))
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(16.0))
                .px_4()
                .children([0.62_f32, 0.78, 0.54, 0.70, 0.46].into_iter().map(|pct| {
                    div().w(gpui::relative(pct)).child(loading::shimmer_rect(
                        phase, 0.0, p.panel, p.accent, None, 12.0, 6.0,
                    ))
                }))
                .child(
                    div()
                        .pt_1()
                        .text_size(px(12.0))
                        .text_color(rgb(p.muted_text))
                        .child(caption),
                ),
        );
    } else {
        let message = if !has_track {
            store.t(
                "Play a track to see lyrics.",
                "曲を再生すると歌詞が表示されます。",
            )
        } else {
            store.t(
                "Lyrics are unavailable for this track.",
                "この曲の歌詞は見つかりませんでした。",
            )
        };
        let retry = (content == LyricsContent::Missing).then(|| {
            div()
                .id("stage-lyrics-retry")
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(28.0))
                .px(px(12.0))
                .rounded_full()
                .bg(rgb(p.accent).alpha(0.16))
                .text_size(px(12.0))
                .font_semibold()
                .text_color(rgb(p.accent))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(p.accent).alpha(0.26)))
                .on_click(cx.listener(|app, _, _, cx| {
                    let track_id = app
                        .store
                        .playback
                        .current_track
                        .as_ref()
                        .map(|track| track.id.as_str());
                    if clear_missing_lyrics(&mut app.store.lyrics, track_id) {
                        cx.notify();
                    }
                }))
                .child(icon(IconName::RefreshCw).size(px(13.0)))
                .child(store.t("Search again", "もう一度探す"))
        });
        lines = lines.child(
            div()
                .flex_1()
                .min_h(px(100.0))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.0))
                .px_4()
                .text_center()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(message)
                .children(retry),
        );
    }

    let resume_sync = manual_paused.then(|| {
        let manual_cell = manual_at.clone();
        div()
            .id("stage-resume-sync")
            .absolute()
            .right(px(8.0))
            .bottom(px(8.0))
            .h(px(24.0))
            .px(px(10.0))
            .rounded_full()
            .bg(rgb(p.elevated).alpha(0.94))
            .border_1()
            .border_color(rgb(p.accent).alpha(0.5))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(11.0))
            .font_semibold()
            .text_color(rgb(p.accent))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(p.accent).alpha(0.18)))
            .on_click(cx.listener(move |_, _, _, cx| {
                manual_cell.set(None);
                cx.notify();
            }))
            .child(store.t("Resume sync", "同期を再開"))
    });

    lyrics_panel(
        &p,
        layout,
        false,
        glass_mode(app),
        toolbar,
        lines.into_any_element(),
        resume_sync.map(IntoElement::into_any_element),
    )
}

fn follow_lyrics(scroll: &mut LyricScroll, active: Option<usize>, window: &Window, cx: &gpui::App) {
    let now = Instant::now();
    let dt = now.duration_since(scroll.last_step).as_secs_f32();
    scroll.last_step = now;
    scroll.spring.reduce_motion = cx.reduce_motion();

    if scroll
        .manual_at
        .get()
        .is_some_and(|at| at.elapsed().as_secs_f32() < 4.0)
    {
        return;
    }
    let Some(index) = active else { return };
    let item_ix = index + 1;
    let viewport = scroll.handle.bounds();
    let Some(line) = scroll.handle.bounds_for_item(item_ix) else {
        scroll.handle.scroll_to_item(item_ix);
        window.request_animation_frame();
        return;
    };
    let current = scroll.handle.offset();
    let target_f = lyric_follow_target_y(
        f32::from(viewport.top()),
        f32::from(viewport.size.height),
        f32::from(line.center().y),
        f32::from(scroll.handle.max_offset().y),
    );
    let current_f = f32::from(current.y);

    if (current_f - scroll.spring.value).abs() > 2.0 {
        scroll.spring.value = current_f;
    }
    scroll.spring.set_target(target_f);

    if (target_f - current_f).abs() > 0.25 || !scroll.spring.is_settled() {
        let still_moving = scroll.spring.step(dt);
        scroll
            .handle
            .set_offset(point(current.x, px(scroll.spring.value)));
        if still_moving {
            window.request_animation_frame();
        }
    }
}

fn active_line(bundle: &LyricsBundle, position_ms: u64) -> Option<usize> {
    bundle
        .lines
        .partition_point(|line| line.time_ms <= position_ms)
        .checked_sub(1)
        .filter(|&index| {
            bundle.lines[index]
                .end_ms
                .is_none_or(|end| position_ms < end)
        })
}

fn plain_lyrics(bundle: &LyricsBundle) -> Option<String> {
    bundle
        .plain
        .as_ref()
        .filter(|text| !text.trim().is_empty())
        .cloned()
        .or_else(|| {
            let text = bundle
                .lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            (!text.trim().is_empty()).then_some(text)
        })
}

pub(crate) fn queue_heading(app: &UltraFastApp, cx: &Context<UltraFastApp>) -> AnyElement {
    let queue = &app.store.playback.queue;
    let count = queue.items.len();
    let current = queue.current_index.filter(|&index| index < count);
    let locate = app.store.t("Show current track", "現在の曲を表示");
    div()
        .flex()
        .when(app.store.queue_open, |el| el.flex_1().mr_2())
        .when(!app.store.queue_open, |el| el.w_full().flex_none())
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_sm()
                .font_semibold()
                .child(app.store.t("Queue", "再生キュー")),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .when(count > 0, |el| {
                    el.child(queue_filter::search_button(app, cx))
                })
                .when_some(current, |el, index| {
                    el.child(
                        Button::new("queue-locate")
                            .ghost()
                            .xsmall()
                            .compact()
                            .accessibility_label(locate)
                            .tooltip(locate)
                            .child(
                                svg()
                                    .data(CROSSHAIR)
                                    .size(px(12.0))
                                    .text_color(rgb(active_palette(app).secondary_text)),
                            )
                            .child(format!("{} / {count}", index + 1))
                            .on_click(cx.listener(move |app, _, window, cx| {
                                queue_filter::locate(app, index, window, cx);
                            })),
                    )
                })
                .when(current.is_none(), |el| {
                    el.child(
                        div()
                            .text_xs()
                            .text_color(rgb(active_palette(app).muted_text))
                            .child(count.to_string()),
                    )
                }),
        )
        .into_any_element()
}

pub fn render_queue_drawer(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> AnyElement {
    let p = active_palette(app);
    let item_count = app.store.playback.queue.items.len();
    let current = app
        .store
        .playback
        .queue
        .current_index
        .filter(|&i| i < item_count);
    let queue_filter::Frame {
        bar,
        hits,
        selected,
    } = if item_count == 0 {
        queue_filter::reset(window, cx);
        queue_filter::Frame::default()
    } else {
        queue_filter::frame(app, window, cx)
    };
    if hits.is_none() && app.queue_scroll_target != current {
        let position = current.and_then(|index| queue_filter::position_of(hits.as_deref(), index));
        if let Some(position) = position {
            if app.queue_scroll_target.is_none() {
                app.queue_scroll
                    .scroll_to_item_strict(position, gpui::ScrollStrategy::Center);
            } else {
                app.queue_scroll
                    .scroll_to_item(position, gpui::ScrollStrategy::Center);
            }
        }
        app.queue_scroll_target = current;
    }
    if item_count == 0 {
        return div()
            .id("stage-queue-list")
            .p_3()
            .text_sm()
            .text_color(rgb(p.muted_text))
            .child(
                app.store
                    .t("The queue is empty.", "キューに曲がありません。"),
            )
            .into_any_element();
    }
    let scroll_handle = app.queue_scroll.clone();
    let shown = hits.as_ref().map_or(item_count, |hits| hits.len());
    let index_width = (6.0 * (item_count.ilog10() + 1) as f32).max(17.0);
    let list = div()
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(
            uniform_list(
                "stage-queue-virtual",
                shown,
                cx.processor(move |app, range: std::ops::Range<usize>, window, cx| {
                    let p = active_palette(app);
                    let scale_factor = window.scale_factor();
                    let queue = &app.store.playback.queue;
                    let next_index =
                        crate::components::dock::next_queued_index(&app.store.playback);
                    let filtered = hits.is_some();
                    queue_filter::rows_in(hits.as_deref(), range)
                        .into_iter()
                        .filter_map(|index| {
                            let track = queue.items.get(index)?;
                            let current = queue.current_index == Some(index);
                            let next = !current && next_index == Some(index);
                            let art = crate::http_client::sized_cover_url(
                                &track.thumbnail_url,
                                30.0,
                                scale_factor,
                            );
                            let play_label = format!(
                                "{} {} · {}",
                                app.store.tr(Text::Play),
                                index + 1,
                                track.title
                            );
                            let subtitle = if next {
                                format!("{} · {}", app.store.t("Next", "次の曲"), track.artist)
                            } else {
                                track.artist.clone()
                            };
                            let sleeve = match art {
                                Some(url) => img(url)
                                    .size_full()
                                    .object_fit(ObjectFit::Cover)
                                    .into_any_element(),
                                None => crate::components::cover_flow::missing_cover(&track.id),
                            };
                            let move_up = app.store.t("Move up", "上へ移動");
                            let move_down = app.store.t("Move down", "下へ移動");
                            let remove = app.store.t("Remove from queue", "キューから削除");
                            let can_move_down = index + 1 < queue.items.len();
                            Some(
                                div().h(px(50.0)).pr(px(7.0)).pb_1().child(
                                    div()
                                        .flex()
                                        .size_full()
                                        .min_w_0()
                                        .items_center()
                                        .gap_1()
                                        .p_1()
                                        .rounded(px(8.0))
                                        .when(filtered, |row| {
                                            row.border_1().border_color(rgb(p.accent).alpha(
                                                if selected == Some(index) { 0.86 } else { 0.0 },
                                            ))
                                        })
                                        .when(current, |row| row.bg(rgb(p.accent).alpha(0.13)))
                                        .when(!current, |row| {
                                            row.hover(|s| s.bg(rgb(p.hover).alpha(0.56)))
                                        })
                                        .child(
                                            Button::new(("stage-queue-play", index))
                                                .ghost()
                                                .h_auto()
                                                .flex_1()
                                                .min_w_0()
                                                .px_1()
                                                .py_1()
                                                .accessibility_label(play_label)
                                                .child(
                                                    div()
                                                        .flex()
                                                        .w_full()
                                                        .min_w_0()
                                                        .items_center()
                                                        .gap(px(6.0))
                                                        .text_left()
                                                        .child(
                                                            div()
                                                                .flex_none()
                                                                .w(px(index_width))
                                                                .text_right()
                                                                .text_size(px(10.0))
                                                                .text_color(rgb(if current {
                                                                    p.accent
                                                                } else {
                                                                    p.muted_text
                                                                }))
                                                                .child((index + 1).to_string()),
                                                        )
                                                        .child(
                                                            div()
                                                                .size(px(30.0))
                                                                .flex_none()
                                                                .overflow_hidden()
                                                                .rounded(px(4.0))
                                                                .bg(rgb(p.well))
                                                                .child(sleeve),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .flex()
                                                                .flex_col()
                                                                .child(
                                                                    div()
                                                                        .truncate()
                                                                        .text_sm()
                                                                        .text_color(rgb(
                                                                            if current {
                                                                                p.accent
                                                                            } else {
                                                                                p.foreground
                                                                            },
                                                                        ))
                                                                        .child(track.title.clone()),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .truncate()
                                                                        .text_xs()
                                                                        .text_color(rgb(if next {
                                                                            p.accent
                                                                        } else {
                                                                            p.muted_text
                                                                        }))
                                                                        .child(subtitle),
                                                                ),
                                                        ),
                                                )
                                                .on_click(cx.listener(
                                                    move |app, _, window, cx| {
                                                        app.playback(
                                                            PlaybackCommand::JumpQueue(index),
                                                            cx,
                                                        );
                                                        if filtered {
                                                            queue_filter::finish(
                                                                app,
                                                                Some(index),
                                                                window,
                                                                cx,
                                                            );
                                                        }
                                                    },
                                                )),
                                        )
                                        .children(
                                            [
                                                (
                                                    index.checked_sub(1),
                                                    IconName::ChevronUp,
                                                    move_up,
                                                ),
                                                (
                                                    can_move_down.then_some(index + 1),
                                                    IconName::ChevronDown,
                                                    move_down,
                                                ),
                                            ]
                                            .into_iter()
                                            .filter(|_| !filtered)
                                            .enumerate()
                                            .map(
                                                |(direction, (target, glyph, label))| {
                                                    Button::new((
                                                        if direction == 0 {
                                                            "stage-queue-up"
                                                        } else {
                                                            "stage-queue-down"
                                                        },
                                                        index,
                                                    ))
                                                    .ghost()
                                                    .xsmall()
                                                    .compact()
                                                    .icon(glyph)
                                                    .disabled(target.is_none())
                                                    .tooltip(label)
                                                    .accessibility_label(label)
                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                        if let Some(target) = target {
                                                            app.run_backend(
                                                                move |backend| async move {
                                                                    backend
                                                                        .reorder_queue(
                                                                            index, target,
                                                                        )
                                                                        .await
                                                                },
                                                                |_, _, _| {},
                                                                cx,
                                                            );
                                                        }
                                                    }))
                                                },
                                            ),
                                        )
                                        .child(
                                            Button::new(("stage-queue-remove", index))
                                                .ghost()
                                                .xsmall()
                                                .compact()
                                                .accessibility_label(remove)
                                                .tooltip(remove)
                                                .child(
                                                    svg()
                                                        .data(TRASH2)
                                                        .size(px(13.0))
                                                        .text_color(rgb(p.muted_text)),
                                                )
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    app.run_backend(
                                                        move |backend| async move {
                                                            backend.remove_queue_item(index).await
                                                        },
                                                        |_, _, _| {},
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                            )
                        })
                        .collect()
                }),
            )
            .size_full()
            .track_scroll(&scroll_handle),
        )
        .child(Scrollbar::vertical(&scroll_handle).viewport_from_layout());
    div()
        .id("stage-queue-list")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .children(bar)
        .child(if shown == 0 {
            queue_filter::no_match(app)
        } else {
            list.into_any_element()
        })
        .into_any_element()
}

fn timestamp(ms: u64) -> String {
    let seconds = ms / 1_000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn art_color(css: &str, fallback: u32) -> Hsla {
    let parsed = (|| {
        if let Some(hex) = css.strip_prefix('#').filter(|hex| hex.len() == 6) {
            return u32::from_str_radix(hex, 16).ok();
        }
        let mut parts = css
            .strip_prefix("oklch(")?
            .strip_suffix(')')?
            .split_whitespace();
        let light: f32 = parts.next()?.parse().ok()?;
        let chroma: f32 = parts.next()?.parse().ok()?;
        let hue: f32 = parts.next()?.parse().ok()?;
        if ![light, chroma, hue].into_iter().all(f32::is_finite) {
            return None;
        }
        let (sin, cos) = hue.to_radians().sin_cos();
        let (a, b) = (chroma * cos, chroma * sin);
        let l = (light + 0.39633778 * a + 0.21580376 * b).powi(3);
        let m = (light - 0.105561346 * a - 0.06385417 * b).powi(3);
        let s = (light - 0.08948418 * a - 1.2914855 * b).powi(3);
        let srgb = [
            4.0767417 * l - 3.3077116 * m + 0.23096994 * s,
            -1.268438 * l + 2.6097574 * m - 0.3413194 * s,
            -0.0041960863 * l - 0.7034186 * m + 1.7076147 * s,
        ];
        Some(srgb.into_iter().fold(0, |packed, linear| {
            let linear = linear.clamp(0.0, 1.0);
            let encoded = if linear < 0.0031308 {
                12.92 * linear
            } else {
                1.055 * linear.powf(1.0 / 2.4) - 0.055
            };
            (packed << 8) | (encoded * 255.0).round() as u32
        }))
    })();
    rgb(parsed.unwrap_or(fallback)).into()
}

fn paint_ambient(
    bounds: Bounds<Pixels>,
    primary: Hsla,
    secondary: Hsla,
    luminous: Hsla,
    strength: f32,
    window: &mut Window,
) {
    window.paint_quad(fill(
        bounds,
        gradient(
            125.0,
            primary.opacity(0.58 * strength),
            secondary.opacity(0.68 * strength),
        ),
    ));
    let diameter = bounds.size.width.max(bounds.size.height) * 0.82;
    for (x, y, color) in [(0.18, 0.16, luminous), (0.84, 0.75, secondary)] {
        let center = point(
            bounds.left() + bounds.size.width * x,
            bounds.top() + bounds.size.height * y,
        );
        for layer in 0..12 {
            let radius = diameter * (0.5 - layer as f32 * 0.034);
            window.paint_quad(
                fill(
                    Bounds::new(
                        center - point(radius, radius),
                        size(radius * 2.0, radius * 2.0),
                    ),
                    color.opacity(0.023 * strength),
                )
                .corner_radii(radius),
            );
        }
    }
}

struct Visualizer {
    owner: WeakEntity<UltraFastApp>,
    frame: Spectrum,
    last: Instant,
}

impl Render for Visualizer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Ok((mode, playing, time, accent, secondary, target)) =
            self.owner.read_with(cx, |app, _| {
                let store = &app.store;
                let p = active_palette(app);
                let playing = store.playback.status == PlaybackStatus::Playing;
                (
                    store.visualizer_mode,
                    playing,
                    store.playback_position_ms() as f32 * 0.001,
                    art_color(&store.playback.palette.accent_luminous, p.accent),
                    rgb(p.secondary_accent).into(),
                    Spectrum::new(store.spectrum_smooth, store.spectrum_peaks, playing),
                )
            })
        else {
            return div().into_any_element();
        };
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32();
        self.last = now;
        let reduce_motion = cx.reduce_motion();
        let animate = playing && !reduce_motion && mode != VisualizerMode::Off;
        if animate {
            self.frame.approach(target, 1.0 - (-dt * 32.0).exp());
        } else if mode == VisualizerMode::Off {
            self.frame = Spectrum::zero();
        } else {
            self.frame = Spectrum::static_calm();
        }
        let spectrum = self.frame;
        let phase = if animate { time } else { 0.0 };
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                spectrum.paint(mode, bounds, phase, accent, secondary, window);
            },
        )
        .size_full()
        .into_any_element()
    }
}

#[derive(Clone, Copy)]
struct Spectrum {
    smooth: [f32; 64],
    peaks: [f32; 64],
}

fn level(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

impl Spectrum {
    fn zero() -> Self {
        Self {
            smooth: [0.0; 64],
            peaks: [0.0; 64],
        }
    }

    fn static_calm() -> Self {
        let smooth = std::array::from_fn(|i| {
            let x = i as f32 / 63.0;
            let arch = (x * std::f32::consts::PI).sin();
            (0.06 + 0.10 * arch).clamp(0.0, 0.20)
        });
        Self {
            smooth,
            peaks: smooth,
        }
    }

    fn new(smooth: [f32; 64], peaks: [f32; 64], playing: bool) -> Self {
        let gain = if playing { 1.0 } else { 0.22 };
        let smooth = smooth.map(|sample| level(sample) * gain);
        let peaks = std::array::from_fn(|i| (level(peaks[i]) * gain).max(smooth[i]));
        Self { smooth, peaks }
    }

    fn approach(&mut self, target: Self, blend: f32) {
        let blend = level(blend);
        for i in 0..self.smooth.len() {
            self.smooth[i] += (target.smooth[i] - self.smooth[i]) * blend;
            self.peaks[i] =
                (self.peaks[i] + (target.peaks[i] - self.peaks[i]) * blend).max(self.smooth[i]);
        }
    }

    fn energy(&self, start: usize, end: usize) -> f32 {
        self.smooth[start..end].iter().sum::<f32>() / (end - start) as f32
    }

    fn paint(
        &self,
        mode: VisualizerMode,
        bounds: Bounds<Pixels>,
        time: f32,
        accent: Hsla,
        secondary: Hsla,
        window: &mut Window,
    ) {
        let inset = px(8.0);
        let width = bounds.size.width - inset * 2.0;
        let height = bounds.size.height - inset * 2.0;
        if width <= px(0.0) || height <= px(0.0) {
            return;
        }
        let left = bounds.left() + inset;
        let middle = bounds.center().y;
        let bottom = bounds.bottom() - inset;
        let bass = self.energy(0, 12);
        match mode {
            VisualizerMode::Aurora => {
                let energies = [bass, self.energy(12, 33), self.energy(33, 64)];
                for (layer, (energy, color)) in energies
                    .into_iter()
                    .zip([accent, secondary, accent])
                    .enumerate()
                {
                    let phase = layer as f32;
                    let trace = |sign: f32| -> [Point<Pixels>; 49] {
                        std::array::from_fn(|i| {
                            let x = i as f32 / 48.0;
                            let taper = (x * std::f32::consts::PI).sin().powi(2);
                            let center = (x * TAU * (1.0 + phase * 0.3)
                                - time * (1.6 + phase * 0.3)
                                + phase)
                                .sin();
                            let ripple = (x * TAU * 2.0 + time * 1.3 + phase).cos();
                            let y = (phase - 1.0) * 0.12
                                + (center * (0.07 + energy * 0.19) + ripple * 0.045) * taper;
                            point(
                                left + width * x,
                                middle + height * (y + sign * taper * (0.055 + energy * 0.07)),
                            )
                        })
                    };
                    let top = trace(-1.0);
                    let bottom = trace(1.0);
                    paint_trace(
                        PathBuilder::fill(),
                        top.into_iter().chain(bottom.into_iter().rev()),
                        true,
                        gradient(110.0, color.opacity(0.08), color.opacity(0.50)),
                        window,
                    );
                    paint_trace(
                        PathBuilder::stroke(px(1.3)),
                        top,
                        false,
                        color.opacity(0.68),
                        window,
                    );
                }
            }
            VisualizerMode::NeonBar => {
                let spacing = width / 48.0;
                let bar_width = spacing * 0.68;
                let bar_fill = gradient(180.0, accent.opacity(0.94), secondary.opacity(0.24));
                for i in 0..48 {
                    let bin = i * 63 / 47;
                    let x = left + spacing * i as f32 + (spacing - bar_width) * 0.5;
                    let bar_height = (height * self.smooth[bin] * 0.89).max(px(2.0));
                    let peak = height * self.peaks[bin] * 0.89;
                    window.paint_quad(
                        fill(
                            Bounds::new(point(x, bottom - bar_height), size(bar_width, bar_height)),
                            bar_fill,
                        )
                        .corner_radii(bar_width * 0.5),
                    );
                    if peak > px(3.0) {
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(x, bottom - peak - px(4.0)),
                                    size(bar_width, px(7.0)),
                                ),
                                accent.opacity(0.18),
                            )
                            .corner_radii(px(3.5)),
                        );
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(x, bottom - peak - px(2.0)),
                                    size(bar_width, px(2.0)),
                                ),
                                accent,
                            )
                            .corner_radii(px(1.0)),
                        );
                    }
                }
            }
            VisualizerMode::Radial => {
                let center = bounds.center();
                let radius = width.min(height) * (0.21 + bass * 0.06);
                let rays = width.min(height) * 0.20;
                let mut spokes = PathBuilder::stroke(px(1.7));
                for (i, smooth) in self.smooth.iter().enumerate() {
                    let angle = TAU * i as f32 / 64.0 + time * 0.10;
                    let (sin, cos) = angle.sin_cos();
                    let tip = radius + rays * (0.12 + smooth);
                    spokes.move_to(center + point(radius * cos, radius * sin));
                    spokes.line_to(center + point(tip * cos, tip * sin));
                }
                let ring = std::array::from_fn::<_, 64, _>(|i| {
                    let (sin, cos) = (TAU * i as f32 / 64.0).sin_cos();
                    center + point(radius * cos, radius * sin)
                });
                paint_trace(
                    PathBuilder::stroke(px(1.0)),
                    ring,
                    true,
                    secondary.opacity(0.62),
                    window,
                );
                if let Ok(path) = spokes.build() {
                    window.paint_path(path, gradient(140.0, accent, secondary));
                }
            }
            VisualizerMode::Prism => {
                let points = |sign: f32| -> [Point<Pixels>; 17] {
                    std::array::from_fn(|i| {
                        let x = i as f32 / 16.0;
                        let envelope = (x * std::f32::consts::PI).sin();
                        let sample = self.smooth[i * 63 / 16];
                        let facets = if i % 2 == 0 { 0.13 } else { 0.04 };
                        point(
                            left + width * x,
                            middle + height * sign * envelope * (facets + sample * 0.32),
                        )
                    })
                };
                for (trace, color) in [(points(-1.0), accent), (points(1.0), secondary)] {
                    let baseline = [point(left + width, middle), point(left, middle)];
                    paint_trace(
                        PathBuilder::fill(),
                        trace.into_iter().chain(baseline),
                        true,
                        gradient(95.0, color.opacity(0.32), color.opacity(0.05)),
                        window,
                    );
                    paint_trace(
                        PathBuilder::stroke(px(1.6)),
                        trace,
                        false,
                        color.opacity(0.88),
                        window,
                    );
                }
            }
            VisualizerMode::Off => {
                let points = std::array::from_fn::<_, 33, _>(|i| {
                    let x = i as f32 / 32.0;
                    let y = (x * TAU).sin() * (x * std::f32::consts::PI).sin() * 0.012;
                    point(left + width * x, middle + height * y)
                });
                paint_trace(
                    PathBuilder::stroke(px(1.0)),
                    points,
                    false,
                    accent.opacity(0.44),
                    window,
                );
            }
        }
    }
}

fn gradient(angle: f32, from: Hsla, to: Hsla) -> Background {
    linear_gradient(
        angle,
        linear_color_stop(from, 0.0),
        linear_color_stop(to, 1.0),
    )
}

fn paint_trace(
    mut builder: PathBuilder,
    points: impl IntoIterator<Item = Point<Pixels>>,
    close: bool,
    color: impl Into<Background>,
    window: &mut Window,
) {
    let mut points = points.into_iter();
    let Some(first) = points.next() else { return };
    builder.move_to(first);
    for point in points {
        builder.line_to(point);
    }
    if close {
        builder.close();
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

pub(super) fn active_palette(app: &UltraFastApp) -> RytmThemePalette {
    app.active_palette()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_uses_a_drawer_in_narrow_and_immersive_players() {
        let threshold = crate::components::sidebar::SIDEBAR_WIDTH + 1080.0;
        assert!(!queue_fits_beside_player(threshold - 1.0, false));
        assert!(queue_fits_beside_player(threshold, false));
        assert!(queue_fits_beside_player(1370.0, false));
        assert!(!queue_fits_beside_player(2560.0, true));
    }

    #[test]
    fn spectrum_bounds_smoothed_bins_and_keeps_peaks_at_or_above_them() {
        let mut smooth = [0.4; 64];
        let mut peaks = [0.8; 64];
        smooth[..4].copy_from_slice(&[-1.0, 1.4, f32::NAN, f32::INFINITY]);
        peaks[..4].copy_from_slice(&[-1.0, 0.5, f32::NAN, f32::INFINITY]);
        let spectrum = Spectrum::new(smooth, peaks, true);
        assert_eq!(spectrum.smooth[..4], [0.0, 1.0, 0.0, 0.0]);
        assert_eq!(spectrum.peaks[..4], [0.0, 1.0, 0.0, 0.0]);
        assert!(
            spectrum
                .peaks
                .iter()
                .zip(spectrum.smooth)
                .all(|(&peak, band)| (band..=1.0).contains(&peak))
        );
        let idle = Spectrum::new(smooth, peaks, false);
        assert!(idle.peaks.iter().all(|peak| (0.0..=0.22).contains(peak)));
    }

    #[test]
    fn display_smoothing_is_bounded_at_60_and_120_hz() {
        let target = Spectrum::new([0.7; 64], [0.9; 64], true);
        for hz in [60.0, 120.0] {
            let mut frame = Spectrum::new([0.0; 64], [0.0; 64], true);
            let blend = 1.0 - (-32.0_f32 / hz).exp();
            for _ in 0..hz as usize {
                frame.approach(target, blend);
                assert!(frame.peaks.iter().zip(frame.smooth).all(|(&peak, band)| {
                    (0.0..=0.7).contains(&band) && (band..=0.9).contains(&peak)
                }));
            }
            assert!((frame.smooth[0] - 0.7).abs() < 0.001);
        }
    }

    #[test]
    fn lyric_lookup_respects_the_intro_and_explicit_end_times() {
        let bundle = LyricsBundle {
            track_id: String::new(),
            synced: true,
            source: String::new(),
            lines: [(1000, Some(1300)), (1400, None)]
                .into_iter()
                .map(|(time_ms, end_ms)| rytm_core::LyricLine {
                    time_ms,
                    end_ms,
                    text: String::new(),
                    translation: None,
                    words: Vec::new(),
                    vocal_curve_ms: Vec::new(),
                })
                .collect(),
            plain: None,
        };
        assert_eq!(active_line(&bundle, 999), None);
        assert_eq!(active_line(&bundle, 1000), Some(0));
        assert_eq!(active_line(&bundle, 1300), None);
        assert_eq!(active_line(&bundle, 1400), Some(1));
    }

    #[test]
    fn lyric_clock_applies_visual_lead_and_per_track_offset() {
        let mut offset = crate::state::LyricsOffsetState::default();
        assert_eq!(lyric_clock_from_parts(1_000, &offset), 1_060);
        offset.offset_ms = 250;
        assert_eq!(lyric_clock_from_parts(1_000, &offset), 1_310);
        offset.offset_ms = -2_000;
        assert_eq!(lyric_clock_from_parts(1_000, &offset), 0);
    }

    #[test]
    fn word_progress_interpolates_and_caps_last_word_duration() {
        let word = LyricWord {
            start_ms: 1_000,
            end_ms: Some(1_500),
            text: "hello ".to_owned(),
        };
        assert_eq!(word_progress(&word, Some(2_000), 900), 0.0);
        assert!((word_progress(&word, Some(2_000), 1_250) - 0.5).abs() < 1e-4);
        assert_eq!(word_progress(&word, Some(2_000), 1_600), 1.0);

        let last_word = LyricWord {
            start_ms: 2_000,
            end_ms: None,
            text: "world".to_owned(),
        };
        assert!((word_progress(&last_word, Some(10_000), 2_750) - 0.5).abs() < 1e-4);
        assert_eq!(word_progress(&last_word, Some(10_000), 3_500), 1.0);
    }

    #[test]
    fn tap_sync_offset_math_anchors_nearest_candidate_line() {
        let bundle = LyricsBundle {
            track_id: "t1".to_owned(),
            synced: true,
            source: "lrclib:search".to_owned(),
            lines: [1_000_u64, 5_000, 9_000]
                .into_iter()
                .map(|time_ms| LyricLine {
                    time_ms,
                    end_ms: None,
                    text: "line".to_owned(),
                    translation: None,
                    words: Vec::new(),
                    vocal_curve_ms: Vec::new(),
                })
                .collect(),
            plain: None,
        };
        // Playback at 4600ms (+60ms lead = 4660ms) with 0 offset -> nearest is line 1 (5000ms), new offset = +340ms.
        assert_eq!(tap_sync_offset_math(&bundle, 4_600, 0), Some((1, 340)));
        // Playback at 1200ms (+60ms lead = 1260ms) -> nearest is line 0 (1000ms), new offset = -260ms.
        assert_eq!(tap_sync_offset_math(&bundle, 1_200, 0), Some((0, -260)));
    }

    fn lyric_bundle(
        track_id: &str,
        synced: bool,
        lines: &[&str],
        plain: Option<&str>,
    ) -> LyricsBundle {
        LyricsBundle {
            track_id: track_id.to_owned(),
            synced,
            source: "lrclib".to_owned(),
            lines: lines
                .iter()
                .zip(0_u64..)
                .map(|(text, ix)| LyricLine {
                    time_ms: ix * 1_000,
                    end_ms: None,
                    text: (*text).to_owned(),
                    translation: None,
                    words: Vec::new(),
                    vocal_curve_ms: Vec::new(),
                })
                .collect(),
            plain: plain.map(str::to_owned),
        }
    }

    #[test]
    fn lyrics_content_separates_timed_plain_and_missing_lyrics() {
        assert_eq!(LyricsContent::resolve(false, None), LyricsContent::NoTrack);
        assert_eq!(LyricsContent::resolve(true, None), LyricsContent::Loading);

        let timed = lyric_bundle("t", true, &["la", "la la"], None);
        assert_eq!(
            LyricsContent::resolve(true, Some(&timed)),
            LyricsContent::Timed(&timed)
        );

        let unsynced = lyric_bundle("t", false, &["la", "la la"], None);
        let plain_only = lyric_bundle("t", true, &[], Some("la la"));
        for bundle in [&unsynced, &plain_only] {
            assert_eq!(
                LyricsContent::resolve(true, Some(bundle)),
                LyricsContent::Plain(bundle)
            );
        }

        let empty = lyric_bundle("t", false, &[], None);
        let blank = lyric_bundle("t", false, &[" ", ""], Some(" \n "));
        for bundle in [&empty, &blank] {
            assert_eq!(
                LyricsContent::resolve(true, Some(bundle)),
                LyricsContent::Missing
            );
        }
    }

    #[test]
    fn lyrics_toolbar_hides_timing_controls_for_untimed_lyrics() {
        let timed = lyric_bundle("t", true, &["la"], None);
        let plain = lyric_bundle("t", false, &["la"], None);
        for content in [LyricsContent::Timed(&timed), LyricsContent::Loading] {
            let plan = LyricsToolbarPlan::new(content, 720.0);
            assert!(plan.timing && plan.adjust(), "{content:?}");
        }

        let plain_wide = LyricsToolbarPlan::new(LyricsContent::Plain(&plain), 720.0);
        assert!(!plain_wide.timing && plain_wide.font_in_bar() && !plain_wide.adjust());
        assert_eq!(plain_wide.offset_badge(300), None);
        let plain_narrow = LyricsToolbarPlan::new(LyricsContent::Plain(&plain), 377.0);
        assert!(!plain_narrow.timing && plain_narrow.font_in_adjust() && plain_narrow.adjust());

        for content in [LyricsContent::Missing, LyricsContent::NoTrack] {
            for width in [300.0, 720.0] {
                let plan = LyricsToolbarPlan::new(content, width);
                assert!(!plan.timing && !plan.adjust(), "{content:?} at {width}");
                assert!(!plan.font_in_bar() && !plan.font_in_adjust());
            }
        }
    }

    #[test]
    fn narrow_lyrics_toolbar_folds_font_size_and_sync_into_adjust() {
        let timed = lyric_bundle("t", true, &["la"], None);
        for width in [300.0, 377.0, 459.0] {
            let plan = LyricsToolbarPlan::new(LyricsContent::Timed(&timed), width);
            assert!(plan.adjust() && plan.font_in_adjust(), "{width}");
            assert!(!plan.font_in_bar(), "{width}");
        }
        for width in [460.0, 720.0, 1_680.0] {
            let plan = LyricsToolbarPlan::new(LyricsContent::Timed(&timed), width);
            assert!(plan.adjust() && plan.font_in_bar(), "{width}");
            assert!(!plan.font_in_adjust(), "{width}");
        }

        let plan = LyricsToolbarPlan::new(LyricsContent::Timed(&timed), 377.0);
        assert_eq!(plan.offset_badge(0), None);
        assert_eq!(plan.offset_badge(300).as_deref(), Some("+0.30s"));
        assert_eq!(plan.offset_badge(-40).as_deref(), Some("-0.04s"));
    }

    #[test]
    fn search_again_clears_only_the_current_tracks_empty_lyrics() {
        let mut lyrics = Some(lyric_bundle("now", false, &[], None));
        assert!(!clear_missing_lyrics(&mut lyrics, Some("next")));
        assert!(lyrics.is_some());
        assert!(clear_missing_lyrics(&mut lyrics, Some("now")));
        assert_eq!(lyrics, None, "cleared so load_lyrics fetches again");
        assert!(!clear_missing_lyrics(&mut lyrics, Some("now")));

        let mut found = Some(lyric_bundle("now", true, &["la"], None));
        assert!(!clear_missing_lyrics(&mut found, Some("now")));
        assert!(found.is_some());
    }

    #[test]
    fn lyric_follow_target_y_is_idempotent_and_clamped() {
        let viewport_top = 100.0;
        let viewport_h = 500.0;
        // Anchor is 100 + 500 * 0.36 = 280. Line at 480 needs -200 offset.
        let target = lyric_follow_target_y(viewport_top, viewport_h, 480.0, 1_000.0);
        assert!((target - (-200.0)).abs() < 1e-4);
        // Re-evaluating with the same layout bounds_for_item after set_offset(target) returns the exact same target.
        assert!(
            (lyric_follow_target_y(viewport_top, viewport_h, 480.0, 1_000.0) - target).abs() < 1e-4
        );
        // Clamped within [-max_offset_y, 0.0].
        assert_eq!(
            lyric_follow_target_y(viewport_top, viewport_h, 150.0, 1_000.0),
            0.0
        );
        assert_eq!(
            lyric_follow_target_y(viewport_top, viewport_h, 2_000.0, 600.0),
            -600.0
        );
    }

    #[test]
    fn build_word_highlight_runs_preserves_utf8_boundaries() {
        let words = vec![
            LyricWord {
                start_ms: 1_000,
                end_ms: Some(1_500),
                text: "夜に ".to_owned(),
            },
            LyricWord {
                start_ms: 1_500,
                end_ms: Some(2_000),
                text: "run".to_owned(),
            },
            LyricWord {
                start_ms: 2_000,
                end_ms: Some(2_500),
                text: "駆け".to_owned(),
            },
        ];
        let (full_text, highlights) =
            build_word_highlight_runs(&words, Some(2_500), 1_750, 0xffffff);
        assert_eq!(full_text, "夜に run駆け");
        assert_eq!(highlights.len(), 3);
        for (range, _) in &highlights {
            assert!(full_text.is_char_boundary(range.start));
            assert!(full_text.is_char_boundary(range.end));
        }
        assert_eq!(&full_text[highlights[0].0.clone()], "夜に ");
        assert_eq!(&full_text[highlights[1].0.clone()], "run");
        assert_eq!(&full_text[highlights[2].0.clone()], "駆け");
    }

    #[test]
    fn extreme_u64_timestamps_do_not_overflow_or_wrap() {
        let bundle = LyricsBundle {
            track_id: "extreme".to_owned(),
            synced: true,
            source: "lrclib:get".to_owned(),
            lines: vec![
                LyricLine {
                    time_ms: u64::MAX - 1_000,
                    end_ms: None,
                    text: "late".to_owned(),
                    translation: None,
                    words: Vec::new(),
                    vocal_curve_ms: Vec::new(),
                },
                LyricLine {
                    time_ms: u64::MAX,
                    end_ms: None,
                    text: "end".to_owned(),
                    translation: None,
                    words: Vec::new(),
                    vocal_curve_ms: Vec::new(),
                },
            ],
            plain: None,
        };

        assert_eq!(
            tap_sync_offset_math(&bundle, u64::MAX - 1_200, 0),
            Some((0, 140))
        );
        assert_eq!(sync_offset_delta_ms(u64::MAX, 0), 30_000);
        assert_eq!(sync_offset_delta_ms(0, u64::MAX), -30_000);
        assert_eq!(lyric_seek_ms(u64::MAX, -100), u64::MAX);
        assert_eq!(lyric_seek_ms(u64::MAX, 500), u64::MAX - 560);
        assert_eq!(lyric_seek_ms(10, 500), 0);
    }

    #[test]
    fn build_line_sweep_highlight_runs_preserves_utf8_and_bounds_run_count() {
        let text = "君が笑えたら ✨ run";
        let glow: Hsla = rgb(0xe5a94c).into();
        for progress in [0.0_f32, 0.35, 0.75, 1.0] {
            let runs = build_line_sweep_highlight_runs(text, progress, 0xf0f2f5, glow, true);
            assert!(!runs.is_empty());
            assert!(
                runs.len() <= 5,
                "expected at most 5 runs at progress={progress}, got {}",
                runs.len()
            );
            let mut cursor = 0usize;
            for (range, _) in &runs {
                assert!(text.is_char_boundary(range.start));
                assert!(text.is_char_boundary(range.end));
                assert_eq!(range.start, cursor);
                assert!(range.start < range.end);
                cursor = range.end;
            }
            assert_eq!(cursor, text.len());
        }
    }

    #[test]
    fn line_sweep_progress_respects_natural_cap_and_gap() {
        let line = LyricLine {
            time_ms: 10_000,
            end_ms: None,
            text: "あいうえお".to_owned(),
            translation: None,
            words: Vec::new(),
            vocal_curve_ms: Vec::new(),
        };
        assert_eq!(line_sweep_progress(&line, Some(15_000), 10_000), 0.0);
        // 5 chars * 280ms = 1400ms -> clamped to min natural cap 2400ms; 1200ms elapsed -> 0.5.
        assert!((line_sweep_progress(&line, Some(30_000), 11_200) - 0.5).abs() < 1e-4);
        assert_eq!(line_sweep_progress(&line, Some(30_000), 12_500), 1.0);

        // Long LRCLIB end_ms (with trailing accompaniment) still caps to natural_cap_ms.
        let with_long_end = LyricLine {
            end_ms: Some(18_000),
            ..line.clone()
        };
        assert!((line_sweep_progress(&with_long_end, Some(18_000), 11_200) - 0.5).abs() < 1e-4);

        // Vocal-frequency curve overrides linear timing, pausing mid-line and finishing early.
        let with_vocal = LyricLine {
            vocal_curve_ms: vec![200, 1_500, 3_500],
            ..line
        };
        assert_eq!(line_sweep_progress(&with_vocal, Some(30_000), 10_150), 0.0);
        assert!((line_sweep_progress(&with_vocal, Some(30_000), 11_500) - 0.5).abs() < 1e-4);
        assert_eq!(line_sweep_progress(&with_vocal, Some(30_000), 13_600), 1.0);
    }

    #[test]
    fn build_line_sweep_preserves_thai_combining_and_preposed_vowel_clusters() {
        let text = "ไม่ว่าจะเป็นที่ไหนก็ตาม";
        let glow: Hsla = rgb(0xe5a94c).into();
        let mai_start = text.find("ไม่").expect("mai");
        let mai_end = mai_start + "ไม่".len();
        let thi_start = text.find("ที่").expect("thi");
        let thi_end = thi_start + "ที่".len();

        for step in 0..=40 {
            let progress = step as f32 / 40.0;
            let runs = build_line_sweep_highlight_runs_with_vocal(
                text, progress, 0xf0f2f5, glow, true, 1.0, 0.0,
            );
            assert!(!runs.is_empty());
            let mut cursor = 0usize;
            for (range, _) in &runs {
                assert!(text.is_char_boundary(range.start));
                assert!(text.is_char_boundary(range.end));
                assert_eq!(range.start, cursor);
                assert!(
                    !(range.start > mai_start && range.start < mai_end)
                        && !(range.end > mai_start && range.end < mai_end),
                    "split inside \"ไม่\" at progress={progress}: {range:?}"
                );
                assert!(
                    !(range.start > thi_start && range.start < thi_end)
                        && !(range.end > thi_start && range.end < thi_end),
                    "split inside \"ที่\" at progress={progress}: {range:?}"
                );
                cursor = range.end;
            }
            assert_eq!(cursor, text.len());
        }
    }

    #[test]
    fn kinetic_pv_cut_typography_quantizes_to_ladder_and_stays_constant_across_ticks() {
        use super::super::kinetic_pv::{FONT_LADDER_PX, build_cut_plan, quantize_font_px};

        let short_wide = build_cut_plan(
            1,
            0,
            "閃光",
            Some(WaveformSectionKind::Chorus),
            0.6,
            true,
            1_100.0,
            600.0,
            1.0,
        );
        let long_wide = build_cut_plan(
            1,
            0,
            "長い歌詞がどこまでも続いていく夜の果て",
            Some(WaveformSectionKind::Verse),
            0.4,
            false,
            1_100.0,
            600.0,
            1.0,
        );
        let short_narrow = build_cut_plan(
            1,
            0,
            "閃光",
            Some(WaveformSectionKind::Chorus),
            0.6,
            true,
            420.0,
            600.0,
            1.0,
        );
        assert!(short_wide.hero_font_px > long_wide.hero_font_px);
        assert!(short_wide.hero_font_px >= short_narrow.hero_font_px);
        assert!(FONT_LADDER_PX[..9].contains(&short_wide.hero_font_px));
        assert!(FONT_LADDER_PX[..9].contains(&long_wide.hero_font_px));
        assert!(FONT_LADDER_PX[..9].contains(&short_narrow.hero_font_px));
        assert_eq!(quantize_font_px(45.2), 40.0);
    }

    #[test]
    fn pre_drop_anticipation_envelope_ramps_within_400ms_and_releases_on_drop() {
        assert_eq!(
            pre_drop_anticipation(None, WaveformFxMode::Dynamic, true, false),
            0.0
        );
        assert_eq!(
            pre_drop_anticipation(Some(401), WaveformFxMode::Dynamic, true, false),
            0.0
        );
        assert_eq!(
            pre_drop_anticipation(Some(400), WaveformFxMode::Dynamic, true, false),
            0.0
        );
        assert!(
            (pre_drop_anticipation(Some(200), WaveformFxMode::Dynamic, true, false) - 0.5).abs()
                < 1e-4
        );
        assert!(
            (pre_drop_anticipation(Some(100), WaveformFxMode::Dynamic, true, false) - 0.75).abs()
                < 1e-4
        );
        assert_eq!(
            pre_drop_anticipation(Some(0), WaveformFxMode::Dynamic, true, false),
            1.0
        );
        assert_eq!(
            pre_drop_anticipation(Some(150), WaveformFxMode::Subtle, true, false),
            0.0
        );
        assert_eq!(
            pre_drop_anticipation(Some(150), WaveformFxMode::Off, true, false),
            0.0
        );
        assert_eq!(
            pre_drop_anticipation(Some(150), WaveformFxMode::Dynamic, false, false),
            0.0
        );
        assert_eq!(
            pre_drop_anticipation(Some(150), WaveformFxMode::Dynamic, true, true),
            0.0
        );

        let pre_drop = StageChoreography::from_frame(
            &WaveformFrameSample {
                fx_mode: WaveformFxMode::Dynamic,
                next_drop_ms: Some(0),
                energy: 0.5,
                ..Default::default()
            },
            true,
            false,
        );
        assert_eq!(pre_drop.anticipation, 1.0);
        assert!((pre_drop.backdrop_dim - 0.06).abs() < 1e-4);
        assert!(pre_drop.hero_offset_y > 0.0);
        assert!(pre_drop.hero_ghost_offset_px < 0.0);
        assert!(pre_drop.hero_shadow_blur < 28.0);
        assert!(pre_drop.hero_rim_alpha > 0.0);

        let drop_hit = StageChoreography::from_frame(
            &WaveformFrameSample {
                fx_mode: WaveformFxMode::Dynamic,
                drop_impact: 1.0,
                beat_pulse: 0.9,
                energy: 0.95,
                next_drop_ms: Some(28_000),
                ..Default::default()
            },
            true,
            false,
        );
        assert_eq!(drop_hit.anticipation, 0.0);
        assert_eq!(drop_hit.backdrop_dim, 0.0);
        assert!(drop_hit.hero_offset_y < 0.0);
        assert!(drop_hit.hero_ghost_offset_px > 0.0);
        assert!(drop_hit.hero_ghost_alpha_boost > 0.1);
        assert!(drop_hit.hero_shadow_blur > 50.0);
        assert!(drop_hit.hero_shadow_alpha_boost > 0.35);
        assert!(drop_hit.hero_rim_alpha > 0.4);

        // Typography stays constant across calm, pre-drop, beat, and drop ticks (no glyph-atlas churn).
        let typo_calm = super::super::kinetic_pv::build_cut_plan(
            9,
            3,
            "夜の向こうへ",
            Some(WaveformSectionKind::Verse),
            0.15,
            false,
            840.0,
            600.0,
            1.0,
        );
        let typo_drop = super::super::kinetic_pv::build_cut_plan(
            9,
            3,
            "夜の向こうへ",
            Some(WaveformSectionKind::Verse),
            0.98,
            false,
            840.0,
            600.0,
            1.0,
        );
        assert_eq!(typo_calm.hero_font_px, typo_drop.hero_font_px);
        assert_eq!(typo_calm.hero_line_h_px, typo_drop.hero_line_h_px);
    }

    #[test]
    fn kinetic_cut_plan_latches_across_energy_thresholds_while_held() {
        let track = "track-latch".to_string();
        let energies = [0.0_f32, 0.54, 0.56, 0.69, 0.71, 1.0];

        // 16-unit Chorus line above the 14-unit split threshold must keep identical layout/font.
        let mut chorus_state = KineticLyricState::default();
        let (_, e0, s0, c0) = chorus_state.sync_cut(
            Some(&track),
            Some(4),
            0.75,
            Some(WaveformSectionKind::Chorus),
            true,
        );
        let chorus_base = super::super::kinetic_pv::build_cut_plan(
            42,
            4,
            "夜の光を追い越して駆け抜ける今",
            s0,
            e0,
            c0,
            1100.0,
            680.0,
            1.0,
        );
        for &live_e in &energies {
            let (_, e, s, c) = chorus_state.sync_cut(
                Some(&track),
                Some(4),
                live_e,
                Some(WaveformSectionKind::Verse),
                false,
            );
            let plan = super::super::kinetic_pv::build_cut_plan(
                42,
                4,
                "夜の光を追い越して駆け抜ける今",
                s,
                e,
                c,
                1100.0,
                680.0,
                1.0,
            );
            assert_eq!(plan.layout, chorus_base.layout);
            assert_eq!(plan.decor, chorus_base.decor);
            assert_eq!(plan.hero_font_px, chorus_base.hero_font_px);
        }

        // 10-unit Verse line must also stay latched across pause (0.0) and energy spikes (1.0).
        let mut verse_state = KineticLyricState::default();
        let (_, ve0, vs0, vc0) = verse_state.sync_cut(
            Some(&track),
            Some(9),
            0.52,
            Some(WaveformSectionKind::Verse),
            false,
        );
        let verse_base = super::super::kinetic_pv::build_cut_plan(
            42,
            9,
            "静かな夜明けを待つ",
            vs0,
            ve0,
            vc0,
            1100.0,
            680.0,
            1.0,
        );
        for &live_e in &energies {
            let (_, e, s, c) = verse_state.sync_cut(
                Some(&track),
                Some(9),
                live_e,
                Some(WaveformSectionKind::Drop),
                true,
            );
            let plan = super::super::kinetic_pv::build_cut_plan(
                42,
                9,
                "静かな夜明けを待つ",
                s,
                e,
                c,
                1100.0,
                680.0,
                1.0,
            );
            assert_eq!(plan.layout, verse_base.layout);
            assert_eq!(plan.decor, verse_base.decor);
            assert_eq!(plan.hero_font_px, verse_base.hero_font_px);
        }
    }

    #[test]
    fn vocal_luminance_modulation_brightens_belts_over_whispers_and_keeps_sweep_timing() {
        let whisper_sample = WaveformFrameSample {
            fx_mode: WaveformFxMode::Dynamic,
            vocal: 0.08,
            energy: 0.12,
            ..Default::default()
        };
        let belt_sample = WaveformFrameSample {
            fx_mode: WaveformFxMode::Dynamic,
            vocal: 0.96,
            energy: 0.90,
            ..Default::default()
        };
        let whisper = StageChoreography::from_frame(&whisper_sample, true, false);
        let belt = StageChoreography::from_frame(&belt_sample, true, false);
        assert!(belt.vocal_glow_mix_scale > whisper.vocal_glow_mix_scale);
        assert!(belt.vocal_glow_luma_boost > whisper.vocal_glow_luma_boost);

        let base_glow: Hsla = rgb(0xc98a2e).into();
        let whisper_glow = modulate_vocal_glow(base_glow, whisper.vocal_glow_luma_boost, true);
        let belt_glow = modulate_vocal_glow(base_glow, belt.vocal_glow_luma_boost, true);
        assert!(belt_glow.l > whisper_glow.l);

        let line = LyricLine {
            time_ms: 10_000,
            end_ms: None,
            text: "星が降る夜に sing".to_owned(),
            translation: None,
            words: Vec::new(),
            vocal_curve_ms: vec![200, 1_400, 3_000],
        };
        let sweep = line_sweep_progress(&line, Some(20_000), 11_400);
        assert!((sweep - 0.5).abs() < 1e-4);

        let whisper_runs = build_line_sweep_highlight_runs_with_vocal(
            &line.text,
            sweep,
            0xf0f2f5,
            base_glow,
            true,
            whisper.vocal_glow_mix_scale,
            whisper.vocal_glow_luma_boost,
        );
        let belt_runs = build_line_sweep_highlight_runs_with_vocal(
            &line.text,
            sweep,
            0xf0f2f5,
            base_glow,
            true,
            belt.vocal_glow_mix_scale,
            belt.vocal_glow_luma_boost,
        );
        assert_eq!(whisper_runs.len(), belt_runs.len());
        for ((wr, _), (br, _)) in whisper_runs.iter().zip(belt_runs.iter()) {
            assert_eq!(wr, br);
            assert!(line.text.is_char_boundary(wr.start));
            assert!(line.text.is_char_boundary(wr.end));
        }
    }

    #[test]
    fn off_mode_reduce_motion_and_paused_clamp_choreography_statically() {
        let hot_sample = WaveformFrameSample {
            fx_mode: WaveformFxMode::Dynamic,
            energy: 0.95,
            bass: 0.92,
            mid: 0.85,
            high: 0.80,
            vocal: 0.98,
            beat_pulse: 1.0,
            drop_impact: 1.0,
            next_drop_ms: Some(120),
            ..Default::default()
        };

        let off_sample = WaveformFrameSample {
            fx_mode: WaveformFxMode::Off,
            ..hot_sample
        };
        for (label, choreo) in [
            (
                "off",
                StageChoreography::from_frame(&off_sample, true, false),
            ),
            (
                "reduce_motion",
                StageChoreography::from_frame(&hot_sample, true, true),
            ),
            (
                "paused",
                StageChoreography::from_frame(&hot_sample, false, false),
            ),
        ] {
            assert_eq!(choreo.anticipation, 0.0, "{label}: anticipation");
            assert_eq!(choreo.drop_impact, 0.0, "{label}: drop_impact");
            assert_eq!(choreo.beat_pulse, 0.0, "{label}: beat_pulse");
            assert_eq!(choreo.energy, 0.0, "{label}: energy");
            assert_eq!(choreo.bass, 0.0, "{label}: bass");
            assert_eq!(choreo.vocal, 0.0, "{label}: vocal");
            assert_eq!(choreo.backdrop_dim, 0.0, "{label}: backdrop_dim");
            assert_eq!(choreo.hero_offset_y, 0.0, "{label}: hero_offset_y");
            assert_eq!(
                choreo.hero_ghost_offset_px, 0.0,
                "{label}: hero_ghost_offset_px"
            );
            assert_eq!(
                choreo.hero_ghost_alpha_boost, 0.0,
                "{label}: hero_ghost_alpha_boost"
            );
            assert_eq!(
                choreo.hero_shadow_alpha_boost, 0.0,
                "{label}: hero_shadow_alpha_boost"
            );
            assert_eq!(choreo.hero_shadow_blur, 28.0, "{label}: hero_shadow_blur");
            assert_eq!(choreo.hero_rim_alpha, 0.0, "{label}: hero_rim_alpha");
            assert_eq!(
                choreo.vocal_glow_mix_scale, 1.0,
                "{label}: vocal_glow_mix_scale"
            );
            assert_eq!(
                choreo.vocal_glow_luma_boost, 0.0,
                "{label}: vocal_glow_luma_boost"
            );
            assert_eq!(choreo.calm_energy, 0.0, "{label}: calm_energy");
            assert_eq!(choreo.calm_vocal, 0.0, "{label}: calm_vocal");
            assert_eq!(
                calm_energy_bar_metrics(0.42, choreo.calm_vocal),
                (0.42, 0.0)
            );
        }

        // Calm nuance never exceeds Subtle ceiling even when global fx_mode is Dynamic.
        let dyn_choreo = StageChoreography::from_frame(&hot_sample, true, false);
        let subtle_choreo = StageChoreography::from_frame(
            &WaveformFrameSample {
                fx_mode: WaveformFxMode::Subtle,
                ..hot_sample
            },
            true,
            false,
        );
        assert_eq!(subtle_choreo.hero_offset_y, 0.0);
        assert_eq!(subtle_choreo.hero_ghost_offset_px, 0.0);
        assert_eq!(subtle_choreo.hero_rim_alpha, 0.0);
        assert_eq!(subtle_choreo.hero_shadow_blur, 28.0);
        assert_eq!(subtle_choreo.drop_impact, 0.0);
        assert!(dyn_choreo.calm_energy <= 0.35 + 1e-6);
        assert!(dyn_choreo.calm_vocal <= 0.35 + 1e-6);
        assert!((dyn_choreo.calm_energy - subtle_choreo.calm_energy).abs() < 1e-6);
        assert!((dyn_choreo.calm_vocal - subtle_choreo.calm_vocal).abs() < 1e-6);

        let (live_h, live_luma) = calm_energy_bar_metrics(0.42, dyn_choreo.calm_vocal);
        assert!(live_h > 0.42 && live_h <= 1.0);
        assert!(live_luma > 0.0);
    }

    #[test]
    fn song_arc_pins_and_bpm_section_label_format_and_deduplicate() {
        let (empty, _) = song_arc_bpm_section_label(None, &WaveformFrameSample::default(), 0, true);
        assert!(empty.is_empty());
        let update = rytm_core::WaveformUpdate {
            track_id: "track-arc".to_owned(),
            playback_epoch: None,
            map: rytm_core::TrackWaveformMap {
                version: 1,
                revision: 1,
                duration_ms: 180_000,
                covered_ms: 90_000,
                bin_width_ms: 1_000,
                is_complete: false,
                peaks: vec![128; 90],
                low: vec![200; 90],
                mid: vec![140; 90],
                high: vec![80; 90],
                vocal: vec![160; 90],
                bpm: Some(128.4),
                beat_offset_ms: 0,
                beat_times_ms: vec![],
                sections: vec![
                    rytm_core::WaveformSection {
                        start_ms: 0,
                        end_ms: 45_000,
                        kind: WaveformSectionKind::Verse,
                        intensity: 100,
                    },
                    rytm_core::WaveformSection {
                        start_ms: 45_000,
                        end_ms: 85_000,
                        kind: WaveformSectionKind::Chorus,
                        intensity: 210,
                    },
                    rytm_core::WaveformSection {
                        start_ms: 46_000,
                        end_ms: 90_000,
                        kind: WaveformSectionKind::Drop,
                        intensity: 250,
                    },
                    rytm_core::WaveformSection {
                        start_ms: 120_000,
                        end_ms: 155_000,
                        kind: WaveformSectionKind::Chorus,
                        intensity: 220,
                    },
                ],
                peak_drop_ms: Some(46_000),
                climax_ms: Some(45_000),
                dynamic_range_db: None,
            },
        };
        let wf = IndexedWaveform::from_update(update);
        let pins = collect_song_arc_pins(&wf, 180_000);
        // Sections overlap at 45s/46s so IndexedWaveform clips non-overlapping starts; nearby pins dedup cleanly.
        assert!(!pins.is_empty());
        assert!(pins.len() <= 8);

        let sample = WaveformFrameSample {
            section_kind: Some(WaveformSectionKind::Chorus),
            ..Default::default()
        };
        let (label_en, sec_en) = song_arc_bpm_section_label(Some(&wf), &sample, 50_000, false);
        let (label_ja, sec_ja) = song_arc_bpm_section_label(Some(&wf), &sample, 50_000, true);
        assert_eq!(label_en, "128 BPM · Chorus");
        assert_eq!(label_ja, "128 BPM · サビ");
        assert_eq!(sec_en, Some(WaveformSectionKind::Chorus));
        assert_eq!(sec_ja, Some(WaveformSectionKind::Chorus));

        let covered_bar = sample_arc_bar(&wf, 10, 64, 180_000);
        assert!(covered_bar.covered);
        assert!(covered_bar.peak > 0.4);
        let uncovered_bar = sample_arc_bar(&wf, 55, 64, 180_000);
        assert!(!uncovered_bar.covered);
    }

    #[test]
    fn kinetic_vocal_sweep_uses_high_sung_unsung_contrast() {
        let glow: Hsla = rgb(0xe5a94c).into();
        let text = "星が降る夜に君と歌う";
        let dark_runs = build_kinetic_line_sweep_highlight_runs_with_vocal(
            text, 0.35, 0xf0f2f5, glow, true, 1.0, 0.0,
        );
        let light_runs = build_kinetic_line_sweep_highlight_runs_with_vocal(
            text, 0.35, 0x111318, glow, false, 1.0, 0.0,
        );
        let dark_sung_a = dark_runs.first().and_then(|(_, s)| s.color).unwrap().a;
        let dark_unsung_a = dark_runs.last().and_then(|(_, s)| s.color).unwrap().a;
        let light_unsung_a = light_runs.last().and_then(|(_, s)| s.color).unwrap().a;
        assert!((dark_sung_a - 1.0).abs() < 1e-4);
        assert!((dark_unsung_a - 0.28).abs() < 1e-4);
        assert!((light_unsung_a - 0.34).abs() < 1e-4);

        let words = vec![
            LyricWord {
                start_ms: 1_000,
                end_ms: Some(1_500),
                text: "sung ".to_owned(),
            },
            LyricWord {
                start_ms: 2_000,
                end_ms: Some(2_500),
                text: "future".to_owned(),
            },
        ];
        let (_, word_runs_dark) = build_kinetic_word_highlight_runs_with_vocal(
            &words,
            Some(2_500),
            1_600,
            0xffffff,
            glow,
            true,
            1.0,
            0.0,
        );
        assert!((word_runs_dark[0].1.color.unwrap().a - 1.0).abs() < 1e-4);
        assert!((word_runs_dark[1].1.color.unwrap().a - 0.28).abs() < 1e-4);

        let (_, word_runs_light) = build_kinetic_word_highlight_runs_with_vocal(
            &words,
            Some(2_500),
            1_600,
            0x111318,
            glow,
            false,
            1.0,
            0.0,
        );
        assert!((word_runs_light[0].1.color.unwrap().a - 1.0).abs() < 1e-4);
        assert!((word_runs_light[1].1.color.unwrap().a - 0.34).abs() < 1e-4);
    }
}
