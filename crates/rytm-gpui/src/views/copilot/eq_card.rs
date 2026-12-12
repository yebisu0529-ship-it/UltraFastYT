use super::{AiUiMessage, AppCx, UltraFastApp, action_error};
use crate::icons::{IconName, icon};
use gpui::{Div, ParentElement, Styled, div, prelude::FluentBuilder as _, px, rgb};
use gpui_component::{
    ActiveTheme, Disableable, Selectable, Sizable,
    button::{Button, ButtonVariants},
};
use rytm_core::{
    PlaybackStatus,
    copilot::{EqOffer, EqOperation, EqRequest, PREVIEW_SECS},
};
use serde_json::json;

fn operate(app: &mut UltraFastApp, id: String, operation: EqOperation, cx: &mut AppCx<'_>) {
    if app.store.ai_eq_busy {
        return;
    }
    app.store.ai_eq_busy = true;
    app.run_backend(
        move |backend| async move { Ok(backend.ai_eq(EqRequest { id, operation }).await) },
        move |app, result, cx| {
            app.store.ai_eq_busy = false;
            match result {
                Ok(receipt) => app.store.update_eq_card(&receipt.id, json!(receipt.status)),
                Err(error) => app.store.toast("error", action_error(error)),
            }
            cx.notify();
        },
        cx,
    );
    cx.notify();
}

pub(super) fn stop_if_listening(app: &mut UltraFastApp, cx: &mut AppCx<'_>) {
    if let Some((id, _)) = app.store.ai_listening.clone() {
        operate(app, id, EqOperation::Restore, cx);
    }
}

fn bars(offer: &EqOffer, app: &UltraFastApp) -> Div {
    let p = app.active_palette();
    let center = rgb(p.border_strong);
    let color = rgb(p.accent);
    let secondary = rgb(p.secondary_accent);
    let labels = [
        "32", "64", "125", "250", "500", "1k", "2k", "4k", "8k", "16k",
    ];
    div()
        .px_1()
        .py_2()
        .rounded_lg()
        .bg(rgb(p.well).alpha(0.78))
        .flex()
        .items_center()
        .children(offer.bands_db.iter().zip(labels).map(|(&gain, label)| {
            let height = gain.abs().min(3.) * 9.;
            let fill = if gain > 0. {
                color
            } else if gain < 0. {
                secondary
            } else {
                rgb(p.muted_text)
            };
            let number = if gain == 0. {
                "0".to_string()
            } else {
                format!("{gain:+}")
            };
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(2.))
                .child(div().text_size(px(10.)).text_color(fill).child(number))
                .child(div().h(px(28.)).flex().items_end().child(
                    div().rounded_t_md().w(px(10.)).bg(fill).h(px(if gain > 0. {
                        height
                    } else {
                        0.
                    })),
                ))
                .child(div().w_full().h(px(1.)).bg(center))
                .child(div().h(px(28.)).child(
                    div().rounded_b_md().w(px(10.)).bg(fill).h(px(if gain < 0. {
                        height
                    } else {
                        0.
                    })),
                ))
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgb(p.secondary_text))
                        .child(label),
                )
        }))
}

pub(super) fn render(
    app: &UltraFastApp,
    message: &AiUiMessage,
    index: usize,
    cx: &AppCx<'_>,
) -> Option<Div> {
    let step = message.step.as_ref()?;
    let offer = serde_json::from_value::<EqOffer>(step["eq"].clone()).ok()?;
    let status = step["status"].as_str().unwrap_or_default();
    let track_only = status == "track";
    let preview = status == "preview" || track_only;
    let saved = status == "saved";
    let ended = matches!(status, "expired" | "undone");
    let playing = app.store.playback.status == PlaybackStatus::Playing;
    let stale = offer
        .media_id
        .as_ref()
        .is_some_and(|id| app.store.playback.audio_media_id.as_ref() != Some(id));
    let disabled = app.store.ai_eq_busy || app.store.ai_local_busy;
    let active = app.store.t(
        "Listening · returns automatically",
        "試聴中 · 自動で元に戻ります",
    );
    let label = if track_only {
        app.store.t(
            "Current track only · resets on change",
            "この曲だけ適用中 · 曲が変わると元に戻ります",
        )
    } else if preview {
        active
    } else if saved {
        app.store.t("Saved for all tracks", "全曲に適用しました")
    } else if status == "undone" {
        app.store
            .t("Previous EQ restored", "保存前のEQに戻しました")
    } else if (ended || stale) && offer.media_id.is_some() {
        app.store.t("Previous measurement", "以前の解析結果")
    } else if ended || stale {
        app.store.t(
            "Choose a new sound for the current track",
            "今の曲に合わせてもう一度選んでください",
        )
    } else if offer.analyzed_ms > 0 {
        app.store.t("Measured on device", "原音を解析")
    } else {
        app.store.t("EQ preset", "音質プリセット")
    };
    let primary = cx.theme().primary;
    let muted = cx.theme().muted_foreground;
    let audition = if preview {
        app.store.t("Restore", "元の音に戻す").to_owned()
    } else if app.store.locale == crate::i18n::Locale::Ja {
        format!("{PREVIEW_SECS}秒試聴")
    } else {
        format!("Listen for {PREVIEW_SECS}s")
    };
    let settings = &app.store.playback.eq;
    let adjust = settings.pure_direct
        || !settings.enabled
        || !settings.auto_headroom
        || !settings.true_peak_limiter
        || settings.bass_boost != 0.;
    let mut card = div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded_xl()
        .border_1()
        .border_color(primary.opacity(if preview { 0.8 } else { 0.28 }))
        .bg(primary.opacity(0.055))
        .child(
            div()
                .flex()
                .gap_2()
                .items_center()
                .text_xs()
                .text_color(primary)
                .child(icon(IconName::AudioWaveform).small())
                .child(label)
                .child(div().flex_1())
                .child("dB  /  Hz"),
        )
        .child(
            div()
                .text_size(px(16.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .truncate()
                .child(offer.title.clone()),
        )
        .child(
            div()
                .text_xs()
                .text_color(muted)
                .child(message.text.clone()),
        )
        .child(bars(&offer, app));

    if saved {
        return Some(card.when(step["undo_expired"] != true, |view| {
            view.child(
                Button::new(("eq-undo", index))
                    .small()
                    .label(app.store.t("Undo save", "保存を取り消す"))
                    .disabled(disabled)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        operate(app, offer.id.clone(), EqOperation::Undo, cx)
                    })),
            )
        }));
    }
    let has_track = matches!(
        app.store.playback.status,
        PlaybackStatus::Playing | PlaybackStatus::Paused
    );
    if ended || (stale && !preview) {
        if offer.media_id.is_some() && status != "undone" {
            card = card.child(
                Button::new(("eq-remeasure", index))
                    .small()
                    .icon(icon(IconName::AudioWaveform))
                    .label(app.store.t("Analyze the current track", "今の曲を解析"))
                    .disabled(
                        disabled
                            || app.store.ai_busy
                            || !has_track
                            || app.store.playback.audio_media_id.is_none(),
                    )
                    .on_click(cx.listener(|app, _, _, cx| {
                        if let Some(item) = rytm_core::copilot::sample("eq_balance") {
                            super::gallery::choose(app, item.localized(app.store.locale), cx);
                        }
                    })),
            );
        }
        return Some(card);
    }

    if adjust && !stale {
        card = card.child(div().text_xs().text_color(muted).child(app.store.t(
            "Enables EQ, limiter and auto headroom. Bypasses Pure Direct and bass boost.",
            "EQ・リミッター・自動ヘッドルームを有効にし、Pure Directと低音ブーストを解除します。",
        )));
    }
    let mut controls = div().flex().flex_wrap().items_center().gap_2();
    if offer.native {
        if !playing && !preview {
            card = card.child(
                div().text_xs().text_color(muted).child(
                    app.store
                        .t("Start playback to audition.", "再生すると試聴できます。"),
                ),
            );
        }
        let op = if preview {
            EqOperation::Restore
        } else {
            EqOperation::Preview
        };
        let listen = offer.id.clone();
        controls = controls.child(
            Button::new(("eq-listen", index))
                .small()
                .selected(preview)
                .icon(icon(if preview {
                    IconName::RotateCcw
                } else {
                    IconName::Headphones
                }))
                .label(audition)
                .disabled(disabled || (!preview && !playing))
                .on_click(cx.listener(move |app, _, _, cx| operate(app, listen.clone(), op, cx))),
        );
        if !stale && !track_only {
            let track = offer.id.clone();
            controls = controls.child(
                Button::new(("eq-for-track", index))
                    .small()
                    .primary()
                    .label(app.store.t("This track only", "この曲だけ"))
                    .tooltip(app.store.t(
                        "Restore your previous sound at the end of this track or video.",
                        "曲や動画が切り替わると元の音に戻ります。",
                    ))
                    .disabled(disabled || !has_track)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        operate(app, track.clone(), EqOperation::Track, cx)
                    })),
            );
        }
    }
    if !stale {
        controls = controls.child(
            Button::new(("eq-save", index))
                .small()
                .label(app.store.t("Save for all tracks", "全曲に適用して保存"))
                .disabled(disabled)
                .on_click(cx.listener(move |app, _, _, cx| {
                    operate(app, offer.id.clone(), EqOperation::Save, cx)
                })),
        );
    }
    Some(card.child(controls))
}
