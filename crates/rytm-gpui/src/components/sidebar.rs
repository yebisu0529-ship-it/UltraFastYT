use gpui::{
    AnyElement, Background, Context, FontWeight, Hsla, InteractiveElement, IntoElement,
    ParentElement, StatefulInteractiveElement, Styled, Window, div, linear_color_stop,
    linear_gradient, prelude::FluentBuilder as _, px, rgb,
};
use gpui_component::tooltip::Tooltip;
use rytm_core::{AppAxis, GlassMode, PlaybackStatus, WaveformFxMode, WaveformSectionKind};

use crate::{
    app::{ControlAction, Overlay, UltraFastApp},
    components::{SHORTCUT_CONTEXT, waveform},
    glass::{self, Surface},
    i18n::{Locale, Text},
    icons::{IconName, icon},
    state::{IndexedWaveform, LibraryTab, MusicView, WaveformFrameSample, YtView},
    theme::{RytmThemePalette, control_fills, glow, selected_fill},
};

pub const SIDEBAR_WIDTH: f32 = 224.0;
const RAIL_WIDTH: f32 = 44.0;

pub(crate) fn width_for(viewport_width: f32) -> f32 {
    if viewport_width < 640.0 {
        RAIL_WIDTH
    } else {
        SIDEBAR_WIDTH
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

fn section_header(
    compact: bool,
    label: &'static str,
    fg_muted: gpui::Rgba,
    dot_color: Option<gpui::Rgba>,
) -> impl IntoElement {
    if compact {
        return div()
            .h(px(1.0))
            .mx_1()
            .mb_1()
            .bg(dot_color.unwrap_or(fg_muted.alpha(0.25)));
    }
    div()
        .px_2p5()
        .pb_1()
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(fg_muted)
                .child(label),
        )
        .when_some(dot_color, |row, color| {
            row.child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(color))
        })
}

#[allow(clippy::too_many_arguments)]
fn nav_item(
    id: &'static str,
    label: &'static str,
    ic: IconName,
    active: bool,
    action: ControlAction,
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
    let accent = rgb(palette.accent);
    let accent2 = rgb(palette.secondary_accent);
    let fg = rgb(palette.foreground);
    let fg_sec = rgb(palette.secondary_text);
    let fg_muted = rgb(palette.muted_text);
    let bg_hover = rgb(palette.hover);
    let radius = px(palette.radius.max(5) as f32);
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
        .id(id)
        .key_context(SHORTCUT_CONTEXT)
        .relative()
        .h(px(row_px))
        .flex_none()
        .when(compact, |el| {
            el.justify_center()
                .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
        })
        .when(!compact, |el| el.px_2p5())
        .rounded(radius)
        .flex()
        .items_center()
        .gap_2p5()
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
                    .top(px(7.0))
                    .bottom(px(7.0))
                    .w(px(3.0))
                    .rounded_full()
                    .bg(accent),
            )
        })
        .child(
            icon(ic)
                .size(px(15.0))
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
    let accent2 = rgb(palette.secondary_accent);
    let bg_elevated = rgb(palette.elevated);
    let (bg_panel, bg_well, bg_hover) = control_fills(&palette, glass_mode);
    let border = rgb(palette.border);
    let fg = rgb(palette.foreground);
    let fg_sec = rgb(palette.secondary_text);
    let fg_muted = rgb(palette.muted_text);
    let radius = px(palette.radius.max(5) as f32);

    let axis = app.store.axis;
    let music_view = app.store.music_view;
    let yt_view = app.store.yt_view;
    let lib_tab = app.store.library_tab;
    let signed_in = app.store.account.signed_in;
    let diag_open = app.store.diagnostics_expanded;
    let is_playing = app.store.playback.status == PlaybackStatus::Playing;
    let has_active_track = app.store.playback.current_track.is_some();

    let width = width_for(window.viewport_size().width.into());
    let compact = width == RAIL_WIDTH;
    let short = f32::from(window.viewport_size().height) < 798.0;
    let nav_style = NavStyle {
        palette: &palette,
        glass_mode,
        compact,
        row_px: if short { 30.0 } else { 34.0 },
    };
    let stage_trailing = (!compact && axis == AppAxis::Music && has_active_track).then(|| {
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

    let discover_heading = app.store.t("LISTEN", "聴く");
    let studio_heading = app.store.t("STUDIO", "スタジオ");
    let library_heading = app.store.t("LIBRARY", "ライブラリ");
    let cloud_heading = app.store.t("YT MUSIC CLOUD", "クラウド");
    let yt_heading = "YOUTUBE";

    let nav_scroll = div()
        .id("sidebar-nav-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .when(compact, |nav| nav.px_1().py_1())
        .when(!compact, |nav| {
            nav.px_2p5().py(px(if short { 5.0 } else { 12.0 }))
        })
        .flex()
        .flex_col()
        .gap(px(if short {
            6.0
        } else if compact {
            8.0
        } else {
            16.0
        }))
        .map(|col| match axis {
            AppAxis::Music => col
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .gap(px(if short { 1.0 } else { 2.0 }))
                        .child(section_header(compact, discover_heading, fg_muted, None))
                        .child(nav_item(
                            "nav-music-home",
                            app.store.tr(Text::Home),
                            IconName::House,
                            music_view == MusicView::Home,
                            ControlAction::Music(MusicView::Home),
                            None,
                            nav_style,
                            cx,
                        ))
                        .child(nav_item(
                            "nav-music-explore",
                            app.store.tr(Text::Explore),
                            IconName::Compass,
                            music_view == MusicView::Explore,
                            ControlAction::Music(MusicView::Explore),
                            None,
                            nav_style,
                            cx,
                        ))
                        .child(nav_item(
                            "nav-music-discover",
                            app.store.tr(Text::Discover),
                            IconName::Sparkles,
                            music_view == MusicView::Discover,
                            ControlAction::Music(MusicView::Discover),
                            None,
                            nav_style,
                            cx,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .gap(px(if short { 1.0 } else { 2.0 }))
                        .child(section_header(compact, studio_heading, fg_muted, None))
                        .child(nav_item(
                            "nav-music-stage",
                            app.store.tr(Text::Stage),
                            IconName::Disc3,
                            music_view == MusicView::Stage,
                            ControlAction::Music(MusicView::Stage),
                            stage_trailing,
                            nav_style,
                            cx,
                        ))
                        .child(nav_item(
                            "nav-music-eq",
                            app.store.t("EQ Studio", "EQ スタジオ"),
                            IconName::SlidersHorizontal,
                            music_view == MusicView::Eq,
                            ControlAction::Music(MusicView::Eq),
                            None,
                            nav_style,
                            cx,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .gap(px(if short { 1.0 } else { 2.0 }))
                        .child(section_header(compact, library_heading, fg_muted, None))
                        .child(nav_item(
                            "nav-lib-liked",
                            app.store.tr(Text::Liked),
                            IconName::Heart,
                            music_view == MusicView::Library && lib_tab == LibraryTab::Liked,
                            ControlAction::LibraryTab(LibraryTab::Liked),
                            None,
                            nav_style,
                            cx,
                        ))
                        .child(nav_item(
                            "nav-lib-playlists",
                            app.store.tr(Text::Playlists),
                            IconName::ListMusic,
                            music_view == MusicView::Library && lib_tab == LibraryTab::Playlists,
                            ControlAction::LibraryTab(LibraryTab::Playlists),
                            None,
                            nav_style,
                            cx,
                        ))
                        .child(nav_item(
                            "nav-lib-history",
                            app.store.tr(Text::History),
                            IconName::Clock,
                            music_view == MusicView::Library && lib_tab == LibraryTab::History,
                            ControlAction::LibraryTab(LibraryTab::History),
                            None,
                            nav_style,
                            cx,
                        ))
                        .child(nav_item(
                            "nav-lib-stats",
                            app.store.t("Stats", "再生統計"),
                            IconName::ChartBar,
                            music_view == MusicView::Library && lib_tab == LibraryTab::Stats,
                            ControlAction::LibraryTab(LibraryTab::Stats),
                            None,
                            nav_style,
                            cx,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .gap(px(if short { 1.0 } else { 2.0 }))
                        .child(section_header(
                            compact,
                            cloud_heading,
                            fg_muted,
                            Some(if signed_in {
                                accent2
                            } else {
                                fg_muted.alpha(0.45)
                            }),
                        ))
                        .child(nav_item(
                            "nav-cloud-liked",
                            app.store.t("Cloud Liked", "クラウド高評価"),
                            IconName::Cloud,
                            music_view == MusicView::Library && lib_tab == LibraryTab::CloudLiked,
                            ControlAction::LibraryTab(LibraryTab::CloudLiked),
                            None,
                            nav_style,
                            cx,
                        ))
                        .child(nav_item(
                            "nav-cloud-playlists",
                            app.store.t("Cloud Playlists", "クラウドプレイリスト"),
                            IconName::Layers,
                            music_view == MusicView::Library
                                && lib_tab == LibraryTab::CloudPlaylists,
                            ControlAction::LibraryTab(LibraryTab::CloudPlaylists),
                            None,
                            nav_style,
                            cx,
                        ))
                        .child(nav_item(
                            "nav-cloud-history",
                            app.store.t("Cloud History", "クラウド再生履歴"),
                            IconName::Clock,
                            music_view == MusicView::Library && lib_tab == LibraryTab::CloudHistory,
                            ControlAction::LibraryTab(LibraryTab::CloudHistory),
                            None,
                            nav_style,
                            cx,
                        )),
                ),
            AppAxis::YouTube => col.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(px(if short { 1.0 } else { 2.0 }))
                    .child(section_header(compact, yt_heading, fg_muted, None))
                    .child(nav_item(
                        "nav-yt-home",
                        app.store.tr(Text::Home),
                        IconName::House,
                        yt_view == YtView::Home,
                        ControlAction::YouTube(YtView::Home),
                        None,
                        nav_style,
                        cx,
                    ))
                    .child(nav_item(
                        "nav-yt-subs",
                        app.store.tr(Text::Subscriptions),
                        IconName::Layers,
                        yt_view == YtView::Subscriptions,
                        ControlAction::YouTube(YtView::Subscriptions),
                        None,
                        nav_style,
                        cx,
                    ))
                    .child(nav_item(
                        "nav-yt-watch-later",
                        app.store.tr(Text::WatchLater),
                        IconName::Clock,
                        yt_view == YtView::WatchLater,
                        ControlAction::YouTube(YtView::WatchLater),
                        None,
                        nav_style,
                        cx,
                    ))
                    .child(nav_item(
                        "nav-yt-cinema",
                        app.store.tr(Text::Cinema),
                        IconName::Clapperboard,
                        yt_view == YtView::Cinema,
                        ControlAction::YouTube(YtView::Cinema),
                        None,
                        nav_style,
                        cx,
                    ))
                    .child(nav_item(
                        "nav-yt-search",
                        app.store.tr(Text::Search),
                        IconName::Search,
                        yt_view == YtView::Search,
                        ControlAction::YouTube(YtView::Search),
                        None,
                        nav_style,
                        cx,
                    )),
            ),
        });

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
        .w(px(28.0))
        .h(px(28.0))
        .flex_none()
        .rounded(radius)
        .bg(bg_panel)
        .border_1()
        .border_color(if app.store.shortcuts_open {
            accent
        } else {
            border
        })
        .flex()
        .items_center()
        .justify_center()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(if app.store.shortcuts_open {
            accent
        } else {
            fg_sec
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
    let ram_label = if pb.ram_mb > 0.1 {
        format!("{:.0} MB", pb.ram_mb)
    } else {
        "— MB".to_string()
    };
    let codec_compact = if !pb.codec_info.is_empty() && pb.codec_info != "Idle" {
        pb.codec_info.clone()
    } else {
        pb.audio_engine.clone()
    };
    let output_summary = pb
        .signal_path
        .as_ref()
        .map(|sp| sp.output_summary.clone())
        .filter(|s| !s.is_empty())
        .or_else(|| pb.output_device.clone())
        .or_else(|| {
            (!app.store.audio_output.active_device.is_empty())
                .then(|| app.store.audio_output.active_device.clone())
        })
        .unwrap_or_else(|| {
            app.store
                .t("System Default · 48 kHz", "システム既定 · 48 kHz")
                .to_string()
        });

    let pos_ms = app.store.playback_position_ms();
    let dur_ms = pb.duration_ms;
    let buf_ms = pb.buffered_ms;
    let buf_pct = if dur_ms > 0 {
        ((buf_ms as f64 / dur_ms as f64) * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    };
    let buf_ahead_s = buf_ms.saturating_sub(pos_ms) as f64 / 1000.0;
    let buffer_label = if dur_ms > 0 {
        format!("{buf_pct:.0}% (+{buf_ahead_s:.1}s)")
    } else {
        app.store.t("Idle", "待機中").to_string()
    };

    let cache_label = if let Some(summary) = &app.store.cache_summary {
        let mb = summary.total_bytes as f64 / (1024.0 * 1024.0);
        if pb.cache_hit {
            format!("HIT · {} ({mb:.0} MB)", summary.entry_count)
        } else {
            format!("STREAM · {} ({mb:.0} MB)", summary.entry_count)
        }
    } else if pb.cache_hit {
        app.store.t("Cache HIT", "キャッシュ HIT").to_string()
    } else {
        app.store.t("Live Stream", "ライブストリーム").to_string()
    };

    let engine_label = pb.audio_engine.clone();
    let exclusive = pb.wasapi_exclusive_active;
    let lufs_label = pb.loudness.map(|l| {
        format!(
            "{:.1} LUFS · {:.1} dBTP",
            l.short_term_lufs, l.true_peak_dbtp
        )
    });

    let telemetry_footer = div()
        .flex_none()
        .border_t_1()
        .border_color(border)
        .p_2p5()
        .flex()
        .flex_col()
        .gap_1p5()
        .when(diag_open, |footer| {
            footer.child(
                div()
                    .p_2()
                    .rounded(radius)
                    .bg(bg_well)
                    .border_1()
                    .border_color(border)
                    .flex()
                    .flex_col()
                    .gap_1p5()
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
                                    .child(if exclusive {
                                        format!("{engine_label} · EXCL")
                                    } else {
                                        engine_label.clone()
                                    }),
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
                                    .child(output_summary.clone()),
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
                                    .child(app.store.t("Buffer", "バッファ")),
                            )
                            .child(div().text_color(accent2).child(buffer_label.clone())),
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
                                    .child(cache_label.clone()),
                            ),
                    )
                    .when_some(lufs_label.clone(), |card, lufs| {
                        card.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(div().text_color(fg_muted).child("LUFS"))
                                .child(div().text_color(fg_sec).child(lufs)),
                        )
                    }),
            )
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .id("sidebar-telemetry-pill")
                        .key_context(SHORTCUT_CONTEXT)
                        .flex_1()
                        .min_w_0()
                        .h(px(28.0))
                        .px_2()
                        .rounded(radius)
                        .bg(bg_panel)
                        .border_1()
                        .border_color(if diag_open { accent.alpha(0.6) } else { border })
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1p5()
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
                                .gap_1p5()
                                .min_w_0()
                                .child(
                                    div()
                                        .w(px(6.0))
                                        .h(px(6.0))
                                        .flex_none()
                                        .rounded_full()
                                        .bg(if is_playing { accent2 } else { fg_muted }),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(fg)
                                        .flex_none()
                                        .child(ram_label),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(fg_muted)
                                        .truncate()
                                        .child(format!("· {codec_compact}")),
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
    let tempo_badge = resolve_tempo_badge(
        active_waveform,
        &app.store.waveform_frame,
        pos_ms,
        app.store.locale,
        app.store.climax_seek_end_ms(),
        &palette,
    );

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
        let bg_alpha = if badge.in_climax {
            (0.16 + pulse * 0.08).clamp(0.0, 1.0)
        } else if can_jump {
            (0.08 + pulse * 0.05).clamp(0.0, 1.0)
        } else {
            0.06
        };
        let border_alpha = if badge.in_climax {
            (0.55 + pulse * 0.20).clamp(0.0, 1.0)
        } else if can_jump {
            (0.32 + pulse * 0.14).clamp(0.0, 1.0)
        } else {
            0.22
        };

        div().flex_none().px_2p5().pb_2().child(
            div()
                .id("sidebar-climax-jump-pill")
                .key_context(SHORTCUT_CONTEXT)
                .w_full()
                .min_w_0()
                .h(px(28.0))
                .px_2p5()
                .rounded_full()
                .bg(badge.accent_color.alpha(bg_alpha))
                .border_1()
                .border_color(badge.accent_color.alpha(border_alpha))
                .flex()
                .items_center()
                .justify_between()
                .gap_1p5()
                .when_some(badge.jump_label, |el, label| {
                    el.cursor_pointer()
                        .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                        .hover(move |s| {
                            s.bg(badge.accent_color.alpha(if badge.in_climax {
                                0.26
                            } else {
                                0.18
                            }))
                            .border_color(badge.accent_color.alpha(0.78))
                        })
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.jump_to_next_climax(cx);
                        }))
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            icon(IconName::Zap)
                                .size(px(12.0))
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
}
