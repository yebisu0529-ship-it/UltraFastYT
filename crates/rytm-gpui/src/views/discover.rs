use std::{
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, ObjectFit,
    ParentElement, Rgba, SharedString, StatefulInteractiveElement, Styled, StyledImage, Window,
    div, img, prelude::FluentBuilder as _, px, rgb,
};
use rytm_core::{DiscoveryFeed, DiscoveryTrack, PopularMix, Track};
use rytm_server::EnqueueRequest;

use crate::{
    app::UltraFastApp,
    components::{
        SHORTCUT_CONTEXT, loading,
        names::artist_names,
        track_menu::{TrackMenuExt as _, TrackPlace},
    },
    glass::glass_mode,
    http_client::sized_cover_url,
    i18n::{Locale, Text, tr_pair},
    icons::{IconName, icon},
    state::AppStore,
    theme::RytmThemePalette,
};

use super::{
    home::{SongStyle, activate, over_the_text, song_actions},
    recommendations,
};

/// The two ways the backend looks for songs. Names it does not know mean the first.
const MODES: &[(&str, &str, &str)] = &[
    ("unheard_radar", "New to you", "まだ聴いていない曲"),
    ("taste_bridge", "Close to your taste", "好みに近い曲"),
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

fn mood_name(key: &str, locale: Locale) -> Option<&'static str> {
    MOODS
        .iter()
        .find(|(mood, ..)| *mood == Some(key))
        .map(|&(_, en, ja)| tr_pair(locale, en, ja))
}

/// Why a song was picked, in the listener's words. The backend words its reasons in English for
/// every client. They are read here and nowhere else. `None` when a reason says nothing.
fn picked_because(reason: &str, locale: Locale) -> Option<String> {
    let ja = locale == Locale::Ja;
    if let Some(title) = reason.strip_prefix("Because you listened to ") {
        return Some(if ja {
            format!("「{title}」に近い曲")
        } else {
            reason.to_owned()
        });
    }
    if let Some(artist) = reason.strip_prefix("Taste Bridge from ") {
        return Some(if ja {
            format!("{artist} が好きなら")
        } else {
            format!("If you like {artist}")
        });
    }
    if let Some(search) = reason.strip_prefix("Fresh ") {
        let mood = search.strip_suffix(" discovery")?;
        return mood_name(mood, locale).map(str::to_owned);
    }
    // English nobody translated yet stays out of the Japanese page.
    (!reason.is_empty() && !(ja && reason.is_ascii())).then(|| reason.to_owned())
}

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

fn chip(text: impl Into<SharedString>, color: Rgba, fill: Rgba) -> Div {
    div()
        .min_w_0()
        .px_1p5()
        .py(px(1.0))
        .rounded_full()
        .bg(fill)
        .text_xs()
        .text_color(color)
        .truncate()
        .child(text.into())
}

fn cover(url: Option<String>, glyph: IconName, glyph_size: f32, quiet: Rgba) -> AnyElement {
    match url {
        Some(url) => img(url)
            .size_full()
            .object_fit(ObjectFit::Cover)
            .into_any_element(),
        None => icon(glyph)
            .size(px(glyph_size))
            .text_color(quiet)
            .into_any_element(),
    }
}

fn pick_card(
    idx: usize,
    pick: DiscoveryTrack,
    loaded: bool,
    style: SongStyle<'_>,
    app: &UltraFastApp,
    cx: &mut Context<UltraFastApp>,
) -> AnyElement {
    const GROUP: &str = "discover-pick";
    let palette = style.palette;
    let accent = rgb(palette.accent);
    let bg_hover = rgb(palette.hover);
    let because = picked_because(&pick.reason, style.locale);
    let art = sized_cover_url(&pick.track.thumbnail_url, 52.0, style.scale);
    let track = Rc::new(pick.track);
    let actions = song_actions("disc", idx, &track, style, cx);
    let press = track.clone();
    div()
        .id(("discover-track-card", idx))
        .key_context(SHORTCUT_CONTEXT)
        .group(GROUP)
        .relative()
        .w(px(316.0))
        .p_3()
        .rounded(px(palette.radius_large.max(10) as f32))
        .bg(rgb(palette.elevated))
        .border_1()
        .border_color(if loaded { accent } else { rgb(palette.border) })
        .flex()
        .flex_col()
        .gap_2()
        .cursor_pointer()
        .hover(move |s| s.bg(bg_hover.alpha(0.75)))
        .on_click(cx.listener(move |app, _, _, cx| activate(app, &press, cx)))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2p5()
                .child(
                    div()
                        .size(px(52.0))
                        .flex_none()
                        .rounded(px(8.0))
                        .overflow_hidden()
                        .bg(rgb(palette.well))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(cover(art, IconName::Disc3, 18.0, rgb(palette.muted_text))),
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
                                .text_color(if loaded {
                                    accent
                                } else {
                                    rgb(palette.foreground)
                                })
                                .truncate()
                                .child(track.title.clone()),
                        )
                        .child(
                            artist_names(("discover-artist", idx), &*track, cx)
                                .text_xs()
                                .text_color(rgb(palette.muted_text)),
                        ),
                ),
        )
        .when(pick.is_new_artist || because.is_some(), |card| {
            card.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .when(pick.is_new_artist, |chips| {
                        let label = tr_pair(style.locale, "New artist", "初めてのアーティスト");
                        chips.child(chip(label, accent, accent.alpha(0.18)).flex_none())
                    })
                    .when_some(because, |chips, because| {
                        chips.child(chip(
                            because,
                            rgb(palette.secondary_text),
                            rgb(palette.panel),
                        ))
                    }),
            )
        })
        .child(
            over_the_text(actions, GROUP, style)
                .top(px(24.0))
                .right(px(10.0)),
        )
        .track_menu(&track, TrackPlace::Recommendation, app, cx)
}

fn mix_card(
    idx: usize,
    mix: PopularMix,
    style: SongStyle<'_>,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let palette = style.palette;
    let accent = rgb(palette.accent);
    let accent2 = rgb(palette.secondary_accent);
    let bg_hover = rgb(palette.hover);
    let quiet = rgb(palette.muted_text);
    let art = sized_cover_url(&mix.thumbnail_url, 188.0, style.scale);
    let unheard = mix.unheard_ratio.map(|ratio| {
        let percent = (ratio * 100.0).clamp(0.0, 100.0);
        match style.locale {
            Locale::En => format!("{percent:.0}% new to you"),
            Locale::Ja => format!("初めての曲 {percent:.0}%"),
        }
    });
    let mood = mood_name(&mix.mood, style.locale);
    let (title, subtitle) = (mix.title.clone(), mix.subtitle.clone());
    div()
        .id(("discover-mix-card", idx))
        .key_context(SHORTCUT_CONTEXT)
        .w(px(208.0))
        .p_2p5()
        .rounded(px(palette.radius_large.max(10) as f32))
        .bg(rgb(palette.elevated))
        .border_1()
        .border_color(rgb(palette.border))
        .flex()
        .flex_col()
        .gap_2()
        .cursor_pointer()
        .hover(move |s| s.bg(bg_hover.alpha(0.75)).border_color(accent.alpha(0.6)))
        .on_click(cx.listener(move |app, _, _, cx| play_mix(app, mix.clone(), cx)))
        .child(
            div()
                .relative()
                .w_full()
                .aspect_square()
                .rounded(px(6.0))
                .overflow_hidden()
                .bg(rgb(palette.well))
                .flex()
                .items_center()
                .justify_center()
                .child(cover(art, IconName::Radio, 24.0, quiet))
                .child(
                    div()
                        .absolute()
                        .bottom_2()
                        .right_2()
                        .size(px(28.0))
                        .rounded_full()
                        .bg(accent)
                        .text_color(rgb(palette.on_accent))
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
                .text_color(rgb(palette.foreground))
                .truncate()
                .child(title),
        )
        .when(!subtitle.is_empty(), |card| {
            card.child(div().text_xs().text_color(quiet).truncate().child(subtitle))
        })
        .when(mood.is_some() || unheard.is_some(), |card| {
            card.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .children(mood.map(|mood| chip(mood, accent2, accent2.alpha(0.16))))
                    .children(unheard.map(|unheard| {
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(accent)
                            .child(unheard)
                    })),
            )
        })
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

    let style = SongStyle {
        palette: &palette,
        glass: glass_mode(app),
        scale,
        locale: app.store.locale,
        hide_label: recommendations::hide_label(&app.store),
    };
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
        .map(|f| match app.store.locale {
            Locale::En => format!("{} songs you know left out", f.excluded_known_count),
            Locale::Ja => format!("聴いた曲 {} 曲を除外", f.excluded_known_count),
        });

    let other_songs = app.store.t("Show other songs", "ほかの曲を見る");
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
                    "Songs you haven't heard yet and artists new to you",
                    "まだ聴いていない曲や、初めてのアーティストに出会えます",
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
                .child(other_songs),
        );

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
                .child(app.store.t("New artists only", "初めてのアーティストだけ")),
        );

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
                    "Looking for songs you haven't heard…",
                    "まだ聴いていない曲を探しています…",
                ),
                ("Almost there…", "もうすぐ表示します…"),
            ],
        );
        return page
            .child(loading::music_loading_card(
                phase,
                &palette,
                app.store.t("Finding new music", "新しい曲を探しています"),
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
                            "No songs match these choices",
                            "条件に合う曲が見つかりませんでした",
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
                                .child(other_songs),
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
                                        .child(app.store.t("Picked for you", "おすすめの曲")),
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
                            .map(|(i, pick)| {
                                let loaded = current_id.as_deref() == Some(pick.track.id.as_str());
                                pick_card(i, pick, loaded, style, app, cx)
                            }),
                    ),
                ),
        );
    }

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
                                    app.store
                                        .t("Mixes for every mood", "気分に合わせたミックス"),
                                ),
                        ),
                )
                .child(
                    div().flex().flex_wrap().gap_3().children(
                        data.mixes
                            .into_iter()
                            .take(12)
                            .enumerate()
                            .map(|(i, mix)| mix_card(i, mix, style, cx)),
                    ),
                ),
        );
    }

    page
}

#[cfg(test)]
mod tests {
    use super::*;
    use rytm_core::WsEvent;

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
    fn a_reason_is_told_in_the_listeners_language_or_not_at_all() {
        let ja = |reason: &str| picked_because(reason, Locale::Ja);
        assert_eq!(
            ja("Because you listened to 踊り子").as_deref(),
            Some("「踊り子」に近い曲")
        );
        assert_eq!(
            ja("Taste Bridge from Vaundy").as_deref(),
            Some("Vaundy が好きなら")
        );
        assert_eq!(
            ja("Fresh night-drive discovery").as_deref(),
            Some("ナイトドライブ")
        );
        assert_eq!(ja("雨の日に").as_deref(), Some("雨の日に"));
        for empty in [
            "",
            "Fresh discovery radar",
            "Fresh all discovery",
            "Some new reason",
        ] {
            assert_eq!(ja(empty), None, "{empty}");
        }

        let en = |reason: &str| picked_because(reason, Locale::En);
        assert_eq!(en("Fresh discovery radar"), None);
        assert_eq!(
            en("Because you listened to Harbour").as_deref(),
            Some("Because you listened to Harbour")
        );
        assert_eq!(en("Some new reason").as_deref(), Some("Some new reason"));
        for locale in Locale::all() {
            assert_eq!(mood_name("all", locale), None);
            assert!(mood_name("jazz", locale).is_some());
        }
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
