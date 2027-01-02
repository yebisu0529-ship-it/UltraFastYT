//! What this listener heard: the time first, then the plays, the year at a glance, and the artists
//! and songs behind them. Each artist and song opens from here.

use std::collections::HashMap;

use chrono::{Days, NaiveDate, Utc};
use gpui::{
    AnyElement, Bounds, Div, InteractiveElement, IntoElement, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, Window, canvas, div, point, prelude::FluentBuilder as _,
    px, quad, relative, rgb, size,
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
        page::{PageFrame, space},
        parts::{OUTSET, SLIM_COVER, SLIM_ROW, corners, heading, rows},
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
        .h(px(SLIM_ROW))
        .w_full()
        .px(px(OUTSET))
        .rounded(px(corners(&app.active_palette()).control))
        .border_1()
        .border_color(gpui::transparent_black())
        .flex()
        .items_center()
        .gap(px(space::M));
    let place = id.1 + 1;
    pressable(row, id, id.0, name, app, cx).child(
        div()
            .w(px(16.0))
            .flex_none()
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
    let scale = window.scale_factor();

    let figure = |label: &'static str, value: String| {
        div()
            .child(
                div()
                    .text_size(px(32.0))
                    .line_height(px(40.0))
                    .font_semibold()
                    .child(value),
            )
            .child(div().text_sm().text_color(muted).child(label))
    };
    let heard = match stats.total_listen_ms {
        0 => store.t("Nothing yet", "まだありません").to_owned(),
        ms => facts::play_time(ms, locale),
    };
    let layout = StatsLayout::new(app.content_width(window));
    let figures = div()
        .flex()
        .flex_none()
        .map(|figures| {
            if layout.figures_beside {
                figures.w(px(FIGURES)).flex_col().gap(px(space::XL))
            } else {
                figures.gap(px(space::XXXL))
            }
        })
        .child(figure(store.t("Time listened", "再生時間"), heard))
        .child(figure(
            store.t("Plays", "再生回数"),
            plays(locale, stats.total_plays),
        ));

    let palette = app.active_palette();
    let column = |title: &'static str, rows: AnyElement| {
        div()
            .map(|column| {
                if layout.side_by_side {
                    column.flex_1().min_w_0()
                } else {
                    column.w_full()
                }
            })
            .flex()
            .flex_col()
            .gap(px(space::M))
            .child(heading(title, None, &palette))
            .child(rows)
    };
    // How much of the most heard one this is. It leads the eye from a name to its number.
    let bar = |count: u64, most: u64| {
        div()
            .flex_1()
            .min_w_0()
            .when(!layout.bars, |bar| bar.hidden())
            .child(
                div()
                    .h(px(4.0))
                    .rounded_full()
                    .bg(accent.alpha(0.5))
                    .w(relative(
                        (count as f32 / most.max(1) as f32).clamp(0.02, 1.0),
                    )),
            )
    };
    let name_width = |name: Div| {
        if layout.bars {
            name.w(relative(NAME_SHARE)).flex_none()
        } else {
            name.flex_1()
        }
    };
    let count = |plays: String| {
        div()
            .flex_none()
            .min_w(px(COUNT))
            .text_right()
            .text_sm()
            .text_color(muted)
            .child(plays)
    };

    let most = stats.top_artists.first().map_or(0, |row| row.play_count);
    let artists = stats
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
                .child(name_width(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .font_medium()
                        .child(row.artist.clone()),
                ))
                .child(bar(row.play_count, most))
                .child(count(plays(locale, row.play_count)))
        });
    let artists = rows().children(artists).into_any_element();
    let most = stats.top_tracks.first().map_or(0, |row| row.play_count);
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
                .child(pressable_cover(
                    TRACK_GROUP,
                    track,
                    SLIM_COVER,
                    scale,
                    app,
                    cx,
                ))
                .child(name_width(
                    div()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .text_sm()
                                .font_medium()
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
                ))
                .child(bar(row.play_count, most))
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
    let songs = rows().children(songs).into_any_element();

    div()
        .flex()
        .flex_col()
        .gap(px(layout.frame.section))
        .child(
            div()
                .flex()
                .when(!layout.figures_beside, |top| top.flex_col())
                .gap(px(if layout.figures_beside {
                    layout.frame.gutter
                } else {
                    layout.frame.section
                }))
                .child(figures)
                .child(year(stats, layout.day, app, cx)),
        )
        .child(
            div()
                .flex()
                .when(!layout.side_by_side, |columns| columns.flex_col())
                .gap(px(if layout.side_by_side {
                    space::XXXL
                } else {
                    layout.frame.section
                }))
                .child(column(
                    store.t("Top artists", "よく聴くアーティスト"),
                    artists,
                ))
                .child(column(store.t("Top songs", "よく聴く曲"), songs)),
        )
}

/// How the page of statistics divides its width.
#[derive(Clone, Copy, Debug, PartialEq)]
struct StatsLayout {
    frame: PageFrame,
    /// The two figures stand left of the year instead of above it.
    figures_beside: bool,
    /// From the left edge of one day to that of the next. A day is as high as it is wide.
    day: f32,
    side_by_side: bool,
    /// Between a name and its number there is room for a bar.
    bars: bool,
}

const WEEKS: usize = 52;
const DAYS: usize = 7;
const FIGURES: f32 = 200.0;
const LARGEST_DAY: f32 = 28.0;
/// What a name takes of its row when a bar follows it.
const NAME_SHARE: f32 = 0.42;
const COUNT: f32 = 56.0;

impl StatsLayout {
    fn new(content: f32) -> Self {
        let frame = PageFrame::new(content);
        let day = |width: f32| (width / WEEKS as f32).min(LARGEST_DAY);
        // They move beside it where that costs the days nothing one would see.
        let beside = frame.column - FIGURES - frame.gutter;
        let figures_beside = day(beside) >= 18.0;
        let side_by_side = frame.column >= 720.0;
        let list = if side_by_side {
            (frame.column - space::XXXL) / 2.0
        } else {
            frame.column
        };
        Self {
            frame,
            figures_beside,
            day: day(if figures_beside { beside } else { frame.column }),
            side_by_side,
            bars: list >= 480.0,
        }
    }
}

/// A square for every day of the last 52 weeks, brighter with more plays. `day` is the distance
/// from one to the next.
fn year(stats: &ListeningStats, day: f32, app: &UltraFastApp, cx: &AppCx<'_>) -> Div {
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
            let gap = if day < 14.0 { 2.0 } else { 3.0 };
            let side = px((day - gap).max(1.0));
            for (index, color) in colors.into_iter().enumerate() {
                let top_left = bounds.origin
                    + point(
                        px(day * (index / DAYS) as f32),
                        px(day * (index % DAYS) as f32),
                    );
                window.paint_quad(quad(
                    Bounds::new(top_left, size(side, side)),
                    px(day / 6.0),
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
                                .h(px(day))
                                .w_full()
                                .tooltip(move |window, cx| {
                                    Tooltip::new(label.clone()).build(window, cx)
                                })
                        }),
                    )
                }),
        );
    div()
        .w(px(day * WEEKS as f32))
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(space::M))
        .child(heading(
            app.store
                .t("52-week listening activity", "過去52週間の再生状況"),
            None,
            &app.active_palette(),
        ))
        .child(
            div()
                .relative()
                .w_full()
                .h(px(day * DAYS as f32))
                .child(plot)
                .child(marks),
        )
        .child(
            div()
                .flex()
                .justify_between()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(start.to_string())
                .child(today.to_string()),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_is_a_square_one_can_see_and_the_year_ends_where_the_page_ends() {
        for content in 560..=3_000 {
            let layout = StatsLayout::new(content as f32);
            let beside = if layout.figures_beside {
                FIGURES + layout.frame.gutter
            } else {
                0.0
            };
            let year = layout.day * WEEKS as f32;
            assert!(layout.day >= 10.0, "{content}px: {}", layout.day);
            assert!(beside + year <= layout.frame.column + 0.01, "{content}px");
        }
        let full_hd = StatsLayout::new(1_696.0);
        assert!(full_hd.figures_beside && full_hd.bars && full_hd.side_by_side);
    }
}
