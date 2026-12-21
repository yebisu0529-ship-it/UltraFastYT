use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, ObjectFit, ParentElement,
    StatefulInteractiveElement, Styled, StyledImage, Window, div, img, prelude::FluentBuilder as _,
    px, rgb,
};
use rytm_core::{AppAxis, MusicChartsData, PopularMix, Track};
use rytm_server::{BackendResult, EnqueueRequest, PlayRequest, RytmBackend};

use crate::{
    app::UltraFastApp,
    components::{
        SHORTCUT_CONTEXT, loading, names,
        track_menu::{TrackPlace, queue_track, track_menu_button, with_track_menu},
    },
    http_client::sized_cover_url,
    i18n::Text,
    icons::{IconName, icon},
    navigation,
    theme::RytmThemePalette,
};

use super::{
    catalog::{SONGS_WIDTH, subtitle},
    discover::mood_name,
    facts::song_count,
    home::queueing::QueueAction,
};

const COUNTRIES: &[(&str, &str, &str)] = &[
    ("JP", "JP · Japan", "JP · 日本"),
    ("US", "US · United States", "US · アメリカ"),
    ("GB", "GB · United Kingdom", "GB · イギリス"),
    ("KR", "KR · South Korea", "KR · 韓国"),
    ("GLOBAL", "GLOBAL", "GLOBAL"),
];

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
    let accent2 = rgb(palette.secondary_accent);
    let on_accent = rgb(palette.on_accent);
    let bg_elevated = rgb(palette.elevated);
    let bg_panel = rgb(palette.panel);
    let bg_well = rgb(palette.well);
    let bg_hover = rgb(palette.hover);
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

    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::BOLD)
                        .text_color(fg)
                        .child(app.store.t("Explore & Charts", "探索・チャート")),
                )
                .child(div().text_xs().text_color(fg_muted).child(app.store.t(
                    "Regional leaderboards, genre spotlights, and curated mixes",
                    "地域別トップチャート・ジャンル別ランキング・人気ミックス",
                ))),
        )
        .child(
            div()
                .id("explore-refresh-btn")
                .key_context(SHORTCUT_CONTEXT)
                .h(px(30.0))
                .px_3()
                .rounded(radius_sm)
                .bg(bg_panel)
                .border_1()
                .border_color(border)
                .flex()
                .items_center()
                .gap_1p5()
                .text_xs()
                .text_color(fg_sec)
                .cursor_pointer()
                .hover(|s| s.bg(bg_hover).text_color(fg))
                .on_click(cx.listener(|app, _, _, cx| {
                    if !app.store.explore_loading {
                        fetch_explore(app, cx);
                        cx.notify();
                    }
                }))
                .child(icon(IconName::RefreshCw).size(px(13.0)))
                .child(app.store.t("Refresh", "更新")),
        );

    // Country selector pills
    let country_bar = div().flex().flex_wrap().items_center().gap_1p5().children(
        COUNTRIES.iter().enumerate().map(|(idx, (code, en, ja))| {
            let selected = active_country.eq_ignore_ascii_case(code);
            let label = app.store.t(en, ja);
            let code_owned = (*code).to_string();
            div()
                .id(("explore-country", idx))
                .key_context(SHORTCUT_CONTEXT)
                .h(px(30.0))
                .px_3()
                .rounded_full()
                .border_1()
                .border_color(if selected { accent } else { border })
                .bg(if selected { accent } else { bg_panel })
                .text_color(if selected { on_accent } else { fg_sec })
                .text_xs()
                .font_weight(if selected {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .flex()
                .items_center()
                .cursor_pointer()
                .hover(|s| {
                    if selected {
                        s.opacity(0.92)
                    } else {
                        s.bg(bg_hover).text_color(fg)
                    }
                })
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.store.explore_country = code_owned.clone();
                    app.store.explore_genre = None;
                    app.store.explore_genre_params = None;
                    fetch_explore(app, cx);
                    cx.notify();
                }))
                .child(label)
        }),
    );

    let mut page = div()
        .id("explore-scroll")
        .size_full()
        .overflow_y_scroll()
        .track_scroll(&navigation::page_scroll(app))
        .p_6()
        .flex()
        .flex_col()
        .gap_5()
        .child(header)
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
        let all_selected = active_genre.is_none();
        page = page.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .id("explore-genre-all")
                        .h(px(26.0))
                        .px_2p5()
                        .rounded(radius_sm)
                        .border_1()
                        .border_color(if all_selected { accent } else { border })
                        .bg(if all_selected {
                            accent.alpha(0.16)
                        } else {
                            bg_elevated
                        })
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if all_selected { accent } else { fg_sec })
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(bg_hover).text_color(fg))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.store.explore_genre = None;
                            app.store.explore_genre_params = None;
                            fetch_explore(app, cx);
                            cx.notify();
                        }))
                        .child(app.store.t("All Genres", "すべて")),
                )
                .children(
                    genre_entries
                        .into_iter()
                        .enumerate()
                        .map(|(i, (label, params))| {
                            let selected = active_genre.as_deref() == Some(label.as_str());
                            let label_click = label.clone();
                            div()
                                .id(("explore-genre", i))
                                .h(px(26.0))
                                .px_2p5()
                                .rounded(radius_sm)
                                .border_1()
                                .border_color(if selected { accent } else { border })
                                .bg(if selected {
                                    accent.alpha(0.16)
                                } else {
                                    bg_elevated
                                })
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if selected { accent } else { fg_sec })
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(bg_hover).text_color(fg))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.store.explore_genre = Some(label_click.clone());
                                    app.store.explore_genre_params = params.clone();
                                    fetch_explore(app, cx);
                                    cx.notify();
                                }))
                                .child(label)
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

    // Top Tracks Numbered Leaderboard
    if !data.top_tracks.is_empty() {
        let queue_all_tracks = data.top_tracks.clone();
        page = page.child(
            div()
                .w_full()
                .max_w(px(SONGS_WIDTH))
                .p_4()
                .rounded(radius_lg)
                .bg(bg_elevated)
                .border_1()
                .border_color(border)
                .flex()
                .flex_col()
                .gap_2p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .pb_2()
                        .border_b_1()
                        .border_color(border)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(icon(IconName::TrendingUp).size(px(16.0)).text_color(accent))
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(fg)
                                        .child(app.store.t("Top Tracks", "トップトラック")),
                                )
                                .when(loading, |r| {
                                    r.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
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
                            div()
                                .id("explore-play-all")
                                .h(px(28.0))
                                .px_3()
                                .rounded_full()
                                .bg(accent)
                                .text_color(on_accent)
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .cursor_pointer()
                                .hover(|s| s.opacity(0.9))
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
                                }))
                                .child(icon(IconName::Play).size(px(12.0)))
                                .child(app.store.t("Play Chart", "チャートを再生")),
                        ),
                )
                .children(
                    data.top_tracks
                        .iter()
                        .take(25)
                        .enumerate()
                        .map(|(i, track)| {
                            let rank = i + 1;
                            let is_cur = current_id.as_deref() == Some(track.id.as_str());
                            let art = sized_cover_url(&track.thumbnail_url, 42.0, scale);
                            let t_play = track.clone();
                            let t_next = track.clone();
                            let t_queue = track.clone();
                            let rank_color = match rank {
                                1 => accent,
                                2 | 3 => accent2,
                                _ => fg_muted,
                            };
                            let row = div()
                                .id(("explore-rank-row", i))
                                .key_context(SHORTCUT_CONTEXT)
                                .px_2p5()
                                .py_1p5()
                                .rounded(radius_sm)
                                .bg(if is_cur {
                                    accent.alpha(0.12)
                                } else {
                                    gpui::transparent_black().into()
                                })
                                .flex()
                                .items_center()
                                .gap_3()
                                .cursor_pointer()
                                .hover(|s| s.bg(bg_hover.alpha(0.75)))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    play_track(app, t_play.clone(), cx);
                                }))
                                .child(
                                    div()
                                        .w(px(26.0))
                                        .flex_none()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rank_color)
                                        .text_right()
                                        .child(format!("{rank:02}")),
                                )
                                .child(
                                    div()
                                        .w(px(42.0))
                                        .h(px(42.0))
                                        .flex_none()
                                        .rounded(px(6.0))
                                        .overflow_hidden()
                                        .bg(bg_well)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .map(|el| {
                                            if let Some(url) = art {
                                                el.child(
                                                    img(url)
                                                        .size_full()
                                                        .object_fit(ObjectFit::Cover),
                                                )
                                            } else {
                                                el.child(
                                                    icon(IconName::Music)
                                                        .size(px(15.0))
                                                        .text_color(fg_muted),
                                                )
                                            }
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
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(if is_cur { accent } else { fg })
                                                .truncate()
                                                .child(track.title.clone()),
                                        )
                                        .child(div().flex().text_xs().text_color(fg_muted).child(
                                            names::artist_names("explore-artists", track, cx),
                                        )),
                                )
                                .child(
                                    div()
                                        .w(px(48.0))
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
                                        .gap_1()
                                        .child(
                                            div()
                                                .id(("exp-next", i))
                                                .w(px(26.0))
                                                .h(px(26.0))
                                                .rounded(px(5.0))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_color(fg_muted)
                                                .hover(|s| s.bg(bg_panel).text_color(fg))
                                                .on_mouse_down(
                                                    gpui::MouseButton::Left,
                                                    |_, _, cx| cx.stop_propagation(),
                                                )
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    queue_track(
                                                        app,
                                                        t_next.clone(),
                                                        QueueAction::PlayNext,
                                                        cx,
                                                    );
                                                }))
                                                .child(
                                                    icon(IconName::CornerDownRight).size(px(13.0)),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id(("exp-queue", i))
                                                .w(px(26.0))
                                                .h(px(26.0))
                                                .rounded(px(5.0))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_color(fg_muted)
                                                .hover(|s| s.bg(bg_panel).text_color(fg))
                                                .on_mouse_down(
                                                    gpui::MouseButton::Left,
                                                    |_, _, cx| cx.stop_propagation(),
                                                )
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    queue_track(
                                                        app,
                                                        t_queue.clone(),
                                                        QueueAction::AddToEnd,
                                                        cx,
                                                    );
                                                }))
                                                .child(icon(IconName::ListPlus).size(px(13.0))),
                                        )
                                        .child(track_menu_button(
                                            ("exp-more", i),
                                            track,
                                            TrackPlace::List,
                                            app,
                                            cx,
                                        )),
                                );
                            with_track_menu(row, track, TrackPlace::List, cx)
                        }),
                ),
        );
    }

    // Popular Mixes cards
    if !mixes.is_empty() {
        page = page.child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(icon(IconName::Radio).size(px(16.0)).text_color(accent2))
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(fg)
                                .child(app.store.t("Popular Mixes", "人気のミックス")),
                        ),
                )
                .child(div().flex().flex_wrap().gap_3().children(
                    mixes.into_iter().take(12).enumerate().map(|(i, mix)| {
                        let art = sized_cover_url(&mix.thumbnail_url, 184.0, scale);
                        let mood = mood_name(&mix.mood, app.store.locale);
                        let count_badge = mix
                            .track_count_hint
                            .map(|songs| song_count(songs as usize, app.store.locale));
                        let title = mix.title.clone();
                        let sub = subtitle(&mix.subtitle);
                        let mix_click = mix;
                        div()
                            .id(("explore-mix-card", i))
                            .key_context(SHORTCUT_CONTEXT)
                            .w(px(204.0))
                            .p_2p5()
                            .rounded(radius_lg)
                            .bg(bg_elevated)
                            .border_1()
                            .border_color(border)
                            .flex()
                            .flex_col()
                            .gap_2()
                            .cursor_pointer()
                            .hover(|s| s.bg(bg_hover.alpha(0.75)).border_color(accent.alpha(0.6)))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                play_mix(app, mix_click.clone(), cx);
                            }))
                            .child(
                                div()
                                    .relative()
                                    .w_full()
                                    .aspect_square()
                                    .rounded(px(6.0))
                                    .overflow_hidden()
                                    .bg(bg_well)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .map(|el| {
                                        if let Some(url) = art {
                                            el.child(
                                                img(url).size_full().object_fit(ObjectFit::Cover),
                                            )
                                        } else {
                                            el.child(
                                                icon(IconName::Radio)
                                                    .size(px(24.0))
                                                    .text_color(fg_muted),
                                            )
                                        }
                                    })
                                    .child(
                                        div()
                                            .absolute()
                                            .bottom_2()
                                            .right_2()
                                            .w(px(28.0))
                                            .h(px(28.0))
                                            .rounded_full()
                                            .bg(accent)
                                            .text_color(on_accent)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(icon(IconName::Play).size(px(12.0))),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .truncate()
                                    .child(title),
                            )
                            .child(div().text_xs().text_color(fg_muted).truncate().child(sub))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .children(mood.map(|mood| {
                                        div()
                                            .px_1p5()
                                            .py(px(1.0))
                                            .rounded_full()
                                            .bg(accent2.alpha(0.16))
                                            .text_xs()
                                            .text_color(accent2)
                                            .child(mood)
                                    }))
                                    .when_some(count_badge, |row, b| {
                                        row.child(div().text_xs().text_color(fg_muted).child(b))
                                    }),
                            )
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
