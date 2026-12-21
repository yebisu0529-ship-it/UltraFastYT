use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, LazyLock},
    time::Instant,
};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Background, Bounds, BoxShadow, ClickEvent, Context, DispatchPhase, Div,
    FontFeatures, FontWeight, HighlightStyle, HitboxBehavior, Hsla, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, ObjectFit, ParentElement, Pixels, ScrollHandle,
    SharedString, Stateful, StatefulInteractiveElement, Styled, StyledImage, StyledText,
    UnderlineStyle, Window, canvas, div, fill, img, linear_color_stop, linear_gradient, point, px,
    rgb, size, svg, uniform_list,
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

mod chord_chart;
mod layout;
mod lyric_rows;
pub(crate) mod queue_filter;
pub(crate) mod queue_undo;

use layout::{CompactTrack, HeroDensity, LyricsFit, StagePlan, StageSpace};
use lyric_rows::{LyricEmphasis, LyricRowMetrics, LyricRowRole, ROW_HOVER_ALPHA};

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
    load_chord_chart(app, cx);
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
    let inline_queue =
        !app.store.queue_open && app.store.stage_queue_open && can_dock_queue(&app.store, window);
    let content = current_lyrics_content(&app.store);
    let kinetic_timed =
        content.timed().is_some() && stage_mode(&app.store, content) == LyricsDisplayMode::Kinetic;
    let track_scroll = window
        .use_state(cx, |_, _| ScrollHandle::default())
        .read(cx)
        .clone();
    let dock_hidden = app.store.focus_mode || app.store.fullscreen;
    let plan = StagePlan::new(StageSpace {
        content_w: app.content_width(window),
        viewport_h: f32::from(window.viewport_size().height),
        chrome_hidden: dock_hidden,
        inline_queue,
        kinetic_timed,
        measured_pane_h: f32::from(track_scroll.bounds().size.height),
        full_hero_requested: layout::full_hero_requested(cx),
    });
    let StagePlan {
        stacked,
        full_kinetic_focus,
        stage_pad,
        container_w,
        ..
    } = plan;
    let compact = plan.hero != HeroDensity::Full;
    let lyrics = render_lyrics(
        app,
        window,
        cx,
        LyricsRenderLayout {
            fit: plan.lyrics_fit,
            lyrics_col_w: plan.lyrics_col_w,
            lyrics_col_h: plan.lyrics_col_h,
            has_track: track.is_some(),
            primary,
            secondary,
            luminous,
        },
    );
    let track_panel = match plan.hero {
        _ if full_kinetic_focus => None,
        HeroDensity::Compact { art: art_px } => {
            let transport = dock_hidden.then(|| inline_transport(app, cx).into_any_element());
            Some(layout::render_compact_track(
                app,
                cx,
                CompactTrack {
                    track: track.as_ref(),
                    art: art.clone(),
                    art_px,
                    transport,
                    width: container_w,
                },
            ))
        }
        HeroDensity::Full => Some(render_track(
            app,
            window,
            cx,
            track.clone(),
            TrackPanelLayout {
                luminous,
                hero_col_w: plan.hero_col_w,
                pane_h: plan.pane_h,
                stacked,
                track_scroll,
                lyrics_first: plan.cramped,
            },
        )),
    };
    if full_kinetic_focus || compact {
        // The cover flow resets this flag itself. Off screen, a stale `true` would keep the
        // 16 ms ticker running.
        app.store.cover_flow_animating = false;
    }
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
        .gap(px(plan.gap()))
        .min_h_0()
        .min_w_0()
        .when(stacked || full_kinetic_focus, |view| view.flex_col())
        .when(stacked && !compact, |view| view.w_full().flex_none())
        .when(compact, |view| {
            view.w_full().flex_1().min_h(px(plan.compact_min_h()))
        })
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
    let generation = begin_lyrics_request(&mut app.store, &track.id);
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
            let bundle = result.unwrap_or_else(|_| LyricsBundle::empty(request_id.clone(), ""));
            finish_lyrics_request(&mut app.store, &request_id, generation, Some(bundle));
        },
        cx,
    );
}

fn begin_lyrics_request(store: &mut AppStore, track_id: &str) -> u64 {
    store.lyrics_generation = store.lyrics_generation.wrapping_add(1);
    store.lyrics_loading_for = Some(track_id.to_owned());
    store.lyrics_generation
}

/// Drops an answer that a newer request, new media or a `LyricsUpdated` event has overtaken.
fn finish_lyrics_request(
    store: &mut AppStore,
    track_id: &str,
    generation: u64,
    bundle: Option<LyricsBundle>,
) {
    if store.lyrics_generation != generation {
        return;
    }
    store.lyrics_loading_for = None;
    if let Some(bundle) = bundle
        && store
            .playback
            .current_track
            .as_ref()
            .is_some_and(|track| track.id == track_id)
    {
        store.lyrics = Some(bundle);
    }
}

/// Searches again past the cache. The lyrics on screen stay until the answer arrives.
fn refresh_current_lyrics(app: &mut UltraFastApp, cx: &mut Context<UltraFastApp>) {
    let Some(track) = app.store.playback.current_track.clone() else {
        return;
    };
    if app.store.lyrics_loading_for.as_ref() == Some(&track.id) {
        return;
    }
    let Track {
        id,
        title,
        artist,
        duration_ms,
        ..
    } = track;
    let generation = begin_lyrics_request(&mut app.store, &id);
    let done_id = id.clone();
    let failed_id = id.clone();
    app.run_backend_with_err(
        move |backend| async move {
            backend
                .refresh_lyrics(id, Some(title), Some(artist), Some(duration_ms))
                .await
        },
        move |app, bundle, _| {
            finish_lyrics_request(&mut app.store, &done_id, generation, Some(bundle))
        },
        move |app, _| finish_lyrics_request(&mut app.store, &failed_id, generation, None),
        cx,
    );
    cx.notify();
}

fn set_current_track_instrumental(
    app: &mut UltraFastApp,
    instrumental: bool,
    cx: &mut Context<UltraFastApp>,
) {
    let Some(track_id) = app
        .store
        .playback
        .current_track
        .as_ref()
        .map(|track| track.id.clone())
    else {
        return;
    };
    let generation = begin_lyrics_request(&mut app.store, &track_id);
    let request_id = track_id.clone();
    let failed_id = track_id.clone();
    app.run_backend_with_err(
        move |backend| async move {
            backend
                .set_lyrics_instrumental(track_id, instrumental)
                .await
        },
        move |app, bundle, cx| {
            let still_current = app
                .store
                .playback
                .current_track
                .as_ref()
                .is_some_and(|track| track.id == request_id);
            finish_lyrics_request(&mut app.store, &request_id, generation, Some(bundle));
            // The backend usually publishes the change before it answers, which makes this
            // answer stale. The chart still has to be asked for.
            if instrumental && still_current {
                app.sync_chord_chart_for_current_track(cx, true);
            }
        },
        move |app, _| finish_lyrics_request(&mut app.store, &failed_id, generation, None),
        cx,
    );
    cx.notify();
}

fn current_lyrics_content(store: &AppStore) -> LyricsContent<'_> {
    let track_id = store.playback.current_track.as_ref().map(|track| &track.id);
    let bundle = store
        .lyrics
        .as_ref()
        .filter(|bundle| Some(&bundle.track_id) == track_id);
    LyricsContent::resolve(track_id.is_some(), bundle)
}

fn stage_mode(store: &AppStore, content: LyricsContent<'_>) -> LyricsDisplayMode {
    store.effective_lyrics_display_mode(content.timed().is_some(), content.lacks_lyrics())
}

/// Requests the chart the chord view is about to draw. A track with no lyrics, or one the
/// listener switched to Chords, is also transcribed when SheetSage2 is on.
fn load_chord_chart(app: &mut UltraFastApp, cx: &mut Context<UltraFastApp>) {
    let content = current_lyrics_content(&app.store);
    if stage_mode(&app.store, content) != LyricsDisplayMode::ChordChart {
        return;
    }
    let lacks_lyrics = content.lacks_lyrics();
    let Some(track_id) = app
        .store
        .playback
        .current_track
        .as_ref()
        .map(|track| track.id.clone())
    else {
        return;
    };
    let in_focus = app.store.focus_mode || app.store.fullscreen;
    let picked_chart = app
        .store
        .manual_lyrics_mode_override
        .as_ref()
        .is_some_and(|(id, override_focus, mode)| {
            *id == track_id && *override_focus == in_focus && *mode == LyricsDisplayMode::ChordChart
        });
    let transcribe = (lacks_lyrics || picked_chart) && app.store.config.sheetsage.enabled;
    if app.store.chord_chart_request_needed(&track_id, transcribe) {
        app.sync_chord_chart_for_current_track(cx, transcribe);
    }
    if app.store.sheetsage_status.is_none() && !app.store.sheetsage_probed {
        app.refresh_sheetsage_status(cx);
    }
}

fn choose_lyrics_mode(
    app: &mut UltraFastApp,
    mode: LyricsDisplayMode,
    cx: &mut Context<UltraFastApp>,
) {
    let in_focus = app.store.focus_mode || app.store.fullscreen;
    app.store.manual_lyrics_mode_override = app
        .store
        .playback
        .current_track
        .as_ref()
        .map(|track| (track.id.clone(), in_focus, mode));
    app.store.set_active_lyrics_display_mode(mode);
    app.remember_stage(cx);
    if mode == LyricsDisplayMode::ChordChart {
        app.sync_chord_chart_for_current_track(cx, true);
    }
    cx.notify();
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
    /// The stage is cramped and the listener opened this panel over the lyrics, so it shows the
    /// way back.
    lyrics_first: bool,
}

fn inline_transport(app: &UltraFastApp, cx: &Context<UltraFastApp>) -> impl IntoElement + use<> {
    let store = &app.store;
    let p = active_palette(app);
    let is_playing = matches!(
        store.playback.status,
        PlaybackStatus::Playing | PlaybackStatus::Loading
    );
    let pos_ms = store.playback_position_ms();
    let dur_ms = store.playback.duration_ms.max(
        store
            .playback
            .current_track
            .as_ref()
            .map_or(0, |track| track.duration_ms),
    );
    let was_fullscreen = store.fullscreen;
    let focus_exit_label = if was_fullscreen {
        store.t("Exit Fullscreen", "全画面を終了")
    } else {
        store.t("Exit Focus", "集中モードを終了")
    };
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
                    Button::new("stage-inline-next")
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
        lyrics_first,
    } = layout;
    let p = active_palette(app);
    let glass = glass_mode(app);
    let visualizer = crate::components::visualizer::frame(&app.store, luminous, &p, window, cx);
    let cover_flow = crate::components::cover_flow::render_with_visualizer(
        app, window, cx, visualizer, hero_col_w, pane_h, stacked,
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
    let transport =
        (app.store.focus_mode || app.store.fullscreen).then(|| inline_transport(app, cx));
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
            let hint = match item {
                VisualizerMode::Aurora => store.t(
                    "Low, mid and high energy over the last 2 seconds",
                    "直近2秒の低音・中音・高音を、上から順に表示",
                ),
                VisualizerMode::NeonBar => store.t(
                    "64 frequency bands and their peaks",
                    "低音から高音まで、64帯域の強さとピークを表示",
                ),
                VisualizerMode::Radial => store.t(
                    "Bass, mids and treble from left to right",
                    "左から低音・中音・高音。音が強いほど外に広がります",
                ),
                VisualizerMode::Prism => store.t(
                    "Attack and decay across 16 frequency bands",
                    "16帯域の立ち上がりと余韻を表示",
                ),
                VisualizerMode::Off => store.t("Hide the visualizer", "ビジュアライザーを隠す"),
            };
            pill(("stage-mode", index), label, mode == item)
                .tooltip(hint)
                .on_click(cx.listener(move |app, _, window, cx| {
                    app.dispatch(ControlAction::Visualizer(item), window, cx);
                }))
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
        .children(transport)
        .child(loop_controls(app, cx))
        .children(render_song_arc(app, cx, SongArcVariant::StagePane))
        .when(mode != VisualizerMode::Off && !cx.reduce_motion(), |el| {
            el.child(
                div()
                    .relative()
                    .w_full()
                    .h(px(72.0))
                    .rounded(px(12.0))
                    .overflow_hidden()
                    .bg(rgb(p.well).alpha(if glass.is_some() { 0.55 } else { 0.75 }))
                    .child(visualizer.analyzer()),
            )
        })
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
            .children(lyrics_first.then(|| layout::render_lyrics_first_switch(app, cx)))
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

    fn reset_for_track(&mut self, track_id: Option<&String>, reduce_motion: bool) {
        if track_id != self.track_id.as_ref() {
            *self = Self {
                track_id: track_id.cloned(),
                adjust_open: self.adjust_open.clone(),
                ..Self::new(reduce_motion)
            };
        }
    }
}

const MANUAL_SCROLL_PAUSE_S: f32 = 4.0;

fn scrolled_by_hand(manual_at: &Cell<Option<Instant>>) -> bool {
    manual_at
        .get()
        .is_some_and(|at| at.elapsed().as_secs_f32() < MANUAL_SCROLL_PAUSE_S)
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

pub(super) const LYRIC_READABLE_ALPHA: f32 = 0.84;
pub(super) const LYRIC_UNSUNG_ALPHA: f32 = 0.94;
const LYRIC_PANEL_ALPHA: f32 = 0.975;
const SUNG_ACCENT: f32 = 0.88;

pub(super) fn blend_lyric_glow(
    fg_hex: u32,
    glow: Hsla,
    glow_mix: f32,
    alpha: f32,
    dark: bool,
) -> Hsla {
    let base: gpui::Rgba = rgb(fg_hex);
    let neutral = rgb(if dark { 0xffffff } else { 0x000000 });
    let tint = gpui::Rgba::from(glow);
    let neutral_mix = if dark {
        let luma = 0.2126 * tint.r + 0.7152 * tint.g + 0.0722 * tint.b;
        ((0.76 - luma) / (1.0 - luma).max(0.01)).clamp(0.0, 1.0)
    } else {
        let energy = 0.2126 * tint.r * tint.r + 0.7152 * tint.g * tint.g + 0.0722 * tint.b * tint.b;
        (1.0 - 0.26 / energy.sqrt().max(0.01)).clamp(0.0, 1.0)
    };
    let mut glow_rgb = tint.blend(neutral.alpha(neutral_mix));
    glow_rgb.a = 0.86 * glow_mix.clamp(0.0, 1.0);
    let mut out = base.blend(glow_rgb);
    out.a = alpha.clamp(0.0, 1.0);
    Hsla::from(out)
}

fn lyric_highlight(color: Hsla, cursor: Option<Hsla>) -> HighlightStyle {
    HighlightStyle {
        color: Some(color),
        underline: cursor.map(|color| UnderlineStyle {
            thickness: px(2.0),
            color: Some(color),
            wavy: false,
        }),
        ..Default::default()
    }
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
    let mix_scale = if glow_mix_scale.is_finite() {
        glow_mix_scale.clamp(0.5, 1.6)
    } else {
        1.0
    };
    let active_glow = modulate_vocal_glow(glow, glow_luma_boost, dark);
    let cursor_color = blend_lyric_glow(fg_hex, active_glow, 0.9, 1.0, dark);
    let active_word = words
        .iter()
        .rposition(|word| word.start_ms <= clock_ms && !word.text.trim().is_empty());
    let mut full_text = String::new();
    let mut raw_spans = Vec::with_capacity(words.len());
    for (index, word) in words.iter().enumerate() {
        let start = full_text.len();
        full_text.push_str(&word.text);
        let end = full_text.len();
        if start < end {
            let prog = word_progress(word, line_end_ms, clock_ms).clamp(0.0, 1.0);
            let accent = SUNG_ACCENT * prog + 1.5 * mix_scale * prog * (1.0 - prog);
            let alpha = LYRIC_UNSUNG_ALPHA + (1.0 - LYRIC_UNSUNG_ALPHA) * prog;
            let color = blend_lyric_glow(fg_hex, active_glow, accent, alpha, dark);
            let cursor = (active_word == Some(index)
                && prog < 1.0
                && word.end_ms.is_none_or(|end| clock_ms < end))
            .then_some(cursor_color);
            raw_spans.push((start, end, lyric_highlight(color, cursor)));
        }
    }
    let unit_ranges = grapheme_unit_ranges(&full_text);
    let mut highlights = Vec::with_capacity(raw_spans.len());
    let mut cursor = 0usize;
    for (raw_start, raw_end, style) in raw_spans {
        let start = raw_start.max(cursor);
        let end = snap_offset_to_grapheme_end(&unit_ranges, raw_end).max(start);
        if start < end {
            highlights.push((start..end, style));
            cursor = end;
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
    let span = match line
        .end_ms
        .into_iter()
        .chain(next_line_time_ms)
        .min()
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

pub(super) fn build_line_sweep_highlight_runs_with_vocal(
    text: &str,
    progress: f32,
    fg_hex: u32,
    glow: Hsla,
    dark: bool,
    glow_mix_scale: f32,
    glow_luma_boost: f32,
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

    let mut runs = Vec::with_capacity(4);
    let push_run = |runs: &mut Vec<(std::ops::Range<usize>, HighlightStyle)>,
                    start: usize,
                    end: usize,
                    style: HighlightStyle| {
        if start < end {
            runs.push((start..end, style));
        }
    };

    let sung_accent = SUNG_ACCENT;
    let edge_accent = (0.95 * mix_scale).min(1.0);
    let sung = |mix| blend_lyric_glow(fg_hex, active_glow, mix, 1.0, dark);
    let prefix_end = byte_at(lead.saturating_sub(1).min(n));
    push_run(
        &mut runs,
        0,
        prefix_end,
        lyric_highlight(sung(sung_accent), None),
    );

    if let Some(prev_idx) = lead.checked_sub(1).filter(|&i| i < n) {
        let accent = sung_accent + (edge_accent - sung_accent) * (1.0 - frac);
        push_run(
            &mut runs,
            byte_at(prev_idx),
            byte_at(prev_idx + 1),
            lyric_highlight(sung(accent), None),
        );
    }

    if lead < n {
        let alpha = LYRIC_UNSUNG_ALPHA + (1.0 - LYRIC_UNSUNG_ALPHA) * frac;
        let color = blend_lyric_glow(fg_hex, active_glow, edge_accent * frac, alpha, dark);
        push_run(
            &mut runs,
            byte_at(lead),
            byte_at(lead + 1),
            lyric_highlight(color, Some(sung(0.9))),
        );
    }

    push_run(
        &mut runs,
        byte_at(lead + 1),
        text.len(),
        lyric_highlight(rgb(fg_hex).alpha(LYRIC_UNSUNG_ALPHA).into(), None),
    );

    runs
}

/// How far down the list the current line rests.
const LYRIC_FOLLOW_ANCHOR: f32 = 0.36;

fn lyric_follow_target_y(
    viewport_top: f32,
    viewport_h: f32,
    line_center_y: f32,
    max_offset_y: f32,
) -> f32 {
    (viewport_top + viewport_h * LYRIC_FOLLOW_ANCHOR - line_center_y)
        .clamp(-max_offset_y.max(0.0), 0.0)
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
        label.push_str(store.t(" · Word", " · 単語同期"));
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
    fit: LyricsFit,
    lyrics_col_w: f32,
    lyrics_col_h: f32,
    has_track: bool,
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

fn collect_song_arc_pins(wf: &IndexedWaveform, seek_end_ms: u64) -> Vec<SongArcPin> {
    wf.climax_jump_sections(seek_end_ms)
        .map(|sec| SongArcPin {
            start_ms: sec.start_ms,
            kind: sec.kind,
        })
        .collect()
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
    if bar_idx >= bar_count || span_ms == 0 || wf.map.peaks.is_empty() || wf.map.covered_ms == 0 {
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
    let is_climax = wf
        .section_at(t_mid_ms)
        .is_some_and(|sec| is_climax_section(sec.kind));
    let channels = wf.sample_bar_channels(bar_idx, bar_count, span_ms);
    let (peak, low, mid, high) = channels.unwrap_or_default();

    SongArcBar {
        peak,
        low,
        mid,
        high,
        is_climax,
        covered: channels.is_some(),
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
    let jump_label = store
        .next_climax_jump()
        .map(|s| waveform::climax_jump_label(s.kind, ja));
    let has_climax = jump_label.is_some();
    let pins = wf
        .as_deref()
        .filter(|_| has_climax)
        .map(|w| collect_song_arc_pins(w, store.climax_seek_end_ms()))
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

    let jump_tip: SharedString = jump_label
        .unwrap_or_else(|| store.t("Current tempo & section", "現在のテンポとセクション"))
        .into();

    let show_pill = has_climax || !pill_label.is_empty();
    let pill_label = if has_climax && pill_label.is_empty() {
        jump_label.unwrap_or_default().to_owned()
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
                let frac = (pin.start_ms as f32 / dur_ms as f32).clamp(0.0, 1.0);
                let pin_color = waveform::section_accent_color(&p, pin.kind);
                let target_ms = pin.start_ms;
                let track_id = track.id.clone();
                let target_kind = pin.kind;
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
                        if app.store.next_climax_jump().is_some()
                            && app.store.waveform.as_ref().is_some_and(|wf| {
                                wf.track_id == track_id
                                    && wf
                                        .climax_jump_sections(app.store.climax_seek_end_ms())
                                        .any(|s| s.start_ms == target_ms && s.kind == target_kind)
                            })
                        {
                            seek_stage_to(app, target_ms, cx);
                        }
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
                                    choose_lyrics_mode(app, LyricsDisplayMode::Calm, cx);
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
    Instrumental(&'a LyricsBundle),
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
        if bundle.instrumental {
            return Self::Instrumental(bundle);
        }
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

    fn timed(self) -> Option<&'a LyricsBundle> {
        match self {
            Self::Timed(bundle) => Some(bundle),
            _ => None,
        }
    }

    fn lacks_lyrics(self) -> bool {
        matches!(self, Self::Missing | Self::Instrumental(_))
    }
}

/// Below this lyric-column width the font-size control joins the Adjust row, so the toolbar's
/// buttons leave room for the source pill.
const LYRICS_TOOLBAR_ROOMY_W: f32 = 460.0;
const LYRICS_TOOLBAR_TITLE_W: f32 = 560.0;
/// Below this width the mode switch takes a row of its own, under the pill and buttons.
const LYRICS_TOOLBAR_ONE_ROW_W: f32 = 390.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LyricsToolbarPlan {
    compact: bool,
    /// Loading counts as timed so the toolbar keeps its shape across track changes.
    timing: bool,
    font: bool,
    /// The mode switch and Adjust are offered for any track.
    track: bool,
    mode_row: bool,
}

impl LyricsToolbarPlan {
    fn new(content: LyricsContent<'_>, mode: LyricsDisplayMode, lyrics_col_w: f32) -> Self {
        let chart = mode == LyricsDisplayMode::ChordChart;
        let track = content != LyricsContent::NoTrack;
        let timing = !chart && matches!(content, LyricsContent::Timed(_) | LyricsContent::Loading);
        Self {
            compact: lyrics_col_w < LYRICS_TOOLBAR_ROOMY_W,
            timing,
            font: track && (chart || timing || matches!(content, LyricsContent::Plain(_))),
            track,
            mode_row: track && lyrics_col_w < LYRICS_TOOLBAR_ONE_ROW_W,
        }
    }

    fn font_in_bar(self) -> bool {
        self.font && !self.compact
    }

    fn font_in_adjust(self) -> bool {
        self.font && self.compact
    }

    fn adjust(self) -> bool {
        self.track
    }

    fn offset_badge(self, offset_ms: i64) -> Option<String> {
        (self.timing && offset_ms != 0).then(|| lyric_offset_label(offset_ms))
    }
}

fn lyric_offset_label(offset_ms: i64) -> String {
    format!("{:+.2}s", offset_ms as f32 / 1000.0)
}

fn lyrics_action(
    id: &'static str,
    p: &RytmThemePalette,
    selected: bool,
    enabled: bool,
) -> Stateful<Div> {
    let accent = rgb(p.accent);
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(5.0))
        .h(px(26.0))
        .px(px(10.0))
        .rounded_full()
        .border_1()
        .border_color(accent.alpha(if selected { 0.45 } else { 0.0 }))
        .bg(accent.alpha(if selected { 0.22 } else { 0.12 }))
        .text_size(px(11.0))
        .font_semibold()
        .whitespace_nowrap()
        .text_color(accent)
        .when(enabled, |el| {
            el.cursor_pointer().hover(move |s| s.bg(accent.alpha(0.28)))
        })
        .when(!enabled, |el| el.opacity(0.4))
}

fn lyrics_repair_actions(
    ids: [&'static str; 2],
    store: &AppStore,
    p: &RytmThemePalette,
    content: LyricsContent<'_>,
    cx: &mut Context<UltraFastApp>,
) -> [AnyElement; 2] {
    let track_id = store.playback.current_track.as_ref().map(|track| &track.id);
    let searching = track_id.is_some() && store.lyrics_loading_for.as_ref() == track_id;
    let ready = !searching && !matches!(content, LyricsContent::NoTrack | LyricsContent::Loading);
    let instrumental = matches!(content, LyricsContent::Instrumental(_));
    let search = lyrics_action(ids[0], p, false, ready)
        .when(ready, |el| {
            el.on_click(cx.listener(|app, _, _, cx| refresh_current_lyrics(app, cx)))
        })
        .child(icon(IconName::RefreshCw).size(px(12.0)))
        .child(if searching {
            store.t("Searching…", "探しています…")
        } else {
            store.t("Search again", "もう一度探す")
        });
    let tip: SharedString = if instrumental {
        store.t(
            "Marked as instrumental. Click to search for lyrics again.",
            "インストに設定中。クリックすると歌詞を探し直します。",
        )
    } else {
        store.t(
            "Mark this track as having no lyrics",
            "この曲を歌詞なしのインストにする",
        )
    }
    .into();
    let mark = lyrics_action(ids[1], p, instrumental, ready)
        .when(ready, |el| {
            el.on_click(cx.listener(move |app, _, _, cx| {
                set_current_track_instrumental(app, !instrumental, cx)
            }))
        })
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child(store.t("Instrumental", "この曲はインスト"));
    [search.into_any_element(), mark.into_any_element()]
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
        fit, lyrics_col_w, ..
    } = layout;
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .min_h_0()
        .p(px(if is_kinetic { 8.0 } else { 14.0 }))
        .map(|view| match fit {
            LyricsFit::Column => view.w(px(lyrics_col_w)).min_w(px(280.0)).flex_none(),
            LyricsFit::Stage => view.flex_1().w_full(),
            LyricsFit::Below { height } => view.flex_none().w_full().h(px(height)),
            LyricsFit::Rest { min_h } => view.flex_1().w_full().min_h(px(min_h)),
        })
        .rounded(px(f32::from(p.radius_large).max(10.0)))
        .border_1()
        .map(|panel| match glass {
            Some(mode) => {
                glass_plate(panel, mode, p, Surface::Card).shadow(glass_bevel(mode).to_vec())
            }
            None => panel
                .border_color(rgb(p.border).alpha(if is_kinetic { 0.35 } else { 0.8 }))
                .bg(rgb(p.panel).alpha(if is_kinetic { 0.42 } else { LYRIC_PANEL_ALPHA })),
        })
        .child(toolbar)
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .when(glass.is_some() && !is_kinetic, |body| {
                    body.rounded(px(8.0))
                        .bg(rgb(p.panel).alpha(LYRIC_PANEL_ALPHA))
                })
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
        fit,
        lyrics_col_w,
        lyrics_col_h,
        has_track,
        primary,
        secondary,
        luminous,
    } = layout;
    let p = active_palette(app);
    let store = &app.store;
    let track_id = store.playback.current_track.as_ref().map(|track| &track.id);
    let content = current_lyrics_content(store);
    let timed = content.timed();
    let mode = stage_mode(store, content);
    let chart_mode = mode == LyricsDisplayMode::ChordChart;
    let is_kinetic = mode == LyricsDisplayMode::Kinetic && timed.is_some();
    let full_bleed = fit == LyricsFit::Stage && is_kinetic;
    let clock_ms = lyric_clock_ms(store);
    let active = timed.and_then(|bundle| active_line(bundle, clock_ms));
    let reduce_motion = cx.reduce_motion();
    let scroll_entity = window.use_state(cx, |_, _| LyricScroll::new(reduce_motion));
    let (manual_at, offset_flash_at, row_flash, adjust_open, scroll_handle) =
        scroll_entity.update(cx, |scroll, inner_cx| {
            scroll.reset_for_track(track_id, reduce_motion);
            if mode == LyricsDisplayMode::Calm {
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

    let manual_paused = scrolled_by_hand(&manual_at);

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

    let plan = LyricsToolbarPlan::new(content, mode, lyrics_col_w);
    let source_bundle = match content {
        LyricsContent::Timed(bundle) | LyricsContent::Plain(bundle) if !chart_mode => Some(bundle),
        _ => None,
    };
    let chart_pill = chart_mode
        .then(|| chord_chart::summary_pill(store, &p, plan.compact))
        .flatten();
    let source_pill = source_bundle.map(|bundle| {
        let spec = source_pill_spec(store, &p, bundle, timed.is_some());
        let short_source = lyrics_col_w < 390.0;
        let tooltip = match spec.tooltip {
            Some(hint) if short_source => {
                Some(SharedString::from(format!("{} · {hint}", spec.label)))
            }
            Some(hint) => Some(SharedString::from(hint)),
            None if plan.compact => Some(SharedString::from(spec.label.clone())),
            None => None,
        };
        let label = if short_source {
            if timed.is_some() {
                store.t("Sync", "同期")
            } else {
                store.t("Text", "歌詞")
            }
            .to_owned()
        } else {
            spec.label
        };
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
                    .child(label),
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
                    let tip: SharedString = match (ix, chart_mode) {
                        (0, false) => store.t("Decrease lyric size", "歌詞を小さくする"),
                        (_, false) => store.t("Increase lyric size", "歌詞を大きくする"),
                        (0, true) => store.t("Decrease chord size", "コードを小さくする"),
                        (_, true) => store.t("Increase chord size", "コードを大きくする"),
                    }
                    .into();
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
                            app.remember_stage(cx);
                            cx.notify();
                        }))
                        .child(label)
                }),
        );

    let synced_possible = matches!(content, LyricsContent::Timed(_) | LyricsContent::Loading);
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
                    if synced_possible {
                        store.t(
                            "Motion-graphics hero lyrics",
                            "モーショングラフィックス表示",
                        )
                    } else {
                        store.t(
                            "Kinetic lyrics need synced lyrics",
                            "モーション表示には同期歌詞が必要です",
                        )
                    },
                ),
                (
                    LyricsDisplayMode::ChordChart,
                    store.t("Chords", "コード譜"),
                    store.t(
                        "Scrolling chord chart and melody contour",
                        "コード進行とメロディ輪郭の自動スクロール譜",
                    ),
                ),
            ]
            .into_iter()
            .enumerate()
            .map(|(ix, (item_mode, label, tip))| {
                let selected = mode == item_mode;
                let tip: SharedString = tip.into();
                div()
                    .id(("stage-lyrics-mode", ix))
                    .h_full()
                    .px(px(if plan.compact { 6.0 } else { 8.0 }))
                    .when(
                        item_mode == LyricsDisplayMode::Kinetic && !synced_possible,
                        |el| el.opacity(0.45),
                    )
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
                        choose_lyrics_mode(app, item_mode, cx);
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
                store.t("Lyric search and options", "歌詞の再検索と設定")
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
        let repair = adjust_expanded.then(|| {
            lyrics_repair_actions(
                ["stage-lyrics-refresh", "stage-lyrics-instrumental"],
                store,
                &p,
                content,
                cx,
            )
        });
        let adjust_row = repair.map(|repair| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .children(font_in_adjust)
                .when(plan.timing, |row| {
                    row.child(sync_capsule).child(sync_here_btn)
                })
                .children(repair)
        });
        let (modes_in_bar, modes_row) = if plan.mode_row {
            (None, Some(div().flex().child(mode_switch)))
        } else {
            (plan.track.then_some(mode_switch), None)
        };
        let title = if chart_mode {
            store.t("Chords", "コード譜")
        } else {
            store.tr(Text::Lyrics)
        };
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
                                        .child(title),
                                )
                            })
                            .children(source_pill)
                            .children(chart_pill),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(4.0))
                            .children(modes_in_bar)
                            .children(font_in_bar)
                            .children(adjust_toggle)
                            .child(focus_button)
                            .child(queue_button),
                    ),
            )
            .children(modes_row)
            .children(adjust_row)
            .into_any_element()
    };

    if chart_mode {
        let (body, overlay) = chord_chart::render(app, window, cx, layout);
        return lyrics_panel(&p, layout, false, glass_mode(app), toolbar, body, overlay);
    }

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

    let metrics = LyricRowMetrics::new(scale, lyrics_col_w < LYRICS_TOOLBAR_ROOMY_W);
    let painted_list_h = f32::from(scroll_handle.bounds().size.height);
    let list_h = if painted_list_h > 0.0 {
        painted_list_h
    } else {
        match fit {
            LyricsFit::Below { .. } | LyricsFit::Rest { .. } => lyrics_col_h - 30.0,
            LyricsFit::Column | LyricsFit::Stage => 420.0,
        }
    };
    let top_spacer_h = (list_h * LYRIC_FOLLOW_ANCHOR - metrics.half_row_h()).max(0.0);
    let bottom_spacer_h = (list_h * (1.0 - LYRIC_FOLLOW_ANCHOR) - metrics.half_row_h()).max(0.0);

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
        let luminous = Hsla::from(rgb(p.accent));
        let next_index = bundle
            .lines
            .partition_point(|line| line.time_ms <= clock_ms);
        let emphasis = LyricEmphasis::for_palette(&p);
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

                let text_alpha =
                    emphasis.ink_alpha(LyricRowRole::of(index, active, next_index, manual_paused));
                let progress =
                    current_non_empty.then(|| line_sweep_progress(line, next_line_time, clock_ms));
                let count_in = active.is_none()
                    && !reduce_motion
                    && index == next_index
                    && time.saturating_sub(clock_ms) <= 3_000;
                let bar_fill_progress = if count_in {
                    Some(1.0 - time.saturating_sub(clock_ms) as f32 / 3_000.0)
                } else {
                    progress
                };

                let base_row_alpha = if current_non_empty {
                    emphasis.band_alpha
                } else {
                    0.0
                };
                let row_bg_alpha = if let Some((flash_idx, elapsed)) = flash_info {
                    if flash_idx == index {
                        let t = (elapsed / 0.5).clamp(0.0, 1.0);
                        0.28 + (base_row_alpha - 0.28) * t
                    } else {
                        base_row_alpha
                    }
                } else {
                    base_row_alpha
                };

                let highlights = progress.filter(|_| !reduce_motion).map(|progress| {
                    if !line.words.is_empty() {
                        let (text, highlights) = build_word_highlight_runs_with_vocal(
                            &line.words,
                            line.end_ms.or(next_line_time),
                            clock_ms,
                            p.foreground,
                            luminous,
                            p.dark,
                            1.0,
                            0.0,
                        );
                        if text == line.text {
                            return highlights;
                        }
                    }
                    build_line_sweep_highlight_runs_with_vocal(
                        &line.text,
                        progress,
                        p.foreground,
                        luminous,
                        p.dark,
                        1.0,
                        0.0,
                    )
                });
                let main_text = StyledText::new(line.text.clone())
                    .when_some(highlights, StyledText::with_highlights);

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
                    .py(px(metrics.pad_y))
                    .px(px(metrics.pad_x))
                    .rounded(px(10.0))
                    .cursor_pointer()
                    .when(row_bg_alpha > 0.0, |row| {
                        row.bg(gradient(
                            90.0,
                            rgb(p.accent).alpha(row_bg_alpha).into(),
                            rgb(p.accent).alpha(row_bg_alpha * 0.28).into(),
                        ))
                    })
                    .when(!current_non_empty, |row| {
                        row.hover(|s| s.bg(rgb(p.hover).alpha(ROW_HOVER_ALPHA)))
                    })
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
                            .gap(px(metrics.gap))
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(4.0))
                                    .h(px(metrics.line_px))
                                    .rounded(px(2.0))
                                    .overflow_hidden()
                                    .when_some(bar_fill_progress, |bar, prog| {
                                        let bar_luma_boost = if current_non_empty {
                                            0.09 * calm_choreo.calm_vocal / 0.35
                                        } else {
                                            0.0
                                        };
                                        let bar_color = blend_lyric_glow(
                                            p.foreground,
                                            modulate_vocal_glow(luminous, bar_luma_boost, p.dark),
                                            1.0,
                                            1.0,
                                            p.dark,
                                        );
                                        let fill = if reduce_motion { 1.0 } else { prog };
                                        let track_alpha = if current_non_empty {
                                            0.58 + 0.14 * calm_choreo.calm_energy
                                        } else {
                                            0.22
                                        };
                                        bar.bg(bar_color.opacity(track_alpha)).child(
                                            div()
                                                .w_full()
                                                .h(gpui::relative(fill))
                                                .rounded(px(2.0))
                                                .bg(bar_color),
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
                                            .text_size(px(metrics.text_px))
                                            .line_height(px(metrics.line_px))
                                            .font_semibold()
                                            .whitespace_normal()
                                            .text_color(rgb(p.foreground).alpha(text_alpha))
                                            .child(main_text),
                                    )
                                    .when_some(
                                        line.translation.as_ref().filter(|t| !t.trim().is_empty()),
                                        |col, text| {
                                            col.child(
                                                div()
                                                    .whitespace_normal()
                                                    .text_size(px(metrics.sub_text_px))
                                                    .line_height(px(metrics.sub_line_px))
                                                    .text_color(rgb(p.foreground).alpha(
                                                        text_alpha.min(LYRIC_READABLE_ALPHA),
                                                    ))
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
                                    .h(px(metrics.line_px))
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
                .text_color(rgb(p.foreground))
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
        } else if matches!(content, LyricsContent::Instrumental(_)) {
            store.t(
                "This track is instrumental.",
                "この曲はインストゥルメンタルです。",
            )
        } else {
            store.t(
                "Lyrics are unavailable for this track.",
                "この曲の歌詞は見つかりませんでした。",
            )
        };
        let repair = content.lacks_lyrics().then(|| {
            div()
                .flex()
                .flex_wrap()
                .justify_center()
                .gap(px(8.0))
                .children(lyrics_repair_actions(
                    ["stage-lyrics-retry", "stage-lyrics-mark"],
                    store,
                    &p,
                    content,
                    cx,
                ))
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
                .children(repair),
        );
    }

    let resume_sync = manual_paused.then(|| resume_sync_pill(&p, store, manual_at.clone(), cx));

    lyrics_panel(
        &p,
        layout,
        false,
        glass_mode(app),
        toolbar,
        lines.into_any_element(),
        resume_sync,
    )
}

fn resume_sync_pill(
    p: &RytmThemePalette,
    store: &AppStore,
    manual_at: Rc<Cell<Option<Instant>>>,
    cx: &mut Context<UltraFastApp>,
) -> AnyElement {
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
            manual_at.set(None);
            cx.notify();
        }))
        .child(store.t("Resume sync", "同期を再開"))
        .into_any_element()
}

fn follow_lyrics(scroll: &mut LyricScroll, active: Option<usize>, window: &Window, cx: &gpui::App) {
    let now = Instant::now();
    let dt = now.duration_since(scroll.last_step).as_secs_f32();
    scroll.last_step = now;
    scroll.spring.reduce_motion = cx.reduce_motion();

    if scrolled_by_hand(&scroll.manual_at) {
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
                    let revision = queue.revision;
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
                                                            PlaybackCommand::JumpQueue(index, revision),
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
                                                                        .reorder_queue_at(
                                                                            index, target, Some(revision),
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
                                                .on_click(cx.listener(move |app, event: &gpui::ClickEvent, window, cx| {
                                                    if event.click_count() == 1 {
                                                        queue_undo::remove(app, index, revision, window, cx);
                                                    }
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

fn gradient(angle: f32, from: Hsla, to: Hsla) -> Background {
    linear_gradient(
        angle,
        linear_color_stop(from, 0.0),
        linear_color_stop(to, 1.0),
    )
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
    fn lyric_lookup_respects_the_intro_and_explicit_end_times() {
        let bundle = LyricsBundle {
            track_id: String::new(),
            synced: true,
            instrumental: false,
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
            instrumental: false,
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
            instrumental: false,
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

        let instrumental = LyricsBundle::instrumental("t", "user:instrumental");
        let content = LyricsContent::resolve(true, Some(&instrumental));
        assert_eq!(content, LyricsContent::Instrumental(&instrumental));
        assert!(content.lacks_lyrics() && content.timed().is_none());
        assert!(LyricsContent::Missing.lacks_lyrics());
        assert!(!LyricsContent::Loading.lacks_lyrics());
    }

    #[test]
    fn a_track_without_lyrics_opens_on_the_chord_chart_when_sheetsage_is_on() {
        use crate::state::tests::{play, test_store};
        let (_rt, mut store) = test_store();
        play(&mut store, "t");
        let mode = |store: &AppStore| stage_mode(store, current_lyrics_content(store));
        assert_eq!(mode(&store), LyricsDisplayMode::Calm, "still loading");

        store.config.sheetsage.enabled = true;
        assert_eq!(mode(&store), LyricsDisplayMode::Calm, "still loading");
        for bundle in [
            LyricsBundle::instrumental("t", "lrclib"),
            LyricsBundle::empty("t", ""),
        ] {
            store.lyrics = Some(bundle);
            assert_eq!(mode(&store), LyricsDisplayMode::ChordChart);
        }
        store.lyrics = Some(lyric_bundle("t", true, &["la"], None));
        assert_eq!(mode(&store), LyricsDisplayMode::Calm);

        store.lyrics = Some(LyricsBundle::instrumental("t", "lrclib"));
        store.config.sheetsage.enabled = false;
        assert_eq!(mode(&store), LyricsDisplayMode::Calm);
    }

    #[test]
    fn lyrics_toolbar_hides_timing_controls_for_untimed_lyrics() {
        use LyricsDisplayMode::{Calm, ChordChart};
        let timed = lyric_bundle("t", true, &["la"], None);
        let plain = lyric_bundle("t", false, &["la"], None);
        let instrumental = LyricsBundle::instrumental("t", "lrclib");
        for content in [LyricsContent::Timed(&timed), LyricsContent::Loading] {
            let plan = LyricsToolbarPlan::new(content, Calm, 720.0);
            assert!(plan.timing && plan.adjust() && plan.track, "{content:?}");
        }

        let plain_wide = LyricsToolbarPlan::new(LyricsContent::Plain(&plain), Calm, 720.0);
        assert!(!plain_wide.timing && plain_wide.font_in_bar() && plain_wide.adjust());
        assert_eq!(plain_wide.offset_badge(300), None);
        let plain_narrow = LyricsToolbarPlan::new(LyricsContent::Plain(&plain), Calm, 377.0);
        assert!(!plain_narrow.timing && plain_narrow.font_in_adjust() && plain_narrow.adjust());

        for content in [
            LyricsContent::Missing,
            LyricsContent::Instrumental(&instrumental),
        ] {
            for width in [300.0, 720.0] {
                let plan = LyricsToolbarPlan::new(content, Calm, width);
                assert!(plan.track && plan.adjust(), "{content:?} at {width}");
                assert!(!plan.timing && !plan.font_in_bar() && !plan.font_in_adjust());
            }
        }
        for mode in [Calm, ChordChart] {
            let plan = LyricsToolbarPlan::new(LyricsContent::NoTrack, mode, 300.0);
            assert!(!plan.track && !plan.adjust() && !plan.mode_row);
            assert!(!plan.timing && !plan.font_in_bar() && !plan.font_in_adjust());
        }

        for content in [
            LyricsContent::Timed(&timed),
            LyricsContent::Loading,
            LyricsContent::Missing,
            LyricsContent::Instrumental(&instrumental),
        ] {
            let plan = LyricsToolbarPlan::new(content, ChordChart, 720.0);
            assert!(
                plan.track && plan.font_in_bar() && plan.adjust(),
                "{content:?}"
            );
            assert!(!plan.timing, "{content:?}");
            assert_eq!(plan.offset_badge(300), None);
        }
    }

    #[test]
    fn narrow_lyrics_toolbar_folds_font_size_and_sync_into_adjust() {
        let timed = lyric_bundle("t", true, &["la"], None);
        let plan_at = |width| {
            LyricsToolbarPlan::new(LyricsContent::Timed(&timed), LyricsDisplayMode::Calm, width)
        };
        for width in [300.0, 377.0, 459.0] {
            let plan = plan_at(width);
            assert!(plan.adjust() && plan.font_in_adjust(), "{width}");
            assert!(!plan.font_in_bar(), "{width}");
        }
        for width in [460.0, 720.0, 1_680.0] {
            let plan = plan_at(width);
            assert!(plan.adjust() && plan.font_in_bar(), "{width}");
            assert!(!plan.font_in_adjust(), "{width}");
        }
        for (width, own_row) in [(300.0, true), (389.0, true), (390.0, false), (720.0, false)] {
            assert_eq!(plan_at(width).mode_row, own_row, "{width}");
        }

        let plan = plan_at(377.0);
        assert_eq!(plan.offset_badge(0), None);
        assert_eq!(plan.offset_badge(300).as_deref(), Some("+0.30s"));
        assert_eq!(plan.offset_badge(-40).as_deref(), Some("-0.04s"));
    }

    #[test]
    fn a_lyrics_search_answer_only_updates_the_track_it_asked_about() {
        use crate::state::tests::{play, test_store};
        let (_rt, mut store) = test_store();
        play(&mut store, "now");
        let kept = lyric_bundle("now", false, &[], None);
        let found = lyric_bundle("now", true, &["la"], None);
        store.lyrics = Some(kept.clone());

        let first = begin_lyrics_request(&mut store, "now");
        let second = begin_lyrics_request(&mut store, "now");
        finish_lyrics_request(&mut store, "now", first, Some(found.clone()));
        assert_eq!(
            store.lyrics.as_ref(),
            Some(&kept),
            "a newer request is pending"
        );
        assert_eq!(store.lyrics_loading_for.as_deref(), Some("now"));
        finish_lyrics_request(&mut store, "now", second, None);
        assert_eq!(store.lyrics.as_ref(), Some(&kept));
        assert_eq!(store.lyrics_loading_for, None);

        let request = begin_lyrics_request(&mut store, "now");
        finish_lyrics_request(&mut store, "now", request, Some(found.clone()));
        assert_eq!(store.lyrics.as_ref(), Some(&found));

        let request = begin_lyrics_request(&mut store, "now");
        play(&mut store, "next");
        finish_lyrics_request(&mut store, "now", request, Some(found));
        assert_eq!(store.lyrics, None);
    }

    #[test]
    fn a_lyrics_event_or_new_media_outdates_the_pending_answer() {
        use crate::state::tests::{play, test_store};
        let (_rt, mut store) = test_store();
        play(&mut store, "now");
        let searched = lyric_bundle("now", true, &["la"], None);
        let marked = LyricsBundle::instrumental("now", "user:instrumental");

        let load = begin_lyrics_request(&mut store, "now");
        let elsewhere = lyric_bundle("other", true, &["la"], None);
        store.apply_ws_event(rytm_core::WsEvent::LyricsUpdated(elsewhere));
        finish_lyrics_request(&mut store, "now", load, Some(searched.clone()));
        assert_eq!(
            store.lyrics.as_ref(),
            Some(&searched),
            "another track's event"
        );

        let refresh = begin_lyrics_request(&mut store, "now");
        store.apply_ws_event(rytm_core::WsEvent::LyricsUpdated(marked.clone()));
        assert_eq!(
            store.lyrics_loading_for, None,
            "the event answers the search"
        );
        finish_lyrics_request(&mut store, "now", refresh, Some(searched.clone()));
        assert_eq!(store.lyrics.as_ref(), Some(&marked));

        let load = begin_lyrics_request(&mut store, "now");
        let mut snapshot = store.playback.clone();
        snapshot.audio_media_id = Some("another-stream".into());
        store.set_playback(snapshot);
        assert_eq!(store.lyrics_loading_for, None, "the new media asks again");
        finish_lyrics_request(&mut store, "now", load, Some(searched));
        assert_eq!(store.lyrics, None);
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
            instrumental: false,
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

        let with_early_end = LyricLine {
            end_ms: Some(11_000),
            ..line.clone()
        };
        assert_eq!(
            line_sweep_progress(&with_early_end, Some(20_000), 10_900),
            1.0
        );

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
    }

    #[test]
    fn song_arc_pins_and_bpm_section_label_format_and_deduplicate() {
        let (empty, _) = song_arc_bpm_section_label(None, &WaveformFrameSample::default(), 0, true);
        assert!(empty.is_empty());
        let update = rytm_core::WaveformUpdate {
            track_id: "track-arc".to_owned(),
            playback_epoch: None,
            map: rytm_core::TrackWaveformMap {
                version: rytm_core::WAVEFORM_VERSION,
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
        assert_eq!(
            pins,
            [45_000, 120_000].map(|start_ms| SongArcPin {
                start_ms,
                kind: WaveformSectionKind::Chorus,
            }),
        );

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
    fn song_arc_bars_follow_weighted_height_and_stop_at_coverage() {
        let wf = IndexedWaveform::from_update(rytm_core::WaveformUpdate {
            track_id: "song-arc".into(),
            playback_epoch: None,
            map: rytm_core::TrackWaveformMap {
                duration_ms: 404,
                covered_ms: 200,
                bin_width_ms: 100,
                peaks: vec![0, 255],
                ..Default::default()
            },
        });
        let edge = sample_arc_bar(&wf, 0, 4, 404);
        assert!(edge.covered);
        assert!((edge.peak - (1.0_f32 / 101.0).sqrt()).abs() < 1e-6);
        assert!(sample_arc_bar(&wf, 1, 4, 404).covered);
        assert!(!sample_arc_bar(&wf, 2, 4, 404).covered);
    }

    #[test]
    fn lyric_word_cursor_tracks_exact_starts_and_leaves_gaps_clear() {
        let words = [
            LyricWord {
                start_ms: 1_000,
                end_ms: Some(1_500),
                text: "歌い".to_owned(),
            },
            LyricWord {
                start_ms: 2_000,
                end_ms: Some(2_500),
                text: "出す".to_owned(),
            },
        ];
        for (clock, expected) in [
            (999, None),
            (1_000, Some("歌い")),
            (1_499, Some("歌い")),
            (1_500, None),
            (1_999, None),
            (2_000, Some("出す")),
            (2_499, Some("出す")),
            (2_500, None),
        ] {
            let (text, runs) = build_word_highlight_runs_with_vocal(
                &words,
                Some(2_500),
                clock,
                0xffffff,
                rgb(0xe5a94c).into(),
                true,
                1.0,
                0.0,
            );
            assert_eq!(text, "歌い出す");
            let cursor: Vec<_> = runs
                .iter()
                .filter(|(_, style)| style.underline.is_some())
                .map(|(range, _)| &text[range.clone()])
                .collect();
            assert_eq!(cursor, expected.into_iter().collect::<Vec<_>>(), "{clock}");
        }
    }

    #[test]
    fn lyric_row_emphasis_follows_line_starts_and_releases_at_an_explicit_end() {
        let mut bundle = lyric_bundle("t", true, &["最初", "次", "最後"], None);
        bundle.lines[1].end_ms = Some(1_800);
        let emphasis = LyricEmphasis::for_palette(&crate::theme::THEME_REGISTRY[0]);
        let row_alpha =
            |index, active, next| emphasis.ink_alpha(LyricRowRole::of(index, active, next, false));
        for (clock, expected) in [
            (999, Some(0)),
            (1_000, Some(1)),
            (1_799, Some(1)),
            (1_800, None),
            (1_999, None),
            (2_000, Some(2)),
        ] {
            let active = active_line(&bundle, clock);
            let next = bundle.lines.partition_point(|line| line.time_ms <= clock);
            let strongest =
                (0..bundle.lines.len()).find(|&index| row_alpha(index, active, next) == 1.0);
            assert_eq!(strongest, expected, "{clock}");
            if expected.is_none() {
                assert!(row_alpha(next, active, next) > row_alpha(next - 1, active, next));
            }
        }
    }

    #[test]
    fn lyric_sweep_cursor_moves_to_the_next_glyph_at_the_boundary() {
        let text = "春夏秋";
        let boundary = 1.0 / 4.5;
        for (progress, expected) in [
            (0.0, Some("春")),
            (boundary - 0.001, Some("春")),
            (boundary, Some("夏")),
            (boundary + 0.001, Some("夏")),
            (1.0, None),
        ] {
            let runs =
                build_line_sweep_highlight_runs(text, progress, 0xffffff, gpui::white(), true);
            let cursor = runs
                .iter()
                .find(|(_, style)| style.underline.is_some())
                .map(|(range, _)| &text[range.clone()]);
            assert_eq!(cursor, expected);
        }
    }

    #[test]
    fn lyric_colors_stay_readable_on_standard_and_glass_surfaces() {
        let luminance = |color: gpui::Rgba| {
            let linear = |v: f32| {
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
        };
        let contrast = |background: gpui::Rgba, foreground: gpui::Rgba| {
            let a = luminance(background);
            let b = luminance(background.blend(foreground));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        for theme in crate::theme::THEME_REGISTRY {
            for mode in [GlassMode::Off, GlassMode::Clear, GlassMode::Dark] {
                let config = rytm_core::AppConfig {
                    theme: theme.id.to_owned(),
                    glass_mode: mode,
                    ..Default::default()
                };
                let palette = RytmThemePalette::resolve(&config, None);
                let emphasis = LyricEmphasis::for_palette(&palette);
                let adverse = rgb(if palette.dark { 0xffffff } else { 0x000000 });
                let cover = rgb(if palette.dark { 0x000000 } else { 0xffffff });
                let panel = adverse.blend(rgb(palette.panel).alpha(LYRIC_PANEL_ALPHA));
                let surfaces = [
                    panel,
                    panel.blend(rgb(palette.accent).alpha(emphasis.band_alpha)),
                    panel.blend(rgb(palette.hover).alpha(ROW_HOVER_ALPHA)),
                    rgb(palette.canvas),
                    rgb(palette.well),
                ];
                for surface in surfaces {
                    let plain = rgb(palette.foreground);
                    let ratio = contrast(surface, plain);
                    assert!(
                        ratio >= 7.0,
                        "{} {mode:?} {surface:?}: {ratio:.2}",
                        theme.id
                    );
                    for index in [0, 3, 4, 5, 10] {
                        let role = LyricRowRole::of(index, Some(4), 5, false);
                        let ink = plain.alpha(emphasis.ink_alpha(role));
                        assert!(contrast(surface, ink) >= 4.5, "{} {mode:?}", theme.id);
                    }
                    for cover in [
                        cover,
                        rgb(palette.accent),
                        rgb(0xff0000),
                        rgb(0x00ff00),
                        rgb(0x0000ff),
                        rgb(0xff00ff),
                        rgb(0xffff00),
                        rgb(0x00ffff),
                    ] {
                        for progress in [0.0, 0.15, 0.37, 0.52, 0.76, 0.95, 1.0] {
                            let runs = build_line_sweep_highlight_runs_with_vocal(
                                "星が降る夜に君と歌う",
                                progress,
                                palette.foreground,
                                cover.into(),
                                palette.dark,
                                1.6,
                                0.0,
                            );
                            for (_, style) in runs {
                                let ink = gpui::Rgba::from(style.color.unwrap());
                                assert!(contrast(surface, ink) >= 4.5, "{} {mode:?}", theme.id);
                                if let Some(cursor) = style.underline.and_then(|style| style.color)
                                {
                                    assert!(
                                        contrast(surface, cursor.into()) >= 3.0,
                                        "{} {mode:?}",
                                        theme.id,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
