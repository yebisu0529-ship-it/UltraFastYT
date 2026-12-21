use gpui::prelude::FluentBuilder as _;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

use chrono::{Days, NaiveDate, Utc};
use gpui::{
    App, AppContext, Bounds, Context, Div, ElementId, Entity, Global, Hsla, InteractiveElement,
    IntoElement, ObjectFit, ParentElement, ScrollStrategy, SharedString,
    StatefulInteractiveElement, Styled, StyledImage, UniformListScrollHandle, Window, canvas, div,
    img, point, px, quad, rgb, size, uniform_list,
};
use gpui_component::{
    ActiveTheme, Disableable, Selectable, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    scroll::Scrollbar,
    tooltip::Tooltip,
};
use rytm_core::{AccountStatus, ListeningStats, PlaybackStatus, Playlist, Track, WaveformFxMode};
use rytm_server::{BackendError, EnqueueRequest, ExportFormat};

use crate::{
    app::{ControlAction, UltraFastApp},
    components::{loading, waveform},
    http_client::track_cover_url,
    i18n::Text,
    icons::{IconName, icon},
    state::{AppStore, IndexedWaveform, LibrarySource, LibraryTab, MusicView, WaveformFrameSample},
    theme::{RytmThemePalette, mix_accent, theme},
};

mod listing;

use listing::{ListingCache, Order};

type AppCx<'a> = Context<'a, UltraFastApp>;

/// A track list of the library. Each tab shows at most one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum TrackList {
    Liked,
    Playlist,
    History,
    CloudLiked,
    CloudPlaylist,
    CloudHistory,
}

impl TrackList {
    /// The tracks of the list in their own order, read where the list is kept.
    fn tracks<'a>(self, store: &'a AppStore, cloud_playlist: Option<&'a Playlist>) -> &'a [Track] {
        let of = |playlist: Option<&'a Playlist>| {
            playlist
                .map(|playlist| playlist.tracks.as_slice())
                .unwrap_or_default()
        };
        match self {
            Self::Liked => &store.liked,
            Self::Playlist => of(store.selected_playlist.as_ref()),
            Self::History => &store.history,
            Self::CloudLiked => &store.cloud_liked,
            Self::CloudPlaylist => of(cloud_playlist),
            Self::CloudHistory => &store.cloud_history,
        }
    }
}

struct LibraryUi {
    filter: Entity<InputState>,
    adding: Option<Track>,
    cloud_selected: Option<String>,
    cloud_playlist: Option<Playlist>,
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

pub(crate) fn toggle_like(app: &UltraFastApp, track: Track, cx: &mut AppCx<'_>) {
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
        move |backend| async move { backend.toggle_like(request_track).await },
        move |app, liked, cx| {
            let playback = &mut app.store.playback;
            for item in playback
                .current_track
                .iter_mut()
                .chain(&mut playback.queue.items)
            {
                if item.id == track.id {
                    item.is_liked = liked;
                }
            }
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
        state.cloud_playlist = None;
        state.revision += 1;
        state.loading = fetch;
        state.revision
    });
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
                        let liked = backend.music_cloud_liked().await?;
                        Box::new(move |app| app.store.cloud_liked = liked)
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

fn play_tracks(app: &UltraFastApp, tracks: Vec<Track>, cx: &mut AppCx<'_>) {
    if !tracks.is_empty() {
        app.run_backend(
            move |backend| async move {
                backend
                    .enqueue(EnqueueRequest {
                        tracks,
                        play_now: Some(true),
                        ..Default::default()
                    })
                    .await
            },
            |_, _, _| {},
            cx,
        );
    }
}

fn track_cover_thumb(
    track: &Track,
    thumb_px: f32,
    radius_px: f32,
    scale_factor: f32,
    cx: &AppCx<'_>,
) -> Div {
    let theme = cx.theme();
    let cover = track_cover_url(track, thumb_px, scale_factor);
    let has_cover = cover.is_some();
    let icon_size = (thumb_px * 0.45).round();
    div()
        .size(px(thumb_px))
        .rounded(px(radius_px))
        .flex_shrink_0()
        .overflow_hidden()
        .border_1()
        .border_color(theme.border)
        .bg(theme.muted)
        .flex()
        .items_center()
        .justify_center()
        .text_color(theme.muted_foreground)
        .when_some(cover, |box_div, url| {
            box_div.child(img(url).size_full().object_fit(ObjectFit::Cover))
        })
        .when(!has_cover, |box_div| {
            box_div.child(icon(IconName::Music).size(px(icon_size)))
        })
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

const PLAYLIST_PICKER_WIDTH: f32 = 220.;
const PLAYLIST_SPLIT_WIDTH: f32 = 740.;

#[derive(Clone, Copy)]
struct RowLayout {
    scale: f32,
    labels: bool,
    show_duration: bool,
    show_waveform: bool,
}

impl RowLayout {
    fn new(list: TrackList, content: f32, scale: f32) -> Self {
        let split = matches!(list, TrackList::Playlist | TrackList::CloudPlaylist)
            && content >= PLAYLIST_SPLIT_WIDTH;
        let width = content
            - 32.
            - if split {
                PLAYLIST_PICKER_WIDTH + 16.
            } else {
                0.
            };
        let label_width = match list {
            TrackList::Liked => 790.,
            TrackList::Playlist => 620.,
            _ => 500.,
        };
        Self {
            scale,
            labels: width >= label_width,
            show_duration: width >= 370.,
            show_waveform: width >= 440.,
        }
    }

    fn control(self, id: impl Into<ElementId>, symbol: IconName, label: &'static str) -> Button {
        let button = Button::new(id).ghost().small().accessibility_label(label);
        if self.labels {
            button.label(label)
        } else {
            button.icon(symbol).size(px(28.)).tooltip(label)
        }
    }
}

fn track_row(
    track: &Track,
    row: usize,
    layout: RowLayout,
    app: &UltraFastApp,
    cx: &AppCx<'_>,
) -> Div {
    let active = app
        .store
        .playback
        .current_track
        .as_ref()
        .is_some_and(|t| t.id == track.id);
    let (play, queue) = (track.clone(), track.clone());
    let theme = cx.theme();
    let queued = app.store.t("Added to queue", "キューの末尾に追加しました");
    let accent = Hsla::from(rgb(app.active_palette().accent));
    let muted = theme.muted_foreground;

    div()
        .h(px(46.) + super::settings::row_padding(app) * 2.0)
        .w_full()
        .flex()
        .gap(px(if layout.labels { 10. } else { 4. }))
        .items_center()
        .border_b_1()
        .border_color(theme.border)
        .when(active, |row| {
            row.border_color(accent.alpha(0.32)).bg(accent.alpha(0.08))
        })
        .child(track_cover_thumb(track, 36.0, 6.0, layout.scale, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .when(active, |title| title.text_color(accent))
                        .child(track.title.clone()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .truncate()
                        .child(track.artist.clone()),
                ),
        )
        .when(active && layout.show_waveform, |view| {
            let pill =
                resolve_active_track_pill(&track.id, track.duration_ms, app, cx.reduce_motion());
            view.child(render_active_waveform_pill(
                ("lib-wf-pill", row),
                "lib-wf-sparkline",
                "lib-wf-micro-bars",
                pill,
                &app.active_palette(),
            ))
        })
        .when(layout.show_duration && track.duration_ms > 0, |view| {
            view.child(div().text_xs().text_color(muted).child(format!(
                "{}:{:02}",
                track.duration_ms / 60_000,
                track.duration_ms / 1_000 % 60,
            )))
        })
        .child(
            layout
                .control(("lib-play", row), IconName::Play, app.store.tr(Text::Play))
                .on_click(cx.listener(move |app, _, _, cx| {
                    super::palette::play_track(app, play.clone(), cx)
                })),
        )
        .child(
            layout
                .control(
                    ("lib-queue", row),
                    IconName::ListPlus,
                    app.store.t("Add to queue", "末尾に追加"),
                )
                .tooltip(
                    app.store
                        .t("Add to the end of the queue", "キューの末尾に追加"),
                )
                .on_click(cx.listener(move |app, _, _, cx| {
                    let track = queue.clone();
                    let message = format!("{queued} · {}", track.title);
                    app.run_backend(
                        move |backend| async move {
                            backend
                                .enqueue(EnqueueRequest {
                                    tracks: vec![track],
                                    ..Default::default()
                                })
                                .await
                        },
                        move |app, _, _| app.store.toast("info", message),
                        cx,
                    );
                })),
        )
}

fn empty(label: &'static str, cx: &AppCx<'_>) -> Div {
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
    let palette = theme(&store.config.theme);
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
        let search = || {
            Button::new("library-find")
                .label(store.t("Find music", "曲を探す"))
                .on_click(cx.listener(|app, _, window, cx| {
                    app.dispatch(ControlAction::Music(MusicView::Search), window, cx);
                }))
        };
        if list == TrackList::Liked {
            (
                IconName::Heart,
                store.t("Your liked songs", "お気に入りの曲を集めよう"),
                store.t(
                    "Select the heart beside a song to keep it here.",
                    "曲名の横のハートを押すと、ここに曲が並びます。",
                ),
                search(),
            )
        } else {
            (
                IconName::Clock,
                store.t("No listening history yet", "再生履歴はまだありません"),
                store.t(
                    "Come back here to replay a song you heard.",
                    "聴いた曲をここからもう一度再生できます。",
                ),
                search(),
            )
        }
    } else {
        return div().child(empty(store.t("No tracks yet", "楽曲がありません"), cx));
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

/// One row of `list`: the track with the buttons that its list offers. `index` is the track's
/// place in the list's own order. It names the row's elements, so focus and hover stay with the
/// track when the display order changes.
fn list_row(
    list: TrackList,
    track: &Track,
    index: usize,
    layout: RowLayout,
    app: &UltraFastApp,
    ui: &Entity<LibraryUi>,
    cx: &AppCx<'_>,
) -> Div {
    let row = track_row(track, index, layout, app, cx);
    match list {
        TrackList::Liked => {
            let (unlike, add, ui) = (track.clone(), track.clone(), ui.clone());
            row.child(
                layout
                    .control(
                        ("liked-unlike", index),
                        IconName::Heart,
                        app.store.t("Unlike", "高評価を取り消す"),
                    )
                    .disabled(like_pending(&unlike.id, cx))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        toggle_like(app, unlike.clone(), cx);
                    })),
            )
            .child(
                layout
                    .control(
                        ("liked-add", index),
                        IconName::ListMusic,
                        app.store.t("Add to playlist", "プレイリストに追加"),
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        ui.update(cx, |state, cx| {
                            state.adding = Some(add.clone());
                            cx.notify();
                        });
                    })),
            )
        }
        TrackList::Playlist => {
            let Some(playlist) = &app.store.selected_playlist else {
                return row;
            };
            // The library removes the first track of the playlist that has this id: this row,
            // or an identical copy of it that comes earlier.
            let (playlist_id, track_id) = (playlist.id.clone(), track.id.clone());
            row.child(
                layout
                    .control(
                        ("playlist-remove", index),
                        IconName::X,
                        app.store.t("Remove from playlist", "リストから外す"),
                    )
                    .on_click(cx.listener(move |app, _, _, cx| {
                        let (playlist_id, track_id) = (playlist_id.clone(), track_id.clone());
                        app.run_backend(
                            move |backend| async move {
                                backend.remove_playlist_track(playlist_id, track_id).await
                            },
                            |app, playlist, _| update_playlist(app, playlist),
                            cx,
                        );
                    })),
            )
        }
        TrackList::History
        | TrackList::CloudLiked
        | TrackList::CloudPlaylist
        | TrackList::CloudHistory => row,
    }
}

/// The track list `list`: its count and total length, the order buttons, and its rows in the
/// chosen order. The rows read the list where it is kept, so nothing is copied per frame.
fn track_list(
    list: TrackList,
    list_id: impl Into<SharedString>,
    app: &UltraFastApp,
    ui: &Entity<LibraryUi>,
    cx: &mut AppCx<'_>,
) -> Div {
    let (listing, order, scroll) = ui.update(cx, |state, cx| {
        let query = match list {
            TrackList::Liked => state.filter.read(cx).value(),
            _ => SharedString::default(),
        };
        let order = state.orders.get(&list).copied().unwrap_or_default();
        let tracks = list.tracks(&app.store, state.cloud_playlist.as_ref());
        let listing = state.listing.sync(tracks, &query, order);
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
    let header = listing::header(app, &listing, order, pick, cx);
    let list_id: SharedString = list_id.into();
    let count = listing.len();
    let ui = ui.clone();
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .gap_2()
        .child(header)
        .child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(
                    uniform_list(
                        list_id,
                        count,
                        cx.processor(move |app, range: std::ops::Range<usize>, window, cx| {
                            let layout = RowLayout::new(
                                list,
                                app.content_width(window),
                                window.scale_factor(),
                            );
                            let cloud_playlist = ui.read(cx).cloud_playlist.as_ref();
                            let tracks = list.tracks(&app.store, cloud_playlist);
                            listing
                                .visible(tracks, range)
                                .map(|(index, track)| {
                                    list_row(list, track, index, layout, app, &ui, cx)
                                })
                                .collect()
                        }),
                    )
                    .size_full()
                    .track_scroll(&scroll),
                )
                .child(Scrollbar::vertical(&scroll).viewport_from_layout()),
        )
}

fn update_playlist(app: &mut UltraFastApp, playlist: Playlist) {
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

fn liked(app: &UltraFastApp, ui: &Entity<LibraryUi>, cx: &mut AppCx<'_>) -> Div {
    let state = ui.read(cx);
    let mut view = div().flex().flex_col().flex_1().min_h_0().gap_3().child(
        div().max_w(px(360.)).child(
            Input::new(&state.filter).cleanable(true).aria_label(
                app.store
                    .t("Filter liked tracks", "高評価した楽曲を絞り込む"),
            ),
        ),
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
                                                update_playlist(app, playlist);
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
    view.child(track_list(
        TrackList::Liked,
        "library-liked-list",
        app,
        ui,
        cx,
    ))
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

fn playlists(
    app: &mut UltraFastApp,
    ui: &Entity<LibraryUi>,
    window: &mut Window,
    cx: &mut AppCx<'_>,
) -> Div {
    let input = if let Some(input) = &app.store.new_playlist_input {
        input.clone()
    } else {
        let label = app.store.t("New playlist name", "新しいプレイリストの名前");
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(label));
        cx.subscribe_in(&input, window, |app, input, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                create_playlist(app, input, window, cx);
            }
        })
        .detach();
        app.store.new_playlist_input = Some(input.clone());
        input
    };
    let create = input.clone();
    let split = app.content_width(window) >= PLAYLIST_SPLIT_WIDTH;
    let master =
        div()
            .id("library-playlist-master")
            .when(split, |picker| {
                picker.w(px(PLAYLIST_PICKER_WIDTH)).pr_3().border_r_1()
            })
            .when(!split, |picker| picker.w_full())
            .flex_shrink_0()
            .h_full()
            .min_h_0()
            .overflow_y_scroll()
            .border_color(cx.theme().border)
            .flex()
            .flex_col()
            .gap_2()
            .child(
                Input::new(&input)
                    .aria_label(app.store.t("New playlist name", "新しいプレイリストの名前")),
            )
            .child(
                Button::new("playlist-create")
                    .small()
                    .label(app.store.t("Create playlist", "プレイリストを作成"))
                    .on_click(cx.listener(move |app, _, window, cx| {
                        create_playlist(app, &create, window, cx)
                    })),
            )
            .children(
                app.store
                    .playlists
                    .iter()
                    .enumerate()
                    .map(|(index, playlist)| {
                        let id = playlist.id.clone();
                        Button::new(("playlist-select", index))
                            .ghost()
                            .small()
                            .selected(app.store.selected_playlist_id.as_ref() == Some(&id))
                            .label(playlist.name.clone())
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.store.selected_playlist_id = Some(id.clone());
                                app.store.selected_playlist =
                                    app.store.playlists.iter().find(|p| p.id == id).cloned();
                                app.store.confirm_delete_playlist_id = None;
                                cx.notify();
                            }))
                    }),
            );
    let detail = div().flex_1().min_w_0().min_h_0();
    let Some(playlist) = &app.store.selected_playlist else {
        if !split {
            return div().flex().flex_1().min_h_0().child(master);
        }
        return div()
            .flex()
            .flex_1()
            .min_h_0()
            .gap_4()
            .child(master)
            .child(detail.child(empty(
                app.store.t(
                    "Select a playlist or create one",
                    "プレイリストを選択するか、新しく作成してください",
                ),
                cx,
            )));
    };
    let id = playlist.id.clone();
    let (play_id, delete_id) = (id.clone(), id.clone());
    let list = track_list(
        TrackList::Playlist,
        format!("library-playlist-tracks-{id}"),
        app,
        ui,
        cx,
    );
    div()
        .flex()
        .flex_1()
        .min_h_0()
        .gap_4()
        .when(split, |v| v.child(master))
        .child(
            detail
                .flex()
                .flex_col()
                .gap_3()
                .when(!split, |detail| {
                    detail.child(
                        action(
                            "playlist-back",
                            app.store.t("All playlists", "プレイリスト一覧"),
                        )
                        .icon(IconName::ListMusic)
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.store.selected_playlist = None;
                            app.store.selected_playlist_id = None;
                            app.store.confirm_delete_playlist_id = None;
                            cx.notify();
                        })),
                    )
                })
                .child(div().text_lg().truncate().child(playlist.name.clone()))
                .when_some(playlist.description.clone(), |view, description| {
                    view.child(div().text_sm().child(description))
                })
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Button::new("playlist-play")
                                .primary()
                                .small()
                                .label(app.store.tr(Text::Play))
                                .disabled(playlist.tracks.is_empty())
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    let tracks = app
                                        .store
                                        .selected_playlist
                                        .as_ref()
                                        .filter(|playlist| playlist.id == play_id)
                                        .map(|playlist| playlist.tracks.clone())
                                        .unwrap_or_default();
                                    play_tracks(app, tracks, cx)
                                })),
                        )
                        .children(
                            [
                                (ExportFormat::M3u8, "Export .m3u8", ".m3u8 に書き出す"),
                                (ExportFormat::Json, "Export .json", ".json に書き出す"),
                            ]
                            .map(|(format, label, ja)| {
                                let playlist_id = id.clone();
                                let name = playlist.name.clone();
                                action(
                                    format!("playlist-export-{}", format.as_str()),
                                    app.store.t(label, ja),
                                )
                                .on_click(cx.listener(
                                    move |app, _, _, cx| {
                                        export(app, playlist_id.clone(), &name, format, cx)
                                    },
                                ))
                            }),
                        )
                        .child(
                            action("playlist-delete", app.store.t("Delete", "削除")).on_click(
                                cx.listener(move |app, _, _, cx| {
                                    app.store.confirm_delete_playlist_id = Some(delete_id.clone());
                                    cx.notify();
                                }),
                            ),
                        ),
                )
                .child(list),
        )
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

fn delete_dialog(app: &UltraFastApp, id: &str, cx: &AppCx<'_>) -> Div {
    let id = id.to_owned();
    div()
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
                    div().text_lg().child(
                        app.store
                            .t("Delete playlist?", "プレイリストを削除しますか？"),
                    ),
                )
                .child(
                    app.store
                        .selected_playlist
                        .as_ref()
                        .map(|p| p.name.clone())
                        .unwrap_or_default(),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            action(
                                "playlist-delete-cancel",
                                app.store.t("Cancel", "キャンセル"),
                            )
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.store.confirm_delete_playlist_id = None;
                                cx.notify();
                            })),
                        )
                        .child(
                            Button::new("playlist-delete-confirm")
                                .danger()
                                .small()
                                .label(app.store.t("Delete playlist", "プレイリストを削除"))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    if app.store.confirm_delete_playlist_id.as_ref() != Some(&id) {
                                        return;
                                    }
                                    let (request_id, deleted_id) = (id.clone(), id.clone());
                                    app.store.confirm_delete_playlist_id = None;
                                    app.run_backend(
                                        move |backend| async move {
                                            backend.delete_playlist(request_id).await
                                        },
                                        move |app, _, _| {
                                            app.store.playlists.retain(|p| p.id != deleted_id);
                                            if app.store.selected_playlist_id.as_ref()
                                                == Some(&deleted_id)
                                            {
                                                app.store.selected_playlist =
                                                    app.store.playlists.first().cloned();
                                                app.store.selected_playlist_id = app
                                                    .store
                                                    .selected_playlist
                                                    .as_ref()
                                                    .map(|p| p.id.clone());
                                            }
                                        },
                                        cx,
                                    );
                                    cx.notify();
                                })),
                        ),
                ),
        )
}

fn heatmap(stats: &ListeningStats, app: &UltraFastApp, cx: &AppCx<'_>) -> Div {
    const WEEKS: usize = 52;
    const DAYS: usize = 7;
    const ROW: f32 = 14.;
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
    let play_label = app.store.t("plays", "回再生");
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
                            let label = format!("{date} · {count} {play_label}");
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

fn stats(app: &UltraFastApp, scale_factor: f32, cx: &AppCx<'_>) -> Div {
    let Some(stats) = &app.store.stats else {
        return empty(
            app.store.t(
                "Listening stats are unavailable",
                "再生統計を取得できません",
            ),
            cx,
        );
    };
    let theme = cx.theme();
    let kpi = |label, value| {
        div()
            .flex_1()
            .p_4()
            .rounded_lg()
            .bg(theme.muted)
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(label),
            )
            .child(div().text_2xl().child(value))
    };
    let rank = |name: String, count: u64| {
        div()
            .flex()
            .justify_between()
            .gap_3()
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .child(div().min_w_0().truncate().child(name))
            .child(count.to_string())
    };
    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(
            div()
                .flex()
                .gap_3()
                .child(kpi(
                    app.store.t("Total plays", "総再生回数"),
                    stats.total_plays.to_string(),
                ))
                .child(kpi(
                    app.store.t("Listen time · hours", "総再生時間（時間）"),
                    format!("{:.1}", stats.total_listen_ms as f64 / 3_600_000.),
                )),
        )
        .child(heatmap(stats, app, cx))
        .child(
            div()
                .flex()
                .gap_5()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(app.store.t("Top artists", "よく聴くアーティスト"))
                        .children(
                            stats
                                .top_artists
                                .iter()
                                .take(10)
                                .map(|row| rank(row.artist.clone(), row.play_count)),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(app.store.t("Top tracks", "よく聴く楽曲"))
                        .children(stats.top_tracks.iter().take(10).map(|row| {
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .py_1p5()
                                .border_b_1()
                                .border_color(theme.border)
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .min_w_0()
                                        .flex_1()
                                        .child(track_cover_thumb(
                                            &row.track,
                                            28.0,
                                            4.0,
                                            scale_factor,
                                            cx,
                                        ))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .child(row.track.title.clone()),
                                        ),
                                )
                                .child(row.play_count.to_string())
                        })),
                ),
        )
}

fn open_cloud_playlist(app: &UltraFastApp, ui: &Entity<LibraryUi>, id: String, cx: &mut AppCx<'_>) {
    let request_id = id.clone();
    let account = app.store.account.clone();
    let auth_generation = app.store.auth_generation;
    let (revision, request) = ui.update(cx, |state, cx| {
        state.cloud_request += 1;
        state.cloud_selected = Some(id.clone());
        state.cloud_playlist = None;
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
            let Some(ui) = ui.upgrade() else {
                return;
            };
            let state = ui.read(cx);
            if state.revision != revision
                || state.cloud_request != request
                || state.cloud_selected.as_ref() != Some(&id)
            {
                return;
            }
            match result {
                Ok(playlist) => {
                    ui.update(cx, |state, cx| {
                        state.cloud_playlist = Some(playlist);
                        cx.notify();
                    });
                }
                Err(error) => app.store.toast("error", error.to_string()),
            }
        },
        cx,
    );
}

fn cloud(app: &UltraFastApp, ui: &Entity<LibraryUi>, window: &Window, cx: &mut AppCx<'_>) -> Div {
    if !app.store.account.signed_in {
        return div()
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
            );
    }
    match app.store.library_tab {
        LibraryTab::CloudLiked => {
            track_list(TrackList::CloudLiked, "library-cloud-liked", app, ui, cx)
        }
        LibraryTab::CloudHistory => track_list(
            TrackList::CloudHistory,
            "library-cloud-history",
            app,
            ui,
            cx,
        ),
        _ => {
            let split = app.content_width(window) >= PLAYLIST_SPLIT_WIDTH;
            let mut detail = div().flex().flex_col().flex_1().min_w_0().min_h_0().gap_3();
            let shown = ui.read(cx).cloud_playlist.as_ref().map(|playlist| {
                (
                    playlist.id.clone(),
                    playlist.name.clone(),
                    playlist.tracks.is_empty(),
                )
            });
            if let Some((id, name, is_empty)) = shown {
                let list = track_list(
                    TrackList::CloudPlaylist,
                    format!("library-cloud-playlist-{id}"),
                    app,
                    ui,
                    cx,
                );
                let shown = ui.clone();
                let back = ui.clone();
                detail = detail
                    .when(!split, |view| {
                        view.child(
                            action(
                                "cloud-playlist-back",
                                app.store.t("All playlists", "プレイリスト一覧"),
                            )
                            .icon(IconName::ListMusic)
                            .on_click(cx.listener(
                                move |_, _, _, cx| {
                                    back.update(cx, |state, cx| {
                                        state.cloud_selected = None;
                                        state.cloud_playlist = None;
                                        cx.notify();
                                    });
                                },
                            )),
                        )
                    })
                    .child(div().text_lg().truncate().child(name))
                    .child(
                        Button::new("cloud-playlist-play")
                            .small()
                            .primary()
                            .label(app.store.tr(Text::Play))
                            .disabled(is_empty)
                            .on_click(cx.listener(move |app, _, _, cx| {
                                let tracks = shown
                                    .read(cx)
                                    .cloud_playlist
                                    .as_ref()
                                    .filter(|playlist| playlist.id == id)
                                    .map(|playlist| playlist.tracks.clone())
                                    .unwrap_or_default();
                                play_tracks(app, tracks, cx)
                            })),
                    )
                    .child(list);
                if !split {
                    return detail;
                }
            }
            let state = ui.read(cx);
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .gap_4()
                .child(
                    div()
                        .id("cloud-playlist-master")
                        .when(split, |picker| picker.w(px(PLAYLIST_PICKER_WIDTH)))
                        .when(!split, |picker| picker.w_full())
                        .flex_shrink_0()
                        .h_full()
                        .min_h_0()
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .children(app.store.cloud_playlists.iter().enumerate().map(
                            |(index, playlist)| {
                                let id = playlist.id.clone();
                                let ui = ui.clone();
                                Button::new(("cloud-playlist", index))
                                    .ghost()
                                    .small()
                                    .label(playlist.title.clone())
                                    .selected(state.cloud_selected.as_ref() == Some(&id))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        open_cloud_playlist(app, &ui, id.clone(), cx)
                                    }))
                            },
                        )),
                )
                .when(split, |view| view.child(detail))
        }
    }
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
    let ui = window.use_keyed_state("library-view", cx, |window, cx| {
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
            cloud_playlist: None,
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
    let is_virtualized = !loading
        && matches!(
            tab,
            LibraryTab::Liked
                | LibraryTab::History
                | LibraryTab::Playlists
                | LibraryTab::CloudLiked
                | LibraryTab::CloudPlaylists
                | LibraryTab::CloudHistory
        );
    let is_ja = app.store.t("", "1") == "1";
    let body = if loading {
        let sub = loading::rotating_message(
            app.store.anim_phase,
            is_ja,
            &[
                (
                    "Fetching saved tracks & playlists…",
                    "お気に入りやプレイリストを読み込み中…",
                ),
                (
                    "Syncing cloud library shelves…",
                    "ライブラリを整理しています…",
                ),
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
            LibraryTab::Liked => liked(app, &ui, cx),
            LibraryTab::Playlists => playlists(app, &ui, window, cx),
            LibraryTab::History => {
                track_list(TrackList::History, "library-history-list", app, &ui, cx)
            }
            LibraryTab::Stats => stats(app, window.scale_factor(), cx),
            LibraryTab::CloudLiked | LibraryTab::CloudPlaylists | LibraryTab::CloudHistory => {
                cloud(app, &ui, window, cx)
            }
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
            |view, id| view.child(delete_dialog(app, id, cx)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_rows_leave_room_for_the_title_and_all_four_liked_actions() {
        for content in [300., 320., 340.] {
            let row = RowLayout::new(TrackList::Liked, content, 1.0);
            assert!(!row.labels && !row.show_duration && !row.show_waveform);
            let title = content - 32. - 36. - 4. * 28. - 5. * 4.;
            assert!(title >= 100.);
        }
        assert!(RowLayout::new(TrackList::Liked, 1024., 1.0).labels);
        let split = RowLayout::new(TrackList::Playlist, PLAYLIST_SPLIT_WIDTH, 1.0);
        assert!(!split.labels && split.show_duration);
        assert!(RowLayout::new(TrackList::Playlist, 1000., 1.0).labels);
    }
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
