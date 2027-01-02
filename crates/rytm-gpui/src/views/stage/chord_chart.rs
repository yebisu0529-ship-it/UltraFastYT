//! The chord chart on the stage, four bars to a row, and what stands in for it before one exists.

use std::{rc::Rc, time::Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Bounds, Context, Corners, Div, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, canvas, div, fill, point, px, rgb,
    size,
};
use gpui_component::{StyledExt, tooltip::Tooltip};
use rytm_core::{
    ChordChartBarChord, ChordChartBarNote, ChordChartBarView, ChordChartJobStage,
    ChordChartLineView, ChordChartUpdate, SHEETSAGE_ENGINE_LABEL, SHEETSAGE_LICENSE_LABEL,
    SheetSageStatus, TrackChordChart, format_sheetsage_key_label, layout_chord_chart_lines,
};

use super::{
    LYRIC_FOLLOW_ANCHOR, LyricScroll, LyricsRenderLayout, active_palette, follow_lyrics,
    layout::LyricsFit, lyrics_action, resume_sync_pill, scrolled_by_hand, seek_stage_to,
    tabular_nums,
};
use crate::{
    app::{ControlAction, Overlay, UltraFastApp},
    components::loading,
    i18n::Locale,
    state::AppStore,
    theme::RytmThemePalette,
    views::settings::CONFIG_WRITE,
};

const BARS_PER_LINE: usize = 4;
const SECTION_W: f32 = 72.0;
const SECTION_GAP: f32 = 8.0;
const LINE_PAD_X: f32 = 4.0;
const BAR_GAP: f32 = 4.0;
const BAR_PAD_LEFT: f32 = 6.0;
const BAR_PAD_RIGHT: f32 = 2.0;
const BAR_LINE_W: f32 = 2.0;
const CHORD_GAP: f32 = 6.0;
const CHORD_PX: f32 = 21.0;
const DENSE_CHORD_PX: f32 = 15.0;
const MIN_CHORD_PX: f32 = 10.0;
const MELODY_H: f32 = 34.0;

#[derive(Debug, PartialEq)]
enum ChartPane<'a> {
    Chart(&'a TrackChordChart),
    Working(ChordChartJobStage, Option<&'a str>),
    Checking,
    NotInstalled,
    Disabled,
    Failed(Option<&'a str>),
    Untranscribed,
}

impl<'a> ChartPane<'a> {
    fn resolve(
        update: Option<&'a ChordChartUpdate>,
        loading: bool,
        status: Option<&'a SheetSageStatus>,
        enabled: bool,
    ) -> Self {
        if let Some(update) = update {
            if let Some(chart) = &update.chart {
                return Self::Chart(chart);
            }
            if !matches!(
                update.stage,
                ChordChartJobStage::Ready | ChordChartJobStage::Failed
            ) {
                return Self::Working(update.stage, update.message.as_deref());
            }
        }
        if loading {
            return Self::Checking;
        }
        match status {
            Some(status) if !status.installed => return Self::NotInstalled,
            Some(_) if !enabled => return Self::Disabled,
            None if !enabled => return Self::Checking,
            _ => {}
        }
        match update {
            Some(update) if update.stage == ChordChartJobStage::Failed => {
                Self::Failed(update.message.as_deref())
            }
            Some(_) => Self::Untranscribed,
            None => Self::Checking,
        }
    }
}

fn current_update(store: &AppStore) -> Option<&ChordChartUpdate> {
    let track = store.playback.current_track.as_ref()?;
    store
        .chord_chart
        .as_ref()
        .filter(|update| update.track_id == track.id)
}

/// Meter and tempo as a player counts them. The transcriber often hears every other beat only: its
/// 2/4 at 60 is the same bar as 4/4 at 120, and 120 is what the rest of the window says about the song.
/// The bars keep their length, so the tempo is the chart's own doubled; where that is the same number
/// but for the rounding, it is written as in the rest of the window.
fn counted(chart: &TrackChordChart, heard_bpm: Option<f32>) -> (Option<&str>, Option<f32>) {
    let meter = chart.meter_label.as_deref();
    match (meter, chart.bpm, heard_bpm) {
        (Some("2/4"), Some(bpm), Some(heard)) if (heard / bpm - 2.0).abs() < 0.08 => {
            let doubled = 2.0 * bpm;
            let same = (doubled - heard).abs() < 1.0;
            (Some("4/4"), Some(if same { heard } else { doubled }))
        }
        _ => (meter, chart.bpm),
    }
}

/// Key, meter and tempo of the chart on screen, such as `E♭ major · 4/4 · 75 BPM`. The compact
/// form writes it the way a chart does, `E♭ · 75 BPM`, naming the meter only when it is not 4/4.
fn chart_summary(chart: &TrackChordChart, heard_bpm: Option<f32>, compact: bool) -> Option<String> {
    let (meter, bpm) = counted(chart, heard_bpm);
    let key = chart
        .key_label
        .as_deref()
        .map(format_sheetsage_key_label)
        .map(|key| match key.split_once(' ') {
            Some((root, "major")) if compact => root.to_owned(),
            Some((root, "minor")) if compact => format!("{root}m"),
            _ => key,
        });
    let meter = meter
        .filter(|meter| !(compact && *meter == "4/4"))
        .map(str::to_owned);
    let tempo = bpm.map(|bpm| format!("{} BPM", bpm.round()));
    let parts: Vec<String> = [key, meter, tempo]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// Segoe UI has no ♭. Segoe UI Symbol does, at the same Latin metrics and a proportional width.
#[cfg(target_os = "windows")]
fn chord_font() -> gpui::Font {
    let mut font = gpui::font("Segoe UI");
    font.fallbacks = Some(gpui::FontFallbacks::from_fonts(vec![
        "Segoe UI Symbol".into(),
    ]));
    font
}

#[cfg(target_os = "macos")]
fn chord_font() -> gpui::Font {
    gpui::font("SF Pro Display")
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn chord_font() -> gpui::Font {
    gpui::font("Noto Sans")
}

/// The current chart's summary, shortened for a narrow toolbar, with the full text on hover.
pub(super) fn summary_pill(
    store: &AppStore,
    p: &RytmThemePalette,
    compact: bool,
) -> Option<AnyElement> {
    let update = current_update(store)?;
    let chart = update.chart.as_ref()?;
    let heard_bpm = store
        .waveform
        .as_ref()
        .filter(|waveform| waveform.track_id == update.track_id)
        .and_then(|waveform| waveform.map.bpm);
    let shown = chart_summary(chart, heard_bpm, compact)?;
    let tip = SharedString::from(format!(
        "{}\n{SHEETSAGE_ENGINE_LABEL} · {SHEETSAGE_LICENSE_LABEL}",
        chart_summary(chart, heard_bpm, false)?
    ));
    let pill = div()
        .id("stage-chord-summary")
        .min_w_0()
        .h(px(22.0))
        .px(px(8.0))
        .rounded_full()
        .bg(rgb(p.well))
        .flex()
        .items_center()
        .font(chord_font())
        .text_size(px(12.0))
        .font_medium()
        .font_features(tabular_nums())
        .text_color(rgb(p.secondary_text))
        .child(div().min_w_0().truncate().child(shown))
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx));
    Some(pill.into_any_element())
}

#[derive(Default)]
struct ChordLinesCache {
    track_id: String,
    is_ja: bool,
    chart: Option<TrackChordChart>,
    lines: Rc<[ChordChartLineView]>,
}

impl ChordLinesCache {
    fn layout(
        &mut self,
        track_id: &str,
        chart: &TrackChordChart,
        is_ja: bool,
    ) -> Rc<[ChordChartLineView]> {
        if self.track_id == track_id && self.is_ja == is_ja && self.chart.as_ref() == Some(chart) {
            return Rc::clone(&self.lines);
        }
        if self.track_id != track_id {
            self.track_id.clear();
            self.track_id.push_str(track_id);
        }
        self.is_ja = is_ja;
        self.chart = Some(chart.clone());
        let laid_out: Rc<[ChordChartLineView]> = layout_chord_chart_lines(chart, is_ja).into();
        self.lines = Rc::clone(&laid_out);
        laid_out
    }
}

/// The chord view's body and the overlay drawn over it.
pub(super) fn render(
    app: &UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
    layout: LyricsRenderLayout,
) -> (AnyElement, Option<AnyElement>) {
    let p = active_palette(app);
    let store = &app.store;
    let Some(track) = store.playback.current_track.as_ref() else {
        let title = store.t(
            "Play a track to see its chord chart.",
            "曲を再生するとコード譜が表示されます。",
        );
        return (notice(&p, title, None, Vec::new()), None);
    };
    let pane = ChartPane::resolve(
        current_update(store),
        store.chord_chart_loading_for.as_ref() == Some(&track.id),
        store.sheetsage_status.as_ref(),
        store.config.sheetsage.enabled,
    );
    if let ChartPane::Chart(chart) = pane {
        let is_ja = store.locale == Locale::Ja;
        let lines_cache =
            window.use_keyed_state("stage-chord-lines", cx, |_, _| ChordLinesCache::default());
        let lines = lines_cache.update(cx, |cache, _| cache.layout(&track.id, chart, is_ja));
        if !lines.is_empty() {
            return render_lines(app, window, cx, layout, &lines);
        }
        let title = store.t(
            "No bars were found in this track.",
            "この曲では小節を検出できませんでした。",
        );
        return (notice(&p, title, None, Vec::new()), None);
    }
    if pane == ChartPane::NotInstalled {
        recheck_engine_on_return(window, cx);
    }
    (render_notice(app, cx, &p, pane), None)
}

/// The engine is installed in a terminal, outside this window. Coming back to the window looks
/// for it again.
fn recheck_engine_on_return(window: &mut Window, cx: &mut Context<UltraFastApp>) {
    let app = cx.entity().downgrade();
    window.use_keyed_state("stage-chord-engine", cx, |window, cx| {
        cx.observe_window_activation(window, move |_, window, cx| {
            if window.is_window_active() {
                let _ = app.update(cx, |app, cx| app.refresh_sheetsage_status(cx));
            }
        })
    });
}

fn notice(
    p: &RytmThemePalette,
    title: impl Into<SharedString>,
    detail: Option<SharedString>,
    extra: Vec<AnyElement>,
) -> AnyElement {
    div()
        .flex_1()
        .min_h(px(140.0))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(10.0))
        .px_4()
        .text_center()
        .child(
            div()
                .text_sm()
                .text_color(rgb(p.foreground))
                .child(title.into()),
        )
        .when_some(detail, |card, detail| {
            card.child(
                div()
                    .max_w_full()
                    .text_xs()
                    .text_color(rgb(p.muted_text))
                    .child(detail),
            )
        })
        .children(extra)
        .into_any_element()
}

fn render_notice(
    app: &UltraFastApp,
    cx: &mut Context<UltraFastApp>,
    p: &RytmThemePalette,
    pane: ChartPane<'_>,
) -> AnyElement {
    let store = &app.store;
    let license = || {
        div()
            .text_size(px(10.5))
            .text_color(rgb(p.muted_text))
            .child(store.t(SHEETSAGE_LICENSE_LABEL, "CC BY-NC 4.0 (非商用)"))
            .into_any_element()
    };
    let transcribe = |id: &'static str, label: &'static str, cx: &mut Context<UltraFastApp>| {
        lyrics_action(id, p, true, true)
            .on_click(cx.listener(|app, _, _, cx| {
                app.sync_chord_chart_for_current_track(cx, true);
                cx.notify();
            }))
            .child(label)
            .into_any_element()
    };
    let recheck = |cx: &mut Context<UltraFastApp>| {
        lyrics_action("stage-chord-recheck", p, false, true)
            .on_click(cx.listener(|app, _, _, cx| {
                app.run_sheetsage_command(
                    |backend| async move { backend.sheetsage_status().await },
                    cx,
                );
            }))
            .child(store.t("Recheck", "再確認"))
            .into_any_element()
    };
    match pane {
        ChartPane::Chart(_) | ChartPane::Checking => {
            let title = store.t(
                "Checking for a chord chart...",
                "コード譜を確認しています...",
            );
            let extra = (store.sheetsage_status.is_none()).then(|| recheck(cx));
            notice(p, title, None, extra.into_iter().collect())
        }
        ChartPane::Working(stage, message) => {
            let title = match stage {
                ChordChartJobStage::CachingAudio => {
                    store.t("Caching audio...", "音声をキャッシュしています...")
                }
                ChordChartJobStage::StartingEngine => {
                    store.t("Starting the chord engine...", "採譜の準備をしています...")
                }
                ChordChartJobStage::Transcribing => store.t(
                    "Transcribing the chord chart (tens of seconds the first time)",
                    "コード譜を採譜しています（初回のみ数十秒かかります）",
                ),
                ChordChartJobStage::Queued
                | ChordChartJobStage::Ready
                | ChordChartJobStage::Failed => {
                    store.t("Waiting to transcribe...", "採譜の順番を待っています...")
                }
            };
            let wave = loading::music_wave_indicator(store.anim_phase, p.accent, 96.0, 22.0);
            notice(
                p,
                title,
                message.map(|message| message.to_owned().into()),
                vec![wave.into_any_element(), license()],
            )
        }
        ChartPane::NotInstalled => {
            let how = lyrics_action("stage-chord-install", p, true, true)
                .on_click(cx.listener(|app, _, window, cx| {
                    app.dispatch(ControlAction::Toggle(Overlay::HardwareSetup), window, cx);
                }))
                .child(store.t("See how to add it", "入れ方を見る"))
                .into_any_element();
            notice(
                p,
                store.t(
                    "Chord charts need an extra engine that this PC does not have yet.",
                    "コード譜を作るには、追加のエンジンを入れる必要があります。",
                ),
                None,
                vec![how],
            )
        }
        ChartPane::Disabled => {
            let enable = lyrics_action("stage-chord-enable", p, true, true)
                .on_click(cx.listener(|app, _, _, cx| enable_sheetsage_and_transcribe(app, cx)))
                .child(store.t("Make the chord chart", "コード譜を作る"))
                .into_any_element();
            notice(
                p,
                store.t(
                    "A chord chart can be made from this track.",
                    "この曲からコード譜を作れます。",
                ),
                None,
                vec![enable, license()],
            )
        }
        ChartPane::Failed(message) => notice(
            p,
            store.t(
                "The chord chart could not be transcribed.",
                "コード譜を採譜できませんでした。",
            ),
            message.map(|message| message.to_owned().into()),
            vec![transcribe(
                "stage-chord-retry",
                store.t("Retry", "再試行"),
                cx,
            )],
        ),
        ChartPane::Untranscribed => {
            let button = transcribe(
                "stage-chord-transcribe",
                store.t("Transcribe chord chart", "コード譜を採譜"),
                cx,
            );
            notice(
                p,
                store.t(
                    "No chord chart for this track yet.",
                    "この曲のコード譜はまだありません。",
                ),
                None,
                vec![button, license()],
            )
        }
    }
}

fn enable_sheetsage_and_transcribe(app: &mut UltraFastApp, cx: &mut Context<UltraFastApp>) {
    app.run_backend(
        |backend| async move {
            let _guard = CONFIG_WRITE.lock().await;
            let mut config = backend.get_config().await?;
            config.sheetsage.enabled = true;
            backend.update_config(config).await
        },
        |app, config, cx| {
            app.apply_config(config, cx);
            app.sync_chord_chart_for_current_track(cx, true);
        },
        cx,
    );
}

struct ChartStyle<'a> {
    p: &'a RytmThemePalette,
    pos_ms: u32,
    browsing: bool,
    chord_px: f32,
    dense_px: f32,
    chord_row_h: f32,
    melody_h: f32,
    /// Room for chord labels inside one bar.
    label_room: f32,
    bar_word: &'static str,
}

fn within(start_ms: u32, end_ms: u32, pos_ms: u32) -> bool {
    start_ms <= pos_ms && pos_ms < end_ms
}

fn active_line_index(lines: &[ChordChartLineView], pos_ms: u32) -> Option<usize> {
    let index = lines.partition_point(|line| line.end_ms <= pos_ms);
    lines
        .get(index)
        .filter(|line| within(line.start_ms, line.end_ms, pos_ms))
        .map(|_| index)
}

fn render_lines(
    app: &UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
    layout: LyricsRenderLayout,
    lines: &[ChordChartLineView],
) -> (AnyElement, Option<AnyElement>) {
    let p = active_palette(app);
    let store = &app.store;
    let track_id = store.playback.current_track.as_ref().map(|track| &track.id);
    let pos_ms = u32::try_from(store.playback_position_ms()).unwrap_or(u32::MAX);
    let active = active_line_index(lines, pos_ms);
    let reduce_motion = cx.reduce_motion();
    let scroll_entity = window.use_keyed_state("stage-chord-scroll", cx, |_, _| {
        LyricScroll::new(reduce_motion)
    });
    let (manual_at, scroll_handle) = scroll_entity.update(cx, |scroll, inner_cx| {
        scroll.reset_for_track(track_id, reduce_motion);
        follow_lyrics(scroll, active, window, inner_cx);
        (scroll.manual_at.clone(), scroll.handle.clone())
    });
    let browsing = scrolled_by_hand(&manual_at);

    let painted = scroll_handle.bounds().size;
    let list_w = match f32::from(painted.width) {
        width if width > 0.0 => width,
        _ => layout.lyrics_col_w - 30.0,
    };
    let list_h = match f32::from(painted.height) {
        height if height > 0.0 => height,
        _ => match layout.fit {
            LyricsFit::Below { .. } | LyricsFit::Rest { .. } => layout.lyrics_col_h - 30.0,
            LyricsFit::Column | LyricsFit::Stage => 420.0,
        },
    };
    let bars_w = list_w - 2.0 * LINE_PAD_X - SECTION_W - SECTION_GAP;
    let bar_w = (bars_w - (BARS_PER_LINE - 1) as f32 * BAR_GAP) / BARS_PER_LINE as f32;
    let scale = store.lyrics_font_scale;
    let style = ChartStyle {
        p: &p,
        pos_ms,
        browsing,
        chord_px: CHORD_PX * scale,
        dense_px: DENSE_CHORD_PX * scale,
        chord_row_h: CHORD_PX * scale * 1.3,
        melody_h: MELODY_H * scale,
        label_room: (bar_w - BAR_LINE_W - BAR_PAD_LEFT - BAR_PAD_RIGHT).max(0.0),
        bar_word: store.t("Bar", "小節"),
    };
    let half_line_h = (style.chord_row_h + style.melody_h + 14.0) / 2.0;
    let top_spacer_h = (list_h * LYRIC_FOLLOW_ANCHOR - half_line_h).max(0.0);
    let bottom_spacer_h = (list_h * (1.0 - LYRIC_FOLLOW_ANCHOR) - half_line_h).max(0.0);

    let on_scroll_manual_at = manual_at.clone();
    let list = div()
        .id("stage-chord-lines")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .gap(px(4.0))
        .overflow_y_scroll()
        .track_scroll(&scroll_handle)
        .on_scroll(move |_, _, _| on_scroll_manual_at.set(Some(Instant::now())))
        .child(div().flex_none().h(px(top_spacer_h)))
        .children(lines.iter().map(|line| render_line(line, &style, cx)))
        .child(div().flex_none().h(px(bottom_spacer_h)));
    let resume = browsing.then(|| resume_sync_pill(&p, store, manual_at.clone(), cx));
    (super::faded_lines(list, &p), resume)
}

fn line_opacity(line: &ChordChartLineView, pos_ms: u32, browsing: bool) -> f32 {
    if within(line.start_ms, line.end_ms, pos_ms) {
        1.0
    } else if browsing {
        0.75
    } else if line.end_ms <= pos_ms {
        0.24
    } else {
        0.38
    }
}

fn render_line(
    line: &ChordChartLineView,
    style: &ChartStyle<'_>,
    cx: &mut Context<UltraFastApp>,
) -> Div {
    let p = style.p;
    let current = within(line.start_ms, line.end_ms, style.pos_ms);
    let pitch = (line.pitch_min, line.pitch_max);
    div()
        .flex_none()
        .w_full()
        .flex()
        .gap(px(SECTION_GAP))
        .px(px(LINE_PAD_X))
        .py(px(2.0))
        .rounded(px(8.0))
        .opacity(line_opacity(line, style.pos_ms, style.browsing))
        .when(current, |row| row.bg(rgb(p.accent).alpha(0.05)))
        .child(
            div()
                .flex_none()
                .w(px(SECTION_W))
                .min_w_0()
                .pt(px(8.0))
                .truncate()
                .text_size(px(12.0))
                .font_semibold()
                .text_color(rgb(p.accent))
                .child(line.section_label.to_uppercase()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .gap(px(BAR_GAP))
                .children((0..BARS_PER_LINE).map(|slot| match line.bars.get(slot) {
                    Some(bar) => render_bar(bar, pitch, style, cx),
                    None => div().flex_1().min_w_0().into_any_element(),
                })),
        )
}

/// Estimated width of a semibold chord label, on the wide side so labels never touch.
fn chord_label_w(label: &str, font_px: f32) -> f32 {
    let ems: f32 = label
        .chars()
        .map(|glyph| match glyph {
            'm' | 'M' => 0.95,
            'A'..='Z' => 0.72,
            '0'..='9' => 0.62,
            '♭' | '♯' => 0.52,
            'i' | 'j' | 'l' | '.' | '/' | '(' | ')' => 0.4,
            _ => 0.6,
        })
        .sum();
    ems * font_px
}

/// Shrinks the chord type until the longest label fits its bar.
fn fit_chord_px(chords: &[ChordChartBarChord], room: f32, base_px: f32) -> f32 {
    let longest = chords
        .iter()
        .map(|chord| chord_label_w(&chord.label, base_px))
        .fold(0.0_f32, f32::max);
    if longest <= room {
        base_px
    } else {
        (base_px * room / longest).max(MIN_CHORD_PX.min(base_px))
    }
}

/// Left edge of each label: at its beat, pushed clear of the label before it and pulled back
/// inside the bar. `None` when they cannot share one row.
fn chord_lefts(chords: &[ChordChartBarChord], room: f32, font_px: f32) -> Option<Vec<f32>> {
    let mut lefts = Vec::with_capacity(chords.len());
    let mut next_free = 0.0_f32;
    for chord in chords {
        let left = (chord.offset_ratio * room).max(next_free);
        lefts.push(left);
        next_free = left + chord_label_w(&chord.label, font_px) + CHORD_GAP;
    }
    let mut right_edge = room;
    for (left, chord) in lefts.iter_mut().zip(chords).rev() {
        *left = left.min(right_edge - chord_label_w(&chord.label, font_px));
        if *left < -0.5 {
            return None;
        }
        right_edge = *left - CHORD_GAP;
    }
    Some(lefts)
}

fn chord_row(bar: &ChordChartBarView, bar_current: bool, style: &ChartStyle<'_>) -> Div {
    let p = style.p;
    let base_px = if bar.dense {
        style.dense_px
    } else {
        style.chord_px
    };
    let font_px = fit_chord_px(&bar.chords, style.label_room, base_px);
    let labels = bar.chords.iter().map(|chord| {
        let color = if bar_current && within(chord.start_ms, chord.end_ms, style.pos_ms) {
            p.accent
        } else if chord.starts_in_bar {
            p.foreground
        } else {
            p.muted_text
        };
        div()
            .text_color(rgb(color))
            .whitespace_nowrap()
            .child(chord.label.clone())
    });
    let (row, font_px) = match chord_lefts(&bar.chords, style.label_room, font_px) {
        Some(lefts) => (
            div().relative().h(px(style.chord_row_h)).children(
                labels
                    .zip(lefts)
                    .map(|(label, left)| label.absolute().left(px(left)).bottom_0()),
            ),
            font_px,
        ),
        None => (
            div()
                .min_h(px(style.chord_row_h))
                .flex()
                .flex_wrap()
                .content_start()
                .gap_x(px(CHORD_GAP))
                .children(labels.map(|label| label.min_w_0().truncate())),
            font_px.min(style.dense_px),
        ),
    };
    row.w_full()
        .font(chord_font())
        .text_size(px(font_px))
        .line_height(px(font_px * 1.25))
        .font_semibold()
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct NoteRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

/// Where a note sits in a strip of `width` by `height`, with higher pitches nearer the top.
fn note_rect(note: &ChordChartBarNote, (low, high): (u8, u8), width: f32, height: f32) -> NoteRect {
    let span = f32::from(high.saturating_sub(low).max(1));
    let h = (height / (span + 1.0)).clamp(3.0, 6.0);
    let rise = f32::from(note.pitch.min(high).saturating_sub(low)) / span;
    NoteRect {
        x: note.x0_ratio * width,
        y: (1.0 - rise) * (height - h),
        w: ((note.x1_ratio - note.x0_ratio) * width - 1.0).max(2.0),
        h,
    }
}

fn melody_strip(
    notes: &[ChordChartBarNote],
    pitch: (u8, u8),
    style: &ChartStyle<'_>,
) -> impl IntoElement + use<> {
    let notes = notes.to_vec();
    let pos_ms = style.pos_ms;
    let (sounding, resting) = (style.p.accent, style.p.secondary_text);
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let width = f32::from(bounds.size.width);
            let height = f32::from(bounds.size.height);
            for note in &notes {
                let rect = note_rect(note, pitch, width, height);
                let color = if within(note.start_ms, note.end_ms, pos_ms) {
                    rgb(sounding)
                } else {
                    rgb(resting).alpha(0.55)
                };
                let mut quad = fill(
                    Bounds::new(
                        bounds.origin + point(px(rect.x), px(rect.y)),
                        size(px(rect.w), px(rect.h)),
                    ),
                    color,
                );
                quad.corner_radii = Corners::all(px(1.5));
                window.paint_quad(quad);
            }
        },
    )
    .w_full()
    .h(px(style.melody_h))
    .mt_auto()
}

fn render_bar(
    bar: &ChordChartBarView,
    pitch: (u8, u8),
    style: &ChartStyle<'_>,
    cx: &mut Context<UltraFastApp>,
) -> AnyElement {
    let p = style.p;
    let current = within(bar.start_ms, bar.end_ms, style.pos_ms);
    let start_ms = bar.start_ms;
    let progress = style.pos_ms.saturating_sub(bar.start_ms) as f32
        / bar.end_ms.saturating_sub(bar.start_ms).max(1) as f32;
    let chords: Vec<&str> = bar
        .chords
        .iter()
        .map(|chord| chord.label.as_str())
        .collect();
    let name = format!(
        "{} {}: {}",
        style.bar_word,
        bar.bar_index + 1,
        chords.join(" ")
    );
    let focus_ring = rgb(p.accent);
    div()
        .id(("stage-chord-bar", bar.bar_index))
        .tab_index(0)
        .role(gpui::accesskit::Role::Button)
        .aria_label(name)
        .relative()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .pl(px(BAR_PAD_LEFT))
        .pr(px(BAR_PAD_RIGHT))
        .pt(px(3.0))
        .pb(px(5.0))
        .border_l_2()
        .border_color(rgb(if current { p.accent } else { p.border }))
        .cursor_pointer()
        .map(|cell| {
            if current {
                cell.bg(rgb(p.accent).alpha(0.09))
            } else {
                cell.hover(|s| s.bg(rgb(p.hover).alpha(0.6)))
            }
        })
        // A spread shadow fills the bar solid on D3D11, so the focus mark is a border and a tint.
        .focus_visible(move |s| s.border_color(focus_ring).bg(focus_ring.alpha(0.26)))
        // A click must not leave the bar focused, or Space would seek again instead of pausing.
        .on_any_mouse_down(cx.listener(|app, _, window, cx| {
            app.window_focus.focus(window, cx);
            window.prevent_default();
        }))
        .on_click(cx.listener(move |app, _, _, cx| {
            seek_stage_to(app, u64::from(start_ms), cx);
        }))
        .child(chord_row(bar, current, style))
        .child(melody_strip(&bar.notes, pitch, style))
        .when(current, |cell| {
            cell.child(
                div()
                    .absolute()
                    .left_0()
                    .bottom_0()
                    .h(px(2.5))
                    .w(gpui::relative(progress.clamp(0.0, 1.0)))
                    .bg(rgb(p.accent)),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update(stage: ChordChartJobStage, chart: Option<TrackChordChart>) -> ChordChartUpdate {
        ChordChartUpdate {
            track_id: "t".into(),
            stage,
            message: Some("why".into()),
            chart,
        }
    }

    fn status(installed: bool) -> SheetSageStatus {
        SheetSageStatus {
            installed,
            running: false,
            busy: false,
            managed_by_app: false,
            endpoint: String::new(),
            device: None,
            model_name: None,
            engine_label: SHEETSAGE_ENGINE_LABEL.into(),
            license: SHEETSAGE_LICENSE_LABEL.into(),
            install_hint: String::new(),
            error: None,
        }
    }

    #[test]
    fn chart_pane_shows_one_thing_per_situation() {
        use ChordChartJobStage::{
            CachingAudio, Failed, Queued, Ready, StartingEngine, Transcribing,
        };
        let installed = status(true);
        let missing = status(false);
        let chart = TrackChordChart::default();

        let stored = update(Ready, Some(chart.clone()));
        assert_eq!(
            ChartPane::resolve(Some(&stored), true, Some(&missing), false),
            ChartPane::Chart(&chart),
            "a stored chart shows even with SheetSage2 off"
        );
        for stage in [Queued, CachingAudio, StartingEngine, Transcribing] {
            let working = update(stage, None);
            assert_eq!(
                ChartPane::resolve(Some(&working), false, Some(&installed), true),
                ChartPane::Working(stage, Some("why"))
            );
        }

        let failed = update(Failed, None);
        let empty = update(Ready, None);
        for stored in [None, Some(&failed), Some(&empty)] {
            assert_eq!(
                ChartPane::resolve(stored, true, Some(&installed), true),
                ChartPane::Checking
            );
        }
        assert_eq!(
            ChartPane::resolve(Some(&failed), false, Some(&missing), true),
            ChartPane::NotInstalled
        );
        assert_eq!(
            ChartPane::resolve(Some(&failed), false, Some(&installed), false),
            ChartPane::Disabled
        );
        assert_eq!(
            ChartPane::resolve(Some(&empty), false, None, false),
            ChartPane::Checking
        );
        assert_eq!(
            ChartPane::resolve(Some(&failed), false, Some(&installed), true),
            ChartPane::Failed(Some("why"))
        );
        assert_eq!(
            ChartPane::resolve(Some(&empty), false, None, true),
            ChartPane::Untranscribed
        );
        assert_eq!(
            ChartPane::resolve(None, false, Some(&installed), true),
            ChartPane::Checking
        );
    }

    fn chords(entries: &[(&str, f32)]) -> Vec<ChordChartBarChord> {
        entries
            .iter()
            .map(|&(label, offset_ratio)| ChordChartBarChord {
                start_ms: 0,
                end_ms: 1,
                label: label.into(),
                starts_in_bar: true,
                offset_ratio,
            })
            .collect()
    }

    #[test]
    fn chord_labels_sit_on_their_beat_and_never_collide() {
        let roomy = chords(&[("C", 0.0), ("G", 0.5)]);
        assert_eq!(chord_lefts(&roomy, 200.0, 20.0), Some(vec![0.0, 100.0]));

        for bar in [
            chords(&[("E♭M7", 0.0), ("Fm7", 0.05)]),
            chords(&[("C", 0.0), ("B♭7sus4", 0.9)]),
            chords(&[("Am", 0.0), ("Am7", 0.25), ("D7", 0.3), ("G", 0.35)]),
        ] {
            let lefts = chord_lefts(&bar, 220.0, 15.0).expect("fits one row");
            let edges: Vec<(f32, f32)> = lefts
                .iter()
                .zip(&bar)
                .map(|(&left, chord)| (left, left + chord_label_w(&chord.label, 15.0)))
                .collect();
            assert!(edges[0].0 >= -0.5, "{edges:?}");
            assert!(edges[edges.len() - 1].1 <= 220.5, "{edges:?}");
            for pair in edges.windows(2) {
                assert!(pair[0].1 + CHORD_GAP <= pair[1].0 + 0.01, "{edges:?}");
            }
        }

        let crowded = chords(&[("F♯m7♭5", 0.0), ("B7", 0.3), ("Em7", 0.6)]);
        assert_eq!(chord_lefts(&crowded, 60.0, 15.0), None);
    }

    #[test]
    fn chord_type_shrinks_until_the_longest_label_fits() {
        let bar = chords(&[("F♯m7♭5/B", 0.0)]);
        assert_eq!(fit_chord_px(&bar, 500.0, 21.0), 21.0);
        let shrunk = fit_chord_px(&bar, 80.0, 21.0);
        assert!(shrunk < 21.0 && chord_label_w(&bar[0].label, shrunk) <= 80.01);
        assert_eq!(fit_chord_px(&bar, 1.0, 21.0), MIN_CHORD_PX);
        assert_eq!(fit_chord_px(&[], 1.0, 21.0), 21.0);
        let flats = chords(&[("B♭m7/A♭", 0.0)]);
        assert_eq!(fit_chord_px(&flats, 96.0, 21.0), 21.0);
    }

    #[test]
    fn higher_notes_sit_higher_and_every_note_stays_in_the_strip() {
        let note = |pitch, x0_ratio, x1_ratio| ChordChartBarNote {
            start_ms: 0,
            end_ms: 1,
            pitch,
            x0_ratio,
            x1_ratio,
        };
        let low = note_rect(&note(60, 0.0, 0.5), (60, 72), 100.0, 34.0);
        let high = note_rect(&note(72, 0.5, 1.0), (60, 72), 100.0, 34.0);
        assert!(high.y < low.y);
        assert_eq!(high.y, 0.0);
        assert!((low.y + low.h - 34.0).abs() < 0.01);
        assert_eq!((low.x, low.w), (0.0, 49.0));
        let blip = note_rect(&note(64, 0.4, 0.4), (60, 72), 100.0, 34.0);
        assert_eq!(blip.w, 2.0);
        let flat = note_rect(&note(64, 0.0, 1.0), (64, 64), 100.0, 34.0);
        assert!(flat.y >= 0.0 && flat.y + flat.h <= 34.0);
    }

    #[test]
    fn summary_lists_the_key_meter_and_tempo_that_are_known() {
        let mut chart = TrackChordChart {
            key_label: Some("Eb:maj".into()),
            meter_label: Some("4/4".into()),
            bpm: Some(74.6),
            ..TrackChordChart::default()
        };
        let summary = |chart: &TrackChordChart, compact| chart_summary(chart, None, compact);
        assert_eq!(
            summary(&chart, false).as_deref(),
            Some("E♭ major · 4/4 · 75 BPM")
        );
        assert_eq!(summary(&chart, true).as_deref(), Some("E♭ · 75 BPM"));
        chart.key_label = Some("C#:min".into());
        chart.meter_label = Some("3/4".into());
        assert_eq!(summary(&chart, true).as_deref(), Some("C♯m · 3/4 · 75 BPM"));
        chart.key_label = None;
        chart.meter_label = None;
        assert_eq!(summary(&chart, false).as_deref(), Some("75 BPM"));
        chart.bpm = None;
        assert_eq!(summary(&chart, false), None);
    }

    #[test]
    fn a_chart_that_counts_every_other_beat_is_written_with_the_tempo_that_is_heard() {
        let mut chart = TrackChordChart {
            meter_label: Some("2/4".into()),
            bpm: Some(60.2),
            ..TrackChordChart::default()
        };
        let summary = |chart: &TrackChordChart, heard| chart_summary(chart, heard, false);
        assert_eq!(
            summary(&chart, Some(121.2)).as_deref(),
            Some("4/4 · 121 BPM"),
            "the number the rest of the window shows"
        );
        assert_eq!(
            summary(&chart, Some(124.0)).as_deref(),
            Some("4/4 · 120 BPM"),
            "too far apart: the chart's own bars count"
        );
        for heard in [None, Some(60.0), Some(90.0), Some(126.0), Some(240.0)] {
            assert_eq!(summary(&chart, heard).as_deref(), Some("2/4 · 60 BPM"));
        }
        chart.meter_label = Some("3/4".into());
        assert_eq!(
            summary(&chart, Some(120.4)).as_deref(),
            Some("3/4 · 60 BPM")
        );
    }

    #[test]
    fn only_the_playing_line_is_at_full_strength() {
        let line = ChordChartLineView {
            line_index: 0,
            section_label: String::new(),
            start_ms: 1_000,
            end_ms: 2_000,
            pitch_min: 60,
            pitch_max: 72,
            bars: Vec::new(),
        };
        assert_eq!(line_opacity(&line, 1_000, false), 1.0);
        assert_eq!(line_opacity(&line, 999, false), 0.38);
        assert_eq!(line_opacity(&line, 2_000, false), 0.24);
        assert_eq!(line_opacity(&line, 2_000, true), 0.75);
    }

    #[test]
    fn active_line_index_matches_linear_lookup_across_intros_gaps_boundaries_and_tails() {
        assert_eq!(active_line_index(&[], 0), None);
        let lines: Vec<ChordChartLineView> = [(500, 1_500), (1_500, 2_500), (3_000, 4_000)]
            .into_iter()
            .enumerate()
            .map(|(line_index, (start_ms, end_ms))| ChordChartLineView {
                line_index,
                section_label: String::new(),
                start_ms,
                end_ms,
                pitch_min: 60,
                pitch_max: 72,
                bars: Vec::new(),
            })
            .collect();

        for pos_ms in [
            0,
            499,
            500,
            1_499,
            1_500,
            2_499,
            2_500,
            2_750,
            2_999,
            3_000,
            3_999,
            4_000,
            u32::MAX,
        ] {
            let expected = lines
                .iter()
                .position(|line| within(line.start_ms, line.end_ms, pos_ms));
            assert_eq!(active_line_index(&lines, pos_ms), expected, "{pos_ms}");
        }
    }

    #[test]
    fn chord_lines_cache_reuses_layout_until_track_locale_or_chart_changes() {
        use rytm_core::{ChordSectionSpan, ChordSegment};

        let mut chart = TrackChordChart {
            duration_ms: 8_000,
            downbeats_ms: vec![0, 2_000, 4_000, 6_000],
            chords: vec![ChordSegment {
                start_ms: 0,
                end_ms: 8_000,
                label: "C:maj".into(),
            }],
            sections: vec![ChordSectionSpan {
                start_ms: 0,
                end_ms: 8_000,
                label: "Chorus".into(),
            }],
            ..TrackChordChart::default()
        };
        let mut cache = ChordLinesCache::default();
        let en = cache.layout("track-1", &chart, false);
        assert_eq!(en.len(), 1);
        assert!(Rc::ptr_eq(&en, &cache.layout("track-1", &chart, false)));

        let ja = cache.layout("track-1", &chart, true);
        assert!(!Rc::ptr_eq(&en, &ja));
        assert_ne!(en[0].section_label, ja[0].section_label);

        let other_track = cache.layout("track-2", &chart, true);
        assert!(!Rc::ptr_eq(&ja, &other_track));

        chart.chords[0].label = "A:min".into();
        let updated = cache.layout("track-2", &chart, true);
        assert!(!Rc::ptr_eq(&other_track, &updated));
        assert_eq!(updated[0].bars[0].chords[0].label, "A:min");
    }
}
