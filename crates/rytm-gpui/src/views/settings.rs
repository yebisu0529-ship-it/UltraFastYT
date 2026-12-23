use gpui::prelude::FluentBuilder as _;
use std::time::Duration;

use futures::future::{Either, select};
use gpui::{
    AppContext, Context, Div, ElementId, InteractiveElement, IntoElement, ParentElement,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div, px, rgb,
};
use gpui_component::{
    ActiveTheme, Disableable, Selectable, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    switch::Switch,
};
use rytm_core::{AppConfig, SHEETSAGE_LICENSE_LABEL, SheetSageStatus, WaveformFxMode};

use crate::{
    app::{ControlAction, UltraFastApp},
    components::{
        page::{Bars, space},
        parts::{CONTROL, ROW, bare_segment, chip, corners, pressable, segment, segments},
        titlebar::{GlassPicker, glass_section},
    },
    i18n::{Locale, Text, tr_pair},
    icons::{IconName, icon},
    state::{MusicView, SettingsTab},
    theme::{RytmThemePalette, THEME_REGISTRY},
};

const APPEARANCE_TITLE: (&str, &str) = ("Appearance", "外観");
const THEMES_CAPTION: (&str, &str) = ("Themes", "テーマ");
const SETTINGS_GLASS_ID: &str = "settings-glass";
const NAV_WIDTH: f32 = 232.0;
const NAV_ROW: f32 = 36.0;
const HEADING_LINE: f32 = 24.0;
const BORDER: f32 = 1.0;
/// One of the values in a [`segments`] box, which has an edge and some air around it.
const VALUE: f32 = CONTROL - 6.0;
const THEME_MIN_WIDTH: f32 = 132.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct SettingsLayout {
    width: f32,
    height: f32,
    stacked: bool,
    /// Between the border of the dialog and its name, the glyphs of its parts and the settings.
    edge: f32,
    content_width: f32,
}

impl SettingsLayout {
    fn new(viewport_width: f32, room: f32) -> Self {
        let width = (viewport_width - 2.0 * space::XXL).min(1040.0).max(0.0);
        let stacked = viewport_width < 640.0;
        let (nav, edge) = if stacked {
            (0.0, space::L)
        } else {
            (NAV_WIDTH, space::XL)
        };
        Self {
            width,
            height: room.min(760.0),
            stacked,
            edge,
            content_width: (width - 2.0 * BORDER - nav - 2.0 * edge).max(0.0),
        }
    }

    fn in_window(app: &UltraFastApp, window: &Window) -> Self {
        let viewport = window.viewport_size();
        let room = Bars::around(&app.store, viewport).room(viewport.height.into());
        Self::new(viewport.width.into(), room)
    }

    fn theme_grid(&self) -> (usize, f32) {
        let columns = ((self.content_width + space::S) / (THEME_MIN_WIDTH + space::S))
            .floor()
            .clamp(1.0, 6.0) as usize;
        let width = ((self.content_width + space::S) / columns as f32 - space::S)
            .floor()
            .max(0.0);
        (columns, width)
    }
}

pub(super) const WAVEFORM_FX_OPTIONS: [(WaveformFxMode, &str, &str, &str); 3] = [
    (
        WaveformFxMode::Dynamic,
        "settings-waveform-fx-dynamic",
        "Dynamic",
        "ダイナミック",
    ),
    (
        WaveformFxMode::Subtle,
        "settings-waveform-fx-subtle",
        "Subtle",
        "さりげなく",
    ),
    (
        WaveformFxMode::Off,
        "settings-waveform-fx-off",
        "Off",
        "オフ",
    ),
];

const IDLE_UNLOAD_OPTIONS: [(u32, &str, &str, &str); 3] = [
    (0, "labs-sheetsage-idle-off", "Off", "オフ"),
    (300, "labs-sheetsage-idle-5", "5 min", "5 分"),
    (900, "labs-sheetsage-idle-15", "15 min", "15 分"),
];

pub(super) const WAVEFORM_FX_REDUCE_MOTION_NOTE: (&str, &str) = (
    "Particles around the cover follow the music. Reduce Motion hides them and keeps the waveform still.",
    "音に合わせて光の粒が広がります。OS で動きを減らす設定なら、静止波形だけになります。",
);

pub(super) const fn waveform_fx_mode_labels(mode: WaveformFxMode) -> (&'static str, &'static str) {
    match mode {
        WaveformFxMode::Dynamic => ("Dynamic", "ダイナミック"),
        WaveformFxMode::Subtle => ("Subtle", "さりげなく"),
        WaveformFxMode::Off => ("Off", "オフ"),
    }
}

type AppCx<'a> = Context<'a, UltraFastApp>;

pub(crate) static CONFIG_WRITE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub async fn activate_local_wallpaper(
    backend: &dyn rytm_server::RytmBackend,
) -> rytm_server::BackendResult<AppConfig> {
    let _guard = CONFIG_WRITE.lock().await;
    let mut config = backend.get_config().await?;
    config.custom_theme.enabled = true;
    config.custom_theme.wallpaper_source = Some("local".into());
    backend.update_config(config).await
}

pub(crate) fn change_config(
    app: &UltraFastApp,
    cx: &mut AppCx<'_>,
    patch: impl FnOnce(&mut AppConfig) + Send + 'static,
) {
    app.run_backend(
        move |backend| async move {
            let _guard = CONFIG_WRITE.lock().await;
            let mut config = backend.get_config().await?;
            let previous_cache_size = config.cache_max_mb;
            patch(&mut config);
            let config = backend.update_config(config).await?;
            let summary = if previous_cache_size != config.cache_max_mb {
                backend.cache_summary().await.ok()
            } else {
                None
            };
            Ok((config, summary))
        },
        |app, (config, summary), cx| {
            if config.hide_shorts != app.store.config.hide_shorts {
                app.store.cinema_hide_shorts = config.hide_shorts;
            }
            if config.video_preferred_quality != app.store.config.video_preferred_quality {
                app.store
                    .cinema_quality
                    .clone_from(&config.video_preferred_quality);
            }
            app.apply_config(config, cx);
            if let Some(summary) = summary {
                app.store.cache_summary = Some(summary);
            }
        },
        cx,
    );
}

pub(super) fn row_padding(app: &UltraFastApp) -> gpui::Pixels {
    px(match app.store.config.ui_density.as_str() {
        "compact" => 5.,
        "comfortable" => 12.,
        _ => 8.,
    })
}

pub(super) fn panel_surface(app: &UltraFastApp, cx: &AppCx<'_>) -> gpui::Hsla {
    let custom = &app.store.config.custom_theme;
    let opacity = if custom.enabled {
        crate::app::finite_clamped_alpha(
            custom.surface_alpha,
            0.35,
            1.,
            rytm_core::CustomThemeConfig::default().surface_alpha,
        )
    } else {
        1.
    };
    cx.theme().popover.opacity(opacity)
}

pub(super) fn scrim(id: &'static str, cx: &AppCx<'_>) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .occlude()
        .bg(gpui::black().opacity(if cx.theme().mode.is_dark() { 0.6 } else { 0.4 }))
        .on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(|app, _, window, cx| {
                app.dispatch(ControlAction::CloseOverlay, window, cx);
            }),
        )
}

pub(super) fn close_button(id: &'static str, app: &UltraFastApp, cx: &AppCx<'_>) -> Button {
    let close = app.store.t("Close", "閉じる");
    Button::new(id)
        .ghost()
        .size(px(CONTROL))
        .px_0()
        .child(icon(IconName::X).size(px(18.0)))
        .accessibility_label(close)
        .tooltip(close)
        .on_click(
            cx.listener(|app, _, window, cx| app.dispatch(ControlAction::CloseOverlay, window, cx)),
        )
}

pub(super) fn group(title: &'static str, body: impl IntoElement, cx: &AppCx<'_>) -> Div {
    group_with(title, None::<Button>, body, cx)
}

/// A [`group`] with something to press at the end of its heading.
fn group_with(
    title: &'static str,
    action: Option<impl IntoElement>,
    body: impl IntoElement,
    cx: &AppCx<'_>,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(space::M))
        .child(
            div()
                .h(px(HEADING_LINE))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::M))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_base()
                        .line_height(px(HEADING_LINE))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(cx.theme().foreground)
                        .child(title),
                )
                .children(action),
        )
        .child(body)
}

/// Settings under each other. Each keeps some air inside, which the list takes back at its two
/// ends, so that it starts right under its heading.
fn list() -> Div {
    div().my(px(-space::S)).flex().flex_col()
}

/// A button beside a setting, as high as the other controls there.
pub(super) fn act(id: impl Into<ElementId>) -> Button {
    Button::new(id).xsmall().h(px(CONTROL)).px(px(space::M))
}

pub(super) fn property(label: &'static str, control: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(label)
        .child(control)
}

/// What a setting is and does at the left, and how to change it at the right. In a narrow dialog
/// the control goes under the words.
fn setting(
    label: impl Into<SharedString>,
    explanation: impl Into<SharedString>,
    control: impl IntoElement,
    cx: &AppCx<'_>,
) -> Div {
    noted_setting(label, explanation, None, control, cx)
}

/// A [`setting`] with one more line for what the listener should know right now.
fn noted_setting(
    label: impl Into<SharedString>,
    explanation: impl Into<SharedString>,
    note: Option<SharedString>,
    control: impl IntoElement,
    cx: &AppCx<'_>,
) -> Div {
    let line = || div().text_xs().line_height(px(space::L));
    div()
        .w_full()
        .min_h(px(ROW))
        .py(px(space::S))
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_x(px(space::XL))
        .gap_y(px(space::S))
        .child(
            div()
                .flex_1()
                .min_w(px(200.0))
                .flex()
                .flex_col()
                .gap(px(space::HAIR))
                .child(
                    div()
                        .text_sm()
                        .line_height(px(20.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(label.into()),
                )
                .child(
                    line()
                        .text_color(cx.theme().muted_foreground)
                        .child(explanation.into()),
                )
                .children(note.map(|note| line().child(note))),
        )
        .child(
            div()
                .max_w_full()
                .flex_none()
                .flex()
                .justify_end()
                .child(control),
        )
}

/// What a setting says when there is nothing to change.
fn fact(value: impl Into<SharedString>) -> Div {
    div()
        .max_w(px(360.0))
        .truncate()
        .text_sm()
        .child(value.into())
}

fn switch(id: &'static str, label: &'static str, on: bool) -> Switch {
    Switch::new(id).checked(on).accessibility_label(label)
}

fn toggle(
    id: &'static str,
    label: &'static str,
    explanation: &'static str,
    on: bool,
    cx: &AppCx<'_>,
    change: impl Fn(&mut AppConfig) + Copy + Send + 'static,
) -> Div {
    setting(
        label,
        explanation,
        switch(id, label, on)
            .on_change(cx.listener(move |app, _: &bool, _, cx| change_config(app, cx, change))),
        cx,
    )
}

/// Holds [`value`]s of which one is always chosen. They take a second line where one is too
/// short.
fn values(palette: &RytmThemePalette) -> Div {
    segments(palette).h_auto().flex_wrap().max_w_full()
}

fn value(
    id: impl Into<ElementId>,
    title: &'static str,
    chosen: bool,
    palette: &RytmThemePalette,
) -> Stateful<Div> {
    pressable(
        segment(id, title, chosen, palette).h(px(VALUE)),
        title,
        palette,
    )
    .aria_selected(chosen)
}

fn choices(
    id: &'static str,
    label: &'static str,
    explanation: &'static str,
    current: &str,
    options: &[(&'static str, &'static str)],
    app: &UltraFastApp,
    cx: &AppCx<'_>,
    set: fn(&mut AppConfig, &'static str),
) -> Div {
    let palette = app.active_palette();
    setting(
        label,
        explanation,
        values(&palette).children(options.iter().map(|&(option, title)| {
            value(format!("{id}-{option}"), title, current == option, &palette).on_click(
                cx.listener(move |app, _, _, cx| {
                    change_config(app, cx, move |config| set(config, option))
                }),
            )
        })),
        cx,
    )
}

fn waveform_fx_control(app: &UltraFastApp, cx: &AppCx<'_>) -> Div {
    let current = app.store.config.waveform_fx_mode;
    let (note_en, note_ja) = WAVEFORM_FX_REDUCE_MOTION_NOTE;
    let palette = app.active_palette();
    setting(
        app.store.t("Waveform & particles", "波形と粒子"),
        app.store.t(note_en, note_ja),
        values(&palette).children(WAVEFORM_FX_OPTIONS.iter().map(|&(mode, id, en, ja)| {
            value(id, app.store.t(en, ja), current == mode, &palette)
                .on_click(cx.listener(move |app, _, _, cx| app.set_waveform_fx_mode(mode, cx)))
        })),
        cx,
    )
}

fn stepper(
    id: &'static str,
    label: &'static str,
    explanation: &'static str,
    amount: String,
    app: &UltraFastApp,
    cx: &AppCx<'_>,
    can_decrease: bool,
    can_increase: bool,
    change: impl Fn(&mut AppConfig, i64) + Copy + Send + 'static,
) -> Div {
    let palette = app.active_palette();
    let step = |glyph: IconName, end: &str, name: &'static str, possible: bool, by: i64| {
        let button = bare_segment(format!("{id}-{end}"), false, &palette)
            .size(px(VALUE))
            .px_0()
            .justify_center()
            .child(icon(glyph).size(px(14.0)));
        if possible {
            pressable(button, name, &palette).on_click(cx.listener(move |app, _, _, cx| {
                change_config(app, cx, move |config| change(config, by))
            }))
        } else {
            button.opacity(0.35).cursor_default()
        }
    };
    setting(
        label,
        explanation,
        segments(&palette)
            .child(step(
                IconName::Minus,
                "minus",
                app.store.t("Less", "下げる"),
                can_decrease,
                -1,
            ))
            .child(
                div()
                    .min_w(px(72.0))
                    .text_center()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(amount),
            )
            .child(step(
                IconName::Plus,
                "plus",
                app.store.t("More", "上げる"),
                can_increase,
                1,
            )),
        cx,
    )
}

fn wallpaper_source(app: &mut UltraFastApp, url: &str, cx: &mut AppCx<'_>) {
    let Some(url) = crate::http_client::image_url(url.trim()) else {
        app.store.toast(
            "error",
            app.store.t(
                "Enter a valid HTTP or HTTPS image URL.",
                "有効な HTTP または HTTPS の画像 URL を入力してください。",
            ),
        );
        cx.notify();
        return;
    };
    change_config(app, cx, move |config| {
        config.custom_theme.enabled = true;
        config.custom_theme.wallpaper_source = Some(url);
    });
}

fn wallpaper_picker(cx: &mut AppCx<'_>) {
    let selection = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: None,
    });
    let invalid = cx.entity().downgrade();
    cx.spawn(async move |_, cx| {
        let selection = selection.await;
        let _ = invalid.update(cx, |app, cx| {
            match selection {
                Ok(Ok(Some(paths))) => {
                    let is_wallpaper = paths
                        .first()
                        .and_then(|p| p.extension())
                        .and_then(|v| v.to_str())
                        .is_some_and(|extension| {
                            matches!(
                                extension.to_ascii_lowercase().as_str(),
                                "png" | "jpeg" | "jpg" | "gif" | "webp"
                            )
                        });
                    if is_wallpaper {
                        app.drop_files(paths);
                    } else {
                        app.store.toast(
                            "error",
                            app.store.t(
                                "Choose a PNG, JPEG, GIF, or WebP image.",
                                "PNG、JPEG、GIF、WebP の画像を選択してください。",
                            ),
                        );
                    }
                }
                Ok(Ok(None)) => return,
                Ok(Err(error)) => app.store.toast("error", error.to_string()),
                Err(error) => app.store.toast("error", error.to_string()),
            }
            cx.notify();
        });
    })
    .detach();
}

fn general(app: &mut UltraFastApp, window: &mut Window, cx: &mut AppCx<'_>) -> Div {
    let (_, theme_width) = SettingsLayout::in_window(app, window).theme_grid();
    let wallpaper = if let Some(wallpaper) = &app.store.wallpaper_url_input {
        wallpaper.clone()
    } else {
        let source = app
            .store
            .config
            .custom_theme
            .wallpaper_source
            .as_deref()
            .filter(|source| *source != "local")
            .unwrap_or("");
        let wallpaper = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://")
                .default_value(source.to_owned())
        });
        cx.subscribe_in(&wallpaper, window, |app, input, event, _, cx| {
            let input = input.read(cx);
            if matches!(event, InputEvent::PressEnter { .. }) && !input.is_composing() {
                wallpaper_source(app, &input.value(), cx);
            }
        })
        .detach();
        app.store.wallpaper_url_input = Some(wallpaper.clone());
        wallpaper
    };
    let apply = wallpaper.clone();
    let clear = wallpaper.clone();
    let locale = app.store.locale;
    let current = crate::theme::theme(&app.store.config.theme);
    let themes =
        div()
            .flex()
            .flex_wrap()
            .gap(px(space::S))
            .children(THEME_REGISTRY.iter().enumerate().map(|(index, theme)| {
                let name = theme.name(locale);
                let id = theme.id;
                let selected = current.id == id;
                div()
                    .id(("theme-swatch", index))
                    .w(px(theme_width))
                    .min_h(px(56.0))
                    .px(px(space::S))
                    .py(px(space::S))
                    .rounded_md()
                    .cursor_pointer()
                    .bg(rgb(theme.elevated))
                    .text_color(rgb(theme.foreground))
                    .border_1()
                    .border_color(rgb(if selected { theme.accent } else { theme.border }))
                    .hover(|view| view.border_color(rgb(theme.accent)))
                    .child(
                        div().flex().gap_1().pb_2().children(
                            [
                                theme.canvas,
                                theme.panel,
                                theme.accent,
                                theme.secondary_accent,
                            ]
                            .map(|color| div().flex_1().h(px(12.)).rounded_sm().bg(rgb(color))),
                        ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(space::XS))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .line_height(px(space::L))
                                    .line_clamp(2)
                                    .child(name),
                            )
                            .when(selected, |line| {
                                line.child(
                                    icon(IconName::Check)
                                        .size(px(space::L))
                                        .flex_none()
                                        .text_color(rgb(theme.accent)),
                                )
                            }),
                    )
                    .on_click(cx.listener(move |app, _, _, cx| {
                        change_config(app, cx, move |config| config.theme = id.into())
                    }))
            }));
    let appearance = div()
        .flex()
        .flex_col()
        .gap_3()
        .child(div().w_full().child(glass_section(
            &GlassPicker {
                id_prefix: SETTINGS_GLASS_ID,
                current: app.store.config.glass_mode,
                palette: &app.active_palette(),
                stock: current,
                locale,
            },
            cx,
        )))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(app.store.t(THEMES_CAPTION.0, THEMES_CAPTION.1)),
                )
                .child(themes),
        );
    let custom = &app.store.config.custom_theme;
    let wallpaper_controls = list()
        .child(toggle(
            "custom-theme",
            app.store
                .t("Enable custom theme", "カスタムテーマを有効にする"),
            app.store.t(
                "Use your own wallpaper and surface opacity.",
                "壁紙とパネルの不透明度をカスタマイズします。",
            ),
            custom.enabled,
            cx,
            |config| config.custom_theme.enabled = !config.custom_theme.enabled,
        ))
        .child(setting(
            app.store
                .t("Wallpaper from this PC", "この PC の画像を壁紙にする"),
            app.store.t(
                "PNG, JPEG, GIF or WebP. You can also drop an image on the window.",
                "PNG、JPEG、GIF、WebP が使えます。ウィンドウに画像をドロップしても設定できます。",
            ),
            div()
                .flex()
                .flex_wrap()
                .gap(px(space::S))
                .child(
                    act("wallpaper-clear")
                        .ghost()
                        .label(app.store.t("Clear wallpaper", "壁紙を消去"))
                        .on_click(cx.listener(move |app, _, window, cx| {
                            clear.update(cx, |input, cx| input.set_value("", window, cx));
                            app.run_backend(
                                |backend| async move {
                                    let _guard = CONFIG_WRITE.lock().await;
                                    backend.delete_wallpaper().await?;
                                    let mut config = backend.get_config().await?;
                                    config.custom_theme.wallpaper_source = None;
                                    backend.update_config(config).await
                                },
                                |app, config, cx| app.apply_config(config, cx),
                                cx,
                            );
                        })),
                )
                .child(
                    act("wallpaper-picker")
                        .label(app.store.t("Choose image…", "画像を選択…"))
                        .on_click(cx.listener(|_, _, _, cx| wallpaper_picker(cx))),
                ),
            cx,
        ))
        .child(setting(
            app.store
                .t("Wallpaper from the web", "Web の画像を壁紙にする"),
            app.store.t(
                "The address of an image, with HTTP or HTTPS.",
                "HTTP または HTTPS の画像の URL を入れます。",
            ),
            div()
                .flex()
                .items_center()
                .gap(px(space::S))
                .child(
                    div().w(px(240.0)).child(
                        Input::new(&wallpaper)
                            .aria_label(app.store.t("Wallpaper image URL", "壁紙画像の URL")),
                    ),
                )
                .child(
                    act("wallpaper-apply")
                        .label(app.store.t("Apply URL", "URL を適用"))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            let value = apply.read(cx).value();
                            wallpaper_source(app, &value, cx);
                        })),
                ),
            cx,
        ))
        .child(stepper(
            "wallpaper-alpha",
            app.store.t("Wallpaper opacity", "壁紙の不透明度"),
            app.store.t(
                "Set how strongly the wallpaper shows through.",
                "壁紙の見え方を調整します。",
            ),
            format!("{:.0}%", custom.wallpaper_alpha * 100.),
            app,
            cx,
            custom.wallpaper_alpha > 0.,
            custom.wallpaper_alpha < 1.,
            |config, step| {
                config.custom_theme.wallpaper_alpha =
                    (config.custom_theme.wallpaper_alpha + step as f32 * 0.05).clamp(0., 1.)
            },
        ))
        .child(stepper(
            "wallpaper-surface",
            app.store.t("Panel opacity", "パネルの不透明度"),
            app.store.t(
                "Set the opacity of dialogs and panes.",
                "ダイアログとパネルの不透明度を設定します。",
            ),
            format!("{:.0}%", custom.surface_alpha * 100.),
            app,
            cx,
            custom.surface_alpha > 0.35,
            custom.surface_alpha < 1.,
            |config, step| {
                config.custom_theme.surface_alpha =
                    (config.custom_theme.surface_alpha + step as f32 * 0.05).clamp(0.35, 1.)
            },
        ));
    div()
        .flex()
        .flex_col()
        .gap(px(space::XXL))
        .child(group(
            app.store.t(APPEARANCE_TITLE.0, APPEARANCE_TITLE.1),
            appearance,
            cx,
        ))
        .child(group(
            app.store.t("Interface", "インターフェース"),
            list()
                .child(choices(
                    "settings-locale",
                    app.store.t("Language", "言語"),
                    app.store.t(
                        "Choose the language used by the interface.",
                        "画面の表示言語を選びます。",
                    ),
                    &app.store.config.locale,
                    &[
                        ("auto", app.store.t("System", "システム設定")),
                        ("ja", "日本語"),
                        ("en", "English"),
                    ],
                    app,
                    cx,
                    |config, value| config.locale = value.into(),
                ))
                .child(choices(
                    "settings-density",
                    app.store.t("UI density", "表示密度"),
                    app.store.t(
                        "Change the space around controls and lists.",
                        "操作とリストの間隔を調整します。",
                    ),
                    &app.store.config.ui_density,
                    &[
                        ("compact", app.store.t("Compact", "コンパクト")),
                        ("standard", app.store.t("Standard", "標準")),
                        ("comfortable", app.store.t("Comfortable", "ゆったり")),
                    ],
                    app,
                    cx,
                    |config, value| config.ui_density = value.into(),
                ))
                .child(waveform_fx_control(app, cx)),
            cx,
        ))
        .child(group(
            app.store
                .t("Custom theme & wallpaper", "カスタムテーマと壁紙"),
            wallpaper_controls,
            cx,
        ))
}

fn account(app: &UltraFastApp, cx: &AppCx<'_>) -> Div {
    let account = &app.store.account;
    let signed_in = account.signed_in;
    let identity = account.name.clone().unwrap_or_else(|| {
        if signed_in {
            app.store.t("Signed in", "ログイン済み")
        } else {
            app.store.t("Signed out", "未ログイン")
        }
        .to_owned()
    });
    let about = if signed_in {
        [
            account.handle.clone(),
            account
                .is_premium
                .then(|| app.store.t("Premium member", "Premium 会員").to_owned()),
            (!account.auth_source.is_empty()).then(|| {
                let source = app.store.t("Signed in with", "認証元");
                format!("{source}: {}", account.auth_source)
            }),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
    } else {
        app.store
            .t(
                "Sign in to see your YouTube Music library.",
                "ログインすると YouTube Music のライブラリを表示できます。",
            )
            .to_owned()
    };
    group(
        "YouTube Music",
        list().child(setting(
            identity,
            about,
            div()
                .flex()
                .flex_wrap()
                .gap(px(space::S))
                .when(signed_in, |view| {
                    view.child(
                        act("account-sign-out")
                            .label(app.store.t("Sign out", "ログアウト"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.run_backend(
                                    |backend| async move { backend.auth_sign_out().await },
                                    |app, status, _| {
                                        app.store.apply_ws_event(rytm_core::WsEvent::Auth(status));
                                        app.invalidate_ui_snapshot();
                                    },
                                    cx,
                                )
                            })),
                    )
                })
                .child(
                    act("account-auth")
                        .when(!signed_in, |button| button.primary())
                        .label(app.store.tr(if signed_in {
                            Text::SwitchAccount
                        } else {
                            Text::SignIn
                        }))
                        .on_click(cx.listener(move |app, _, window, cx| {
                            app.dispatch(ControlAction::Auth(signed_in), window, cx)
                        })),
                ),
            cx,
        )),
        cx,
    )
}

fn set_output(app: &UltraFastApp, device: Option<String>, exclusive: bool, cx: &mut AppCx<'_>) {
    app.run_backend(
        move |backend| async move {
            let _guard = CONFIG_WRITE.lock().await;
            let output = backend.set_audio_output(device, exclusive).await?;
            Ok((output, backend.get_config().await?))
        },
        |app, (output, config), cx| {
            app.store.audio_output = output;
            app.apply_config(config, cx);
        },
        cx,
    );
}

pub(super) mod audio;

fn video(app: &UltraFastApp, cx: &AppCx<'_>) -> Div {
    let config = &app.store.config;
    let palette = app.active_palette();
    div()
        .flex()
        .flex_col()
        .gap(px(space::XXL))
        .child(group(
            app.store.t("Video playback", "動画再生"),
            list()
                .child(choices(
                    "video-quality",
                    app.store.t("Preferred quality", "優先画質"),
                    app.store.t(
                        "Choose the highest resolution YouTube should play.",
                        "YouTube 動画の優先解像度を選びます。",
                    ),
                    &config.video_preferred_quality,
                    &[
                        ("auto", app.store.t("Auto", "自動")),
                        ("2160p", "2160p"),
                        ("1440p", "1440p"),
                        ("1080p", "1080p"),
                        ("720p", "720p"),
                        ("480p", "480p"),
                        ("360p", "360p"),
                    ],
                    app,
                    cx,
                    |config, value| config.video_preferred_quality = value.into(),
                ))
                .child(setting(
                    app.store
                        .t("Keep video and sound in sync", "映像と音をそろえる"),
                    app.store
                        .t("Always on in this app.", "このアプリではいつもオンです。"),
                    switch(
                        "video-sync",
                        app.store
                            .t("Keep video and sound in sync", "映像と音をそろえる"),
                        true,
                    )
                    .disabled(true),
                    cx,
                ))
                .child(toggle(
                    "video-hide-shorts",
                    app.store.t("Hide Shorts", "ショート動画を非表示"),
                    app.store.t(
                        "Keep short-form videos out of search results.",
                        "検索結果にショート動画を表示しません。",
                    ),
                    config.hide_shorts,
                    cx,
                    |config| config.hide_shorts = !config.hide_shorts,
                ))
                .child(setting(
                    app.store.t("Video engine", "動画エンジン"),
                    app.store.t(
                        "What decodes the picture on this PC.",
                        "この PC で映像を再生しているしくみです。",
                    ),
                    fact(
                        super::cinema::engine_message(
                            app.store.locale,
                            &app.store.video_engine_label,
                        )
                        .to_owned(),
                    ),
                    cx,
                )),
            cx,
        ))
        .child(group(
            "SponsorBlock",
            list()
                .child(toggle(
                    "sponsorblock-music",
                    app.store
                        .t("Skip segments in music", "曲の余分な区間をスキップ"),
                    app.store.t(
                        "Apply SponsorBlock rules while playing music.",
                        "音楽の再生にも SponsorBlock を適用します。",
                    ),
                    config.sponsorblock_music_skip,
                    cx,
                    |config| config.sponsorblock_music_skip = !config.sponsorblock_music_skip,
                ))
                .child(setting(
                    app.store
                        .t("Segments to skip in videos", "動画でスキップする区間"),
                    app.store.t(
                        "The chosen kinds are skipped.",
                        "選んだ種類の区間を飛ばします。",
                    ),
                    div().flex().flex_wrap().gap(px(space::S)).children(
                        [
                            ("sponsor", "Sponsor", "スポンサー"),
                            ("selfpromo", "Self-promotion", "自己宣伝"),
                            ("interaction", "Interaction", "視聴者への呼びかけ"),
                            ("intro", "Intro", "イントロ"),
                            ("outro", "Outro", "アウトロ"),
                        ]
                        .map(|(id, en, ja)| {
                            let title = app.store.t(en, ja);
                            let skipped = config
                                .sponsorblock_video_categories
                                .iter()
                                .any(|category| category == id);
                            pressable(
                                chip(
                                    format!("sponsor-category-{id}"),
                                    title,
                                    skipped,
                                    rgb(palette.accent),
                                    &palette,
                                ),
                                title,
                                &palette,
                            )
                            .aria_selected(skipped)
                            .when(skipped, |chip| {
                                chip.child(icon(IconName::Check).size(px(12.0)))
                            })
                            .on_click(cx.listener(
                                move |app, _, _, cx| {
                                    change_config(app, cx, move |config| {
                                        let categories = &mut config.sponsorblock_video_categories;
                                        if categories.iter().any(|category| category == id) {
                                            categories.retain(|category| category != id);
                                        } else {
                                            categories.push(id.into());
                                        }
                                    })
                                },
                            ))
                        }),
                    ),
                    cx,
                )),
            cx,
        ))
        .child(group(
            app.store.t("Labs", "実験機能"),
            list()
                .child(toggle(
                    "labs-talk-translate",
                    app.store.t(
                        "Talk-style Live Translate (Local PLaMo)",
                        "トーク風のライブ翻訳（この PC の PLaMo を使用）",
                    ),
                    app.store.t(
                        "Translate talk-style lines with the local PLaMo model.",
                        "この PC の PLaMo でトーク風の文章を翻訳します。",
                    ),
                    config.talk_translate.enabled,
                    cx,
                    |config| config.talk_translate.enabled = !config.talk_translate.enabled,
                ))
                .child(toggle(
                    "labs-talk-easy-ja",
                    app.store.t("Easy Japanese rewrite", "やさしい日本語で翻訳"),
                    app.store.t(
                        "Rewrite translations in simpler Japanese.",
                        "翻訳をやさしい日本語に書き換えます。",
                    ),
                    config.talk_translate.easy_japanese,
                    cx,
                    |config| {
                        config.talk_translate.easy_japanese = !config.talk_translate.easy_japanese;
                    },
                ))
                .child(choices(
                    "labs-talk-theme",
                    app.store.t("Talk theme", "トークの配色"),
                    app.store.t(
                        "Choose light or dark text for translated lines.",
                        "翻訳した文章の配色を選びます。",
                    ),
                    &config.talk_translate.theme,
                    &[
                        ("light", app.store.t("Light", "ライト")),
                        ("dark", app.store.t("Dark", "ダーク")),
                    ],
                    app,
                    cx,
                    |config, theme| config.talk_translate.theme = theme.into(),
                ))
                .child(toggle(
                    "labs-chord-chart",
                    app.store.t(
                        "Chord Chart (Local SheetSage2)",
                        "コード譜を自動で作る（SheetSage2 を使用）",
                    ),
                    app.store.t(
                        "Analyze songs locally and show their chord charts.",
                        "この PC で曲を解析してコード譜を表示します。",
                    ),
                    config.sheetsage.enabled,
                    cx,
                    |config| config.sheetsage.enabled = !config.sheetsage.enabled,
                ))
                .child(toggle(
                    "labs-chord-auto-switch",
                    app.store.t(
                        "Auto-switch on instrumental / no lyrics",
                        "歌詞なし・インスト曲で自動表示",
                    ),
                    app.store.t(
                        "Show the chord chart when a song has no lyrics.",
                        "歌詞がない曲やインスト曲でコード譜を自動表示します。",
                    ),
                    config.sheetsage.auto_switch_no_lyrics,
                    cx,
                    |config| {
                        config.sheetsage.auto_switch_no_lyrics =
                            !config.sheetsage.auto_switch_no_lyrics;
                    },
                ))
                .child(toggle(
                    "labs-chord-prefetch",
                    app.store
                        .t("Pre-analyze next queued track", "次の曲を先行解析"),
                    app.store.t(
                        "Prepare the next song's chord chart before it plays.",
                        "次の曲が始まる前にコード譜を準備します。",
                    ),
                    config.sheetsage.prefetch_next,
                    cx,
                    |config| config.sheetsage.prefetch_next = !config.sheetsage.prefetch_next,
                ))
                .child(idle_unload_choices(app, cx))
                .child(setting(
                    app.store.t("Engine for this PC", "この PC に合うエンジン"),
                    app.store.t(
                        "Check this PC and choose a local analysis engine.",
                        "この PC を診断してローカル解析エンジンを選びます。",
                    ),
                    act("labs-hardware-setup")
                        .label(app.store.t("Check this PC…", "診断して選ぶ…"))
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.dispatch(
                                ControlAction::Toggle(crate::app::Overlay::HardwareSetup),
                                window,
                                cx,
                            )
                        })),
                    cx,
                ))
                .child(sheetsage_status_row(app, cx)),
            cx,
        ))
}

fn sheetsage_summary(locale: Locale, status: Option<&SheetSageStatus>) -> String {
    let t = |en, ja| tr_pair(locale, en, ja);
    let license = t(SHEETSAGE_LICENSE_LABEL, "CC BY-NC 4.0 (非商用)");
    let Some(status) = status else {
        return format!("{} · {license}", t("Checking status", "状態を確認中"));
    };
    let mut parts = vec![if status.installed {
        t("Installed", "インストール済み")
    } else {
        t("Not installed", "未インストール")
    }];
    if status.installed {
        parts.push(match (status.running, status.busy) {
            (true, true) => t("Running (busy)", "起動中（解析中）"),
            (true, false) => t("Running", "起動中"),
            (false, _) => t("Stopped", "停止中"),
        });
    }
    parts.extend(status.device.as_deref().filter(|device| !device.is_empty()));
    parts.push(license);
    parts.join(" · ")
}

fn idle_unload_choices(app: &UltraFastApp, cx: &AppCx<'_>) -> Div {
    let current = app.store.config.sheetsage.idle_unload_secs;
    let palette = app.active_palette();
    setting(
        app.store
            .t("Idle auto-unload", "アイドル時の自動アンロード"),
        app.store.t(
            "Free the local model after this much idle time.",
            "一定時間使わないときにローカルモデルを解放します。",
        ),
        values(&palette).children(IDLE_UNLOAD_OPTIONS.map(|(secs, id, en, ja)| {
            value(id, app.store.t(en, ja), current == secs, &palette).on_click(cx.listener(
                move |app, _, _, cx| {
                    change_config(app, cx, move |config| {
                        config.sheetsage.idle_unload_secs = secs;
                    })
                },
            ))
        })),
        cx,
    )
}

fn sheetsage_status_row(app: &UltraFastApp, cx: &AppCx<'_>) -> Div {
    let status = app.store.sheetsage_status.as_ref();
    let installed = status.is_some_and(|status| status.installed);
    let running = status.is_some_and(|status| status.running);
    let managed = status.is_some_and(|status| status.managed_by_app);
    let note = status.and_then(|status| {
        if !status.installed {
            Some(status.install_hint.clone())
        } else {
            status.error.clone()
        }
    });
    noted_setting(
        app.store.t("Local analysis status", "ローカル解析の状態"),
        sheetsage_summary(app.store.locale, status),
        note.filter(|note| !note.is_empty()).map(Into::into),
        div()
            .flex()
            .flex_wrap()
            .gap(px(space::S))
            .child(
                act("labs-sheetsage-refresh")
                    .ghost()
                    .label(app.store.t("Refresh", "状態を更新"))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.run_sheetsage_command(
                            |backend| async move { backend.sheetsage_status().await },
                            cx,
                        );
                    })),
            )
            .child(
                act("labs-sheetsage-start")
                    .label(app.store.t("Start", "起動"))
                    .disabled(!installed || running)
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.run_sheetsage_command(
                            |backend| async move { backend.sheetsage_start().await },
                            cx,
                        );
                    })),
            )
            .child(
                act("labs-sheetsage-stop")
                    .label(app.store.t("Stop", "停止"))
                    .disabled(!running || !managed)
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.run_sheetsage_command(
                            |backend| async move { backend.sheetsage_stop().await },
                            cx,
                        );
                    })),
            ),
        cx,
    )
}

fn storage(app: &mut UltraFastApp, window: &mut Window, cx: &mut AppCx<'_>) -> Div {
    let capacity = app.store.config.cache_max_mb;
    let cache = super::library::cache_panel(app, "settings-cache-clear", window, cx);
    div()
        .flex()
        .flex_col()
        .gap(px(space::XXL))
        .child(group(
            app.store.t("Audio cache", "オーディオキャッシュ"),
            list().child(cache).child(stepper(
                "cache-capacity",
                app.store.t("Maximum size", "最大容量"),
                app.store.t(
                    "Keep downloaded media within this limit.",
                    "ダウンロードしたメディアをこの容量内に保持します。",
                ),
                format!("{capacity} MiB"),
                app,
                cx,
                capacity > 256,
                capacity < 8192,
                |config, step| {
                    config.cache_max_mb = config
                        .cache_max_mb
                        .saturating_add_signed(step * 256)
                        .clamp(256, 8192);
                },
            )),
            cx,
        ))
        .child(group(
            app.store.t("Data on this PC", "この PC のデータ"),
            list().child(setting(
                app.store.t("Data directory", "データフォルダー"),
                app.store.data_dir.display().to_string(),
                div(),
                cx,
            )),
            cx,
        ))
}

fn security(app: &UltraFastApp, cx: &AppCx<'_>) -> Div {
    let config = &app.store.config;
    group(
        app.store
            .t("Locked to config.toml", "config.toml でのみ変更できます"),
        list().children(
            [
                (
                    app.store.t("Path to yt-dlp", "yt-dlp の場所"),
                    "yt_dlp_path",
                    config.yt_dlp_path.as_deref(),
                ),
                (
                    app.store
                        .t("Path to the cookies file", "Cookie ファイルの場所"),
                    "cookies_path",
                    config.cookies_path.as_deref(),
                ),
                (
                    app.store.t("Address of Invidious", "Invidious のアドレス"),
                    "invidious_url",
                    config.invidious_url.as_deref(),
                ),
            ]
            .map(|(label, key, value)| {
                let value = value.unwrap_or(app.store.t("Not configured", "未設定"));
                setting(label, key, fact(value.to_owned()), cx)
            }),
        ),
        cx,
    )
}

#[derive(Default)]
struct SettingsUi {
    last_tab: Option<SettingsTab>,
    last_audio_revision: Option<u64>,
    audio_request: u64,
    update_running: bool,
}

fn run_update(
    app: &UltraFastApp,
    version: Option<String>,
    install: bool,
    ui: &gpui::Entity<SettingsUi>,
    cx: &mut AppCx<'_>,
) {
    if ui.read(cx).update_running {
        return;
    }
    ui.update(cx, |ui, cx| {
        ui.update_running = true;
        cx.notify();
    });
    let prerelease = app.store.config.update_include_prereleases;
    let ui = ui.clone();
    let mut job = app.store.spawn_backend(move |backend| async move {
        if install {
            backend.update_apply(version, Some(prerelease)).await
        } else {
            backend.update_check(Some(prerelease)).await
        }
    });
    let runtime = app.store.runtime.clone();
    let backend = app.store.server_state.backend.clone();
    cx.spawn(async move |view, cx| {
        let outcome = loop {
            let timer = cx.background_executor().timer(Duration::from_millis(250));
            if let Either::Left((outcome, _)) = select(&mut job, timer).await {
                break outcome;
            }
            let probe = backend.clone();
            let status = runtime
                .spawn(async move { probe.update_status().await })
                .await;
            if let Ok(Ok(status)) = status {
                let updated = view.update(cx, |app, cx| {
                    if app.store.update_status != status {
                        app.store.update_status = status;
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    return;
                }
            }
        };
        let (status, error) = match outcome {
            Ok(Ok(status)) => (Some(status), None),
            failure => {
                let status = runtime
                    .spawn(async move { backend.update_status().await })
                    .await
                    .ok()
                    .and_then(Result::ok);
                let error = failure
                    .map(|result| result.err().map(|error| error.to_string()))
                    .unwrap_or_else(|error| Some(error.to_string()));
                (status, error)
            }
        };
        let _ = view.update(cx, |app, cx| {
            ui.update(cx, |ui, _| ui.update_running = false);
            if let Some(status) = status {
                app.store.update_status = status;
            }
            if let Some(error) = error {
                app.store.toast("error", error);
            }
            cx.notify();
        });
    })
    .detach();
}

fn updates(app: &UltraFastApp, ui: &gpui::Entity<SettingsUi>, cx: &AppCx<'_>) -> Div {
    let status = &app.store.update_status;
    let current = if status.current_version.is_empty() {
        app.store.server_state.backend.app_version()
    } else {
        status.current_version.clone()
    };
    let busy = ui.read(cx).update_running
        || matches!(
            status.state.as_str(),
            "checking" | "downloading" | "verifying" | "restarting"
        );
    let check = ui.clone();
    let install = ui.clone();
    let version = status.latest_version.clone();
    let verifies = match status.state.as_str() {
        "verifying" => app.store.t("Verifying SHA-256", "SHA-256 を検証中"),
        "restarting" => app.store.t("SHA-256 verified", "SHA-256 検証済み"),
        "error" => app.store.t("Update failed", "更新に失敗しました"),
        _ => app.store.t(
            "SHA-256 checked during installation",
            "インストール時に SHA-256 を検証",
        ),
    };
    div()
        .flex()
        .flex_col()
        .gap(px(space::XXL))
        .child(group(
            app.store.t("Application updates", "アプリの更新"),
            list()
                .child(setting(
                    app.store.t("Current version", "現在のバージョン"),
                    app.store
                        .t("The version running now.", "現在実行中のバージョンです。"),
                    fact(current),
                    cx,
                ))
                .child(setting(
                    app.store.t("Latest version", "最新バージョン"),
                    app.store.t(
                        "The newest version found by the update check.",
                        "更新チェックで見つかった最新バージョンです。",
                    ),
                    fact(version.clone().unwrap_or_else(|| "—".into())),
                    cx,
                ))
                .child(toggle(
                    "update-prerelease",
                    app.store
                        .t("Include prerelease builds", "プレリリースを含める"),
                    app.store.t(
                        "Offer test versions as well as stable releases.",
                        "正式版だけでなくテスト版も更新候補にします。",
                    ),
                    app.store.config.update_include_prereleases,
                    cx,
                    |config| config.update_include_prereleases = !config.update_include_prereleases,
                ))
                .child(noted_setting(
                    app.store.t("Update the app", "アプリを更新する"),
                    verifies,
                    status
                        .error
                        .clone()
                        .or_else(|| status.message.clone())
                        .or_else(|| status.cannot_self_update_reason.clone())
                        .map(Into::into),
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(space::S))
                        .child(
                            act("update-check")
                                .label(app.store.t("Check now", "更新を確認"))
                                .disabled(busy)
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    run_update(app, None, false, &check, cx)
                                })),
                        )
                        .child(
                            act("update-install")
                                .primary()
                                .label(app.store.t("Install & restart", "インストールして再起動"))
                                .disabled(
                                    busy || !status.available
                                        || !status.can_self_update
                                        || version.is_none(),
                                )
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    run_update(app, version.clone(), true, &install, cx)
                                })),
                        ),
                    cx,
                )),
            cx,
        ))
        .when_some(status.release_notes.clone(), |view, notes| {
            view.child(group(
                app.store.t("Release notes", "リリースノート"),
                div().text_sm().child(notes),
                cx,
            ))
        })
        .child(group(
            app.store.t("If something goes wrong", "困ったときは"),
            help(app, cx),
            cx,
        ))
}

const REPORT_URL: &str = "https://github.com/yebisu0529-ship-it/UltraFastYT/issues/new";

fn help(app: &UltraFastApp, cx: &AppCx<'_>) -> Div {
    list()
        .child(setting(
            app.store.t("The log", "ログ"),
            app.store.t(
                "It shows what happened. It holds no passwords and no account data.",
                "何が起きたかが残っています。パスワードやアカウントの情報は含まれません。",
            ),
            act("help-open-log")
                .label(app.store.t("Open the log folder", "ログの場所を開く"))
                .on_click(cx.listener(|app, _, _, cx| {
                    app.run_backend(
                        |backend| async move { backend.open_log_folder().await },
                        |_, _, _| {},
                        cx,
                    );
                })),
            cx,
        ))
        .child(setting(
            app.store.t("Report a problem", "不具合を報告する"),
            app.store.t(
                "Add the log to your report and the cause is much easier to find.",
                "報告にログを添えると、原因がずっと見つけやすくなります。",
            ),
            act("help-report")
                .label(app.store.t("Report on GitHub", "GitHub で報告する"))
                .on_click(|_, _, cx| cx.open_url(REPORT_URL)),
            cx,
        ))
}

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let ui = window.use_keyed_state("settings-studio-ui", cx, |_, _| SettingsUi::default());
    let tab = app.store.settings_tab;
    let layout = SettingsLayout::in_window(app, window);
    let stacked = layout.stacked;
    if tab == SettingsTab::Audio
        && (ui.read(cx).last_tab != Some(tab)
            || ui.read(cx).last_audio_revision != Some(app.store.playback.output_revision))
    {
        audio::load_devices(app, &ui, cx);
    }
    if ui.read(cx).last_tab != Some(tab) {
        ui.update(cx, |ui, _| ui.last_tab = Some(tab));
        match tab {
            SettingsTab::Storage => app.run_backend(
                |backend| async move { backend.cache_summary().await },
                |app, summary, _| app.store.cache_summary = Some(summary),
                cx,
            ),
            SettingsTab::Updates => app.run_backend(
                |backend| async move { backend.update_status().await },
                |app, status, _| app.store.update_status = status,
                cx,
            ),
            SettingsTab::Video => app.refresh_sheetsage_status(cx),
            _ => {}
        }
    }
    let border = cx.theme().border;
    let surface = panel_surface(app, cx);
    let content = match tab {
        SettingsTab::General => general(app, window, cx),
        SettingsTab::Account => div()
            .flex()
            .flex_col()
            .gap(px(space::XXL))
            .child(account(app, cx))
            .child(group(
                app.store.t("Hidden songs", "非表示にした曲"),
                super::recommendations::hidden_songs(app, window, cx),
                cx,
            )),
        SettingsTab::Audio => audio::render(app, &ui, cx),
        SettingsTab::Video => video(app, cx),
        SettingsTab::Storage => storage(app, window, cx),
        SettingsTab::Security => security(app, cx),
        SettingsTab::Updates => updates(app, &ui, cx),
    };
    let nav = [
        (
            SettingsTab::General,
            IconName::SlidersHorizontal,
            "General",
            "一般",
        ),
        (
            SettingsTab::Account,
            IconName::CircleUser,
            "Account & hidden songs",
            "アカウントと非表示の曲",
        ),
        (
            SettingsTab::Audio,
            IconName::AudioLines,
            "Audio & output",
            "音声と出力",
        ),
        (
            SettingsTab::Video,
            IconName::Monitor,
            "Video & SponsorBlock",
            "動画と SponsorBlock",
        ),
        (
            SettingsTab::Storage,
            IconName::HardDrive,
            "Storage & cache",
            "ストレージ",
        ),
        (
            SettingsTab::Security,
            IconName::ShieldCheck,
            "Security & paths",
            "セキュリティとパス",
        ),
        (
            SettingsTab::Updates,
            IconName::LifeBuoy,
            "Updates & help",
            "更新とサポート",
        ),
    ];
    let palette = app.active_palette();
    let accent = rgb(palette.accent);
    let foreground = rgb(palette.foreground);
    let secondary = rgb(palette.secondary_text);
    let muted = rgb(palette.muted_text);
    let bars = Bars::around(&app.store, window.viewport_size());
    div()
        .absolute()
        .top(px(bars.top))
        .left_0()
        .right_0()
        .bottom_0()
        .flex()
        .items_center()
        .justify_center()
        .p(px(space::L))
        .pb(px(bars.bottom + space::L))
        .child(scrim("settings-scrim", cx))
        .child(
            div()
                .occlude()
                .w(px(layout.width))
                .max_w_full()
                .h(px(layout.height))
                .max_h_full()
                .min_h_0()
                .rounded_xl()
                .bg(surface)
                .border_1()
                .border_color(border)
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .border_b_1()
                        .border_color(border)
                        .py_3()
                        .pl(px(layout.edge))
                        .pr(px(space::L))
                        .child(
                            div()
                                .text_size(px(24.0))
                                .line_height(px(32.0))
                                .font_weight(gpui::FontWeight::BOLD)
                                .child(app.store.tr(Text::Settings)),
                        )
                        .child(close_button("settings-close", app, cx)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .when(stacked, |row| row.flex_col())
                        .child(
                            div()
                                .id("settings-nav")
                                .flex_shrink_0()
                                .flex()
                                // The glyphs, and the names where there are none, stand under
                                // the name of the dialog.
                                .px(px(layout.edge - space::M))
                                .map(|nav| {
                                    if stacked {
                                        nav.w_full()
                                            .flex_wrap()
                                            .gap(px(space::XS))
                                            .max_h(gpui::relative(0.38))
                                            .py(px(space::S))
                                            .border_b_1()
                                    } else {
                                        // The first entry is on the line of the first heading.
                                        nav.w(px(NAV_WIDTH))
                                            .flex_col()
                                            .py(px(layout.edge + (HEADING_LINE - NAV_ROW) / 2.0))
                                            .border_r_1()
                                    }
                                })
                                .border_color(border)
                                .overflow_y_scroll()
                                .children(nav.into_iter().enumerate().map(
                                    |(index, (section, glyph, en, ja))| {
                                        let selected = section == tab;
                                        let label = app.store.t(en, ja);
                                        let button = Button::new(("settings-tab", index))
                                            .ghost()
                                            .small()
                                            .h(px(NAV_ROW))
                                            .px(px(space::M))
                                            .rounded(px(corners(&palette).control))
                                            .selected(selected)
                                            .text_color(if selected {
                                                foreground
                                            } else {
                                                secondary
                                            })
                                            .when(selected, |button| {
                                                button
                                                    .bg(accent.alpha(0.14))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                            })
                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                app.dispatch(
                                                    ControlAction::SettingsTab(section),
                                                    window,
                                                    cx,
                                                )
                                            }));
                                        if stacked {
                                            return div().flex_none().child(button.label(label));
                                        }
                                        // A button centres its label, so the glyph and the name
                                        // go in as one child that fills it.
                                        let inside = div()
                                            .w_full()
                                            .flex()
                                            .items_center()
                                            .gap(px(space::M))
                                            .child(
                                                icon(glyph).size(px(16.0)).flex_none().text_color(
                                                    if selected { accent } else { muted },
                                                ),
                                            )
                                            .child(
                                                div().flex_1().min_w_0().truncate().child(label),
                                            );
                                        div()
                                            .relative()
                                            .flex_none()
                                            .child(
                                                button
                                                    .w_full()
                                                    .accessibility_label(label)
                                                    .child(inside),
                                            )
                                            .when(selected, |row| {
                                                row.child(
                                                    div()
                                                        .absolute()
                                                        .left_0()
                                                        .top(px(10.0))
                                                        .bottom(px(10.0))
                                                        .w(px(3.0))
                                                        .rounded_full()
                                                        .bg(accent),
                                                )
                                            })
                                    },
                                )),
                        )
                        .child(
                            div()
                                .id(("settings-body", tab as usize))
                                .flex_1()
                                .min_w_0()
                                .min_h_0()
                                .overflow_y_scroll()
                                .p(px(layout.edge))
                                .child(content),
                        ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dialog_and_theme_grid_fit_every_window() {
        for width in 480..=2_600 {
            let layout = SettingsLayout::new(width as f32, 668.0);
            assert_eq!(layout.width, (width as f32 - 64.0).min(1040.0));
            assert_eq!(layout.height, 668.0);
            let (columns, card) = layout.theme_grid();
            let used = columns as f32 * (card + space::S) - space::S;
            assert!(columns >= 1 && card > 0.0, "{width}px");
            assert!(used <= layout.content_width + 0.01, "{width}px");
            assert!(layout.content_width - used < columns as f32, "{width}px");
        }
        assert_eq!(SettingsLayout::new(1920.0, 888.0).height, 760.0);
    }

    #[test]
    fn waveform_fx_options_cover_three_modes_with_bilingual_labels() {
        let modes: Vec<WaveformFxMode> = WAVEFORM_FX_OPTIONS.iter().map(|opt| opt.0).collect();
        assert_eq!(
            modes,
            vec![
                WaveformFxMode::Dynamic,
                WaveformFxMode::Subtle,
                WaveformFxMode::Off,
            ]
        );
        for &(mode, id, en, ja) in &WAVEFORM_FX_OPTIONS {
            assert!(!id.is_empty());
            assert_eq!(waveform_fx_mode_labels(mode), (en, ja));
        }
        assert!(WAVEFORM_FX_REDUCE_MOTION_NOTE.0.contains("Reduce Motion"));
        assert!(WAVEFORM_FX_REDUCE_MOTION_NOTE.1.contains("静止波形"));
    }

    #[test]
    fn appearance_section_is_bilingual_and_offers_every_glass_mode() {
        use crate::components::titlebar::{TITLEBAR_GLASS_ID, glass_labels};

        assert_eq!(APPEARANCE_TITLE, ("Appearance", "外観"));
        for (en, ja) in [APPEARANCE_TITLE, THEMES_CAPTION] {
            assert!(!en.is_empty() && !ja.is_empty() && en != ja);
        }
        for mode in rytm_core::GlassMode::ALL {
            let (en, ja) = glass_labels(mode);
            assert!(!en.is_empty() && !ja.is_empty() && en != ja);
        }
        assert_ne!(SETTINGS_GLASS_ID, TITLEBAR_GLASS_ID);
    }

    #[test]
    fn sheetsage_summary_names_install_run_state_device_and_license() {
        let mut status = SheetSageStatus {
            installed: true,
            running: true,
            busy: false,
            managed_by_app: true,
            endpoint: String::new(),
            device: Some("cuda".into()),
            model_name: None,
            engine_label: String::new(),
            license: String::new(),
            install_hint: String::new(),
            error: None,
        };
        assert_eq!(
            sheetsage_summary(Locale::En, Some(&status)),
            format!("Installed · Running · cuda · {SHEETSAGE_LICENSE_LABEL}")
        );
        assert_eq!(
            sheetsage_summary(Locale::Ja, Some(&status)),
            "インストール済み · 起動中 · cuda · CC BY-NC 4.0 (非商用)"
        );
        status.busy = true;
        assert!(sheetsage_summary(Locale::En, Some(&status)).contains("Running (busy)"));
        status.installed = false;
        status.running = false;
        status.device = None;
        assert_eq!(
            sheetsage_summary(Locale::En, Some(&status)),
            format!("Not installed · {SHEETSAGE_LICENSE_LABEL}")
        );
        assert!(sheetsage_summary(Locale::En, None).starts_with("Checking status"));
    }
}
