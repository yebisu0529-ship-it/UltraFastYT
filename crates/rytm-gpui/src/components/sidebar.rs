use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder as _, px, rgb,
};
use rytm_core::{AppAxis, PlaybackStatus};

use crate::{
    app::{ControlAction, Overlay, UltraFastApp},
    components::SHORTCUT_CONTEXT,
    i18n::Text,
    icons::{IconName, icon},
    state::{LibraryTab, MusicView, YtView},
    theme::RytmThemePalette,
};

pub const SIDEBAR_WIDTH: f32 = 224.0;

fn current_palette(app: &UltraFastApp) -> RytmThemePalette {
    let state = &app.store.playback;
    let art =
        (state.current_track.is_some() || state.current_video.is_some()).then_some(&state.palette);
    RytmThemePalette::resolve(&app.store.config, art)
}

fn section_header(
    label: &'static str,
    fg_muted: gpui::Rgba,
    dot_color: Option<gpui::Rgba>,
) -> impl IntoElement {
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

fn nav_item(
    id: &'static str,
    label: &'static str,
    ic: IconName,
    active: bool,
    action: ControlAction,
    palette: &RytmThemePalette,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement {
    let accent = rgb(palette.accent);
    let fg = rgb(palette.foreground);
    let fg_sec = rgb(palette.secondary_text);
    let fg_muted = rgb(palette.muted_text);
    let bg_hover = rgb(palette.hover);
    let radius = px(palette.radius.max(5) as f32);

    div()
        .id(id)
        .key_context(SHORTCUT_CONTEXT)
        .relative()
        .h(px(34.0))
        .px_2p5()
        .rounded(radius)
        .flex()
        .items_center()
        .gap_2p5()
        .cursor_pointer()
        .when(active, |el| {
            el.bg(accent.alpha(0.14))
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
                .text_color(if active { accent } else { fg_muted }),
        )
        .child(div().text_sm().truncate().child(label))
}

pub fn render(
    app: &mut UltraFastApp,
    _window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement {
    let palette = current_palette(app);
    let accent = rgb(palette.accent);
    let accent2 = rgb(palette.secondary_accent);
    let bg_elevated = rgb(palette.elevated);
    let bg_panel = rgb(palette.panel);
    let bg_well = rgb(palette.well);
    let bg_hover = rgb(palette.hover);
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

    let discover_heading = app.store.t("DISCOVER", "見つける");
    let studio_heading = app.store.t("STUDIO", "スタジオ");
    let library_heading = app.store.t("LIBRARY", "ライブラリ");
    let cloud_heading = "YT MUSIC CLOUD";
    let yt_heading = "YOUTUBE";

    let nav_scroll = div()
        .id("sidebar-nav-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px_2p5()
        .py_3()
        .flex()
        .flex_col()
        .gap_4()
        .map(|col| match axis {
            AppAxis::Music => col
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(section_header(discover_heading, fg_muted, None))
                        .child(nav_item(
                            "nav-music-home",
                            app.store.tr(Text::Home),
                            IconName::House,
                            music_view == MusicView::Home,
                            ControlAction::Music(MusicView::Home),
                            &palette,
                            cx,
                        ))
                        .child(nav_item(
                            "nav-music-explore",
                            app.store.tr(Text::Explore),
                            IconName::Compass,
                            music_view == MusicView::Explore,
                            ControlAction::Music(MusicView::Explore),
                            &palette,
                            cx,
                        ))
                        .child(nav_item(
                            "nav-music-discover",
                            app.store.tr(Text::Discover),
                            IconName::Sparkles,
                            music_view == MusicView::Discover,
                            ControlAction::Music(MusicView::Discover),
                            &palette,
                            cx,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(section_header(studio_heading, fg_muted, None))
                        .child(nav_item(
                            "nav-music-stage",
                            app.store.t("Lyrics Stage", "歌詞ステージ"),
                            IconName::Mic,
                            music_view == MusicView::Stage,
                            ControlAction::Music(MusicView::Stage),
                            &palette,
                            cx,
                        ))
                        .child(nav_item(
                            "nav-music-eq",
                            app.store.t("EQ Studio", "EQ スタジオ"),
                            IconName::SlidersHorizontal,
                            music_view == MusicView::Eq,
                            ControlAction::Music(MusicView::Eq),
                            &palette,
                            cx,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(section_header(library_heading, fg_muted, None))
                        .child(nav_item(
                            "nav-lib-liked",
                            app.store.tr(Text::Liked),
                            IconName::Heart,
                            music_view == MusicView::Library && lib_tab == LibraryTab::Liked,
                            ControlAction::LibraryTab(LibraryTab::Liked),
                            &palette,
                            cx,
                        ))
                        .child(nav_item(
                            "nav-lib-playlists",
                            app.store.tr(Text::Playlists),
                            IconName::ListMusic,
                            music_view == MusicView::Library && lib_tab == LibraryTab::Playlists,
                            ControlAction::LibraryTab(LibraryTab::Playlists),
                            &palette,
                            cx,
                        ))
                        .child(nav_item(
                            "nav-lib-history",
                            app.store.tr(Text::History),
                            IconName::Clock,
                            music_view == MusicView::Library && lib_tab == LibraryTab::History,
                            ControlAction::LibraryTab(LibraryTab::History),
                            &palette,
                            cx,
                        ))
                        .child(nav_item(
                            "nav-lib-stats",
                            app.store.t("Stats", "再生統計"),
                            IconName::ChartBar,
                            music_view == MusicView::Library && lib_tab == LibraryTab::Stats,
                            ControlAction::LibraryTab(LibraryTab::Stats),
                            &palette,
                            cx,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(section_header(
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
                            &palette,
                            cx,
                        ))
                        .child(nav_item(
                            "nav-cloud-playlists",
                            app.store.t("Cloud Playlists", "クラウドプレイリスト"),
                            IconName::Layers,
                            music_view == MusicView::Library
                                && lib_tab == LibraryTab::CloudPlaylists,
                            ControlAction::LibraryTab(LibraryTab::CloudPlaylists),
                            &palette,
                            cx,
                        ))
                        .child(nav_item(
                            "nav-cloud-history",
                            app.store.t("Cloud History", "クラウド再生履歴"),
                            IconName::Clock,
                            music_view == MusicView::Library && lib_tab == LibraryTab::CloudHistory,
                            ControlAction::LibraryTab(LibraryTab::CloudHistory),
                            &palette,
                            cx,
                        )),
                ),
            AppAxis::YouTube => col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(section_header(yt_heading, fg_muted, None))
                    .child(nav_item(
                        "nav-yt-home",
                        app.store.tr(Text::Home),
                        IconName::House,
                        yt_view == YtView::Home,
                        ControlAction::YouTube(YtView::Home),
                        &palette,
                        cx,
                    ))
                    .child(nav_item(
                        "nav-yt-subs",
                        app.store.tr(Text::Subscriptions),
                        IconName::Layers,
                        yt_view == YtView::Subscriptions,
                        ControlAction::YouTube(YtView::Subscriptions),
                        &palette,
                        cx,
                    ))
                    .child(nav_item(
                        "nav-yt-watch-later",
                        app.store.tr(Text::WatchLater),
                        IconName::Clock,
                        yt_view == YtView::WatchLater,
                        ControlAction::YouTube(YtView::WatchLater),
                        &palette,
                        cx,
                    ))
                    .child(nav_item(
                        "nav-yt-cinema",
                        app.store.tr(Text::Cinema),
                        IconName::Clapperboard,
                        yt_view == YtView::Cinema,
                        ControlAction::YouTube(YtView::Cinema),
                        &palette,
                        cx,
                    ))
                    .child(nav_item(
                        "nav-yt-search",
                        app.store.tr(Text::Search),
                        IconName::Search,
                        yt_view == YtView::Search,
                        ControlAction::YouTube(YtView::Search),
                        &palette,
                        cx,
                    )),
            ),
        });

    // Live telemetry computation for bottom pinned footer
    let pb = &app.store.playback;
    let is_playing = pb.status == PlaybackStatus::Playing;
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
                                    .text_color(fg_muted)
                                    .child(app.store.t("Engine", "エンジン")),
                            )
                            .child(
                                div()
                                    .text_color(fg)
                                    .font_weight(FontWeight::MEDIUM)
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
                .child(
                    div()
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
                        .child("?"),
                ),
        );

    div()
        .w(px(SIDEBAR_WIDTH))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .bg(bg_elevated)
        .border_r_1()
        .border_color(border)
        .child(nav_scroll)
        .child(telemetry_footer)
}
