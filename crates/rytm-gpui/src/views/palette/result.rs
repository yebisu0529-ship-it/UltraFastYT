//! How one search result looks: a large card for the best match, a cover with two lines for
//! media, one line for everything else.

use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, ObjectFit,
    ParentElement, StatefulInteractiveElement, Styled, StyledImage, div, img,
    prelude::FluentBuilder as _, px, rgb,
};
use gpui_component::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
};
use rytm_core::Track;

use super::{Action, ResultRow, Section, execute, format_mmss, is_current_search};
use crate::{
    app::UltraFastApp,
    components::{
        cover_flow::missing_cover,
        names,
        page::space,
        parts::{LENGTH, SLIM_COVER, SLIM_ROW},
        track_menu::{TrackPlace, queue_track, track_menu_button, with_track_menu},
    },
    http_client::{sized_cover_url, track_cover_url},
    icons::{IconName, icon},
    views::home::queueing::QueueAction,
};

const TOP_COVER: f32 = 64.0;
pub(super) const TOP_ROW: f32 = 88.0;

#[derive(Clone, Copy)]
pub(super) struct Style {
    pub(super) generation: u64,
    /// The search box over the list has the keyboard. Without it the list only shows.
    pub(super) active: bool,
    pub(super) scale: f32,
}

pub(super) fn row(
    app: &UltraFastApp,
    row: ResultRow,
    selected: bool,
    style: Style,
    cx: &Context<UltraFastApp>,
) -> AnyElement {
    let hover = cx.theme().accent;
    let frame = div()
        .id(row.action.element_id())
        .flex()
        .items_center()
        .gap(px(space::HAIR))
        .pr(px(space::S))
        .h(px(if row.section == Section::Top {
            TOP_ROW
        } else {
            SLIM_ROW
        }))
        .rounded_md()
        .when(selected, |row| row.bg(hover))
        .hover(move |row| row.bg(hover))
        .map(|frame| {
            if row.section == Section::Top {
                let palette = app.active_palette();
                frame.rounded_lg().border_1().border_color(rgb(if selected {
                    palette.accent
                } else {
                    palette.border
                }))
            } else {
                frame
            }
        })
        .child(body(app, &row, selected, style, cx));
    match &row.song {
        Some(track) => {
            let row = frame.children(song_actions(app, track, style, cx));
            with_track_menu(row, track, TrackPlace::List, cx)
        }
        None => frame.into_any_element(),
    }
}

/// What a press on the row runs.
fn body(
    app: &UltraFastApp,
    row: &ResultRow,
    selected: bool,
    style: Style,
    cx: &Context<UltraFastApp>,
) -> AnyElement {
    let action = row.action.clone();
    let body = div()
        .id("play-result")
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap_3()
        .cursor_pointer()
        .on_click(cx.listener(move |app, _, window, cx| {
            if style.active && is_current_search(&app.store, style.generation) {
                execute(app, action.clone(), window, cx);
            }
        }));
    if row.section == Section::Top {
        body.p_3()
            .child(picture(app, row, TOP_COVER, style, cx))
            .child(text(app, row, true, cx))
            .children(time(row, cx))
            .when(row.song.is_none(), |body| {
                body.child(
                    icon(IconName::ChevronRight)
                        .size(px(18.0))
                        .text_color(cx.theme().muted_foreground),
                )
            })
            .into_any_element()
    } else if row.picture.is_some() {
        body.px(px(space::M))
            .child(picture(app, row, SLIM_COVER, style, cx))
            .child(text(app, row, false, cx))
            .children(time(row, cx))
            .into_any_element()
    } else {
        let enter = row.section == Section::Link && selected;
        body.px(px(space::M))
            .child(icon(row.icon).small().when(enter, |icon| {
                icon.text_color(rgb(app.active_palette().accent))
            }))
            .child(div().flex_1().min_w_0().truncate().child(row.title.clone()))
            .child(
                div()
                    .max_w(px(200.0))
                    .truncate()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(if enter {
                        "Enter  ↵".to_owned()
                    } else {
                        row.detail.clone()
                    }),
            )
            .into_any_element()
    }
}

fn picture(
    app: &UltraFastApp,
    row: &ResultRow,
    side: f32,
    style: Style,
    cx: &Context<UltraFastApp>,
) -> Div {
    let url = match &row.song {
        Some(track) => track_cover_url(track, side, style.scale),
        None => row
            .picture
            .as_deref()
            .and_then(|url| sized_cover_url(url, side, style.scale)),
    };
    let radius = match row.action {
        Action::Artist(_) => side / 2.0,
        _ => (side / 8.0).max(4.0),
    };
    let palette = app.active_palette();
    let frame = div()
        .relative()
        .flex_none()
        .size(px(side))
        .rounded(px(radius))
        .overflow_hidden()
        .bg(rgb(palette.well))
        .flex()
        .items_center()
        .justify_center()
        .child(
            icon(row.icon)
                .size(px((side * 0.4).round()))
                .text_color(cx.theme().muted_foreground),
        );
    let sleeve = row.song.as_ref().map(|track| track.id.clone());
    match url {
        Some(url) => frame.child(
            img(url)
                .absolute()
                .inset_0()
                .size_full()
                .rounded(px(radius))
                .object_fit(ObjectFit::Cover),
        ),
        None => frame.children(sleeve.map(|id| missing_cover(&id))),
    }
}

fn text(app: &UltraFastApp, row: &ResultRow, large: bool, cx: &Context<UltraFastApp>) -> Div {
    let kind = (row.section == Section::Top)
        .then(|| match row.action {
            Action::Track(_) => Some(app.store.t("Song", "曲")),
            Action::Artist(_) => Some(app.store.t("Artist", "アーティスト")),
            _ => None,
        })
        .flatten()
        .filter(|kind| *kind != row.detail);
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .truncate()
                .map(|title| {
                    if large {
                        title.text_lg().font_weight(FontWeight::SEMIBOLD)
                    } else {
                        title.text_sm()
                    }
                })
                .child(row.title.clone()),
        )
        .child(
            div()
                .flex()
                .min_w_0()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .children(kind.map(|kind| div().flex_none().child(format!("{kind} · "))))
                .child(match &row.song {
                    Some(track) => {
                        names::artist_names("result-artists", track, cx).into_any_element()
                    }
                    None => div()
                        .min_w_0()
                        .truncate()
                        .child(row.detail.clone())
                        .into_any_element(),
                }),
        )
}

fn time(row: &ResultRow, cx: &Context<UltraFastApp>) -> Option<Div> {
    (row.duration_ms > 0).then(|| {
        div()
            .w(px(LENGTH))
            .flex_none()
            .text_right()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(format_mmss(row.duration_ms))
    })
}

fn song_actions(
    app: &UltraFastApp,
    track: &Track,
    style: Style,
    cx: &Context<UltraFastApp>,
) -> impl Iterator<Item = Button> {
    let locale = app.store.locale;
    let queue = [
        ("queue-next", QueueAction::PlayNext),
        ("queue-last", QueueAction::AddToEnd),
    ]
    .map(|(id, action)| {
        let track = track.clone();
        Button::new(id)
            .ghost()
            .xsmall()
            .icon(icon(action.glyph()))
            .accessibility_label(action.label(locale))
            .tooltip(action.label(locale))
            .on_click(cx.listener(move |app, _, _, cx| {
                if style.active && is_current_search(&app.store, style.generation) {
                    queue_track(app, track.clone(), action, cx);
                }
            }))
    });
    queue.into_iter().chain([track_menu_button(
        "queue-more",
        track,
        TrackPlace::List,
        app,
        cx,
    )])
}

/// The place of the best match while it is still being looked for, under its section title.
pub(super) fn awaited_top(app: &UltraFastApp, title: Div) -> Div {
    let palette = app.active_palette();
    let bar = |width: f32, height: f32| {
        div()
            .w(px(width))
            .h(px(height))
            .rounded(px(4.0))
            .bg(rgb(palette.panel))
    };
    div().child(title).child(
        div()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(rgb(palette.border))
            .flex()
            .items_center()
            .gap_3()
            .child(bar(TOP_COVER, TOP_COVER).rounded(px(8.0)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(bar(168.0, 16.0))
                    .child(bar(104.0, 10.0)),
            ),
    )
}
