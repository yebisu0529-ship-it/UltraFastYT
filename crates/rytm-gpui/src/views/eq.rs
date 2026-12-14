use std::{cell::Cell, rc::Rc, time::Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Bounds, Context, CursorStyle, DispatchPhase, Div, Entity, Hsla, InteractiveElement,
    IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement, PathBuilder, Pixels,
    Point, StatefulInteractiveElement, Styled, Subscription, Window, canvas, div, fill,
    linear_color_stop, linear_gradient, point, px, rgb, size,
};
use gpui_component::{
    ActiveTheme, Disableable, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    switch::Switch,
};
use rytm_core::{EQ_FREQUENCIES_HZ, EqSettings};

use super::stage::active_palette;
use crate::{
    app::UltraFastApp,
    components::waveform,
    i18n::{Locale, Text},
    icons::{IconName, icon},
    state::AppStore,
    theme::RytmThemePalette,
};

const LIMIT: f32 = 12.0;
const GRAPH_HEIGHT: f32 = 264.0;
const PLOT_TOP: f32 = 24.0;
const PLOT_BOTTOM: f32 = 46.0;
const MARKS: [f32; 5] = [12.0, 6.0, 0.0, -6.0, -12.0];
const PRESETS: [(&str, &str, [f32; 10]); 6] = [
    ("Flat", "フラット", [0.0; 10]),
    (
        "Bass Boost",
        "ベースブースト",
        [6.0, 5.0, 3.0, 1.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    ),
    (
        "Vocal",
        "ボーカル",
        [-1.0, -0.5, 0.2, 1.4, 2.8, 3.4, 2.6, 1.2, 0.4, 0.0],
    ),
    (
        "Acoustic",
        "アコースティック",
        [2.5, 2.0, 1.5, 0.6, 0.0, 1.0, 2.0, 2.5, 2.0, 1.2],
    ),
    (
        "Electronic",
        "エレクトロニック",
        [4.5, 4.0, 2.0, 0.0, -1.5, -0.7, 1.0, 2.5, 3.0, 2.5],
    ),
    (
        "Night Mode",
        "ナイトモード",
        [-5.0, -4.0, -2.5, -1.0, 0.0, 1.5, 2.0, 0.7, -1.5, -2.5],
    ),
];

struct EqEditor {
    pending: Option<EqSettings>,
    saving: bool,
    original_gain: Option<f32>,
    _activation: Subscription,
}

impl EqEditor {
    fn cancel_drag(&mut self, store: &mut AppStore) -> bool {
        self.original_gain = None;
        let dragging = store.eq_dragging_band.take().is_some();
        let hovered = store.eq_hover_band.take().is_some();
        if dragging {
            let eq = self.pending.as_ref().unwrap_or(&store.playback.eq);
            store.eq_live_gains = eq.bands_db;
            store.eq_preset_name.clone_from(&eq.preset);
        }
        dragging || hovered
    }
}

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let owner = cx.weak_entity();
    let editor = window.use_state(cx, |window, cx| EqEditor {
        pending: None,
        saving: false,
        original_gain: None,
        _activation: cx.observe_window_activation(
            window,
            move |editor: &mut EqEditor, window, cx| {
                if !window.is_window_active() {
                    let _ = owner.update(cx, |app, cx| {
                        if editor.cancel_drag(&mut app.store) {
                            cx.notify();
                        }
                    });
                }
            },
        ),
    });
    if editor.read(cx).original_gain.is_none() && app.store.eq_dragging_band.is_some() {
        editor.update(cx, |editor, _| editor.cancel_drag(&mut app.store));
    }
    let eq = editor
        .read(cx)
        .pending
        .clone()
        .unwrap_or_else(|| app.store.playback.eq.clone());
    let gains = if app.store.eq_dragging_band.is_some() {
        app.store.eq_live_gains
    } else {
        eq.bands_db
    }
    .map(clamp_gain);
    let energy = compute_energy_bands(
        (
            app.store.waveform_frame.bass,
            app.store.waveform_frame.mid,
            app.store.waveform_frame.high,
        ),
        &app.store.playback.eq.bands_db,
        &gains,
        app.store.eq_dragging_band.is_some(),
    );
    let selected_band = app.store.eq_dragging_band.or(app.store.eq_hover_band);
    let available_width = app.content_width(window);
    let p = active_palette(app);
    let store = &app.store;
    let preset_name = if let Some(pending) = &editor.read(cx).pending {
        pending.preset.as_str()
    } else if store.eq_preset_name.is_empty() {
        &eq.preset
    } else {
        &store.eq_preset_name
    };

    div()
        .id("eq-studio")
        .size_full()
        .overflow_y_scroll()
        .bg(rgb(p.canvas))
        .text_color(rgb(p.foreground))
        .child(
            div()
                .w_full()
                .max_w(px(1380.0))
                .mx_auto()
                .p_4()
                .pb_12()
                .flex()
                .flex_col()
                .gap_4()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(div().text_2xl().font_semibold().child(store.tr(Text::Eq)))
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(store.t(
                                            "10-band parametric EQ",
                                            "10 バンド・パラメトリック EQ",
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_3()
                                .child(eq_switch(
                                    "eq-pure-direct",
                                    store.t("Pure Direct", "Pure Direct"),
                                    eq.pure_direct,
                                    &editor,
                                    cx,
                                    |eq, value| eq.pure_direct = value,
                                ))
                                .child(eq_switch(
                                    "eq-enabled",
                                    "DSP",
                                    eq.enabled,
                                    &editor,
                                    cx,
                                    |eq, value| eq.enabled = value,
                                ))
                                .child(preset_button(
                                    "eq-reset",
                                    store.t("Reset Flat", "フラットに戻す"),
                                    false,
                                    "Flat",
                                    [0.0; 10],
                                    &editor,
                                    cx,
                                )),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .children(
                            PRESETS
                                .into_iter()
                                .enumerate()
                                .map(|(i, (name, ja, bands))| {
                                    preset_button(
                                        ("eq-preset", i),
                                        store.t(name, ja),
                                        preset_name == name,
                                        name,
                                        bands,
                                        &editor,
                                        cx,
                                    )
                                }),
                        ),
                )
                .child(
                    card(p)
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .flex_wrap()
                                .gap_2()
                                .child(icon(IconName::Sparkles).small().text_color(rgb(p.accent)))
                                .child(
                                    div()
                                        .font_semibold()
                                        .child(store.t("Match this track", "この曲に合わせる")),
                                )
                                .child(div().text_xs().text_color(rgb(p.muted_text)).child(
                                    store.t(
                                        "Analyze on this device and preview before applying.",
                                        "端末で原音を解析。試聴してから適用できます。",
                                    ),
                                )),
                        )
                        .child(
                            div().flex().items_center().flex_wrap().gap_2().children(
                                super::copilot::TRACK_MATCHES.into_iter().filter_map(
                                    |(id, en, ja)| {
                                        let item =
                                            rytm_core::copilot::sample(id)?.localized(store.locale);
                                        Some(
                                            Button::new(id)
                                                .small()
                                                .rounded_full()
                                                .label(store.t(en, ja))
                                                .tooltip(item.detail)
                                                .disabled(
                                                    editor.read(cx).saving
                                                        || store.ai_local_busy
                                                        || store.ai_eq_busy
                                                        || store.ai_busy,
                                                )
                                                .on_click(cx.listener(
                                                    move |app, _, window, cx| {
                                                        super::copilot::suggest_eq(
                                                            app, id, window, cx,
                                                        )
                                                    },
                                                )),
                                        )
                                    },
                                ),
                            ),
                        ),
                )
                .child(
                    card(p)
                        .gap_3()
                        .child(
                            div()
                                .h(px(28.0))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(div().font_semibold().child(if available_width < 600.0 {
                                    store.t("Gain (dB)", "ゲイン (dB)")
                                } else {
                                    store.t("Gain curve", "ゲインカーブ")
                                }))
                                .when_some(selected_band, |view, band| {
                                    view.child(
                                        badge(
                                            format!(
                                                "{}  {:+.1} dB",
                                                frequency_label(EQ_FREQUENCIES_HZ[band]),
                                                gains[band]
                                            ),
                                            p.accent,
                                            p,
                                        )
                                        .min_w(px(124.0))
                                        .justify_center(),
                                    )
                                }),
                        )
                        .child(graph(gains, selected_band, available_width, p, &editor, cx))
                        .child(energy_synergy_strip(energy, available_width, app))
                        .child(band_controls(gains, available_width, app, &editor, cx)),
                )
                .child(
                    div()
                        .flex()
                        .gap_4()
                        .when(available_width < 760.0, |row| row.flex_col())
                        .child(signal_path(app))
                        .child(loudness(app, window, cx)),
                )
                .child(dsp_controls(&eq, available_width, app, &editor, cx)),
        )
}

fn card(p: RytmThemePalette) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .p_4()
        .rounded(px(f32::from(p.radius_large)))
        .border_1()
        .border_color(rgb(p.border))
        .bg(rgb(p.panel))
}

fn badge(text: impl Into<gpui::SharedString>, color: u32, p: RytmThemePalette) -> Div {
    div()
        .flex_none()
        .rounded_full()
        .px_2()
        .py_1()
        .text_xs()
        .font_semibold()
        .bg(rgb(color).alpha(0.12))
        .border_1()
        .border_color(rgb(color).alpha(0.25))
        .text_color(rgb(if p.dark { color } else { p.foreground }))
        .child(text.into())
}

fn hsla_badge(text: impl Into<gpui::SharedString>, color: Hsla, p: RytmThemePalette) -> Div {
    div()
        .flex_none()
        .rounded_full()
        .px_2()
        .py_1()
        .text_xs()
        .font_semibold()
        .bg(color.opacity(0.14))
        .border_1()
        .border_color(color.opacity(0.30))
        .text_color(if p.dark {
            color
        } else {
            rgb(p.foreground).into()
        })
        .child(text.into())
}

fn preset_button(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    selected: bool,
    name: &'static str,
    bands: [f32; 10],
    editor: &Entity<EqEditor>,
    cx: &Context<UltraFastApp>,
) -> Button {
    let editor = editor.clone();
    Button::new(id)
        .label(label)
        .small()
        .rounded_full()
        .when(selected, Button::primary)
        .on_click(cx.listener(move |app, _, _, cx| {
            edit_eq(app, &editor, cx, |eq| {
                eq.preset = name.to_owned();
                eq.bands_db = bands;
            });
        }))
}

fn eq_switch(
    id: &'static str,
    label: &'static str,
    checked: bool,
    editor: &Entity<EqEditor>,
    cx: &Context<UltraFastApp>,
    change: fn(&mut EqSettings, bool),
) -> Switch {
    let editor = editor.clone();
    Switch::new(id)
        .label(label)
        .checked(checked)
        .small()
        .on_change(cx.listener(move |app, value, _, cx| {
            edit_eq(app, &editor, cx, |eq| change(eq, *value));
        }))
}

fn edit_eq(
    app: &mut UltraFastApp,
    editor: &Entity<EqEditor>,
    cx: &mut Context<UltraFastApp>,
    edit: impl FnOnce(&mut EqSettings),
) {
    let mut eq = editor
        .read(cx)
        .pending
        .clone()
        .unwrap_or_else(|| app.store.playback.eq.clone());
    edit(&mut eq);
    if app.store.eq_dragging_band.is_none() {
        app.store.eq_live_gains = eq.bands_db;
        app.store.eq_preset_name.clone_from(&eq.preset);
    }
    editor.update(cx, |editor, _| editor.pending = Some(eq));
    save_eq(app, editor, cx);
    cx.notify();
}

fn save_eq(app: &UltraFastApp, editor: &Entity<EqEditor>, cx: &mut Context<UltraFastApp>) {
    let Some(eq) = editor.update(cx, |editor, _| {
        let eq = editor.pending.clone().filter(|_| !editor.saving);
        editor.saving |= eq.is_some();
        eq
    }) else {
        return;
    };
    let sent = eq.clone();
    let editor = editor.clone();
    app.run_backend(
        move |backend| async move { Ok(backend.set_eq(eq).await.map(|snapshot| snapshot.eq)) },
        move |app, result, cx| {
            editor.update(cx, |editor, _| {
                editor.saving = false;
                if editor.pending.as_ref() == Some(&sent) {
                    editor.pending = None;
                }
            });
            match result {
                Ok(eq) => app.store.playback.eq = eq,
                Err(error) => app.store.toast("error", error.to_string()),
            }
            if app.store.eq_dragging_band.is_none() {
                let eq = editor
                    .read(cx)
                    .pending
                    .as_ref()
                    .unwrap_or(&app.store.playback.eq);
                app.store.eq_live_gains = eq.bands_db;
                app.store.eq_preset_name.clone_from(&eq.preset);
            }
            save_eq(app, &editor, cx);
        },
        cx,
    );
}

fn clamp_gain(db: f32) -> f32 {
    if db.is_finite() {
        db.clamp(-LIMIT, LIMIT)
    } else {
        0.0
    }
}

fn gain_from_unit_y(y: f32) -> f32 {
    (clamp_gain((0.5 - y) * (2.0 * LIMIT)) * 10.0).round() / 10.0
}

/// Compute Fritsch-Carlson monotone cubic Hermite slopes for 10 equally
/// spaced EQ bands (`dx = 1.0`). Clamping slopes to 0 at flat intervals and
/// local extrema eliminates ringing/overshoot when dragging one band sharply.
fn monotone_tangents(gains: &[f32; 10]) -> [f32; 10] {
    let mut secant = [0.0_f32; 9];
    for i in 0..9 {
        secant[i] = gains[i + 1] - gains[i];
    }
    let mut m = [0.0_f32; 10];
    m[0] = secant[0];
    m[9] = secant[8];
    for i in 1..9 {
        if secant[i - 1] * secant[i] > 0.0 {
            m[i] = 0.5 * (secant[i - 1] + secant[i]);
        }
    }
    for i in 0..9 {
        if secant[i].abs() <= 1e-6 {
            m[i] = 0.0;
            m[i + 1] = 0.0;
            continue;
        }
        let alpha = m[i] / secant[i];
        let beta = m[i + 1] / secant[i];
        let r2 = alpha * alpha + beta * beta;
        if r2 > 9.0 {
            let tau = 3.0 / r2.sqrt();
            m[i] = tau * alpha * secant[i];
            m[i + 1] = tau * beta * secant[i];
        }
    }
    m
}

fn sample_gain_with_tangents(
    gains: &[f32; 10],
    tangents: &[f32; 10],
    segment: usize,
    t: f32,
) -> f32 {
    let t2 = t * t;
    let t3 = t2 * t;
    let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
    let h10 = t3 - 2.0 * t2 + t;
    let h01 = -2.0 * t3 + 3.0 * t2;
    let h11 = t3 - t2;
    clamp_gain(
        h00 * gains[segment]
            + h10 * tangents[segment]
            + h01 * gains[segment + 1]
            + h11 * tangents[segment + 1],
    )
}

#[cfg_attr(not(test), allow(dead_code))]
fn sample_gain(gains: &[f32; 10], segment: usize, t: f32) -> f32 {
    let tangents = monotone_tangents(gains);
    sample_gain_with_tangents(gains, &tangents, segment, t)
}

fn frequency_label(hz: f32) -> String {
    if hz >= 1_000.0 {
        format!("{:.0} kHz", hz / 1_000.0)
    } else {
        format!("{hz:.0} Hz")
    }
}

#[derive(Clone, Copy)]
struct Plot {
    area: Bounds<Pixels>,
}

impl Plot {
    fn new(bounds: Bounds<Pixels>, gutter: f32) -> Self {
        Self {
            area: Bounds::new(
                bounds.origin + point(px(gutter), px(PLOT_TOP)),
                size(
                    (bounds.size.width - px(gutter * 2.0)).max(px(1.0)),
                    (bounds.size.height - px(PLOT_TOP + PLOT_BOTTOM)).max(px(1.0)),
                ),
            ),
        }
    }

    fn x(self, index: f32) -> Pixels {
        self.area.left() + self.area.size.width * (index / (EQ_FREQUENCIES_HZ.len() - 1) as f32)
    }

    fn y(self, gain: f32) -> Pixels {
        self.area.top() + self.area.size.height * ((LIMIT - gain) / (LIMIT * 2.0))
    }

    fn band_at(self, position: Point<Pixels>) -> Option<usize> {
        if position.x < self.area.left() - px(24.0)
            || position.x > self.area.right() + px(24.0)
            || position.y < self.area.top() - px(16.0)
            || position.y > self.area.bottom() + px(16.0)
        {
            return None;
        }
        let step = f32::from(self.area.size.width) / 9.0;
        if !step.is_finite() || step <= 0.0 {
            return Some(0);
        }
        let index = (f32::from(position.x - self.area.left()) / step)
            .round()
            .clamp(0.0, 9.0) as usize;
        Some(index)
    }

    fn gain_at(self, y: Pixels) -> f32 {
        gain_from_unit_y(f32::from(y - self.area.top()) / f32::from(self.area.size.height))
    }
}

fn graph(
    gains: [f32; 10],
    selected: Option<usize>,
    width: f32,
    p: RytmThemePalette,
    editor: &Entity<EqEditor>,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let gutter = if width < 600.0 { 32.0 } else { 48.0 };
    let bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
    let prepaint = bounds.clone();
    let hit_test = bounds.clone();
    let drag_editor = editor.clone();
    let at_move = editor.clone();
    let at_release = editor.clone();
    let drag = cx.listener(move |app, event: &MouseMoveEvent, window, cx| {
        if let Some(band) = app.store.eq_dragging_band {
            if !window.is_window_active() || event.pressed_button != Some(MouseButton::Left) {
                at_move.update(cx, |editor, _| editor.cancel_drag(&mut app.store));
                cx.notify();
                return;
            }
            let gain = Plot::new(bounds.get(), gutter).gain_at(event.position.y);
            if app.store.eq_live_gains[band] != gain {
                app.store.eq_live_gains[band] = gain;
                cx.notify();
            }
        }
    });
    let release = cx.listener(move |app, event: &MouseUpEvent, window, cx| {
        let Some(band) = app.store.eq_dragging_band else {
            return;
        };
        let gain = Plot::new(prepaint.get(), gutter).gain_at(event.position.y);
        let changed = window.is_window_active()
            && at_release
                .read(cx)
                .original_gain
                .is_some_and(|original| gain != original);
        at_release.update(cx, |editor, _| editor.cancel_drag(&mut app.store));
        if changed {
            edit_eq(app, &at_release, cx, |eq| set_band(eq, band, gain));
        } else {
            cx.notify();
        }
    });
    let canvas_bounds = hit_test.clone();
    let hover_bounds = hit_test.clone();

    div()
        .id("eq-graph")
        .relative()
        .w_full()
        .h(px(GRAPH_HEIGHT))
        .rounded(px(8.0))
        .overflow_hidden()
        .bg(rgb(p.well))
        .when(selected.is_some(), |view| {
            view.cursor(CursorStyle::ResizeUpDown)
        })
        .child(
            canvas(
                move |bounds, _, _| canvas_bounds.set(bounds),
                move |bounds, (), window, _| {
                    paint_graph(Plot::new(bounds, gutter), &gains, selected, p, window);
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Capture {
                            drag(event, window, cx);
                        }
                    });
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                        if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                            release(event, window, cx);
                        }
                    });
                },
            )
            .absolute()
            .inset_0()
            .size_full(),
        )
        .children(MARKS.into_iter().enumerate().map(|(i, gain)| {
            div()
                .absolute()
                .left_2()
                .top(px(
                    PLOT_TOP - 8.0 + i as f32 * (GRAPH_HEIGHT - PLOT_TOP - PLOT_BOTTOM) / 4.0
                ))
                .text_xs()
                .text_color(rgb(p.muted_text))
                .child(if gain == 0.0 {
                    "0".into()
                } else {
                    format!("{gain:+.0}")
                })
        }))
        .when(width >= 600.0, |chart| {
            chart.child(
                div()
                    .absolute()
                    .left_2()
                    .bottom_3()
                    .text_xs()
                    .text_color(rgb(p.muted_text))
                    .child("dB"),
            )
        })
        .child(
            div()
                .absolute()
                .left(px(gutter))
                .right(px(gutter))
                .bottom_3()
                .h(px(19.0))
                .children(
                    EQ_FREQUENCIES_HZ
                        .into_iter()
                        .enumerate()
                        .filter(|(index, _)| width >= 610.0 || index % 2 == 0 || *index == 9)
                        .filter(|(index, _)| width >= 430.0 || *index != 8)
                        .map(|(i, hz)| {
                            div()
                                .absolute()
                                .left(gpui::relative(i as f32 / 9.0))
                                .ml(px(-28.0))
                                .w(px(56.0))
                                .text_center()
                                .text_xs()
                                .text_color(rgb(p.muted_text))
                                .child(frequency_label(hz))
                        }),
                ),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |app, event: &gpui::MouseDownEvent, _, cx| {
                let plot = Plot::new(hit_test.get(), gutter);
                let Some(band) = plot.band_at(event.position) else {
                    return;
                };
                app.store.eq_hover_band = Some(band);
                if event.click_count > 1 {
                    edit_eq(app, &drag_editor, cx, |eq| set_band(eq, band, 0.0));
                    return;
                }
                let eq = drag_editor
                    .read(cx)
                    .pending
                    .as_ref()
                    .unwrap_or(&app.store.playback.eq);
                let gains = eq.bands_db.map(clamp_gain);
                let original = gains[band];
                drag_editor.update(cx, |editor, _| editor.original_gain = Some(original));
                app.store.eq_dragging_band = Some(band);
                app.store.eq_live_gains = gains;
                app.store.eq_live_gains[band] = plot.gain_at(event.position.y);
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(move |app, event: &MouseMoveEvent, _, cx| {
            if app.store.eq_dragging_band.is_none() {
                let band = Plot::new(hover_bounds.get(), gutter).band_at(event.position);
                if app.store.eq_hover_band != band {
                    app.store.eq_hover_band = band;
                    cx.notify();
                }
            }
        }))
        .on_hover(cx.listener(|app, hovered: &bool, _, cx| {
            if !hovered && app.store.eq_hover_band.take().is_some() {
                cx.notify();
            }
        }))
}

fn set_band(eq: &mut EqSettings, band: usize, gain: f32) {
    eq.bands_db[band] = clamp_gain(gain);
    eq.preset = "Custom".to_owned();
}

fn paint_graph(
    plot: Plot,
    gains: &[f32; 10],
    selected: Option<usize>,
    p: RytmThemePalette,
    window: &mut Window,
) {
    let accent: Hsla = rgb(p.accent).into();
    let border: Hsla = rgb(p.border_strong).into();
    for gain in MARKS {
        let color = if gain == 0.0 {
            accent.opacity(0.46)
        } else {
            border.opacity(0.52)
        };
        window.paint_quad(fill(
            Bounds::new(
                point(plot.area.left(), plot.y(gain)),
                size(plot.area.size.width, px(1.0)),
            ),
            color,
        ));
    }
    for index in 0..gains.len() {
        let color = if selected == Some(index) {
            accent.opacity(0.38)
        } else {
            border.opacity(0.42)
        };
        window.paint_quad(fill(
            Bounds::new(
                point(plot.x(index as f32), plot.area.top()),
                size(px(1.0), plot.area.size.height),
            ),
            color,
        ));
    }
    let tangents = monotone_tangents(gains);
    let first = point(plot.x(0.0), plot.y(gains[0]));
    let baseline = plot.y(0.0);
    let mut curve = PathBuilder::stroke(px(2.4));
    let mut under = PathBuilder::fill();
    curve.move_to(first);
    under.move_to(point(first.x, baseline));
    under.line_to(first);
    for segment in 0..gains.len() - 1 {
        for slice in 1..=12 {
            let t = slice as f32 / 12.0;
            let next = point(
                plot.x(segment as f32 + t),
                plot.y(sample_gain_with_tangents(gains, &tangents, segment, t)),
            );
            curve.line_to(next);
            under.line_to(next);
        }
    }
    under.line_to(point(plot.area.right(), baseline));
    under.close();
    if let Ok(path) = under.build() {
        window.paint_path(path, accent.opacity(0.17));
    }
    if let Ok(path) = curve.build() {
        window.paint_path(path, accent);
    }
    for (i, gain) in gains.iter().enumerate() {
        let at = point(plot.x(i as f32), plot.y(*gain));
        let active = selected == Some(i);
        disk(
            at,
            if active { 12.0 } else { 8.0 },
            accent.opacity(if active { 0.23 } else { 0.12 }),
            window,
        );
        disk(at, if active { 6.0 } else { 4.5 }, accent, window);
        disk(
            at,
            if active { 3.0 } else { 2.5 },
            rgb(p.well).into(),
            window,
        );
    }
}

fn disk(center: Point<Pixels>, radius: f32, color: Hsla, window: &mut Window) {
    let radius = px(radius);
    window.paint_quad(
        fill(
            Bounds::new(
                center - point(radius, radius),
                size(radius * 2.0, radius * 2.0),
            ),
            color,
        )
        .corner_radii(radius),
    );
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct EnergyBands {
    low: f32,
    mid: f32,
    high: f32,
    previewing: bool,
}

fn sanitize_unit(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn mean_gain_delta(baseline: &[f32; 10], live: &[f32; 10], range: std::ops::Range<usize>) -> f32 {
    let count = range.len();
    if count == 0 {
        return 0.0;
    }
    let sum: f32 = range
        .map(|i| clamp_gain(live[i]) - clamp_gain(baseline[i]))
        .sum();
    sum / count as f32
}

fn apply_db_gain(level: f32, delta_db: f32) -> f32 {
    let base = sanitize_unit(level);
    if !delta_db.is_finite() {
        return base;
    }
    let scale = 10.0_f32.powf(delta_db / 20.0);
    if scale.is_finite() {
        (base * scale).clamp(0.0, 1.0)
    } else {
        base
    }
}

fn compute_energy_bands(
    measured: (f32, f32, f32),
    baseline_gains: &[f32; 10],
    live_gains: &[f32; 10],
    dragging: bool,
) -> EnergyBands {
    let base_low = sanitize_unit(measured.0);
    let base_mid = sanitize_unit(measured.1);
    let base_high = sanitize_unit(measured.2);

    let live_differs = baseline_gains
        .iter()
        .zip(live_gains.iter())
        .any(|(&b, &l)| (clamp_gain(l) - clamp_gain(b)).abs() > 1e-3);

    if !dragging && !live_differs {
        return EnergyBands {
            low: base_low,
            mid: base_mid,
            high: base_high,
            previewing: false,
        };
    }

    let low_db = mean_gain_delta(baseline_gains, live_gains, 0..3);
    let mid_db = mean_gain_delta(baseline_gains, live_gains, 3..7);
    let high_db = mean_gain_delta(baseline_gains, live_gains, 7..10);

    EnergyBands {
        low: apply_db_gain(base_low, low_db),
        mid: apply_db_gain(base_mid, mid_db),
        high: apply_db_gain(base_high, high_db),
        previewing: true,
    }
}

fn energy_synergy_strip(
    energy: EnergyBands,
    width: f32,
    app: &UltraFastApp,
) -> impl IntoElement + use<> {
    let p = active_palette(app);
    let store = &app.store;
    let active_track_id = store.playback.current_track.as_ref().map(|t| t.id.as_str());
    let waveform = store
        .waveform
        .as_deref()
        .filter(|wf| active_track_id.is_none_or(|id| wf.track_id == id));

    let bpm = waveform
        .and_then(|wf| wf.map.bpm)
        .filter(|v| v.is_finite() && *v > 0.0);
    let dynamic_range = waveform
        .and_then(|wf| wf.map.dynamic_range_db)
        .filter(|v| v.is_finite() && *v >= 0.0);
    let section = waveform.and_then(|wf| {
        store
            .waveform_frame
            .section_kind
            .or_else(|| wf.section_at(store.playback_position_ms()).map(|s| s.kind))
    });
    let has_telemetry = bpm.is_some() || dynamic_range.is_some() || section.is_some();
    let stacked = width < 720.0;

    let meter_column = div()
        .flex_1()
        .min_w(px(200.0))
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(rgb(p.secondary_text))
                                .child(store.t("3-Band Energy", "3バンドエネルギー")),
                        )
                        .when(energy.previewing, |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .rounded_full()
                                    .px_2()
                                    .py(px(1.0))
                                    .text_size(px(10.0))
                                    .line_height(px(14.0))
                                    .font_semibold()
                                    .bg(rgb(p.warning).alpha(0.14))
                                    .border_1()
                                    .border_color(rgb(p.warning).alpha(0.30))
                                    .text_color(rgb(if p.dark { p.warning } else { p.foreground }))
                                    .child(store.t("Preview", "プレビュー")),
                            )
                        }),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(p.muted_text))
                        .child(format!(
                            "L {:.0}% · M {:.0}% · H {:.0}%",
                            energy.low * 100.0,
                            energy.mid * 100.0,
                            energy.high * 100.0,
                        )),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .h(px(38.0))
                        .w(px(30.0))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .justify_between()
                        .text_size(px(10.0))
                        .line_height(px(10.0))
                        .text_color(rgb(p.muted_text))
                        .child("Low")
                        .child("Mid")
                        .child("High"),
                )
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, (), window, _| {
                            waveform::paint_energy_meters(
                                bounds,
                                energy.low,
                                energy.mid,
                                energy.high,
                                &p,
                                window,
                            );
                        },
                    )
                    .flex_1()
                    .h(px(38.0)),
                ),
        );

    div()
        .id("eq-energy-strip")
        .w_full()
        .px_3()
        .py_2()
        .rounded(px(8.0))
        .bg(rgb(p.elevated))
        .border_1()
        .border_color(rgb(p.border))
        .flex()
        .gap_3()
        .when(stacked, |row| row.flex_col())
        .when(!stacked, |row| row.items_center().justify_between())
        .child(meter_column)
        .when(has_telemetry, |strip| {
            strip.child(
                div()
                    .flex_none()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .when_some(bpm, |row, value| {
                        row.child(badge(
                            format!("{:.0} BPM", value.round()),
                            p.secondary_accent,
                            p,
                        ))
                    })
                    .when_some(dynamic_range, |row, value| {
                        row.child(badge(format!("DR {value:.1} dB"), p.accent, p))
                    })
                    .when_some(section, |row, kind| {
                        row.child(hsla_badge(
                            waveform::section_label(kind, store.locale == Locale::Ja),
                            waveform::section_accent_color(&p, kind),
                            p,
                        ))
                    }),
            )
        })
}

fn band_controls(
    gains: [f32; 10],
    width: f32,
    app: &UltraFastApp,
    editor: &Entity<EqEditor>,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let p = active_palette(app);
    div()
        .flex()
        .flex_wrap()
        .gap_1()
        .children(EQ_FREQUENCIES_HZ.into_iter().enumerate().map(|(band, hz)| {
            let frequency = frequency_label(hz);
            let gain = gains[band];
            let buttons = [-0.5, 0.5].into_iter().enumerate().map(|(index, step)| {
                let editor = editor.clone();
                let label = if index == 0 {
                    app.store.t("Decrease", "下げる")
                } else {
                    app.store.t("Increase", "上げる")
                };
                Button::new((
                    if index == 0 {
                        "eq-band-minus"
                    } else {
                        "eq-band-plus"
                    },
                    band,
                ))
                .xsmall()
                .compact()
                .ghost()
                .label(if index == 0 { "−" } else { "+" })
                .accessibility_label(format!("{frequency} · {label}"))
                .disabled(if index == 0 {
                    gain <= -LIMIT
                } else {
                    gain >= LIMIT
                })
                .on_click(cx.listener(move |app, _, _, cx| {
                    edit_eq(app, &editor, cx, |eq| {
                        let gain = eq.bands_db[band] + step;
                        set_band(eq, band, gain);
                    })
                }))
            });
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(if width < 840.0 { 78.0 } else { 68.0 }))
                .items_center()
                .gap_1()
                .p_1()
                .rounded(px(6.0))
                .bg(rgb(p.elevated))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(p.secondary_text))
                        .child(frequency.clone()),
                )
                .child(
                    div()
                        .text_xs()
                        .font_semibold()
                        .text_color(rgb(p.accent))
                        .child(format!("{gain:+.1} dB")),
                )
                .child(div().flex().gap_1().children(buttons))
        }))
}

fn signal_path(app: &UltraFastApp) -> Div {
    let p = active_palette(app);
    let store = &app.store;
    let mut panel = card(p).flex_1().gap_3();
    let path = store.playback.signal_path.as_ref();
    let title = div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .font_semibold()
                .child(store.t("Signal Path", "シグナルパス")),
        )
        .when_some(path, |view, path| {
            let (label, color) = match path.overall_tier.as_str() {
                "lossless" => (store.t("Lossless", "ロスレス"), p.secondary_accent),
                "enhanced" => (store.t("Enhanced", "高品質 DSP"), p.accent),
                "high" => (store.t("High", "高品質"), p.accent),
                _ => (store.t("Source", "ソース"), p.muted_text),
            };
            view.child(badge(label, color, p))
        });
    panel = panel.child(title);
    let Some(path) = path else {
        return panel.child(div().text_sm().text_color(rgb(p.muted_text)).child(store.t(
            "Play audio to see its signal path.",
            "音声を再生するとシグナルパスが表示されます。",
        )));
    };
    let endpoint = |label, detail: String| {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .min_w_0()
            .child(div().text_xs().text_color(rgb(p.muted_text)).child(label))
            .child(div().text_sm().font_semibold().child(detail))
    };
    panel
        .child(endpoint(
            store.t("Source", "入力"),
            path.source_summary.clone(),
        ))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .children(path.stages.iter().map(|stage| {
                    let color = match stage.quality_tier.as_str() {
                        "lossless" => p.secondary_accent,
                        "enhanced" | "high" => p.accent,
                        _ => p.muted_text,
                    };
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .pt_1()
                                .text_color(rgb(p.muted_text))
                                .child("→"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .items_start()
                                .gap_1()
                                .child(badge(stage.name.clone(), color, p))
                                .child(
                                    div()
                                        .max_w(px(210.0))
                                        .text_xs()
                                        .text_color(rgb(p.secondary_text))
                                        .child(stage.detail.clone()),
                                ),
                        )
                })),
        )
        .child(endpoint(
            store.t("Output device", "出力デバイス"),
            store
                .playback
                .output_device
                .as_deref()
                .filter(|name| !name.is_empty())
                .map_or_else(
                    || path.output_summary.clone(),
                    |name| format!("{name} · {}", path.output_summary),
                ),
        ))
}

#[derive(Default)]
struct LoudnessMotion {
    previous_frame: Option<Instant>,
    displayed: [Option<f32>; 5],
}

impl LoudnessMotion {
    fn update(
        &mut self,
        readings: [Option<f32>; 5],
        now: Instant,
        animate: bool,
    ) -> [Option<f32>; 5] {
        let elapsed = self
            .previous_frame
            .replace(now)
            .map_or(0.0, |previous| now.duration_since(previous).as_secs_f32());
        let blend = 1.0 - (-elapsed * 15.0).exp();
        for (index, (displayed, reading)) in self.displayed.iter_mut().zip(readings).enumerate() {
            *displayed = reading.map(|reading| match *displayed {
                Some(previous) if animate && (index != 2 || reading < previous) => {
                    previous + (reading - previous) * blend
                }
                _ => reading,
            });
        }
        self.displayed
    }
}

fn loudness(app: &UltraFastApp, window: &mut Window, cx: &mut Context<UltraFastApp>) -> Div {
    let p = active_palette(app);
    let store = &app.store;
    let live = store.playback.loudness;
    let tracks = [
        (
            store.t("Momentary LUFS", "瞬間 LUFS"),
            live.map(|v| v.momentary_lufs),
            -60.0,
            0.0,
        ),
        (
            store.t("Short-term LUFS", "短期 LUFS"),
            live.map(|v| v.short_term_lufs),
            -60.0,
            0.0,
        ),
        (
            store.t("True Peak dBTP", "トゥルーピーク dBTP"),
            live.map(|v| v.true_peak_dbtp),
            -24.0,
            3.0,
        ),
        (
            store.t("Headroom dB", "ヘッドルーム dB"),
            live.map(|v| v.headroom_db),
            0.0,
            24.0,
        ),
        (
            store.t("Track LKFS", "トラック LKFS"),
            live.and_then(|v| v.track_lkfs),
            -60.0,
            0.0,
        ),
    ];
    let motion = window.use_state(cx, |_, _| LoudnessMotion::default());
    let animate =
        store.playback.status == rytm_core::PlaybackStatus::Playing && !cx.reduce_motion();
    let readings = tracks.map(|(_, reading, _, _)| reading.filter(|v| v.is_finite()));
    let displayed = motion.update(cx, |state, _| {
        state.update(readings, Instant::now(), animate)
    });
    card(p)
        .flex_1()
        .gap_3()
        .child(
            div()
                .font_semibold()
                .child(store.t("EBU R128 Loudness", "EBU R128 ラウドネス")),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .children(
                    tracks
                        .into_iter()
                        .enumerate()
                        .map(|(i, (label, _, min, max))| {
                            meter(label, readings[i], displayed[i], min, max, i == 2, p)
                        }),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_xs()
                .child(badge("−1.0 dBTP", p.warning, p))
                .child(badge("0 dBTP", p.danger, p)),
        )
}

fn meter(
    title: &'static str,
    value: Option<f32>,
    displayed: Option<f32>,
    min: f32,
    max: f32,
    peak: bool,
    p: RytmThemePalette,
) -> Div {
    let ratio = |reading: f32| ((reading - min) / (max - min)).clamp(0.0, 1.0);
    let length = displayed.map_or(0.0, ratio);
    let color = if peak && value.is_some_and(|v| v >= 0.0) {
        p.danger
    } else if peak && value.is_some_and(|v| v >= -1.0) {
        p.warning
    } else {
        p.accent
    };
    let stops = [(-1.0, p.warning), (0.0, p.danger)].map(|(db, color)| (ratio(db), color));
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .text_xs()
                .child(div().text_color(rgb(p.secondary_text)).child(title))
                .child(
                    div()
                        .font_semibold()
                        .text_color(rgb(color))
                        .child(value.map_or_else(|| "—".to_owned(), |v| format!("{v:.1}"))),
                ),
        )
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    window.paint_quad(fill(bounds, rgb(p.well)).corner_radii(px(3.0)));
                    if length > 0.0 {
                        let bar = Bounds::new(
                            bounds.origin,
                            size(bounds.size.width * length, bounds.size.height),
                        );
                        let gradient = linear_gradient(
                            90.0,
                            linear_color_stop(rgb(p.secondary_accent).alpha(0.67), 0.0),
                            linear_color_stop(rgb(color), 1.0),
                        );
                        window.paint_quad(fill(bar, gradient).corner_radii(px(3.0)));
                    }
                    if peak {
                        for (ratio, color) in stops {
                            let marker = Bounds::new(
                                point(bounds.left() + bounds.size.width * ratio, bounds.top()),
                                size(px(1.5), bounds.size.height),
                            );
                            window.paint_quad(fill(marker, rgb(color)));
                        }
                    }
                },
            )
            .w_full()
            .h(px(6.0)),
        )
}

fn dsp_controls(
    eq: &EqSettings,
    width: f32,
    app: &UltraFastApp,
    editor: &Entity<EqEditor>,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let p = active_palette(app);
    let store = &app.store;
    let crossfeed = [
        ("off", store.t("Off", "オフ")),
        ("jmeier", "Jan Meier"),
        ("cmoy", "Chu Moy"),
    ]
    .into_iter()
    .chain(
        (eq.crossfeed == "default").then_some(("default", store.t("BS2B Default", "BS2B 標準"))),
    );
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .font_semibold()
                .child(store.t("DSP Controls", "DSP 設定")),
        )
        .child(
            div()
                .flex()
                .gap_4()
                .when(width < 820.0, |row| row.flex_col())
                .child(
                    card(p)
                        .flex_1()
                        .gap_4()
                        .child(eq_switch(
                            "eq-normalization",
                            store.t("Loudness Normalization", "ラウドネス正規化"),
                            eq.loudness_norm,
                            editor,
                            cx,
                            |eq, value| eq.loudness_norm = value,
                        ))
                        .child(eq_switch(
                            "eq-headroom",
                            store.t("Auto Headroom", "オートヘッドルーム"),
                            eq.auto_headroom,
                            editor,
                            cx,
                            |eq, value| eq.auto_headroom = value,
                        ))
                        .child(eq_switch(
                            "eq-limiter",
                            store.t("True-Peak Limiter", "True-Peak リミッター"),
                            eq.true_peak_limiter,
                            editor,
                            cx,
                            |eq, value| eq.true_peak_limiter = value,
                        )),
                )
                .child(
                    card(p)
                        .flex_1()
                        .gap_4()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .child(store.t("BS2B Crossfeed", "BS2B クロスフィード")),
                                )
                                .child(div().flex().flex_wrap().gap_1().children(
                                    crossfeed.enumerate().map(|(i, (mode, label))| {
                                        let editor = editor.clone();
                                        Button::new(("eq-crossfeed", i))
                                            .small()
                                            .rounded_full()
                                            .label(label)
                                            .when(eq.crossfeed == mode, Button::primary)
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                edit_eq(app, &editor, cx, |eq| {
                                                    eq.crossfeed = mode.to_owned()
                                                });
                                            }))
                                    }),
                                )),
                        )
                        .child(
                            card(p)
                                .flex_1()
                                .gap_4()
                                .child(stepper(
                                    "eq-crossfade",
                                    store.t("Crossfade", "クロスフェード"),
                                    "s",
                                    eq.crossfade_secs,
                                    |eq| &mut eq.crossfade_secs,
                                    app,
                                    editor,
                                    cx,
                                ))
                                .child(stepper(
                                    "eq-sub-bass",
                                    store.t("Sub-Bass Boost", "サブベースブースト"),
                                    "dB",
                                    eq.bass_boost,
                                    |eq| &mut eq.bass_boost,
                                    app,
                                    editor,
                                    cx,
                                )),
                        ),
                ),
        )
}

#[allow(clippy::too_many_arguments)]
fn stepper(
    id: &'static str,
    label: &'static str,
    unit: &'static str,
    value: f32,
    field: fn(&mut EqSettings) -> &mut f32,
    app: &UltraFastApp,
    editor: &Entity<EqEditor>,
    cx: &Context<UltraFastApp>,
) -> Div {
    let buttons = [-1.0, 1.0].into_iter().enumerate().map(|(i, delta)| {
        let editor = editor.clone();
        let action = if i == 0 {
            app.store.t("Decrease", "下げる")
        } else {
            app.store.t("Increase", "上げる")
        };
        Button::new((id, i))
            .small()
            .label(if i == 0 { "−" } else { "+" })
            .accessibility_label(format!("{action} · {label}"))
            .disabled(if i == 0 { value <= 0.0 } else { value >= LIMIT })
            .on_click(cx.listener(move |app, _, _, cx| {
                edit_eq(app, &editor, cx, |eq| {
                    let value = field(eq);
                    *value = if value.is_finite() {
                        (*value + delta).clamp(0.0, LIMIT)
                    } else {
                        0.0
                    };
                })
            }))
    });
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(div().text_sm().font_semibold().child(label))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(badge(
                    format!("{value:.1} {unit}"),
                    active_palette(app).accent,
                    active_palette(app),
                ))
                .children(buttons),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelling_a_drag_restores_the_latest_pending_edit_and_allows_a_new_drag() {
        use std::sync::Arc;

        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let backend = Arc::new(rytm_server::MockBackend::new(std::env::temp_dir()));
        let mut store = AppStore::new(&crate::GpuiDesktopConfig {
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
        let mut pending = store.playback.eq.clone();
        set_band(&mut pending, 2, 4.0);
        let mut editor = EqEditor {
            pending: Some(pending.clone()),
            saving: true,
            original_gain: Some(4.0),
            _activation: Subscription::new(|| {}),
        };
        store.eq_dragging_band = Some(2);
        store.eq_hover_band = Some(2);
        store.eq_live_gains[2] = -7.0;

        assert!(editor.cancel_drag(&mut store));
        assert_eq!(editor.original_gain, None);
        assert_eq!(store.eq_dragging_band, None);
        assert_eq!(store.eq_hover_band, None);
        assert_eq!(store.eq_live_gains, pending.bands_db);
        assert_eq!(store.eq_preset_name, pending.preset);
        assert_eq!(editor.pending.as_ref(), Some(&pending));
        assert!(editor.saving);
        assert!(!editor.cancel_drag(&mut store));

        editor.pending = None;
        editor.original_gain = Some(store.playback.eq.bands_db[5]);
        store.eq_dragging_band = Some(5);
        store.eq_live_gains[5] = 9.0;
        assert!(editor.cancel_drag(&mut store));
        assert_eq!(store.eq_live_gains, store.playback.eq.bands_db);
    }

    #[test]
    fn loudness_smoothing_preserves_peak_attack_and_missing_values() {
        let mut meter = LoudnessMotion::default();
        let now = Instant::now();
        let frame = std::time::Duration::from_millis(16);
        assert_eq!(meter.update([Some(-20.0); 5], now, true), [Some(-20.0); 5]);
        let next = meter.update(
            [Some(-10.0), Some(-15.0), Some(0.1), Some(0.0), None],
            now + frame,
            true,
        );
        assert!((-20.0..-10.0).contains(&next[0].unwrap()));
        assert_eq!(next[2], Some(0.1));
        assert_eq!(next[4], None);
    }

    #[test]
    fn monotone_spline_hits_every_band_and_has_zero_overshoot() {
        let gains = [-6.0, -3.0, 1.0, 5.0, -4.0, 6.0, 3.0, 2.0, 0.0, -1.0];
        for i in 0..9 {
            assert_eq!(sample_gain(&gains, i, 0.0), gains[i]);
            assert_eq!(sample_gain(&gains, i, 1.0), gains[i + 1]);
            assert_eq!(sample_gain(&[3.5; 10], i, 0.37), 3.5);
            let lo = gains[i].min(gains[i + 1]) - 1e-5;
            let hi = gains[i].max(gains[i + 1]) + 1e-5;
            for step in 1..12 {
                let y = sample_gain(&gains, i, step as f32 / 12.0);
                assert!(
                    (lo..=hi).contains(&y),
                    "monotone sample {y} exited [{lo}, {hi}] at seg {i}"
                );
            }
        }
        // Sharp single-band peak must leave flat neighboring segments strictly 0.0.
        let mut spike = [0.0; 10];
        spike[4] = 12.0;
        for seg in [0, 1, 2, 5, 6, 7, 8] {
            for step in 0..=12 {
                assert_eq!(sample_gain(&spike, seg, step as f32 / 12.0), 0.0);
            }
        }
    }

    #[test]
    fn band_at_snaps_across_midpoints_without_dead_gaps() {
        let plot = Plot::new(
            Bounds::new(point(px(0.0), px(0.0)), size(px(996.0), px(264.0))),
            48.0,
        );
        // Between band 0 and band 1 (midpoint ~49.8px + gutter 48 = 97.8px): must snap without gaps.
        let mid_01 = point((plot.x(0.0) + plot.x(1.0)) * 0.5, plot.y(0.0));
        assert!(plot.band_at(mid_01).is_some());
        let near_3 = point(plot.x(3.0) + px(18.0), plot.y(0.0));
        assert_eq!(plot.band_at(near_3), Some(3));
        assert_eq!(
            plot.band_at(point(plot.x(0.0), plot.area.top() - px(40.0))),
            None
        );
    }

    #[test]
    fn clamps_drag_gains_and_monotonic_bounds() {
        let gains = [-12.0, 12.0, 12.0, -12.0, 12.0, -12.0, -12.0, 12.0, 0.0, 0.0];
        assert_eq!(sample_gain(&gains, 1, 0.5), LIMIT);
        assert_eq!(sample_gain(&gains, 5, 0.5), -LIMIT);
        assert_eq!(gain_from_unit_y(-1.0), LIMIT);
        assert_eq!(gain_from_unit_y(2.0), -LIMIT);
        assert_eq!(gain_from_unit_y(0.5), 0.0);
        assert_eq!(gain_from_unit_y(0.375), 3.0);
        assert_eq!(clamp_gain(f32::NAN), 0.0);
    }

    #[test]
    fn energy_drag_preview_scales_clamps_and_sanitizes_nan() {
        let flat = [0.0; 10];
        let idle = compute_energy_bands((0.4, 0.5, 0.3), &flat, &flat, false);
        assert!(!idle.previewing);
        assert_eq!((idle.low, idle.mid, idle.high), (0.4, 0.5, 0.3));

        let mut boosted_low = flat;
        boosted_low[0] = 12.0;
        boosted_low[1] = 12.0;
        boosted_low[2] = 12.0;
        let boosted = compute_energy_bands((0.4, 0.5, 0.3), &flat, &boosted_low, true);
        assert!(boosted.previewing);
        assert_eq!(boosted.low, 1.0);
        assert!((boosted.mid - 0.5).abs() < 1e-6);
        assert!((boosted.high - 0.3).abs() < 1e-6);

        let mut cut_low = flat;
        cut_low[0] = -12.0;
        cut_low[1] = -12.0;
        cut_low[2] = -12.0;
        let attenuated = compute_energy_bands((0.8, 0.5, 0.6), &flat, &cut_low, true);
        let expected_low = 0.8 * 10.0_f32.powf(-12.0 / 20.0);
        assert!(attenuated.previewing);
        assert!((attenuated.low - expected_low).abs() < 1e-5);
        assert!(attenuated.low > 0.0 && attenuated.low < 0.8);
        assert!((attenuated.mid - 0.5).abs() < 1e-6);
        assert!((attenuated.high - 0.6).abs() < 1e-6);

        let mut mid_high_shift = flat;
        mid_high_shift[3] = 6.0;
        mid_high_shift[4] = 6.0;
        mid_high_shift[5] = 6.0;
        mid_high_shift[6] = 6.0;
        mid_high_shift[7] = -6.0;
        mid_high_shift[8] = -6.0;
        mid_high_shift[9] = -6.0;
        let pending = compute_energy_bands((0.4, 0.4, 0.4), &flat, &mid_high_shift, false);
        assert!(pending.previewing);
        assert!((pending.low - 0.4).abs() < 1e-6);
        assert!(pending.mid > 0.4 && pending.mid <= 1.0);
        assert!(pending.high > 0.0 && pending.high < 0.4);

        let nan_gains = [f32::NAN; 10];
        let inf_gains = [f32::INFINITY; 10];
        let safe = compute_energy_bands(
            (f32::NAN, f32::INFINITY, -2.5),
            &nan_gains,
            &inf_gains,
            true,
        );
        assert!(safe.low.is_finite() && (0.0..=1.0).contains(&safe.low));
        assert!(safe.mid.is_finite() && (0.0..=1.0).contains(&safe.mid));
        assert!(safe.high.is_finite() && (0.0..=1.0).contains(&safe.high));
        assert_eq!((safe.low, safe.mid, safe.high), (0.0, 0.0, 0.0));
    }
}
