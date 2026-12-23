mod monitor;
mod panels;

use std::{cell::Cell, rc::Rc, time::Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Bounds, Context, CursorStyle, DispatchPhase, Div, Entity, Hsla, InteractiveElement,
    IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement, PathBuilder, Pixels,
    Point, Rgba, StatefulInteractiveElement, Styled, Subscription, Window, canvas, div, fill,
    point, px, relative, rgb, size,
};
use gpui_component::{
    Disableable, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    switch::Switch,
};
use rytm_core::{EQ_FREQUENCIES_HZ, EqSettings, GlassMode, PlaybackStatus, copilot::EqStatus};

use self::monitor::{Curve, CurveMemory, Hearing, Layout, Recall, Side, ZONES, zone_span};
use super::stage::active_palette;
use crate::{
    app::UltraFastApp,
    components::{
        page::{PageHeader, space},
        parts::{chip, corners},
        waveform,
    },
    glass::{self, Surface},
    i18n::{Locale, Text, tr_pair},
    icons::{IconName, icon},
    state::AppStore,
    theme::{RytmThemePalette, veil},
};

const LIMIT: f32 = 12.0;
const PLOT_TOP: f32 = 30.0;
const PLOT_BOTTOM: f32 = 46.0;
const MARKS: [f32; 5] = [12.0, 6.0, 0.0, -6.0, -12.0];
/// The preset name the settings carry once a band has been moved by hand.
const CUSTOM: &str = "Custom";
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
    memory: CurveMemory,
    _activation: Subscription,
}

impl EqEditor {
    /// The settings an edit starts from: the newest unsaved ones, else the saved ones.
    fn base(&self, saved: &EqSettings) -> EqSettings {
        self.pending.clone().unwrap_or_else(|| saved.clone())
    }

    fn stage(&mut self, saved: &EqSettings, edit: impl FnOnce(&mut EqSettings)) -> EqSettings {
        let mut eq = self.base(saved);
        let before = Curve::of(&eq);
        edit(&mut eq);
        if Curve::of(&eq) != before {
            self.memory.edited(&before);
        }
        eq
    }

    fn stage_recall(&mut self, saved: &EqSettings) -> Option<EqSettings> {
        let mut eq = self.base(saved);
        self.memory.recall(&Curve::of(&eq))?.apply(&mut eq);
        Some(eq)
    }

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
        memory: CurveMemory::default(),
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
    let meters = read_meters(app, window, cx);
    let eq = editor.read(cx).base(&app.store.playback.eq);
    let dragging = app.store.eq_dragging_band.is_some();
    let gains = if dragging {
        app.store.eq_live_gains
    } else {
        eq.bands_db
    }
    .map(clamp_gain);
    let hearing = Hearing::of(&eq, audition(&app.store));
    let curve = CurveView {
        gains,
        selected: app.store.eq_dragging_band.or(app.store.eq_hover_band),
        applied: hearing.curve_applied(),
    };
    let energy = EnergyBands::for_curve(
        (
            app.store.waveform_frame.bass,
            app.store.waveform_frame.mid,
            app.store.waveform_frame.high,
        ),
        &app.store.playback.eq.bands_db,
        curve,
        dragging,
    );
    let skin = Skin::of(app);
    let layout = Layout::new(
        app.content_width(window),
        window.viewport_size().height.into(),
        skin.glass.is_some(),
    );
    let p = skin.p;
    let store = &app.store;
    let recall = editor.read(cx).memory.offer(&Curve::of(&eq));
    let preset_name = if let Some(pending) = &editor.read(cx).pending {
        pending.preset.as_str()
    } else if store.eq_preset_name.is_empty() {
        &eq.preset
    } else {
        &store.eq_preset_name
    };
    let caption = hearing.curve_caption();
    let note = || {
        div()
            .min_w_0()
            .text_xs()
            .text_color(rgb(p.muted_text))
            .child(store.t(caption.0, caption.1))
    };

    let frame = layout.frame;
    let header = PageHeader::new(store.tr(Text::Eq), &p)
        .beside(Some(panels::compare(hearing, app, &editor, cx)))
        .line(Some(store.t(
            "Changes apply right away and are saved automatically.",
            "変更はすぐ音に反映され、自動で保存されます。",
        )));
    let controls = skin
        .card()
        .w(px(layout.curve))
        .flex_none()
        .gap(px(space::M))
        .child(panels::monitor(&eq, hearing, app))
        .child(presets(
            preset_name,
            recall,
            layout.curve >= 800.0,
            app,
            &editor,
            cx,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .h(px(28.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .flex()
                                .items_baseline()
                                .gap(px(space::M))
                                .child(div().flex_none().font_semibold().child(
                                    if layout.compact() {
                                        store.t("Gain (dB)", "ゲイン (dB)")
                                    } else {
                                        store.t("Gain curve", "ゲインカーブ")
                                    },
                                ))
                                .when(!layout.compact(), |line| line.child(note().truncate())),
                        )
                        .when_some(curve.selected, |view, band| {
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
                .when(layout.compact(), |view| view.child(note())),
        )
        .child(graph(curve, layout, skin, store.locale, &editor, cx))
        .child(band_controls(gains, layout, app, &editor, cx).mt(px(-space::S)));
    let extras = div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(space::XL))
        .min_w_0()
        .when_some(layout.side, |view, width| view.w(px(width)).flex_none())
        .child(
            skin.card()
                .gap(px(space::L))
                .child(energy_synergy_strip(energy, layout, app))
                .child(stepper(
                    "eq-sub-bass",
                    store.t(
                        "Sub-bass boost (below about 80 Hz)",
                        "サブベースブースト（約 80 Hz 以下）",
                    ),
                    "dB",
                    eq.bass_boost,
                    |eq| &mut eq.bass_boost,
                    app,
                    &editor,
                    cx,
                )),
        )
        .child(
            skin.card()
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
                        .child(div().text_xs().text_color(rgb(p.muted_text)).child(store.t(
                            "Analyze on this device and preview before applying.",
                            "端末で原音を解析。試聴してから適用できます。",
                        ))),
                )
                .child(
                    div().flex().items_center().flex_wrap().gap_2().children(
                        super::copilot::TRACK_MATCHES
                            .into_iter()
                            .filter_map(|(id, en, ja)| {
                                let item = rytm_core::copilot::sample(id)?.localized(store.locale);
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
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            super::copilot::suggest_eq(app, id, window, cx)
                                        })),
                                )
                            }),
                    ),
                ),
        );
    let protection = panels::clip_guard(&eq, hearing, meters, app, &editor, cx);
    let loudness = panels::loudness(&eq, meters, app, &editor, cx);
    let signal = panels::signal_path(app);
    let more = panels::more(&eq, app, &editor, cx);
    let page = frame.begin(
        div()
            .id("eq-studio")
            .size_full()
            .overflow_y_scroll()
            .when_some(skin.page_fill(), |page, color| page.bg(color))
            .text_color(rgb(p.foreground)),
        header,
    );
    if layout.side.is_some() {
        page.child(
            div()
                .flex_none()
                .flex()
                .items_start()
                .gap(px(frame.gutter))
                .child(
                    div()
                        .w(px(layout.curve))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap(px(frame.section))
                        .child(controls)
                        .child(panel_row(layout, [loudness, signal])),
                )
                .child(extras.child(protection).child(more)),
        )
    } else {
        page.child(controls)
            .child(extras)
            .child(panel_row(layout, [protection, loudness]))
            .child(panel_row(layout, [signal, more]))
    }
}

/// The palette together with the glass mode in effect, so every surface follows one rule.
#[derive(Clone, Copy)]
struct Skin {
    p: RytmThemePalette,
    glass: Option<GlassMode>,
}

impl Skin {
    fn of(app: &UltraFastApp) -> Self {
        Self {
            p: active_palette(app),
            glass: glass::glass_mode(app),
        }
    }

    fn mode(self) -> GlassMode {
        self.glass.unwrap_or(GlassMode::Off)
    }

    /// Glass leaves the page open, so the shell's backdrop and reading wash show through.
    fn page_fill(self) -> Option<Rgba> {
        self.glass.is_none().then(|| rgb(self.p.canvas))
    }

    fn card(self) -> Div {
        let card = div().flex().flex_col().min_w_0().flex_none();
        match self.glass {
            None => card,
            Some(mode) => glass::glass_plate(
                card.p(px(Layout::CARD_PAD))
                    .rounded(px(corners(&self.p).panel))
                    .border_1(),
                mode,
                &self.p,
                Surface::Card,
            ),
        }
    }

    fn tile(self) -> Rgba {
        veil(self.p.elevated, self.mode(), 0.55)
    }

    fn well(self) -> Rgba {
        veil(self.p.well, self.mode(), 0.5)
    }
}

fn panel_row<const N: usize>(layout: Layout, panels: [Div; N]) -> Div {
    div()
        .flex()
        .flex_none()
        .items_start()
        .gap(px(layout.frame.gutter))
        .when(layout.stack_panels(), |row| row.flex_col())
        .children(panels.map(|panel| {
            if layout.stack_panels() {
                panel.w_full()
            } else {
                panel.flex_1()
            }
        }))
}

/// Tint and outline carry the colour. The label stays in the foreground colour, which keeps its
/// contrast on glass and does not lean on hue alone.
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
        .text_color(rgb(p.foreground))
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
        .text_color(rgb(p.foreground))
        .child(text.into())
}

fn presets(
    preset_name: &str,
    recall: Option<Recall>,
    // The way back would start a second row in a narrow window, and that would move the graph.
    names_the_way_back: bool,
    app: &UltraFastApp,
    editor: &Entity<EqEditor>,
    cx: &Context<UltraFastApp>,
) -> Div {
    let store = &app.store;
    let p = active_palette(app);
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(space::S))
        .gap_y(px(space::M))
        .children(
            PRESETS
                .into_iter()
                .enumerate()
                .map(|(i, (name, ja, bands))| {
                    let editor = editor.clone();
                    let accent = rgb(p.accent);
                    chip(
                        ("eq-preset", i),
                        store.t(name, ja),
                        preset_name == name,
                        accent,
                        &p,
                    )
                    .tab_index(0)
                    .focus_visible(move |s| s.border_color(accent).bg(accent.alpha(0.25)))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        edit_eq(app, &editor, cx, |eq| {
                            eq.preset = name.to_owned();
                            eq.bands_db = bands;
                        });
                    }))
                }),
        )
        .when_some(own_curve_name(preset_name, store.locale), |row, name| {
            row.child(badge(name, p.accent, p))
        })
        .when_some(recall, |row, recall| {
            let editor = editor.clone();
            let label = recall.label();
            row.child(
                Button::new("eq-recall")
                    .small()
                    .ghost()
                    .icon(icon(match recall {
                        Recall::Before => IconName::Undo2,
                        Recall::After => IconName::Redo2,
                    }))
                    .when(names_the_way_back, |button| {
                        button.label(store.t(label.0, label.1))
                    })
                    .accessibility_label(store.t(label.0, label.1))
                    .tooltip(store.t(Recall::HINT.0, Recall::HINT.1))
                    .on_click(cx.listener(move |app, _, _, cx| recall_curve(app, &editor, cx))),
            )
        })
}

/// The name to show for a curve that is none of the presets, so the row never looks as if
/// nothing were selected.
fn own_curve_name(preset_name: &str, locale: Locale) -> Option<String> {
    if PRESETS.iter().any(|(name, _, _)| *name == preset_name) {
        None
    } else if preset_name == CUSTOM || preset_name.trim().is_empty() {
        Some(tr_pair(locale, "Custom", "カスタム").to_owned())
    } else {
        Some(preset_name.to_owned())
    }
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

fn audition(store: &AppStore) -> Option<EqStatus> {
    store.ai_listening.as_ref().map(|(_, status)| *status)
}

fn edit_eq(
    app: &mut UltraFastApp,
    editor: &Entity<EqEditor>,
    cx: &mut Context<UltraFastApp>,
    edit: impl FnOnce(&mut EqSettings),
) {
    let eq = editor.update(cx, |editor, _| editor.stage(&app.store.playback.eq, edit));
    commit_eq(app, editor, cx, eq);
}

fn recall_curve(app: &mut UltraFastApp, editor: &Entity<EqEditor>, cx: &mut Context<UltraFastApp>) {
    if let Some(eq) = editor.update(cx, |editor, _| editor.stage_recall(&app.store.playback.eq)) {
        commit_eq(app, editor, cx, eq);
    }
}

fn choose_side(
    app: &mut UltraFastApp,
    side: Side,
    editor: &Entity<EqEditor>,
    cx: &mut Context<UltraFastApp>,
) {
    let eq = editor.read(cx).base(&app.store.playback.eq);
    if let Some(next) = side.choose(&eq, Hearing::of(&eq, audition(&app.store))) {
        edit_eq(app, editor, cx, |eq| *eq = next);
    }
}

fn commit_eq(
    app: &mut UltraFastApp,
    editor: &Entity<EqEditor>,
    cx: &mut Context<UltraFastApp>,
    eq: EqSettings,
) {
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

/// The curve as the plot draws it.
#[derive(Clone, Copy)]
struct CurveView {
    gains: [f32; 10],
    selected: Option<usize>,
    /// False while the original sound or a Copilot audition plays in place of this curve.
    applied: bool,
}

fn graph(
    curve: CurveView,
    layout: Layout,
    skin: Skin,
    locale: Locale,
    editor: &Entity<EqEditor>,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let p = skin.p;
    let gutter = layout.gutter();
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
        .h(px(layout.graph_height))
        .flex_none()
        .overflow_hidden()
        .when(curve.selected.is_some(), |view| {
            view.cursor(CursorStyle::ResizeUpDown)
        })
        .child(
            canvas(
                move |bounds, _, _| canvas_bounds.set(bounds),
                move |bounds, (), window, _| {
                    paint_graph(Plot::new(bounds, gutter), curve, p, window);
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
        .child(
            div()
                .absolute()
                .left(px(gutter))
                .right(px(gutter))
                .top(px(6.0))
                .h(px(14.0))
                .children(ZONES.map(|(first, count, name)| {
                    let (start, end) = zone_span(first, count);
                    div()
                        .absolute()
                        .left(relative(start))
                        .w(relative(end - start))
                        .text_center()
                        .text_xs()
                        .line_height(px(14.0))
                        .text_color(rgb(p.muted_text))
                        .child(tr_pair(locale, name.0, name.1))
                })),
        )
        .children(MARKS.into_iter().enumerate().map(|(i, gain)| {
            div()
                .absolute()
                .left_2()
                .top(px(PLOT_TOP - 8.0
                    + i as f32 * (layout.graph_height - PLOT_TOP - PLOT_BOTTOM)
                        / 4.0))
                .text_xs()
                .text_color(rgb(p.muted_text))
                .child(if gain == 0.0 {
                    "0".into()
                } else {
                    format!("{gain:+.0}")
                })
        }))
        .when(!layout.compact(), |chart| {
            chart.child(
                div()
                    .absolute()
                    .left_2()
                    .top(px(space::XS))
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
                        .filter(|(index, _)| layout.shows_frequency(*index))
                        .map(|(i, hz)| {
                            div()
                                .absolute()
                                .left(relative(i as f32 / 9.0))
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
    eq.preset = CUSTOM.to_owned();
}

fn paint_graph(plot: Plot, view: CurveView, p: RytmThemePalette, window: &mut Window) {
    let CurveView {
        gains,
        selected,
        applied,
    } = view;
    let accent: Hsla = rgb(p.accent).into();
    let border: Hsla = rgb(p.border_strong).into();
    // A curve that does not reach the output steps back, and the 0 dB line stands for the sound.
    let ink = if applied {
        accent
    } else {
        Hsla::from(rgb(p.muted_text)).opacity(0.75)
    };
    for gain in MARKS {
        let (color, weight) = match (gain == 0.0, applied) {
            (true, true) => (accent.opacity(0.46), 1.0),
            (true, false) => (accent.opacity(0.9), 2.0),
            (false, _) => (border.opacity(0.52), 1.0),
        };
        window.paint_quad(fill(
            Bounds::new(
                point(plot.area.left(), plot.y(gain)),
                size(plot.area.size.width, px(weight)),
            ),
            color,
        ));
    }
    let zone_rise = px(PLOT_TOP - 6.0);
    for (first, count, _) in ZONES.into_iter().skip(1) {
        let (start, _) = zone_span(first, count);
        window.paint_quad(fill(
            Bounds::new(
                point(
                    plot.area.left() + plot.area.size.width * start,
                    plot.area.top() - zone_rise,
                ),
                size(px(1.0), plot.area.size.height + zone_rise),
            ),
            border.opacity(0.9),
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
    let tangents = monotone_tangents(&gains);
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
                plot.y(sample_gain_with_tangents(&gains, &tangents, segment, t)),
            );
            curve.line_to(next);
            under.line_to(next);
        }
    }
    under.line_to(point(plot.area.right(), baseline));
    under.close();
    if applied && let Ok(path) = under.build() {
        window.paint_path(path, accent.opacity(0.17));
    }
    if let Ok(path) = curve.build() {
        window.paint_path(path, ink);
    }
    for (i, gain) in gains.iter().enumerate() {
        let at = point(plot.x(i as f32), plot.y(*gain));
        let active = selected == Some(i);
        disk(
            at,
            if active { 12.0 } else { 8.0 },
            ink.opacity(if active { 0.23 } else { 0.12 }),
            window,
        );
        disk(at, if active { 6.0 } else { 4.5 }, ink, window);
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

impl EnergyBands {
    /// Measured energy with the unsaved part of `curve` on top. A curve that does not reach the
    /// output cannot change what is measured, so it previews nothing.
    fn for_curve(
        measured: (f32, f32, f32),
        saved: &[f32; 10],
        curve: CurveView,
        dragging: bool,
    ) -> Self {
        if curve.applied {
            compute_energy_bands(measured, saved, &curve.gains, dragging)
        } else {
            compute_energy_bands(measured, saved, saved, false)
        }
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

    let [low_db, mid_db, high_db] = ZONES
        .map(|(first, count, _)| mean_gain_delta(baseline_gains, live_gains, first..first + count));

    EnergyBands {
        low: apply_db_gain(base_low, low_db),
        mid: apply_db_gain(base_mid, mid_db),
        high: apply_db_gain(base_high, high_db),
        previewing: true,
    }
}

fn energy_synergy_strip(
    energy: EnergyBands,
    layout: Layout,
    app: &UltraFastApp,
) -> impl IntoElement + use<> {
    let skin = Skin::of(app);
    let p = skin.p;
    let store = &app.store;
    let [low, mid, high] =
        [("Low", "低"), ("Mid", "中"), ("High", "高")].map(|(en, ja)| store.t(en, ja));
    let [low_short, mid_short, high_short] =
        [("L", "低"), ("M", "中"), ("H", "高")].map(|(en, ja)| store.t(en, ja));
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
    let stacked = layout.stack_energy();

    let meter_column = div()
        .when(!stacked, |view| view.flex_1())
        .min_w(px(200.0))
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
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
                                    .text_xs()
                                    .line_height(px(14.0))
                                    .font_semibold()
                                    .bg(rgb(p.warning).alpha(0.14))
                                    .border_1()
                                    .border_color(rgb(p.warning).alpha(0.30))
                                    .text_color(rgb(p.foreground))
                                    .child(store.t("Preview", "プレビュー")),
                            )
                        }),
                )
                .child(div().text_xs().text_color(rgb(p.muted_text)).child(format!(
                    "{low_short} {:.0}% · {mid_short} {:.0}% · {high_short} {:.0}%",
                    energy.low * 100.0,
                    energy.mid * 100.0,
                    energy.high * 100.0,
                ))),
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
                        .text_xs()
                        .line_height(px(12.0))
                        .text_color(rgb(p.muted_text))
                        .child(low)
                        .child(mid)
                        .child(high),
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
                            p.secondary_text,
                            p,
                        ))
                    })
                    .when_some(dynamic_range, |row, value| {
                        row.child(badge(format!("DR {value:.1} dB"), p.secondary_text, p))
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
    layout: Layout,
    app: &UltraFastApp,
    editor: &Entity<EqEditor>,
    cx: &Context<UltraFastApp>,
) -> Div {
    let skin = Skin::of(app);
    let p = skin.p;
    div().flex().flex_col().gap(px(space::S)).children(
        EQ_FREQUENCIES_HZ
            .chunks(layout.bands_per_row)
            .enumerate()
            .map(|(row, bands)| {
                div()
                    .flex()
                    .w_full()
                    .children(bands.iter().copied().enumerate().map(|(i, hz)| {
                        let band = row * layout.bands_per_row + i;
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
                            .small()
                            .size(px(28.0))
                            .compact()
                            .ghost()
                            .icon(
                                icon(if index == 0 {
                                    IconName::Minus
                                } else {
                                    IconName::Plus
                                })
                                .size(px(14.0))
                                .text_color(rgb(p.secondary_text)),
                            )
                            .accessibility_label(format!("{frequency} · {label}"))
                            .disabled(if index == 0 {
                                gain <= -LIMIT
                            } else {
                                gain >= LIMIT
                            })
                            .on_click(cx.listener(
                                move |app, _, _, cx| {
                                    edit_eq(app, &editor, cx, |eq| {
                                        let gain = eq.bands_db[band] + step;
                                        set_band(eq, band, gain);
                                    })
                                },
                            ))
                        });
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .rounded(px(corners(&p).control))
                            .hover(move |view| view.bg(skin.tile()))
                            .items_center()
                            .gap_1()
                            .when(layout.bands_per_row == 5, |view| {
                                view.child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(p.secondary_text))
                                        .child(frequency.clone()),
                                )
                            })
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .child(format!("{gain:+.1} dB")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .rounded(px(corners(&p).control))
                                    .bg(skin.well())
                                    .children(buttons),
                            )
                    }))
            }),
    )
}

/// Live loudness readings and their eased values, one per slot.
#[derive(Clone, Copy)]
struct Meters {
    readings: [Option<f32>; Meters::SLOTS],
    shown: [Option<f32>; Meters::SLOTS],
}

impl Meters {
    const SLOTS: usize = 4;
    const MOMENTARY: usize = 0;
    const SHORT_TERM: usize = 1;
    const TRUE_PEAK: usize = 2;
    const TRACK: usize = 3;
}

#[derive(Default)]
struct LoudnessMotion {
    previous_frame: Option<Instant>,
    displayed: [Option<f32>; Meters::SLOTS],
}

impl LoudnessMotion {
    fn update(
        &mut self,
        readings: [Option<f32>; Meters::SLOTS],
        now: Instant,
        animate: bool,
    ) -> [Option<f32>; Meters::SLOTS] {
        let elapsed = self
            .previous_frame
            .replace(now)
            .map_or(0.0, |previous| now.duration_since(previous).as_secs_f32());
        let blend = 1.0 - (-elapsed * 15.0).exp();
        for (index, (displayed, reading)) in self.displayed.iter_mut().zip(readings).enumerate() {
            *displayed = reading.map(|reading| match *displayed {
                Some(previous) if animate && (index != Meters::TRUE_PEAK || reading < previous) => {
                    previous + (reading - previous) * blend
                }
                _ => reading,
            });
        }
        self.displayed
    }
}

fn read_meters(app: &UltraFastApp, window: &mut Window, cx: &mut Context<UltraFastApp>) -> Meters {
    let live = app.store.playback.loudness;
    let mut readings = [None; Meters::SLOTS];
    readings[Meters::MOMENTARY] = live.map(|v| v.momentary_lufs);
    readings[Meters::SHORT_TERM] = live.map(|v| v.short_term_lufs);
    readings[Meters::TRUE_PEAK] = live.map(|v| v.true_peak_dbtp);
    readings[Meters::TRACK] = live.and_then(|v| v.track_lkfs);
    let readings = readings.map(|reading| reading.filter(|v| v.is_finite()));
    let motion = window.use_state(cx, |_, _| LoudnessMotion::default());
    let animate = app.store.playback.status == PlaybackStatus::Playing && !cx.reduce_motion();
    let shown = motion.update(cx, |state, _| {
        state.update(readings, Instant::now(), animate)
    });
    Meters { readings, shown }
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
        .max_w(px(600.0))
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
            memory: CurveMemory::default(),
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
        assert_eq!(
            meter.update([Some(-20.0); Meters::SLOTS], now, true),
            [Some(-20.0); Meters::SLOTS]
        );
        let next = meter.update(
            [Some(-10.0), Some(-15.0), Some(0.1), None],
            now + frame,
            true,
        );
        assert!((-20.0..-10.0).contains(&next[Meters::MOMENTARY].unwrap()));
        assert_eq!(next[Meters::TRUE_PEAK], Some(0.1));
        assert_eq!(next[Meters::TRACK], None);
    }

    fn editor() -> EqEditor {
        EqEditor {
            pending: None,
            saving: false,
            original_gain: None,
            memory: CurveMemory::default(),
            _activation: Subscription::new(|| {}),
        }
    }

    #[test]
    fn a_replaced_curve_can_be_recalled_while_other_settings_stay_put() {
        let mut saved = EqSettings::default();
        set_band(&mut saved, 3, 4.5);
        saved.bass_boost = 2.0;
        let mut editor = editor();

        // Switches are not part of the curve, so flipping one leaves nothing to recall.
        let muted = editor.stage(&saved, |eq| eq.true_peak_limiter = false);
        assert_eq!(editor.memory.offer(&Curve::of(&muted)), None);
        assert_eq!(editor.stage_recall(&saved), None);
        editor.pending = Some(muted);

        let (name, _, bands) = PRESETS[2];
        let vocal = editor.stage(&saved, |eq| {
            eq.preset = name.to_owned();
            eq.bands_db = bands;
        });
        assert_eq!((vocal.preset.as_str(), vocal.bands_db), (name, bands));
        assert!(!vocal.true_peak_limiter && vocal.bass_boost == 2.0);
        editor.pending = Some(vocal.clone());
        assert_eq!(
            editor.memory.offer(&Curve::of(&vocal)),
            Some(Recall::Before)
        );

        let tweaked = editor.stage(&saved, |eq| set_band(eq, 0, -3.0));
        editor.pending = Some(tweaked.clone());

        let back = editor.stage_recall(&saved).unwrap();
        assert_eq!(
            back,
            EqSettings {
                true_peak_limiter: false,
                ..saved.clone()
            }
        );
        editor.pending = Some(back.clone());
        assert_eq!(editor.memory.offer(&Curve::of(&back)), Some(Recall::After));

        let again = editor.stage_recall(&saved).unwrap();
        assert_eq!(again, tweaked);
        editor.pending = Some(again);
        assert_eq!(editor.stage_recall(&saved), Some(back));
    }

    #[test]
    fn presets_open_with_flat_and_stay_inside_the_drag_range() {
        assert_eq!(PRESETS[0], ("Flat", "フラット", [0.0; 10]));
        let mut names = Vec::new();
        for (name, ja, bands) in PRESETS {
            assert!(!names.contains(&name), "{name}");
            names.push(name);
            assert!(!ja.is_ascii(), "{name}");
            assert_eq!(bands.map(clamp_gain), bands, "{name}");
            assert_eq!(own_curve_name(name, Locale::Ja), None, "{name}");
        }

        // A curve outside the presets still gets a name on the row.
        let mut moved = EqSettings::default();
        set_band(&mut moved, 4, 2.0);
        assert_eq!(
            own_curve_name(&moved.preset, Locale::En).as_deref(),
            Some("Custom")
        );
        assert_eq!(
            own_curve_name(&moved.preset, Locale::Ja).as_deref(),
            Some("カスタム")
        );
        assert_eq!(
            own_curve_name("Copilot · Track EQ", Locale::Ja).as_deref(),
            Some("Copilot · Track EQ")
        );
        assert_eq!(own_curve_name(" ", Locale::En).as_deref(), Some("Custom"));
    }

    #[test]
    fn a_curve_that_is_not_heard_previews_no_energy() {
        let flat = [0.0; 10];
        let mut boosted = flat;
        boosted[0] = 12.0;
        boosted[1] = 12.0;
        boosted[2] = 12.0;
        let measured = (0.4, 0.5, 0.3);
        let view = |applied| CurveView {
            gains: boosted,
            selected: Some(1),
            applied,
        };

        let heard = EnergyBands::for_curve(measured, &flat, view(true), true);
        assert!(heard.previewing);
        assert_eq!(heard.low, 1.0);

        let bypassed = EnergyBands::for_curve(measured, &flat, view(false), true);
        assert!(!bypassed.previewing);
        assert_eq!((bypassed.low, bypassed.mid, bypassed.high), measured);
    }

    #[test]
    fn glass_keeps_the_backdrop_visible_through_the_page_and_its_insets() {
        let p = crate::theme::THEME_REGISTRY[0];
        let standard = Skin { p, glass: None };
        assert!(standard.page_fill() == Some(rgb(p.canvas)));
        assert!(standard.well() == rgb(p.well) && standard.tile() == rgb(p.elevated));

        for mode in [GlassMode::Clear, GlassMode::Dark] {
            let glass = Skin {
                p,
                glass: Some(mode),
            };
            assert!(glass.page_fill().is_none(), "{mode:?}");
            for inset in [glass.well(), glass.tile()] {
                assert!(inset.a > 0.0 && inset.a < 1.0, "{mode:?}");
            }
        }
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
