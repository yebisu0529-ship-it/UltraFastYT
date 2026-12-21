use std::collections::HashSet;

use gpui::{
    ClickEvent, Context, Div, ElementId, Entity, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Stateful, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    notification::Notification,
    tooltip::Tooltip,
};
use rytm_core::{HiddenRecommendation, Track};

use crate::{
    app::{ControlAction, UltraFastApp},
    i18n::{Locale, Text},
    icons::{IconName, icon},
    state::{AppStore, SettingsTab},
};

/// Undo toasts are keyed by song id, so hiding the same song again replaces its toast.
struct UndoHide;

const LIST_PAGE: usize = 30;

/// The entry the backend keeps for a hidden song, or `None` when the backend would refuse it
/// (a local file, for one), so no hide control is offered for that song.
pub(crate) fn hide_target(track: &Track) -> Option<HiddenRecommendation> {
    HiddenRecommendation {
        id: track.id.clone(),
        title: track.title.clone(),
        artist: track.artist.clone(),
    }
    .normalized()
}

pub(super) fn hide_label(store: &AppStore) -> &'static str {
    store.t("Hide from recommendations", "おすすめに表示しない")
}

/// An eye-off control that hides `track` from recommendations. Callers size and colour it for
/// the row or cover it sits on.
pub(super) fn hide_button(
    id: impl Into<ElementId>,
    track: &Track,
    label: &'static str,
    icon_size: f32,
    cx: &Context<UltraFastApp>,
) -> Option<Stateful<Div>> {
    let target = hide_target(track)?;
    Some(
        div()
            .id(id)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |app, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                // The next song slides under the pointer once this one leaves, so the second
                // click of a double click must not hide it too.
                if event.click_count() == 1 {
                    hide(app, target.clone(), window, cx);
                }
            }))
            .child(icon(IconName::EyeOff).size(px(icon_size))),
    )
}

pub(super) fn open_hidden_songs(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    app.dispatch(ControlAction::SettingsTab(SettingsTab::Account), window, cx);
}

pub(crate) fn hide(
    app: &UltraFastApp,
    target: HiddenRecommendation,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let request = target.clone();
    let job = app.store.spawn_backend(move |backend| async move {
        backend.set_recommendation_hidden(request, true).await
    });
    cx.spawn_in(window, async move |view, cx| {
        let outcome = job.await;
        let _ = cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                match outcome {
                    // Offered only once the hide is stored, so Undo can never overtake it.
                    Ok(Ok(())) => offer_undo(app, target, window, cx),
                    Ok(Err(error)) => app.store.toast("error", error.to_string()),
                    Err(error) => app.store.toast("error", error.to_string()),
                }
                cx.notify();
            })
        });
    })
    .detach();
}

fn offer_undo(
    app: &UltraFastApp,
    target: HiddenRecommendation,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let view = cx.entity().downgrade();
    let undo = app.store.t("Undo", "元に戻す");
    let description = gpui::SharedString::from(song_line(&target));
    let note = Notification::new()
        .id1::<UndoHide>(target.id.clone())
        .icon(icon(IconName::EyeOff))
        .title(
            app.store
                .t("Hidden from recommendations", "おすすめから外しました"),
        )
        .content(move |_, _, _| {
            div()
                .text_sm()
                .truncate()
                .child(description.clone())
                .into_any_element()
        })
        .action(move |_, _, cx| {
            let view = view.clone();
            let target = target.clone();
            Button::new("undo-hide").label(undo).on_click(cx.listener(
                move |note, _: &ClickEvent, window, cx| {
                    note.dismiss(window, cx);
                    let target = target.clone();
                    let _ = view.update(cx, |app, cx| restore(app, target, cx));
                },
            ))
        })
        .autohide(true);
    window.push_notification(note, cx);
}

fn restore(app: &UltraFastApp, target: HiddenRecommendation, cx: &mut Context<UltraFastApp>) {
    app.run_backend(
        move |backend| async move { backend.set_recommendation_hidden(target, false).await },
        |_, (), _| {},
        cx,
    );
}

fn song_line(song: &HiddenRecommendation) -> String {
    if song.artist.is_empty() {
        song.title.clone()
    } else {
        format!("{} · {}", song.title, song.artist)
    }
}

struct HiddenSongs {
    /// The recommendation generation the newest list request was made at.
    requested: Option<u64>,
    listing: Listing,
    restoring: HashSet<String>,
    limit: usize,
}

enum Listing {
    Loading,
    Ready(Vec<HiddenRecommendation>),
    Failed,
}

impl Default for HiddenSongs {
    fn default() -> Self {
        Self {
            requested: None,
            listing: Listing::Loading,
            restoring: HashSet::new(),
            limit: LIST_PAGE,
        }
    }
}

impl HiddenSongs {
    /// Records a request at `generation` and says whether one is needed: when the list is first
    /// shown and after every hide or restore, from this window or another client.
    fn needs_load(&mut self, generation: u64) -> bool {
        if self.requested == Some(generation) {
            return false;
        }
        self.requested = Some(generation);
        true
    }

    /// Takes a finished request unless a newer one replaced it. A failed reload keeps the list
    /// already on screen.
    fn loaded(&mut self, generation: u64, songs: Option<Vec<HiddenRecommendation>>) {
        if self.requested != Some(generation) {
            return;
        }
        match songs {
            Some(songs) => {
                let mut seen = HashSet::new();
                self.listing = Listing::Ready(
                    songs
                        .into_iter()
                        .filter(|song| seen.insert(song.id.clone()))
                        .collect(),
                );
            }
            None if matches!(self.listing, Listing::Ready(_)) => {}
            None => self.listing = Listing::Failed,
        }
    }

    fn retry(&mut self) {
        self.requested = None;
        self.listing = Listing::Loading;
    }

    /// False when a restore for `id` is already on its way.
    fn begin_restore(&mut self, id: &str) -> bool {
        self.restoring.insert(id.to_owned())
    }

    fn end_restore(&mut self, id: &str, restored: bool) {
        self.restoring.remove(id);
        if restored && let Listing::Ready(songs) = &mut self.listing {
            songs.retain(|song| song.id != id);
        }
    }

    fn show_more(&mut self) {
        self.limit += LIST_PAGE;
    }
}

fn restore_from_list(
    app: &UltraFastApp,
    list: &Entity<HiddenSongs>,
    target: HiddenRecommendation,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let id = target.id.clone();
    if !list.update(cx, |list, _| list.begin_restore(&id)) {
        return;
    }
    window.remove_notification1::<UndoHide>(id.clone(), cx);
    let done = list.downgrade();
    let failed = done.clone();
    let failed_id = id.clone();
    app.run_backend_with_err(
        move |backend| async move { backend.set_recommendation_hidden(target, false).await },
        move |_, (), cx| {
            let _ = done.update(cx, |list, cx| {
                list.end_restore(&id, true);
                cx.notify();
            });
        },
        move |_, cx| {
            let _ = failed.update(cx, |list, cx| {
                list.end_restore(&failed_id, false);
                cx.notify();
            });
        },
        cx,
    );
}

/// The Settings list of hidden songs, each with a control to show it in recommendations again.
pub(super) fn hidden_songs(
    app: &UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> Div {
    let state = window.use_keyed_state("settings-hidden-recommendations", cx, |_, _| {
        HiddenSongs::default()
    });
    let generation = app.store.recommendation_generation;
    if state.update(cx, |list, _| list.needs_load(generation)) {
        let done = state.downgrade();
        let failed = done.clone();
        app.run_backend_with_err(
            |backend| async move { backend.hidden_recommendations().await },
            move |_, songs, cx| {
                let _ = done.update(cx, |list, cx| {
                    list.loaded(generation, Some(songs));
                    cx.notify();
                });
            },
            move |_, cx| {
                let _ = failed.update(cx, |list, cx| {
                    list.loaded(generation, None);
                    cx.notify();
                });
            },
            cx,
        );
    }

    let muted = cx.theme().muted_foreground;
    let border = cx.theme().border;
    let list = state.read(cx);
    let body = match &list.listing {
        Listing::Loading => div()
            .text_sm()
            .text_color(muted)
            .child(app.store.tr(Text::Loading)),
        Listing::Failed => div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .text_sm()
            .child(app.store.t(
                "Couldn't load hidden songs.",
                "非表示にした曲を読み込めませんでした。",
            ))
            .child(
                Button::new("hidden-songs-retry")
                    .small()
                    .label(app.store.t("Retry", "再試行"))
                    .on_click({
                        let state = state.clone();
                        move |_, _, cx| {
                            state.update(cx, |list, cx| {
                                list.retry();
                                cx.notify();
                            });
                        }
                    }),
            ),
        Listing::Ready(songs) if songs.is_empty() => {
            div().text_sm().text_color(muted).child(app.store.t(
                "No hidden songs. Point at a song in Quick Picks, Home or Discover and choose the eye button to hide it.",
                "非表示にした曲はありません。クイックピック・ホーム・ディスカバリーで曲にポインターを合わせ、目のボタンを押すと非表示にできます。",
            ))
        }
        Listing::Ready(songs) => {
            let show_again = app.store.t("Show again", "表示に戻す");
            let remaining = songs.len().saturating_sub(list.limit);
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .pb_1()
                        .text_xs()
                        .text_color(muted)
                        .child(song_count(app.store.locale, songs.len())),
                )
                .children(songs.iter().take(list.limit).enumerate().map(|(index, song)| {
                    let busy = list.restoring.contains(&song.id);
                    let target = song.clone();
                    let state = state.clone();
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .py_1p5()
                        .when(index > 0, |row| row.border_t_1().border_color(border))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(div().text_sm().truncate().child(song.title.clone()))
                                .when(!song.artist.is_empty(), |text| {
                                    text.child(
                                        div()
                                            .text_xs()
                                            .text_color(muted)
                                            .truncate()
                                            .child(song.artist.clone()),
                                    )
                                }),
                        )
                        .child(
                            Button::new(("hidden-song-show", index))
                                .small()
                                .label(show_again)
                                .loading(busy)
                                .disabled(busy)
                                .on_click(cx.listener(move |app, event: &ClickEvent, window, cx| {
                                    // The rows close up after a restore, so the second click of a
                                    // double click must not restore the next song too.
                                    if event.click_count() == 1 {
                                        restore_from_list(app, &state, target.clone(), window, cx);
                                    }
                                })),
                        )
                }))
                .when(remaining > 0, |rows| {
                    let state = state.clone();
                    rows.child(
                        Button::new("hidden-songs-more")
                            .small()
                            .ghost()
                            .label(more_label(app.store.locale, remaining.min(LIST_PAGE)))
                            .on_click(move |_, _, cx| {
                                state.update(cx, |list, cx| {
                                    list.show_more();
                                    cx.notify();
                                });
                            }),
                    )
                })
        }
    };

    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(div().text_xs().text_color(muted).child(app.store.t(
            "Hidden songs stay out of Quick Picks, Home and Discover. Your history, likes and search results don't change.",
            "非表示にした曲は、クイックピック・ホーム・ディスカバリーに表示されません。再生履歴・高評価・検索結果はそのままです。",
        )))
        .child(body)
}

fn song_count(locale: Locale, count: usize) -> String {
    match (locale, count) {
        (Locale::Ja, _) => format!("{count}曲"),
        (Locale::En, 1) => "1 song".to_owned(),
        (Locale::En, _) => format!("{count} songs"),
    }
}

fn more_label(locale: Locale, count: usize) -> String {
    match locale {
        Locale::Ja => format!("さらに{count}曲を表示"),
        Locale::En => format!("Show {count} more"),
    }
}

#[cfg(test)]
pub(super) fn test_store() -> (tokio::runtime::Runtime, AppStore) {
    use std::sync::Arc;

    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let backend = Arc::new(rytm_server::MockBackend::new(std::env::temp_dir()));
    let store = AppStore::new(&crate::GpuiDesktopConfig {
        runtime: runtime.handle().clone(),
        server_state: Arc::new(rytm_server::ServerState::new(backend, "test")),
        data_dir: std::env::temp_dir(),
        local_base_url: "http://127.0.0.1:0".into(),
        initial_axis: rytm_core::AppAxis::Music,
        initial_config: rytm_core::AppConfig::default(),
        initial_mini: false,
        no_tray: true,
        on_open_auth: Arc::new(|_| {}),
        on_window_action: Arc::new(|_| {}),
        on_drop_files: Arc::new(|_| {}),
        stop_playback: Arc::new(|| {}),
    });
    (runtime, store)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str) -> HiddenRecommendation {
        HiddenRecommendation {
            id: id.into(),
            title: format!("Song {id}"),
            artist: "Artist".into(),
        }
    }

    fn ids(list: &HiddenSongs) -> Vec<&str> {
        match &list.listing {
            Listing::Ready(songs) => songs.iter().map(|song| song.id.as_str()).collect(),
            Listing::Loading | Listing::Failed => panic!("the list is not on screen"),
        }
    }

    #[test]
    fn hide_controls_send_what_the_backend_stores_and_skip_songs_it_would_refuse() {
        let track = Track {
            id: "dQw4w9WgXcQ".into(),
            title: "  Never Gonna Give You Up ".into(),
            artist: " Rick Astley".into(),
            ..Default::default()
        };
        assert_eq!(
            hide_target(&track),
            Some(HiddenRecommendation {
                id: "dQw4w9WgXcQ".into(),
                title: "Never Gonna Give You Up".into(),
                artist: "Rick Astley".into(),
            })
        );
        for id in ["", "C:\\Music\\song.flac", "local file"] {
            let local = Track {
                id: id.into(),
                ..track.clone()
            };
            assert_eq!(hide_target(&local), None, "{id:?}");
        }
    }

    #[test]
    fn hidden_list_loads_once_per_change_and_ignores_answers_to_older_requests() {
        let mut list = HiddenSongs::default();
        assert!(list.needs_load(0));
        assert!(!list.needs_load(0));
        assert!(list.needs_load(1));

        list.loaded(0, Some(vec![song("old")]));
        assert!(matches!(list.listing, Listing::Loading));

        list.loaded(1, Some(vec![song("b"), song("a"), song("b")]));
        assert_eq!(ids(&list), ["b", "a"]);
    }

    #[test]
    fn hidden_list_keeps_songs_on_screen_when_a_reload_fails_and_retries_a_failed_first_load() {
        let mut list = HiddenSongs::default();
        assert!(list.needs_load(0));
        list.loaded(0, None);
        assert!(matches!(list.listing, Listing::Failed));

        list.retry();
        assert!(matches!(list.listing, Listing::Loading));
        assert!(list.needs_load(0));
        list.loaded(0, Some(vec![song("a")]));

        assert!(list.needs_load(1));
        list.loaded(1, None);
        assert_eq!(ids(&list), ["a"]);
    }

    #[test]
    fn showing_a_song_again_drops_its_row_only_once_the_backend_agrees() {
        let mut list = HiddenSongs::default();
        assert!(list.needs_load(0));
        list.loaded(0, Some(vec![song("a"), song("b")]));

        assert!(list.begin_restore("a"));
        assert!(!list.begin_restore("a"));
        list.end_restore("a", false);
        assert_eq!(ids(&list), ["a", "b"]);
        assert!(list.restoring.is_empty());

        assert!(list.begin_restore("a"));
        list.end_restore("a", true);
        assert_eq!(ids(&list), ["b"]);
        assert!(list.restoring.is_empty());
    }

    #[test]
    fn long_hidden_lists_render_a_page_at_a_time() {
        let mut list = HiddenSongs::default();
        assert_eq!(list.limit, LIST_PAGE);
        list.show_more();
        assert_eq!(list.limit, 2 * LIST_PAGE);
        assert_eq!(more_label(Locale::En, 12), "Show 12 more");
        assert_eq!(more_label(Locale::Ja, 12), "さらに12曲を表示");
        assert_eq!(song_count(Locale::En, 1), "1 song");
        assert_eq!(song_count(Locale::En, 31), "31 songs");
        assert_eq!(song_count(Locale::Ja, 31), "31曲");
    }
}
