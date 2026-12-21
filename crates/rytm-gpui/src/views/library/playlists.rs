//! The playlist pages: every playlist with its picture, and the open one with its cover, its
//! length and the ways to start it. Playlists of this device and of YouTube Music look the same.

use std::{collections::HashMap, path::PathBuf, rc::Rc};

use gpui::{
    Anchor, AnyElement, AppContext as _, Div, ElementId, Entity, FontWeight, InteractiveElement,
    IntoElement, ObjectFit, ParentElement, Stateful, StatefulInteractiveElement, Styled,
    StyledImage, Window, div, img, prelude::FluentBuilder as _, px, rgb, uniform_list,
};
use gpui_component::{
    ActiveTheme, Disableable, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
};
use rytm_core::{Playlist, Track};
use rytm_server::ExportFormat;

use super::{
    AppCx, LibraryUi, Start, play_list, random_below,
    rows::{TrackList, empty, pressable, track_list},
};
use crate::{
    app::UltraFastApp,
    components::cover_flow::missing_cover,
    http_client::{sized_cover_url, track_cover_url},
    i18n::Text,
    icons::IconName,
    state::LibraryTab,
    views::{catalog::subtitle, facts::Songs},
};

/// Narrower than this, the playlists and the open playlist take turns on the page.
pub(super) const PLAYLIST_SPLIT_WIDTH: f32 = 740.0;
const PICKER_GROUP: &str = "library-playlist";
const PICTURE: f32 = 132.0;
const SMALL_PICTURE: f32 = 84.0;
const PICKER_PICTURE: f32 = 44.0;
/// Two lines of a name, one of detail, and the padding.
const PICKER_ROW: f32 = 68.0;

pub(super) fn picker_width(content: f32) -> f32 {
    (content * 0.25).clamp(248.0, 340.0)
}

/// What a playlist shows of its songs.
#[derive(Clone)]
struct Summary {
    /// Places of the songs whose covers stand for the playlist.
    covers: Rc<[usize]>,
    songs: Songs,
}

/// The summaries of the playlists on the page. The songs of a playlist are only read again
/// when it has changed.
#[derive(Default)]
pub(super) struct Summaries(HashMap<String, (String, Summary)>);

impl Summaries {
    fn of(&mut self, playlist: &Playlist) -> Summary {
        if let Some((updated_at, summary)) = self.0.get(&playlist.id)
            && *updated_at == playlist.updated_at
        {
            return summary.clone();
        }
        let summary = Summary {
            covers: collage(&playlist.tracks).into(),
            songs: Songs::of(playlist.tracks.iter().map(|track| track.duration_ms)),
        };
        let read = (playlist.updated_at.clone(), summary.clone());
        self.0.insert(playlist.id.clone(), read);
        summary
    }
}

/// The songs whose covers stand for a playlist that has none: four different covers, or the
/// first one alone.
fn collage(tracks: &[Track]) -> Vec<usize> {
    let url = |song: usize| tracks[song].thumbnail_url.trim();
    let mut covers: Vec<usize> = Vec::new();
    for song in 0..tracks.len() {
        if !url(song).is_empty() && !covers.iter().any(|&seen| url(seen) == url(song)) {
            covers.push(song);
        }
        if covers.len() == 4 {
            return covers;
        }
    }
    covers.truncate(1);
    covers
}

/// The playlist's own cover, or those of its songs.
fn covers(playlist: &Playlist, summary: &Summary, side: f32, scale: f32) -> Vec<String> {
    let own = playlist.cover_url.as_deref();
    if let Some(own) = own.and_then(|cover| sized_cover_url(cover, side, scale)) {
        return vec![own];
    }
    let songs = &summary.covers;
    let part = if songs.len() == 4 { side / 2.0 } else { side };
    let songs = songs.iter().filter_map(|&song| playlist.tracks.get(song));
    songs
        .filter_map(|track| track_cover_url(track, part, scale))
        .collect()
}

fn picture(id: &str, covers: Vec<String>, side: f32, cx: &AppCx<'_>) -> Div {
    let theme = cx.theme();
    let frame = div()
        .size(px(side))
        .flex_none()
        .flex()
        .flex_wrap()
        .rounded(px((side * 0.08).clamp(6.0, 10.0)))
        .overflow_hidden()
        .bg(theme.muted);
    if covers.is_empty() {
        return frame.child(missing_cover(id));
    }
    let part = if covers.len() == 4 { side / 2.0 } else { side };
    frame.children(covers.into_iter().map(|url| {
        div()
            .size(px(part))
            .flex_none()
            .child(img(url).size_full().object_fit(ObjectFit::Cover))
    }))
}

fn picker_row(
    id: impl Into<ElementId>,
    picture: Div,
    name: String,
    detail: String,
    open: bool,
    app: &UltraFastApp,
    cx: &AppCx<'_>,
) -> Stateful<Div> {
    let accent = rgb(app.active_palette().accent);
    let row = div()
        .w_full()
        .h(px(PICKER_ROW))
        .flex()
        .items_center()
        .gap_2p5()
        .px_1p5()
        .rounded(px(8.0))
        .border_1()
        .border_color(gpui::transparent_black())
        .when(open, |row| {
            row.bg(accent.alpha(0.12)).border_color(accent.alpha(0.4))
        });
    pressable(row, id, PICKER_GROUP, name.clone(), app, cx)
        .child(picture)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    // Two lines, so a long name stays whole.
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .font_weight(FontWeight::MEDIUM)
                        .when(open, |name| name.text_color(accent))
                        .overflow_hidden()
                        .text_ellipsis()
                        .line_clamp(2)
                        .child(name),
                )
                .when(!detail.is_empty(), |text| {
                    text.child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .truncate()
                            .child(detail),
                    )
                }),
        )
}

/// The column of playlists under `top`. Only the rows on screen are built, each by `row`.
fn picker(
    id: &'static str,
    content: f32,
    top: Option<Div>,
    playlists: usize,
    row: impl Fn(&UltraFastApp, usize, f32, &mut AppCx<'_>) -> Option<AnyElement> + 'static,
    cx: &mut AppCx<'_>,
) -> Div {
    let rows = uniform_list(
        id,
        playlists,
        cx.processor(move |app, range: std::ops::Range<usize>, window, cx| {
            let scale = window.scale_factor();
            range
                .filter_map(|index| row(app, index, scale, cx))
                .collect()
        }),
    );
    div()
        .map(|list| {
            if content >= PLAYLIST_SPLIT_WIDTH {
                list.w(px(picker_width(content))).pr_3().border_r_1()
            } else {
                list.w_full()
            }
        })
        .flex_shrink_0()
        .h_full()
        .min_h_0()
        .border_color(cx.theme().border)
        .flex()
        .flex_col()
        .children(top)
        .child(rows.flex_1().min_h_0())
}

fn action(id: &'static str, label: &'static str, symbol: IconName) -> Button {
    Button::new(id)
        .label(label)
        .icon(symbol)
        .rounded(px(16.0))
        .px_3()
}

/// Plays a whole list, in order or shuffled.
pub(super) fn start_buttons(list: TrackList, app: &UltraFastApp, cx: &AppCx<'_>) -> [Button; 2] {
    let store = &app.store;
    let nothing = list.tracks(store).is_empty();
    let start = |how: Start| {
        cx.listener(move |app: &mut UltraFastApp, _: &gpui::ClickEvent, _, cx| {
            play_list(app, list.tracks(&app.store).to_vec(), how, cx);
        })
    };
    [
        action("library-play", store.tr(Text::Play), IconName::Play)
            .primary()
            .disabled(nothing)
            .on_click(start(Start::InOrder)),
        action(
            "library-shuffle",
            store.t("Shuffle", "シャッフル"),
            IconName::Shuffle,
        )
        .disabled(nothing)
        .on_click(start(Start::Shuffled)),
    ]
}

/// Similar music without end, from any song of the playlist, so it differs from time to time.
fn radio_button(list: TrackList, app: &UltraFastApp, cx: &AppCx<'_>) -> Button {
    let store = &app.store;
    action("library-radio", store.t("Radio", "ラジオ"), IconName::Radio)
        .tooltip(store.t(
            "Keep playing music like this playlist",
            "このプレイリストに似た曲を続けて再生",
        ))
        .disabled(list.tracks(store).is_empty())
        .on_click(cx.listener(move |app, _, _, cx| {
            let tracks = list.tracks(&app.store);
            let Some(seed) = tracks.get(random_below(tracks.len())).cloned() else {
                return;
            };
            app.run_backend(
                move |backend| async move { backend.start_radio(seed).await },
                |app, playback, _| app.store.set_playback(playback),
                cx,
            );
        }))
}

fn head(
    list: TrackList,
    playlist: &Playlist,
    summary: &Summary,
    app: &UltraFastApp,
    window: &Window,
    cx: &AppCx<'_>,
) -> Div {
    let store = &app.store;
    let muted = cx.theme().muted_foreground;
    let content = app.content_width(window);
    let roomy = content >= 900.0 && window.viewport_size().height >= px(640.0);
    let side = if roomy { PICTURE } else { SMALL_PICTURE };
    let covers = covers(playlist, summary, side, window.scale_factor());
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap_4()
        .child(picture(&playlist.id, covers, side, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(px(if roomy { 24.0 } else { 18.0 }))
                        .line_height(px(if roomy { 30.0 } else { 24.0 }))
                        .font_weight(FontWeight::BOLD)
                        .overflow_hidden()
                        .text_ellipsis()
                        .line_clamp(2)
                        .child(playlist.name.clone()),
                )
                .when_some(
                    playlist
                        .description
                        .clone()
                        .filter(|text| !text.trim().is_empty()),
                    |text, description| {
                        text.child(
                            div()
                                .text_sm()
                                .text_color(muted)
                                .overflow_hidden()
                                .text_ellipsis()
                                .line_clamp(2)
                                .child(description),
                        )
                    },
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child(summary.songs.facts(store.locale)),
                )
                .child(
                    div()
                        .pt_1p5()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .children(start_buttons(list, app, cx))
                        .child(radio_button(list, app, cx))
                        .when(list == TrackList::Playlist, |row| {
                            row.child(more_menu(playlist, app, cx))
                        }),
                ),
        )
}

fn more_menu(playlist: &Playlist, app: &UltraFastApp, cx: &AppCx<'_>) -> impl IntoElement + use<> {
    let store = &app.store;
    let label = store.t("More", "その他");
    let exports = [
        (
            ExportFormat::M3u8,
            store.t("Export as .m3u8", ".m3u8 に書き出す"),
        ),
        (
            ExportFormat::Json,
            store.t("Export as .json", ".json に書き出す"),
        ),
    ];
    let delete = store.t("Delete playlist", "プレイリストを削除");
    let (id, name) = (playlist.id.clone(), playlist.name.clone());
    let view = cx.entity().downgrade();
    Button::new("playlist-more")
        .ghost()
        .icon(IconName::Ellipsis)
        .tooltip(label)
        .accessibility_label(label)
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
            let menu = exports.into_iter().fold(menu, |menu, (format, label)| {
                let (view, id, name) = (view.clone(), id.clone(), name.clone());
                menu.item(PopupMenuItem::new(label).icon(IconName::FileDown).on_click(
                    move |_, _, cx| {
                        let _ =
                            view.update(cx, |app, cx| export(app, id.clone(), &name, format, cx));
                    },
                ))
            });
            let (view, id) = (view.clone(), id.clone());
            menu.separator().item(
                PopupMenuItem::new(delete)
                    .icon(IconName::Trash)
                    .danger()
                    .on_click(move |_, _, cx| {
                        let _ = view.update(cx, |app, cx| {
                            app.store.confirm_delete_playlist_id = Some(id.clone());
                            cx.notify();
                        });
                    }),
            )
        })
}

fn back_button(id: &'static str, app: &UltraFastApp) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .label(app.store.t("All playlists", "プレイリスト一覧"))
        .icon(IconName::ListMusic)
}

/// The playlists beside the open one, or one of the two where they do not fit together.
fn page(split: bool, picker: impl IntoElement, open: Option<Div>, hint: Div) -> Div {
    let detail = |body: Div| body.flex_1().min_w_0().min_h_0().flex().flex_col().gap_3();
    let page = div().flex().flex_1().min_h_0().gap_4();
    match (split, open) {
        (true, open) => page.child(picker).child(detail(open.unwrap_or(hint))),
        (false, Some(open)) => page.child(detail(open)),
        (false, None) => page.child(picker),
    }
}

pub(super) fn local(
    app: &mut UltraFastApp,
    ui: &Entity<LibraryUi>,
    window: &mut Window,
    cx: &mut AppCx<'_>,
) -> Div {
    let new_name = app.store.t("New playlist name", "新しいプレイリストの名前");
    let input = if let Some(input) = &app.store.new_playlist_input {
        input.clone()
    } else {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(new_name));
        cx.subscribe_in(&input, window, |app, input, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                create_playlist(app, input, window, cx);
            }
        })
        .detach();
        app.store.new_playlist_input = Some(input.clone());
        input
    };
    let app = &*app;
    let store = &app.store;
    let content = app.content_width(window);
    let split = content >= PLAYLIST_SPLIT_WIDTH;
    let create = store.t("Create playlist", "プレイリストを作成");
    let new_playlist = div()
        .flex_none()
        .flex()
        .items_center()
        .gap_1()
        .pb_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(Input::new(&input).aria_label(new_name)),
        )
        .child(
            Button::new("playlist-create")
                .icon(IconName::Plus)
                .tooltip(create)
                .accessibility_label(create)
                .on_click(
                    cx.listener(move |app, _, window, cx| create_playlist(app, &input, window, cx)),
                ),
        );
    let state = ui.clone();
    let picker = picker(
        "library-playlist-master",
        content,
        Some(new_playlist),
        store.playlists.len(),
        move |app, index, scale, cx| {
            let playlist = app.store.playlists.get(index)?;
            let id = playlist.id.clone();
            let open = app.store.selected_playlist_id.as_ref() == Some(&id);
            let summary = state.update(cx, |state, _| state.summaries.of(playlist));
            let covers = covers(playlist, &summary, PICKER_PICTURE, scale);
            let picture = picture(&id, covers, PICKER_PICTURE, cx);
            let facts = summary.songs.facts(app.store.locale);
            let name = playlist.name.clone();
            let row = picker_row(
                ("playlist-select", index),
                picture,
                name,
                facts,
                open,
                app,
                cx,
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                let chosen = app.store.playlists.iter().find(|p| p.id == id).cloned();
                app.store.selected_playlist_id = Some(id.clone());
                app.store.selected_playlist = chosen;
                app.store.confirm_delete_playlist_id = None;
                cx.notify();
            }));
            Some(row.into_any_element())
        },
        cx,
    );
    let open = store.selected_playlist.as_ref().map(|playlist| {
        let summary = ui.update(cx, |state, _| state.summaries.of(playlist));
        div()
            .when(!split, |detail| {
                detail.child(
                    div()
                        .flex()
                        .child(back_button("playlist-back", app).on_click(cx.listener(
                            |app, _, _, cx| {
                                app.store.selected_playlist = None;
                                app.store.selected_playlist_id = None;
                                app.store.confirm_delete_playlist_id = None;
                                cx.notify();
                            },
                        ))),
                )
            })
            .child(head(
                TrackList::Playlist,
                playlist,
                &summary,
                app,
                window,
                cx,
            ))
            .child(track_list(
                TrackList::Playlist,
                format!("library-playlist-tracks-{}", playlist.id),
                app,
                ui,
                cx,
            ))
    });
    let hint = empty(
        store.t(
            "Select a playlist or create one",
            "プレイリストを選択するか、新しく作成してください",
        ),
        cx,
    );
    page(split, picker, open, hint)
}

pub(super) fn cloud(
    app: &UltraFastApp,
    ui: &Entity<LibraryUi>,
    window: &mut Window,
    cx: &mut AppCx<'_>,
) -> Div {
    let store = &app.store;
    let content = app.content_width(window);
    let split = content >= PLAYLIST_SPLIT_WIDTH;
    let chosen = ui.read(cx).cloud_selected.clone();
    let choose = ui.clone();
    let picker = picker(
        "cloud-playlist-master",
        content,
        None,
        store.cloud_playlists.len(),
        move |app, index, scale, cx| {
            let playlist = app.store.cloud_playlists.get(index)?;
            let (id, ui) = (playlist.id.clone(), choose.clone());
            let open = ui.read(cx).cloud_selected.as_ref() == Some(&id);
            let cover = sized_cover_url(&playlist.thumbnail_url, PICKER_PICTURE, scale);
            let covers = cover.into_iter().collect();
            let picture = picture(&id, covers, PICKER_PICTURE, cx);
            let detail = playlist.subtitle.as_deref().map(subtitle);
            let name = playlist.title.clone();
            let row = picker_row(
                ("cloud-playlist", index),
                picture,
                name,
                detail.unwrap_or_default(),
                open,
                app,
                cx,
            )
            .on_click(cx.listener(move |app, _, _, cx| open_cloud(app, &ui, id.clone(), cx)));
            Some(row.into_any_element())
        },
        cx,
    );
    let open = chosen.map(|_| {
        let back = ui.clone();
        let detail = div().when(!split, |detail| {
            detail.child(
                div().flex().child(
                    back_button("cloud-playlist-back", app).on_click(cx.listener(
                        move |app, _, _, cx| {
                            back.update(cx, |state, _| state.cloud_selected = None);
                            app.store.cloud_playlist = None;
                            cx.notify();
                        },
                    )),
                ),
            )
        });
        match &store.cloud_playlist {
            Some(playlist) => {
                let list = TrackList::CloudPlaylist;
                let summary = ui.update(cx, |state, _| state.summaries.of(playlist));
                detail
                    .child(head(list, playlist, &summary, app, window, cx))
                    .child(track_list(
                        list,
                        format!("library-cloud-playlist-{}", playlist.id),
                        app,
                        ui,
                        cx,
                    ))
            }
            None => detail.child(empty(store.tr(Text::Loading), cx)),
        }
    });
    let hint = empty(
        store.t("Select a playlist", "プレイリストを選択してください"),
        cx,
    );
    page(split, picker, open, hint)
}

fn open_cloud(app: &mut UltraFastApp, ui: &Entity<LibraryUi>, id: String, cx: &mut AppCx<'_>) {
    let request_id = id.clone();
    let account = app.store.account.clone();
    let auth_generation = app.store.auth_generation;
    app.store.cloud_playlist = None;
    let (revision, request) = ui.update(cx, |state, cx| {
        state.cloud_request += 1;
        state.cloud_selected = Some(id.clone());
        cx.notify();
        (state.revision, state.cloud_request)
    });
    let ui = ui.downgrade();
    app.run_backend(
        move |backend| async move { Ok(backend.music_playlist(request_id).await) },
        move |app, result, cx| {
            if auth_generation != app.store.auth_generation
                || app.store.account != account
                || app.store.library_tab != LibraryTab::CloudPlaylists
            {
                return;
            }
            let _ = ui.update(cx, |state, _| {
                if state.revision != revision
                    || state.cloud_request != request
                    || state.cloud_selected.as_ref() != Some(&id)
                {
                    return;
                }
                match result {
                    Ok(playlist) => app.store.cloud_playlist = Some(playlist),
                    Err(error) => {
                        state.cloud_selected = None;
                        app.store.toast("error", error.to_string());
                    }
                }
            });
        },
        cx,
    );
}

pub(crate) fn update_playlist(app: &mut UltraFastApp, playlist: Playlist) {
    if app.store.selected_playlist_id.as_ref() == Some(&playlist.id) {
        app.store.selected_playlist = Some(playlist.clone());
    }
    if let Some(row) = app
        .store
        .playlists
        .iter_mut()
        .find(|row| row.id == playlist.id)
    {
        *row = playlist;
    } else {
        app.store.playlists.push(playlist);
    }
}

fn create_playlist(
    app: &mut UltraFastApp,
    input: &Entity<InputState>,
    window: &mut Window,
    cx: &mut AppCx<'_>,
) {
    let state = input.read(cx);
    let name = state.value().trim().to_owned();
    if name.is_empty() || state.is_composing() {
        return;
    }
    input.update(cx, |input, cx| input.set_value("", window, cx));
    app.run_backend(
        move |backend| async move { backend.create_playlist(name, None, Vec::new()).await },
        |app, playlist, _| {
            app.store.selected_playlist_id = Some(playlist.id.clone());
            update_playlist(app, playlist);
        },
        cx,
    );
}

fn export(app: &UltraFastApp, id: String, name: &str, format: ExportFormat, cx: &mut AppCx<'_>) {
    let name = name
        .chars()
        .map(|ch| {
            if ch.is_control() || "<>:\"/\\|?*".contains(ch) {
                '_'
            } else {
                ch
            }
        })
        .take(90)
        .collect::<String>();
    let stem = name.trim_matches([' ', '.']);
    let suggested = format!(
        "{}.{}",
        if stem.is_empty() { "playlist" } else { stem },
        format.as_str()
    );
    let directory = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(|home| PathBuf::from(home).join("Downloads"))
        .filter(|path| path.is_dir())
        .unwrap_or_else(|| app.store.data_dir.clone());
    let picked = cx.prompt_for_new_path(&directory, Some(&suggested));
    let runtime = app.store.runtime.clone();
    let backend = app.store.server_state.backend.clone();
    let success = app
        .store
        .t("Playlist exported", "プレイリストを書き出しました");
    cx.spawn(async move |view, cx| {
        let result: anyhow::Result<PathBuf> = async {
            let Some(mut path) = picked.await?? else {
                return Ok(PathBuf::new());
            };
            if path.extension().is_none() {
                path.set_extension(format.as_str());
            }
            runtime
                .spawn(async move {
                    let document = backend.export_playlist(id, format).await?;
                    tokio::fs::write(&path, document).await?;
                    Ok(path)
                })
                .await?
        }
        .await;
        let _ = view.update(cx, |app, cx| {
            match result {
                Ok(path) if !path.as_os_str().is_empty() => app
                    .store
                    .toast("info", format!("{success} · {}", path.display())),
                Ok(_) => return,
                Err(error) => app.store.toast("error", error.to_string()),
            }
            cx.notify();
        });
    })
    .detach();
}

fn cancel_delete(app: &mut UltraFastApp, window: &mut Window, cx: &mut AppCx<'_>) {
    app.store.confirm_delete_playlist_id = None;
    app.window_focus.focus(window, cx);
    cx.notify();
}

pub(super) fn delete_dialog(
    app: &UltraFastApp,
    id: &str,
    window: &mut Window,
    cx: &mut AppCx<'_>,
) -> Div {
    let id = id.to_owned();
    let store = &app.store;
    // The question takes the keyboard, so Escape answers it and Tab reaches its buttons.
    let focus = window
        .use_keyed_state("playlist-delete-focus", cx, |window, cx| {
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            focus
        })
        .read(cx)
        .clone();
    div()
        .track_focus(&focus)
        .on_key_down(cx.listener(|app, event: &gpui::KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" {
                cancel_delete(app, window, cx);
                cx.stop_propagation();
            }
        }))
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .bg(gpui::rgba(0x00000066))
        .child(
            div()
                .w(px(390.))
                .max_w_full()
                .p_4()
                .flex()
                .flex_col()
                .gap_3()
                .rounded_lg()
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().popover)
                .child(
                    div()
                        .text_lg()
                        .child(store.t("Delete playlist?", "プレイリストを削除しますか？")),
                )
                .children(
                    store
                        .playlists
                        .iter()
                        .find(|playlist| playlist.id == id)
                        .map(|playlist| playlist.name.clone()),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("playlist-delete-cancel")
                                .ghost()
                                .small()
                                .label(store.t("Cancel", "キャンセル"))
                                .on_click(
                                    cx.listener(|app, _, window, cx| {
                                        cancel_delete(app, window, cx)
                                    }),
                                ),
                        )
                        .child(
                            Button::new("playlist-delete-confirm")
                                .danger()
                                .small()
                                .label(store.t("Delete playlist", "プレイリストを削除"))
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    app.window_focus.focus(window, cx);
                                    delete(app, &id, cx);
                                })),
                        ),
                ),
        )
}

fn delete(app: &mut UltraFastApp, id: &str, cx: &mut AppCx<'_>) {
    if app.store.confirm_delete_playlist_id.as_deref() != Some(id) {
        return;
    }
    app.store.confirm_delete_playlist_id = None;
    let (request_id, deleted_id) = (id.to_owned(), id.to_owned());
    app.run_backend(
        move |backend| async move { backend.delete_playlist(request_id).await },
        move |app, _, _| {
            app.store.playlists.retain(|p| p.id != deleted_id);
            if app.store.selected_playlist_id.as_ref() == Some(&deleted_id) {
                let next = app.store.playlists.first().cloned();
                app.store.selected_playlist_id = next.as_ref().map(|p| p.id.clone());
                app.store.selected_playlist = next;
            }
        },
        cx,
    );
    cx.notify();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn songs(covers: &[&str]) -> Vec<Track> {
        covers
            .iter()
            .map(|cover| Track {
                thumbnail_url: (*cover).into(),
                ..Default::default()
            })
            .collect()
    }

    fn shown<'a>(covers: &[&'a str]) -> Vec<&'a str> {
        let songs = collage(&songs(covers));
        songs.into_iter().map(|song| covers[song]).collect()
    }

    #[test]
    fn a_playlist_picture_has_four_different_covers_or_a_single_one() {
        assert_eq!(
            shown(&["a", "a", "b", "", "b", "c", "d", "e"]),
            ["a", "b", "c", "d"]
        );
        assert_eq!(shown(&["", "a", "b", "a", "c"]), ["a"]);
        assert!(shown(&["", " "]).is_empty());
        assert!(shown(&[]).is_empty());
    }

    #[test]
    fn the_songs_of_a_playlist_are_read_once_until_it_changes() {
        let mut playlist = Playlist {
            id: "mix".into(),
            name: "Mix".into(),
            description: None,
            cover_url: None,
            tracks: songs(&["a", "b", "c", "d"]),
            created_at: "2026-12-01T00:00:00Z".into(),
            updated_at: "2026-12-01T00:00:00Z".into(),
        };
        let mut summaries = Summaries::default();
        let first = summaries.of(&playlist);
        for _ in 0..3 {
            assert!(Rc::ptr_eq(&first.covers, &summaries.of(&playlist).covers));
        }

        playlist.tracks.remove(0);
        playlist.updated_at = "2026-12-22T00:00:00Z".into();
        let changed = summaries.of(&playlist);
        assert_eq!(*changed.covers, [0], "three covers make no picture of four");
        assert_eq!(changed.songs, Songs::of([0; 3]));
    }

    #[test]
    fn a_playlist_name_of_twenty_wide_characters_is_never_cut_in_the_list() {
        for window in [964.0, 1_056.0, 2_318.0] {
            let text = picker_width(window) - 13.0 - 14.0 - PICKER_PICTURE - 10.0;
            assert!(2.0 * (text / 13.0).floor() >= 20.0, "{window}px");
        }
    }
}
