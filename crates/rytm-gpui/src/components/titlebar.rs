use std::sync::{
    Arc, LazyLock,
    atomic::{AtomicU64, Ordering},
};

use gpui::{
    Anchor, Bounds, Context, Div, Hsla, InteractiveElement, IntoElement, MouseButton, ObjectFit,
    ParentElement, Pixels, Rgba, Stateful, StatefulInteractiveElement, Styled, StyledImage, Window,
    anchored, canvas, deferred, div, fill, img, linear_color_stop, linear_gradient, point,
    prelude::FluentBuilder as _, px, rgb, size,
};
use gpui_component::{ActiveTheme as _, TitleBar, tooltip::Tooltip};
use rytm_core::{AppAxis, AppConfig, GlassMode, PlaybackStatus, WaveformFxMode};

static BRAND_APP_ICON: LazyLock<Arc<gpui::Image>> = LazyLock::new(|| {
    Arc::new(gpui::Image::from_bytes(
        gpui::ImageFormat::Png,
        include_bytes!("../../../../assets/icon-256.png").to_vec(),
    ))
});

pub fn brand_app_icon() -> Arc<gpui::Image> {
    BRAND_APP_ICON.clone()
}

use crate::{
    WindowAction,
    app::{ControlAction, Overlay, UltraFastApp},
    components::SHORTCUT_CONTEXT,
    http_client::image_url,
    i18n::{Locale, Text, tr_pair},
    icons::{IconName, icon},
    state::{LibraryTab, SettingsTab, WaveformFrameSample},
    theme::{RytmThemePalette, THEME_REGISTRY, mix_accent},
};

const HAIRLINE_MIN_THICKNESS: f32 = 1.5;
const HAIRLINE_MAX_THICKNESS: f32 = 2.0;

#[inline]
fn sanitize_unit(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[inline]
fn sanitize_hsla(color: Hsla) -> Hsla {
    let h = if color.h.is_finite() {
        color.h.rem_euclid(1.0)
    } else {
        0.0
    };
    Hsla {
        h,
        s: sanitize_unit(color.s),
        l: sanitize_unit(color.l),
        a: sanitize_unit(color.a),
    }
}

#[derive(Debug, Clone, Copy)]
struct TitlebarPlaybackSignal {
    axis: AppAxis,
    playing: bool,
    has_track: bool,
    effective_fx: WaveformFxMode,
    pos_ms: u64,
    duration_ms: u64,
    anim_phase: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct TitlebarEnergyHairline {
    progress: Option<f32>,
    thickness: f32,
    bed_color: Hsla,
    tail_color: Hsla,
    head_color: Hsla,
    pulse_tip_color: Hsla,
    pulse_tip_span: f32,
    tab_pulse_color: Hsla,
}

fn resolve_energy_hairline(
    signal: TitlebarPlaybackSignal,
    frame: &WaveformFrameSample,
    palette: &RytmThemePalette,
) -> Option<TitlebarEnergyHairline> {
    if signal.axis != AppAxis::Music
        || !signal.playing
        || !signal.has_track
        || signal.effective_fx == WaveformFxMode::Off
        || frame.fx_mode == WaveformFxMode::Off
    {
        return None;
    }

    let fx_scale = match signal.effective_fx {
        WaveformFxMode::Dynamic => 1.0,
        WaveformFxMode::Subtle => 0.35,
        WaveformFxMode::Off => return None,
    };

    let energy = sanitize_unit(frame.energy);
    let beat = sanitize_unit(frame.beat_pulse);
    let drop_impact = sanitize_unit(frame.drop_impact);
    let bass = sanitize_unit(frame.bass);
    let phase = if signal.anim_phase.is_finite() {
        signal.anim_phase
    } else {
        0.0
    };

    let progress = (signal.duration_ms > 0)
        .then(|| ((signal.pos_ms as f64 / signal.duration_ms as f64).clamp(0.0, 1.0)) as f32);

    let climax_lift = if frame.is_climax { 0.20 } else { 0.0 };
    let thickness = (HAIRLINE_MIN_THICKNESS + (0.30 * beat + climax_lift) * fx_scale)
        .clamp(HAIRLINE_MIN_THICKNESS, HAIRLINE_MAX_THICKNESS);

    let warm_target = mix_accent(palette.warning, palette.danger, 0.28);
    let warm_blend = if frame.is_climax {
        let mode_warm_scale = if signal.effective_fx == WaveformFxMode::Subtle {
            0.65
        } else {
            1.0
        };
        ((0.42 + 0.16 * energy + 0.10 * beat + 0.12 * drop_impact).clamp(0.38, 0.70)
            * mode_warm_scale)
            .clamp(0.24, 0.70)
    } else {
        ((0.08 * bass + 0.16 * drop_impact) * fx_scale).clamp(0.0, 0.22)
    };

    let core_hex = mix_accent(palette.accent, warm_target, warm_blend);
    let tail_hex = if frame.is_climax {
        mix_accent(palette.accent, warm_target, warm_blend * 0.65)
    } else {
        mix_accent(palette.accent, palette.secondary_accent, 0.18)
    };
    let luminous_mix = if palette.dark { 0.32 } else { 0.14 };
    let tip_target = if frame.is_climax {
        mix_accent(warm_target, palette.foreground, luminous_mix)
    } else {
        mix_accent(palette.accent, palette.foreground, luminous_mix)
    };
    let tip_hex = mix_accent(
        core_hex,
        tip_target,
        ((0.42 + 0.36 * beat) * fx_scale).clamp(0.0, 0.82),
    );

    let ambient_breath = ((phase * 2.2).sin() * 0.5 + 0.5) * 0.04 * fx_scale;
    let base_alpha = if palette.dark { 0.36 } else { 0.42 };
    let climax_alpha_boost = if frame.is_climax { 0.09 } else { 0.0 };
    let head_alpha = (base_alpha
        + (0.34 * energy + 0.24 * beat + 0.10 * drop_impact + climax_alpha_boost) * fx_scale
        + ambient_breath)
        .clamp(0.28, 0.94);
    let tail_alpha = (head_alpha * 0.68).clamp(0.18, 0.76);
    let bed_base = if palette.dark { 0.05 } else { 0.07 };
    let bed_alpha = (bed_base
        + (0.10 * energy + 0.07 * beat + if frame.is_climax { 0.05 } else { 0.0 }) * fx_scale)
        .clamp(0.0, 0.25);
    let tip_alpha = (head_alpha + (0.12 + 0.20 * beat) * fx_scale).clamp(head_alpha, 0.98);
    let pulse_tip_span = (12.0 + (10.0 * energy + 14.0 * beat) * fx_scale).clamp(10.0, 36.0);
    let tab_alpha = (0.82 + (0.10 * energy + 0.08 * beat) * fx_scale).clamp(0.80, 1.0);

    Some(TitlebarEnergyHairline {
        progress,
        thickness,
        bed_color: sanitize_hsla(Hsla::from(rgb(core_hex)).alpha(bed_alpha)),
        tail_color: sanitize_hsla(Hsla::from(rgb(tail_hex)).alpha(tail_alpha)),
        head_color: sanitize_hsla(Hsla::from(rgb(core_hex)).alpha(head_alpha)),
        pulse_tip_color: sanitize_hsla(Hsla::from(rgb(tip_hex)).alpha(tip_alpha)),
        pulse_tip_span,
        tab_pulse_color: sanitize_hsla(Hsla::from(rgb(core_hex)).alpha(tab_alpha)),
    })
}

fn paint_ambient_energy_hairline(
    bounds: Bounds<Pixels>,
    hairline: &TitlebarEnergyHairline,
    window: &mut Window,
) {
    let w: f32 = bounds.size.width.into();
    let h: f32 = bounds.size.height.into();
    if !w.is_finite() || !h.is_finite() || w <= 2.0 || h <= 0.5 {
        return;
    }

    let bed_h = HAIRLINE_MIN_THICKNESS.min(h);
    let bed_y = bounds.origin.y + px((h - bed_h).max(0.0));
    window.paint_quad(fill(
        Bounds::new(point(bounds.origin.x, bed_y), size(px(w), px(bed_h))),
        hairline.bed_color,
    ));

    let line_h = hairline
        .thickness
        .clamp(HAIRLINE_MIN_THICKNESS, HAIRLINE_MAX_THICKNESS)
        .min(h);
    let line_y = bounds.origin.y + px((h - line_h).max(0.0));

    if let Some(progress) = hairline.progress {
        let fill_w = (w * sanitize_unit(progress)).clamp(0.0, w);
        if fill_w >= 1.0 {
            window.paint_quad(fill(
                Bounds::new(point(bounds.origin.x, line_y), size(px(fill_w), px(line_h))),
                linear_gradient(
                    90.0,
                    linear_color_stop(hairline.tail_color, 0.0),
                    linear_color_stop(hairline.head_color, 1.0),
                ),
            ));

            let tip_w = hairline.pulse_tip_span.min(fill_w);
            if tip_w >= 1.5 {
                let tip_h = HAIRLINE_MAX_THICKNESS.min(h);
                let tip_y = bounds.origin.y + px((h - tip_h).max(0.0));
                let tip_x = bounds.origin.x + px(fill_w - tip_w);
                let mut tip_fade = hairline.pulse_tip_color;
                tip_fade.a = 0.0;
                window.paint_quad(fill(
                    Bounds::new(point(tip_x, tip_y), size(px(tip_w), px(tip_h))),
                    linear_gradient(
                        90.0,
                        linear_color_stop(tip_fade, 0.0),
                        linear_color_stop(hairline.pulse_tip_color, 1.0),
                    ),
                ));
            }
        }
    } else {
        let half_w = w * 0.5;
        let mut edge_fade = hairline.tail_color;
        edge_fade.a = 0.0;
        window.paint_quad(fill(
            Bounds::new(point(bounds.origin.x, line_y), size(px(half_w), px(line_h))),
            linear_gradient(
                90.0,
                linear_color_stop(edge_fade, 0.0),
                linear_color_stop(hairline.head_color, 1.0),
            ),
        ));
        window.paint_quad(fill(
            Bounds::new(
                point(bounds.origin.x + px(half_w), line_y),
                size(px(w - half_w), px(line_h)),
            ),
            linear_gradient(
                90.0,
                linear_color_stop(hairline.head_color, 0.0),
                linear_color_stop(edge_fade, 1.0),
            ),
        ));
    }
}

fn current_palette(app: &UltraFastApp) -> RytmThemePalette {
    app.active_palette()
}

fn swallow_titlebar_drag(_: &gpui::MouseDownEvent, window: &mut Window, cx: &mut gpui::App) {
    window.prevent_default();
    cx.stop_propagation();
}

const TITLEBAR_HEIGHT: f32 = 44.0;
const THEME_POPOVER_GAP: f32 = 6.0;
const THEME_POPOVER_EDGE: f32 = 10.0;
const THEME_POPOVER_MIN_HEIGHT: f32 = 120.0;
const THEME_POPOVER_MAX_HEIGHT: f32 = 588.0;
const GLASS_PREVIEW_HEIGHT: f32 = 18.0;

pub(crate) const GLASS_CAPTION: (&str, &str) = ("Glass", "ガラス");
pub(crate) const TITLEBAR_GLASS_ID: &str = "titlebar-glass";

/// Tallest the theme popover may be to stay inside a window of
/// `viewport_height` when anchored under the titlebar. Content past it scrolls.
fn theme_popover_max_height(viewport_height: f32) -> f32 {
    let room = viewport_height - TITLEBAR_HEIGHT - THEME_POPOVER_GAP - THEME_POPOVER_EDGE;
    if room.is_finite() {
        room.clamp(THEME_POPOVER_MIN_HEIGHT, THEME_POPOVER_MAX_HEIGHT)
    } else {
        THEME_POPOVER_MAX_HEIGHT
    }
}

pub(crate) const fn glass_labels(mode: GlassMode) -> (&'static str, &'static str) {
    match mode {
        GlassMode::Off => ("Standard", "標準"),
        GlassMode::Clear => ("Clear glass", "クリアガラス"),
        GlassMode::Dark => ("Dark glass", "ダークガラス"),
    }
}

fn config_with_glass_mode(config: &AppConfig, mode: GlassMode) -> Option<AppConfig> {
    (config.glass_mode != mode).then(|| AppConfig {
        glass_mode: mode,
        ..config.clone()
    })
}

static GLASS_MODE_SEQ: AtomicU64 = AtomicU64::new(0);

/// Shows `mode` at once, then saves it with the same serialized read, patch,
/// update route as the Settings controls. Only the newest request applies its
/// saved config back, and only when the backend changed something beyond the
/// mode, so rapid clicks cannot bring an older mode back on screen and the
/// wallpaper is not reloaded for nothing. Closes the theme popover.
pub(crate) fn set_glass_mode(
    app: &mut UltraFastApp,
    mode: GlassMode,
    cx: &mut Context<UltraFastApp>,
) {
    app.store.theme_popover_open = false;
    if let Some(next_cfg) = config_with_glass_mode(&app.store.config, mode) {
        app.apply_config(next_cfg, cx);
        let seq = GLASS_MODE_SEQ
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        app.run_backend(
            move |backend| async move {
                let _guard = crate::views::settings::CONFIG_WRITE.lock().await;
                let mut config = backend.get_config().await?;
                if GLASS_MODE_SEQ.load(Ordering::Acquire) != seq {
                    return Ok(config);
                }
                config.glass_mode = mode;
                backend.update_config(config).await
            },
            move |app, saved, cx| {
                if GLASS_MODE_SEQ.load(Ordering::Acquire) == seq && app.store.config != saved {
                    app.apply_config(saved, cx);
                }
            },
            cx,
        );
    }
    cx.notify();
}

/// What the glass picker needs to draw itself.
pub(crate) struct GlassPicker<'a> {
    pub id_prefix: &'static str,
    pub current: GlassMode,
    /// Applied palette, already adjusted for the active glass mode.
    pub palette: &'a RytmThemePalette,
    /// The chosen theme without glass, which the Standard preview shows.
    pub stock: &'a RytmThemePalette,
    pub locale: Locale,
}

/// Pane colors of one picker preview: an opaque card for `Off`, translucent
/// panes for the glass modes, drawn over the same accent backdrop.
#[derive(Clone, Copy)]
struct GlassSwatch {
    top: Rgba,
    bottom: Rgba,
    edge: Rgba,
}

fn glass_swatch(mode: GlassMode, stock: &RytmThemePalette) -> GlassSwatch {
    match mode {
        GlassMode::Off => GlassSwatch {
            top: rgb(stock.panel),
            bottom: rgb(stock.panel),
            edge: rgb(stock.border_strong),
        },
        GlassMode::Clear => GlassSwatch {
            top: rgb(0xffffff).alpha(0.55),
            bottom: rgb(0xffffff).alpha(0.16),
            edge: rgb(0xffffff).alpha(0.72),
        },
        GlassMode::Dark => GlassSwatch {
            top: rgb(0x10131c).alpha(0.52),
            bottom: rgb(0x05060a).alpha(0.80),
            edge: rgb(0xffffff).alpha(0.22),
        },
    }
}

fn glass_preview(picker: &GlassPicker, mode: GlassMode) -> Div {
    let swatch = glass_swatch(mode, picker.stock);
    div()
        .relative()
        .w_full()
        .h(px(GLASS_PREVIEW_HEIGHT))
        .rounded(px(5.0))
        .bg(linear_gradient(
            120.0,
            linear_color_stop(rgb(picker.palette.accent).alpha(0.9), 0.0),
            linear_color_stop(rgb(picker.palette.secondary_accent).alpha(0.9), 1.0),
        ))
        .child(
            div()
                .absolute()
                .left(px(7.0))
                .right(px(7.0))
                .top(px(3.0))
                .bottom(px(3.0))
                .rounded(px(3.0))
                .border_1()
                .border_color(swatch.edge)
                .bg(linear_gradient(
                    180.0,
                    linear_color_stop(swatch.top, 0.0),
                    linear_color_stop(swatch.bottom, 1.0),
                )),
        )
}

fn glass_chip(
    picker: &GlassPicker,
    index: usize,
    mode: GlassMode,
    cx: &Context<UltraFastApp>,
) -> Stateful<Div> {
    let palette = picker.palette;
    let selected = mode == picker.current;
    let accent = rgb(palette.accent);
    let bg_hover = rgb(palette.hover);
    let border_strong = rgb(palette.border_strong);
    let (en, ja) = glass_labels(mode);
    div()
        .id((picker.id_prefix, index))
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_1()
        .px_2()
        .py_1p5()
        .rounded(px(palette.radius.max(4) as f32))
        .border_1()
        .border_color(if selected {
            accent
        } else {
            rgb(palette.border)
        })
        .bg(if selected {
            accent.alpha(0.14)
        } else {
            rgb(palette.panel).alpha(0.65)
        })
        .cursor_pointer()
        .hover(move |s| s.bg(bg_hover).border_color(border_strong))
        .on_click(cx.listener(move |app, _, _, cx| set_glass_mode(app, mode, cx)))
        .child(glass_preview(picker, mode))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_1()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(rgb(if selected {
                            palette.foreground
                        } else {
                            palette.secondary_text
                        }))
                        .child(tr_pair(picker.locale, en, ja)),
                )
                .when(selected, |row| {
                    row.child(icon(IconName::Check).size(px(12.0)).text_color(accent))
                }),
        )
}

/// Standard / Clear glass / Dark glass picker shared by the titlebar theme
/// popover and Settings. One click switches the mode and saves it.
pub(crate) fn glass_section(picker: &GlassPicker, cx: &Context<UltraFastApp>) -> Div {
    let palette = picker.palette;
    let (current_en, current_ja) = glass_labels(picker.current);
    div()
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.foreground))
                        .child(tr_pair(picker.locale, GLASS_CAPTION.0, GLASS_CAPTION.1)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette.muted_text))
                        .child(tr_pair(picker.locale, current_en, current_ja)),
                ),
        )
        .child(
            div().flex().gap_1p5().w_full().children(
                GlassMode::ALL
                    .into_iter()
                    .enumerate()
                    .map(|(index, mode)| glass_chip(picker, index, mode, cx)),
            ),
        )
}

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement {
    let width = f32::from(window.viewport_size().width);
    let popover_max_height = theme_popover_max_height(f32::from(window.viewport_size().height));
    let compact = width < 1024.0;
    let icon_search = width < 884.0;
    let icon_tabs = width < 736.0;
    let search_width = if icon_search {
        34.0
    } else {
        (width - 920.0).clamp(152.0, 260.0)
    };
    let palette = current_palette(app);
    let accent = rgb(palette.accent);
    let accent2 = rgb(palette.secondary_accent);
    let on_accent = rgb(palette.on_accent);
    let bg_elevated = rgb(palette.elevated);
    let bg_panel = rgb(palette.panel);
    let bg_well = rgb(palette.well);
    let bg_hover = rgb(palette.hover);
    let border = rgb(palette.border);
    let border_strong = rgb(palette.border_strong);
    let fg = rgb(palette.foreground);
    let fg_sec = rgb(palette.secondary_text);
    let fg_muted = rgb(palette.muted_text);

    let axis = app.store.axis;
    let music_view = app.store.music_view;
    let yt_view = app.store.yt_view;
    let yt_enabled = app.store.config.youtube_axis_enabled;
    let update_available = app.store.update_status.available;
    let latest_version = app.store.update_status.latest_version.clone();
    let copilot_open = app.store.copilot_open;
    let settings_open = app.store.settings_open;
    let theme_open = app.store.theme_popover_open;
    let account_open = app.store.account_popover_open;
    let locale = app.store.locale;
    let current_theme_id = app.store.config.theme.clone();
    let glass_mode = app.store.config.glass_mode;
    let tray_available = app.tray_available;

    let track_duration_ms = app
        .store
        .playback
        .current_track
        .as_ref()
        .map_or(0, |t| t.duration_ms);
    let duration_ms = if app.store.playback.duration_ms > 0 {
        app.store.playback.duration_ms
    } else {
        track_duration_ms
    };
    let hairline = resolve_energy_hairline(
        TitlebarPlaybackSignal {
            axis,
            playing: app.store.playback.status == PlaybackStatus::Playing,
            has_track: app.store.playback.current_track.is_some(),
            effective_fx: app.store.effective_waveform_fx(cx.reduce_motion()),
            pos_ms: app.store.playback_position_ms(),
            duration_ms,
            anim_phase: app.store.anim_phase,
        },
        &app.store.waveform_frame,
        &palette,
    );

    let account = app.store.account.clone();
    let avatar_url = account.avatar_url.as_deref().and_then(image_url);
    let account_initial = account
        .name
        .as_deref()
        .or(account.handle.as_deref())
        .and_then(|s| s.chars().next())
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "U".to_string());

    let search_placeholder = app.store.t(
        "Search tracks, artists, videos…",
        "曲・アーティスト・動画を検索…",
    );
    let music_label = app.store.tr(Text::Music);
    let yt_label = app.store.tr(Text::YouTube);
    let listening = app.store.ai_listening.as_ref().map(|(_, kind)| *kind);
    let copilot_label = match listening {
        Some(rytm_core::copilot::EqStatus::Preview) => app.store.t("EQ preview", "EQ 試聴中"),
        Some(rytm_core::copilot::EqStatus::Track) => app.store.t("Track EQ", "曲別 EQ"),
        _ => app.store.tr(Text::Copilot),
    };
    let update_label = if update_available {
        latest_version
            .as_deref()
            .map(|v| format!("v{}", v.trim_start_matches('v')))
            .unwrap_or_else(|| app.store.t("UPDATE", "更新あり").to_string())
    } else {
        "ALPHA".to_string()
    };
    let lang_badge = match locale {
        Locale::En => "EN",
        Locale::Ja => "JA",
    };

    let radius_sm = px(palette.radius.max(4) as f32);
    let radius_lg = px(palette.radius_large.max(8) as f32);

    // Left: Logo badge + brand + ALPHA / Update pill
    let left_zone = div()
        .flex()
        .when(width < 464.0, |el| el.hidden())
        .items_center()
        .gap_2()
        .flex_none()
        .child(
            div()
                .id("brand-logo-badge")
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                .on_click(cx.listener(|app, _, window, cx| {
                    app.dispatch(
                        ControlAction::Music(crate::state::MusicView::Home),
                        window,
                        cx,
                    );
                }))
                .child(
                    img(brand_app_icon())
                        .size(px(24.0))
                        .rounded(px(6.0))
                        .object_fit(ObjectFit::Contain),
                )
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(fg)
                        .when(width < 940.0, |el| el.hidden())
                        .child(app.store.tr(Text::App)),
                ),
        )
        .child(
            div()
                .id("titlebar-update-pill")
                .key_context(SHORTCUT_CONTEXT)
                .flex()
                .when(width < 1160.0 && !update_available, |el| el.hidden())
                .when(width < 884.0, |el| el.hidden())
                .items_center()
                .gap_1()
                .px_2()
                .h(px(20.0))
                .rounded_full()
                .cursor_pointer()
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .border_1()
                .when(update_available, |el| {
                    el.bg(accent.alpha(0.18))
                        .border_color(accent.alpha(0.65))
                        .text_color(accent)
                        .hover(|s| s.bg(accent.alpha(0.28)))
                })
                .when(!update_available, |el| {
                    el.bg(bg_panel)
                        .border_color(border)
                        .text_color(fg_muted)
                        .hover(|s| s.bg(bg_hover).text_color(fg_sec))
                })
                .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                .on_click(cx.listener(|app, _, window, cx| {
                    app.dispatch(ControlAction::SettingsTab(SettingsTab::Updates), window, cx);
                }))
                .when(update_available, |el| {
                    el.child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(accent))
                })
                .child(div().max_w(px(88.0)).truncate().child(update_label)),
        );

    // Center: Interactive Ctrl+K quick search bar + Dual-axis underlined tabs
    let center_zone = div()
        .flex()
        .items_center()
        .gap_3()
        .min_w_0()
        .child(
            div()
                .id("titlebar-quick-search")
                .key_context(SHORTCUT_CONTEXT)
                .w(px(search_width))
                .when(icon_search, |el| {
                    el.tooltip(move |window, cx| Tooltip::new(search_placeholder).build(window, cx))
                })
                .h(px(28.0))
                .px_2p5()
                .rounded(radius_sm)
                .bg(bg_well)
                .border_1()
                .border_color(border)
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .cursor_pointer()
                .hover(|s| s.bg(bg_panel).border_color(border_strong))
                .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                .on_click(cx.listener(|app, _, window, cx| {
                    app.store.close_popovers();
                    app.dispatch(ControlAction::Toggle(Overlay::Palette), window, cx);
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .min_w_0()
                        .text_color(fg_muted)
                        .child(icon(IconName::Search).size(px(13.0)))
                        .when(!icon_search, |el| {
                            el.child(
                                div()
                                    .min_w_0()
                                    .text_xs()
                                    .truncate()
                                    .child(search_placeholder),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_none()
                        .px_1p5()
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(bg_elevated)
                        .border_1()
                        .border_color(border)
                        .text_xs()
                        .text_color(fg_muted)
                        .when(search_width < 196.0, |el| el.hidden())
                        .child(crate::app::shortcut_label("Ctrl+K")),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .h(px(44.0))
                .gap_1()
                .child({
                    let active = axis == AppAxis::Music;
                    let music_tab_accent = hairline
                        .as_ref()
                        .map_or_else(|| Hsla::from(accent), |h| h.tab_pulse_color);
                    div()
                        .id("axis-tab-music")
                        .key_context(SHORTCUT_CONTEXT)
                        .relative()
                        .h_full()
                        .px_3()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(if active {
                            gpui::FontWeight::SEMIBOLD
                        } else {
                            gpui::FontWeight::MEDIUM
                        })
                        .text_color(if active { fg } else { fg_sec })
                        .hover(|s| s.text_color(fg).bg(bg_hover.alpha(0.45)))
                        .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                        .on_click(cx.listener(move |app, _, window, cx| {
                            app.dispatch(ControlAction::Music(music_view), window, cx);
                        }))
                        .child(icon(IconName::Music).size(px(13.0)).text_color(
                            if active || hairline.is_some() {
                                music_tab_accent
                            } else {
                                Hsla::from(fg_muted)
                            },
                        ))
                        .when(!icon_tabs, |el| el.child(music_label))
                        .when(icon_tabs, |el| {
                            el.tooltip(move |window, cx| {
                                Tooltip::new(music_label).build(window, cx)
                            })
                        })
                        .when(active, |el| {
                            el.child(
                                div()
                                    .absolute()
                                    .left_2()
                                    .right_2()
                                    .bottom_0()
                                    .h(px(2.0))
                                    .rounded_full()
                                    .bg(music_tab_accent),
                            )
                        })
                })
                .when(yt_enabled, |tabs| {
                    let active = axis == AppAxis::YouTube;
                    tabs.child(
                        div()
                            .id("axis-tab-youtube")
                            .key_context(SHORTCUT_CONTEXT)
                            .relative()
                            .h_full()
                            .px_3()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(if active {
                                gpui::FontWeight::SEMIBOLD
                            } else {
                                gpui::FontWeight::MEDIUM
                            })
                            .text_color(if active { fg } else { fg_sec })
                            .hover(|s| s.text_color(fg).bg(bg_hover.alpha(0.45)))
                            .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                            .on_click(cx.listener(move |app, _, window, cx| {
                                app.dispatch(ControlAction::YouTube(yt_view), window, cx);
                            }))
                            .child(
                                icon(IconName::Monitor)
                                    .size(px(13.0))
                                    .text_color(if active { accent } else { fg_muted }),
                            )
                            .when(!icon_tabs, |el| el.child(yt_label))
                            .when(icon_tabs, |el| {
                                el.tooltip(move |window, cx| {
                                    Tooltip::new(yt_label).build(window, cx)
                                })
                            })
                            .when(active, |el| {
                                el.child(
                                    div()
                                        .absolute()
                                        .left_2()
                                        .right_2()
                                        .bottom_0()
                                        .h(px(2.0))
                                        .rounded_full()
                                        .bg(accent),
                                )
                            }),
                    )
                }),
        );

    // Theme 20-swatch popover
    let theme_popover_title = app
        .store
        .t("Themes (20 Studio Palettes)", "テーマ (全20種)");
    let theme_trigger = div()
        .relative()
        .child(
            div()
                .id("titlebar-theme-btn")
                .key_context(SHORTCUT_CONTEXT)
                .h(px(28.0))
                .px_2()
                .rounded(radius_sm)
                .flex()
                .items_center()
                .gap_1p5()
                .cursor_pointer()
                .border_1()
                .border_color(if theme_open { accent } else { border })
                .bg(if theme_open {
                    accent.alpha(0.14)
                } else {
                    bg_panel.alpha(0.7)
                })
                .text_color(if theme_open { accent } else { fg_sec })
                .hover(|s| s.bg(bg_hover).text_color(fg))
                .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                .on_click(cx.listener(|app, _, _, cx| {
                    let next = !app.store.theme_popover_open;
                    app.store.close_popovers();
                    app.store.theme_popover_open = next;
                    cx.notify();
                }))
                .child(icon(IconName::Palette).size(px(13.0)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(accent))
                        .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(accent2)),
                ),
        )
        .when(theme_open, |wrap| {
            let active_id = current_theme_id.clone();
            wrap.child(
                div().absolute().top_full().right_0().child(
                    deferred(
                        anchored()
                            .anchor(Anchor::TopRight)
                            .offset(point(px(0.0), px(THEME_POPOVER_GAP)))
                            .snap_to_window_with_margin(px(THEME_POPOVER_EDGE))
                            .child(
                                div()
                                    .id("theme-swatch-popover")
                                    .occlude()
                                    .w(px(408.0))
                                    .max_h(px(popover_max_height))
                                    .overflow_y_scroll()
                                    .p_3()
                                    .rounded(radius_lg)
                                    .bg(bg_elevated)
                                    .border_1()
                                    .border_color(border_strong)
                                    .shadow_lg()
                                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                    })
                                    .on_mouse_down_out(cx.listener(|app, _, _, cx| {
                                        app.store.theme_popover_open = false;
                                        cx.notify();
                                    }))
                                    .child(
                                        glass_section(
                                            &GlassPicker {
                                                id_prefix: TITLEBAR_GLASS_ID,
                                                current: glass_mode,
                                                palette: &palette,
                                                stock: crate::theme::theme(&current_theme_id),
                                                locale,
                                            },
                                            cx,
                                        )
                                        .pb_2()
                                        .mb_2()
                                        .border_b_1()
                                        .border_color(border),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .pb_2()
                                            .mb_2()
                                            .border_b_1()
                                            .border_color(border)
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(fg)
                                                    .child(theme_popover_title),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(fg_muted)
                                                    .child(palette.name(locale)),
                                            ),
                                    )
                                    .child(div().flex().flex_wrap().gap_1p5().children(
                                        THEME_REGISTRY.iter().enumerate().map(|(idx, entry)| {
                                            let is_selected =
                                                entry.id == active_id || entry.id == palette.id;
                                            let entry_id = entry.id;
                                            let entry_name = entry.name(locale);
                                            div()
                                                .id(("theme-swatch", idx))
                                                .w(px(186.0))
                                                .px_2p5()
                                                .py_1p5()
                                                .rounded(radius_sm)
                                                .border_1()
                                                .border_color(if is_selected {
                                                    rgb(entry.accent)
                                                } else {
                                                    border
                                                })
                                                .bg(if is_selected {
                                                    rgb(entry.accent).alpha(0.14)
                                                } else {
                                                    bg_panel.alpha(0.65)
                                                })
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(bg_hover).border_color(border_strong)
                                                })
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    let mut next_cfg = app.store.config.clone();
                                                    next_cfg.theme = entry_id.to_string();
                                                    app.apply_config(next_cfg, cx);
                                                    app.store.theme_popover_open = false;
                                                    crate::views::settings::change_config(
                                                        app,
                                                        cx,
                                                        move |cfg| cfg.theme = entry_id.to_string(),
                                                    );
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
                                                                .flex()
                                                                .items_center()
                                                                .p(px(2.0))
                                                                .rounded_full()
                                                                .bg(rgb(entry.canvas))
                                                                .border_1()
                                                                .border_color(rgb(
                                                                    entry.border_strong
                                                                ))
                                                                .gap(px(2.0))
                                                                .child(
                                                                    div()
                                                                        .w(px(7.0))
                                                                        .h(px(7.0))
                                                                        .rounded_full()
                                                                        .bg(rgb(entry.accent)),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .w(px(7.0))
                                                                        .h(px(7.0))
                                                                        .rounded_full()
                                                                        .bg(rgb(
                                                                            entry.secondary_accent
                                                                        )),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .truncate()
                                                                .text_color(if is_selected {
                                                                    fg
                                                                } else {
                                                                    fg_sec
                                                                })
                                                                .child(entry_name),
                                                        ),
                                                )
                                                .when(is_selected, |cell| {
                                                    cell.child(
                                                        icon(IconName::Check)
                                                            .size(px(12.0))
                                                            .text_color(rgb(entry.accent)),
                                                    )
                                                })
                                        }),
                                    )),
                            ),
                    )
                    .with_priority(20),
                ),
            )
        });

    // Account popover
    let signed_in = account.signed_in;
    let account_name = account
        .name
        .clone()
        .or_else(|| account.handle.clone())
        .unwrap_or_else(|| app.store.t("Not signed in", "未ログイン").to_string());
    let account_sub = account
        .handle
        .clone()
        .or_else(|| account.email.clone())
        .unwrap_or_else(|| {
            app.store
                .t("Sign in to sync YT Music Cloud", "YT Music クラウドと同期")
                .to_string()
        });
    let sign_in_label = app.store.tr(Text::SignIn);
    let switch_label = app.store.tr(Text::SwitchAccount);
    let sign_out_label = app.store.t("Sign out", "サインアウト");
    let cloud_jump_heading = app.store.t("YT Music Cloud", "YT Music クラウド");
    let cloud_liked_label = app.store.t("Cloud Liked", "クラウド高評価");
    let cloud_playlists_label = app.store.t("Cloud Playlists", "クラウドプレイリスト");
    let cloud_history_label = app.store.t("Cloud History", "クラウド再生履歴");
    let premium_badge = app.store.t("PREMIUM", "PREMIUM");

    let account_trigger = div()
        .relative()
        .child(
            div()
                .id("titlebar-account-btn")
                .key_context(SHORTCUT_CONTEXT)
                .h(px(28.0))
                .px_1p5()
                .rounded_full()
                .flex()
                .items_center()
                .gap_1p5()
                .cursor_pointer()
                .border_1()
                .border_color(if account_open { accent } else { border })
                .bg(if account_open {
                    accent.alpha(0.14)
                } else {
                    bg_panel.alpha(0.7)
                })
                .hover(|s| s.bg(bg_hover))
                .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                .on_click(cx.listener(|app, _, _, cx| {
                    let next = !app.store.account_popover_open;
                    app.store.close_popovers();
                    app.store.account_popover_open = next;
                    cx.notify();
                }))
                .child(
                    div()
                        .relative()
                        .w(px(20.0))
                        .h(px(20.0))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(if signed_in { accent } else { bg_well })
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(if signed_in { on_accent } else { fg_muted })
                        .map(|el| {
                            if let Some(url) = avatar_url.clone() {
                                el.child(img(url).size_full().object_fit(ObjectFit::Cover))
                            } else if signed_in {
                                el.child(account_initial.clone())
                            } else {
                                el.child(icon(IconName::CircleUser).size(px(14.0)))
                            }
                        }),
                )
                .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(if signed_in {
                    accent2
                } else {
                    fg_muted
                })),
        )
        .when(account_open, |wrap| {
            wrap.child(
                div().absolute().top_full().right_0().child(
                    deferred(
                        anchored()
                            .anchor(Anchor::TopRight)
                            .offset(point(px(0.0), px(6.0)))
                            .snap_to_window_with_margin(px(10.0))
                            .child(
                                div()
                                    .id("account-status-popover")
                                    .occlude()
                                    .w(px(268.0))
                                    .p_3()
                                    .rounded(radius_lg)
                                    .bg(bg_elevated)
                                    .border_1()
                                    .border_color(border_strong)
                                    .shadow_lg()
                                    .flex()
                                    .flex_col()
                                    .gap_2p5()
                                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                    })
                                    .on_mouse_down_out(cx.listener(|app, _, _, cx| {
                                        app.store.account_popover_open = false;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2p5()
                                            .pb_2p5()
                                            .border_b_1()
                                            .border_color(border)
                                            .child(
                                                div()
                                                    .w(px(36.0))
                                                    .h(px(36.0))
                                                    .rounded_full()
                                                    .overflow_hidden()
                                                    .flex_none()
                                                    .bg(if signed_in { accent } else { bg_well })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(if signed_in {
                                                        on_accent
                                                    } else {
                                                        fg_muted
                                                    })
                                                    .map(|el| {
                                                        if let Some(url) = avatar_url.clone() {
                                                            el.child(
                                                                img(url)
                                                                    .size_full()
                                                                    .object_fit(ObjectFit::Cover),
                                                            )
                                                        } else if signed_in {
                                                            el.child(account_initial.clone())
                                                        } else {
                                                            el.child(
                                                                icon(IconName::CircleUser)
                                                                    .size(px(18.0)),
                                                            )
                                                        }
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .flex()
                                                    .flex_col()
                                                    .gap_0p5()
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .flex()
                                                            .items_center()
                                                            .gap_1p5()
                                                            .child(
                                                                div()
                                                                    .text_sm()
                                                                    .font_weight(
                                                                        gpui::FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(fg)
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .child(account_name.clone()),
                                                            )
                                                            .when(account.is_premium, |r| {
                                                                r.child(
                                                                    div()
                                                                        .flex_none()
                                                                        .px_1p5()
                                                                        .py(px(1.0))
                                                                        .rounded_full()
                                                                        .bg(accent.alpha(0.18))
                                                                        .text_xs()
                                                                        .text_color(accent)
                                                                        .child(premium_badge),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(fg_muted)
                                                            .min_w_0()
                                                            .truncate()
                                                            .child(account_sub.clone()),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .when(!signed_in, |col| {
                                                col.child(
                                                    div()
                                                        .id("popover-sign-in")
                                                        .px_2p5()
                                                        .py_1p5()
                                                        .rounded(radius_sm)
                                                        .bg(accent)
                                                        .text_color(on_accent)
                                                        .text_xs()
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .gap_1p5()
                                                        .cursor_pointer()
                                                        .hover(|s| s.opacity(0.9))
                                                        .on_click(cx.listener(
                                                            |app, _, window, cx| {
                                                                app.store.account_popover_open =
                                                                    false;
                                                                app.dispatch(
                                                                    ControlAction::Auth(false),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(icon(IconName::LogIn).size(px(13.0)))
                                                        .child(sign_in_label),
                                                )
                                            })
                                            .when(signed_in, |col| {
                                                col.child(
                                                    div()
                                                        .id("popover-switch-account")
                                                        .px_2p5()
                                                        .py_1p5()
                                                        .rounded(radius_sm)
                                                        .bg(bg_panel)
                                                        .border_1()
                                                        .border_color(border)
                                                        .text_color(fg)
                                                        .text_xs()
                                                        .flex()
                                                        .items_center()
                                                        .gap_2()
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(bg_hover))
                                                        .on_click(cx.listener(
                                                            |app, _, window, cx| {
                                                                app.store.account_popover_open =
                                                                    false;
                                                                app.dispatch(
                                                                    ControlAction::Auth(true),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(icon(IconName::Users).size(px(13.0)))
                                                        .child(switch_label),
                                                )
                                                .child(
                                                    div()
                                                        .id("popover-sign-out")
                                                        .px_2p5()
                                                        .py_1p5()
                                                        .rounded(radius_sm)
                                                        .text_color(rgb(palette.danger))
                                                        .text_xs()
                                                        .flex()
                                                        .items_center()
                                                        .gap_2()
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            s.bg(rgb(palette.danger).alpha(0.12))
                                                        })
                                                        .on_click(cx.listener(|app, _, _, cx| {
                                                            app.store.account_popover_open = false;
                                                            let generation =
                                                                app.store.auth_generation;
                                                            app.run_backend(
                                                                |backend| async move {
                                                                    backend.auth_sign_out().await
                                                                },
                                                                move |app, status, _| {
                                                                    if app.store.auth_generation
                                                                        == generation
                                                                    {
                                                                        app.store
                                                                            .apply_auth_change(
                                                                                status,
                                                                            );
                                                                    }
                                                                },
                                                                cx,
                                                            );
                                                            cx.notify();
                                                        }))
                                                        .child(
                                                            icon(IconName::LogOut).size(px(13.0)),
                                                        )
                                                        .child(sign_out_label),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .pt_2()
                                            .border_t_1()
                                            .border_color(border)
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(fg_muted)
                                                    .px_1()
                                                    .child(cloud_jump_heading),
                                            )
                                            .children(
                                                [
                                                    (
                                                        "cloud-jump-liked",
                                                        cloud_liked_label,
                                                        IconName::Heart,
                                                        LibraryTab::CloudLiked,
                                                    ),
                                                    (
                                                        "cloud-jump-playlists",
                                                        cloud_playlists_label,
                                                        IconName::ListMusic,
                                                        LibraryTab::CloudPlaylists,
                                                    ),
                                                    (
                                                        "cloud-jump-history",
                                                        cloud_history_label,
                                                        IconName::Clock,
                                                        LibraryTab::CloudHistory,
                                                    ),
                                                ]
                                                .into_iter()
                                                .map(|(id, label, ic, tab)| {
                                                    div()
                                                        .id(id)
                                                        .px_2()
                                                        .py_1()
                                                        .rounded(radius_sm)
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .text_xs()
                                                        .text_color(fg_sec)
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(bg_hover).text_color(fg))
                                                        .on_click(cx.listener(
                                                            move |app, _, window, cx| {
                                                                app.dispatch(
                                                                    ControlAction::LibraryTab(tab),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap_2()
                                                                .child(
                                                                    icon(ic)
                                                                        .size(px(13.0))
                                                                        .text_color(accent),
                                                                )
                                                                .child(label),
                                                        )
                                                        .child(
                                                            icon(IconName::ChevronRight)
                                                                .size(px(12.0))
                                                                .text_color(fg_muted),
                                                        )
                                                }),
                                            ),
                                    ),
                            ),
                    )
                    .with_priority(20),
                ),
            )
        });

    // Right zone: AI Copilot, Theme swatch popover, JA/EN toggle, Account, Mini-Player, Tray Hibernate, Settings
    let right_zone = div()
        .flex()
        .items_center()
        .gap_1p5()
        .flex_none()
        .child(
            div()
                .id("titlebar-copilot-btn")
                .key_context(SHORTCUT_CONTEXT)
                .h(px(28.0))
                .px_2p5()
                .rounded(radius_sm)
                .flex()
                .items_center()
                .gap_1p5()
                .cursor_pointer()
                .border_1()
                .text_xs()
                .font_weight(gpui::FontWeight::MEDIUM)
                .when(copilot_open || listening.is_some(), |el| {
                    el.bg(accent.alpha(0.18))
                        .border_color(accent)
                        .text_color(accent)
                })
                .when(!copilot_open && listening.is_none(), |el| {
                    el.bg(bg_panel.alpha(0.75))
                        .border_color(border)
                        .text_color(fg)
                        .hover(|s| s.bg(bg_hover).border_color(border_strong))
                })
                .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                .on_click(cx.listener(|app, _, window, cx| {
                    app.store.close_popovers();
                    app.dispatch(ControlAction::Toggle(Overlay::Copilot), window, cx);
                }))
                .child(
                    icon(if listening.is_some() {
                        IconName::Headphones
                    } else {
                        IconName::Bot
                    })
                    .size(px(13.0))
                    .text_color(accent),
                )
                .when(!compact, |el| el.child(copilot_label))
                .when(compact, |el| {
                    el.tooltip(move |window, cx| Tooltip::new(copilot_label).build(window, cx))
                })
                .when(width < 512.0, |el| el.hidden()),
        )
        .when(width >= 640.0, |el| el.child(theme_trigger))
        .child(
            div()
                .id("titlebar-locale-toggle")
                .key_context(SHORTCUT_CONTEXT)
                .h(px(28.0))
                .px_2()
                .rounded(radius_sm)
                .border_1()
                .border_color(border)
                .bg(bg_panel.alpha(0.7))
                .flex()
                .items_center()
                .gap_1()
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(fg_sec)
                .cursor_pointer()
                .hover(|s| s.bg(bg_hover).text_color(fg))
                .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                .on_click(cx.listener(move |app, _, _, cx| {
                    let next_locale = match locale {
                        Locale::En => "ja",
                        Locale::Ja => "en",
                    };
                    let mut next_cfg = app.store.config.clone();
                    next_cfg.locale = next_locale.to_string();
                    app.apply_config(next_cfg, cx);
                    crate::views::settings::change_config(app, cx, move |cfg| {
                        cfg.locale = next_locale.to_string();
                    });
                    cx.notify();
                }))
                .child(icon(IconName::Globe).size(px(12.0)).text_color(fg_muted))
                .when(width < 640.0, |el| el.hidden())
                .child(lang_badge),
        )
        .when(width >= 520.0, |el| el.child(account_trigger))
        .when(width >= 640.0, |el| {
            el.child(div().w(px(1.0)).h(px(16.0)).bg(border))
        })
        .child(
            div()
                .id("titlebar-mini-player")
                .key_context(SHORTCUT_CONTEXT)
                .w(px(28.0))
                .h(px(28.0))
                .rounded(radius_sm)
                .flex()
                .items_center()
                .justify_center()
                .text_color(fg_sec)
                .cursor_pointer()
                .hover(|s| s.bg(bg_hover).text_color(fg))
                .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                .on_click(cx.listener(|app, _, window, cx| {
                    app.dispatch(ControlAction::Window(WindowAction::ToggleMini), window, cx);
                }))
                .when(width < 464.0, |el| el.hidden())
                .child(icon(IconName::Minimize2).size(px(14.0))),
        )
        .child(
            div()
                .id("titlebar-tray-hibernate")
                .key_context(SHORTCUT_CONTEXT)
                .w(px(28.0))
                .h(px(28.0))
                .rounded(radius_sm)
                .flex()
                .items_center()
                .justify_center()
                .text_color(fg_sec)
                .cursor_pointer()
                .hover(|s| s.bg(bg_hover).text_color(fg))
                .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                .on_click(cx.listener(move |app, _, window, cx| {
                    let action = if tray_available {
                        WindowAction::Hide
                    } else {
                        WindowAction::Minimize
                    };
                    app.dispatch(ControlAction::Window(action), window, cx);
                }))
                .when(width < 520.0, |el| el.hidden())
                .child(icon(IconName::PanelBottomClose).size(px(14.0))),
        )
        .child(
            div()
                .id("titlebar-settings")
                .key_context(SHORTCUT_CONTEXT)
                .w(px(28.0))
                .h(px(28.0))
                .rounded(radius_sm)
                .flex()
                .items_center()
                .justify_center()
                .text_color(if settings_open { accent } else { fg_sec })
                .bg(if settings_open {
                    accent.alpha(0.16)
                } else {
                    gpui::transparent_black().into()
                })
                .cursor_pointer()
                .hover(|s| s.bg(bg_hover).text_color(fg))
                .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                .on_click(cx.listener(|app, _, window, cx| {
                    app.store.close_popovers();
                    app.dispatch(ControlAction::Toggle(Overlay::Settings), window, cx);
                }))
                .child(icon(IconName::Settings).size(px(14.0))),
        );

    div()
        .relative()
        .flex_shrink_0()
        .child(
            TitleBar::new()
                .h(px(TITLEBAR_HEIGHT))
                .bg(bg_elevated)
                .border_b_1()
                .border_color(cx.theme().border)
                .when(glass_mode.is_glass(), |bar| {
                    bar.bg(crate::glass::surface(
                        &palette,
                        glass_mode,
                        crate::glass::Surface::Chrome,
                    ))
                    .border_color(crate::glass::edge(glass_mode))
                })
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .pr_2()
                        .child(left_zone)
                        .child(center_zone)
                        .child(right_zone),
                )
                .on_close_window(cx.listener(|app, _, window, cx| {
                    app.dispatch(ControlAction::Window(WindowAction::Close), window, cx);
                })),
        )
        .when_some(hairline, |bar, hairline| {
            // Paint-only overlay with zero hitboxes so window drag and caption controls remain untouched.
            bar.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(HAIRLINE_MAX_THICKNESS))
                    .child(
                        canvas(
                            |_, _, _| {},
                            move |bounds, _, window, _| {
                                paint_ambient_energy_hairline(bounds, &hairline, window);
                            },
                        )
                        .size_full(),
                    ),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rytm_core::CustomThemeConfig;

    fn assert_valid_hsla(c: Hsla, ctx: &str) {
        assert!(
            c.h.is_finite() && (0.0..=1.0).contains(&c.h),
            "invalid h={} in {ctx}",
            c.h
        );
        assert!(
            c.s.is_finite() && (0.0..=1.0).contains(&c.s),
            "invalid s={} in {ctx}",
            c.s
        );
        assert!(
            c.l.is_finite() && (0.0..=1.0).contains(&c.l),
            "invalid l={} in {ctx}",
            c.l
        );
        assert!(
            c.a.is_finite() && (0.0..=1.0).contains(&c.a),
            "invalid a={} in {ctx}",
            c.a
        );
    }

    fn base_signal() -> TitlebarPlaybackSignal {
        TitlebarPlaybackSignal {
            axis: AppAxis::Music,
            playing: true,
            has_track: true,
            effective_fx: WaveformFxMode::Dynamic,
            pos_ms: 45_000,
            duration_ms: 180_000,
            anim_phase: 0.0,
        }
    }

    fn base_frame() -> WaveformFrameSample {
        WaveformFrameSample {
            position_ms: 45_000,
            energy: 0.35,
            bass: 0.30,
            mid: 0.35,
            high: 0.25,
            vocal: 0.30,
            beat_pulse: 0.0,
            drop_impact: 0.0,
            beat_serial: 1,
            section_kind: None,
            is_climax: false,
            next_drop_ms: None,
            has_waveform: true,
            fx_mode: WaveformFxMode::Dynamic,
        }
    }

    #[test]
    fn hairline_is_absent_when_fx_off_paused_idle_or_youtube_axis() {
        let palette = &THEME_REGISTRY[0];
        let frame = base_frame();

        let mut off_signal = base_signal();
        off_signal.effective_fx = WaveformFxMode::Off;
        assert!(resolve_energy_hairline(off_signal, &frame, palette).is_none());

        let mut off_frame = base_frame();
        off_frame.fx_mode = WaveformFxMode::Off;
        assert!(resolve_energy_hairline(base_signal(), &off_frame, palette).is_none());

        for status in [
            PlaybackStatus::Paused,
            PlaybackStatus::Stopped,
            PlaybackStatus::Loading,
            PlaybackStatus::Error("err".into()),
        ] {
            let mut sig = base_signal();
            sig.playing = status == PlaybackStatus::Playing;
            assert!(resolve_energy_hairline(sig, &frame, palette).is_none());
        }

        let mut no_track = base_signal();
        no_track.has_track = false;
        assert!(resolve_energy_hairline(no_track, &frame, palette).is_none());

        let mut yt_axis = base_signal();
        yt_axis.axis = AppAxis::YouTube;
        assert!(resolve_energy_hairline(yt_axis, &frame, palette).is_none());
    }

    #[test]
    fn hairline_reflects_progress_breathes_with_energy_and_beat_and_warms_on_climax() {
        let palette = &THEME_REGISTRY[0];
        let sig = base_signal();

        let mut quiet = base_frame();
        quiet.energy = 0.10;
        quiet.beat_pulse = 0.0;

        let mut loud = quiet;
        loud.energy = 0.85;

        let mut pulsing = loud;
        pulsing.beat_pulse = 0.90;

        let mut climax = loud;
        climax.is_climax = true;

        let h_quiet = resolve_energy_hairline(sig, &quiet, palette).expect("active hairline");
        let h_loud = resolve_energy_hairline(sig, &loud, palette).expect("active hairline");
        let h_pulse = resolve_energy_hairline(sig, &pulsing, palette).expect("active hairline");
        let h_climax = resolve_energy_hairline(sig, &climax, palette).expect("active hairline");

        assert!((h_quiet.progress.expect("known duration") - 0.25).abs() < 1e-5);
        assert!(h_loud.head_color.a > h_quiet.head_color.a);
        assert!(h_pulse.head_color.a > h_loud.head_color.a);
        assert!(h_pulse.pulse_tip_span > h_loud.pulse_tip_span);
        assert!(h_pulse.thickness > h_loud.thickness);
        assert!(h_climax.head_color.a > h_loud.head_color.a);
        assert_ne!(
            (
                h_climax.head_color.h,
                h_climax.head_color.s,
                h_climax.head_color.l
            ),
            (
                h_loud.head_color.h,
                h_loud.head_color.s,
                h_loud.head_color.l
            )
        );

        let mut subtle_sig = sig;
        subtle_sig.effective_fx = WaveformFxMode::Subtle;
        let mut subtle_frame = pulsing;
        subtle_frame.fx_mode = WaveformFxMode::Subtle;
        let h_subtle =
            resolve_energy_hairline(subtle_sig, &subtle_frame, palette).expect("subtle hairline");
        assert!(h_subtle.head_color.a < h_pulse.head_color.a);
    }

    #[test]
    fn hairline_outputs_stay_finite_and_bounded_across_all_themes_and_edge_floats() {
        let edge_frames = [
            WaveformFrameSample {
                energy: f32::NAN,
                bass: f32::INFINITY,
                beat_pulse: f32::NEG_INFINITY,
                drop_impact: f32::NAN,
                fx_mode: WaveformFxMode::Dynamic,
                ..Default::default()
            },
            WaveformFrameSample {
                energy: 5.0,
                bass: -2.0,
                beat_pulse: 3.0,
                drop_impact: 4.0,
                is_climax: true,
                fx_mode: WaveformFxMode::Dynamic,
                ..Default::default()
            },
        ];

        for palette in THEME_REGISTRY {
            for frame in &edge_frames {
                for &(pos_ms, duration_ms, phase) in &[
                    (0_u64, 0_u64, f32::NAN),
                    (500_000, 100_000, f32::INFINITY),
                    (30_000, 120_000, -12.5),
                ] {
                    let sig = TitlebarPlaybackSignal {
                        pos_ms,
                        duration_ms,
                        anim_phase: phase,
                        ..base_signal()
                    };
                    let h = resolve_energy_hairline(sig, frame, palette).expect("active hairline");
                    assert!(
                        (HAIRLINE_MIN_THICKNESS..=HAIRLINE_MAX_THICKNESS).contains(&h.thickness),
                        "thickness out of range: {}",
                        h.thickness
                    );
                    if duration_ms == 0 {
                        assert!(h.progress.is_none());
                    } else {
                        let p = h.progress.expect("bounded progress");
                        assert!(p.is_finite() && (0.0..=1.0).contains(&p));
                    }
                    assert!(
                        h.pulse_tip_span.is_finite() && (10.0..=36.0).contains(&h.pulse_tip_span)
                    );
                    assert_valid_hsla(h.bed_color, palette.id);
                    assert_valid_hsla(h.tail_color, palette.id);
                    assert_valid_hsla(h.head_color, palette.id);
                    assert_valid_hsla(h.pulse_tip_color, palette.id);
                    assert_valid_hsla(h.tab_pulse_color, palette.id);
                }
            }
        }
    }

    #[test]
    fn glass_labels_use_the_requested_names_in_both_languages() {
        assert_eq!(glass_labels(GlassMode::Off), ("Standard", "標準"));
        assert_eq!(
            glass_labels(GlassMode::Clear),
            ("Clear glass", "クリアガラス")
        );
        assert_eq!(
            glass_labels(GlassMode::Dark),
            ("Dark glass", "ダークガラス")
        );
        assert_eq!(GLASS_CAPTION, ("Glass", "ガラス"));
    }

    #[test]
    fn choosing_glass_keeps_theme_and_custom_theme_and_is_reversible() {
        let base = AppConfig {
            theme: "kyoto-washi".to_string(),
            custom_theme: CustomThemeConfig {
                enabled: true,
                accent_hex: Some("#ff8800".to_string()),
                ..CustomThemeConfig::default()
            },
            ..AppConfig::default()
        };

        assert!(config_with_glass_mode(&base, GlassMode::Off).is_none());
        for mode in [GlassMode::Clear, GlassMode::Dark] {
            let glass = config_with_glass_mode(&base, mode).expect("mode change");
            assert_eq!(glass.glass_mode, mode);
            assert_eq!(glass.theme, base.theme);
            assert_eq!(glass.custom_theme, base.custom_theme);
            assert!(config_with_glass_mode(&glass, mode).is_none());

            let restored =
                config_with_glass_mode(&glass, GlassMode::Off).expect("back to standard");
            assert_eq!(restored, base);
        }
    }

    #[test]
    fn glass_swatches_separate_the_modes_in_every_theme() {
        let luma = |c: Rgba| 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
        for palette in THEME_REGISTRY {
            let standard = glass_swatch(GlassMode::Off, palette);
            let clear = glass_swatch(GlassMode::Clear, palette);
            let dark = glass_swatch(GlassMode::Dark, palette);

            assert_eq!(standard.top.a, 1.0, "{}", palette.id);
            assert_eq!(standard.bottom.a, 1.0, "{}", palette.id);
            for pane in [clear.top, clear.bottom, dark.top, dark.bottom] {
                assert!(pane.a > 0.0 && pane.a < 1.0, "{}", palette.id);
            }
            assert!(luma(dark.top) < luma(clear.top), "{}", palette.id);
            assert!(luma(dark.bottom) < luma(clear.bottom), "{}", palette.id);
        }
    }

    #[test]
    fn theme_popover_height_follows_small_windows_and_keeps_every_palette_reachable() {
        assert_eq!(theme_popover_max_height(820.0), THEME_POPOVER_MAX_HEIGHT);
        assert_eq!(theme_popover_max_height(f32::NAN), THEME_POPOVER_MAX_HEIGHT);
        assert_eq!(theme_popover_max_height(112.0), THEME_POPOVER_MIN_HEIGHT);

        let chrome = TITLEBAR_HEIGHT + THEME_POPOVER_GAP + THEME_POPOVER_EDGE;
        for viewport in [200.0, 300.0, 400.0, 480.0, 560.0, 640.0] {
            let height = theme_popover_max_height(viewport);
            assert!(height >= THEME_POPOVER_MIN_HEIGHT, "{viewport}");
            assert!(chrome + height <= viewport, "popover overflows {viewport}");
        }
        assert!(theme_popover_max_height(400.0) < theme_popover_max_height(560.0));
    }
}
