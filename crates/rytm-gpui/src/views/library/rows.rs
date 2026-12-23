//! A song in a library list, and the list around it.
//!
//! A click on a row plays it. The small buttons keep one order in every list: play next, add to
//! the end of the queue, like, and then the menu with everything else.

use gpui::{
    AnyElement, App, Div, ElementId, Entity, InteractiveElement, IntoElement, ObjectFit,
    ParentElement, ScrollStrategy, SharedString, StatefulInteractiveElement, Styled, StyledImage,
    Window, div, img, prelude::FluentBuilder as _, px, relative, rgb, uniform_list,
};
use gpui_component::{
    ActiveTheme, Disableable, Sizable,
    button::{Button, ButtonVariants},
    scroll::Scrollbar,
};
use rytm_core::{PlaylistPlace, Track};

use super::{
    AppCx, LibraryUi, Start, like_pending,
    listing::{self, Listing, Order, Orders},
    playlists::{PLAYLIST_GAP, PLAYLIST_SPLIT_WIDTH, picker_width},
    render_active_waveform_pill, resolve_active_track_pill, set_liked,
};
use crate::{
    app::{ControlAction, UltraFastApp},
    components::{
        names::{album_name, artist_names},
        page::{PageFrame, space},
        parts::{CONTROL, LENGTH, OUTSET, ROW_COVER, corners},
        track_menu::{TrackMenuExt as _, TrackPlace, track_menu_button},
    },
    http_client::track_cover_url,
    i18n::Text,
    icons::{IconName, heart, icon},
    state::{AppStore, MusicView},
    views::{
        home::{
            queue_track,
            queueing::QueueAction,
            session::{Session, click_command, press_glyph},
        },
        palette::play_track,
        settings::row_padding,
    },
};

const ROW_GROUP: &str = "library-row";
const BUTTON: f32 = 28.0;
const ROW_GAP: f32 = 4.0;
/// Play next, add to the end, like, and the menu.
const BUTTONS_WIDTH: f32 = 4.0 * BUTTON + 3.0 * ROW_GAP;

/// A track list of the library. Each page shows at most one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum TrackList {
    Liked,
    Playlist,
    History,
    CloudLiked,
    CloudPlaylist,
    CloudHistory,
}

impl TrackList {
    /// The tracks of the list in their own order, read where the list is kept.
    pub(super) fn tracks(self, store: &AppStore) -> &[Track] {
        let playlist = match self {
            Self::Liked => return &store.liked,
            Self::History => return &store.history,
            Self::CloudLiked => return &store.cloud_liked,
            Self::CloudHistory => return &store.cloud_history,
            Self::Playlist => store.selected_playlist.as_ref(),
            Self::CloudPlaylist => store.cloud_playlist(),
        };
        playlist.map_or(&[], |playlist| playlist.tracks.as_slice())
    }

    pub(super) fn is_playlist(self) -> bool {
        matches!(self, Self::Playlist | Self::CloudPlaylist)
    }

    pub(super) fn is_liked(self) -> bool {
        matches!(self, Self::Liked | Self::CloudLiked)
    }

    /// Where the track at `index` of the list's own order is, for its menu.
    fn place(self, store: &AppStore, index: usize) -> TrackPlace {
        match (self, &store.selected_playlist) {
            (Self::Playlist, Some(playlist)) => TrackPlace::Playlist {
                id: playlist.id.clone(),
                place: PlaylistPlace {
                    index,
                    updated_at: playlist.updated_at.clone(),
                },
            },
            _ => TrackPlace::List,
        }
    }
}

/// What a row has room for, and where its columns stand. The headings above the list read the same
/// values, so each stands over what it orders.
#[derive(Clone, Copy, Debug, PartialEq)]
struct RowLayout {
    scale: f32,
    show_duration: bool,
    show_waveform: bool,
    show_album: bool,
    /// The artist has a column of its own instead of the line under the title.
    show_artist: bool,
}

/// The share of a row that the artist and the album take when they have columns.
const ARTIST_SHARE: f32 = 0.22;
const ALBUM_SHARE: f32 = 0.24;

impl RowLayout {
    fn new(list: TrackList, content: f32, scale: f32) -> Self {
        let frame = PageFrame::new(content);
        let width = if list.is_playlist() && content >= PLAYLIST_SPLIT_WIDTH {
            frame.column - picker_width(content) - PLAYLIST_GAP
        } else {
            frame.column
        };
        Self {
            scale,
            show_duration: width >= 400.0,
            show_waveform: width >= 480.0,
            show_album: width >= 720.0,
            show_artist: width >= 1_040.0,
        }
    }

    /// The headings stand over columns once there are any beside the title.
    fn has_columns(&self) -> bool {
        self.show_album
    }
}

/// A song's cover that shows, under the pointer, what a click on its row does.
pub(super) fn pressable_cover(
    group: &'static str,
    track: &Track,
    side: f32,
    scale: f32,
    app: &UltraFastApp,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    let session = Session::of(&app.store.playback).filter(|_| is_loaded(&app.store, track));
    div()
        .relative()
        .size(px(side))
        .rounded(px(6.0))
        .flex_shrink_0()
        .overflow_hidden()
        .border_1()
        .border_color(theme.border)
        .bg(theme.muted)
        .flex()
        .items_center()
        .justify_center()
        .text_color(theme.muted_foreground)
        .child(match track_cover_url(track, side, scale) {
            Some(url) => img(url)
                .size_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
            None => icon(IconName::Music)
                .size(px((side * 0.45).round()))
                .into_any_element(),
        })
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::black().alpha(0.45))
                .text_color(gpui::white())
                .opacity(0.0)
                .group_hover(group, |shade| shade.opacity(1.0))
                .child(icon(press_glyph(session)).size(px(14.0))),
        )
}

pub(super) fn is_loaded(store: &AppStore, track: &Track) -> bool {
    store
        .playback
        .current_track
        .as_ref()
        .is_some_and(|current| current.id == track.id)
}

/// Makes a row a control: a hover tint, a keyboard stop, and a click that leaves the focus with
/// the window, so Space still pauses the music afterwards.
pub(super) fn pressable(
    row: Div,
    id: impl Into<ElementId>,
    group: &'static str,
    name: impl Into<SharedString>,
    app: &UltraFastApp,
    cx: &AppCx<'_>,
) -> gpui::Stateful<Div> {
    let palette = app.active_palette();
    let (accent, hover) = (rgb(palette.accent), rgb(palette.hover));
    row.id(id)
        .group(group)
        .tab_index(0)
        .role(gpui::accesskit::Role::Button)
        .aria_label(name)
        .cursor_pointer()
        .hover(move |row| row.bg(hover.alpha(0.55)))
        .focus_visible(move |row| row.border_color(accent).bg(accent.alpha(0.2)))
        .on_any_mouse_down(cx.listener(|app, _, window, cx| {
            app.window_focus.focus(window, cx);
            window.prevent_default();
        }))
}

fn row_button(id: impl Into<ElementId>, symbol: IconName, label: &'static str) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .icon(symbol)
        .size(px(BUTTON))
        .tooltip(label)
        .accessibility_label(label)
}

/// A click on the loaded song continues or pauses it. A playlist or the liked songs play on from
/// any other song, in the order on screen. History is a record, not a list to play through.
fn press_row(
    app: &UltraFastApp,
    list: TrackList,
    listing: &Listing,
    index: usize,
    cx: &mut AppCx<'_>,
) {
    let tracks = list.tracks(&app.store);
    let Some(track) = tracks.get(index) else {
        return;
    };
    if let Some(command) = click_command(&app.store.playback, &track.id) {
        app.playback(command, cx);
    } else if list.is_playlist() || list.is_liked() {
        let (tracks, start) = listing.play_order(tracks, index);
        super::play_list(app, tracks, Start::At(start), cx);
    } else {
        play_track(app, track.clone(), cx);
    }
}

/// What the rows on screen share.
struct Rows<'a> {
    list: TrackList,
    listing: &'a Listing,
    layout: RowLayout,
}

/// `index` is the track's place in the list's own order. It names the row's elements, so focus
/// and hover stay with the track when the display order changes.
fn list_row(
    rows: &Rows<'_>,
    index: usize,
    track: &Track,
    app: &UltraFastApp,
    cx: &mut AppCx<'_>,
) -> AnyElement {
    let Rows {
        list,
        listing,
        layout,
    } = *rows;
    let store = &app.store;
    let locale = store.locale;
    let palette = app.active_palette();
    let accent = rgb(palette.accent);
    let muted = cx.theme().muted_foreground;
    let loaded = is_loaded(store, track);
    let liked = track.is_liked;

    let queue_button = |id: &'static str, action: QueueAction| {
        let track = track.clone();
        row_button((id, index), action.glyph(), action.label(locale)).on_click(cx.listener(
            move |app, _, _, cx| {
                cx.stop_propagation();
                queue_track(app, track.clone(), action, cx);
            },
        ))
    };
    let like = {
        let track = track.clone();
        let label = if liked {
            store.t("Remove like", "高評価を取り消す")
        } else {
            store.t("Like", "高評価")
        };
        let heart = heart(liked).when(liked, |heart| heart.text_color(accent));
        Button::new(("library-like", index))
            .ghost()
            .small()
            .icon(heart)
            .size(px(BUTTON))
            .tooltip(label)
            .accessibility_label(label)
            .toggled(liked)
            .disabled(like_pending(&track.id, cx))
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                set_liked(app, track.clone(), !liked, cx);
            }))
    };
    let place = list.place(store, index);
    let menu = track_menu_button(("library-more", index), track, place.clone(), app, cx)
        .small()
        .size(px(BUTTON));

    let name = format!(
        "{} {} · {}",
        store.tr(Text::Play),
        track.title,
        track.artist
    );
    let press = listing.clone();
    let row = div()
        .h(px(ROW_COVER) + row_padding(app) * 2.0)
        .w_full()
        .px(px(OUTSET))
        .rounded(px(corners(&palette).control))
        .border_1()
        .border_color(gpui::transparent_black())
        .flex()
        .items_center()
        .gap(px(ROW_GAP))
        .when(loaded, |row| row.bg(accent.alpha(0.12)));
    let secondary = rgb(palette.secondary_text);
    let artist = (!track.artist.is_empty()).then(|| {
        let names = artist_names(("lib-artist", index), track, cx);
        if layout.show_artist {
            names.text_sm().text_color(secondary)
        } else {
            names.text_xs().text_color(muted)
        }
    });
    let (own_column, under_title) = if layout.show_artist {
        (artist, None)
    } else {
        (None, artist)
    };
    pressable(row, ("library-row", index), ROW_GROUP, name, app, cx)
        .on_click(cx.listener(move |app, _, _, cx| press_row(app, list, &press, index, cx)))
        .child(pressable_cover(
            ROW_GROUP,
            track,
            ROW_COVER,
            layout.scale,
            app,
            cx,
        ))
        .child(
            // What moves with the music stands behind the title, so no column does.
            div()
                .flex_1()
                .min_w_0()
                .px(px(space::S))
                .flex()
                .items_center()
                .gap(px(space::S))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .text_sm()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .when(loaded, |title| title.text_color(accent))
                                .child(track.title.clone()),
                        )
                        .children(under_title),
                )
                .when(loaded && layout.show_waveform, |title| {
                    let pill = resolve_active_track_pill(
                        &track.id,
                        track.duration_ms,
                        app,
                        cx.reduce_motion(),
                    );
                    title.child(render_active_waveform_pill(
                        ("lib-wf-pill", index),
                        "lib-wf-sparkline",
                        "lib-wf-micro-bars",
                        pill,
                        &palette,
                    ))
                }),
        )
        .when(layout.show_artist, |row| {
            row.child(column(ARTIST_SHARE).children(own_column))
        })
        .when(layout.show_album, |row| {
            row.child(
                column(ALBUM_SHARE)
                    .text_sm()
                    .text_color(secondary)
                    .children(album_name(("lib-album", index), track, cx)),
            )
        })
        .when(layout.show_duration, |row| {
            row.child(
                length_cell()
                    .text_color(muted)
                    .when(track.duration_ms > 0, |cell| {
                        cell.child(format!(
                            "{}:{:02}",
                            track.duration_ms / 60_000,
                            track.duration_ms / 1_000 % 60,
                        ))
                    }),
            )
        })
        .child(queue_button("library-next", QueueAction::PlayNext))
        .child(queue_button("library-queue", QueueAction::AddToEnd))
        .child(like)
        .child(menu)
        .track_menu(track, place, app, cx)
}

/// A column beside the title. Its text starts where its heading starts.
fn column(share: f32) -> Div {
    div()
        .w(relative(share))
        .flex_none()
        .min_w_0()
        .pr(px(space::S))
}

/// The length of a song. It keeps some distance from the buttons behind it.
fn length_cell() -> Div {
    div()
        .w(px(LENGTH))
        .mr(px(space::S))
        .flex_none()
        .text_xs()
        .text_right()
}

/// The buttons that order the list, each over the column it orders. Where a list has only one
/// column, they stand together at its end.
fn headings(orders: Orders, layout: RowLayout, app: &UltraFastApp, cx: &AppCx<'_>) -> Div {
    let line = div()
        .flex_none()
        .h(px(CONTROL))
        .px(px(OUTSET))
        .flex()
        .items_center()
        .gap(px(ROW_GAP));
    if !layout.has_columns() {
        return line
            .justify_end()
            .child(orders.source)
            .child(orders.title)
            .child(orders.artist)
            .child(orders.duration);
    }
    // A button keeps room around its words. Moved out by that room, the words stand on the line.
    let words_on_the_line = |button: Button| div().flex().ml(px(-space::S)).child(button);
    let (own_column, beside_title) = if layout.show_artist {
        (Some(orders.artist), None)
    } else {
        (None, Some(orders.artist))
    };
    line.child(div().w(px(ROW_COVER)).flex_none())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .px(px(space::S))
                .flex()
                .child(words_on_the_line(orders.title))
                .when_some(beside_title, |line, artist| {
                    line.items_center()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("·")
                        .child(artist)
                }),
        )
        .children(own_column.map(|artist| column(ARTIST_SHARE).child(words_on_the_line(artist))))
        .child(
            column(ALBUM_SHARE)
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(app.store.t("Album", "アルバム")),
        )
        .child(
            // As wide as its column. Its words end where the lengths end.
            length_cell()
                .flex()
                .justify_end()
                .child(div().flex_none().mr(px(-space::S)).child(orders.duration)),
        )
        .child(
            div()
                .w(px(BUTTONS_WIDTH))
                .flex_none()
                .flex()
                .justify_end()
                .child(orders.source),
        )
}

/// What there is to say about a whole list: how many songs, and how long they last. Nothing for
/// an empty one.
pub(super) fn summary(
    list: TrackList,
    app: &UltraFastApp,
    ui: &Entity<LibraryUi>,
    cx: &mut AppCx<'_>,
) -> Option<String> {
    let (listing, _) = listed(list, app, ui, cx);
    (listing.total() > 0).then(|| listing.summary(app.store.locale))
}

/// The songs of `list` in the order and under the filter the listener chose.
fn listed(
    list: TrackList,
    app: &UltraFastApp,
    ui: &Entity<LibraryUi>,
    cx: &mut AppCx<'_>,
) -> (Listing, Order) {
    ui.update(cx, |state, cx| {
        let query = if list.is_liked() {
            state.filter.read(cx).value()
        } else {
            SharedString::default()
        };
        let order = state.orders.get(&list).copied().unwrap_or_default();
        let listing = state.listing.sync(list.tracks(&app.store), &query, order);
        (listing, order)
    })
}

/// The track list `list`: the buttons that order it and its rows in the chosen order. The rows
/// read the list where it is kept, so nothing is copied per frame.
pub(super) fn track_list(
    list: TrackList,
    list_id: impl Into<SharedString>,
    app: &UltraFastApp,
    ui: &Entity<LibraryUi>,
    window: &Window,
    cx: &mut AppCx<'_>,
) -> Div {
    let (listing, order) = listed(list, app, ui, cx);
    let scroll = ui.read(cx).scroll(list).clone();
    if listing.is_empty() {
        return empty_list(list, listing.total() > 0, app, ui, cx);
    }
    let pick = {
        let ui = ui.clone();
        move |order: Order, cx: &mut App| {
            ui.update(cx, |state, cx| {
                state.orders.insert(list, order);
                state
                    .scroll(list)
                    .scroll_to_item_strict(0, ScrollStrategy::Top);
                cx.notify();
            });
        }
    };
    let layout = RowLayout::new(list, app.content_width(window), window.scale_factor());
    let headings = headings(listing::orders(app, order, pick, cx), layout, app, cx);
    let count = listing.len();
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        // The rows reach beyond the page by what they keep free inside.
        .mx(px(-OUTSET))
        .gap(px(space::XS))
        .child(headings)
        .child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(
                    uniform_list(
                        list_id.into(),
                        count,
                        cx.processor(move |app, range: std::ops::Range<usize>, window, cx| {
                            let app = &*app;
                            let rows = Rows {
                                list,
                                listing: &listing,
                                layout: RowLayout::new(
                                    list,
                                    app.content_width(window),
                                    window.scale_factor(),
                                ),
                            };
                            listing
                                .visible(list.tracks(&app.store), range)
                                .map(|(index, track)| list_row(&rows, index, track, app, cx))
                                .collect()
                        }),
                    )
                    .size_full()
                    .track_scroll(&scroll),
                )
                .when(scroll.is_scrolled_to_end() == Some(false), |list| {
                    list.children(fade_to_page(app))
                })
                .child(Scrollbar::vertical(&scroll).viewport_from_layout()),
        )
}

/// The row at the foot of a list fades where the list goes on. Glass and pictures behind the page
/// have no single colour to fade to.
fn fade_to_page(app: &UltraFastApp) -> Option<Div> {
    let plain = crate::glass::glass_mode(app).is_none() && !app.store.config.custom_theme.enabled;
    plain.then(|| {
        let page = gpui::Hsla::from(rgb(app.active_palette().canvas));
        div()
            .absolute()
            .bottom_0()
            .w_full()
            .h(px(space::XXL))
            .bg(gpui::linear_gradient(
                180.0,
                gpui::linear_color_stop(page.opacity(0.0), 0.0),
                gpui::linear_color_stop(page, 1.0),
            ))
    })
}

pub(super) fn empty(label: &'static str, cx: &AppCx<'_>) -> Div {
    div()
        .py_5()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(label)
}

fn empty_list(
    list: TrackList,
    filtered: bool,
    app: &UltraFastApp,
    ui: &Entity<LibraryUi>,
    cx: &mut AppCx<'_>,
) -> Div {
    let store = &app.store;
    let palette = app.active_palette();
    let (symbol, title, hint, button) = if filtered {
        let filter = ui.read(cx).filter.clone();
        (
            IconName::Search,
            store.t("No matches", "一致する曲がありません"),
            store.t(
                "Try a shorter title or an artist name.",
                "曲名の一部やアーティスト名で試してください。",
            ),
            Button::new("library-reset-filter")
                .label(store.t("Clear filter", "絞り込みを解除"))
                .on_click(cx.listener(move |_, _, window, cx| {
                    filter.update(cx, |input, cx| input.set_value("", window, cx));
                })),
        )
    } else if matches!(list, TrackList::Liked | TrackList::History) {
        let search = Button::new("library-find")
            .label(store.t("Find music", "曲を探す"))
            .on_click(cx.listener(|app, _, window, cx| {
                app.dispatch(ControlAction::Music(MusicView::Search), window, cx);
            }));
        if list == TrackList::Liked {
            (
                IconName::Heart,
                store.t("Your liked songs", "お気に入りの曲を集めよう"),
                store.t(
                    "Select the heart beside a song to keep it here.",
                    "曲名の横のハートを押すと、ここに曲が並びます。",
                ),
                search,
            )
        } else {
            (
                IconName::Clock,
                store.t("No listening history yet", "再生履歴はまだありません"),
                store.t(
                    "Come back here to replay a song you heard.",
                    "聴いた曲をここからもう一度再生できます。",
                ),
                search,
            )
        }
    } else {
        return div().child(empty(store.t("No songs yet", "曲がありません"), cx));
    };
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .text_center()
        .w_full()
        .flex_1()
        .min_h_0()
        .px_3()
        .gap_3()
        .child(
            div()
                .flex()
                .size(px(52.0))
                .rounded_full()
                .items_center()
                .justify_center()
                .bg(rgb(palette.well))
                .text_color(rgb(palette.accent))
                .child(icon(symbol).size(px(24.0))),
        )
        .child(
            div()
                .text_lg()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(
            div()
                .text_sm()
                .max_w(px(400.0))
                .text_color(rgb(palette.secondary_text))
                .child(hint),
        )
        .child(button.primary())
}

#[cfg(test)]
mod tests {
    use rytm_core::Playlist;

    use super::*;
    use crate::{
        state::tests::test_store,
        views::library::{
            WAVEFORM_PILL_WIDTH,
            listing::{Column, Direction, ListingCache},
        },
    };

    #[test]
    fn a_row_names_its_place_in_the_stored_playlist_in_any_order() {
        let song = |id: &str, title: &str| Track {
            id: id.into(),
            title: title.into(),
            ..Default::default()
        };
        let (_runtime, mut store) = test_store();
        store.selected_playlist = Some(Playlist {
            id: "mix".into(),
            name: "Mix".into(),
            description: None,
            cover_url: None,
            tracks: vec![song("a", "Night"), song("b", "Dawn"), song("a", "Night")],
            created_at: String::new(),
            updated_at: "today".into(),
        });
        let list = TrackList::Playlist;
        let by_title = Order::By(Column::Title, Direction::Ascending);
        for (order, places) in [(Order::Source, [0, 1, 2]), (by_title, [1, 0, 2])] {
            let tracks = list.tracks(&store);
            let listing = ListingCache::default().sync(tracks, "", order);
            let shown = listing.visible(tracks, 0..3);
            let shown: Vec<_> = shown.map(|(index, _)| list.place(&store, index)).collect();
            let stored = places.map(|index| TrackPlace::Playlist {
                id: "mix".into(),
                place: PlaylistPlace {
                    index,
                    updated_at: "today".into(),
                },
            });
            assert_eq!(shown, stored, "{order:?}");
        }
    }

    #[test]
    fn narrow_rows_leave_room_for_the_title_and_every_button() {
        for content in [300.0, 320.0, 340.0] {
            let row = RowLayout::new(TrackList::Liked, content, 1.0);
            assert!(!row.show_duration && !row.show_waveform && !row.has_columns());
            // The row's padding lies outside of the page; its edge and the title's room do not.
            let page = PageFrame::new(content).column - 2.0 - space::S;
            let title = page - space::S - ROW_COVER - BUTTONS_WIDTH - 2.0 * ROW_GAP;
            assert!(title >= 68.0, "{content}px leaves the title {title}px");
        }
        let split = RowLayout::new(TrackList::Playlist, PLAYLIST_SPLIT_WIDTH, 1.0);
        assert!(split.show_duration && !split.show_waveform);
        assert!(RowLayout::new(TrackList::Playlist, 1_000.0, 1.0).show_waveform);
    }

    #[test]
    fn a_wider_list_only_gains_columns_and_every_title_keeps_its_room() {
        for list in [TrackList::Liked, TrackList::Playlist] {
            let mut before = RowLayout::new(list, 300.0, 1.0);
            for content in 301..=3_000 {
                let content = content as f32;
                let row = RowLayout::new(list, content, 1.0);
                // Beside the open playlist stands the list of playlists, which takes room at once.
                if !(list.is_playlist() && content == PLAYLIST_SPLIT_WIDTH) {
                    assert!(row.show_album >= before.show_album, "{content}px");
                    assert!(row.show_artist >= before.show_artist, "{content}px");
                }
                if row.has_columns() {
                    let frame = PageFrame::new(content);
                    let picker = if list.is_playlist() {
                        picker_width(content) + PLAYLIST_GAP
                    } else {
                        0.0
                    };
                    let width = frame.column - picker;
                    let shares = ALBUM_SHARE + if row.show_artist { ARTIST_SHARE } else { 0.0 };
                    let title = width * (1.0 - shares)
                        - ROW_COVER
                        - BUTTONS_WIDTH
                        - LENGTH
                        - WAVEFORM_PILL_WIDTH
                        - 4.0 * space::S
                        - 5.0 * ROW_GAP;
                    assert!(title >= 200.0, "{content}px leaves the title {title}px");
                }
                before = row;
            }
        }
    }
}
