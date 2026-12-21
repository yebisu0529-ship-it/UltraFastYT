use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, ObjectFit, ParentElement,
    StatefulInteractiveElement, Styled, StyledImage, Window, div, img, prelude::FluentBuilder as _,
    px, rgb,
};
use rytm_core::{AppAxis, DiscoveryFeed, PopularMix, Track};
use rytm_server::{EnqueueRequest, PlayRequest};

use crate::{
    app::UltraFastApp,
    components::{SHORTCUT_CONTEXT, loading},
    http_client::sized_cover_url,
    i18n::Text,
    icons::{IconName, icon},
    state::AppStore,
    theme::RytmThemePalette,
};

use super::recommendations;

const MODES: &[(&str, &str, &str)] = &[
    ("quick_picks", "Quick Picks", "クイックピック"),
    ("unheard", "Unheard", "未聴トラック"),
    ("deep_cuts", "Deep Cuts", "ディープカット"),
];

const MOODS: &[(Option<&str>, &str, &str)] = &[
    (None, "All Moods", "すべて"),
    (Some("night-drive"), "Night Drive", "ナイトドライブ"),
    (Some("deep-focus"), "Deep Focus", "集中・アンビエント"),
    (Some("city-pop"), "City Pop", "シティポップ"),
    (Some("jazz"), "Jazz", "ジャズ"),
    (Some("acoustic"), "Acoustic", "アコースティック"),
    (Some("indie"), "Indie", "インディー"),
    (Some("energy"), "Energy", "エナジー"),
];

fn current_palette(app: &UltraFastApp) -> RytmThemePalette {
    app.active_palette()
}

static DISCOVER_REQUEST_GEN: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq, Eq)]
struct DiscoverFilterSnapshot {
    mode: String,
    mood: Option<String>,
    new_artists: bool,
    reroll: u64,
}

fn is_discover_response_current(
    request_gen: u64,
    latest_gen: u64,
    snapshot: &DiscoverFilterSnapshot,
    active: &DiscoverFilterSnapshot,
) -> bool {
    request_gen == latest_gen && snapshot == active
}

fn fetch_discover(app: &mut UltraFastApp, cx: &mut Context<UltraFastApp>) {
    app.store.discover_loading = true;
    let request_gen = DISCOVER_REQUEST_GEN
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1);
    let mode = app.store.discover_mode.clone();
    let mood = app.store.discover_mood.clone();
    let new_artists = app.store.discover_new_artists;
    let reroll = app.store.discover_reroll;
    let snapshot = DiscoverFilterSnapshot {
        mode: mode.clone(),
        mood: mood.clone(),
        new_artists,
        reroll,
    };
    let requested_at = app.store.recommendation_generation;

    app.run_backend(
        move |backend| async move {
            Ok(backend
                .music_discover(mode, mood, new_artists, reroll)
                .await
                .map_err(|e| e.to_string()))
        },
        move |app, outcome, cx| {
            let latest_gen = DISCOVER_REQUEST_GEN.load(Ordering::Acquire);
            if finish_discover(
                &mut app.store,
                request_gen,
                latest_gen,
                &snapshot,
                requested_at,
                outcome,
            ) {
                fetch_discover(app, cx);
            }
        },
        cx,
    );
}

/// Applies a finished Discover request; answers for superseded filters are dropped. Returns true
/// when a song was hidden or shown again while it was in flight: the answer may predate that
/// change, so Discover has to be asked again.
fn finish_discover(
    store: &mut AppStore,
    request_gen: u64,
    latest_gen: u64,
    snapshot: &DiscoverFilterSnapshot,
    requested_at: u64,
    outcome: Result<DiscoveryFeed, String>,
) -> bool {
    let active = DiscoverFilterSnapshot {
        mode: store.discover_mode.clone(),
        mood: store.discover_mood.clone(),
        new_artists: store.discover_new_artists,
        reroll: store.discover_reroll,
    };
    if !is_discover_response_current(request_gen, latest_gen, snapshot, &active) {
        return false;
    }
    if store.recommendation_generation != requested_at {
        return true;
    }
    store.discover_loading = false;
    let visibility_refresh = store.discover_visibility.refresh;
    store.discover_visibility.refresh = false;
    match outcome {
        Ok(feed) => {
            store.discover_visibility = Default::default();
            store.discover = Some(feed);
        }
        Err(error) => {
            if !visibility_refresh || store.discover.is_none() {
                store.discover = Some(DiscoveryFeed::default());
                store.discover_visibility = Default::default();
            }
            store.toast("error", error);
        }
    }
    false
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

fn enqueue_track(
    app: &UltraFastApp,
    track: Track,
    play_next: bool,
    cx: &mut Context<UltraFastApp>,
) {
    let title = track.title.clone();
    let msg = if play_next {
        format!("{}: {title}", app.store.t("Up next", "次に再生"))
    } else {
        format!("{}: {title}", app.store.t("Added to queue", "キューに追加"))
    };
    app.run_backend(
        move |backend| async move {
            if play_next {
                backend.play_next(track).await
            } else {
                backend
                    .enqueue(EnqueueRequest {
                        tracks: vec![track],
                        play_now: Some(false),
                        ..Default::default()
                    })
                    .await
            }
        },
        move |app, q, _| {
            app.store.playback.queue = q;
            app.store.toast("info", msg);
        },
        cx,
    );
}

fn play_mix(app: &UltraFastApp, mix: PopularMix, cx: &mut Context<UltraFastApp>) {
    app.run_backend(
        move |backend| async move {
            let tracks = if !mix.tracks.is_empty() {
                mix.tracks
            } else {
                backend.music_playlist(mix.id).await?.tracks
            };
            if tracks.is_empty() {
                return Ok(None);
            }
            let q = backend
                .enqueue(EnqueueRequest {
                    tracks,
                    play_now: Some(true),
                    ..Default::default()
                })
                .await?;
            Ok(Some(q))
        },
        |app, maybe_q, _| {
            if let Some(q) = maybe_q {
                app.store.playback.queue = q;
            }
        },
        cx,
    );
}

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement {
    let scale = window.scale_factor();
    if (app.store.discover.is_none() || app.store.discover_visibility.refresh)
        && !app.store.discover_loading
    {
        fetch_discover(app, cx);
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

    let hide_label = recommendations::hide_label(&app.store);
    let loading = app.store.discover_loading;
    let mode = app.store.discover_mode.clone();
    let active_mood = app.store.discover_mood.clone();
    let new_artists = app.store.discover_new_artists;
    let mut feed = app.store.discover.clone();
    if let Some(feed) = &mut feed {
        feed.tracks
            .retain(|item| app.store.discover_visibility.visible(&item.track));
    }
    let current_id = app
        .store
        .playback
        .current_track
        .as_ref()
        .map(|t| t.id.clone());

    let excluded_note = feed
        .as_ref()
        .filter(|f| f.excluded_known_count > 0)
        .map(|f| {
            format!(
                "{} {}",
                f.excluded_known_count,
                app.store.t("known filtered", "再生済み除外")
            )
        });

    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_xl()
                                .font_weight(FontWeight::BOLD)
                                .text_color(fg)
                                .child(app.store.t("Discover", "ディスカバリー")),
                        )
                        .when_some(excluded_note, |r, note| {
                            r.child(
                                div()
                                    .px_2()
                                    .py(px(2.0))
                                    .rounded_full()
                                    .bg(accent2.alpha(0.16))
                                    .text_xs()
                                    .text_color(accent2)
                                    .child(note),
                            )
                        }),
                )
                .child(div().text_xs().text_color(fg_muted).child(app.store.t(
                    "Break out of your loop with unheard cuts, seed-matched gems, and mood mixes",
                    "未聴トラック・新規アーティスト・ムード別ミックスで新しい音楽に出会う",
                ))),
        )
        .child(
            div()
                .id("discover-reroll-btn")
                .key_context(SHORTCUT_CONTEXT)
                .h(px(32.0))
                .px_3p5()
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
                .on_click(cx.listener(|app, _, _, cx| {
                    app.store.discover_reroll = app.store.discover_reroll.wrapping_add(1);
                    fetch_discover(app, cx);
                    cx.notify();
                }))
                .child(icon(IconName::RefreshCw).size(px(13.0)))
                .child(app.store.t("Reroll", "リロール")),
        );

    // Mode switcher + New Artists Only toggle
    let controls_row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex()
                .items_center()
                .p_1()
                .rounded(radius_sm)
                .bg(bg_well)
                .border_1()
                .border_color(border)
                .gap_1()
                .children(MODES.iter().enumerate().map(|(idx, (key, en, ja))| {
                    let active = mode == *key;
                    let key_owned = (*key).to_string();
                    let label = app.store.t(en, ja);
                    div()
                        .id(("discover-mode", idx))
                        .key_context(SHORTCUT_CONTEXT)
                        .h(px(28.0))
                        .px_3()
                        .rounded(px(5.0))
                        .bg(if active {
                            bg_elevated
                        } else {
                            gpui::transparent_black().into()
                        })
                        .border_1()
                        .border_color(if active {
                            accent.alpha(0.7)
                        } else {
                            gpui::transparent_black().into()
                        })
                        .text_xs()
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if active { accent } else { fg_sec })
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .hover(|s| s.text_color(fg))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.store.discover_mode = key_owned.clone();
                            fetch_discover(app, cx);
                            cx.notify();
                        }))
                        .child(label)
                })),
        )
        .child(
            div()
                .id("discover-new-artists-toggle")
                .key_context(SHORTCUT_CONTEXT)
                .h(px(30.0))
                .px_3()
                .rounded_full()
                .border_1()
                .border_color(if new_artists { accent } else { border })
                .bg(if new_artists {
                    accent.alpha(0.16)
                } else {
                    bg_panel
                })
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(if new_artists { accent } else { fg_sec })
                .flex()
                .items_center()
                .gap_1p5()
                .cursor_pointer()
                .hover(|s| s.bg(bg_hover).text_color(fg))
                .on_click(cx.listener(|app, _, _, cx| {
                    app.store.discover_new_artists = !app.store.discover_new_artists;
                    fetch_discover(app, cx);
                    cx.notify();
                }))
                .child(icon(IconName::Sparkles).size(px(13.0)))
                .child(app.store.t("New Artists Only", "新規アーティストのみ")),
        );

    // Mood chips
    let mood_row =
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .children(MOODS.iter().enumerate().map(|(i, (mood_key, en, ja))| {
                let selected = active_mood.as_deref() == *mood_key;
                let mood_owned = mood_key.map(str::to_string);
                let label = app.store.t(en, ja);
                div()
                    .id(("discover-mood", i))
                    .key_context(SHORTCUT_CONTEXT)
                    .h(px(26.0))
                    .px_2p5()
                    .rounded_full()
                    .border_1()
                    .border_color(if selected { accent2 } else { border })
                    .bg(if selected {
                        accent2.alpha(0.16)
                    } else {
                        bg_elevated
                    })
                    .text_xs()
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if selected { accent2 } else { fg_sec })
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(bg_hover).text_color(fg))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.store.discover_mood = mood_owned.clone();
                        fetch_discover(app, cx);
                        cx.notify();
                    }))
                    .child(label)
            }));

    let mut page = div()
        .id("discover-scroll")
        .size_full()
        .overflow_y_scroll()
        .track_scroll(&crate::navigation::page_scroll(app))
        .p_6()
        .flex()
        .flex_col()
        .gap_5()
        .child(header)
        .child(controls_row)
        .child(mood_row);

    if loading && feed.is_none() {
        let phase = app.store.anim_phase;
        let is_ja = app.store.t("", "1") == "1";
        let sub = loading::rotating_message(
            phase,
            is_ja,
            &[
                (
                    "Digging up unheard gems for you…",
                    "まだ見ぬ名曲を発掘しています…",
                ),
                (
                    "Blending moods and taste bridges…",
                    "ムードに合うミックスを組み立て中…",
                ),
                ("Almost ready to spin", "まもなく一覧が届きます"),
            ],
        );
        return page
            .child(loading::music_loading_card(
                phase,
                &palette,
                app.store.t("Discovery Lab", "ディスカバリー・ラボ"),
                sub,
            ))
            .child(
                div()
                    .p_5()
                    .rounded(radius_lg)
                    .bg(bg_elevated)
                    .border_1()
                    .border_color(border)
                    .child(div().flex().flex_wrap().gap_3().children((0..6).map(|_| {
                        loading::shimmer_rect(
                            phase,
                            0.0,
                            palette.panel,
                            palette.panel,
                            Some(320.0),
                            96.0,
                            8.0,
                        )
                    }))),
            );
    }

    let data = feed.unwrap_or_default();

    if data.tracks.is_empty() && data.mixes.is_empty() {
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
                .child(icon(IconName::Sparkles).size(px(28.0)).text_color(accent))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(fg)
                        .child(app.store.t(
                            "No discovery picks matched these filters",
                            "条件に一致するディスカバー楽曲が見つかりませんでした",
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .child(
                            div()
                                .id("discover-retry")
                                .px_4()
                                .py_2()
                                .rounded(radius_sm)
                                .bg(accent)
                                .text_color(on_accent)
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .cursor_pointer()
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.store.discover_reroll =
                                        app.store.discover_reroll.wrapping_add(1);
                                    fetch_discover(app, cx);
                                    cx.notify();
                                }))
                                .child(app.store.t("Reroll Feed", "再生成")),
                        )
                        .child(
                            div()
                                .id("discover-hidden-songs")
                                .px_4()
                                .py_2()
                                .rounded(radius_sm)
                                .bg(bg_panel)
                                .border_1()
                                .border_color(border)
                                .text_color(fg)
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .cursor_pointer()
                                .hover(|s| s.bg(bg_hover))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    recommendations::open_hidden_songs(app, window, cx);
                                }))
                                .child(icon(IconName::EyeOff).size(px(13.0)))
                                .child(app.store.t("Hidden songs", "非表示にした曲")),
                        ),
                ),
        );
    }

    // Curated DiscoveryTrack Cards
    if !data.tracks.is_empty() {
        let queue_all: Vec<Track> = data.tracks.iter().map(|d| d.track.clone()).collect();
        page = page.child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(icon(IconName::Sparkles).size(px(15.0)).text_color(accent))
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(fg)
                                        .child(app.store.t("Curated Picks", "厳選レコメンド")),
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
                                .id("discover-play-all")
                                .h(px(28.0))
                                .px_3()
                                .rounded_full()
                                .bg(bg_panel)
                                .border_1()
                                .border_color(border)
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(fg)
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .cursor_pointer()
                                .hover(|s| s.bg(bg_hover).border_color(accent))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    let tracks = queue_all.clone();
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
                                .child(icon(IconName::Play).size(px(12.0)).text_color(accent))
                                .child(app.store.t("Play All", "すべて再生")),
                        ),
                )
                .child(
                    div().flex().flex_wrap().gap_3().children(
                        data.tracks
                            .into_iter()
                            .take(24)
                            .enumerate()
                            .map(|(i, item)| {
                                let is_cur = current_id.as_deref() == Some(item.track.id.as_str());
                                let art = sized_cover_url(&item.track.thumbnail_url, 52.0, scale);
                                let t_play = item.track.clone();
                                let t_next = item.track.clone();
                                let t_queue = item.track.clone();
                                let hide = recommendations::hide_button(
                                    ("disc-hide", i),
                                    &item.track,
                                    hide_label,
                                    12.0,
                                    cx,
                                );
                                let reason = item.reason;
                                let seed_label = item.seed_label;
                                let is_new = item.is_new_artist;
                                let new_badge = app.store.t("NEW ARTIST", "新規");

                                div()
                                    .id(("discover-track-card", i))
                                    .key_context(SHORTCUT_CONTEXT)
                                    .w(px(316.0))
                                    .p_3()
                                    .rounded(radius_lg)
                                    .bg(bg_elevated)
                                    .border_1()
                                    .border_color(if is_cur { accent } else { border })
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(bg_hover.alpha(0.75)))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        play_track(app, t_play.clone(), cx);
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2p5()
                                            .child(
                                                div()
                                                    .w(px(52.0))
                                                    .h(px(52.0))
                                                    .flex_none()
                                                    .rounded(px(8.0))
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
                                                                icon(IconName::Disc3)
                                                                    .size(px(18.0))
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
                                                    .gap(px(2.0))
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(if is_cur {
                                                                accent
                                                            } else {
                                                                fg
                                                            })
                                                            .truncate()
                                                            .child(item.track.title),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(fg_muted)
                                                            .truncate()
                                                            .child(item.track.artist),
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
                                                            .id(("disc-next", i))
                                                            .w(px(24.0))
                                                            .h(px(24.0))
                                                            .rounded(px(5.0))
                                                            .bg(bg_panel)
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .text_color(fg_muted)
                                                            .hover(|s| s.text_color(fg))
                                                            .on_mouse_down(
                                                                gpui::MouseButton::Left,
                                                                |_, _, cx| cx.stop_propagation(),
                                                            )
                                                            .on_click(cx.listener(
                                                                move |app, _, _, cx| {
                                                                    enqueue_track(
                                                                        app,
                                                                        t_next.clone(),
                                                                        true,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(
                                                                icon(IconName::CornerDownRight)
                                                                    .size(px(12.0)),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .id(("disc-q", i))
                                                            .w(px(24.0))
                                                            .h(px(24.0))
                                                            .rounded(px(5.0))
                                                            .bg(bg_panel)
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .text_color(fg_muted)
                                                            .hover(|s| s.text_color(fg))
                                                            .on_mouse_down(
                                                                gpui::MouseButton::Left,
                                                                |_, _, cx| cx.stop_propagation(),
                                                            )
                                                            .on_click(cx.listener(
                                                                move |app, _, _, cx| {
                                                                    enqueue_track(
                                                                        app,
                                                                        t_queue.clone(),
                                                                        false,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(
                                                                icon(IconName::ListPlus)
                                                                    .size(px(12.0)),
                                                            ),
                                                    )
                                                    .when_some(hide, |chips, hide| {
                                                        chips.child(
                                                            hide.w(px(24.0))
                                                                .h(px(24.0))
                                                                .rounded(px(5.0))
                                                                .bg(bg_panel)
                                                                .text_color(fg_muted)
                                                                .hover(|s| s.text_color(fg)),
                                                        )
                                                    }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap_1()
                                            .when(is_new, |badges| {
                                                badges.child(
                                                    div()
                                                        .px_1p5()
                                                        .py(px(1.0))
                                                        .rounded_full()
                                                        .bg(accent.alpha(0.18))
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(accent)
                                                        .child(new_badge),
                                                )
                                            })
                                            .when(!reason.is_empty(), |badges| {
                                                badges.child(
                                                    div()
                                                        .px_1p5()
                                                        .py(px(1.0))
                                                        .rounded_full()
                                                        .bg(bg_panel)
                                                        .border_1()
                                                        .border_color(border)
                                                        .text_xs()
                                                        .text_color(fg_sec)
                                                        .truncate()
                                                        .child(reason),
                                                )
                                            })
                                            .when_some(seed_label, |badges, seed| {
                                                badges.child(
                                                    div()
                                                        .px_1p5()
                                                        .py(px(1.0))
                                                        .rounded_full()
                                                        .bg(accent2.alpha(0.14))
                                                        .text_xs()
                                                        .text_color(accent2)
                                                        .truncate()
                                                        .child(seed),
                                                )
                                            }),
                                    )
                            }),
                    ),
                ),
        );
    }

    // Playable PopularMix Shelf
    if !data.mixes.is_empty() {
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
                        .child(icon(IconName::Radio).size(px(15.0)).text_color(accent2))
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(fg)
                                .child(
                                    app.store.t(
                                        "Mood & Discovery Mixes",
                                        "ムード・ディスカバリーミックス",
                                    ),
                                ),
                        ),
                )
                .child(div().flex().flex_wrap().gap_3().children(
                    data.mixes.into_iter().take(12).enumerate().map(|(i, mix)| {
                        let art = sized_cover_url(&mix.thumbnail_url, 188.0, scale);
                        let unheard = mix
                            .unheard_ratio
                            .map(|r| format!("{:.0}% new", (r * 100.0).clamp(0.0, 100.0)));
                        let title = mix.title.clone();
                        let sub = mix.subtitle.clone();
                        let mood = mix.mood.clone();
                        let mix_click = mix;
                        div()
                            .id(("discover-mix-card", i))
                            .key_context(SHORTCUT_CONTEXT)
                            .w(px(208.0))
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
                                    .child(
                                        div()
                                            .px_1p5()
                                            .py(px(1.0))
                                            .rounded_full()
                                            .bg(accent2.alpha(0.16))
                                            .text_xs()
                                            .text_color(accent2)
                                            .child(mood),
                                    )
                                    .when_some(unheard, |row, u| {
                                        row.child(div().text_xs().text_color(accent).child(u))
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
    use rytm_core::{DiscoveryTrack, WsEvent};

    fn feed(ids: &[&str]) -> DiscoveryFeed {
        DiscoveryFeed {
            tracks: ids
                .iter()
                .map(|id| DiscoveryTrack {
                    track: Track {
                        id: (*id).into(),
                        title: format!("Song {id}"),
                        ..Default::default()
                    },
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    fn pick_ids(store: &AppStore) -> Option<Vec<&str>> {
        let feed = store.discover.as_ref()?;
        Some(
            feed.tracks
                .iter()
                .filter(|item| store.discover_visibility.visible(&item.track))
                .map(|item| item.track.id.as_str())
                .collect(),
        )
    }

    fn filters(store: &AppStore) -> DiscoverFilterSnapshot {
        DiscoverFilterSnapshot {
            mode: store.discover_mode.clone(),
            mood: store.discover_mood.clone(),
            new_artists: store.discover_new_artists,
            reroll: store.discover_reroll,
        }
    }

    #[test]
    fn a_discover_answer_older_than_a_hide_is_fetched_again_and_superseded_answers_stay_dropped() {
        let (_runtime, mut store) = recommendations::test_store();
        let snapshot = filters(&store);
        store.discover = Some(feed(&["a", "b"]));
        store.discover_loading = true;
        let requested_at = store.recommendation_generation;
        store.apply_ws_event(WsEvent::RecommendationChanged {
            track: recommendations::hide_target(&feed(&["a"]).tracks[0].track).unwrap(),
            hidden: true,
        });
        assert_eq!(pick_ids(&store), Some(vec!["b"]));

        let stale = || Ok(feed(&["a", "b"]));
        assert!(!finish_discover(
            &mut store,
            1,
            2,
            &snapshot,
            requested_at,
            stale()
        ));
        assert_eq!(pick_ids(&store), Some(vec!["b"]));
        assert!(store.discover_loading);

        assert!(finish_discover(
            &mut store,
            2,
            2,
            &snapshot,
            requested_at,
            stale()
        ));
        assert_eq!(pick_ids(&store), Some(vec!["b"]));
        assert!(store.discover_loading);

        let current = store.recommendation_generation;
        assert!(!finish_discover(
            &mut store,
            3,
            3,
            &snapshot,
            current,
            Ok(feed(&["b", "c"]))
        ));
        assert_eq!(pick_ids(&store), Some(vec!["b", "c"]));
        assert!(!store.discover_loading);
    }

    #[test]
    fn rejects_stale_discover_generation_or_mismatched_filter() {
        let base = DiscoverFilterSnapshot {
            mode: "quick_picks".to_string(),
            mood: None,
            new_artists: false,
            reroll: 0,
        };
        let rerolled = DiscoverFilterSnapshot {
            reroll: 1,
            ..base.clone()
        };
        let jazz = DiscoverFilterSnapshot {
            mood: Some("jazz".to_string()),
            ..base.clone()
        };

        assert!(is_discover_response_current(2, 2, &base, &base));
        assert!(!is_discover_response_current(1, 2, &base, &base));
        assert!(!is_discover_response_current(2, 2, &base, &rerolled));
        assert!(!is_discover_response_current(2, 2, &base, &jazz));
    }
}
