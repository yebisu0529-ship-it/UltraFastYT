//! A song in a library list, and the list around it.
//!
//! A click on a row plays it. The small buttons keep one order in every list: play next, add to
//! the end of the queue, like, and then the menu with everything else.

use gpui::{
    AnyElement, App, Div, ElementId, Entity, InteractiveElement, IntoElement, ObjectFit,
    ParentElement, ScrollStrategy, SharedString, StatefulInteractiveElement, Styled, StyledImage,
    div, img, prelude::FluentBuilder as _, px, rgb, uniform_list,
};
use gpui_component::{
    ActiveTheme, Disableable, Sizable,
    button::{Button, ButtonVariants},
    scroll::Scrollbar,
};
use rytm_core::{PlaylistPlace, Track};

use super::{
    AppCx, LibraryUi, Start, like_pending,
    listing::{self, Listing, Order},
    playlists::{PLAYLIST_SPLIT_WIDTH, picker_width},
    render_active_waveform_pill, resolve_active_track_pill, set_liked,
};
use crate::{
    app::{ControlAction, UltraFastApp},
    components::{
        names::artist_names,
        track_menu::{TrackMenuExt as _, TrackPlace, track_menu_button},
    },
    http_client::track_cover_url,
    i18n::Text,
    icons::{IconName, icon},
    state::{AppStore, MusicView},
    views::{
        catalog::SONGS_WIDTH,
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
const COVER: f32 = 40.0;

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

/// What a row has room for.
#[derive(Clone, Copy)]
struct RowLayout {
    scale: f32,
    show_duration: bool,
    show_waveform: bool,
}

impl RowLayout {
    fn new(list: TrackList, content: f32, scale: f32) -> Self {
        let picker = if list.is_playlist() && content >= PLAYLIST_SPLIT_WIDTH {
            picker_width(content) + 16.0
        } else {
            0.0
        };
        let width = content - 32.0 - picker;
        Self {
            scale,
            show_duration: width >= 400.0,
            show_waveform: width >= 480.0,
        }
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
        let heart = icon(IconName::Heart).when(liked, |heart| heart.text_color(accent));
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
        .h(px(46.) + row_padding(app) * 2.0)
        .w_full()
        .max_w(px(SONGS_WIDTH))
        .px_2()
        .rounded(px(6.0))
        .border_1()
        .border_color(gpui::transparent_black())
        .flex()
        .items_center()
        .gap(px(ROW_GAP))
        .when(loaded, |row| {
            row.border_color(accent.alpha(0.32)).bg(accent.alpha(0.08))
        });
    pressable(row, ("library-row", index), ROW_GROUP, name, app, cx)
        .on_click(cx.listener(move |app, _, _, cx| press_row(app, list, &press, index, cx)))
        .child(pressable_cover(
            ROW_GROUP,
            track,
            COVER,
            layout.scale,
            app,
            cx,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .pl_2()
                .child(
                    div()
                        .truncate()
                        .when(loaded, |title| title.text_color(accent))
                        .child(track.title.clone()),
                )
                .when(!track.artist.is_empty(), |text| {
                    text.child(
                        artist_names(("lib-artist", index), track, cx)
                            .text_xs()
                            .text_color(muted),
                    )
                }),
        )
        .when(loaded && layout.show_waveform, |row| {
            let pill =
                resolve_active_track_pill(&track.id, track.duration_ms, app, cx.reduce_motion());
            row.child(render_active_waveform_pill(
                ("lib-wf-pill", index),
                "lib-wf-sparkline",
                "lib-wf-micro-bars",
                pill,
                &palette,
            ))
        })
        .when(layout.show_duration && track.duration_ms > 0, |row| {
            row.child(div().px_2().text_xs().text_color(muted).child(format!(
                "{}:{:02}",
                track.duration_ms / 60_000,
                track.duration_ms / 1_000 % 60,
            )))
        })
        .child(queue_button("library-next", QueueAction::PlayNext))
        .child(queue_button("library-queue", QueueAction::AddToEnd))
        .child(like)
        .child(menu)
        .track_menu(track, place, app, cx)
}

/// The track list `list`: the buttons that order it and its rows in the chosen order. The rows
/// read the list where it is kept, so nothing is copied per frame.
pub(super) fn track_list(
    list: TrackList,
    list_id: impl Into<SharedString>,
    app: &UltraFastApp,
    ui: &Entity<LibraryUi>,
    cx: &mut AppCx<'_>,
) -> Div {
    let (listing, order, scroll) = ui.update(cx, |state, cx| {
        let query = if list.is_liked() {
            state.filter.read(cx).value()
        } else {
            SharedString::default()
        };
        let order = state.orders.get(&list).copied().unwrap_or_default();
        let listing = state.listing.sync(list.tracks(&app.store), &query, order);
        (listing, order, state.scroll(list).clone())
    });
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
    // A playlist says its count and length under its name.
    let header = listing::header(app, &listing, !list.is_playlist(), order, pick, cx);
    let count = listing.len();
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .gap_2()
        .child(header.w_full().max_w(px(SONGS_WIDTH)))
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
                .child(Scrollbar::vertical(&scroll).viewport_from_layout()),
        )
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
        views::library::listing::{Column, Direction, ListingCache},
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
            assert!(!row.show_duration && !row.show_waveform);
            let padding = 32.0 + 16.0 + 2.0 + 8.0;
            let title = content - padding - COVER - 4.0 * BUTTON - 5.0 * ROW_GAP;
            assert!(title >= 68.0, "{content}px leaves the title {title}px");
        }
        let split = RowLayout::new(TrackList::Playlist, PLAYLIST_SPLIT_WIDTH, 1.0);
        assert!(split.show_duration && !split.show_waveform);
        assert!(RowLayout::new(TrackList::Playlist, 1_000.0, 1.0).show_waveform);
    }
}
