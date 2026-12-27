use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, ObjectFit, ParentElement,
    StatefulInteractiveElement, Styled, StyledImage, Window, div, img, prelude::FluentBuilder as _,
    px, rgb,
};
use gpui_component::tooltip::Tooltip;
use rytm_core::{AppAxis, MusicChartsData, PopularMix, Track};
use rytm_server::{BackendResult, EnqueueRequest, PlayRequest, RytmBackend};

use crate::{
    app::UltraFastApp,
    components::{
        loading, names,
        page::{PageFrame, PageHeader, page_button, space},
        parts::{
            LENGTH, ROW, ROW_COVER, ROW_TOOL, caption, card, chip, corners, heading, main_button,
            picture, play_disc, row, rows, segment, segments,
        },
        track_menu::{TrackPlace, queue_track, track_menu_button, with_track_menu},
    },
    http_client::sized_cover_url,
    i18n::Text,
    icons::{IconName, icon},
    navigation,
    theme::RytmThemePalette,
};

use super::{
    catalog::subtitle, discover::mood_name, facts::song_count, home::queueing::QueueAction,
};

const COUNTRIES: &[(&str, &str, &str)] = &[
    ("JP", "JP · Japan", "JP · 日本"),
    ("US", "US · United States", "US · アメリカ"),
    ("GB", "GB · United Kingdom", "GB · イギリス"),
    ("KR", "KR · South Korea", "KR · 韓国"),
    ("GLOBAL", "GLOBAL", "GLOBAL"),
];

/// From this width on the countries stand next to each other in one piece.
const COUNTRIES_IN_ONE_PIECE: f32 = 520.0;
/// A place on the chart needs this much for its song, its length and what can be done with it.
const CHART_COLUMN: f32 = 440.0;
const MIX_CARD: f32 = 176.0;

fn chart_columns(frame: &PageFrame) -> usize {
    let columns = (frame.column + space::XXXL) / (CHART_COLUMN + space::XXXL);
    (columns as usize).clamp(1, 3)
}

fn chart_column_ranges(len: usize, columns: usize) -> Vec<std::ops::Range<usize>> {
    if len == 0 || columns == 0 {
        return Vec::new();
    }
    let cols = columns.min(len);
    let per_col = len.div_ceil(cols);
    (0..cols)
        .filter_map(|col| {
            let start = col * per_col;
            (start < len).then(|| start..(start + per_col).min(len))
        })
        .collect()
}

fn current_palette(app: &UltraFastApp) -> RytmThemePalette {
    app.active_palette()
}

fn format_duration(ms: u64) -> String {
    if ms == 0 {
        return "--:--".to_string();
    }
    let total = ms / 1000;
    format!("{}:{:02}", total / 60, total % 60)
}

static EXPLORE_REQUEST_GEN: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq, Eq)]
struct ExploreFilterSnapshot {
    country: String,
    genre: Option<String>,
    genre_params: Option<String>,
}

fn is_explore_response_current(
    request_gen: u64,
    latest_gen: u64,
    snapshot: &ExploreFilterSnapshot,
    active: &ExploreFilterSnapshot,
) -> bool {
    request_gen == latest_gen && snapshot == active
}

fn fetch_explore(app: &mut UltraFastApp, cx: &mut Context<UltraFastApp>) {
    app.store.explore_loading = true;
    let remote = app.store.remote_context();
    let request_gen = EXPLORE_REQUEST_GEN
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1);
    let country = app.store.explore_country.clone();
    let genre = app.store.explore_genre.clone();
    let genre_params = app.store.explore_genre_params.clone();
    let snapshot = ExploreFilterSnapshot {
        country: country.clone(),
        genre: genre.clone(),
        genre_params: genre_params.clone(),
    };

    app.run_backend(
        move |backend| async move {
            let charts_res = if let Some(g) = genre {
                backend
                    .music_genre_charts(country.clone(), g, genre_params)
                    .await
            } else {
                backend.music_charts(country.clone()).await
            };
            let mixes = backend.music_mixes(None, country).await.unwrap_or_default();
            Ok((charts_res.map_err(|e| e.to_string()), mixes))
        },
        move |app, (charts_res, mixes), _| {
            let active = ExploreFilterSnapshot {
                country: app.store.explore_country.clone(),
                genre: app.store.explore_genre.clone(),
                genre_params: app.store.explore_genre_params.clone(),
            };
            if app.store.remote_context() != remote
                || !is_explore_response_current(
                    request_gen,
                    EXPLORE_REQUEST_GEN.load(Ordering::Acquire),
                    &snapshot,
                    &active,
                )
            {
                return;
            }
            app.store.explore_loading = false;
            app.store.mixes = mixes;
            match charts_res {
                Ok(data) => app.store.charts = Some(data),
                Err(error) => {
                    app.store.charts = Some(MusicChartsData::default());
                    app.store.toast("error", error);
                }
            }
        },
        cx,
    );
}

fn play_track(app: &UltraFastApp, track: Track, cx: &mut Context<UltraFastApp>) {
    app.run_backend(
        move |backend| async move {
            backend
                .play(PlayRequest {
                    track: Some(track),
                    axis: Some(AppAxis::Music),
                    ..Default::default()
                })
                .await
        },
        |app, snap, _| app.store.set_playback(snap),
        cx,
    );
}

pub(super) fn play_mix(app: &UltraFastApp, mix: PopularMix, cx: &mut Context<UltraFastApp>) {
    let pick = app.store.server_state.backend.begin_pick();
    app.run_backend(
        move |backend| async move { start_mix(&*backend, pick, mix).await },
        |_, _, _| {},
        cx,
    );
}

async fn start_mix(backend: &dyn RytmBackend, pick: u64, mix: PopularMix) -> BackendResult<()> {
    let tracks = if mix.tracks.is_empty() {
        backend.music_playlist(mix.id).await?.tracks
    } else {
        mix.tracks
    };
    backend
        .enqueue(EnqueueRequest {
            tracks,
            play_now: Some(true),
            pick: Some(pick),
            ..Default::default()
        })
        .await?;
    Ok(())
}

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement {
    let scale = window.scale_factor();
    if app.store.charts.is_none() && !app.store.explore_loading {
        fetch_explore(app, cx);
    }

    let palette = current_palette(app);
    let accent = rgb(palette.accent);
    let on_accent = rgb(palette.on_accent);
    let bg_elevated = rgb(palette.elevated);
    let bg_panel = rgb(palette.panel);
    let bg_well = rgb(palette.well);
    let border = rgb(palette.border);
    let fg = rgb(palette.foreground);
    let fg_sec = rgb(palette.secondary_text);
    let fg_muted = rgb(palette.muted_text);
    let radius_sm = px(palette.radius.max(6) as f32);
    let radius_lg = px(palette.radius_large.max(10) as f32);

    let loading = app.store.explore_loading;
    let active_country = app.store.explore_country.clone();
    let active_genre = app.store.explore_genre.clone();
    let charts = app.store.charts.clone();
    let mixes = app.store.mixes.clone();
    let current_id = app
        .store
        .playback
        .current_track
        .as_ref()
        .map(|t| t.id.clone());

    let frame = PageFrame::new(app.content_width(window));
    let header = PageHeader::new(app.store.t("Explore & Charts", "探索・チャート"), &palette)
        .action(
            page_button(
                "explore-refresh-btn",
                IconName::RefreshCw,
                app.store.t("Refresh", "更新"),
                loading,
                &palette,
                None,
            )
            .on_click(cx.listener(|app, _, _, cx| {
                if !app.store.explore_loading {
                    fetch_explore(app, cx);
                    cx.notify();
                }
            })),
        );

    // Which country is one of five views of the same chart. A page too narrow for them in one
    // piece shows them as chips, which wrap.
    let in_one_piece = frame.column >= COUNTRIES_IN_ONE_PIECE;
    let country_bar = if in_one_piece {
        segments(&palette)
    } else {
        div().flex().flex_wrap().gap(px(space::S))
    }
    .children(COUNTRIES.iter().enumerate().map(|(idx, (code, en, ja))| {
        let chosen = active_country.eq_ignore_ascii_case(code);
        let label = app.store.t(en, ja);
        let code = (*code).to_string();
        if in_one_piece {
            segment(("explore-country", idx), label, chosen, &palette)
        } else {
            chip(("explore-country", idx), label, chosen, accent, &palette)
        }
        .on_click(cx.listener(move |app, _, _, cx| {
            app.store.explore_country = code.clone();
            app.store.explore_genre = None;
            app.store.explore_genre_params = None;
            fetch_explore(app, cx);
            cx.notify();
        }))
    }));
    let country_bar = div().flex().child(country_bar);

    let mut page = frame
        .begin(
            div()
                .id("explore-scroll")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&navigation::page_scroll(app)),
            header,
        )
        .child(country_bar);

    if loading && charts.is_none() {
        let phase = app.store.anim_phase;
        let is_ja = app.store.t("", "1") == "1";
        let sub = loading::rotating_message(
            phase,
            is_ja,
            &[
                (
                    "Collecting trending tracks & charts…",
                    "世界のトレンドチャートを集計中…",
                ),
                (
                    "Loading genre highlights…",
                    "人気ジャンルのランキングを取得中…",
                ),
                ("Almost there", "まもなく表示されます"),
            ],
        );
        return page
            .child(loading::music_loading_card(
                phase,
                &palette,
                app.store.t("Exploring Charts", "チャートを読み込み中"),
                sub,
            ))
            .child(
                div()
                    .p_5()
                    .rounded(radius_lg)
                    .bg(bg_elevated)
                    .border_1()
                    .border_color(border)
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .children((0..6).map(|_| {
                        loading::shimmer_rect(
                            phase,
                            0.0,
                            palette.panel,
                            palette.panel,
                            None,
                            46.0,
                            6.0,
                        )
                    })),
            );
    }

    let data = charts.unwrap_or_default();

    // Genre chips from genre_items (with fallback to genres)
    let genre_entries: Vec<(String, Option<String>)> = if !data.genre_items.is_empty() {
        data.genre_items
            .iter()
            .map(|g| (g.label.clone(), g.params.clone()))
            .collect()
    } else {
        data.genres.iter().map(|g| (g.clone(), None)).collect()
    };

    if !genre_entries.is_empty() {
        let all = chip(
            "explore-genre-all",
            app.store.t("All Genres", "すべて"),
            active_genre.is_none(),
            accent,
            &palette,
        )
        .on_click(cx.listener(|app, _, _, cx| {
            app.store.explore_genre = None;
            app.store.explore_genre_params = None;
            fetch_explore(app, cx);
            cx.notify();
        }));
        page = page.child(
            div()
                // The second line of one set of filters.
                .mt(px(space::M - frame.section))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S))
                .child(all)
                .children(
                    genre_entries
                        .into_iter()
                        .enumerate()
                        .map(|(i, (label, params))| {
                            let chosen = active_genre.as_deref() == Some(label.as_str());
                            chip(
                                ("explore-genre", i),
                                label.clone(),
                                chosen,
                                accent,
                                &palette,
                            )
                            .on_click(cx.listener(
                                move |app, _, _, cx| {
                                    app.store.explore_genre = Some(label.clone());
                                    app.store.explore_genre_params = params.clone();
                                    fetch_explore(app, cx);
                                    cx.notify();
                                },
                            ))
                        }),
                ),
        );
    }

    if data.top_tracks.is_empty() && mixes.is_empty() {
        return page.child(
            div()
                .p_8()
                .rounded(radius_lg)
                .bg(bg_elevated)
                .border_1()
                .border_color(border)
                .flex()
                .flex_col()
                .items_center()
                .gap_3()
                .child(icon(IconName::Compass).size(px(28.0)).text_color(accent))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(fg)
                        .child(app.store.t(
                            "No chart items available for this region",
                            "この地域のチャートデータが見つかりませんでした",
                        )),
                )
                .child(
                    div()
                        .id("explore-retry")
                        .px_4()
                        .py_2()
                        .rounded(radius_sm)
                        .bg(accent)
                        .text_color(on_accent)
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .on_click(cx.listener(|app, _, _, cx| {
                            fetch_explore(app, cx);
                            cx.notify();
                        }))
                        .child(app.store.t("Retry", "再試行")),
                ),
        );
    }

    // The chart. A wide page shows its places in two or three columns, so most of them are on
    // screen at once and no song is far from its length.
    if !data.top_tracks.is_empty() {
        let queue_all_tracks = data.top_tracks.clone();
        let columns = chart_columns(&frame);
        let tracks = &data.top_tracks[..data.top_tracks.len().min(25)];
        let heading_row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::L))
            .child(
                heading(
                    app.store.t("Top Tracks", "トップトラック"),
                    Some(IconName::TrendingUp),
                    &palette,
                )
                .when(loading, |r| {
                    r.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S))
                            .child(loading::music_wave_indicator(
                                app.store.anim_phase,
                                palette.accent,
                                44.0,
                                16.0,
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(accent)
                                    .child(app.store.tr(Text::Loading)),
                            ),
                    )
                }),
            )
            .child(
                main_button(
                    "explore-play-all",
                    IconName::Play,
                    app.store.t("Play Chart", "チャートを再生"),
                    &palette,
                )
                .on_click(cx.listener(move |app, _, _, cx| {
                    let tracks = queue_all_tracks.clone();
                    app.run_backend(
                        move |backend| async move {
                            backend
                                .enqueue(EnqueueRequest {
                                    tracks,
                                    play_now: Some(true),
                                    ..Default::default()
                                })
                                .await
                        },
                        |app, q, _| app.store.playback.queue = q,
                        cx,
                    );
                })),
            );
        let place = |i: usize, track: &Track| {
            let rank = i + 1;
            let is_cur = current_id.as_deref() == Some(track.id.as_str());
            let art = sized_cover_url(&track.thumbnail_url, ROW_COVER, scale);
            let t_play = track.clone();
            let rank_color = if is_cur || rank <= 3 {
                accent
            } else if rank <= 10 {
                fg
            } else {
                fg_sec
            };
            let queue_action = |id: (&'static str, usize), action: QueueAction| {
                let track = track.clone();
                div()
                    .id(id)
                    .size(px(ROW_TOOL))
                    .rounded(px(corners(&palette).thumb))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(fg_muted)
                    .hover(|s| s.bg(bg_panel).text_color(fg))
                    .tooltip({
                        let label = action.label(app.store.locale);
                        move |window, cx| Tooltip::new(label).build(window, cx)
                    })
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |app, _, _, cx| {
                        queue_track(app, track.clone(), action, cx);
                    }))
                    .child(icon(action.glyph()).size(px(14.0)))
            };
            let line = row(("explore-rank-row", i), ROW, is_cur, &palette)
                .on_click(cx.listener(move |app, _, _, cx| {
                    play_track(app, t_play.clone(), cx);
                }))
                .child(
                    div()
                        .w(px(36.0))
                        .flex_none()
                        .pr(px(space::XS))
                        .text_right()
                        .text_size(px(24.0))
                        .line_height(px(28.0))
                        .font_weight(FontWeight::BOLD)
                        .font_features(super::stage::tabular_nums())
                        .text_color(rank_color)
                        .child(rank.to_string()),
                )
                .child(
                    div()
                        .size(px(ROW_COVER))
                        .flex_none()
                        .rounded(px(corners(&palette).thumb))
                        .overflow_hidden()
                        .bg(bg_well)
                        .flex()
                        .items_center()
                        .justify_center()
                        .map(|el| {
                            if let Some(url) = art {
                                el.child(img(url).size_full().object_fit(ObjectFit::Cover))
                            } else {
                                el.child(icon(IconName::Music).size(px(16.0)).text_color(fg_muted))
                            }
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if is_cur { accent } else { fg })
                                .truncate()
                                .child(track.title.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .text_xs()
                                .text_color(fg_sec)
                                .child(names::artist_names("explore-artists", track, cx)),
                        ),
                )
                .child(
                    div()
                        .w(px(LENGTH))
                        .flex_none()
                        .text_xs()
                        .text_right()
                        .text_color(fg_muted)
                        .child(format_duration(track.duration_ms)),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .child(queue_action(("exp-next", i), QueueAction::PlayNext))
                        .child(queue_action(("exp-queue", i), QueueAction::AddToEnd))
                        .child(track_menu_button(
                            ("exp-more", i),
                            track,
                            TrackPlace::List,
                            app,
                            cx,
                        )),
                );
            with_track_menu(line, track, TrackPlace::List, cx)
        };
        page = page.child(
            div()
                .flex()
                .flex_col()
                .gap(px(space::M))
                .child(heading_row)
                .child(
                    div().flex().items_start().gap(px(space::XXXL)).children(
                        chart_column_ranges(tracks.len(), columns)
                            .into_iter()
                            .map(|range| {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(rows().children(range.map(|i| place(i, &tracks[i]))))
                            }),
                    ),
                ),
        );
    }

    if !mixes.is_empty() {
        let shown = mixes.len().min(12);
        let (_, card_width) = frame.few_cards(MIX_CARD, shown);
        page = page.child(
            div()
                .flex()
                .flex_col()
                .gap(px(space::M))
                .child(heading(
                    app.store.t("Popular Mixes", "人気のミックス"),
                    Some(IconName::Radio),
                    &palette,
                ))
                .child(div().flex().flex_wrap().gap(px(frame.gutter)).children(
                    mixes.into_iter().take(shown).enumerate().map(|(i, mix)| {
                        let art = sized_cover_url(&mix.thumbnail_url, card_width, scale);
                        let mood = mood_name(&mix.mood, app.store.locale);
                        let songs = mix
                            .track_count_hint
                            .map(|songs| song_count(songs as usize, app.store.locale));
                        let line = subtitle(&mix.subtitle);
                        let words = caption(
                            mix.title.clone(),
                            (!line.is_empty()).then(|| line.into()),
                            &palette,
                        );
                        card(
                            ("explore-mix-card", i),
                            "explore-mix",
                            card_width,
                            false,
                            &palette,
                            None,
                        )
                        .on_click(cx.listener(move |app, _, _, cx| {
                            play_mix(app, mix.clone(), cx);
                        }))
                        .child(picture(art, IconName::Radio, &palette).child(play_disc(&palette)))
                        .child(words)
                        .when(mood.is_some() || songs.is_some(), |card| {
                            card.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(space::S))
                                    .text_xs()
                                    .children(mood.map(|mood| div().text_color(fg_sec).child(mood)))
                                    .children(
                                        songs.map(|songs| div().text_color(fg_muted).child(songs)),
                                    ),
                            )
                        })
                    }),
                )),
        );
    }

    page
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::tests::test_store;

    #[test]
    fn a_mix_that_loads_slowly_never_replaces_what_was_picked_since() {
        let (runtime, store) = test_store();
        let backend = &*store.server_state.backend;
        let mix = || PopularMix {
            id: "mix".into(),
            ..Default::default()
        };
        runtime.block_on(async {
            let click = backend.begin_pick();
            let track = Some(Track {
                id: "mine".into(),
                ..Default::default()
            });
            let request = PlayRequest {
                track,
                ..Default::default()
            };
            backend.play(request).await.unwrap();
            start_mix(backend, click, mix()).await.unwrap();
            let queue = backend.get_queue().await.unwrap().items;
            assert_eq!((queue.len(), queue[0].id.as_str()), (1, "mine"));

            let click = backend.begin_pick();
            start_mix(backend, click, mix()).await.unwrap();
            assert!(backend.get_queue().await.unwrap().items.len() > 1);
        });
    }

    #[test]
    fn chart_columns_flow_top_to_bottom_per_column() {
        assert_eq!(
            chart_column_ranges(0, 2),
            Vec::<std::ops::Range<usize>>::new()
        );
        assert_eq!(
            chart_column_ranges(20, 0),
            Vec::<std::ops::Range<usize>>::new()
        );
        assert_eq!(chart_column_ranges(20, 2), vec![0..10, 10..20]);
        assert_eq!(chart_column_ranges(25, 2), vec![0..13, 13..25]);
        assert_eq!(chart_column_ranges(25, 3), vec![0..9, 9..18, 18..25]);
        assert_eq!(chart_column_ranges(2, 3), vec![0..1, 1..2]);
    }

    #[test]
    fn rejects_stale_explore_generation_or_mismatched_filter() {
        let jp = ExploreFilterSnapshot {
            country: "JP".to_string(),
            genre: None,
            genre_params: None,
        };
        let us = ExploreFilterSnapshot {
            country: "US".to_string(),
            genre: None,
            genre_params: None,
        };
        let jp_rock = ExploreFilterSnapshot {
            country: "JP".to_string(),
            genre: Some("Rock".to_string()),
            genre_params: Some("ggMPOg1uX1B4".to_string()),
        };

        assert!(is_explore_response_current(4, 4, &jp, &jp));
        assert!(!is_explore_response_current(3, 4, &jp, &jp));
        assert!(!is_explore_response_current(4, 4, &jp, &us));
        assert!(!is_explore_response_current(4, 4, &jp, &jp_rock));
    }
}
