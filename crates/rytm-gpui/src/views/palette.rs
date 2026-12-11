use gpui::prelude::FluentBuilder as _;
use std::{collections::HashSet, time::Duration};

use gpui::{
    AppContext, Context, Div, ElementId, Entity, Focusable, InteractiveElement, IntoElement,
    ParentElement, ScrollHandle, StatefulInteractiveElement, Styled, Window, div, px,
};
use gpui_component::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
};
use rytm_core::{AppAxis, Track, VideoItem, WaveformSectionKind};
use rytm_server::{BackendError, EnqueueRequest, PlayRequest};

use crate::{
    app::{ControlAction, Overlay, UltraFastApp},
    icons::{IconName, icon},
    state::{AppStore, LibraryTab, MusicView},
    theme::THEME_REGISTRY,
};

#[derive(Clone)]
enum Action {
    Control(ControlAction),
    JumpToClimax,
    CycleWaveformFx,
    Track(Track),
    Video(VideoItem),
    Url(String, AppAxis),
    Theme(&'static str),
    LocalPlaylist(String),
    CloudPlaylist(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Quick,
    Music,
    Videos,
    Themes,
    Playlists,
}

impl Section {
    fn title(self, app: &UltraFastApp) -> &'static str {
        match self {
            Self::Quick => app.store.t("Quick Actions", "クイック操作"),
            Self::Music => app.store.t("Music Tracks", "楽曲"),
            Self::Videos => app.store.t("YouTube Videos", "YouTube 動画"),
            Self::Themes => app.store.t("Themes", "テーマ"),
            Self::Playlists => app.store.t("Playlists", "プレイリスト"),
        }
    }
}

struct ResultRow {
    section: Section,
    title: String,
    detail: String,
    icon: IconName,
    action: Action,
}

impl ResultRow {
    fn new(
        section: Section,
        title: impl Into<String>,
        detail: impl Into<String>,
        icon: IconName,
        action: Action,
    ) -> Self {
        Self {
            section,
            title: title.into(),
            detail: detail.into(),
            icon,
            action,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SelectionStep {
    Up,
    Down,
}

fn normalize_selection(selected: Option<usize>, count: usize) -> Option<usize> {
    if count == 0 {
        None
    } else {
        Some(selected.unwrap_or(0).min(count - 1))
    }
}

fn step_selection(selected: Option<usize>, count: usize, step: SelectionStep) -> Option<usize> {
    let current = normalize_selection(selected, count)?;
    let next = match step {
        SelectionStep::Down => current.saturating_add(1).min(count - 1),
        SelectionStep::Up => current.saturating_sub(1),
    };
    Some(next)
}

fn is_match(query: &str, fields: &[&str]) -> bool {
    let text = fields.join(" ").to_lowercase();
    query.split_whitespace().all(|word| text.contains(word))
}

fn parse_play_url(query: &str, youtube_enabled: bool) -> Option<(String, AppAxis)> {
    let url = url::Url::parse(query.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let axis = if youtube_enabled && url.host_str() != Some("music.youtube.com") {
        AppAxis::YouTube
    } else {
        AppAxis::Music
    };
    Some((url.into(), axis))
}

fn format_mmss(ms: u64) -> String {
    let total_secs = ms / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

fn next_climax_target_ms(store: &AppStore) -> Option<u64> {
    let wf = store.waveform.as_ref()?;
    let pos_ms = store.playback_position_ms();
    let target_ms = wf
        .next_climax_after(pos_ms)
        .or_else(|| wf.climax_starts.first().copied())
        .or(wf.map.peak_drop_ms)
        .or(wf.map.climax_ms)
        .or_else(|| {
            wf.sections
                .iter()
                .find(|s| {
                    matches!(
                        s.kind,
                        WaveformSectionKind::Chorus | WaveformSectionKind::Drop
                    )
                })
                .map(|s| s.start_ms)
        })?;
    Some(if store.playback.duration_ms > 0 {
        target_ms.min(store.playback.duration_ms)
    } else {
        target_ms
    })
}

fn rows(app: &UltraFastApp) -> Vec<ResultRow> {
    rows_for_store(&app.store)
}

fn rows_for_store(store: &AppStore) -> Vec<ResultRow> {
    let query = store.palette_query.trim().to_lowercase();
    if let Some((url, axis)) =
        parse_play_url(&store.palette_query, store.config.youtube_axis_enabled)
    {
        return vec![ResultRow::new(
            Section::Quick,
            store.t("Play URL", "URL を再生"),
            &url,
            IconName::Play,
            Action::Url(url.clone(), axis),
        )];
    }

    let mut results = Vec::new();
    let actions = [
        (
            "Open Player",
            "プレイヤーを開く",
            "player stage lyrics",
            IconName::Disc3,
            ControlAction::Music(MusicView::Stage),
        ),
        (
            "Open EQ",
            "EQ を開く",
            "equalizer audio",
            IconName::SlidersHorizontal,
            ControlAction::Music(MusicView::Eq),
        ),
        (
            "Open Library",
            "ライブラリを開く",
            "liked tracks",
            IconName::Library,
            ControlAction::Music(MusicView::Library),
        ),
        (
            "Open Settings",
            "設定を開く",
            "preferences",
            IconName::Settings,
            ControlAction::Toggle(Overlay::Settings),
        ),
        (
            "Open AI Copilot",
            "AI Copilot を開く",
            "codex",
            IconName::Sparkles,
            ControlAction::Toggle(Overlay::Copilot),
        ),
        (
            "Talk-style Live Translate (PLaMo)",
            "Talk風Live翻訳 (PLaMo)",
            "talk line translate plamo labs 翻訳 ライブ翻訳",
            IconName::Sparkles,
            ControlAction::ToggleTalkTranslate,
        ),
    ];
    for (en, ja, keywords, icon, action) in actions {
        if is_match(&query, &[en, ja, keywords]) {
            results.push(ResultRow::new(
                Section::Quick,
                store.t(en, ja),
                "",
                icon,
                Action::Control(action),
            ));
        }
    }
    if let Some(target_ms) = next_climax_target_ms(store) {
        let en = "Jump to Chorus / Drop";
        let ja = "サビ・ドロップへジャンプ";
        let keywords =
            "jump chorus drop climax hook peak seek サビ ドロップ クライマックス 盛り上がり ジャンプ";
        if is_match(&query, &[en, ja, keywords]) {
            results.push(ResultRow::new(
                Section::Quick,
                store.t(en, ja),
                format_mmss(target_ms),
                IconName::Zap,
                Action::JumpToClimax,
            ));
        }
    }
    {
        let en = "Cycle Waveform FX";
        let ja = "波形演出モード切替";
        let keywords =
            "cycle waveform fx mode animation motion dynamic subtle off 波形 波形演出 モード 切替";
        let (mode_en, mode_ja) =
            super::settings::waveform_fx_mode_labels(store.config.waveform_fx_mode);
        if is_match(&query, &[en, ja, keywords, mode_en, mode_ja]) {
            results.push(ResultRow::new(
                Section::Quick,
                store.t(en, ja),
                store.t(mode_en, mode_ja),
                IconName::Sparkles,
                Action::CycleWaveformFx,
            ));
        }
    }

    if !query.is_empty() {
        let mut track_ids = HashSet::new();
        let local = store
            .liked
            .iter()
            .chain(&store.history)
            .chain(&store.playback.queue.items)
            .chain(store.playlists.iter().flat_map(|playlist| &playlist.tracks))
            .filter(|track| {
                is_match(
                    &query,
                    &[
                        &track.title,
                        &track.artist,
                        track.album.as_deref().unwrap_or(""),
                    ],
                )
            });
        let remote = store
            .palette_music_results
            .iter()
            .flat_map(|data| &data.tracks);
        for track in local
            .chain(remote)
            .filter(|track| track_ids.insert(&track.id))
            .take(24)
        {
            results.push(ResultRow::new(
                Section::Music,
                &track.title,
                &track.artist,
                IconName::Music,
                Action::Track(track.clone()),
            ));
        }
        results.extend(store.palette_yt_results.iter().take(18).map(|video| {
            ResultRow::new(
                Section::Videos,
                &video.title,
                &video.channel,
                IconName::Play,
                Action::Video(video.clone()),
            )
        }));
    }

    for theme in THEME_REGISTRY {
        if is_match(
            &query,
            &[theme.id, theme.name_en, theme.name_ja, "theme テーマ"],
        ) {
            results.push(ResultRow::new(
                Section::Themes,
                theme.name(store.locale),
                store.t("Switch theme", "テーマを切り替え"),
                IconName::Palette,
                Action::Theme(theme.id),
            ));
        }
    }
    for playlist in store
        .playlists
        .iter()
        .filter(|playlist| is_match(&query, &[&playlist.name, "playlist プレイリスト"]))
        .take(12)
    {
        results.push(ResultRow::new(
            Section::Playlists,
            &playlist.name,
            store.t("Local playlist", "ローカルプレイリスト"),
            IconName::ListMusic,
            Action::LocalPlaylist(playlist.id.clone()),
        ));
    }
    for playlist in store
        .palette_music_results
        .iter()
        .flat_map(|data| &data.playlists)
        .take(12)
    {
        results.push(ResultRow::new(
            Section::Playlists,
            &playlist.title,
            playlist.subtitle.as_deref().unwrap_or("YouTube Music"),
            IconName::ListMusic,
            Action::CloudPlaylist(playlist.id.clone()),
        ));
    }
    results
}

pub(super) fn play_request(
    app: &UltraFastApp,
    request: PlayRequest,
    cx: &mut Context<UltraFastApp>,
) {
    app.run_backend(
        move |backend| async move { backend.play(request).await },
        |app, snapshot, _| app.store.set_playback(snapshot),
        cx,
    );
}

pub(super) fn play_track(app: &UltraFastApp, track: Track, cx: &mut Context<UltraFastApp>) {
    play_request(
        app,
        PlayRequest {
            track: Some(track),
            ..Default::default()
        },
        cx,
    );
}

fn execute(
    app: &mut UltraFastApp,
    action: Action,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    if app.store.palette_open {
        app.dispatch(ControlAction::CloseOverlay, window, cx);
    }
    match action {
        Action::Control(action) => app.dispatch(action, window, cx),
        Action::JumpToClimax => {
            app.jump_to_next_climax(cx);
        }
        Action::CycleWaveformFx => app.cycle_waveform_fx_mode(cx),
        Action::Track(track) => play_track(app, track, cx),
        Action::Video(video) => play_request(
            app,
            PlayRequest {
                video: Some(video),
                ..Default::default()
            },
            cx,
        ),
        Action::Url(url, axis) => play_request(
            app,
            PlayRequest {
                video_id: Some(url),
                axis: Some(axis),
                ..Default::default()
            },
            cx,
        ),
        Action::Theme(theme) => {
            super::settings::change_config(app, cx, move |config| config.theme = theme.into())
        }
        Action::LocalPlaylist(id) => {
            app.store.selected_playlist = app
                .store
                .playlists
                .iter()
                .find(|playlist| playlist.id == id)
                .cloned();
            app.store.selected_playlist_id = Some(id);
            app.dispatch(ControlAction::LibraryTab(LibraryTab::Playlists), window, cx);
        }
        Action::CloudPlaylist(id) => {
            app.run_backend(
                move |backend| async move {
                    let playlist = backend.music_playlist(id).await?;
                    if playlist.tracks.is_empty() {
                        return Err(BackendError::not_found("No tracks in playlist"));
                    }
                    backend
                        .enqueue(EnqueueRequest {
                            tracks: playlist.tracks,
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
    cx.notify();
}

#[derive(Default)]
struct SearchJobs {
    search: Option<gpui::Task<()>>,
}

fn input(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> Entity<InputState> {
    if let Some(input) = &app.store.palette_input {
        return input.clone();
    }
    let placeholder = app.store.t(
        "Search or paste a media URL",
        "検索またはメディア URL を貼り付け",
    );
    let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
    let jobs = cx.new(|_| SearchJobs::default());
    cx.subscribe_in(&input, window, move |app, input, event, window, cx| {
        let state = input.read(cx);
        if state.is_composing() {
            return;
        }
        match event {
            InputEvent::Change => {
                let query = state.value().trim().to_owned();
                if query == app.store.palette_query {
                    return;
                }
                app.store.palette_query.clone_from(&query);
                app.store.palette_selected = 0;
                app.store.palette_music_results = None;
                app.store.palette_yt_results.clear();
                let mut search = None;
                if !query.is_empty()
                    && parse_play_url(&query, app.store.config.youtube_axis_enabled).is_none()
                {
                    let runtime = app.store.runtime.clone();
                    let backend = app.store.server_state.backend.clone();
                    let hide_shorts = app.store.config.hide_shorts;
                    let videos_enabled = app.store.config.youtube_axis_enabled;
                    let timer = cx.background_executor().timer(Duration::from_millis(180));
                    search = Some(cx.spawn(async move |view, cx| {
                        timer.await;
                        let result = runtime
                            .spawn(async move {
                                tokio::join!(
                                    backend.music_search(query.clone(), "all".into()),
                                    async {
                                        if videos_enabled {
                                            backend
                                                .youtube_search(query.clone(), hide_shorts)
                                                .await
                                                .map(Some)
                                        } else {
                                            Ok(None)
                                        }
                                    },
                                )
                            })
                            .await;
                        let _ = view.update(cx, |app, cx| {
                            match result {
                                Ok((music, videos)) => {
                                    let no_remote_results = music.is_err()
                                        && videos.as_ref().map_or(true, Option::is_none);
                                    if no_remote_results && let Err(error) = &music {
                                        app.store.toast("error", error.to_string());
                                    }
                                    app.store.palette_music_results = music.ok();
                                    app.store.palette_yt_results =
                                        videos.ok().flatten().unwrap_or_default();
                                }
                                Err(error) => app.store.toast("error", error.to_string()),
                            }
                            cx.notify();
                        });
                    }));
                }
                jobs.update(cx, |jobs, _| jobs.search = search);
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                let rows = rows(app);
                if let Some(selected) =
                    normalize_selection(Some(app.store.palette_selected), rows.len())
                {
                    app.store.palette_selected = selected;
                    if let Some(row) = rows.into_iter().nth(selected) {
                        execute(app, row.action, window, cx);
                    }
                }
            }
            _ => {}
        }
    })
    .detach();
    app.store.palette_input = Some(input.clone());
    input
}

fn load_local(app: &UltraFastApp, cx: &mut Context<UltraFastApp>) {
    app.run_backend(
        |backend| async move {
            Ok(tokio::join!(
                backend.list_liked(),
                backend.list_playlists(),
                backend.history()
            ))
        },
        |app, (liked, playlists, history), _| {
            if let Ok(liked) = liked {
                app.store.liked = liked;
            }
            if let Ok(playlists) = playlists {
                app.store.playlists = playlists;
            }
            if let Ok(history) = history {
                app.store.history = history;
            }
        },
        cx,
    );
}

fn results(
    app: &UltraFastApp,
    scroll: &ScrollHandle,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let rows = rows(app);
    let selected = normalize_selection(Some(app.store.palette_selected), rows.len());
    let empty = rows.is_empty();
    let mut body = div()
        .id("command-results")
        .track_scroll(scroll)
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p_2();
    let mut section = None;
    for (index, row) in rows.into_iter().enumerate() {
        if section != Some(row.section) {
            section = Some(row.section);
            body = body.child(
                div()
                    .px_3()
                    .pt_3()
                    .pb_1()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(row.section.title(app)),
            );
        }
        body = body.child(
            div()
                .id(("command-result", index))
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py(super::settings::row_padding(app))
                .rounded_md()
                .cursor_pointer()
                .when(Some(index) == selected, |row| row.bg(theme.accent))
                .hover(|row| row.bg(theme.accent))
                .child(icon(row.icon).small())
                .child(div().flex_1().min_w_0().truncate().child(row.title))
                .child(
                    div()
                        .max_w(px(200.))
                        .truncate()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(row.detail),
                )
                .on_click(cx.listener(move |app, _, window, cx| {
                    execute(app, row.action.clone(), window, cx)
                })),
        );
    }
    body.when(empty, |body| {
        body.child(
            div()
                .p_4()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(app.store.t("No matches", "一致する結果がありません")),
        )
    })
}

fn search_view(
    app: &mut UltraFastApp,
    input: &Entity<InputState>,
    inline: bool,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> Div {
    let show_input = !inline || !app.store.palette_open;
    let paste_target = cx.entity().downgrade();
    let key_input = input.clone();
    let border = cx.theme().border;
    let scroll_key = if inline {
        "inline-search-scroll"
    } else {
        "palette-search-scroll"
    };
    let scroll = window
        .use_keyed_state(scroll_key, cx, |_, _| ScrollHandle::new())
        .read(cx)
        .clone();
    let keyboard_scroll = scroll.clone();
    div()
        .size_full()
        .min_h_0()
        .flex()
        .flex_col()
        .on_key_down(cx.listener(move |app, event: &gpui::KeyDownEvent, _, cx| {
            let modifiers = event.keystroke.modifiers;
            if !show_input
                || modifiers.control
                || modifiers.alt
                || modifiers.shift
                || modifiers.platform
                || key_input.read(cx).is_composing()
            {
                return;
            }
            let rows = rows(app);
            let count = rows.len();
            let step = match event.keystroke.key.as_str() {
                "down" => SelectionStep::Down,
                "up" => SelectionStep::Up,
                _ => return,
            };
            let Some(next) = step_selection(Some(app.store.palette_selected), count, step) else {
                app.store.palette_selected = 0;
                return;
            };
            app.store.palette_selected = next;
            let sections = rows[..=next]
                .chunk_by(|a, b| a.section == b.section)
                .count();
            keyboard_scroll.scroll_to_item(next + sections);
            cx.stop_propagation();
            cx.notify();
        }))
        .when(show_input, |view| {
            view.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_3()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        div().flex_1().child(
                            Input::new(input)
                                .large()
                                .prefix(icon(IconName::Search))
                                .cleanable(true)
                                .aria_label(app.store.t(
                                    "Search or paste a media URL",
                                    "検索またはメディア URL を貼り付け",
                                ))
                                .on_paste(move |item, window, cx| {
                                    let Some(text) = item.text() else {
                                        return false;
                                    };
                                    let mut handled = false;
                                    let _ = paste_target.update(cx, |app, cx| {
                                        if let Some((url, axis)) = parse_play_url(
                                            &text,
                                            app.store.config.youtube_axis_enabled,
                                        ) {
                                            handled = true;
                                            execute(app, Action::Url(url, axis), window, cx);
                                        }
                                    });
                                    handled
                                }),
                        ),
                    )
                    .when(!inline, |header| {
                        header.child(
                            Button::new("command-close")
                                .ghost()
                                .small()
                                .label("Esc")
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.dispatch(ControlAction::CloseOverlay, window, cx)
                                })),
                        )
                    }),
            )
        })
        .child(results(app, &scroll, cx))
}

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let input = input(app, window, cx);
    let focus = input.read(cx).focus_handle(cx);
    let opener = window.use_keyed_state("command-palette-open", cx, |window, cx| {
        window.defer(cx, move |window, cx| focus.focus(window, cx));
        false
    });
    if !*opener.read(cx) {
        opener.update(cx, |opened, _| *opened = true);
        load_local(app, cx);
    }
    let surface = super::settings::panel_surface(app, cx);
    let border = cx.theme().border;
    div()
        .absolute()
        .inset_0()
        .flex()
        .justify_center()
        .items_start()
        .pt_12()
        .px_4()
        .child(super::settings::scrim("command-scrim", cx))
        .child(
            div()
                .occlude()
                .w(px(680.))
                .max_w_full()
                .h(px(480.))
                .max_h_full()
                .min_h_0()
                .rounded_xl()
                .border_1()
                .border_color(border)
                .bg(surface)
                .overflow_hidden()
                .child(search_view(app, &input, false, window, cx)),
        )
}

pub fn render_inline_search(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let input = input(app, window, cx);
    let local = window.use_keyed_state("inline-search-open", cx, |_, _| false);
    if !*local.read(cx) {
        local.update(cx, |opened, _| *opened = true);
        load_local(app, cx);
    }
    div()
        .id(ElementId::Name("inline-search".into()))
        .size_full()
        .child(search_view(app, &input, true, window, cx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_play_uses_the_enabled_axis_and_rejects_unsafe_schemes() {
        let video = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";
        let music = "https://music.youtube.com/watch?v=dQw4w9WgXcQ";
        assert_eq!(
            parse_play_url(video, true),
            Some((video.into(), AppAxis::YouTube))
        );
        assert_eq!(
            parse_play_url(video, false),
            Some((video.into(), AppAxis::Music))
        );
        assert_eq!(
            parse_play_url(music, true),
            Some((music.into(), AppAxis::Music))
        );
        assert!(parse_play_url("file:///etc/passwd", true).is_none());
        assert!(parse_play_url("https://someone:secret@example.test/", true).is_none());
    }

    #[test]
    fn selection_normalizes_after_dynamic_list_shrink() {
        let mut rows: Vec<usize> = (0..9).collect();
        let mut selected = Some(8);
        assert_eq!(normalize_selection(selected, rows.len()), Some(8));

        rows.truncate(3);
        let up = step_selection(selected, rows.len(), SelectionStep::Up);
        assert_eq!(up, Some(1));
        assert_eq!(rows[..=up.unwrap()].len(), 2);

        let down = step_selection(selected, rows.len(), SelectionStep::Down);
        assert_eq!(down, Some(2));
        assert_eq!(rows[..=down.unwrap()].len(), 3);

        let enter = normalize_selection(selected, rows.len());
        assert_eq!(enter, Some(2));
        assert_eq!(rows.get(enter.unwrap()), Some(&2));

        selected = enter;
        rows.clear();
        assert_eq!(normalize_selection(selected, rows.len()), None);
        assert_eq!(
            step_selection(selected, rows.len(), SelectionStep::Up),
            None
        );
        assert_eq!(
            step_selection(selected, rows.len(), SelectionStep::Down),
            None
        );
    }

    fn test_store() -> (tokio::runtime::Runtime, AppStore) {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let backend = std::sync::Arc::new(rytm_server::MockBackend::new(std::env::temp_dir()));
        let state = std::sync::Arc::new(rytm_server::ServerState::new(backend, "tok"));
        let cfg = crate::GpuiDesktopConfig {
            runtime: rt.handle().clone(),
            server_state: state,
            data_dir: std::env::temp_dir(),
            local_base_url: "http://127.0.0.1:0".into(),
            initial_axis: AppAxis::Music,
            initial_config: rytm_core::AppConfig::default(),
            initial_mini: false,
            no_tray: true,
            on_open_auth: std::sync::Arc::new(|_| {}),
            on_window_action: std::sync::Arc::new(|_| {}),
            on_drop_files: std::sync::Arc::new(|_| {}),
            stop_playback: std::sync::Arc::new(|| {}),
        };
        let store = AppStore::new(&cfg);
        (rt, store)
    }

    #[test]
    fn quick_actions_match_english_and_japanese_drop_and_waveform_queries() {
        use crate::{i18n::Locale, state::IndexedWaveform};
        use rytm_core::{TrackWaveformMap, WaveformFxMode, WaveformSection, WaveformUpdate};

        let (_rt, mut store) = test_store();
        store.locale = Locale::En;

        for query in ["drop", "サビ"] {
            store.palette_query = query.into();
            assert!(
                !rows_for_store(&store)
                    .iter()
                    .any(|row| matches!(row.action, Action::JumpToClimax)),
                "drop jump must stay hidden without climax timestamps for query {query}"
            );
        }

        store.waveform = Some(std::sync::Arc::new(IndexedWaveform::from_update(
            WaveformUpdate {
                track_id: "track-plain".into(),
                playback_epoch: None,
                map: TrackWaveformMap {
                    duration_ms: 120_000,
                    covered_ms: 120_000,
                    sections: vec![WaveformSection {
                        start_ms: 0,
                        end_ms: 30_000,
                        kind: WaveformSectionKind::Verse,
                        intensity: 120,
                    }],
                    ..Default::default()
                },
            },
        )));
        store.palette_query = "drop".into();
        assert!(
            !rows_for_store(&store)
                .iter()
                .any(|row| matches!(row.action, Action::JumpToClimax)),
            "drop jump must stay hidden when waveform only contains non-climax sections"
        );

        store.waveform = Some(std::sync::Arc::new(IndexedWaveform::from_update(
            WaveformUpdate {
                track_id: "track-climax".into(),
                playback_epoch: None,
                map: TrackWaveformMap {
                    duration_ms: 180_000,
                    covered_ms: 180_000,
                    sections: vec![WaveformSection {
                        start_ms: 64_000,
                        end_ms: 92_000,
                        kind: WaveformSectionKind::Chorus,
                        intensity: 220,
                    }],
                    peak_drop_ms: Some(84_000),
                    climax_ms: Some(90_000),
                    ..Default::default()
                },
            },
        )));

        for (locale, expected_jump_title, expected_fx_title, mode, expected_fx_detail) in [
            (
                Locale::En,
                "Jump to Chorus / Drop",
                "Cycle Waveform FX",
                WaveformFxMode::Dynamic,
                "Dynamic",
            ),
            (
                Locale::Ja,
                "サビ・ドロップへジャンプ",
                "波形演出モード切替",
                WaveformFxMode::Subtle,
                "さりげなく",
            ),
            (
                Locale::En,
                "Jump to Chorus / Drop",
                "Cycle Waveform FX",
                WaveformFxMode::Off,
                "Off",
            ),
        ] {
            store.locale = locale;
            store.config.waveform_fx_mode = mode;

            for query in ["drop", "サビ"] {
                store.palette_query = query.into();
                let matched = rows_for_store(&store);
                let jump = matched
                    .iter()
                    .find(|row| matches!(row.action, Action::JumpToClimax))
                    .unwrap_or_else(|| panic!("expected JumpToClimax for query {query}"));
                assert_eq!(jump.title, expected_jump_title);
                assert_eq!(jump.detail, "1:04");
            }

            for query in ["waveform", "波形"] {
                store.palette_query = query.into();
                let matched = rows_for_store(&store);
                let fx = matched
                    .iter()
                    .find(|row| matches!(row.action, Action::CycleWaveformFx))
                    .unwrap_or_else(|| panic!("expected CycleWaveformFx for query {query}"));
                assert_eq!(fx.title, expected_fx_title);
                assert_eq!(fx.detail, expected_fx_detail);
            }
        }
    }
}
