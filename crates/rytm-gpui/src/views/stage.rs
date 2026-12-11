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
    AppAxis, LyricLine, LyricWord, LyricsBundle, PlaybackStatus, Track, WaveformFxMode,
    WaveformSectionKind,
};
use rytm_server::PlayRequest;

use crate::{
    WindowAction,
    app::{ControlAction, UltraFastApp},
    components::{loading, motion, waveform},
    i18n::Text,
    icons::{IconName, icon},
    state::{
        AppStore, IndexedWaveform, LyricsDisplayMode, PlaybackCommand, VisualizerMode,
        WaveformFrameSample,
    },
    theme::RytmThemePalette,
};

const TRASH2: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18M19 6v14a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V6m3 0V4a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v2m-6 4v7m4-7v7"/></svg>"#;
const CROSSHAIR: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><line x1="22" y1="12" x2="18" y2="12"/><line x1="6" y1="12" x2="2" y2="12"/><line x1="12" y1="6" x2="12" y2="2"/><line x1="12" y1="22" x2="12" y2="18"/></svg>"#;
const ROTATE_CCW: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/></svg>"#;

fn tabular_nums() -> FontFeatures {
    static TNUM: LazyLock<FontFeatures> =
        LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)])));
    TNUM.clone()
}

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let track = app.store.playback.current_track.clone();
    load_lyrics(app, track.as_ref(), cx);
    let p = active_palette(app);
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
    let inline_queue = width >= 1080.0;
    let pad = if width < 1080.0 { 16.0 } else { 20.0 };
    let queue_w = if inline_queue && app.store.stage_queue_open {
        296.0
    } else {
        0.0
    };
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

    let inner = (width - 2.0 * pad - queue_w).max(320.0);
    let container_w = inner.min(1680.0);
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
    let lyrics = render_lyrics(
        app,
        window,
        cx,
        LyricsRenderLayout {
            stacked,
            lyrics_col_w,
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
                stage_h,
                pane_h,
                stacked,
                track_scroll,
            },
        )
    });
    let kinetic_hud = full_kinetic_focus
        .then(|| render_kinetic_focus_hud(app, window, cx, track.as_ref()));
    let queue_panel = app.store.stage_queue_open.then(|| {
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .gap_3()
            .p_3()
            .bg(rgb(p.panel).alpha(0.88))
            .border_1()
            .border_color(rgb(p.border))
            .rounded(px(f32::from(p.radius_large)))
            .when(inline_queue, |panel| panel.w(px(280.0)).flex_none())
            .when(!inline_queue, |panel| panel.h(px(320.0)).flex_none())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .child(app.store.t("Up Next · Queue", "再生順・キュー")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(p.muted_text))
                            .child(app.store.playback.queue.items.len().to_string()),
                    ),
            )
            .child(render_queue_drawer(app, window, cx))
    });
    let main_inner = div()
        .flex()
        .gap(if full_kinetic_focus {
            px(12.0)
        } else {
            px(24.0)
        })
        .min_h_0()
        .min_w_0()
        .when(stacked || full_kinetic_focus, |view| view.flex_col())
        .when(stacked, |view| view.w_full().flex_none())
        .when(!stacked, |view| view.w(px(container_w)).max_w_full())
        .when(!stacked && queue_panel.is_some() && !inline_queue, |view| {
            view.h_full().min_h(px(420.0)).flex_none()
        })
        .when(
            !stacked && (inline_queue || queue_panel.is_none()),
            |view| view.h_full(),
        )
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
            .when(queue_panel.is_some() && !inline_queue, |view| {
                view.flex_none().w_full()
            })
            .child(main_inner)
    };
    div()
        .relative()
        .size_full()
        .overflow_hidden()
        .bg(rgb(p.canvas))
        .text_color(rgb(p.foreground))
        .when_some(art, |view, art| {
            view.child(
                img(art)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .opacity(if p.dark { 0.12 } else { 0.06 }),
            )
        })
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    paint_ambient(bounds, primary, secondary, luminous, window);
                },
            )
            .absolute()
            .inset_0()
            .size_full(),
        )
        .child(
            div()
                .id("lyrics-stage")
                .relative()
                .size_full()
                .p(px(pad))
                .flex()
                .gap(px(16.0))
                .when(
                    stacked || (queue_panel.is_some() && !inline_queue),
                    |view| view.flex_col().overflow_y_scroll(),
                )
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
    stage_h: f32,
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
        stage_h,
        pane_h,
        stacked,
        track_scroll,
    } = layout;
    let p = active_palette(app);
    let cover_flow = crate::components::cover_flow::render(
        app, window, cx, luminous, hero_col_w, stage_h, stacked,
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
        app.store.t("Exit Focus", "フォーカス終了")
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
                            app.dispatch(ControlAction::Window(WindowAction::ToggleFullscreen), window, cx);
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
                            .bg(rgb(p.panel))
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

#[allow(clippy::too_many_arguments)]
fn build_word_highlight_runs_with_vocal(
    words: &[LyricWord],
    line_end_ms: Option<u64>,
    clock_ms: u64,
    fg_hex: u32,
    glow: Hsla,
    dark: bool,
    glow_mix_scale: f32,
    glow_luma_boost: f32,
) -> (String, Vec<(std::ops::Range<usize>, HighlightStyle)>) {
    let mix_scale = if glow_mix_scale.is_finite() {
        glow_mix_scale.clamp(0.5, 1.6)
    } else {
        1.0
    };
    let active_glow = modulate_vocal_glow(glow, glow_luma_boost, dark);
    let mut full_text = String::new();
    let mut highlights = Vec::with_capacity(words.len());
    for word in words {
        let start = full_text.len();
        full_text.push_str(&word.text);
        let end = full_text.len();
        if start < end {
            let prog = word_progress(word, line_end_ms, clock_ms).clamp(0.0, 1.0);
            let (word_glow, glow_mix) = if prog > 0.0 && prog < 1.0 {
                (
                    active_glow,
                    (0.50 * (1.0 - (prog - 0.5).abs()) * mix_scale).clamp(0.0, 0.92),
                )
            } else if prog >= 1.0 {
                (glow, 0.14)
            } else {
                (glow, 0.0)
            };
            highlights.push((
                start..end,
                HighlightStyle {
                    color: Some(blend_lyric_glow(
                        fg_hex,
                        word_glow,
                        glow_mix,
                        0.44 + 0.56 * prog,
                        dark,
                    )),
                    ..Default::default()
                },
            ));
        }
    }
    (full_text, highlights)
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

fn line_sweep_progress(line: &LyricLine, next_line_time_ms: Option<u64>, clock_ms: u64) -> f32 {
    if clock_ms <= line.time_ms {
        return 0.0;
    }
    if let Some(vocal_prog) = eval_vocal_curve(line, clock_ms) {
        return vocal_prog;
    }
    let char_count = line.text.chars().filter(|c| !c.is_whitespace()).count().max(1) as u64;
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

fn build_line_sweep_highlight_runs_with_vocal(
    text: &str,
    progress: f32,
    fg_hex: u32,
    glow: Hsla,
    dark: bool,
    glow_mix_scale: f32,
    glow_luma_boost: f32,
) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    if chars.is_empty() {
        return Vec::new();
    }
    let mix_scale = if glow_mix_scale.is_finite() {
        glow_mix_scale.clamp(0.5, 1.6)
    } else {
        1.0
    };
    let active_glow = modulate_vocal_glow(glow, glow_luma_boost, dark);
    let n = chars.len();
    let byte_at = |i: usize| if i >= n { text.len() } else { chars[i].0 };
    let mut cum_w = Vec::with_capacity(n + 1);
    cum_w.push(0.0_f32);
    let mut total_w = 0.0_f32;
    for &(_, ch) in &chars {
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
    let unsung_alpha = if dark { 0.40 } else { 0.44 };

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
        blend_lyric_glow(fg_hex, glow, 0.14, 1.0, dark),
    );

    if let Some(prev_idx) = lead.checked_sub(1).filter(|&i| i < n) {
        let mix = (0.54 * (1.0 - 0.55 * frac) * mix_scale).clamp(0.0, 0.92);
        push_run(
            &mut runs,
            byte_at(prev_idx),
            byte_at(prev_idx + 1),
            blend_lyric_glow(fg_hex, active_glow, mix, 1.0, dark),
        );
    }

    if lead < n {
        let mix = ((0.20 + 0.44 * frac) * mix_scale).clamp(0.0, 0.92);
        push_run(
            &mut runs,
            byte_at(lead),
            byte_at(lead + 1),
            blend_lyric_glow(fg_hex, active_glow, mix, 0.72 + 0.28 * frac, dark),
        );
    }

    if lead + 1 < n {
        let mix = (0.18 * frac * mix_scale).clamp(0.0, 0.92);
        push_run(
            &mut runs,
            byte_at(lead + 1),
            byte_at(lead + 2),
            blend_lyric_glow(
                fg_hex,
                active_glow,
                mix,
                unsung_alpha + 0.30 * frac,
                dark,
            ),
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

fn lyric_follow_target_y(
    viewport_top: f32,
    viewport_h: f32,
    line_center_y: f32,
    max_offset_y: f32,
) -> f32 {
    (viewport_top + viewport_h * 0.36 - line_center_y).clamp(-max_offset_y.max(0.0), 0.0)
}

fn lyric_seek_ms(line_time_ms: u64, offset_ms: i64) -> u64 {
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
    let (dot_color, text_color, mut label, mut tooltip) = if lower == "ytmusic"
        || lower.starts_with("ytmusic:")
    {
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
            store.t("LRCLIB · ~", "LRCLIB · 約").to_owned(),
            Some(store.t(
                "Matched by search; timing may be from another version. Use Sync Here.",
                "検索一致のためタイミングが別バージョンの可能性があります。「今ここで同期」で調整できます。",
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
}

impl Default for KineticLyricState {
    fn default() -> Self {
        Self {
            track_id: None,
            last_active: None,
            entered_at: Instant::now(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KineticAlign {
    Center,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct KineticMotion {
    align: KineticAlign,
    offset_x: f32,
    offset_y: f32,
    opacity: f32,
    flash: f32,
    animating: bool,
}

fn kinetic_hero_font_px(char_count: usize, canvas_w: f32, user_scale: f32) -> f32 {
    let base = if char_count <= 8 {
        54.0
    } else if char_count <= 14 {
        44.0
    } else if char_count <= 22 {
        36.0
    } else {
        29.0
    };
    let width_scale = (canvas_w / 760.0).clamp(0.68, 1.35);
    (base * width_scale * user_scale).clamp(22.0, 72.0)
}

fn kinetic_entrance_motion(
    elapsed_s: f32,
    line_index: usize,
    reduce_motion: bool,
) -> KineticMotion {
    if reduce_motion {
        return KineticMotion {
            align: KineticAlign::Center,
            offset_x: 0.0,
            offset_y: 0.0,
            opacity: 1.0,
            flash: 0.0,
            animating: false,
        };
    }
    let align = match line_index % 3 {
        0 => KineticAlign::Center,
        1 => KineticAlign::Left,
        _ => KineticAlign::Right,
    };
    let enter_t = (elapsed_s / 0.34).clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - enter_t).powi(3);
    let rem = 1.0 - ease;
    let (offset_x, offset_y) = match align {
        KineticAlign::Center => (0.0, 26.0 * rem),
        KineticAlign::Left => (-34.0 * rem, 6.0 * rem),
        KineticAlign::Right => (34.0 * rem, 6.0 * rem),
    };
    let opacity = (0.15 + 0.85 * ease).clamp(0.0, 1.0);
    let flash = (1.0 - (elapsed_s / 0.42).clamp(0.0, 1.0)).powi(2);
    KineticMotion {
        align,
        offset_x,
        offset_y,
        opacity,
        flash,
        animating: elapsed_s < 0.42,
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

fn kinetic_hero_typography(
    char_count: usize,
    canvas_w: f32,
    user_scale: f32,
) -> (f32, f32, f32, f32) {
    let hero_px = kinetic_hero_font_px(char_count, canvas_w, user_scale);
    let line_h = hero_px * 1.24;
    let translation_px = (hero_px * 0.38).clamp(13.0, 22.0);
    let translation_line_h = (hero_px * 0.50).clamp(18.0, 28.0);
    (hero_px, line_h, translation_px, translation_line_h)
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct StageChoreography {
    effective_fx: WaveformFxMode,
    anticipation: f32,
    drop_impact: f32,
    beat_pulse: f32,
    energy: f32,
    bass: f32,
    vocal: f32,
    backdrop_dim: f32,
    hero_offset_y: f32,
    hero_ghost_offset_px: f32,
    hero_ghost_alpha_boost: f32,
    hero_shadow_alpha_boost: f32,
    hero_shadow_blur: f32,
    hero_rim_alpha: f32,
    vocal_glow_mix_scale: f32,
    vocal_glow_luma_boost: f32,
    calm_energy: f32,
    calm_vocal: f32,
    calm_static: bool,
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
                let hero_shadow_blur = (28.0 - 6.0 * anticipation_only
                    + 10.0 * raw_beat
                    + 20.0 * raw_drop)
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

#[derive(Clone, Copy)]
struct KineticBackdropSpec {
    primary: Hsla,
    secondary: Hsla,
    luminous: Hsla,
    bass: f32,
    vocal: f32,
    energy: f32,
    beat_pulse: f32,
    anticipation: f32,
    drop_impact: f32,
    backdrop_dim: f32,
    sweep: f32,
    flash: f32,
    dark: bool,
}

fn safe_unit(val: f32) -> f32 {
    if val.is_finite() {
        val.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn paint_kinetic_backdrop(
    spec: KineticBackdropSpec,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    let bass = safe_unit(spec.bass);
    let vocal = safe_unit(spec.vocal);
    let energy = safe_unit(spec.energy);
    let beat_pulse = safe_unit(spec.beat_pulse);
    let anticipation = safe_unit(spec.anticipation);
    let drop_impact = safe_unit(spec.drop_impact);
    let backdrop_dim = safe_unit(spec.backdrop_dim);
    let sweep = safe_unit(spec.sweep);
    let flash = safe_unit(spec.flash);
    let w = f32::from(bounds.size.width).max(1.0);
    let h = f32::from(bounds.size.height).max(1.0);
    let base_alpha = if spec.dark { 1.0 } else { 0.65 };
    let anticipation_calm = 1.0 - 0.28 * anticipation * (1.0 - drop_impact);

    let diag = w.max(h);
    for (fx, fy, color, gain) in [
        (
            0.24,
            0.34,
            spec.primary,
            (0.055 + 0.05 * bass + 0.03 * beat_pulse + 0.06 * flash) * anticipation_calm,
        ),
        (
            0.76,
            0.66,
            spec.secondary,
            (0.045 + 0.045 * vocal + 0.025 * energy) * anticipation_calm,
        ),
        (
            0.50,
            0.50,
            spec.luminous,
            (0.035 + 0.065 * vocal + 0.04 * beat_pulse + 0.08 * flash) * anticipation_calm,
        ),
    ] {
        let cx = bounds.left() + px(w * fx);
        let cy = bounds.top() + px(h * fy);
        let max_r = diag * (0.28 + 0.14 * bass + 0.05 * beat_pulse + 0.08 * flash);
        for layer in 0..5 {
            let r = max_r * (1.0 - layer as f32 * 0.16);
            if r <= 1.0 {
                continue;
            }
            let alpha = (gain * base_alpha * 0.32).clamp(0.0, 0.26);
            window.paint_quad(
                fill(
                    Bounds::new(
                        point(cx - px(r), cy - px(r)),
                        size(px(r * 2.0), px(r * 2.0)),
                    ),
                    color.opacity(alpha),
                )
                .corner_radii(px(r)),
            );
        }
    }

    if drop_impact > 0.01 {
        let center = bounds.center();
        let bloom_max_r = diag * (0.22 + 0.24 * drop_impact);
        for layer in 0..5 {
            let r = bloom_max_r * (1.0 - layer as f32 * 0.17);
            if r <= 1.0 {
                continue;
            }
            let bloom_alpha = (0.095 * drop_impact * base_alpha).clamp(0.0, 0.19);
            window.paint_quad(
                fill(
                    Bounds::new(
                        center - point(px(r), px(r)),
                        size(px(r * 2.0), px(r * 2.0)),
                    ),
                    spec.luminous.opacity(bloom_alpha),
                )
                .corner_radii(px(r)),
            );
        }

        let expand = 1.0 - drop_impact;
        for (ring_r, stroke_w, color, alpha_mul) in [
            (
                diag * (0.11 + 0.33 * expand),
                1.0 + 1.8 * drop_impact,
                spec.luminous,
                0.34,
            ),
            (
                diag * (0.06 + 0.23 * expand),
                0.9 + 1.2 * drop_impact,
                spec.primary,
                0.20,
            ),
        ] {
            if ring_r > 4.0 {
                let ring_pts = std::array::from_fn::<_, 64, _>(|i| {
                    let (sin, cos) = (TAU * i as f32 / 64.0).sin_cos();
                    center + point(px(ring_r * cos), px(ring_r * sin))
                });
                let ring_alpha = (alpha_mul * drop_impact * base_alpha).clamp(0.0, 0.36);
                paint_trace(
                    PathBuilder::stroke(px(stroke_w)),
                    ring_pts,
                    true,
                    color.opacity(ring_alpha),
                    window,
                );
            }
        }
    }

    let bar_alpha = ((0.14 + 0.20 * vocal.max(bass) + 0.08 * beat_pulse + 0.10 * drop_impact)
        * anticipation_calm
        * base_alpha)
        .clamp(0.0, 0.42);
    let top_w = px(w * (0.18 + 0.82 * vocal.max(drop_impact * 0.8)));
    window.paint_quad(fill(
        Bounds::new(bounds.origin, size(top_w, px(2.0))),
        spec.luminous.opacity(bar_alpha),
    ));
    let bot_w = px(w * (0.18 + 0.82 * bass.max(beat_pulse * 0.7)));
    let bot_x = bounds.right() - bot_w;
    let bot_y = bounds.bottom() - px(2.0);
    window.paint_quad(fill(
        Bounds::new(point(bot_x, bot_y), size(bot_w, px(2.0))),
        spec.secondary.opacity(bar_alpha * 0.9),
    ));

    let sweep_w = (w * 0.34).max(80.0);
    let sweep_x = bounds.left() + px((w + sweep_w) * sweep - sweep_w);
    let sweep_alpha =
        ((0.035 + 0.055 * vocal + 0.03 * beat_pulse + 0.05 * flash) * anticipation_calm * base_alpha)
            .clamp(0.0, 0.24);
    window.paint_quad(fill(
        Bounds::new(point(sweep_x, bounds.top()), size(px(sweep_w), px(h))),
        spec.luminous.opacity(sweep_alpha),
    ));

    if backdrop_dim > 0.001 {
        let veil_hex = if spec.dark { 0x000000 } else { 0x0b0e14 };
        let veil_alpha = if spec.dark {
            backdrop_dim
        } else {
            backdrop_dim * 0.75
        };
        window.paint_quad(fill(bounds, rgb(veil_hex).alpha(veil_alpha.clamp(0.0, 0.08))));
    }
}

struct KineticLyricsParams {
    active: Option<usize>,
    clock_ms: u64,
    offset_ms: i64,
    scale: f32,
    lyrics_col_w: f32,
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
    let track_id = store.playback.current_track.as_ref().map(|track| &track.id);
    let kinetic_state = window.use_state(cx, |_, _| KineticLyricState::default());
    let entered_elapsed_s = kinetic_state.update(cx, |st, _| {
        if track_id != st.track_id.as_ref() || params.active != st.last_active {
            st.track_id = track_id.cloned();
            st.last_active = params.active;
            st.entered_at = Instant::now();
        }
        st.entered_at.elapsed().as_secs_f32()
    });

    // Raw playback waveform_frame owns beats, anticipation, sections, and drop impact;
    // offset-adjusted params.clock_ms owns active lines and sweep progress.
    let wf_sample = effective_waveform_frame(store, reduce_motion);
    let choreo = StageChoreography::from_frame(&wf_sample, is_playing, reduce_motion);

    let active_line_ref = params.active.and_then(|idx| bundle.lines.get(idx));
    let next_raw_time = params
        .active
        .and_then(|idx| bundle.lines.get(idx + 1).map(|l| l.time_ms));
    let is_interlude = active_line_ref.is_none_or(|line| line.text.trim().is_empty());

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

    let mut motion =
        kinetic_entrance_motion(entered_elapsed_s, params.active.unwrap_or(0), choreo.calm_static);
    if !choreo.calm_static && choreo.effective_fx == WaveformFxMode::Dynamic {
        let energy_punch = 1.0 + 0.12 * choreo.energy + 0.14 * choreo.beat_pulse;
        motion.offset_x *= energy_punch;
        motion.offset_y *= energy_punch;
        motion.offset_y += choreo.hero_offset_y;
    }

    let effective_flash = if choreo.calm_static || !is_playing {
        0.0
    } else if choreo.effective_fx == WaveformFxMode::Dynamic {
        (motion.flash + 0.28 * choreo.beat_pulse + 0.52 * choreo.drop_impact).clamp(0.0, 1.0)
    } else {
        motion.flash * 0.65
    };

    let sweep = match active_line_ref {
        Some(line) if !line.text.trim().is_empty() => {
            line_sweep_progress(line, next_raw_time, params.clock_ms)
        }
        _ => 0.0,
    };

    let backdrop_spec = KineticBackdropSpec {
        primary: params.primary,
        secondary: params.secondary,
        luminous: params.luminous,
        bass: choreo.bass,
        vocal: choreo.vocal,
        energy: choreo.energy,
        beat_pulse: choreo.beat_pulse,
        anticipation: choreo.anticipation,
        drop_impact: choreo.drop_impact,
        backdrop_dim: choreo.backdrop_dim,
        sweep,
        flash: effective_flash,
        dark: p.dark,
    };

    let prev_el = prev_line.map(|line| {
        let time = line.time_ms;
        let offset_ms = params.offset_ms;
        div()
            .id("stage-kinetic-prev")
            .w_full()
            .max_w(px(720.0))
            .px(px(16.0))
            .py(px(4.0))
            .text_center()
            .text_size(px((17.0 * params.scale).clamp(13.0, 26.0)))
            .line_height(px((24.0 * params.scale).clamp(18.0, 34.0)))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(p.foreground).alpha(0.24))
            .cursor_pointer()
            .hover(|s| s.text_color(rgb(p.foreground).alpha(0.55)))
            .on_click(cx.listener(move |app, _, _, cx| {
                let seek_ms = lyric_seek_ms(time, offset_ms);
                seek_stage_to(app, seek_ms, cx);
            }))
            .child(line.text.clone())
    });

    let hero_el: AnyElement = if is_interlude {
        let gap_ms = next_line
            .map(|l| l.time_ms.saturating_sub(params.clock_ms))
            .filter(|&g| g <= 4_000);
        let interlude_label = store.t("♪ Instrumental", "♪ 間奏");
        div()
            .id("stage-kinetic-interlude")
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.0))
            .py(px(18.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .children([0.0_f32, 0.35, 0.7].into_iter().map(|phase| {
                        let pulse = if choreo.calm_static || !is_playing {
                            0.45
                        } else {
                            ((choreo.bass + choreo.vocal) * 0.5
                                + 0.25 * choreo.beat_pulse
                                + 0.28 * (1.0 - phase))
                                .clamp(0.2, 1.0)
                        };
                        let dot_px = 10.0 + 8.0 * pulse;
                        div()
                            .size(px(dot_px))
                            .rounded_full()
                            .bg(params
                                .luminous
                                .opacity((0.35 + 0.55 * pulse).clamp(0.0, 1.0)))
                    })),
            )
            .child(
                div()
                    .text_size(px((14.0 * params.scale).clamp(12.0, 20.0)))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.muted_text).alpha(0.78))
                    .child(interlude_label),
            )
            .when_some(gap_ms, |view, gap| {
                let prog = ((4_000 - gap) as f32 / 4_000.0).clamp(0.0, 1.0);
                view.child(
                    div()
                        .w(px(180.0))
                        .h(px(3.0))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(rgb(p.well).alpha(0.65))
                        .child(
                            div()
                                .h_full()
                                .w(gpui::relative(prog))
                                .rounded_full()
                                .bg(params.luminous),
                        ),
                )
            })
            .into_any_element()
    } else if let Some(line) = active_line_ref {
        let char_count = line.text.chars().filter(|c| !c.is_whitespace()).count();
        let (hero_px, line_h, translation_px, translation_line_h) =
            kinetic_hero_typography(char_count, params.lyrics_col_w, params.scale);
        let line_end = line.end_ms.or(next_raw_time);
        let fg_text = if !line.words.is_empty() {
            let (full_text, highlights) = build_word_highlight_runs_with_vocal(
                &line.words,
                line_end,
                params.clock_ms,
                p.foreground,
                params.luminous,
                p.dark,
                choreo.vocal_glow_mix_scale,
                choreo.vocal_glow_luma_boost,
            );
            if full_text.is_empty() {
                div().child(line.text.clone()).into_any_element()
            } else {
                StyledText::new(full_text)
                    .with_highlights(highlights)
                    .into_any_element()
            }
        } else {
            let highlights = build_line_sweep_highlight_runs_with_vocal(
                &line.text,
                sweep,
                p.foreground,
                params.luminous,
                p.dark,
                choreo.vocal_glow_mix_scale,
                choreo.vocal_glow_luma_boost,
            );
            StyledText::new(line.text.clone())
                .with_highlights(highlights)
                .into_any_element()
        };

        let apply_align = |d: gpui::Div| match motion.align {
            KineticAlign::Center => d.text_center(),
            KineticAlign::Left => d.text_left(),
            KineticAlign::Right => d.text_right(),
        };

        let ghost_alpha =
            (0.07 + 0.05 * motion.flash + choreo.hero_ghost_alpha_boost).clamp(0.0, 0.26);
        let ghost_top = 3.0 + choreo.hero_ghost_offset_px * 0.5;
        let ghost_left = 4.0 + choreo.hero_ghost_offset_px;
        let layered_text = div()
            .relative()
            .w_full()
            .min_w_0()
            .text_size(px(hero_px))
            .line_height(px(line_h))
            .font_weight(FontWeight::EXTRA_BOLD)
            .when(!choreo.calm_static, |wrap| {
                wrap.child(
                    apply_align(
                        div()
                            .absolute()
                            .top(px(ghost_top))
                            .left(px(ghost_left))
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .text_color(params.luminous)
                            .opacity(ghost_alpha),
                    )
                    .child(line.text.clone()),
                )
            })
            .child(apply_align(div().relative().w_full().min_w_0()).child(fg_text));

        let hero_core = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .map(|col| match motion.align {
                KineticAlign::Center => col.items_center(),
                KineticAlign::Left => col.items_start(),
                KineticAlign::Right => col.items_end(),
            })
            .when_some(
                line.translation.as_ref().filter(|t| !t.trim().is_empty()),
                |col, text| {
                    col.child(
                        apply_align(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .text_size(px(translation_px))
                                .line_height(px(translation_line_h))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(p.secondary_text).alpha(0.85)),
                        )
                        .child(text.clone()),
                    )
                },
            )
            .child(layered_text)
            .child(
                div()
                    .w_full()
                    .max_w(px(280.0))
                    .h(px(3.0))
                    .mt(px(6.0))
                    .rounded_full()
                    .overflow_hidden()
                    .bg(rgb(p.well).alpha(0.55))
                    .child(
                        div()
                            .h_full()
                            .w(gpui::relative(sweep))
                            .rounded_full()
                            .bg(params.luminous),
                    ),
            );

        let bar_alpha = if choreo.calm_static || !is_playing {
            0.68
        } else {
            (0.68 + 0.24 * choreo.vocal + 0.10 * choreo.beat_pulse).clamp(0.0, 1.0)
        };
        let bar_glow = div()
            .w(px(4.0))
            .flex_none()
            .rounded_full()
            .bg(params.luminous.opacity(bar_alpha));

        let time = line.time_ms;
        let offset_ms = params.offset_ms;
        let (shadow_alpha, shadow_blur) = if choreo.calm_static || !is_playing {
            (0.14_f32, 28.0_f32)
        } else if choreo.effective_fx == WaveformFxMode::Dynamic {
            (
                (0.14 + choreo.hero_shadow_alpha_boost + 0.14 * motion.flash).clamp(0.05, 0.58),
                choreo.hero_shadow_blur,
            )
        } else {
            (
                (0.14 + choreo.hero_shadow_alpha_boost + 0.10 * motion.flash).clamp(0.0, 0.34),
                choreo.hero_shadow_blur,
            )
        };
        let drop_rim_alpha = choreo.hero_rim_alpha;
        div()
            .id("stage-kinetic-hero")
            .relative()
            .left(px(motion.offset_x))
            .top(px(motion.offset_y))
            .opacity(motion.opacity)
            .w_full()
            .max_w(px(920.0))
            .px(px(20.0))
            .py(px(14.0))
            .rounded(px(14.0))
            .border_1()
            .border_color(params.luminous.opacity(drop_rim_alpha))
            .cursor_pointer()
            .when(p.dark, |card| {
                card.shadow(vec![BoxShadow {
                    color: params.luminous.opacity(shadow_alpha),
                    offset: point(px(0.0), px(0.0)),
                    blur_radius: px(shadow_blur),
                    spread_radius: px(-8.0),
                    inset: false,
                }])
            })
            .on_click(cx.listener(move |app, _, _, cx| {
                let seek_ms = lyric_seek_ms(time, offset_ms);
                seek_stage_to(app, seek_ms, cx);
            }))
            .child(
                div()
                    .flex()
                    .items_stretch()
                    .gap(px(14.0))
                    .when(motion.align == KineticAlign::Left, |row| row.child(bar_glow))
                    .child(hero_core)
                    .when(motion.align == KineticAlign::Right, |row| {
                        row.child(
                            div()
                                .w(px(4.0))
                                .flex_none()
                                .rounded_full()
                                .bg(params.luminous.opacity(bar_alpha)),
                        )
                    }),
            )
            .into_any_element()
    } else {
        div().into_any_element()
    };

    let next_el = next_line.map(|line| {
        let time = line.time_ms;
        let offset_ms = params.offset_ms;
        let imminent = is_playing && line.time_ms.saturating_sub(params.clock_ms) <= 600;
        let next_alpha = if imminent { 0.58 } else { 0.34 };
        div()
            .id("stage-kinetic-next")
            .w_full()
            .max_w(px(720.0))
            .px(px(16.0))
            .py(px(4.0))
            .text_center()
            .text_size(px((19.0 * params.scale).clamp(14.0, 28.0)))
            .line_height(px((26.0 * params.scale).clamp(20.0, 38.0)))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(p.foreground).alpha(next_alpha))
            .cursor_pointer()
            .hover(|s| s.text_color(rgb(p.foreground).alpha(0.70)))
            .on_click(cx.listener(move |app, _, _, cx| {
                let seek_ms = lyric_seek_ms(time, offset_ms);
                seek_stage_to(app, seek_ms, cx);
            }))
            .child(line.text.clone())
    });

    div()
        .id("stage-kinetic-body")
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .rounded(px(10.0))
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    paint_kinetic_backdrop(backdrop_spec, bounds, window);
                },
            )
            .absolute()
            .inset_0()
            .size_full(),
        )
        .child(
            div()
                .relative()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(18.0))
                .px(px(16.0))
                .py(px(12.0))
                .children(prev_el)
                .child(hero_el)
                .children(next_el),
        )
        .into_any_element()
}

fn seek_stage_to(app: &mut UltraFastApp, target_ms: u64, cx: &mut Context<UltraFastApp>) {
    let dur_ms = app
        .store
        .playback
        .duration_ms
        .max(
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
        (None, None) => (if ja { "楽曲アーク" } else { "Song Arc" }).to_owned(),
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
    let ja = store.t("en", "ja") == "ja";
    let reduce_motion = cx.reduce_motion();
    let is_playing = store.playback.status == PlaybackStatus::Playing;

    let wf = store
        .waveform
        .as_ref()
        .filter(|w| w.track_id == track.id)
        .cloned();
    let pos_ms = store.playback_position_ms();
    let dur_ms = store
        .playback
        .duration_ms
        .max(track.duration_ms)
        .max(wf.as_ref().map_or(0, |w| w.map.duration_ms.max(w.map.covered_ms)));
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
    let lyric_ticks = collect_upcoming_lyric_ticks(
        bundle,
        store.lyrics_offset.offset_ms,
        pos_ms,
        dur_ms,
    );

    let (pill_id, pin_id_prefix, canvas_h) = match variant {
        SongArcVariant::StagePane => ("stage-arc-climax-pill", "stage-arc-pin", 28.0_f32),
        SongArcVariant::KineticHud => ("stage-hud-climax-pill", "stage-hud-pin", 24.0_f32),
    };

    let jump_tip: SharedString = if has_climax {
        store
            .t(
                "Jump to next Chorus / Drop",
                "次のサビ・ドロップへジャンプ",
            )
            .into()
    } else {
        store
            .t("Current tempo & section", "現在のテンポとセクション")
            .into()
    };

    let climax_pill = div()
        .id(pill_id)
        .flex_none()
        .h(px(20.0))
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
            .h(px(12.0))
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
                    .ml(px(-6.0))
                    .w(px(12.0))
                    .h(px(12.0))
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
                    fill(Bounds::new(point(bx, by), size(px(bar_w), px(bar_h))), color)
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
                        (Hsla::from(rgb(p.foreground)).opacity(0.45), 1.5_f32, 3.0_f32)
                    } else {
                        (Hsla::from(rgb(p.muted_text)).opacity(0.24), 1.2_f32, 2.5_f32)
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
                .border_color(rgb(p.border))
                .bg(rgb(p.well).alpha(0.76))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .font_medium()
                                .text_color(rgb(p.muted_text))
                                .child(store.t("Song Arc", "楽曲アーク")),
                        )
                        .child(climax_pill),
                )
                .child(arc_track)
                .into_any_element(),
        ),
        SongArcVariant::KineticHud => Some(
            div()
                .id("stage-hud-song-arc")
                .w_full()
                .flex()
                .items_center()
                .gap(px(10.0))
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(8.0))
                .bg(rgb(p.well).alpha(0.58))
                .border_1()
                .border_color(rgb(p.border).alpha(0.55))
                .child(arc_track)
                .child(climax_pill)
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
    let art = track.and_then(|t| {
        crate::http_client::sized_cover_url(&t.thumbnail_url, 44.0, scale_factor)
    });
    let title = track.map_or_else(
        || store.tr(Text::NothingPlaying).to_owned(),
        |t| t.title.clone(),
    );
    let artist = track.map_or_else(String::new, |t| t.artist.clone());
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
        store.t("Exit Fullscreen", "全画面を終了")
    } else {
        store.t("Exit Focus", "フォーカス終了")
    };
    let was_fullscreen = store.fullscreen;
    let song_arc = render_song_arc(app, cx, SongArcVariant::KineticHud);

    div()
        .id("stage-kinetic-hud")
        .flex_none()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .px(px(14.0))
        .py(px(8.0))
        .rounded(px(f32::from(p.radius_large).max(10.0)))
        .border_1()
        .border_color(rgb(p.border).alpha(0.8))
        .bg(rgb(p.panel).alpha(0.84))
        .children(song_arc)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .size(px(40.0))
                                .flex_none()
                                .rounded(px(6.0))
                                .overflow_hidden()
                                .bg(rgb(p.well))
                                .when_some(art, |view, art| {
                                    view.child(img(art).size_full().object_fit(ObjectFit::Cover))
                                }),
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
                                        .font_semibold()
                                        .child(title),
                                )
                                .when(!artist.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .text_color(rgb(p.secondary_text))
                                            .child(artist),
                                    )
                                }),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            Button::new("stage-hud-prev")
                                .ghost()
                                .small()
                                .compact()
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
                                .icon(icon(IconName::SkipForward))
                                .accessibility_label(store.tr(Text::Next))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.dispatch(
                                        ControlAction::Playback(PlaybackCommand::Next),
                                        window,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            div()
                                .ml(px(6.0))
                                .text_xs()
                                .font_features(tabular_nums())
                                .text_color(rgb(p.secondary_text))
                                .child(format!("{} / {}", timestamp(pos_ms), timestamp(dur_ms))),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            pill("stage-hud-calm", store.t("Calm", "しっぽり"), false).on_click(
                                cx.listener(|app, _, _, cx| {
                                    app.store
                                        .set_active_lyrics_display_mode(LyricsDisplayMode::Calm);
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            pill("stage-hud-exit-focus", exit_label, false).on_click(cx.listener(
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
                        ),
                ),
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
    let timed = bundle.filter(|bundle| bundle.synced && !bundle.lines.is_empty());
    let is_kinetic = store.active_lyrics_display_mode() == LyricsDisplayMode::Kinetic && timed.is_some();
    let clock_ms = lyric_clock_ms(store);
    let active = timed.and_then(|bundle| active_line(bundle, clock_ms));
    let reduce_motion = cx.reduce_motion();
    let scroll_entity = window.use_state(cx, |_, _| LyricScroll::new(reduce_motion));
    let (manual_at, offset_flash_at, row_flash, scroll_handle) =
        scroll_entity.update(cx, |scroll, inner_cx| {
            if track_id != scroll.track_id.as_ref() {
                *scroll = LyricScroll {
                    track_id: track_id.cloned(),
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
                scroll.handle.clone(),
            )
        });

    let manual_paused = manual_at
        .get()
        .is_some_and(|at| at.elapsed().as_secs_f32() < 4.0);

    let offset_ms = store.lyrics_offset.offset_ms;
    let offset = offset_ms as f32 / 1000.0;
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

    let has_any_lyrics = bundle.is_some_and(|bundle| {
        bundle
            .plain
            .as_ref()
            .is_some_and(|text| !text.trim().is_empty())
            || !bundle.lines.is_empty()
    });
    let source_pill = bundle.filter(|_| has_any_lyrics).map(|bundle| {
        let spec = source_pill_spec(store, &p, bundle, timed.is_some());
        let pill_el = div()
            .id("stage-lyrics-source")
            .flex_none()
            .h(px(22.0))
            .px(px(8.0))
            .rounded_full()
            .bg(rgb(p.well))
            .flex()
            .items_center()
            .gap(px(5.0))
            .child(div().size(px(6.0)).rounded_full().bg(rgb(spec.dot_color)))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_medium()
                    .text_color(rgb(spec.text_color))
                    .whitespace_nowrap()
                    .child(spec.label),
            );
        if let Some(tip) = spec.tooltip {
            let tip = SharedString::from(tip);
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
        .px(px(8.0))
        .rounded_full()
        .flex()
        .items_center()
        .gap(px(4.0))
        .bg(rgb(p.accent).alpha(0.16))
        .border_1()
        .border_color(rgb(p.accent).alpha(0.45))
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
        .child(store.t("Sync Here", "今ここで同期"));

    let minus_nudge = nudge_btn(0, "-0.1s", -100, later_tip, cx);
    let plus_nudge = nudge_btn(1, "+0.1s", 100, earlier_tip, cx);

    let sync_capsule = div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(26.0))
        .px(px(3.0))
        .gap(px(2.0))
        .rounded_full()
        .bg(rgb(p.well).alpha(0.7))
        .border_1()
        .border_color(rgb(p.border))
        .child(minus_nudge)
        .child(
            div()
                .min_w(px(52.0))
                .h(px(22.0))
                .px(px(6.0))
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
                        .child(format!("{offset:+.2}s")),
                ),
        )
        .child(plus_nudge)
        .child(reset_btn)
        .child(sync_here_btn);

    let font_control = div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(24.0))
        .rounded_full()
        .bg(rgb(p.well).alpha(0.7))
        .border_1()
        .border_color(rgb(p.border))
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
        .bg(rgb(p.well).alpha(0.7))
        .border_1()
        .border_color(rgb(p.border))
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
                    .text_color(rgb(if selected {
                        p.accent
                    } else {
                        p.secondary_text
                    }))
                    .cursor_pointer()
                    .hover(|s| {
                        if selected {
                            s
                        } else {
                            s.bg(rgb(p.hover).alpha(0.75))
                                .text_color(rgb(p.foreground))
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

    let focus_label = store.t("Focus Mode", "集中モード");
    let queue_label = store.tr(Text::Queue);
    let toolbar = div()
        .id("stage-lyrics-toolbar")
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .h(px(30.0))
        .mb(px(8.0))
        .overflow_x_scroll()
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.0))
                .when(stacked || lyrics_col_w >= 400.0, |left| {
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
        .child(sync_capsule)
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.0))
                .child(mode_switch)
                .child(font_control)
                .child(
                    Button::new("stage-focus")
                        .ghost()
                        .small()
                        .compact()
                        .size(px(26.0))
                        .rounded_full()
                        .when(store.focus_mode, Button::primary)
                        .icon(
                            icon(if store.focus_mode {
                                IconName::Minimize2
                            } else {
                                IconName::Maximize2
                            })
                            .size(px(13.0)),
                        )
                        .accessibility_label(focus_label)
                        .tooltip(focus_label)
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.store.focus_mode = !app.store.focus_mode;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("stage-queue-toggle")
                        .ghost()
                        .small()
                        .compact()
                        .size(px(26.0))
                        .rounded_full()
                        .when(store.stage_queue_open, Button::primary)
                        .icon(icon(IconName::ListMusic).size(px(13.0)))
                        .accessibility_label(queue_label)
                        .tooltip(queue_label)
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.store.stage_queue_open = !app.store.stage_queue_open;
                            cx.notify();
                        })),
                ),
        );

    let scale = store.lyrics_font_scale;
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

    if let Some(bundle) = timed {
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
                                        let bar_alpha = if current_non_empty && calm_choreo.calm_vocal > 1e-4
                                        {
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
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .text_size(px(18.0 * scale))
                                            .line_height(px(26.0 * scale))
                                            .font_semibold()
                                            .child(main_text),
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
    } else if let Some(plain) = bundle.and_then(plain_lyrics) {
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
    } else if has_track && bundle.is_none() {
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
        lines = lines.child(
            div()
                .flex_1()
                .min_h(px(100.0))
                .flex()
                .items_center()
                .justify_center()
                .px_4()
                .text_center()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(message),
        );
    }

    let resume_sync = (!is_kinetic && manual_paused).then(|| {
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

    let body = if is_kinetic && let Some(timed_bundle) = timed {
        render_kinetic_lyrics_body(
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
                primary,
                secondary,
                luminous,
            },
        )
    } else {
        lines.into_any_element()
    };

    div()
        .flex()
        .flex_col()
        .min_w_0()
        .min_h_0()
        .p(px(14.0))
        .when(stacked, |view| view.flex_none().w_full().h(px(360.0)))
        .when(!stacked && fill_width, |view| view.flex_1().w_full())
        .when(!stacked && !fill_width, |view| {
            view.w(px(lyrics_col_w)).min_w(px(280.0)).flex_none()
        })
        .rounded(px(f32::from(p.radius_large).max(10.0)))
        .border_1()
        .border_color(rgb(p.border).alpha(0.8))
        .bg(rgb(p.panel).alpha(0.78))
        .child(toolbar)
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(body)
                .children(resume_sync),
        )
        .into_any_element()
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

pub fn render_queue_drawer(
    app: &mut UltraFastApp,
    _window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> AnyElement {
    let p = active_palette(app);
    let item_count = app.store.playback.queue.items.len();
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
    div()
        .id("stage-queue-list")
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(
            uniform_list(
                "stage-queue-virtual",
                item_count,
                cx.processor(|app, range: std::ops::Range<usize>, window, cx| {
                    let p = active_palette(app);
                    let scale_factor = window.scale_factor();
                    let queue = &app.store.playback.queue;
                    range
                        .filter_map(|index| {
                            let track = queue.items.get(index)?;
                            let current = queue.current_index == Some(index);
                            let art = crate::http_client::sized_cover_url(
                                &track.thumbnail_url,
                                30.0,
                                scale_factor,
                            );
                            let track = track.clone();
                            let play_label =
                                format!("{} {}", app.store.tr(Text::Play), track.title);
                            let move_up = app.store.t("Move up", "上へ移動");
                            let move_down = app.store.t("Move down", "下へ移動");
                            let remove = app.store.t("Remove from queue", "キューから削除");
                            let can_move_down = index + 1 < queue.items.len();
                            Some(
                                div().h(px(48.0)).pb_1().child(
                                    div()
                                        .flex()
                                        .size_full()
                                        .min_w_0()
                                        .items_center()
                                        .gap_1()
                                        .p_1()
                                        .rounded(px(8.0))
                                        .border_1()
                                        .border_color(
                                            rgb(if current { p.accent } else { p.border }).alpha(
                                                if current { 0.44 } else { 0.55 },
                                            ),
                                        )
                                        .bg(
                                            rgb(if current { p.accent } else { p.elevated }).alpha(
                                                if current { 0.13 } else { 0.72 },
                                            ),
                                        )
                                        .when(current, |row| row.shadow_sm())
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
                                                        .gap_2()
                                                        .text_left()
                                                        .child(
                                                            div()
                                                                .size(px(30.0))
                                                                .flex_none()
                                                                .overflow_hidden()
                                                                .rounded(px(4.0))
                                                                .bg(rgb(p.well))
                                                                .when_some(art, |view, art| {
                                                                    view.child(
                                                                        img(art)
                                                                            .size_full()
                                                                            .object_fit(
                                                                                ObjectFit::Cover,
                                                                            ),
                                                                    )
                                                                }),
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
                                                                        .text_color(rgb(if current {
                                                                            p.accent
                                                                        } else {
                                                                            p.foreground
                                                                        }))
                                                                        .child(track.title.clone()),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .truncate()
                                                                        .text_xs()
                                                                        .text_color(rgb(
                                                                            p.muted_text,
                                                                        ))
                                                                        .child(
                                                                            track.artist.clone(),
                                                                        ),
                                                                ),
                                                        ),
                                                )
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    let request = PlayRequest {
                                                        track: Some(track.clone()),
                                                        axis: Some(AppAxis::Music),
                                                        ..Default::default()
                                                    };
                                                    app.run_backend(
                                                        move |backend| async move {
                                                            backend.play(request).await
                                                        },
                                                        |_, _, _| {},
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .children(
                                            [
                                                (index.checked_sub(1), IconName::ChevronUp, move_up),
                                                (
                                                    can_move_down.then_some(index + 1),
                                                    IconName::ChevronDown,
                                                    move_down,
                                                ),
                                            ]
                                            .into_iter()
                                            .enumerate()
                                            .map(|(direction, (target, glyph, label))| {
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
                                                                    .reorder_queue(index, target)
                                                                    .await
                                                            },
                                                            |_, _, _| {},
                                                            cx,
                                                        );
                                                    }
                                                }))
                                            }),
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
        .child(Scrollbar::vertical(&scroll_handle).viewport_from_layout())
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
    window: &mut Window,
) {
    window.paint_quad(fill(
        bounds,
        gradient(125.0, primary.opacity(0.58), secondary.opacity(0.68)),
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
                    color.opacity(0.023),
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
    fn kinetic_hero_font_px_scales_by_line_length_and_canvas_width() {
        let short_wide = kinetic_hero_font_px(5, 1_100.0, 1.0);
        let long_wide = kinetic_hero_font_px(26, 1_100.0, 1.0);
        let short_narrow = kinetic_hero_font_px(5, 420.0, 1.0);
        assert!(short_wide > long_wide);
        assert!(short_wide > short_narrow);
        assert!((22.0..=72.0).contains(&short_wide));
        assert!((22.0..=72.0).contains(&long_wide));
        assert!((22.0..=72.0).contains(&short_narrow));
    }

    #[test]
    fn kinetic_entrance_motion_alternates_alignment_and_respects_reduce_motion() {
        let m0 = kinetic_entrance_motion(0.05, 0, false);
        let m1 = kinetic_entrance_motion(0.05, 1, false);
        let m2 = kinetic_entrance_motion(0.05, 2, false);
        assert_eq!(m0.align, KineticAlign::Center);
        assert_eq!(m1.align, KineticAlign::Left);
        assert_eq!(m2.align, KineticAlign::Right);
        assert!(m0.animating);
        assert!(m1.offset_x < 0.0);
        assert!(m2.offset_x > 0.0);

        let settled = kinetic_entrance_motion(1.0, 1, false);
        assert!(!settled.animating);
        assert_eq!(settled.opacity, 1.0);
        assert_eq!(settled.offset_x, 0.0);
        assert_eq!(settled.offset_y, 0.0);

        let reduced = kinetic_entrance_motion(0.05, 1, true);
        assert_eq!(reduced.align, KineticAlign::Center);
        assert!(!reduced.animating);
        assert_eq!(reduced.offset_x, 0.0);
        assert_eq!(reduced.opacity, 1.0);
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
        let typo_calm = kinetic_hero_typography(12, 840.0, 1.0);
        let typo_drop = kinetic_hero_typography(12, 840.0, 1.0);
        assert_eq!(typo_calm, typo_drop);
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
            ("off", StageChoreography::from_frame(&off_sample, true, false)),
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
            assert_eq!(calm_energy_bar_metrics(0.42, choreo.calm_vocal), (0.42, 0.0));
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
}
