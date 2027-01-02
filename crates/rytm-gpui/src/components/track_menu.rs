//! The one menu every song shares, on a right click or from its "…" button.

pub(crate) mod new_playlist;

use std::{cell::RefCell, rc::Rc};

use gpui::{
    AnyElement, App, Bounds, ClickEvent, ClipboardItem, Context, DismissEvent, DispatchPhase,
    Element, ElementId, Entity, FocusHandle, Focusable as _, GlobalElementId, Hitbox,
    HitboxBehavior, InspectorElementId, InteractiveElement as _, IntoElement, LayoutId,
    MouseButton, MouseDownEvent, ParentElement, Pixels, Point, ScrollEvent, Styled, Subscription,
    WeakEntity, Window, anchored, canvas, deferred, div, px,
};
use gpui_component::{
    Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    dialog::Cancel,
    menu::{PopupMenu, PopupMenuItem},
};
use rytm_core::{ArtistRef, MediaSource, Playlist, PlaylistPlace, Track};
use rytm_server::{BackendError, BackendResult, RytmBackend};

use crate::{
    app::UltraFastApp,
    components::{
        names::{self, Credit},
        parts::ROW_TOOL,
    },
    i18n::Locale,
    icons::{IconName, icon},
    navigation,
    state::AppStore,
    views::{
        home::queueing::{self, QueueAction},
        library, recommendations,
        stage::{queue_rows::QueuePlace, queue_undo},
    },
};

/// Where the song is shown. It decides which extra choices the menu offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TrackPlace {
    List,
    Recommendation,
    Queue(QueuePlace),
    /// A playlist of this device. `place` is the song's row in the playlist as it is stored,
    /// however the list is ordered on screen.
    Playlist {
        id: String,
        place: PlaylistPlace,
    },
}

pub(crate) trait TrackMenuExt: IntoElement + Sized {
    /// Opens the track menu on a right click.
    fn track_menu(
        self,
        track: &Track,
        place: TrackPlace,
        app: &UltraFastApp,
        cx: &mut Context<UltraFastApp>,
    ) -> AnyElement;
}

impl<E: IntoElement> TrackMenuExt for E {
    fn track_menu(
        self,
        track: &Track,
        place: TrackPlace,
        _: &UltraFastApp,
        cx: &mut Context<UltraFastApp>,
    ) -> AnyElement {
        with_track_menu(self, track, place, cx)
    }
}

/// [`TrackMenuExt::track_menu`] for a view that only has its context to read.
pub(crate) fn with_track_menu(
    element: impl IntoElement,
    track: &Track,
    place: TrackPlace,
    cx: &Context<UltraFastApp>,
) -> AnyElement {
    let view = cx.weak_entity();
    let track = track.clone();
    MenuTarget {
        child: element.into_any_element(),
        open: Rc::new(move |at, window, cx| {
            let _ = view.update(cx, |app, cx| {
                open(app, &track, place.clone(), at, window, cx);
            });
        }),
    }
    .into_any_element()
}

/// The "…" button of a row. It opens what a right click on the row opens, and the keyboard
/// reaches it.
pub(crate) fn track_menu_button(
    id: impl Into<ElementId>,
    track: &Track,
    place: TrackPlace,
    app: &UltraFastApp,
    cx: &Context<UltraFastApp>,
) -> Button {
    let label = app.store.t("More actions", "その他の操作");
    let name = match app.store.locale {
        Locale::En => format!("{label}: {}", track.title),
        Locale::Ja => format!("{} の操作", track.title),
    };
    let track = track.clone();
    Button::new(id)
        .ghost()
        .small()
        .size(px(ROW_TOOL))
        .icon(icon(IconName::Ellipsis))
        .accessibility_label(name)
        .tooltip(label)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|app, _, window, cx| {
                cx.stop_propagation();
                // Whatever Tab reached before would get Space back once the menu closes, instead
                // of the music. A search field goes on typing.
                if !window.has_focused_input(cx) {
                    app.window_focus.focus(window, cx);
                }
            }),
        )
        .on_click(cx.listener(move |app, event: &ClickEvent, window, cx| {
            cx.stop_propagation();
            open(app, &track, place.clone(), event.position(), window, cx);
        }))
}

/// One line of the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Entry {
    Queue(QueueAction),
    Radio,
    AddToPlaylist,
    /// Likes the song, or takes the like away with `false`.
    SetLiked(bool),
    Artists(Vec<ArtistRef>),
    Album,
    CopyLink,
    HideRecommendation,
    RemoveFromQueue,
    RemoveFromPlaylist,
    Line,
}

/// What the menu offers for `track`, from top to bottom.
fn entries(track: &Track, place: &TrackPlace, liked: bool) -> Vec<Entry> {
    let on_youtube = song_link(track).is_some();
    let mut entries = vec![
        Entry::Queue(QueueAction::PlayNext),
        Entry::Queue(QueueAction::AddToEnd),
    ];
    if on_youtube {
        entries.push(Entry::Radio);
    }
    entries.extend([Entry::Line, Entry::AddToPlaylist, Entry::SetLiked(!liked)]);

    let artists = Credit::from(track).doors();
    let has_album = track
        .album
        .as_deref()
        .is_some_and(|album| !album.trim().is_empty())
        && (on_youtube || track.album_id.is_some());
    if on_youtube || has_album || !artists.is_empty() {
        entries.push(Entry::Line);
    }
    if !artists.is_empty() {
        entries.push(Entry::Artists(artists));
    }
    if has_album {
        entries.push(Entry::Album);
    }
    if on_youtube {
        entries.push(Entry::CopyLink);
    }

    let here = match place {
        TrackPlace::List => None,
        TrackPlace::Recommendation => {
            recommendations::hide_target(track).map(|_| Entry::HideRecommendation)
        }
        TrackPlace::Queue(_) => Some(Entry::RemoveFromQueue),
        TrackPlace::Playlist { .. } => Some(Entry::RemoveFromPlaylist),
    };
    if let Some(entry) = here {
        entries.extend([Entry::Line, entry]);
    }
    entries
}

/// The address of a song on YouTube Music. A file on this device has none.
pub(crate) fn song_link(track: &Track) -> Option<String> {
    (track.source != MediaSource::Local && rytm_innertube::url_parser::is_video_id(&track.id))
        .then(|| format!("https://music.youtube.com/watch?v={}", track.id))
}

pub(crate) fn is_liked(store: &AppStore, track: &Track) -> bool {
    track.is_liked || store.liked.iter().any(|liked| liked.id == track.id)
}

/// The song a menu was opened on.
struct Song {
    track: Track,
    place: TrackPlace,
}

pub(crate) struct OpenMenu {
    menu: Entity<PopupMenu>,
    at: Point<Pixels>,
    back_to: FocusHandle,
    /// Escape was pressed in a submenu, so only the submenu closes.
    stays: bool,
    _dismissed: Subscription,
}

fn open(
    app: &mut UltraFastApp,
    track: &Track,
    place: TrackPlace,
    at: Point<Pixels>,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let entries = entries(track, &place, is_liked(&app.store, track));
    let song = Rc::new(Song {
        track: track.clone(),
        place,
    });
    let back_to = window
        .focused(cx)
        .unwrap_or_else(|| app.window_focus.clone());
    let lists: Rc<RefCell<Option<WeakEntity<PopupMenu>>>> = Rc::default();
    let maker = MenuMaker {
        view: cx.weak_entity(),
        song: song.clone(),
        locale: app.store.locale,
    };
    let choices = playlist_choices(&app.store, &track.id);
    let menu = PopupMenu::build(window, cx, |menu, window, cx| {
        let menu = menu
            .action_context(back_to.clone())
            .accessibility_label(track.title.clone())
            .min_w(px(208.0));
        entries.into_iter().fold(menu, |menu, entry| {
            maker.add(menu, entry, &choices, &lists, window, cx)
        })
    });
    menu.focus_handle(cx).focus(window, cx);
    let dismissed = cx.subscribe_in(&menu, window, |app, menu, _: &DismissEvent, window, cx| {
        let open = app.track_menu.as_mut().filter(|open| open.menu == *menu);
        let Some(open) = open else {
            return;
        };
        if std::mem::take(&mut open.stays) {
            menu.focus_handle(cx).focus(window, cx);
        } else {
            app.track_menu = None;
        }
        cx.notify();
    });
    app.track_menu = Some(OpenMenu {
        menu,
        at,
        back_to,
        stays: false,
        _dismissed: dismissed,
    });
    refresh_playlists(app, maker, lists, choices, window, cx);
    cx.notify();
}

/// The component library answers Escape in a submenu by dismissing every menu up to the first.
/// This hears the key before it does and lets the first one stay.
fn before_escape(app: &mut UltraFastApp, window: &Window, cx: &Context<UltraFastApp>) {
    if let Some(open) = &mut app.track_menu {
        let menu = open.menu.focus_handle(cx);
        open.stays = menu.contains_focused(window, cx) && !menu.is_focused(window);
    }
}

fn close(app: &mut UltraFastApp, window: &mut Window, cx: &mut Context<UltraFastApp>) {
    if let Some(open) = app.track_menu.take() {
        open.back_to.focus(window, cx);
        cx.notify();
    }
}

/// The open menu, above everything else in the window. A left click beside it only closes it,
/// so no song under it starts by accident. A right click goes on to the song under it.
pub(crate) fn layer(app: &UltraFastApp, cx: &Context<UltraFastApp>) -> Option<AnyElement> {
    let open = app.track_menu.as_ref()?;
    let view = cx.weak_entity();
    let guard = canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, beside, window, _| {
            let scrolled = beside.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture
                    && event.button == MouseButton::Left
                    && beside.is_hovered(window)
                {
                    cx.stop_propagation();
                    let _ = view.update(cx, |app, cx| close(app, window, cx));
                }
            });
            window.on_mouse_event(move |_: &ScrollEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && scrolled.is_hovered(window) {
                    cx.stop_propagation();
                }
            });
        },
    )
    .absolute()
    .inset_0();
    Some(
        deferred(
            div()
                .absolute()
                .inset_0()
                .capture_action(cx.listener(|app, _: &Cancel, window, cx| {
                    before_escape(app, window, cx);
                }))
                .child(guard)
                .child(
                    anchored()
                        .position(open.at)
                        .snap_to_window_with_margin(px(8.0))
                        .child(open.menu.clone()),
                ),
        )
        .with_priority(LAYER)
        .into_any_element(),
    )
}

/// Above the overlays of the app and below the submenus and tooltips of the component library.
const LAYER: usize = 100;

/// A playlist the song can go to.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Choice {
    id: String,
    name: String,
    /// The song is already in it.
    has_song: bool,
}

fn playlist_choices(store: &AppStore, track_id: &str) -> Vec<Choice> {
    store
        .playlists
        .iter()
        .map(|playlist| Choice {
            id: playlist.id.clone(),
            name: playlist.name.clone(),
            has_song: playlist.tracks.iter().any(|track| track.id == track_id),
        })
        .collect()
}

/// The playlists shown at first are the ones the app last read. A playlist made elsewhere
/// joins as soon as the library answers.
fn refresh_playlists(
    app: &UltraFastApp,
    maker: MenuMaker,
    lists: Rc<RefCell<Option<WeakEntity<PopupMenu>>>>,
    shown: Vec<Choice>,
    window: &Window,
    cx: &mut Context<UltraFastApp>,
) {
    let job = app
        .store
        .spawn_backend(|backend| async move { backend.list_playlists().await });
    cx.spawn_in(window, async move |view, cx| {
        let Ok(Ok(playlists)) = job.await else {
            return;
        };
        let _ = cx.update(|window, cx| {
            let Ok(choices) = view.update(cx, |app, _| {
                app.store.playlists = playlists;
                playlist_choices(&app.store, &maker.song.track.id)
            }) else {
                return;
            };
            let submenu = lists.borrow().as_ref().and_then(WeakEntity::upgrade);
            if let Some(submenu) = submenu.filter(|_| choices != shown) {
                submenu.update(cx, |menu, cx| {
                    menu.rebuild(window, cx, |menu, _, _| maker.playlists(menu, &choices));
                });
            }
        });
    })
    .detach();
}

/// Turns entries into menu items that act on the song.
#[derive(Clone)]
struct MenuMaker {
    view: WeakEntity<UltraFastApp>,
    song: Rc<Song>,
    locale: Locale,
}

impl MenuMaker {
    const fn t(&self, en: &'static str, ja: &'static str) -> &'static str {
        crate::i18n::tr_pair(self.locale, en, ja)
    }

    fn item(
        &self,
        label: impl Into<gpui::SharedString>,
        glyph: IconName,
        act: impl Fn(&mut UltraFastApp, &Song, &mut Window, &mut Context<UltraFastApp>) + 'static,
    ) -> PopupMenuItem {
        let (view, song) = (self.view.clone(), self.song.clone());
        PopupMenuItem::new(label)
            .icon(icon(glyph))
            .on_click(move |_, window, cx| {
                let _ = view.update(cx, |app, cx| act(app, &song, window, cx));
            })
    }

    fn add(
        &self,
        menu: PopupMenu,
        entry: Entry,
        choices: &[Choice],
        lists: &Rc<RefCell<Option<WeakEntity<PopupMenu>>>>,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let item = match entry {
            Entry::Line => return menu.separator(),
            Entry::AddToPlaylist => {
                let (maker, choices, lists) = (self.clone(), choices.to_vec(), lists.clone());
                return menu.submenu_with_icon(
                    Some(icon(IconName::ListPlus)),
                    self.t("Add to playlist", "プレイリストに追加"),
                    window,
                    cx,
                    move |menu, _, cx| {
                        *lists.borrow_mut() = Some(cx.weak_entity());
                        maker.playlists(menu, &choices)
                    },
                );
            }
            Entry::Artists(mut artists) => {
                let label = self.t("Go to artist", "アーティストを開く");
                let open = |artist: ArtistRef| {
                    move |app: &mut UltraFastApp,
                          _: &Song,
                          window: &mut Window,
                          cx: &mut Context<UltraFastApp>| {
                        let ArtistRef { name, id } = artist.clone();
                        navigation::open_artist(app, id, name, window, cx);
                    }
                };
                if artists.len() > 1 {
                    let maker = self.clone();
                    return menu.submenu_with_icon(
                        Some(icon(IconName::Users)),
                        label,
                        window,
                        cx,
                        move |menu, _, _| {
                            artists.iter().fold(menu, |menu, artist| {
                                menu.item(maker.item(
                                    artist.name.clone(),
                                    IconName::UserRound,
                                    open(artist.clone()),
                                ))
                            })
                        },
                    );
                }
                self.item(label, IconName::UserRound, open(artists.remove(0)))
            }
            Entry::Queue(action) => self.item(
                action.label(self.locale),
                action.glyph(),
                move |app, song, _, cx| {
                    queue_song(app, song, action, cx);
                },
            ),
            Entry::Radio => self.item(
                self.t("Start radio", "この曲のラジオ"),
                IconName::Radio,
                |app, song, _, cx| start_radio(app, song.track.clone(), cx),
            ),
            Entry::SetLiked(liked) => self.item(
                if liked {
                    self.t("Like", "高評価")
                } else {
                    self.t("Remove like", "高評価を取り消す")
                },
                if liked {
                    IconName::Heart
                } else {
                    IconName::HeartOff
                },
                move |app, song, _, cx| {
                    library::set_liked(app, song.track.clone(), liked, cx);
                },
            ),
            Entry::Album => self.item(
                self.t("Go to album", "アルバムを開く"),
                IconName::DiscAlbum,
                |app, song, window, cx| {
                    let track = &song.track;
                    names::open_album(
                        app,
                        track.album_id.clone(),
                        track.album.as_deref().unwrap_or_default(),
                        &track.artist,
                        window,
                        cx,
                    );
                },
            ),
            Entry::CopyLink => self.item(
                self.t("Copy link", "リンクをコピー"),
                IconName::Link,
                |app, song, _, cx| {
                    if let Some(link) = song_link(&song.track) {
                        cx.write_to_clipboard(ClipboardItem::new_string(link));
                        let message = app.store.t("Link copied", "リンクをコピーしました");
                        app.store.toast("info", message);
                    }
                },
            ),
            Entry::HideRecommendation => self.item(
                self.t("Hide from recommendations", "おすすめに出さない"),
                IconName::EyeOff,
                |app, song, window, cx| {
                    if let Some(target) = recommendations::hide_target(&song.track) {
                        recommendations::hide(app, target, window, cx);
                    }
                },
            ),
            Entry::RemoveFromQueue => self.item(
                self.t("Remove from queue", "キューから外す"),
                IconName::ListX,
                |app, song, window, cx| {
                    if let TrackPlace::Queue(place) = song.place {
                        queue_undo::remove(app, place, window, cx);
                    }
                },
            ),
            Entry::RemoveFromPlaylist => self.item(
                self.t("Remove from playlist", "プレイリストから外す"),
                IconName::ListX,
                |app, song, _, cx| {
                    if let TrackPlace::Playlist { id, place } = &song.place {
                        let track = song.track.id.clone();
                        remove_from_playlist(app, id.clone(), place.clone(), track, cx);
                    }
                },
            ),
        };
        menu.item(item)
    }

    /// The playlists of this device, after the way to make a new one.
    fn playlists(&self, menu: PopupMenu, choices: &[Choice]) -> PopupMenu {
        let menu = menu
            .scrollable(true)
            .max_h(px(320.0))
            .max_w(px(280.0))
            .item(self.item(
                self.t("New playlist", "新しいプレイリスト"),
                IconName::Plus,
                |app, song, window, cx| {
                    new_playlist::open(app, vec![song.track.clone()], window, cx);
                },
            ))
            .separator();
        choices.iter().fold(menu, |menu, choice| {
            let glyph = if choice.has_song {
                IconName::Check
            } else {
                IconName::ListMusic
            };
            let choice = choice.clone();
            menu.item(
                self.item(choice.name.clone(), glyph, move |app, song, _, cx| {
                    add_to_playlist(app, &choice, song.track.clone(), cx);
                }),
            )
        })
    }
}

/// Puts a song in the queue without starting it, and says where it went.
pub(crate) fn queue_track(
    app: &UltraFastApp,
    track: Track,
    action: QueueAction,
    cx: &mut Context<UltraFastApp>,
) {
    let title = track.title.clone();
    app.run_backend(
        move |backend| async move { action.send(&*backend, track).await },
        move |app, queue, _| queueing::confirm(&mut app.store, action, queue, &title),
        cx,
    );
}

/// A song that already waits in the queue moves up instead of playing twice.
fn queue_song(
    app: &UltraFastApp,
    song: &Song,
    action: QueueAction,
    cx: &mut Context<UltraFastApp>,
) {
    let queue = &app.store.playback.queue;
    let waiting = match song.place {
        TrackPlace::Queue(place) if action == QueueAction::PlayNext && !queue.shuffle => {
            index_after_current(place.index(), queue.current_index).map(|to| (place, to))
        }
        _ => None,
    };
    let Some((place, to)) = waiting else {
        queue_track(app, song.track.clone(), action, cx);
        return;
    };
    let title = song.track.title.clone();
    app.run_backend(
        move |backend| async move { place.move_to(to, &*backend).await },
        move |app, queue, _| queueing::confirm(&mut app.store, action, queue, &title),
        cx,
    );
}

/// Where a waiting song goes to play next. `None` for the song that plays now.
fn index_after_current(index: usize, current: Option<usize>) -> Option<usize> {
    let current = current.filter(|&current| current != index)?;
    Some(if index > current {
        current + 1
    } else {
        current
    })
}

/// Plays the song now and lets similar music follow it.
pub(crate) fn start_radio(app: &UltraFastApp, track: Track, cx: &mut Context<UltraFastApp>) {
    app.run_backend(
        move |backend| async move { backend.start_radio(track).await },
        |app, snapshot, _| app.store.set_playback(snapshot),
        cx,
    );
}

fn add_to_playlist(
    app: &mut UltraFastApp,
    choice: &Choice,
    track: Track,
    cx: &mut Context<UltraFastApp>,
) {
    let locale = app.store.locale;
    let name = choice.name.clone();
    if choice.has_song {
        app.store.toast(
            "info",
            match locale {
                Locale::En => format!("Already in {name}"),
                Locale::Ja => format!("すでに「{name}」に入っています"),
            },
        );
        cx.notify();
        return;
    }
    let id = choice.id.clone();
    app.run_backend(
        move |backend| async move { backend.add_playlist_track(id, track).await },
        move |app, playlist: Playlist, _| {
            library::update_playlist(app, playlist);
            app.store.toast(
                "success",
                match locale {
                    Locale::En => format!("Added to {name}"),
                    Locale::Ja => format!("「{name}」に追加しました"),
                },
            );
        },
        cx,
    );
}

fn remove_from_playlist(
    app: &UltraFastApp,
    playlist: String,
    place: PlaylistPlace,
    track: String,
    cx: &mut Context<UltraFastApp>,
) {
    app.run_backend(
        move |backend| async move { take_out(&*backend, playlist, place, track).await },
        |app, (playlist, removed), _| {
            let (level, message) = if removed {
                let message = match app.store.locale {
                    Locale::En => format!("Removed from {}", playlist.name),
                    Locale::Ja => format!("「{}」から外しました", playlist.name),
                };
                ("success", message)
            } else {
                let message = app.store.t(
                    "The playlist has changed. Please try again.",
                    "プレイリストが変わりました。もう一度お試しください。",
                );
                ("info", message.to_owned())
            };
            library::update_playlist(app, playlist);
            app.store.toast(level, message);
        },
        cx,
    );
}

/// Takes the song at `place` out of a playlist. The answer is the playlist as it is now, and
/// whether the song was taken out. It stays where the list on screen was an older one.
async fn take_out(
    backend: &dyn RytmBackend,
    playlist: String,
    place: PlaylistPlace,
    track: String,
) -> BackendResult<(Playlist, bool)> {
    let answer = backend
        .remove_playlist_track(playlist.clone(), track, Some(place))
        .await;
    match answer {
        Err(BackendError::BadRequest(reason)) if reason == "playlist_changed" => {
            Ok((backend.music_playlist(playlist).await?, false))
        }
        answer => answer.map(|playlist| (playlist, true)),
    }
}

type OpenAt = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;

/// Hears a right click on any element without touching its layout.
struct MenuTarget {
    child: AnyElement,
    open: OpenAt,
}

impl Element for MenuTarget {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        self.child.prepaint(window, cx);
        hitbox
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (hitbox, open) = (hitbox.clone(), self.open.clone());
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble
                && event.button == MouseButton::Right
                && hitbox.is_hovered(window)
            {
                cx.stop_propagation();
                open(event.position, window, cx);
            }
        });
        self.child.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use rytm_core::QueueState;

    use super::*;
    use crate::state::tests::test_store;

    fn song() -> Track {
        Track {
            id: "dQw4w9WgXcQ".into(),
            title: "花に亡霊".into(),
            artist: "ヨルシカ".into(),
            artist_id: Some("UCa".into()),
            album: Some("盗作".into()),
            album_id: Some("MPREb_1".into()),
            ..Default::default()
        }
    }

    fn offered(track: &Track, place: TrackPlace) -> Vec<Entry> {
        entries(track, &place, false)
            .into_iter()
            .filter(|entry| *entry != Entry::Line)
            .collect()
    }

    fn queued(index: usize) -> TrackPlace {
        TrackPlace::Queue(QueuePlace::new(&QueueState::default(), index))
    }

    fn common() -> Vec<Entry> {
        vec![
            Entry::Queue(QueueAction::PlayNext),
            Entry::Queue(QueueAction::AddToEnd),
            Entry::Radio,
            Entry::AddToPlaylist,
            Entry::SetLiked(true),
            Entry::Artists(vec![ArtistRef {
                name: "ヨルシカ".into(),
                id: Some("UCa".into()),
            }]),
            Entry::Album,
            Entry::CopyLink,
        ]
    }

    #[test]
    fn every_place_offers_the_same_choices_and_adds_its_own_last() {
        for (place, own) in [
            (TrackPlace::List, None),
            (TrackPlace::Recommendation, Some(Entry::HideRecommendation)),
            (queued(3), Some(Entry::RemoveFromQueue)),
            (
                TrackPlace::Playlist {
                    id: "mix".into(),
                    place: PlaylistPlace {
                        index: 3,
                        updated_at: "today".into(),
                    },
                },
                Some(Entry::RemoveFromPlaylist),
            ),
        ] {
            let expected: Vec<_> = common().into_iter().chain(own).collect();
            assert_eq!(offered(&song(), place.clone()), expected, "{place:?}");
        }
    }

    #[test]
    fn a_song_without_an_album_offers_no_album() {
        for album in [None, Some(String::new()), Some("  ".into())] {
            let track = Track { album, ..song() };
            let offered = offered(&track, TrackPlace::List);
            assert!(!offered.contains(&Entry::Album));
            assert!(offered.contains(&Entry::CopyLink));
        }
    }

    #[test]
    fn a_file_on_this_device_offers_only_what_works_for_it() {
        let file = Track {
            id: "local:abc".into(),
            title: "demo.flac".into(),
            artist: "Local File".into(),
            album: Some("Demos".into()),
            source: MediaSource::Local,
            ..Default::default()
        };
        assert_eq!(
            offered(&file, queued(0)),
            [
                Entry::Queue(QueueAction::PlayNext),
                Entry::Queue(QueueAction::AddToEnd),
                Entry::AddToPlaylist,
                Entry::SetLiked(true),
                Entry::RemoveFromQueue,
            ]
        );
        assert_eq!(song_link(&file), None);
    }

    #[test]
    fn lines_only_separate_groups_that_are_there() {
        for track in [song(), Track::default()] {
            for place in [TrackPlace::List, queued(0)] {
                let entries = entries(&track, &place, true);
                assert_ne!(entries.first(), Some(&Entry::Line));
                assert_ne!(entries.last(), Some(&Entry::Line));
                assert!(
                    !entries
                        .windows(2)
                        .any(|pair| pair == [Entry::Line, Entry::Line])
                );
            }
        }
    }

    #[test]
    fn the_like_entry_knows_a_song_liked_anywhere_and_a_like_reaches_every_copy() {
        let (_rt, mut store) = test_store();
        let track = song();
        let offers = |store: &AppStore, entry: Entry| {
            entries(&track, &TrackPlace::List, is_liked(store, &track)).contains(&entry)
        };
        assert!(offers(&store, Entry::SetLiked(true)));
        store.liked.push(track.clone());
        assert!(offers(&store, Entry::SetLiked(false)));

        store.playback.current_track = Some(track.clone());
        store.playback.queue.items = vec![track.clone(), Track::default(), track.clone()];
        store.history.push(track.clone());
        store.mark_liked(&track.id, true);
        assert!(store.playback.current_track.as_ref().unwrap().is_liked);
        let queued: Vec<_> = store
            .playback
            .queue
            .items
            .iter()
            .map(|t| t.is_liked)
            .collect();
        assert_eq!(queued, [true, false, true]);
        store.mark_liked(&track.id, false);
        assert!(!store.playback.current_track.as_ref().unwrap().is_liked);
    }

    #[test]
    fn a_waiting_song_moves_right_behind_the_current_one() {
        assert_eq!(index_after_current(2, Some(2)), None);
        assert_eq!(index_after_current(2, None), None);

        let order = |from: usize| {
            let mut songs = vec!["a", "b", "now", "c", "d"];
            let to = index_after_current(from, Some(2)).unwrap();
            let song = songs.remove(from);
            songs.insert(to, song);
            songs
        };
        assert_eq!(order(4), ["a", "b", "now", "d", "c"]);
        assert_eq!(order(0), ["b", "now", "a", "c", "d"]);
    }

    fn ids(tracks: &[Track]) -> Vec<&str> {
        tracks.iter().map(|track| track.id.as_str()).collect()
    }

    fn copies(ids: &[&str]) -> Vec<Track> {
        let copy = |id: &&str| Track {
            id: (*id).into(),
            ..song()
        };
        ids.iter().map(copy).collect()
    }

    #[test]
    fn only_the_chosen_copy_of_a_song_leaves_a_playlist() {
        let (runtime, store) = test_store();
        let backend = store.server_state.backend.clone();
        runtime.block_on(async {
            let songs = copies(&["a", "b", "a"]);
            let made = backend.create_playlist("Mix".into(), None, songs);
            let shown = made.await.unwrap();
            let place = third(&shown);
            let (list, removed) = take_out(&*backend, shown.id, place, "a".into())
                .await
                .unwrap();
            assert!(removed);
            assert_eq!(ids(&list.tracks), ["a", "b"]);
        });
    }

    #[test]
    fn a_playlist_changed_elsewhere_keeps_its_songs_and_is_read_again() {
        let (runtime, store) = test_store();
        let backend = store.server_state.backend.clone();
        runtime.block_on(async {
            let songs = copies(&["a", "b", "a", "c", "a"]);
            let made = backend.create_playlist("Mix".into(), None, songs);
            let shown = made.await.unwrap();
            for song in ["a", "b"] {
                let elsewhere = backend.remove_playlist_track(shown.id.clone(), song.into(), None);
                elsewhere.await.unwrap();
            }
            // The third song is an "a" again, but another one than on screen.
            let place = third(&shown);
            let (list, removed) = take_out(&*backend, shown.id, place, "a".into())
                .await
                .unwrap();
            assert!(!removed);
            assert_eq!(ids(&list.tracks), ["a", "c", "a"]);
        });
    }

    fn third(list: &Playlist) -> PlaylistPlace {
        PlaylistPlace {
            index: 2,
            updated_at: list.updated_at.clone(),
        }
    }

    #[test]
    fn a_playlist_that_has_the_song_is_marked() {
        let (_rt, mut store) = test_store();
        let list = |id: &str, tracks: Vec<Track>| Playlist {
            id: id.into(),
            name: id.to_uppercase(),
            description: None,
            cover_url: None,
            tracks,
            created_at: String::new(),
            updated_at: String::new(),
        };
        store.playlists = vec![list("a", vec![song()]), list("b", Vec::new())];
        let choices = playlist_choices(&store, &song().id);
        let marks: Vec<_> = choices
            .iter()
            .map(|choice| (choice.name.as_str(), choice.has_song))
            .collect();
        assert_eq!(marks, [("A", true), ("B", false)]);
    }
}
