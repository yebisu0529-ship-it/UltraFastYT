use super::*;
use crate::icons::{IconName, icon};
use crate::state::AppStore;
use rytm_core::{AudioDeviceInfo, AudioOptimizationProfile, OutputFormat};

fn pcm_label(rate: u32, channels: u16, ja: bool) -> String {
    if rate == 0 || channels == 0 {
        return String::new();
    }
    let layout = match (channels, ja) {
        (1, true) => "モノラル".into(),
        (1, false) => "Mono".into(),
        (2, true) => "ステレオ".into(),
        (2, false) => "Stereo".into(),
        _ => format!("{channels} ch"),
    };
    format!("{} kHz · {layout}", f64::from(rate) / 1000.0)
}

fn current_output(store: &AppStore) -> Option<OutputFormat> {
    store.playback.signal_path.as_ref()?.output
}

fn output_panel(app: &UltraFastApp, cx: &AppCx<'_>) -> Div {
    let store = &app.store;
    let format = current_output(store);
    let ja = store.locale == crate::i18n::Locale::Ja;
    let unavailable = store.playback.output_device.as_deref() == Some("Headless Clock");
    let name = if unavailable {
        store.t("No audio output", "音声出力がありません")
    } else {
        store
            .playback
            .output_device
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| store.t("System default", "システム既定"))
    };
    let mut info: Vec<String> = Vec::new();
    if let Some(pcm) = format {
        if pcm.bluetooth {
            info.push("Bluetooth".into());
        }
        info.push(pcm_label(pcm.sample_rate_hz, pcm.channels, ja));
        info.push(if pcm.exclusive {
            store.t("Exclusive", "排他").into()
        } else {
            store.t("Shared", "共有").into()
        });
        if pcm.bluetooth_headroom {
            info.push(store.t("Peak limit −2 dBTP", "ピーク上限 −2 dBTP").into());
        }
    }
    let hint = if unavailable {
        Some(store.t(
            "Connect a device, then press Play or Refresh devices.",
            "機器を接続し、「再生」か「機器を再検出」を押してください。",
        ))
    } else if format.is_some_and(|pcm| pcm.voice) {
        Some(store.t(
            "This output is low-rate mono. Choose the stereo output if available, or switch the call’s microphone.",
            "低いサンプリング周波数のモノラル出力です。ステレオ出力を選ぶか、通話アプリのマイクを切り替えてください。",
        ))
    } else if format.is_some_and(|pcm| pcm.stereo_preferred) {
        Some(store.t(
            "Using the same headset’s stereo output. Windows controls the wireless codec.",
            "同じヘッドセットのステレオ出力を選びました。無線コーデックは Windows が選択します。",
        ))
    } else if format.is_some_and(|pcm| pcm.bluetooth) {
        Some(store.t(
            "This is the app’s output to Windows. The wireless format can change when the microphone is in use.",
            "表示はアプリから Windows への出力です。マイク使用中は無線側の音質が変わることがあります。",
        ))
    } else {
        None
    };
    div()
        .flex()
        .flex_col()
        .gap_2()
        .rounded_lg()
        .bg(cx.theme().muted)
        .p_4()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(icon(IconName::Volume2))
                .child(store.t("Current output", "現在の出力")),
        )
        .child(
            div()
                .text_lg()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(name.to_owned()),
        )
        .when(!info.is_empty(), |v| {
            v.child(div().text_sm().child(info.join(" · ")))
        })
        .when_some(hint, |v, text| v.child(div().text_xs().child(text)))
}

fn profile_card(app: &UltraFastApp, cx: &AppCx<'_>) -> Div {
    let store = &app.store;
    let output = &store.audio_output;
    let active = output
        .devices
        .iter()
        .find(|device| device.id == output.active_device);
    let labels = crate::views::hardware_setup::profile_labels(
        AudioOptimizationProfile::detect_active(&store.config, active),
    );
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .rounded_lg()
        .bg(cx.theme().muted)
        .p_4()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .min_w_0()
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(store.t("Sound profile", "音質プロファイル")),
                )
                .child(
                    div()
                        .text_lg()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(store.t(labels.title.0, labels.title.1)),
                ),
        )
        .child(
            Button::new("audio-hardware-setup")
                .small()
                .icon(icon(IconName::SlidersHorizontal))
                .label(store.t("Hardware & sound setup", "環境診断と音質プロファイル"))
                .on_click(cx.listener(|app, _, window, cx| {
                    app.dispatch(
                        ControlAction::Toggle(crate::app::Overlay::HardwareSetup),
                        window,
                        cx,
                    )
                })),
        )
}

pub(in crate::views) fn device_detail(device: &AudioDeviceInfo, ja: bool) -> String {
    let mut labels = vec![];
    if device.interface_kind == "bluetooth" {
        labels.push("Bluetooth".to_owned());
    }
    let pcm = pcm_label(device.mix_rate_hz, device.mix_channels, ja);
    if !pcm.is_empty() {
        labels.push(pcm);
    }
    if device.is_default {
        labels.push(
            if ja {
                "システム既定"
            } else {
                "System default"
            }
            .to_owned(),
        );
    }
    if device.supports_exclusive {
        labels.push(
            if ja {
                "排他対応"
            } else {
                "Exclusive available"
            }
            .to_owned(),
        );
    }
    labels.join(" · ")
}

pub(super) fn load_devices(app: &UltraFastApp, ui: &gpui::Entity<SettingsUi>, cx: &mut AppCx<'_>) {
    request_devices(app, ui, false, cx);
}

fn request_devices(
    app: &UltraFastApp,
    ui: &gpui::Entity<SettingsUi>,
    retry: bool,
    cx: &mut AppCx<'_>,
) {
    let revision = app.store.playback.output_revision;
    let request = ui.update(cx, |ui, _| {
        ui.last_audio_revision = Some(revision);
        ui.audio_request = ui.audio_request.wrapping_add(1);
        ui.audio_request
    });
    let ui = ui.clone();
    app.run_backend(
        move |backend| async move {
            if retry {
                backend.retry_audio_output().await
            } else {
                backend.audio_devices().await
            }
        },
        move |app, devices, cx| {
            if ui.read(cx).audio_request == request
                && app.store.playback.output_revision == revision
            {
                app.store.audio_output = devices;
            }
        },
        cx,
    );
}

pub(super) fn render(app: &UltraFastApp, ui: &gpui::Entity<SettingsUi>, cx: &AppCx<'_>) -> Div {
    let store = &app.store;
    let output = &store.audio_output;
    let exclusive = store.config.wasapi_exclusive;
    let pinned = store.config.audio_output_device.as_deref();
    let ja = store.locale == crate::i18n::Locale::Ja;
    let missing = pinned.is_some_and(|pin| {
        !output.devices.is_empty() && !output.devices.iter().any(|d| d.id == pin)
    });
    let refresh = ui.clone();
    let controls = div()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_2()
        .child(
            Button::new("audio-system-output")
                .small()
                .selected(pinned.is_none())
                .label(store.t("Follow system default", "システム既定に追従"))
                .on_click(cx.listener(|app, _, _, cx| {
                    set_output(app, None, app.store.config.wasapi_exclusive, cx)
                })),
        )
        .child(
            Button::new("audio-refresh")
                .ghost()
                .small()
                .icon(icon(IconName::RefreshCw))
                .tooltip(store.t("Refresh devices", "機器を再検出"))
                .on_click(
                    cx.listener(move |app, _, _, cx| request_devices(app, &refresh, true, cx)),
                ),
        );
    let devices = div()
        .flex()
        .flex_col()
        .gap_2()
        .child(controls)
        .when(missing, |v| {
            v.child(div().text_sm().child(store.t(
                "The selected device is offline. It will be used again when it reconnects.",
                "選んだ機器が未接続です。再接続するとその機器に戻ります。",
            )))
        })
        .children(
            output
                .devices
                .iter()
                .filter(|d| d.id != "default" && !d.id.is_empty())
                .enumerate()
                .map(|(index, device)| {
                    let id = device.id.clone();
                    let detail = device_detail(device, ja);
                    let name = device.name.clone();
                    let rates = device
                        .supported_rates
                        .iter()
                        .map(|hz| format!("{}", f64::from(*hz) / 1000.0))
                        .collect::<Vec<_>>()
                        .join(" / ");
                    let tip = if rates.is_empty() {
                        name.clone()
                    } else {
                        format!("{name} · {rates} kHz")
                    };
                    let selected = pinned == Some(&id);
                    Button::new(("audio-output", index))
                        .small()
                        .w_full()
                        .min_h(px(48.0))
                        .justify_between()
                        .selected(selected)
                        .tooltip(tip)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(space::HAIR))
                                .child(div().truncate().text_sm().child(name))
                                .when(!detail.is_empty(), |row| {
                                    row.child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(detail),
                                    )
                                }),
                        )
                        .when(selected, |row| {
                            row.child(icon(IconName::Check).size(px(16.0)))
                        })
                        .on_click(cx.listener(move |app, _, _, cx| {
                            set_output(app, Some(id.clone()), app.store.config.wasapi_exclusive, cx)
                        }))
                }),
        );
    let music = toggle(
        "bluetooth-music",
        store.t("Bluetooth music mode", "Bluetooth 音楽モード"),
        store.t(
            "On system default, prefer stereo on the same headset. Leave an extra 1 dB for encoding when the true-peak limiter is active.",
            "既定出力では同じヘッドセットのステレオを優先します。ピークリミッターが有効なら、無線変換に備えて上限を 1 dB 下げます。",
        ),
        store.config.bluetooth_music_mode,
        app,
        cx,
        |config| config.bluetooth_music_mode = !config.bluetooth_music_mode,
    );
    let exclusive_control = setting(
        store.t("WASAPI Exclusive", "WASAPI 排他モード"),
        store.t(
            "Take direct control of the selected audio output.",
            "選択したオーディオ出力をこのアプリが直接制御します。",
        ),
        Button::new("audio-exclusive")
            .small()
            .selected(exclusive)
            .label(if exclusive {
                store.t("On", "オン")
            } else {
                store.t("Off", "オフ")
            })
            .on_click(cx.listener(move |app, _, _, cx| {
                set_output(
                    app,
                    app.store.config.audio_output_device.clone(),
                    !app.store.config.wasapi_exclusive,
                    cx,
                )
            })),
        cx,
    );
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(profile_card(app, cx))
        .child(output_panel(app, cx))
        .child(group(
            store.t("Playback", "再生"),
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(music)
                .child(exclusive_control)
                .when(exclusive && !store.playback.wasapi_exclusive_active, |v| {
                    v.child(div().text_xs().child(store.t(
                        "Exclusive mode is unavailable on this output.",
                        "この出力では現在、排他モードを使用できません。",
                    )))
                })
                .child(
                    Button::new("audio-eq")
                        .small()
                        .icon(icon(IconName::AudioWaveform))
                        .label(store.t("Open EQ Studio", "EQ スタジオを開く"))
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.dispatch(ControlAction::CloseOverlay, window, cx);
                            app.dispatch(ControlAction::Music(MusicView::Eq), window, cx);
                        })),
                ),
            cx,
        ))
        .child(group(
            store.t("Output devices", "出力デバイス"),
            devices,
            cx,
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_mix_format_is_shown_in_the_list() {
        let device = AudioDeviceInfo {
            interface_kind: "bluetooth".into(),
            mix_rate_hz: 16_000,
            mix_channels: 1,
            supported_rates: vec![44_100, 96_000],
            ..AudioDeviceInfo::default()
        };
        assert_eq!(
            device_detail(&device, true),
            "Bluetooth · 16 kHz · モノラル"
        );
        assert_eq!(device_detail(&device, false), "Bluetooth · 16 kHz · Mono");
        assert_eq!(pcm_label(44_100, 2, false), "44.1 kHz · Stereo");
        assert_eq!(pcm_label(48_000, 6, true), "48 kHz · 6 ch");
        assert_eq!(pcm_label(0, 2, true), "");
        assert_eq!(pcm_label(96_000, 0, false), "");
    }
}
