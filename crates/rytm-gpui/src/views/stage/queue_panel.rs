//! The queue as a panel beside the player and as a drawer over any page.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, Div, InteractiveElement, IntoElement, MouseButton, ObjectFit,
    ParentElement, ScrollStrategy, Styled, StyledImage, Window, div, img, px, rgb, svg,
    uniform_list,
};
use gpui_component::{
    Disableable, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    scroll::Scrollbar,
    switch::Switch,
};
use rytm_core::{RepeatMode, Track};

use super::{
    CROSSHAIR, active_palette, gradient, queue_filter,
    queue_rows::{Line, QueuePlace, QueueRows},
    queue_undo,
};
use crate::{
    app::UltraFastApp,
    components::{
        cover_flow::missing_cover,
        names,
        page::space,
        parts::{CONTROL, SLIM_COVER, SLIM_ROW, corners},
        track_menu::{TrackPlace, track_menu_button, with_track_menu},
    },
    glass::{self, Surface},
    i18n::Text,
    icons::{IconName, icon},
    state::AppStore,
    theme::RytmThemePalette,
};

const TRASH2: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18M19 6v14a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V6m3 0V4a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v2m-6 4v7m4-7v7"/></svg>"#;

const HOVER: &str = "queue-row";

pub(crate) fn queue_heading(app: &UltraFastApp, cx: &Context<UltraFastApp>) -> AnyElement {
    let queue = &app.store.playback.queue;
    let count = queue.items.len();
    let current = queue.current_index.filter(|&index| index < count);
    let locate = app.store.t("Show current track", "現在の曲を表示");
    div()
        .flex()
        .min_h(px(CONTROL))
        .when(app.store.queue_open, |el| el.flex_1().mr_2())
        .when(!app.store.queue_open, |el| el.w_full().flex_none())
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(16.0))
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

/// What happens when the queue runs out, in one line.
fn autoplay_note(store: &AppStore) -> &'static str {
    let queue = &store.playback.queue;
    match (queue.autoplay_radio, queue.repeat) {
        (false, RepeatMode::Off) => {
            store.t("Stops at the end of the queue", "キューの最後で止まります")
        }
        (true, RepeatMode::Off) => store.t(
            "Similar songs follow when the queue ends",
            "キューが終わると、似た曲が続きます",
        ),
        (_, RepeatMode::All | RepeatMode::One) => store.t(
            "Repeat is on, so nothing is added",
            "リピート中は曲を足しません",
        ),
    }
}

/// The switch for what follows the queue. It stays on screen while the queue is empty.
fn autoplay_switch(app: &UltraFastApp, cx: &Context<UltraFastApp>) -> Div {
    let store = &app.store;
    let p = active_palette(app);
    let label = store.t("Autoplay", "自動再生");
    div()
        .flex()
        .flex_none()
        .w_full()
        .items_center()
        .gap_3()
        .pb_3()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(div().text_sm().child(label))
                .child(
                    div()
                        .text_xs()
                        .line_height(px(15.0))
                        .text_color(rgb(p.muted_text))
                        .child(autoplay_note(store)),
                ),
        )
        .child(
            Switch::new("queue-autoplay")
                .small()
                .checked(store.playback.queue.autoplay_radio)
                .accessibility_label(label)
                .on_change(cx.listener(|app, on: &bool, _, cx| set_autoplay(app, *on, cx))),
        )
}

fn set_autoplay(app: &mut UltraFastApp, on: bool, cx: &mut Context<UltraFastApp>) {
    app.store.playback.queue.autoplay_radio = on;
    app.run_backend_with_err(
        move |backend| async move { backend.set_autoplay(on).await },
        move |app, queue, _| {
            app.store.config.autoplay_radio = queue.autoplay_radio;
            app.store.playback.queue = queue;
        },
        move |app, _| app.store.playback.queue.autoplay_radio = !on,
        cx,
    );
    cx.notify();
}

pub(crate) fn render_queue_drawer(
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
    let filtered = hits.is_some();
    let rows = QueueRows::new(&app.store.playback.queue, hits);
    if !filtered && app.queue_scroll_target != current {
        if let Some(position) = current.and_then(|index| rows.position_of(index)) {
            if app.queue_scroll_target.is_none() {
                app.queue_scroll
                    .scroll_to_item_strict(position, ScrollStrategy::Center);
            } else {
                app.queue_scroll
                    .scroll_to_item(position, ScrollStrategy::Center);
            }
        }
        app.queue_scroll_target = current;
    }
    let panel = div()
        .id("stage-queue-list")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(autoplay_switch(app, cx))
        .children(bar);
    if item_count == 0 {
        return panel
            .child(
                div().py_3().text_sm().text_color(rgb(p.muted_text)).child(
                    app.store
                        .t("The queue is empty.", "キューに曲がありません。"),
                ),
            )
            .into_any_element();
    }
    let shown = rows.len();
    if shown == 0 {
        return panel.child(queue_filter::no_match(app)).into_any_element();
    }
    let look = RowLook {
        index_width: (6.0 * (item_count.ilog10() + 1) as f32).max(17.0),
        filtered,
        selected,
    };
    let scroll_handle = app.queue_scroll.clone();
    let list = uniform_list(
        "stage-queue-virtual",
        shown,
        cx.processor(move |app, range: std::ops::Range<usize>, window, cx| {
            let next = crate::components::dock::next_queued_index(&app.store.playback);
            range
                .filter_map(|position| rows.line_at(position))
                .filter_map(|line| match line {
                    Line::Song(index) => song_row(app, index, next, look, window, cx),
                    Line::RadioStart => Some(note(
                        app,
                        app.store.t("Autoplay from here", "ここから自動再生"),
                    )),
                    Line::RadioAhead => Some(note(
                        app,
                        app.store
                            .t("Similar songs follow", "このあと、似た曲が続きます"),
                    )),
                })
                .collect()
        }),
    )
    .size_full()
    .track_scroll(&scroll_handle);
    panel
        .child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .pt_1()
                .border_t_1()
                .border_color(rgb(p.border))
                .child(list)
                .when(scroll_handle.is_scrolled_to_end() == Some(false), |view| {
                    let panel = gpui::Hsla::from(rgb(p.panel));
                    view.child(
                        div()
                            .absolute()
                            .bottom_0()
                            .w_full()
                            .h(px(space::XXXL))
                            .bg(gradient(180.0, panel.opacity(0.0), panel)),
                    )
                })
                .child(Scrollbar::vertical(&scroll_handle).viewport_from_layout()),
        )
        .into_any_element()
}

/// A quiet line between songs, as high as one of them.
fn note(app: &UltraFastApp, text: &'static str) -> AnyElement {
    let p = active_palette(app);
    let rule = || div().flex_1().h(px(1.0)).bg(rgb(p.border));
    div()
        .h(px(SLIM_ROW))
        .w_full()
        .pr(px(7.0))
        .flex()
        .items_center()
        .gap_2()
        .text_xs()
        .text_color(rgb(p.muted_text))
        .child(rule())
        .child(
            icon(IconName::Radio)
                .size(px(12.0))
                .text_color(rgb(p.muted_text)),
        )
        .child(div().flex_none().child(text))
        .child(rule())
        .into_any_element()
}

#[derive(Clone, Copy)]
struct RowLook {
    index_width: f32,
    filtered: bool,
    /// The queue index the arrow keys stand on while searching.
    selected: Option<usize>,
}

fn song_row(
    app: &UltraFastApp,
    index: usize,
    next: Option<usize>,
    look: RowLook,
    window: &Window,
    cx: &Context<UltraFastApp>,
) -> Option<AnyElement> {
    let p = active_palette(app);
    let queue = &app.store.playback.queue;
    let track = queue.items.get(index)?;
    let current = queue.current_index == Some(index);
    let place = QueuePlace::new(queue, index);
    let song = Song {
        track,
        place,
        current,
        next: !current && next == Some(index),
    };
    let filtered = look.filtered;
    let row = div()
        .group(HOVER)
        .relative()
        .flex()
        .size_full()
        .min_w_0()
        .items_center()
        .gap_1()
        .p_1()
        .rounded(px(8.0))
        .when(filtered, |row| {
            row.border_1()
                .border_color(rgb(p.accent).alpha(if look.selected == Some(index) {
                    0.86
                } else {
                    0.0
                }))
        })
        .when(current, |row| row.bg(rgb(p.accent).alpha(0.13)))
        .when(!current, |row| {
            row.hover(|s| s.bg(rgb(p.hover).alpha(0.56)))
        })
        .child(play_button(app, song, look, window.scale_factor(), cx))
        .child(row_actions(app, &p, place, filtered, cx))
        .child(track_menu_button(
            ("stage-queue-more", index),
            track,
            TrackPlace::Queue(place),
            app,
            cx,
        ));
    Some(
        div()
            .h(px(SLIM_ROW))
            .pr(px(7.0))
            .child(with_track_menu(row, track, TrackPlace::Queue(place), cx))
            .into_any_element(),
    )
}

struct Song<'a> {
    track: &'a Track,
    place: QueuePlace,
    current: bool,
    next: bool,
}

/// What a press on the row plays.
fn play_button(
    app: &UltraFastApp,
    song: Song<'_>,
    look: RowLook,
    scale: f32,
    cx: &Context<UltraFastApp>,
) -> Button {
    let Song {
        track,
        place,
        current,
        next,
    } = song;
    let index = place.index();
    let p = active_palette(app);
    let filtered = look.filtered;
    let label = format!(
        "{} {} · {}",
        app.store.tr(Text::Play),
        index + 1,
        track.title
    );
    let sleeve = match crate::http_client::sized_cover_url(&track.thumbnail_url, SLIM_COVER, scale)
    {
        Some(url) => img(url)
            .size_full()
            .object_fit(ObjectFit::Cover)
            .into_any_element(),
        None => missing_cover(&track.id),
    };
    let accent_when = |on: bool, other: u32| rgb(if on { p.accent } else { other });
    Button::new(("stage-queue-play", index))
        .ghost()
        .h_auto()
        .flex_1()
        .min_w_0()
        .px_1()
        .py_1()
        .accessibility_label(label)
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
                        .w(px(look.index_width))
                        .text_right()
                        .text_xs()
                        .text_color(accent_when(current, p.muted_text))
                        .child((index + 1).to_string()),
                )
                .child(
                    div()
                        .size(px(SLIM_COVER))
                        .flex_none()
                        .overflow_hidden()
                        .rounded(px(corners(&p).thumb))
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
                                .text_size(px(14.0))
                                .font_medium()
                                .text_color(accent_when(current, p.foreground))
                                .child(track.title.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .min_w_0()
                                .text_xs()
                                .text_color(rgb(p.muted_text))
                                .when(next, |line| {
                                    line.child(
                                        div()
                                            .flex_none()
                                            .text_color(rgb(p.accent))
                                            .child(app.store.t("Next · ", "次の曲 · ")),
                                    )
                                })
                                .child(names::artist_names(("queue-artists", index), track, cx)),
                        ),
                ),
        )
        .on_click(cx.listener(move |app, _, window, cx| {
            app.playback(place.jump(), cx);
            if filtered {
                queue_filter::finish(app, Some(index), window, cx);
            }
        }))
}

/// Move up, move down and remove. They wait over the end of the text until the pointer or the
/// keyboard is on them, so a narrow panel keeps its room for the title.
fn row_actions(
    app: &UltraFastApp,
    p: &RytmThemePalette,
    place: QueuePlace,
    filtered: bool,
    cx: &Context<UltraFastApp>,
) -> Div {
    let store = &app.store;
    let queue = &store.playback.queue;
    let index = place.index();
    let mode = store.config.glass_mode;
    let backing = if mode.is_glass() {
        glass::surface(p, mode, Surface::Overlay)
    } else {
        rgb(p.hover).into()
    };
    let shown_when_needed = |button: Button| {
        button
            .ghost()
            .xsmall()
            .compact()
            .opacity(0.0)
            .group_hover(HOVER, |button| button.opacity(1.0))
            .focus_visible(|button| button.opacity(1.0))
    };
    let moves = [
        (
            "stage-queue-up",
            index.checked_sub(1),
            IconName::ChevronUp,
            store.t("Move up", "上へ移動"),
        ),
        (
            "stage-queue-down",
            (index + 1 < queue.items.len()).then_some(index + 1),
            IconName::ChevronDown,
            store.t("Move down", "下へ移動"),
        ),
    ]
    .into_iter()
    .filter(|_| !filtered)
    .map(|(id, target, glyph, label)| {
        shown_when_needed(Button::new((id, index)))
            .icon(glyph)
            .disabled(target.is_none())
            .tooltip(label)
            .accessibility_label(label)
            .on_click(cx.listener(move |app, _, _, cx| {
                if let Some(target) = target {
                    app.run_backend(
                        move |backend| async move { place.move_to(target, &*backend).await },
                        |_, _, _| {},
                        cx,
                    );
                }
            }))
    });
    let remove = store.t("Remove from queue", "キューから外す");
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .right(px(26.0))
        .flex()
        .items_center()
        .child(
            div()
                .flex()
                .items_center()
                .rounded(px(6.0))
                .group_hover(HOVER, move |bar| bar.bg(backing))
                // The play button lies underneath and would hear the same press.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .children(moves)
                .child(
                    shown_when_needed(Button::new(("stage-queue-remove", index)))
                        .accessibility_label(remove)
                        .tooltip(remove)
                        .child(
                            svg()
                                .data(TRASH2)
                                .size(px(13.0))
                                .text_color(rgb(p.muted_text)),
                        )
                        .on_click(cx.listener(move |app, event: &ClickEvent, window, cx| {
                            if event.click_count() == 1 {
                                queue_undo::remove(app, place, window, cx);
                            }
                        })),
                ),
        )
}

/// The list for one queue snapshot and search, for scrolling to a song from elsewhere.
pub(super) fn rows_of(app: &UltraFastApp, hits: Option<Rc<[u32]>>) -> QueueRows {
    QueueRows::new(&app.store.playback.queue, hits)
}
