use std::{cell::Cell, f32::consts::TAU, rc::Rc, time::Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Background, Bounds, Context, Hsla, InteractiveElement, IntoElement, ObjectFit,
    ParentElement, PathBuilder, Pixels, Point, Render, ScrollHandle, StatefulInteractiveElement,
    Styled, StyledImage, WeakEntity, Window, canvas, div, fill, img, linear_color_stop,
    linear_gradient, point, px, rgb, size, svg,
};
use gpui_component::{
    ActiveTheme, Disableable, Sizable, StyledExt,
    button::{Button, ButtonVariants},
};
use rytm_core::{AppAxis, LyricsBundle, PlaybackStatus, Track};
use rytm_server::PlayRequest;

use crate::{
    app::{ControlAction, UltraFastApp},
    components::loading,
    i18n::Text,
    icons::{IconName, icon},
    state::{PlaybackCommand, VisualizerMode},
    theme::RytmThemePalette,
};

const COVER_SIZE: f32 = 280.0;
const TRASH2: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18M19 6v14a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V6m3 0V4a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v2m-6 4v7m4-7v7"/></svg>"#;

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let track = app.store.playback.current_track.clone();
    load_lyrics(app, track.as_ref(), cx);
    let p = active_palette(app);
    let art = track
        .as_ref()
        .and_then(|track| crate::http_client::image_url(&track.thumbnail_url));
    let art_palette = &app.store.playback.palette;
    let primary = art_color(&art_palette.ambient_primary, p.accent);
    let secondary = art_color(&art_palette.ambient_secondary, p.secondary_accent);
    let luminous = art_color(&art_palette.accent_luminous, p.accent);
    let sidebar = if app.store.focus_mode || app.store.fullscreen {
        0.0
    } else {
        174.0
    };
    let width = f32::from(window.viewport_size().width) - sidebar;
    let stacked = width < 740.0;
    let inline_queue = width >= 1080.0;
    let lyrics = render_lyrics(app, window, cx, stacked, track.is_some());
    let track_panel = render_track(app, window, cx, track, luminous, stacked);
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
    let main = div()
        .flex()
        .gap_4()
        .min_h_0()
        .min_w_0()
        .when(stacked, |view| view.flex_col().flex_none())
        .when(!stacked && queue_panel.is_some() && !inline_queue, |view| {
            view.h_full().min_h(px(420.0)).flex_none()
        })
        .when(
            !stacked && (inline_queue || queue_panel.is_none()),
            |view| view.flex_1(),
        )
        .child(track_panel)
        .child(lyrics);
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
                .p_4()
                .flex()
                .gap_4()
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

fn render_track(
    app: &UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
    track: Option<Track>,
    luminous: Hsla,
    stacked: bool,
) -> AnyElement {
    let p = active_palette(app);
    let store = &app.store;
    let art = track
        .as_ref()
        .and_then(|track| crate::http_client::image_url(&track.thumbnail_url));
    let title = track.as_ref().map_or_else(
        || store.tr(Text::NothingPlaying).to_owned(),
        |track| track.title.clone(),
    );
    let artist = track.as_ref().map(|track| track.artist.clone());
    let album = track
        .as_ref()
        .and_then(|track| track.album.clone())
        .filter(|album| !album.is_empty());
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
    let cover = div()
        .relative()
        .flex_none()
        .w_full()
        .max_w(px(COVER_SIZE))
        .aspect_square()
        .rounded(px(12.0))
        .border_1()
        .border_color(luminous.opacity(0.28))
        .shadow_lg()
        .overflow_hidden()
        .bg(rgb(p.well))
        .flex()
        .items_center()
        .justify_center()
        .child(div().text_xl().text_color(rgb(p.muted_text)).child("♪"))
        .when_some(art, |cover, url| {
            cover.child(
                img(url)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover),
            )
        });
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
    div()
        .id("stage-track")
        .flex()
        .flex_col()
        .min_h_0()
        .gap_3()
        .when(stacked, |view| view.w_full().flex_none().items_center())
        .when(!stacked, |view| {
            view.w(px(COVER_SIZE))
                .flex_none()
                .overflow_y_scroll()
                .pb_2()
        })
        .child(cover)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .w_full()
                .max_w(px(COVER_SIZE))
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_lg()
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
                            .text_sm()
                            .text_color(rgb(p.secondary_text))
                            .truncate()
                            .child(artist),
                    )
                })
                .when_some(album, |view, album| {
                    view.child(
                        div()
                            .self_start()
                            .max_w_full()
                            .truncate()
                            .rounded_full()
                            .bg(rgb(p.panel))
                            .text_color(rgb(p.secondary_text))
                            .text_xs()
                            .px_2()
                            .py_1()
                            .child(album),
                    )
                })
                .child(loop_controls(app, cx))
                .child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(122.0))
                        .rounded(px(9.0))
                        .overflow_hidden()
                        .border_1()
                        .border_color(rgb(p.border))
                        .bg(rgb(p.well).alpha(0.8))
                        .child(visualizer),
                )
                .child(div().flex().flex_wrap().gap_1().children(modes)),
        )
        .into_any_element()
}

fn loop_controls(app: &UltraFastApp, cx: &Context<UltraFastApp>) -> impl IntoElement + use<> {
    let store = &app.store;
    let p = active_palette(app);
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(p.secondary_text))
                        .child(store.t("A-B Loop", "A-B リピート")),
                )
                .when_some(store.ab_a_ms, |view, a| {
                    view.child(div().text_xs().text_color(rgb(p.accent)).child(
                        match store.ab_b_ms {
                            Some(b) => format!("{}  →  {}", timestamp(a), timestamp(b)),
                            None => format!("{}  →  …", timestamp(a)),
                        },
                    ))
                }),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_1()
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
}

#[derive(Clone, Default)]
struct LyricScroll {
    handle: ScrollHandle,
    manual_at: Rc<Cell<Option<Instant>>>,
    track_id: Option<String>,
}

fn render_lyrics(
    app: &UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
    stacked: bool,
    has_track: bool,
) -> AnyElement {
    let p = active_palette(app);
    let store = &app.store;
    let track_id = store.playback.current_track.as_ref().map(|track| &track.id);
    let bundle = store
        .lyrics
        .as_ref()
        .filter(|bundle| Some(&bundle.track_id) == track_id);
    let timed = bundle.filter(|bundle| bundle.synced && !bundle.lines.is_empty());
    let active = timed.and_then(|bundle| {
        active_line(
            bundle,
            store
                .lyrics_offset
                .adjusted_position(store.playback_position_ms()),
        )
    });
    let scroll = window.use_state(cx, |_, _| LyricScroll::default());
    let scroll = scroll.update(cx, |scroll, _| {
        if track_id != scroll.track_id.as_ref() {
            *scroll = LyricScroll {
                track_id: track_id.cloned(),
                ..Default::default()
            };
        }
        scroll.clone()
    });
    follow_lyrics(&scroll, active, window, cx);

    let tag = |text: String| {
        div()
            .flex_none()
            .rounded_full()
            .px_2()
            .py_1()
            .text_xs()
            .bg(rgb(p.well))
            .text_color(rgb(p.secondary_text))
            .child(text)
    };
    let offset = store.lyrics_offset.offset_ms as f32 / 1000.0;
    let toolbar = div()
        .id("stage-lyrics-toolbar")
        .flex()
        .flex_none()
        .items_center()
        .gap_1()
        .overflow_x_scroll()
        .pb_2()
        .child(
            div()
                .flex_none()
                .mr_2()
                .font_semibold()
                .text_sm()
                .child(store.tr(Text::Lyrics)),
        )
        .when(
            bundle.is_some_and(|bundle| {
                bundle
                    .plain
                    .as_ref()
                    .is_some_and(|text| !text.trim().is_empty())
                    || !bundle.lines.is_empty()
            }),
            |bar| {
                bar.child(tag(if timed.is_some() {
                    store.t("Synced Lyrics", "同期歌詞")
                } else {
                    store.t("Plain Lyrics", "プレーン歌詞")
                }
                .to_owned()))
            },
        )
        .children([("A-", -0.1), ("A+", 0.1)].into_iter().enumerate().map(
            |(ix, (label, delta))| {
                pill(("stage-font", ix), label, false)
                    .accessibility_label(if ix == 0 {
                        store.t("Decrease lyric size", "歌詞を小さくする")
                    } else {
                        store.t("Increase lyric size", "歌詞を大きくする")
                    })
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.store.lyrics_font_scale =
                            (app.store.lyrics_font_scale + delta).clamp(0.75, 1.75);
                        cx.notify();
                    }))
            },
        ))
        .children(
            [("-0.25s", -250), ("+0.25s", 250)]
                .into_iter()
                .enumerate()
                .map(|(ix, (label, delta))| {
                    pill(("stage-offset", ix), label, false)
                        .disabled(timed.is_none())
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.store.lyrics_offset.media_id = app
                                .store
                                .playback
                                .current_track
                                .as_ref()
                                .map(|track| track.id.clone());
                            app.store.lyrics_offset.offset_ms =
                                (app.store.lyrics_offset.offset_ms + delta).clamp(-30_000, 30_000);
                            cx.notify();
                        }))
                }),
        )
        .when(timed.is_some(), |bar| {
            bar.child(tag(format!("{offset:+.2}s")))
        })
        .child(
            pill(
                "stage-focus",
                store.t("Focus Mode", "集中モード"),
                store.focus_mode,
            )
            .on_click(cx.listener(|app, _, _, cx| {
                app.store.focus_mode = !app.store.focus_mode;
                cx.notify();
            })),
        )
        .child(
            pill(
                "stage-queue-toggle",
                store.tr(Text::Queue),
                store.stage_queue_open,
            )
            .on_click(cx.listener(|app, _, _, cx| {
                app.store.stage_queue_open = !app.store.stage_queue_open;
                cx.notify();
            })),
        )
        .when_some(
            bundle
                .map(|bundle| bundle.source.as_str())
                .filter(|source| !source.is_empty() && *source != "none"),
            |bar, source| {
                bar.child(tag(if source.eq_ignore_ascii_case("lrclib") {
                    "LRCLIB".to_owned()
                } else {
                    source.to_owned()
                }))
            },
        );
    let scale = store.lyrics_font_scale;
    let mut lines = div()
        .id("stage-lyric-lines")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .gap_2()
        .overflow_y_scroll()
        .track_scroll(&scroll.handle)
        .on_scroll(move |_, _, _| scroll.manual_at.set(Some(Instant::now())));
    if let Some(bundle) = timed {
        lines = lines.children(bundle.lines.iter().enumerate().map(|(index, line)| {
            let current = Some(index) == active;
            let time = line.time_ms;
            div().flex_none().child(
                Button::new(("stage-lyric", index))
                    .ghost()
                    .w_full()
                    .h_auto()
                    .py_3()
                    .px_3()
                    .when(current, |row| {
                        row.bg(rgb(p.accent).alpha(0.11))
                            .border_1()
                            .border_color(rgb(p.accent).alpha(0.30))
                            .shadow_sm()
                    })
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.playback(PlaybackCommand::Seek(time), cx)
                    }))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_start()
                            .gap_3()
                            .whitespace_normal()
                            .text_left()
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(38.0))
                                    .pt_1()
                                    .text_xs()
                                    .text_color(rgb(p.muted_text))
                                    .child(timestamp(time)),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .line_height(px(29.0 * scale))
                                    .text_size(px(if current { 23.0 } else { 20.0 } * scale))
                                    .font_semibold()
                                    .text_color(rgb(if current {
                                        p.accent
                                    } else {
                                        p.secondary_text
                                    }))
                                    .child(line.text.clone())
                                    .when_some(line.translation.as_ref(), |view, text| {
                                        view.child(
                                            div()
                                                .text_size(px(14.0 * scale))
                                                .text_color(rgb(p.muted_text))
                                                .child(text.clone()),
                                        )
                                    }),
                            ),
                    ),
            )
        }));
    } else if let Some(plain) = bundle.and_then(plain_lyrics) {
        lines = lines.child(
            div()
                .flex_none()
                .px_3()
                .py_2()
                .whitespace_normal()
                .text_size(px(20.0 * scale))
                .line_height(px(31.0 * scale))
                .child(plain),
        );
    } else if has_track && bundle.is_none() {
        let phase = store.anim_phase;
        let is_ja = store.t("", "1") == "1";
        let sub = loading::rotating_message(
            phase,
            is_ja,
            &[
                ("Searching synced lyrics & translations…", "同期歌詞と翻訳を探しています…"),
                ("Aligning lyrics timing with audio…", "曲に合わせて歌詞をシンク中…"),
            ],
        );
        lines = lines.child(
            div()
                .flex_1()
                .min_h(px(120.0))
                .flex()
                .flex_col()
                .justify_center()
                .gap_3()
                .px_4()
                .child(loading::loading_stage_card(
                    phase,
                    &p,
                    store.t("Syncing Lyrics Stage", "歌詞ステージを準備中"),
                    sub,
                ))
                .children([190.0_f32, 240.0, 165.0, 220.0].into_iter().enumerate().map(
                    |(idx, w)| {
                        loading::shimmer_rect(
                            phase,
                            idx as f32 * 0.45,
                            p.well,
                            p.accent,
                            Some(w),
                            16.0,
                            6.0,
                        )
                    },
                )),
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
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .p_3()
        .when(stacked, |view| view.flex_none().h(px(430.0)))
        .rounded(px(f32::from(p.radius_large)))
        .border_1()
        .border_color(rgb(p.border))
        .bg(rgb(p.panel).alpha(0.84))
        .child(toolbar)
        .child(lines)
        .into_any_element()
}

fn follow_lyrics(scroll: &LyricScroll, active: Option<usize>, window: &Window, cx: &gpui::App) {
    if scroll
        .manual_at
        .get()
        .is_some_and(|at| at.elapsed().as_secs_f32() < 3.0)
    {
        return;
    }
    let Some(index) = active else { return };
    let viewport = scroll.handle.bounds();
    let Some(line) = scroll.handle.bounds_for_item(index) else {
        scroll.handle.scroll_to_item(index);
        window.request_animation_frame();
        return;
    };
    let current = scroll.handle.offset();
    let target = (viewport.top() + viewport.size.height * 0.38 - line.center().y)
        .clamp(-scroll.handle.max_offset().y, px(0.0));
    let distance = target - current.y;
    if distance.abs() > px(0.6) {
        let next = if cx.reduce_motion() {
            target
        } else {
            current.y + distance * 0.28
        };
        scroll.handle.set_offset(point(current.x, next));
        window.request_animation_frame();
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
    let queue = &app.store.playback.queue;
    div()
        .id("stage-queue-list")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .gap_1()
        .overflow_y_scroll()
        .when(queue.items.is_empty(), |list| {
            list.child(
                div().p_3().text_sm().text_color(rgb(p.muted_text)).child(
                    app.store
                        .t("The queue is empty.", "キューに曲がありません。"),
                ),
            )
        })
        .children(queue.items.iter().enumerate().map(|(index, track)| {
            let current = queue.current_index == Some(index);
            let art = crate::http_client::image_url(&track.thumbnail_url);
            let track = track.clone();
            let play_label = format!("{} {}", app.store.tr(Text::Play), track.title);
            let move_up = app.store.t("Move up", "上へ移動");
            let move_down = app.store.t("Move down", "下へ移動");
            let remove = app.store.t("Remove from queue", "キューから削除");
            div()
                .flex()
                .flex_none()
                .min_w_0()
                .items_center()
                .gap_1()
                .p_1()
                .rounded(px(8.0))
                .border_1()
                .border_color(
                    rgb(if current { p.accent } else { p.border }).alpha(if current {
                        0.44
                    } else {
                        0.55
                    }),
                )
                .bg(
                    rgb(if current { p.accent } else { p.elevated }).alpha(if current {
                        0.13
                    } else {
                        0.72
                    }),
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
                                                img(art).size_full().object_fit(ObjectFit::Cover),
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
                                                .text_color(rgb(p.muted_text))
                                                .child(track.artist.clone()),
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
                                move |backend| async move { backend.play(request).await },
                                |_, _, _| {},
                                cx,
                            );
                        })),
                )
                .children(
                    [
                        (index.checked_sub(1), IconName::ChevronUp, move_up),
                        (
                            (index + 1 < queue.items.len()).then_some(index + 1),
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
                                        backend.reorder_queue(index, target).await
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
                )
        }))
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        let animate = playing && !cx.reduce_motion() && mode != VisualizerMode::Off;
        if animate {
            self.frame.approach(target, 1.0 - (-dt * 32.0).exp());
            window.request_animation_frame();
        } else {
            self.frame = target;
        }
        let spectrum = self.frame;
        let phase = if cx.reduce_motion() { 0.0 } else { time };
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
                    let y =
                        (x * TAU).sin() * (x * std::f32::consts::PI).sin() * (0.012 + bass * 0.028);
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
    let playback = &app.store.playback;
    let art = (playback.current_track.is_some() || playback.current_video.is_some())
        .then_some(&playback.palette);
    RytmThemePalette::resolve(&app.store.config, art)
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
                })
                .collect(),
            plain: None,
        };
        assert_eq!(active_line(&bundle, 999), None);
        assert_eq!(active_line(&bundle, 1000), Some(0));
        assert_eq!(active_line(&bundle, 1300), None);
        assert_eq!(active_line(&bundle, 1400), Some(1));
    }
}
