//! What this listener heard: the time first, then the plays, the year at a glance, and the artists
//! and songs behind them. Each artist and song opens from here.

use std::collections::HashMap;

use chrono::{Days, NaiveDate, Utc};
use gpui::{
    Bounds, Div, InteractiveElement, ParentElement, Stateful, StatefulInteractiveElement, Styled,
    Window, canvas, div, point, prelude::FluentBuilder as _, px, quad, rgb, size,
};
use gpui_component::{ActiveTheme, StyledExt, tooltip::Tooltip};
use rytm_core::ListeningStats;

use super::{
    AppCx,
    rows::{empty, is_loaded, pressable, pressable_cover},
};
use crate::{
    app::UltraFastApp,
    components::{
        names::artist_names,
        track_menu::{TrackMenuExt as _, TrackPlace, track_menu_button},
    },
    i18n::{Locale, Text},
    navigation,
    theme::{mix_accent, theme},
    views::{facts, home::activate},
};

const ARTIST_GROUP: &str = "stats-artist";
const TRACK_GROUP: &str = "stats-track";
const TOP: usize = 10;
/// Narrower than this, the artists stand above the songs.
const SIDE_BY_SIDE_FROM: f32 = 640.0;

fn plays(locale: Locale, count: u64) -> String {
    match (locale, count) {
        (Locale::Ja, _) => format!("{count}回"),
        (Locale::En, 1) => "1 play".to_owned(),
        (Locale::En, _) => format!("{count} plays"),
    }
}

/// One line of a ranking. The name opens or plays, the count stands at the end.
fn rank(
    id: (&'static str, usize),
    name: String,
    app: &UltraFastApp,
    cx: &AppCx<'_>,
) -> Stateful<Div> {
    let row = div()
        .h(px(48.0))
        .w_full()
        .px_2()
        .rounded(px(6.0))
        .border_1()
        .border_color(gpui::transparent_black())
        .flex()
        .items_center()
        .gap_3();
    let place = id.1 + 1;
    pressable(row, id, id.0, name, app, cx).child(
        div()
            .w(px(20.0))
            .flex_none()
            .text_right()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(place.to_string()),
    )
}

pub(super) fn page(app: &UltraFastApp, window: &Window, cx: &mut AppCx<'_>) -> Div {
    let store = &app.store;
    let Some(stats) = &store.stats else {
        return empty(
            store.t(
                "Listening stats are unavailable",
                "再生統計を取得できません",
            ),
            cx,
        );
    };
    let locale = store.locale;
    let muted = cx.theme().muted_foreground;
    let accent = rgb(app.active_palette().accent);
    let side_by_side = app.content_width(window) >= SIDE_BY_SIDE_FROM;
    let scale = window.scale_factor();

    let figure = |label: &'static str, value: String| {
        div()
            .flex_1()
            .p_4()
            .rounded_lg()
            .bg(cx.theme().muted)
            .child(div().text_sm().text_color(muted).child(label))
            .child(div().text_2xl().child(value))
    };
    let heard = match stats.total_listen_ms {
        0 => store.t("Nothing yet", "まだありません").to_owned(),
        ms => facts::play_time(ms, locale),
    };
    let figures = div()
        .flex()
        .gap_3()
        .child(figure(store.t("Time listened", "再生時間"), heard))
        .child(figure(
            store.t("Plays", "再生回数"),
            plays(locale, stats.total_plays),
        ));

    let column = |title: &'static str| {
        div()
            .map(|column| {
                if side_by_side {
                    column.flex_1().min_w_0()
                } else {
                    column.w_full()
                }
            })
            .flex()
            .flex_col()
            .child(div().px_2().pb_1().font_semibold().child(title))
    };
    let count = |plays: String| div().flex_none().text_sm().text_color(muted).child(plays);

    let artists = column(store.t("Top artists", "よく聴くアーティスト")).children(
        stats
            .top_artists
            .iter()
            .filter(|row| !row.artist.trim().is_empty())
            .take(TOP)
            .enumerate()
            .map(|(index, row)| {
                let name = row.artist.clone();
                rank((ARTIST_GROUP, index), name.clone(), app, cx)
                    .on_click(cx.listener(move |app, _, window, cx| {
                        navigation::open_artist(app, None, name.clone(), window, cx);
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(row.artist.clone()),
                    )
                    .child(count(plays(locale, row.play_count)))
            }),
    );
    let songs: Vec<_> = stats
        .top_tracks
        .iter()
        .take(TOP)
        .enumerate()
        .map(|(index, row)| {
            let track = &row.track;
            let press = track.clone();
            let loaded = is_loaded(store, track);
            let name = format!("{} {}", store.tr(Text::Play), track.title);
            rank((TRACK_GROUP, index), name, app, cx)
                .on_click(cx.listener(move |app, _, _, cx| activate(app, &press, cx)))
                .child(pressable_cover(TRACK_GROUP, track, 36.0, scale, app, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .when(loaded, |title| title.text_color(accent))
                                .child(track.title.clone()),
                        )
                        .when(!track.artist.is_empty(), |text| {
                            text.child(
                                artist_names(("stats-track-artist", index), track, cx)
                                    .text_xs()
                                    .text_color(muted),
                            )
                        }),
                )
                .child(count(plays(locale, row.play_count)))
                .child(track_menu_button(
                    ("stats-track-more", index),
                    track,
                    TrackPlace::List,
                    app,
                    cx,
                ))
                .track_menu(track, TrackPlace::List, app, cx)
        })
        .collect();

    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(figures)
        .child(year(stats, app, cx))
        .child(
            div()
                .flex()
                .when(!side_by_side, |columns| columns.flex_col())
                .gap_5()
                .child(artists)
                .child(column(store.t("Top songs", "よく聴く曲")).children(songs)),
        )
}

/// A square for every day of the last 52 weeks, brighter with more plays.
fn year(stats: &ListeningStats, app: &UltraFastApp, cx: &AppCx<'_>) -> Div {
    const WEEKS: usize = 52;
    const DAYS: usize = 7;
    const ROW: f32 = 14.;
    let locale = app.store.locale;
    let today = Utc::now().date_naive();
    let start = today - Days::new((WEEKS * DAYS - 1) as u64);
    let counts: HashMap<NaiveDate, u64> = stats
        .daily_counts
        .iter()
        .filter_map(|entry| {
            NaiveDate::parse_from_str(&entry.date, "%Y-%m-%d")
                .ok()
                .map(|date| (date, entry.play_count))
        })
        .collect();
    let cells: Vec<_> = (0..WEEKS * DAYS)
        .map(|day| {
            let date = start + Days::new(day as u64);
            (date, counts.get(&date).copied().unwrap_or_default())
        })
        .collect();
    let max = cells
        .iter()
        .map(|(_, count)| *count)
        .max()
        .unwrap_or(0)
        .max(1) as f32;
    let palette = theme(&app.store.config.theme);
    let colors: Vec<_> = cells
        .iter()
        .map(|(_, count)| {
            if *count == 0 {
                rgb(palette.well)
            } else {
                rgb(mix_accent(
                    palette.well,
                    palette.accent,
                    0.24 + 0.76 * (*count as f32 / max).sqrt(),
                ))
            }
        })
        .collect();
    let plot = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let column = bounds.size.width / WEEKS as f32;
            for (index, color) in colors.into_iter().enumerate() {
                let top_left = bounds.origin
                    + point(
                        column * (index / DAYS) as f32 + px(1.),
                        px(ROW * (index % DAYS) as f32 + 1.),
                    );
                let rect = Bounds::new(top_left, size((column - px(2.)).max(px(1.)), px(ROW - 2.)));
                window.paint_quad(quad(
                    rect,
                    px(2.5),
                    color,
                    px(0.),
                    gpui::transparent_black(),
                    gpui::BorderStyle::Solid,
                ));
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full();
    let marks =
        div().relative().size_full().flex().children(
            cells
                .as_chunks::<DAYS>()
                .0
                .iter()
                .enumerate()
                .map(|(col, week)| {
                    div().flex_1().min_w_0().flex().flex_col().children(
                        week.iter().enumerate().map(|(row, (date, count))| {
                            let label = format!("{date} · {}", plays(locale, *count));
                            div()
                                .id(("listening-cell", col * DAYS + row))
                                .h(px(ROW))
                                .w_full()
                                .tooltip(move |window, cx| {
                                    Tooltip::new(label.clone()).build(window, cx)
                                })
                        }),
                    )
                }),
        );
    div()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .child(
            div().pb_3().child(
                app.store
                    .t("52-week listening activity", "過去52週間の再生状況"),
            ),
        )
        .child(
            div()
                .relative()
                .w_full()
                .h(px(ROW * DAYS as f32))
                .child(plot)
                .child(marks),
        )
        .child(
            div()
                .pt_2()
                .flex()
                .justify_between()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(start.to_string())
                .child(today.to_string()),
        )
}
