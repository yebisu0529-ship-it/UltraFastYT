use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Bounds, Context, Div, Entity, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, canvas, div, fill, linear_color_stop, linear_gradient,
    point, px, rgb, size,
};
use gpui_component::{
    Sizable, StyledExt,
    button::{Button, ButtonVariants},
};
use rytm_core::{EqSettings, SignalPath, SignalStage};

use super::{
    EqEditor, Meters, Skin, active_palette, badge, choose_side, edit_eq, eq_switch,
    monitor::{ClipGuard, Hearing, Peak, Side, ToneChange, Weight, Wording},
    stepper,
};
use crate::{
    app::UltraFastApp,
    components::{
        page::space,
        parts::{segment, segments},
    },
    icons::{IconName, icon},
    theme::RytmThemePalette,
};

fn heading(text: &'static str) -> Div {
    div()
        .text_size(px(16.0))
        .line_height(px(24.0))
        .font_semibold()
        .child(text)
}

fn hint(text: &'static str, skin: Skin) -> Div {
    div()
        .text_xs()
        .text_color(rgb(skin.p.muted_text))
        .child(text)
}

fn described(control: impl IntoElement, text: &'static str, skin: Skin) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(control)
        .child(hint(text, skin))
}

/// Filled while the saved curve is heard and hollow while the original plays, so the state reads
/// without relying on hue.
fn lamp(hearing: Hearing, p: RytmThemePalette) -> AnyElement {
    let dot = div().w(px(10.0)).h(px(10.0)).rounded_full();
    match hearing {
        Hearing::Audition { .. } => icon(IconName::Headphones)
            .small()
            .text_color(rgb(p.secondary_accent))
            .into_any_element(),
        Hearing::Flat | Hearing::Shaped => dot.bg(rgb(p.accent)).into_any_element(),
        Hearing::Off | Hearing::PureDirect => dot
            .border_2()
            .border_color(rgb(p.muted_text))
            .into_any_element(),
    }
}

pub(super) fn monitor(eq: &EqSettings, hearing: Hearing, app: &UltraFastApp) -> Div {
    let skin = Skin::of(app);
    let p = skin.p;
    let store = &app.store;
    let say = |wording: Wording| store.t(wording.0, wording.1);
    let note = hearing
        .curve_applied()
        .then(|| ClipGuard::of(eq).level_note(ToneChange::of(eq)))
        .flatten();

    div()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_start()
                .gap_2()
                .child(
                    div()
                        .flex_none()
                        .w(px(16.0))
                        .h(px(24.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(lamp(hearing, p)),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(16.0))
                        .font_semibold()
                        .child(say(hearing.headline())),
                ),
        )
        .child(
            // One line, whatever there is to say. A second one would push the graph down under
            // the hand that pulls it.
            div()
                .h(px(space::XL))
                .flex()
                .items_center()
                .gap(px(space::M))
                .text_color(rgb(p.secondary_text))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .child(hearing.detail(eq, store.locale)),
                )
                .when_some(note, |line, (weight, wording)| {
                    let words = say(wording);
                    line.child(
                        div()
                            .id("eq-level-note")
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(space::XS))
                            .text_xs()
                            .when(weight == Weight::Caution, |row| {
                                row.child(
                                    icon(IconName::TriangleAlert)
                                        .small()
                                        .flex_none()
                                        .text_color(rgb(p.warning)),
                                )
                            })
                            .child(div().min_w_0().truncate().child(words))
                            .tooltip(move |window, cx| {
                                gpui_component::tooltip::Tooltip::new(words).build(window, cx)
                            }),
                    )
                }),
        )
}

pub(super) fn compare(
    hearing: Hearing,
    app: &UltraFastApp,
    editor: &Entity<EqEditor>,
    cx: &Context<UltraFastApp>,
) -> Div {
    let heard = Side::heard(hearing);
    let p = active_palette(app);
    let say = |wording: Wording| app.store.t(wording.0, wording.1);
    segments(&p).children(Side::BOTH.map(|side| {
        let editor = editor.clone();
        let hint = say(side.hint());
        segment(side.id(), say(side.label()), heard == Some(side), &p)
            .tab_index(0)
            .focus_visible(move |s| s.bg(rgb(p.accent).alpha(0.25)))
            .tooltip(move |window, cx| {
                gpui_component::tooltip::Tooltip::new(hint).build(window, cx)
            })
            .on_click(cx.listener(move |app, _, _, cx| choose_side(app, side, &editor, cx)))
    }))
}

fn meter(
    title: &'static str,
    slot: usize,
    (min, max): (f32, f32),
    peak: Option<(Peak, Option<&'static str>)>,
    meters: Meters,
    skin: Skin,
) -> Div {
    let p = skin.p;
    let ratio = move |reading: f32| ((reading - min) / (max - min)).clamp(0.0, 1.0);
    let length = meters.shown[slot].map_or(0.0, ratio);
    let color = match peak {
        Some((Peak::Over, _)) => p.danger,
        Some((Peak::High, _)) => p.warning,
        _ => p.accent,
    };
    let marks = peak.map(|_| {
        [(Peak::HIGH_DBTP, p.warning), (Peak::OVER_DBTP, p.danger)]
            .map(|(db, color)| (ratio(db), color))
    });
    let well = skin.well();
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
                        .flex()
                        .items_center()
                        .gap_2()
                        .when_some(peak.and_then(|(_, label)| label), |row, label| {
                            row.child(div().text_color(rgb(p.secondary_text)).child(label))
                        })
                        .child(
                            div().font_semibold().child(
                                meters.readings[slot]
                                    .map_or_else(|| "—".to_owned(), |v| format!("{v:.1}")),
                            ),
                        ),
                ),
        )
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    window.paint_quad(fill(bounds, well).corner_radii(px(3.0)));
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
                    for (ratio, color) in marks.into_iter().flatten() {
                        let marker = Bounds::new(
                            point(bounds.left() + bounds.size.width * ratio, bounds.top()),
                            size(px(1.5), bounds.size.height),
                        );
                        window.paint_quad(fill(marker, rgb(color)));
                    }
                },
            )
            .w_full()
            .h(px(6.0)),
        )
}

pub(super) fn clip_guard(
    eq: &EqSettings,
    hearing: Hearing,
    meters: Meters,
    app: &UltraFastApp,
    editor: &Entity<EqEditor>,
    cx: &Context<UltraFastApp>,
) -> Div {
    let skin = Skin::of(app);
    let store = &app.store;
    let say = |wording: Wording| store.t(wording.0, wording.1);
    let peak = Peak::of(meters.readings[Meters::TRUE_PEAK]);
    skin.card()
        .gap_3()
        .child(heading(store.t("Clip protection", "音割れ対策")))
        .child(
            div()
                .text_sm()
                .text_color(rgb(skin.p.secondary_text))
                .child(say(ClipGuard::of(eq).status(hearing))),
        )
        .child(described(
            eq_switch(
                "eq-headroom",
                store.t("Auto headroom", "自動ヘッドルーム"),
                eq.auto_headroom,
                editor,
                cx,
                |eq, value| eq.auto_headroom = value,
            ),
            store.t(
                "Lowers the overall level to match your boosts.",
                "ブーストに合わせて全体の音量を下げます。",
            ),
            skin,
        ))
        .child(described(
            eq_switch(
                "eq-limiter",
                store.t("True-peak limiter", "True-Peak リミッター"),
                eq.true_peak_limiter,
                editor,
                cx,
                |eq, value| eq.true_peak_limiter = value,
            ),
            store.t(
                "Holds peaks under the true-peak ceiling.",
                "ピークを上限以下に抑えます。",
            ),
            skin,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(meter(
                    store.t("True peak (dBTP)", "トゥルーピーク (dBTP)"),
                    Meters::TRUE_PEAK,
                    (-24.0, 3.0),
                    Some((peak, peak.label().map(say))),
                    meters,
                    skin,
                ))
                .child(hint(
                    store.t(
                        "The two marks sit at −1 dBTP and 0 dBTP.",
                        "2 本の目盛りは −1 dBTP と 0 dBTP の位置です。",
                    ),
                    skin,
                )),
        )
}

pub(super) fn loudness(
    eq: &EqSettings,
    meters: Meters,
    app: &UltraFastApp,
    editor: &Entity<EqEditor>,
    cx: &Context<UltraFastApp>,
) -> Div {
    let skin = Skin::of(app);
    let store = &app.store;
    let lufs = |title, slot| meter(title, slot, (-60.0, 0.0), None, meters, skin);
    skin.card()
        .gap_3()
        .child(heading(store.t("Loudness", "ラウドネス")))
        .child(described(
            eq_switch(
                "eq-normalization",
                store.t("Loudness normalization", "ラウドネス正規化"),
                eq.loudness_norm,
                editor,
                cx,
                |eq, value| eq.loudness_norm = value,
            ),
            store.t(
                "Evens out the volume between tracks, toward -14 LUFS.",
                "曲ごとの音量差を -14 LUFS に近づけてそろえます。",
            ),
            skin,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(lufs(
                    store.t("Momentary LUFS", "瞬間 LUFS"),
                    Meters::MOMENTARY,
                ))
                .child(lufs(
                    store.t("Short-term LUFS", "短期 LUFS"),
                    Meters::SHORT_TERM,
                ))
                .child(lufs(store.t("Track LKFS", "トラック LKFS"), Meters::TRACK)),
        )
        .child(hint(
            store.t(
                "Momentary and short-term are measured after processing, before the volume control. Track is the value that came with the track.",
                "瞬間と短期は処理後・音量調整前の実測値です。トラックは曲に付いている値です。",
            ),
            skin,
        ))
}

fn tier(tier: &str, p: RytmThemePalette) -> (Wording, u32) {
    match tier {
        "lossless" => (("Lossless", "ロスレス"), p.secondary_accent),
        "enhanced" => (("Enhanced", "高品質 DSP"), p.accent),
        "high" => (("High", "高品質"), p.accent),
        _ => (("Source", "ソース"), p.muted_text),
    }
}

/// The stages between the two endpoints. The engine repeats the source and output summaries as
/// its first and last stage, and the card already shows those as the endpoints.
fn inner_stages(path: &SignalPath) -> &[SignalStage] {
    let mut stages = path.stages.as_slice();
    if let [first, rest @ ..] = stages
        && first.detail == path.source_summary
    {
        stages = rest;
    }
    if let [rest @ .., last] = stages
        && last.detail == path.output_summary
    {
        stages = rest;
    }
    stages
}

fn endpoint(label: &'static str, name: Option<&str>, summary: &str, skin: Skin) -> Div {
    let p = skin.p;
    let summary = div().child(summary.to_owned());
    div()
        .flex()
        .flex_col()
        .gap_1()
        .min_w_0()
        .child(div().text_xs().text_color(rgb(p.muted_text)).child(label))
        .when_some(name, |view, name| {
            view.child(div().text_sm().font_semibold().child(name.to_owned()))
        })
        .child(if name.is_some() {
            summary.text_xs().text_color(rgb(p.secondary_text))
        } else {
            summary.text_sm().font_semibold()
        })
}

pub(super) fn signal_path(app: &UltraFastApp) -> Div {
    let skin = Skin::of(app);
    let p = skin.p;
    let store = &app.store;
    let path = store.playback.signal_path.as_ref();
    let panel = skin.card().gap_3().child(
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .child(heading(store.t("Signal path", "シグナルパス")))
            .when_some(path, |row, path| {
                let (label, color) = tier(&path.overall_tier, p);
                row.child(badge(store.t(label.0, label.1), color, p))
            }),
    );
    let Some(path) = path else {
        return panel.child(div().text_sm().text_color(rgb(p.muted_text)).child(store.t(
            "Play audio to see its signal path.",
            "音声を再生するとシグナルパスが表示されます。",
        )));
    };
    let stages = inner_stages(path);
    let device = store
        .playback
        .output_device
        .as_deref()
        .filter(|name| !name.is_empty());
    panel
        .child(endpoint(
            store.t("Source", "入力"),
            None,
            &path.source_summary,
            skin,
        ))
        .when(!stages.is_empty(), |panel| {
            panel.child(
                div()
                    .ml(px(3.0))
                    .pl_3()
                    .border_l_1()
                    .border_color(rgb(p.border_strong))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(stages.iter().map(|stage| {
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_none()
                                            .w(px(6.0))
                                            .h(px(6.0))
                                            .rounded_full()
                                            .bg(rgb(tier(&stage.quality_tier, p).1)),
                                    )
                                    .child(div().min_w_0().text_sm().child(stage.name.clone())),
                            )
                            .child(
                                div()
                                    .pl(px(14.0))
                                    .text_xs()
                                    .text_color(rgb(p.secondary_text))
                                    .child(stage.detail.clone()),
                            )
                    })),
            )
        })
        .child(endpoint(
            store.t("Output device", "出力デバイス"),
            device,
            &path.output_summary,
            skin,
        ))
}

pub(super) fn more(
    eq: &EqSettings,
    app: &UltraFastApp,
    editor: &Entity<EqEditor>,
    cx: &Context<UltraFastApp>,
) -> Div {
    let skin = Skin::of(app);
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
    skin.card()
        .gap_4()
        .child(heading(
            store.t("More playback options", "そのほかの再生設定"),
        ))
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
                .child(hint(
                    store.t(
                        "For headphones. Blends a little of each channel into the other.",
                        "ヘッドホン向けです。左右の音を少しずつ混ぜます。",
                    ),
                    skin,
                ))
                .child(div().flex().flex_wrap().gap_1().children(
                    crossfeed.enumerate().map(|(i, (mode, label))| {
                        let editor = editor.clone();
                        Button::new(("eq-crossfeed", i))
                            .small()
                            .rounded_full()
                            .label(label)
                            .when(eq.crossfeed == mode, Button::primary)
                            .on_click(cx.listener(move |app, _, _, cx| {
                                edit_eq(app, &editor, cx, |eq| eq.crossfeed = mode.to_owned());
                            }))
                    }),
                )),
        )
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
        .child(described(
            eq_switch(
                "eq-pure-direct",
                "Pure Direct",
                eq.pure_direct,
                editor,
                cx,
                |eq, value| eq.pure_direct = value,
            ),
            store.t(
                "Sends the original sound out untouched, the same as choosing Original. It stays on until you turn it off.",
                "原音をそのまま出力します。「原音」を選んだときと同じ音です。オフにするまで続きます。",
            ),
            skin,
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage(name: &str, detail: &str) -> SignalStage {
        SignalStage {
            name: name.into(),
            detail: detail.into(),
            quality_tier: "enhanced".into(),
        }
    }

    fn path(stages: Vec<SignalStage>) -> SignalPath {
        SignalPath {
            overall_tier: "enhanced".into(),
            source_summary: "opus · 48000 Hz".into(),
            output_summary: "WASAPI Shared · Speakers · 48000 Hz".into(),
            stages,
            ..SignalPath::default()
        }
    }

    #[test]
    fn signal_path_lists_only_what_sits_between_the_endpoints() {
        let names = |path: &SignalPath| -> Vec<String> {
            inner_stages(path)
                .iter()
                .map(|stage| stage.name.clone())
                .collect()
        };
        let full = path(vec![
            stage("Source (opus)", "opus · 48000 Hz"),
            stage("Decoder", "rusty-opus"),
            stage("10-Band EQ", "3 active bands"),
            stage("WASAPI Shared", "WASAPI Shared · Speakers · 48000 Hz"),
        ]);
        assert_eq!(names(&full), ["Decoder", "10-Band EQ"]);

        // A stage is dropped only when it repeats an endpoint, never by position alone.
        let unusual = path(vec![
            stage("Decoder", "rusty-opus"),
            stage("10-Band EQ", "3 active bands"),
        ]);
        assert_eq!(names(&unusual), ["Decoder", "10-Band EQ"]);

        let endpoints_only = path(vec![
            stage("Source (opus)", "opus · 48000 Hz"),
            stage("WASAPI Shared", "WASAPI Shared · Speakers · 48000 Hz"),
        ]);
        assert!(inner_stages(&endpoints_only).is_empty());
        assert!(inner_stages(&path(Vec::new())).is_empty());
    }

    #[test]
    fn unknown_quality_tiers_read_as_plain_source() {
        let p = crate::theme::THEME_REGISTRY[0];
        assert_eq!(
            tier("lossless", p),
            (("Lossless", "ロスレス"), p.secondary_accent)
        );
        assert_eq!(tier("enhanced", p).1, p.accent);
        assert_eq!(tier("high", p).1, p.accent);
        for other in ["source", "", "future-tier"] {
            assert_eq!(tier(other, p), (("Source", "ソース"), p.muted_text));
        }
    }
}
