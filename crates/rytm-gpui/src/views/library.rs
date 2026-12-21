//! The library: liked songs, playlists and history of this device or of YouTube Music, and what
//! was heard.

use std::{
    collections::{HashMap, HashSet},
    hash::{BuildHasher as _, Hasher as _, RandomState},
};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext, Context, Div, ElementId, Entity, Global, Hsla, InteractiveElement,
    IntoElement, ParentElement, StatefulInteractiveElement, Styled, UniformListScrollHandle,
    Window, div, px, rgb,
};
use gpui_component::{
    ActiveTheme, Disableable, Selectable, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
};
use rytm_core::{AccountStatus, PlaybackStatus, Track, WaveformFxMode};
use rytm_server::{BackendError, EnqueueRequest};

use crate::{
    app::{ControlAction, UltraFastApp},
    components::{loading, waveform},
    i18n::Text,
    icons::IconName,
    state::{IndexedWaveform, LibrarySource, LibraryTab, WaveformFrameSample},
    theme::RytmThemePalette,
};

mod listing;
mod playlists;
pub(crate) use playlists::update_playlist;
mod rows;
mod stats;

use listing::{ListingCache, Order};
use rows::{TrackList, track_list};

type AppCx<'a> = Context<'a, UltraFastApp>;

struct LibraryUi {
    filter: Entity<InputState>,
    adding: Option<Track>,
    cloud_selected: Option<String>,
    cloud_request: u64,
    loaded: Option<(LibraryTab, Option<(u64, AccountStatus)>)>,
    revision: u64,
    loading: bool,
    liked_scroll: UniformListScrollHandle,
    history_scroll: UniformListScrollHandle,
    playlist_scroll: UniformListScrollHandle,
    cloud_scroll: UniformListScrollHandle,
    orders: HashMap<TrackList, Order>,
    listing: ListingCache,
}

impl LibraryUi {
    fn scroll(&self, list: TrackList) -> &UniformListScrollHandle {
        match list {
            TrackList::Liked => &self.liked_scroll,
            TrackList::Playlist => &self.playlist_scroll,
            TrackList::History => &self.history_scroll,
            TrackList::CloudLiked | TrackList::CloudPlaylist | TrackList::CloudHistory => {
                &self.cloud_scroll
            }
        }
    }
}

#[derive(Default)]
struct LikeChanges {
    pending: HashSet<String>,
    revision: u64,
}

impl Global for LikeChanges {}

impl LikeChanges {
    fn apply(&mut self, list: &mut Vec<Track>, mut track: Track, liked: bool) {
        self.pending.remove(&track.id);
        self.revision += 1;
        list.retain(|item| item.id != track.id);
        if liked {
            track.is_liked = true;
            list.insert(0, track);
        }
    }
}

fn like_revision(cx: &App) -> u64 {
    cx.try_global::<LikeChanges>()
        .map_or(0, |changes| changes.revision)
}

pub(crate) fn like_pending(id: &str, cx: &App) -> bool {
    cx.try_global::<LikeChanges>()
        .is_some_and(|changes| changes.pending.contains(id))
}

/// Likes a song or takes the like away. The caller names the outcome its heart or menu entry
/// promised, because another client may have changed the like since that was drawn.
pub(crate) fn set_liked(app: &UltraFastApp, track: Track, liked: bool, cx: &mut AppCx<'_>) {
    let id = track.id.clone();
    if !cx
        .default_global::<LikeChanges>()
        .pending
        .insert(id.clone())
    {
        return;
    }
    let request_track = track.clone();
    app.run_backend_with_err(
        move |backend| async move { backend.set_liked(request_track, liked).await },
        move |app, (), cx| {
            app.store.mark_liked(&track.id, liked);
            cx.default_global::<LikeChanges>()
                .apply(&mut app.store.liked, track, liked);
        },
        move |_, cx| {
            cx.default_global::<LikeChanges>().pending.remove(&id);
        },
        cx,
    );
    cx.notify();
}

fn refresh(app: &mut UltraFastApp, ui: &Entity<LibraryUi>, cx: &mut AppCx<'_>) {
    let tab = app.store.library_tab;
    let cloud = matches!(
        tab,
        LibraryTab::CloudLiked | LibraryTab::CloudPlaylists | LibraryTab::CloudHistory
    );
    let auth = cloud.then(|| (app.store.auth_generation, app.store.account.clone()));
    let key = (tab, auth.clone());
    if ui.read(cx).loaded.as_ref() == Some(&key) {
        return;
    }
    let fetch = auth.as_ref().is_none_or(|(_, account)| account.signed_in);
    let revision = ui.update(cx, |state, _| {
        state.loaded = Some(key);
        state.adding = None;
        state.cloud_selected = None;
        state.revision += 1;
        state.loading = fetch;
        state.revision
    });
    app.store.cloud_playlist = None;
    app.store.library_loading = fetch;
    if !fetch {
        return;
    }
    let likes_at_start = like_revision(cx);
    let ui = ui.downgrade();
    app.run_backend(
        move |backend| async move {
            type Apply = Box<dyn FnOnce(&mut UltraFastApp) + Send>;
            let result: Result<Apply, BackendError> = async {
                let apply: Apply = match tab {
                    LibraryTab::Liked => {
                        let (liked, playlists) =
                            tokio::try_join!(backend.list_liked(), backend.list_playlists())?;
                        Box::new(move |app| {
                            app.store.liked = liked;
                            app.store.playlists = playlists;
                        })
                    }
                    LibraryTab::Playlists => {
                        let playlists = backend.list_playlists().await?;
                        Box::new(move |app| {
                            app.store.selected_playlist = playlists
                                .iter()
                                .find(|p| Some(&p.id) == app.store.selected_playlist_id.as_ref())
                                .or_else(|| playlists.first())
                                .cloned();
                            app.store.selected_playlist_id =
                                app.store.selected_playlist.as_ref().map(|p| p.id.clone());
                            app.store.playlists = playlists;
                        })
                    }
                    LibraryTab::History => {
                        let history = backend.history().await?;
                        Box::new(move |app| app.store.history = history)
                    }
                    LibraryTab::Stats => {
                        let stats = backend.stats().await?;
                        Box::new(move |app| app.store.stats = Some(stats))
                    }
                    LibraryTab::CloudLiked => {
                        let (liked, playlists) = tokio::try_join!(
                            backend.music_cloud_liked(),
                            backend.list_playlists()
                        )?;
                        Box::new(move |app| {
                            app.store.cloud_liked = liked;
                            app.store.playlists = playlists;
                        })
                    }
                    LibraryTab::CloudPlaylists => {
                        let playlists = backend.music_cloud_playlists().await?;
                        Box::new(move |app| app.store.cloud_playlists = playlists)
                    }
                    LibraryTab::CloudHistory => {
                        let history = backend.music_cloud_history().await?;
                        Box::new(move |app| app.store.cloud_history = history)
                    }
                    LibraryTab::Cache => {
                        let summary = backend.cache_summary().await?;
                        Box::new(move |app| app.store.cache_summary = Some(summary))
                    }
                };
                Ok(apply)
            }
            .await;
            Ok(result)
        },
        move |app, result, cx| {
            let Some(ui) = ui.upgrade() else {
                return;
            };
            if ui.read(cx).revision != revision
                || tab != app.store.library_tab
                || auth.as_ref().is_some_and(|(generation, account)| {
                    *generation != app.store.auth_generation || account != &app.store.account
                })
            {
                return;
            }
            if tab == LibraryTab::Liked && likes_at_start != like_revision(cx) {
                ui.update(cx, |state, _| state.loaded = None);
                refresh(app, &ui, cx);
                return;
            }
            ui.update(cx, |state, _| state.loading = false);
            app.store.library_loading = false;
            match result {
                Ok(apply) => apply(app),
                Err(error) => app.store.toast("error", error.to_string()),
            }
        },
        cx,
    );
}

fn action(id: impl Into<gpui::ElementId>, label: &'static str) -> Button {
    Button::new(id).ghost().small().label(label)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Start {
    InOrder,
    /// From this place on, with shuffle as the listener left it.
    At(usize),
    Shuffled,
}

fn random_below(len: usize) -> usize {
    let random = RandomState::new().build_hasher().finish();
    (random % len.max(1) as u64) as usize
}

fn list_request(mut tracks: Vec<Track>, start: Start) -> EnqueueRequest {
    // The player starts a new queue at its first song, shuffled or not.
    if start == Start::Shuffled && !tracks.is_empty() {
        let first = random_below(tracks.len());
        tracks.swap(0, first);
    }
    EnqueueRequest {
        tracks,
        play_now: Some(true),
        start_index: match start {
            Start::At(index) => Some(index),
            Start::InOrder | Start::Shuffled => None,
        },
        shuffle: match start {
            Start::InOrder => Some(false),
            Start::Shuffled => Some(true),
            Start::At(_) => None,
        },
        ..Default::default()
    }
}

/// Replaces the queue with a list and plays it.
fn play_list(app: &UltraFastApp, tracks: Vec<Track>, start: Start, cx: &mut AppCx<'_>) {
    if tracks.is_empty() {
        return;
    }
    let request = list_request(tracks, start);
    app.run_backend(
        move |backend| async move { backend.enqueue(request).await },
        |_, _, _| {},
        cx,
    );
}

pub(super) const WAVEFORM_PILL_WIDTH: f32 = 34.0;
pub(super) const WAVEFORM_PILL_HEIGHT: f32 = 16.0;
const SPARKLINE_INNER_WIDTH: f32 = 26.0;
const SPARKLINE_INNER_HEIGHT: f32 = 10.0;
const MICRO_BARS_INNER_WIDTH: f32 = 16.0;
const MICRO_BARS_INNER_HEIGHT: f32 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum ActiveTrackPill {
    Sparkline {
        peaks: [f32; 16],
        progress: f32,
    },
    MicroBars {
        sample: WaveformFrameSample,
        anim_phase: f32,
        playing: bool,
    },
}

fn sample_sparkline_pill(
    track_id: &str,
    pos_ms: u64,
    fallback_duration_ms: u64,
    waveform: Option<&IndexedWaveform>,
) -> Option<ActiveTrackPill> {
    let wf = waveform.filter(|wf| wf.track_id == track_id)?;
    if wf.map.peaks.is_empty() || wf.map.covered_ms == 0 {
        return None;
    }
    let total_ms = wf
        .map
        .duration_ms
        .max(fallback_duration_ms)
        .max(wf.map.covered_ms);
    let progress = (pos_ms as f64 / total_ms as f64).clamp(0.0, 1.0) as f32;
    let bins = std::array::from_fn(|i| {
        wf.sample_bar_channels(i, 16, total_ms)
            .map_or(0.0, |sample| sample.0)
    });
    Some(ActiveTrackPill::Sparkline {
        peaks: bins,
        progress,
    })
}

fn build_micro_bars_pill(
    mut sample: WaveformFrameSample,
    effective_fx: WaveformFxMode,
    anim_phase: f32,
    playing: bool,
) -> ActiveTrackPill {
    sample.fx_mode = effective_fx;
    if !playing || effective_fx == WaveformFxMode::Off {
        sample.beat_pulse = 0.0;
        sample.drop_impact = 0.0;
    }
    let phase = if playing && effective_fx != WaveformFxMode::Off && anim_phase.is_finite() {
        anim_phase
    } else {
        0.0
    };
    ActiveTrackPill::MicroBars {
        sample,
        anim_phase: phase,
        playing,
    }
}

pub(super) fn resolve_active_track_pill(
    track_id: &str,
    track_duration_ms: u64,
    app: &UltraFastApp,
    reduce_motion: bool,
) -> ActiveTrackPill {
    let effective_fx = app.store.effective_waveform_fx(reduce_motion);
    let playing = app.store.playback.status == PlaybackStatus::Playing;
    let pos_ms = app.store.playback_position_ms();
    let fallback_duration_ms = app.store.playback.duration_ms.max(track_duration_ms);

    sample_sparkline_pill(
        track_id,
        pos_ms,
        fallback_duration_ms,
        app.store.waveform.as_deref(),
    )
    .unwrap_or_else(|| {
        build_micro_bars_pill(
            app.store.waveform_frame,
            effective_fx,
            app.store.anim_phase,
            playing,
        )
    })
}

pub(super) fn render_active_waveform_pill(
    pill_id: impl Into<ElementId>,
    sparkline_id: &'static str,
    micro_bars_id: &'static str,
    pill: ActiveTrackPill,
    palette: &RytmThemePalette,
) -> impl IntoElement {
    let accent = Hsla::from(rgb(palette.accent));
    let inner = match pill {
        ActiveTrackPill::Sparkline { peaks, progress } => waveform::render_sparkline_el(
            sparkline_id,
            SPARKLINE_INNER_WIDTH,
            SPARKLINE_INNER_HEIGHT,
            peaks,
            progress,
            *palette,
        ),
        ActiveTrackPill::MicroBars {
            sample,
            anim_phase,
            playing,
        } => waveform::render_micro_bars_el(
            micro_bars_id,
            MICRO_BARS_INNER_WIDTH,
            MICRO_BARS_INNER_HEIGHT,
            sample,
            anim_phase,
            playing,
            *palette,
        ),
    };
    div()
        .id(pill_id)
        .w(px(WAVEFORM_PILL_WIDTH))
        .h(px(WAVEFORM_PILL_HEIGHT))
        .flex_shrink_0()
        .rounded_full()
        .bg(accent.alpha(0.12))
        .border_1()
        .border_color(accent.alpha(0.30))
        .flex()
        .items_center()
        .justify_center()
        .child(inner)
}

fn liked(list: TrackList, app: &UltraFastApp, ui: &Entity<LibraryUi>, cx: &mut AppCx<'_>) -> Div {
    let state = ui.read(cx);
    let mut view = div().flex().flex_col().flex_1().min_h_0().gap_3().child(
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                div().flex_1().min_w(px(200.)).max_w(px(360.)).child(
                    Input::new(&state.filter).cleanable(true).aria_label(
                        app.store
                            .t("Filter liked tracks", "高評価した楽曲を絞り込む"),
                    ),
                ),
            )
            .children(playlists::start_buttons(list, app, cx)),
    );
    if let Some(track) = &state.adding {
        let dismiss = ui.clone();
        view = view.child(
            div()
                .p_3()
                .rounded_md()
                .bg(cx.theme().muted)
                .child(format!(
                    "{} · {}",
                    app.store.t("Add to playlist", "プレイリストに追加"),
                    track.title
                ))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .children(app.store.playlists.iter().enumerate().map(
                            |(index, playlist)| {
                                let (id, track, ui) =
                                    (playlist.id.clone(), track.clone(), ui.clone());
                                let success = app
                                    .store
                                    .t("Added to playlist", "プレイリストに追加しました");
                                Button::new(("liked-target", index))
                                    .small()
                                    .label(playlist.name.clone())
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        let (id, track, ui) =
                                            (id.clone(), track.clone(), ui.clone());
                                        app.run_backend(
                                            move |backend| async move {
                                                backend.add_playlist_track(id, track).await
                                            },
                                            move |app, playlist, cx| {
                                                playlists::update_playlist(app, playlist);
                                                ui.update(cx, |state, _| state.adding = None);
                                                app.store.toast("info", success);
                                            },
                                            cx,
                                        );
                                    }))
                            },
                        ))
                        .when(app.store.playlists.is_empty(), |view| {
                            view.child(
                                action(
                                    "liked-create-playlist",
                                    app.store.t("Create a playlist", "プレイリストを作成"),
                                )
                                .on_click(cx.listener(
                                    |app, _, window, cx| {
                                        app.dispatch(
                                            ControlAction::LibraryTab(LibraryTab::Playlists),
                                            window,
                                            cx,
                                        )
                                    },
                                )),
                            )
                        })
                        .child(
                            action("liked-target-cancel", app.store.t("Cancel", "キャンセル"))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    dismiss.update(cx, |state, cx| {
                                        state.adding = None;
                                        cx.notify();
                                    });
                                })),
                        ),
                ),
        );
    }
    let id = if list == TrackList::Liked {
        "library-liked-list"
    } else {
        "library-cloud-liked"
    };
    view.child(track_list(list, id, app, ui, cx))
}

fn sign_in_card(app: &UltraFastApp, cx: &AppCx<'_>) -> Div {
    div()
        .p_6()
        .max_w(px(500.))
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .flex()
        .flex_col()
        .gap_3()
        .child(div().text_lg().child("YouTube Music"))
        .child(app.store.t(
            "Sign in to see your YouTube Music library.",
            "ログインすると YouTube Music のライブラリを表示できます。",
        ))
        .child(
            Button::new("library-cloud-sign-in")
                .primary()
                .label(app.store.tr(Text::SignIn))
                .on_click(cx.listener(|app, _, window, cx| {
                    app.dispatch(ControlAction::Auth(false), window, cx)
                })),
        )
}

/// Chooses where the library is read from. Both sides are tab stops, so it works by keyboard.
fn source_switch(
    app: &UltraFastApp,
    tab: LibraryTab,
    source: LibrarySource,
    cx: &AppCx<'_>,
) -> Div {
    let palette = app.active_palette();
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap_0p5()
        .p_0p5()
        .rounded_md()
        .border_1()
        .border_color(cx.theme().border)
        .bg(rgb(palette.well).alpha(0.78))
        .children(
            [
                (
                    LibrarySource::Device,
                    app.store.t("Local", "端末"),
                    app.store
                        .t("Library on this device", "この端末のライブラリ"),
                ),
                (
                    LibrarySource::YouTubeMusic,
                    "YT Music",
                    app.store
                        .t("Your YouTube Music library", "YouTube Music のライブラリ"),
                ),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (side, label, hint))| {
                let selected = side == source;
                action(("library-source", index), label)
                    .selected(selected)
                    .toggled(selected)
                    .when(selected, |side| side.text_color(rgb(palette.accent)))
                    .tooltip(hint)
                    .accessibility_label(hint)
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.store.confirm_delete_playlist_id = None;
                        app.dispatch(ControlAction::LibraryTab(tab.from_source(side)), window, cx);
                    }))
            }),
        )
}

#[derive(Default)]
struct CacheClear {
    confirm: bool,
    running: bool,
}

pub(super) fn cache_panel(
    app: &UltraFastApp,
    key: &'static str,
    window: &mut Window,
    cx: &mut AppCx<'_>,
) -> Div {
    let state = window.use_keyed_state(key, cx, |_, _| CacheClear::default());
    let (confirm, running) = {
        let state = state.read(cx);
        (state.confirm, state.running)
    };
    let count = app
        .store
        .cache_summary
        .as_ref()
        .map_or(0, |s| s.entry_count);
    let used = app
        .store
        .cache_summary
        .as_ref()
        .map_or(0, |s| s.total_bytes);
    let max = app
        .store
        .cache_summary
        .as_ref()
        .map_or(app.store.config.cache_max_mb as f64, |s| {
            s.max_bytes as f64 / 1_048_576.
        });
    let pct = if max == 0. {
        0.
    } else {
        (used as f64 / 1_048_576. / max).clamp(0., 1.) as f32
    };
    let (toggle, cancel, commit) = (state.clone(), state.clone(), state);
    div()
        .p_4()
        .rounded_lg()
        .bg(cx.theme().muted)
        .flex()
        .flex_col()
        .gap_2()
        .child(app.store.t("Audio LRU Cache", "オーディオキャッシュ"))
        .child(format!(
            "{count} {} · {:.1} / {max:.0} MiB",
            app.store.t("entries", "件"),
            used as f64 / 1_048_576.
        ))
        .child(
            div()
                .w_full()
                .h(px(5.))
                .rounded_full()
                .bg(cx.theme().border)
                .child(
                    div()
                        .h_full()
                        .w(gpui::relative(pct))
                        .rounded_full()
                        .bg(cx.theme().primary),
                ),
        )
        .when(!confirm, |view| {
            view.child(
                Button::new("cache-clear-start")
                    .small()
                    .label(app.store.t("Clear cache", "キャッシュを消去"))
                    .disabled(running)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        toggle.update(cx, |state, cx| {
                            state.confirm = true;
                            cx.notify();
                        })
                    })),
            )
        })
        .when(confirm, |view| {
            view.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(app.store.t(
                        "Remove all cached audio?",
                        "キャッシュ済み音声をすべて削除しますか？",
                    ))
                    .child(
                        action("cache-clear-cancel", app.store.t("Cancel", "キャンセル")).on_click(
                            cx.listener(move |_, _, _, cx| {
                                cancel.update(cx, |state, cx| {
                                    state.confirm = false;
                                    cx.notify();
                                })
                            }),
                        ),
                    )
                    .child(
                        Button::new("cache-clear-confirm")
                            .danger()
                            .small()
                            .label(app.store.t("Clear cache", "キャッシュを消去"))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                if commit.read(cx).running {
                                    return;
                                }
                                commit.update(cx, |state, cx| {
                                    state.running = true;
                                    state.confirm = false;
                                    cx.notify();
                                });
                                let commit = commit.clone();
                                let success = app
                                    .store
                                    .t("Audio cache cleared", "オーディオキャッシュを消去しました");
                                app.run_backend(
                                    |backend| async move { Ok(backend.clear_cache().await) },
                                    move |app, result, cx| {
                                        commit.update(cx, |state, cx| {
                                            state.running = false;
                                            cx.notify();
                                        });
                                        match result {
                                            Ok(summary) => {
                                                app.store.cache_summary = Some(summary);
                                                app.store.toast("info", success);
                                            }
                                            Err(error) => {
                                                app.store.toast("error", error.to_string())
                                            }
                                        }
                                    },
                                    cx,
                                );
                            })),
                    ),
            )
        })
}

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let filter_label = app
        .store
        .t("Filter liked tracks", "高評価した楽曲を絞り込む");
    let ui = crate::navigation::page_state(app, window, cx, |window, cx| {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder(filter_label));
        cx.subscribe(&filter, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        LibraryUi {
            filter,
            adding: None,
            cloud_selected: None,
            cloud_request: 0,
            loaded: None,
            revision: 0,
            loading: false,
            liked_scroll: UniformListScrollHandle::new(),
            history_scroll: UniformListScrollHandle::new(),
            playlist_scroll: UniformListScrollHandle::new(),
            cloud_scroll: UniformListScrollHandle::new(),
            orders: HashMap::new(),
            listing: ListingCache::default(),
        }
    });
    refresh(app, &ui, cx);
    let tab = app.store.library_tab;
    let title = match tab {
        LibraryTab::Liked | LibraryTab::CloudLiked => app.store.tr(Text::Liked),
        LibraryTab::Playlists | LibraryTab::CloudPlaylists => app.store.tr(Text::Playlists),
        LibraryTab::History | LibraryTab::CloudHistory => app.store.tr(Text::History),
        LibraryTab::Stats => app.store.t("Stats", "再生統計"),
        LibraryTab::Cache => app.store.t("Audio cache", "音声キャッシュ"),
    };
    let refresh_label = app.store.t("Refresh", "更新");
    let border = cx.theme().border;
    let loading = ui.read(cx).loading;
    let palette = app.active_palette();
    let signed_out =
        tab.source() == Some(LibrarySource::YouTubeMusic) && !app.store.account.signed_in;
    let is_virtualized = !loading && !signed_out && tab.source().is_some();
    let is_ja = app.store.t("", "1") == "1";
    let body = if loading {
        let sub = loading::rotating_message(
            app.store.anim_phase,
            is_ja,
            &[
                ("Getting your songs…", "曲を読み込んでいます…"),
                ("Almost there…", "もうすぐ表示します…"),
            ],
        );
        div()
            .flex_1()
            .p_6()
            .flex()
            .flex_col()
            .gap_4()
            .child(loading::music_loading_card(
                app.store.anim_phase,
                &palette,
                app.store.t("Opening Library", "ライブラリを開いています"),
                sub,
            ))
            .children((0..5).map(|_| {
                loading::shimmer_rect(
                    app.store.anim_phase,
                    0.0,
                    palette.panel,
                    palette.panel,
                    None,
                    44.0,
                    6.0,
                )
            }))
    } else {
        match tab {
            _ if signed_out => sign_in_card(app, cx),
            LibraryTab::Liked => liked(TrackList::Liked, app, &ui, cx),
            LibraryTab::CloudLiked => liked(TrackList::CloudLiked, app, &ui, cx),
            LibraryTab::Playlists => playlists::local(app, &ui, window, cx),
            LibraryTab::CloudPlaylists => playlists::cloud(app, &ui, window, cx),
            LibraryTab::History => {
                track_list(TrackList::History, "library-history-list", app, &ui, cx)
            }
            LibraryTab::CloudHistory => track_list(
                TrackList::CloudHistory,
                "library-cloud-history",
                app,
                &ui,
                cx,
            ),
            LibraryTab::Stats => stats::page(app, window, cx),
            LibraryTab::Cache => cache_panel(app, "library-cache-clear", window, cx),
        }
    };
    div()
        .relative()
        .size_full()
        .min_h_0()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1()
                .px_4()
                .py_3()
                .border_b_1()
                .border_color(border)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_lg()
                        .font_semibold()
                        .text_color(rgb(palette.foreground))
                        .child(title),
                )
                .when_some(tab.source(), |row, source| {
                    row.child(source_switch(app, tab, source, cx))
                })
                .child(
                    Button::new("library-refresh")
                        .small()
                        .ghost()
                        .icon(IconName::RefreshCw)
                        .tooltip(refresh_label)
                        .accessibility_label(refresh_label)
                        .disabled(loading)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            ui.update(cx, |state, cx| {
                                state.loaded = None;
                                cx.notify();
                            })
                        })),
                ),
        )
        .child(
            div()
                .id("library-scroll")
                .flex_1()
                .min_h_0()
                .when(!is_virtualized, |view| view.overflow_y_scroll())
                .when(is_virtualized, |view| view.flex().flex_col())
                .p_4()
                .child(body),
        )
        .when_some(
            app.store
                .confirm_delete_playlist_id
                .as_deref()
                .filter(|_| tab == LibraryTab::Playlists),
            |view, id| view.child(playlists::delete_dialog(app, id, window, cx)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    use rytm_core::{TrackWaveformMap, WAVEFORM_VERSION, WaveformUpdate};

    #[test]
    fn a_dock_like_is_inserted_once_and_an_unlike_removes_only_that_track() {
        let other = Track {
            id: "existing".into(),
            ..Default::default()
        };
        let dock = Track {
            id: "dock-track".into(),
            title: "Now playing".into(),
            ..Default::default()
        };
        let mut liked = vec![other.clone()];
        let mut changes = LikeChanges::default();
        let before_add = changes.revision;
        changes.pending.insert(dock.id.clone());

        changes.apply(&mut liked, dock.clone(), true);
        assert!(!changes.pending.contains(&dock.id));
        assert_ne!(before_add, changes.revision);
        changes.apply(&mut liked, dock.clone(), true);
        assert_eq!(liked.len(), 2);
        assert_eq!(liked[0].id, dock.id);
        assert_eq!(liked[0].title, dock.title);
        assert!(liked[0].is_liked);
        assert_eq!(liked[1], other);

        let before_remove = changes.revision;
        changes.apply(&mut liked, dock, false);
        assert_ne!(before_remove, changes.revision);
        assert_eq!(liked, [other]);
    }

    #[test]
    fn a_list_starts_in_order_where_it_was_pressed_or_with_a_random_song() {
        let tracks: Vec<Track> = ["a", "b", "c", "d"]
            .map(|id| Track {
                id: id.into(),
                ..Default::default()
            })
            .into();
        let ids = |request: &EnqueueRequest| -> Vec<String> {
            request
                .tracks
                .iter()
                .map(|track| track.id.clone())
                .collect()
        };
        let whole = list_request(tracks.clone(), Start::InOrder);
        assert_eq!(ids(&whole), ["a", "b", "c", "d"]);
        assert_eq!((whole.start_index, whole.shuffle), (None, Some(false)));

        let from = list_request(tracks.clone(), Start::At(2));
        assert_eq!(ids(&from), ["a", "b", "c", "d"]);
        assert_eq!((from.start_index, from.shuffle), (Some(2), None));

        let mut first = HashSet::new();
        for _ in 0..200 {
            let shuffled = list_request(tracks.clone(), Start::Shuffled);
            assert_eq!(shuffled.shuffle, Some(true));
            let mut songs = ids(&shuffled);
            first.insert(songs[0].clone());
            songs.sort();
            assert_eq!(songs, ["a", "b", "c", "d"]);
        }
        assert_eq!(first.len(), 4);
        assert!(list_request(Vec::new(), Start::Shuffled).tracks.is_empty());
    }

    fn mk_indexed(track_id: &str, map: TrackWaveformMap) -> IndexedWaveform {
        IndexedWaveform::from_update(WaveformUpdate {
            track_id: track_id.to_owned(),
            playback_epoch: Some("epoch-1".to_owned()),
            map,
        })
    }

    #[test]
    fn pill_dimensions_are_exact_34x16() {
        assert_eq!(WAVEFORM_PILL_WIDTH, 34.0);
        assert_eq!(WAVEFORM_PILL_HEIGHT, 16.0);
    }

    #[test]
    fn complete_waveform_samples_16_bins_and_clamps_progress() {
        let mut peaks = Vec::with_capacity(32);
        for i in 0..32 {
            peaks.push((i * 8) as u8);
        }
        let wf = mk_indexed(
            "trk-1",
            TrackWaveformMap {
                version: WAVEFORM_VERSION,
                revision: 1,
                duration_ms: 200_000,
                covered_ms: 200_000,
                bin_width_ms: 6_250,
                is_complete: true,
                peaks: peaks.clone(),
                low: vec![0; 32],
                mid: vec![0; 32],
                high: vec![0; 32],
                vocal: vec![0; 32],
                ..Default::default()
            },
        );

        let pill = sample_sparkline_pill("trk-1", 50_000, 200_000, Some(&wf));
        let Some(ActiveTrackPill::Sparkline {
            peaks: out,
            progress,
        }) = pill
        else {
            panic!("expected sparkline pill");
        };
        assert!((progress - 0.25).abs() < 1e-5);
        for (i, &val) in out.iter().enumerate() {
            let a = f32::from(peaks[i * 2]);
            let b = f32::from(peaks[i * 2 + 1]);
            let expected = ((a * a + b * b) * 0.5).sqrt() / 255.0;
            assert!((val - expected).abs() < 1e-5, "bin {i}");
        }
    }

    #[test]
    fn partial_streaming_waveform_aligns_covered_prefix_with_progress() {
        let wf = mk_indexed(
            "trk-live",
            TrackWaveformMap {
                version: WAVEFORM_VERSION,
                revision: 2,
                duration_ms: 160_000,
                covered_ms: 40_000,
                bin_width_ms: 2_500,
                is_complete: false,
                peaks: vec![255; 16],
                low: vec![128; 16],
                mid: vec![128; 16],
                high: vec![128; 16],
                vocal: vec![128; 16],
                ..Default::default()
            },
        );

        let Some(ActiveTrackPill::Sparkline { peaks, progress }) =
            sample_sparkline_pill("trk-live", 20_000, 160_000, Some(&wf))
        else {
            panic!("expected sparkline pill");
        };
        assert!((progress - 0.125).abs() < 1e-5);
        for &filled in &peaks[..4] {
            assert!((filled - 1.0).abs() < 1e-5);
        }
        for &unbuffered in &peaks[4..] {
            assert_eq!(unbuffered, 0.0);
        }
    }

    #[test]
    fn mismatched_or_empty_waveform_falls_back_and_respects_fx_off_or_paused() {
        let other = mk_indexed(
            "other-track",
            TrackWaveformMap {
                is_complete: true,
                duration_ms: 10_000,
                covered_ms: 10_000,
                peaks: vec![200; 16],
                ..Default::default()
            },
        );
        assert!(sample_sparkline_pill("trk-1", 1_000, 10_000, Some(&other)).is_none());
        assert!(sample_sparkline_pill("trk-1", 1_000, 10_000, None).is_none());

        let raw_sample = WaveformFrameSample {
            energy: 0.7,
            bass: 0.8,
            mid: 0.5,
            high: 0.4,
            vocal: 0.6,
            beat_pulse: 0.9,
            drop_impact: 0.8,
            fx_mode: WaveformFxMode::Dynamic,
            ..Default::default()
        };

        let ActiveTrackPill::MicroBars {
            sample: off_sample,
            anim_phase: off_phase,
            playing: off_playing,
        } = build_micro_bars_pill(raw_sample, WaveformFxMode::Off, 2.5, true)
        else {
            panic!("expected micro bars");
        };
        assert!(off_playing);
        assert_eq!(off_sample.fx_mode, WaveformFxMode::Off);
        assert_eq!(off_sample.beat_pulse, 0.0);
        assert_eq!(off_sample.drop_impact, 0.0);
        assert_eq!(off_phase, 0.0);

        let ActiveTrackPill::MicroBars {
            sample: paused_sample,
            anim_phase: paused_phase,
            playing: paused_playing,
        } = build_micro_bars_pill(raw_sample, WaveformFxMode::Dynamic, 2.5, false)
        else {
            panic!("expected micro bars");
        };
        assert!(!paused_playing);
        assert_eq!(paused_sample.beat_pulse, 0.0);
        assert_eq!(paused_sample.drop_impact, 0.0);
        assert_eq!(paused_phase, 0.0);
    }
}
