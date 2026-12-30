use gpui::{
    AnyElement, Background, Context, FontWeight, Hsla, InteractiveElement, IntoElement,
    ParentElement, StatefulInteractiveElement, Styled, Window, div, linear_color_stop,
    linear_gradient, prelude::FluentBuilder as _, px, rgb,
};
use gpui_component::tooltip::Tooltip;
use rytm_core::{AppAxis, GlassMode, PlaybackStatus, WaveformFxMode, WaveformSectionKind};

use crate::{
    app::{ControlAction, Overlay, UltraFastApp},
    components::{
        SHORTCUT_CONTEXT,
        page::space,
        parts::{CONTROL, OUTSET, corners},
        waveform,
    },
    glass::{self, Surface},
    i18n::{Locale, Text},
    icons::{IconName, icon},
    state::{
        AppStore, IndexedWaveform, LibrarySource, LibraryTab, MusicView, WaveformFrameSample,
        YtView,
    },
    theme::{RytmThemePalette, control_fills, glow, selected_fill},
};

pub const SIDEBAR_WIDTH: f32 = 224.0;
const RAIL_WIDTH: f32 = 44.0;
/// A window lower than this cannot show every entry at full height.
const SHORT_BELOW: f32 = 680.0;
/// Between the glyph of an entry and its name. The brand in the title bar keeps the same two
/// lines, so glyphs and names stand under each other from the top of the window to its foot.
const GLYPH_GAP: f32 = space::M;
const GLYPH: f32 = 16.0;

pub(crate) fn width_for(viewport_width: f32) -> f32 {
    if viewport_width < 640.0 {
        RAIL_WIDTH
    } else {
        SIDEBAR_WIDTH
    }
}

type Pair = (&'static str, &'static str);

const fn both(text: Text) -> Pair {
    (text.in_locale(Locale::En), text.in_locale(Locale::Ja))
}

struct NavEntry {
    id: &'static str,
    label: Pair,
    icon: IconName,
    /// A library page is listed as it is on this device. It opens from the source in use.
    target: ControlAction,
}

struct NavGroup {
    heading: Pair,
    entries: &'static [NavEntry],
}

const MUSIC_NAV: &[NavGroup] = &[
    NavGroup {
        heading: ("LISTEN", "聴く"),
        entries: &[
            NavEntry {
                id: "nav-music-home",
                label: both(Text::Home),
                icon: IconName::House,
                target: ControlAction::Music(MusicView::Home),
            },
            NavEntry {
                id: "nav-music-explore",
                label: both(Text::Explore),
                icon: IconName::Compass,
                target: ControlAction::Music(MusicView::Explore),
            },
            NavEntry {
                id: "nav-music-discover",
                label: both(Text::Discover),
                icon: IconName::DiscAlbum,
                target: ControlAction::Music(MusicView::Discover),
            },
        ],
    },
    NavGroup {
        heading: ("STUDIO", "スタジオ"),
        entries: &[
            NavEntry {
                id: "nav-music-stage",
                label: both(Text::Stage),
                icon: IconName::Disc3,
                target: ControlAction::Music(MusicView::Stage),
            },
            NavEntry {
                id: "nav-music-eq",
                label: ("EQ Studio", "EQ スタジオ"),
                icon: IconName::SlidersHorizontal,
                target: ControlAction::Music(MusicView::Eq),
            },
        ],
    },
    NavGroup {
        heading: ("LIBRARY", "ライブラリ"),
        entries: &[
            NavEntry {
                id: "nav-lib-liked",
                label: both(Text::Liked),
                icon: IconName::Heart,
                target: ControlAction::LibraryTab(LibraryTab::Liked),
            },
            NavEntry {
                id: "nav-lib-playlists",
                label: both(Text::Playlists),
                icon: IconName::ListMusic,
                target: ControlAction::LibraryTab(LibraryTab::Playlists),
            },
            NavEntry {
                id: "nav-lib-history",
                label: both(Text::History),
                icon: IconName::Clock,
                target: ControlAction::LibraryTab(LibraryTab::History),
            },
            NavEntry {
                id: "nav-lib-stats",
                label: ("Stats", "再生統計"),
                icon: IconName::ChartBar,
                target: ControlAction::LibraryTab(LibraryTab::Stats),
            },
        ],
    },
];

const YOUTUBE_NAV: &[NavGroup] = &[NavGroup {
    heading: ("YOUTUBE", "YOUTUBE"),
    entries: &[
        NavEntry {
            id: "nav-yt-home",
            label: both(Text::Home),
            icon: IconName::House,
            target: ControlAction::YouTube(YtView::Home),
        },
        NavEntry {
            id: "nav-yt-subs",
            label: both(Text::Subscriptions),
            icon: IconName::Layers,
            target: ControlAction::YouTube(YtView::Subscriptions),
        },
        NavEntry {
            id: "nav-yt-watch-later",
            label: both(Text::WatchLater),
            icon: IconName::Clock,
            target: ControlAction::YouTube(YtView::WatchLater),
        },
        NavEntry {
            id: "nav-yt-cinema",
            label: both(Text::Cinema),
            icon: IconName::Clapperboard,
            target: ControlAction::YouTube(YtView::Cinema),
        },
        NavEntry {
            id: "nav-yt-search",
            label: both(Text::Search),
            icon: IconName::Search,
            target: ControlAction::YouTube(YtView::Search),
        },
    ],
}];

fn nav_groups(axis: AppAxis) -> &'static [NavGroup] {
    match axis {
        AppAxis::Music => MUSIC_NAV,
        AppAxis::YouTube => YOUTUBE_NAV,
    }
}

impl NavEntry {
    fn action(&self, store: &AppStore) -> ControlAction {
        match self.target {
            ControlAction::LibraryTab(tab) => {
                ControlAction::LibraryTab(tab.from_source(store.library_source))
            }
            target => target,
        }
    }

    fn is_open(&self, store: &AppStore) -> bool {
        match self.target {
            ControlAction::Music(view) => store.music_view == view,
            ControlAction::YouTube(view) => store.yt_view == view,
            ControlAction::LibraryTab(tab) => {
                store.music_view == MusicView::Library
                    && store.library_tab.from_source(LibrarySource::Device) == tab
            }
            _ => false,
        }
    }
}

#[derive(Clone, Copy)]
struct NavStyle<'a> {
    palette: &'a RytmThemePalette,
    glass_mode: GlassMode,
    compact: bool,
    row_px: f32,
}

const BPM_MIN: u16 = 30;
const BPM_MAX: u16 = 300;
const BPM_COUNT: usize = (BPM_MAX - BPM_MIN + 1) as usize;
const BPM_STRIDE: usize = 7;

const BPM_LABELS_BUF: [u8; BPM_COUNT * BPM_STRIDE] = {
    let mut buf = [b' '; BPM_COUNT * BPM_STRIDE];
    let mut i = 0;
    while i < BPM_COUNT {
        let bpm = BPM_MIN + i as u16;
        let base = i * BPM_STRIDE;
        if bpm >= 100 {
            buf[base] = b'0' + (bpm / 100) as u8;
            buf[base + 1] = b'0' + ((bpm / 10) % 10) as u8;
            buf[base + 2] = b'0' + (bpm % 10) as u8;
            buf[base + 3] = b' ';
            buf[base + 4] = b'B';
            buf[base + 5] = b'P';
            buf[base + 6] = b'M';
        } else {
            buf[base] = b'0' + (bpm / 10) as u8;
            buf[base + 1] = b'0' + (bpm % 10) as u8;
            buf[base + 2] = b' ';
            buf[base + 3] = b'B';
            buf[base + 4] = b'P';
            buf[base + 5] = b'M';
        }
        i += 1;
    }
    buf
};

fn bpm_static_label(bpm: f32) -> Option<&'static str> {
    if !bpm.is_finite() || bpm <= 0.0 {
        return None;
    }
    let rounded = bpm.round().clamp(f32::from(BPM_MIN), f32::from(BPM_MAX)) as u16;
    let idx = (rounded - BPM_MIN) as usize;
    let start = idx * BPM_STRIDE;
    let len = if rounded >= 100 { 7 } else { 6 };
    std::str::from_utf8(&BPM_LABELS_BUF[start..start + len]).ok()
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct SidebarTempoBadge {
    bpm_label: Option<&'static str>,
    tag_label: Option<&'static str>,
    accent_color: Hsla,
    in_climax: bool,
    jump_label: Option<&'static str>,
}

fn active_track_waveform<'a>(
    active_track_id: Option<&str>,
    waveform: Option<&'a IndexedWaveform>,
) -> Option<&'a IndexedWaveform> {
    let track_id = active_track_id?;
    waveform.filter(|wf| wf.track_id == track_id)
}

fn resolve_tempo_badge(
    waveform: Option<&IndexedWaveform>,
    frame: &WaveformFrameSample,
    pos_ms: u64,
    locale: Locale,
    seek_end_ms: u64,
    palette: &RytmThemePalette,
) -> Option<SidebarTempoBadge> {
    let wf = waveform?;
    let bpm_label = wf.map.bpm.and_then(bpm_static_label);
    let jump_kind = wf.next_climax_jump(pos_ms, seek_end_ms).map(|s| s.kind);
    let is_ja = locale == Locale::Ja;
    let jump_label = jump_kind.map(|kind| waveform::climax_jump_label(kind, is_ja));

    if bpm_label.is_none() && jump_label.is_none() {
        return None;
    }

    let section_kind = frame
        .section_kind
        .or_else(|| wf.section_at(pos_ms).map(|s| s.kind));
    let climax_kind = section_kind.filter(|kind| {
        matches!(
            kind,
            WaveformSectionKind::Chorus | WaveformSectionKind::Drop
        )
    });
    let (tag_label, accent_color, in_climax) = if let Some(kind) = climax_kind {
        (
            Some(waveform::section_label(kind, is_ja)),
            waveform::section_accent_color(palette, kind),
            true,
        )
    } else if let Some(kind) = jump_kind {
        (
            jump_label,
            waveform::section_accent_color(palette, kind),
            false,
        )
    } else {
        let color = section_kind.map_or_else(
            || Hsla::from(rgb(palette.accent)),
            |kind| waveform::section_accent_color(palette, kind),
        );
        (None, color, false)
    };

    Some(SidebarTempoBadge {
        bpm_label,
        tag_label,
        accent_color,
        in_climax,
        jump_label,
    })
}

fn current_palette(app: &UltraFastApp) -> RytmThemePalette {
    app.active_palette()
}

#[derive(Debug, PartialEq, Eq)]
struct DiagnosticsLabels {
    engine: String,
    output_summary: String,
    cache: String,
    codec: Option<String>,
    buffer: Option<String>,
    lufs: Option<String>,
    memory: Option<String>,
}

fn format_diagnostics_labels(store: &AppStore, pos_ms: u64) -> DiagnosticsLabels {
    let pb = &store.playback;
    let engine = if pb.wasapi_exclusive_active {
        format!("{} · {}", pb.audio_engine, store.t("Exclusive", "排他"))
    } else {
        pb.audio_engine.clone()
    };
    let output_summary = pb
        .signal_path
        .as_ref()
        .map(|sp| sp.output_summary.as_str())
        .filter(|s| !s.is_empty())
        .or(pb.output_device.as_deref())
        .or((!store.audio_output.active_device.is_empty())
            .then_some(store.audio_output.active_device.as_str()))
        .unwrap_or_else(|| store.t("System Default · 48 kHz", "システム既定 · 48 kHz"))
        .to_string();
    let cache_use = if pb.cache_hit {
        store.t("In use", "使用中")
    } else {
        store.t("Not in use", "未使用")
    };
    let cache = match &store.cache_summary {
        Some(summary) => {
            let mb = summary.total_bytes as f64 / (1024.0 * 1024.0);
            format!("{cache_use} · {mb:.0} MB")
        }
        None => cache_use.to_owned(),
    };
    let codec =
        (!pb.codec_info.is_empty() && pb.codec_info != "Idle").then(|| pb.codec_info.clone());
    let dur_ms = pb.duration_ms;
    let buf_ms = pb.buffered_ms;
    // The engine does not report every buffer, and "0 %" would look like a problem.
    let buffer = (dur_ms > 0 && buf_ms > pos_ms).then(|| {
        let share = (buf_ms as f64 / dur_ms as f64 * 100.0).min(100.0);
        let ahead = (buf_ms - pos_ms) as f64 / 1000.0;
        format!("{share:.0}% (+{ahead:.1}s)")
    });
    let lufs = pb.loudness.map(|l| {
        format!(
            "{:.1} LUFS · {:.1} dBTP",
            l.short_term_lufs, l.true_peak_dbtp
        )
    });
    let memory = (pb.ram_mb > 0.1).then(|| format!("{:.0} MB", pb.ram_mb));
    DiagnosticsLabels {
        engine,
        output_summary,
        cache,
        codec,
        buffer,
        lufs,
        memory,
    }
}

fn section_header(compact: bool, label: &'static str, fg_muted: gpui::Rgba) -> impl IntoElement {
    if compact {
        return div().h(px(1.0)).mx_1().mb_1().bg(fg_muted.alpha(0.25));
    }
    div()
        .px(px(OUTSET))
        .pb(px(space::XS))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg_muted)
        .child(label)
}

fn nav_item(
    entry: &NavEntry,
    store: &AppStore,
    trailing: Option<AnyElement>,
    style: NavStyle<'_>,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement {
    let NavStyle {
        palette,
        glass_mode,
        compact,
        row_px,
    } = style;
    let label = store.t(entry.label.0, entry.label.1);
    let active = entry.is_open(store);
    let action = entry.action(store);
    let accent = rgb(palette.accent);
    let accent2 = rgb(palette.secondary_accent);
    let fg = rgb(palette.foreground);
    let fg_sec = rgb(palette.secondary_text);
    let fg_muted = rgb(palette.muted_text);
    let bg_hover = rgb(palette.hover);
    let radius = px(corners(palette).control);
    let glass_on = glass_mode != GlassMode::Off;
    let selected_bg = if glass_on {
        linear_gradient(
            100.0,
            linear_color_stop(selected_fill(accent, glass_mode, 0.14), 0.0),
            linear_color_stop(accent2.alpha(0.08), 1.0),
        )
    } else {
        Background::from(accent.alpha(0.14))
    };

    div()
        .id(entry.id)
        .key_context(SHORTCUT_CONTEXT)
        .relative()
        .h(px(row_px))
        .flex_none()
        .when(compact, |el| {
            el.justify_center()
                .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
        })
        .when(!compact, |el| el.px(px(OUTSET)))
        .rounded(radius)
        .flex()
        .items_center()
        .gap(px(GLYPH_GAP))
        .cursor_pointer()
        .when(glass_on, |el| {
            el.border_1()
                .border_color(accent.alpha(if active { 0.55 } else { 0.0 }))
        })
        .when(glass_on && active, |el| el.shadow(glow(accent, 0.32, 10.0)))
        .when(active, |el| {
            el.bg(selected_bg)
                .text_color(fg)
                .font_weight(FontWeight::SEMIBOLD)
        })
        .when(!active, |el| {
            el.text_color(fg_sec)
                .font_weight(FontWeight::MEDIUM)
                .hover(|s| s.bg(bg_hover.alpha(0.75)).text_color(fg))
        })
        .on_click(cx.listener(move |app, _, window, cx| {
            app.dispatch(action, window, cx);
        }))
        .when(active, |el| {
            el.child(
                div()
                    .absolute()
                    .left(px(0.0))
                    .top(px(10.0))
                    .bottom(px(10.0))
                    .w(px(3.0))
                    .rounded_full()
                    .bg(accent),
            )
        })
        .child(
            icon(entry.icon)
                .size(px(GLYPH))
                .flex_shrink_0()
                .text_color(if active { accent } else { fg_muted }),
        )
        .when(!compact, |el| {
            el.child(div().flex_1().min_w_0().text_sm().truncate().child(label))
                .when_some(trailing, |el, right| el.child(right))
        })
}

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement {
    let palette = current_palette(app);
    let glass_mode = app.store.config.glass_mode;
    let accent = rgb(palette.accent);
    let bg_elevated = rgb(palette.elevated);
    let (_, bg_well, bg_hover) = control_fills(&palette, glass_mode);
    let border = rgb(palette.border);
    let fg = rgb(palette.foreground);
    let fg_sec = rgb(palette.secondary_text);
    let fg_muted = rgb(palette.muted_text);
    let radius = px(corners(&palette).control);

    let axis = app.store.axis;
    let diag_open = app.store.diagnostics_expanded;
    let is_playing = app.store.playback.status == PlaybackStatus::Playing;
    let has_active_track = app.store.playback.current_track.is_some();

    let width = width_for(window.viewport_size().width.into());
    let compact = width == RAIL_WIDTH;
    let short = f32::from(window.viewport_size().height) < SHORT_BELOW;
    let nav_style = NavStyle {
        palette: &palette,
        glass_mode,
        compact,
        row_px: if short { 32.0 } else { 36.0 },
    };
    let mut stage_trailing = (!compact && axis == AppAxis::Music && has_active_track).then(|| {
        waveform::render_micro_bars_el(
            "sidebar-stage-micro-bars",
            16.0,
            12.0,
            app.store.waveform_frame,
            app.store.anim_phase,
            is_playing,
            palette,
        )
    });

    let nav_scroll = div()
        .id("sidebar-nav-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .when(compact, |nav| nav.px_1().py_1())
        .when(!compact, |nav| {
            nav.px(px(space::M))
                .py(px(if short { space::XS } else { space::M }))
        })
        .flex()
        .flex_col()
        .gap(px(if short {
            space::XS
        } else if compact {
            space::S
        } else {
            space::L
        }))
        .children(nav_groups(axis).iter().map(|group| {
            let heading = app.store.t(group.heading.0, group.heading.1);
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(if short { 1.0 } else { 2.0 }))
                .child(section_header(compact, heading, fg_muted))
                .children(group.entries.iter().map(|entry| {
                    let is_stage = entry.target == ControlAction::Music(MusicView::Stage);
                    let trailing = stage_trailing.take_if(|_| is_stage);
                    nav_item(entry, &app.store, trailing, nav_style, cx)
                }))
        }));

    let (root_bg, root_edge) = if glass_mode == GlassMode::Off {
        (Background::from(bg_elevated), border)
    } else {
        (
            glass::surface(&palette, glass_mode, Surface::Chrome),
            glass::edge(glass_mode),
        )
    };

    let root = div()
        .w(px(width))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .bg(root_bg)
        .border_r_1()
        .border_color(root_edge)
        .child(
            div()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .pb_2()
                .child(nav_scroll),
        );
    let shortcuts = div()
        .id("sidebar-shortcuts-btn")
        .key_context(SHORTCUT_CONTEXT)
        .size(px(CONTROL))
        .flex_none()
        .rounded(radius)
        .when(app.store.shortcuts_open, |button| {
            button.bg(accent.alpha(0.16))
        })
        .flex()
        .items_center()
        .justify_center()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(if app.store.shortcuts_open {
            accent
        } else {
            fg_muted
        })
        .cursor_pointer()
        .hover(|s| s.bg(bg_hover).text_color(fg))
        .on_click(cx.listener(|app, _, window, cx| {
            app.store.close_popovers();
            app.dispatch(ControlAction::Toggle(Overlay::Shortcuts), window, cx);
        }))
        .child("?");
    if compact {
        return root.child(div().flex().justify_center().py_2().child(shortcuts));
    }
    let pb = &app.store.playback;
    let pos_ms = app.store.playback_position_ms();

    let telemetry_footer = div()
        .flex_none()
        .px(px(space::M))
        .pb(px(space::S))
        .flex()
        .flex_col()
        .gap(px(space::XS))
        .when(diag_open, |footer| {
            let diag = format_diagnostics_labels(&app.store, pos_ms);
            footer.child(
                div()
                    .p(px(OUTSET))
                    .rounded(radius)
                    .bg(bg_well)
                    .flex()
                    .flex_col()
                    .gap(px(space::XS))
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(fg_muted)
                                    .child(app.store.t("Engine", "エンジン")),
                            )
                            .child(
                                div()
                                    .text_color(fg)
                                    .font_weight(FontWeight::MEDIUM)
                                    .min_w_0()
                                    .truncate()
                                    .child(diag.engine),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(fg_muted)
                                    .child(app.store.t("Output", "出力")),
                            )
                            .child(
                                div()
                                    .text_color(fg_sec)
                                    .min_w_0()
                                    .truncate()
                                    .child(diag.output_summary),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_color(fg_muted)
                                    .child(app.store.t("Cache", "キャッシュ")),
                            )
                            .child(
                                div()
                                    .text_color(if pb.cache_hit { accent } else { fg_sec })
                                    .child(diag.cache),
                            ),
                    )
                    .children(
                        [
                            (app.store.t("Format", "形式"), diag.codec),
                            (app.store.t("Buffer", "バッファ"), diag.buffer),
                            ("LUFS", diag.lufs),
                            (app.store.t("Memory", "メモリ"), diag.memory),
                        ]
                        .into_iter()
                        .filter_map(|(name, value)| {
                            Some(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(div().flex_none().text_color(fg_muted).child(name))
                                    .child(
                                        div().min_w_0().truncate().text_color(fg_sec).child(value?),
                                    ),
                            )
                        }),
                    ),
            )
        })
        .child(
            div()
                .flex()
                .items_center()
                .child(
                    div()
                        .id("sidebar-telemetry-pill")
                        .key_context(SHORTCUT_CONTEXT)
                        .flex_1()
                        .min_w_0()
                        .h(px(CONTROL))
                        .px(px(OUTSET))
                        .rounded(radius)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S))
                        .cursor_pointer()
                        .hover(|s| s.bg(bg_hover))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.store.diagnostics_expanded = !app.store.diagnostics_expanded;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(GLYPH_GAP))
                                .min_w_0()
                                .child(
                                    div()
                                        .w(px(GLYPH))
                                        .flex()
                                        .flex_none()
                                        .justify_center()
                                        .child(
                                            icon(IconName::AudioLines).size(px(14.0)).text_color(
                                                if is_playing { accent } else { fg_muted },
                                            ),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(fg_muted)
                                        .truncate()
                                        .child(app.store.t("Sound details", "音の情報")),
                                ),
                        )
                        .child(
                            icon(if diag_open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronUp
                            })
                            .size(px(12.0))
                            .text_color(fg_muted),
                        ),
                )
                .child(shortcuts),
        );

    let active_waveform = active_track_waveform(
        pb.current_track.as_ref().map(|t| t.id.as_str()),
        app.store.waveform.as_deref(),
    );
    // The player shows the tempo and the part of the song itself.
    let on_stage = axis == AppAxis::Music && app.store.music_view == MusicView::Stage;
    let tempo_badge = resolve_tempo_badge(
        active_waveform,
        &app.store.waveform_frame,
        pos_ms,
        app.store.locale,
        app.store.climax_seek_end_ms(),
        &palette,
    )
    .filter(|_| !on_stage);

    let tempo_badge_row = tempo_badge.map(|badge| {
        let can_jump = badge.jump_label.is_some();
        let pulse = if is_playing
            && app.store.waveform_frame.fx_mode != WaveformFxMode::Off
            && app.store.waveform_frame.beat_pulse.is_finite()
        {
            app.store.waveform_frame.beat_pulse.clamp(0.0, 1.0)
        } else {
            0.0
        };

        div().flex_none().px(px(space::M)).child(
            div()
                .id("sidebar-climax-jump-pill")
                .key_context(SHORTCUT_CONTEXT)
                .w_full()
                .min_w_0()
                .h(px(CONTROL))
                .px(px(OUTSET))
                .rounded(radius)
                .when(badge.in_climax, |row| {
                    row.bg(badge.accent_color.alpha(0.16 + pulse * 0.08))
                })
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S))
                .when_some(badge.jump_label, |el, label| {
                    el.cursor_pointer()
                        .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                        .hover(move |s| {
                            s.bg(badge.accent_color.alpha(if badge.in_climax {
                                0.26
                            } else {
                                0.18
                            }))
                        })
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.jump_to_next_climax(cx);
                        }))
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::XS))
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            icon(if can_jump {
                                IconName::FastForward
                            } else {
                                IconName::AudioWaveform
                            })
                            .size(px(GLYPH))
                            .mr(px(GLYPH_GAP - space::XS))
                            .flex_shrink_0()
                            .text_color(badge.accent_color),
                        )
                        .when_some(badge.bpm_label, |row, bpm| {
                            row.child(
                                div()
                                    .flex_none()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child(bpm),
                            )
                        })
                        .when(
                            badge.bpm_label.is_some() && badge.tag_label.is_some(),
                            |row| {
                                row.child(
                                    div().flex_none().text_xs().text_color(fg_muted).child("·"),
                                )
                            },
                        )
                        .when_some(badge.tag_label, |row, tag| {
                            row.child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .font_weight(if badge.in_climax {
                                        FontWeight::BOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if badge.in_climax {
                                        badge.accent_color
                                    } else {
                                        Hsla::from(fg_sec)
                                    })
                                    .child(tag),
                            )
                        }),
                )
                .when(can_jump, |el| {
                    el.child(
                        icon(IconName::ChevronRight)
                            .size(px(12.0))
                            .flex_shrink_0()
                            .text_color(if badge.in_climax {
                                badge.accent_color
                            } else {
                                Hsla::from(fg_muted)
                            }),
                    )
                }),
        )
    });

    root.when_some(tempo_badge_row, |col, row| col.child(row))
        .child(telemetry_footer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::THEME_REGISTRY;
    use rytm_core::{TrackWaveformMap, WaveformSection, WaveformUpdate};

    #[test]
    fn compact_navigation_leaves_room_for_the_player() {
        assert_eq!(width_for(360.0), 44.0);
        assert!(360.0 - width_for(360.0) >= 300.0);
        assert_eq!(width_for(639.0), 44.0);
        assert_eq!(width_for(640.0), SIDEBAR_WIDTH);
    }

    fn entry(id: &str) -> &'static NavEntry {
        nav_groups(AppAxis::Music)
            .iter()
            .flat_map(|group| group.entries)
            .find(|entry| entry.id == id)
            .unwrap()
    }

    #[test]
    fn the_music_sidebar_names_every_page_once_and_has_no_cloud_copy_of_the_library() {
        let ids = |group: &NavGroup| group.entries.iter().map(|entry| entry.id).collect();
        let groups: Vec<Vec<&str>> = nav_groups(AppAxis::Music).iter().map(ids).collect();
        assert_eq!(
            groups,
            [
                vec!["nav-music-home", "nav-music-explore", "nav-music-discover"],
                vec!["nav-music-stage", "nav-music-eq"],
                vec![
                    "nav-lib-liked",
                    "nav-lib-playlists",
                    "nav-lib-history",
                    "nav-lib-stats"
                ],
            ]
        );
    }

    #[test]
    fn the_library_keeps_the_source_picked_on_any_of_its_pages() {
        let (_runtime, mut store) = crate::state::tests::test_store();
        let opens = |id: &str, store: &AppStore| entry(id).action(store);
        assert_eq!(
            opens("nav-lib-history", &store),
            ControlAction::LibraryTab(LibraryTab::History)
        );

        store.show_library_tab(LibraryTab::CloudPlaylists);
        assert!(entry("nav-lib-playlists").is_open(&store));
        assert!(!entry("nav-lib-liked").is_open(&store));
        assert_eq!(
            opens("nav-lib-liked", &store),
            ControlAction::LibraryTab(LibraryTab::CloudLiked)
        );

        store.show_library_tab(LibraryTab::Stats);
        assert!(entry("nav-lib-stats").is_open(&store));
        assert_eq!(
            opens("nav-lib-history", &store),
            ControlAction::LibraryTab(LibraryTab::CloudHistory)
        );

        store.show_library_tab(LibraryTab::History);
        assert!(entry("nav-lib-history").is_open(&store));
        assert_eq!(
            opens("nav-lib-playlists", &store),
            ControlAction::LibraryTab(LibraryTab::Playlists)
        );
    }

    fn mk_waveform(
        track_id: &str,
        bpm: Option<f32>,
        sections: Vec<WaveformSection>,
        peak_drop_ms: Option<u64>,
    ) -> IndexedWaveform {
        IndexedWaveform::from_update(WaveformUpdate {
            track_id: track_id.to_string(),
            playback_epoch: None,
            map: TrackWaveformMap {
                duration_ms: 180_000,
                covered_ms: 180_000,
                bpm,
                sections,
                peak_drop_ms,
                ..TrackWaveformMap::default()
            },
        })
    }

    #[test]
    fn bpm_static_label_formats_without_allocation_across_valid_range() {
        assert_eq!(bpm_static_label(30.0), Some("30 BPM"));
        assert_eq!(bpm_static_label(98.4), Some("98 BPM"));
        assert_eq!(bpm_static_label(99.6), Some("100 BPM"));
        assert_eq!(bpm_static_label(128.4), Some("128 BPM"));
        assert_eq!(bpm_static_label(300.0), Some("300 BPM"));
        assert_eq!(bpm_static_label(12.0), Some("30 BPM"));
        assert_eq!(bpm_static_label(420.0), Some("300 BPM"));
        assert_eq!(bpm_static_label(0.0), None);
        assert_eq!(bpm_static_label(-10.0), None);
        assert_eq!(bpm_static_label(f32::NAN), None);
        assert_eq!(bpm_static_label(f32::INFINITY), None);
    }

    #[test]
    fn active_track_waveform_requires_matching_music_track() {
        let wf = mk_waveform("track-1", Some(128.0), Vec::new(), None);
        assert!(active_track_waveform(None, Some(&wf)).is_none());
        assert!(active_track_waveform(Some("track-2"), Some(&wf)).is_none());
        assert!(active_track_waveform(Some("track-1"), Some(&wf)).is_some());
    }

    #[test]
    fn resolve_tempo_badge_handles_climax_between_and_bpm_only_states() {
        let palette = &THEME_REGISTRY[0];
        let sections = vec![
            WaveformSection {
                kind: WaveformSectionKind::Verse,
                start_ms: 0,
                end_ms: 45_000,
                intensity: 100,
            },
            WaveformSection {
                kind: WaveformSectionKind::Chorus,
                start_ms: 45_000,
                end_ms: 90_000,
                intensity: 230,
            },
            WaveformSection {
                kind: WaveformSectionKind::Drop,
                start_ms: 90_000,
                end_ms: 120_000,
                intensity: 250,
            },
        ];

        let empty_wf = mk_waveform("t0", None, Vec::new(), None);
        assert!(
            resolve_tempo_badge(
                Some(&empty_wf),
                &WaveformFrameSample::default(),
                10_000,
                Locale::En,
                u64::MAX,
                palette,
            )
            .is_none()
        );

        let full_wf = mk_waveform("t1", Some(128.0), sections, Some(90_000));

        let in_chorus_ja = resolve_tempo_badge(
            Some(&full_wf),
            &WaveformFrameSample {
                section_kind: Some(WaveformSectionKind::Chorus),
                is_climax: true,
                ..WaveformFrameSample::default()
            },
            50_000,
            Locale::Ja,
            u64::MAX,
            palette,
        )
        .expect("chorus badge should appear");
        assert_eq!(in_chorus_ja.bpm_label, Some("128 BPM"));
        assert_eq!(in_chorus_ja.tag_label, Some("サビ"));
        assert!(in_chorus_ja.in_climax);
        assert_eq!(in_chorus_ja.jump_label, Some("サビへ"));
        assert_eq!(
            in_chorus_ja.accent_color,
            waveform::section_accent_color(palette, WaveformSectionKind::Chorus)
        );

        let in_drop_en = resolve_tempo_badge(
            Some(&full_wf),
            &WaveformFrameSample {
                section_kind: Some(WaveformSectionKind::Drop),
                is_climax: true,
                ..WaveformFrameSample::default()
            },
            95_000,
            Locale::En,
            u64::MAX,
            palette,
        )
        .expect("drop badge should appear");
        assert_eq!(in_drop_en.bpm_label, Some("128 BPM"));
        assert_eq!(in_drop_en.tag_label, Some("Drop"));
        assert!(in_drop_en.in_climax);
        assert_eq!(
            in_drop_en.accent_color,
            waveform::section_accent_color(palette, WaveformSectionKind::Drop)
        );

        let between_ja = resolve_tempo_badge(
            Some(&full_wf),
            &WaveformFrameSample {
                section_kind: Some(WaveformSectionKind::Verse),
                is_climax: false,
                ..WaveformFrameSample::default()
            },
            10_000,
            Locale::Ja,
            u64::MAX,
            palette,
        )
        .expect("between climax badge should appear");
        assert_eq!(between_ja.bpm_label, Some("128 BPM"));
        assert_eq!(between_ja.tag_label, Some("サビへ"));
        assert!(!between_ja.in_climax);
        assert_eq!(between_ja.jump_label, Some("サビへ"));

        let climax_only_wf = mk_waveform("t2", None, Vec::new(), Some(60_000));
        assert!(
            resolve_tempo_badge(
                Some(&climax_only_wf),
                &WaveformFrameSample::default(),
                10_000,
                Locale::En,
                u64::MAX,
                palette,
            )
            .is_none()
        );

        let bpm_only_wf = mk_waveform("t3", Some(112.0), Vec::new(), None);
        let bpm_only = resolve_tempo_badge(
            Some(&bpm_only_wf),
            &WaveformFrameSample::default(),
            10_000,
            Locale::En,
            u64::MAX,
            palette,
        )
        .expect("bpm-only badge should appear");
        assert_eq!(bpm_only.bpm_label, Some("112 BPM"));
        assert_eq!(bpm_only.tag_label, None);
        assert!(!bpm_only.in_climax);
        assert_eq!(bpm_only.jump_label, None);
    }

    #[test]
    fn format_diagnostics_labels_resolves_fallbacks_and_hides_idle_or_zero_metrics() {
        use rytm_core::{CacheSummary, LoudnessMeterSnapshot};

        let (_runtime, mut store) = crate::state::tests::test_store();
        store.locale = Locale::En;
        assert_eq!(
            format_diagnostics_labels(&store, 0),
            DiagnosticsLabels {
                engine: "rust-cpal-symphonia".into(),
                output_summary: "System Default · 48 kHz".into(),
                cache: "Not in use".into(),
                codec: None,
                buffer: None,
                lufs: None,
                memory: None,
            }
        );

        store.locale = Locale::Ja;
        store.playback.wasapi_exclusive_active = true;
        store.playback.output_device = Some("USB DAC · 96 kHz".into());
        store.playback.cache_hit = true;
        store.cache_summary = Some(CacheSummary {
            entry_count: 4,
            total_bytes: 128 * 1024 * 1024,
            max_bytes: 1024 * 1024 * 1024,
            cache_dir: String::new(),
        });
        store.playback.codec_info = "Opus 251 · 48 kHz".into();
        store.playback.duration_ms = 200_000;
        store.playback.buffered_ms = 100_000;
        store.playback.loudness = Some(LoudnessMeterSnapshot {
            momentary_lufs: -14.0,
            short_term_lufs: -13.6,
            true_peak_dbtp: -1.2,
            headroom_db: 0.0,
            track_lkfs: Some(-14.2),
        });
        store.playback.ram_mb = 84.4;

        assert_eq!(
            format_diagnostics_labels(&store, 40_000),
            DiagnosticsLabels {
                engine: "rust-cpal-symphonia · 排他".into(),
                output_summary: "USB DAC · 96 kHz".into(),
                cache: "使用中 · 128 MB".into(),
                codec: Some("Opus 251 · 48 kHz".into()),
                buffer: Some("50% (+60.0s)".into()),
                lufs: Some("-13.6 LUFS · -1.2 dBTP".into()),
                memory: Some("84 MB".into()),
            }
        );
    }
}
