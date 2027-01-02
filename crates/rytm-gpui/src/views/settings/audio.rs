use super::*;
use crate::components::{
    dock::hints::Hinted as _,
    parts::{SLIM_ROW, row, rows},
};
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
    noted_setting(
        name.to_owned(),
        info.join(" · "),
        hint.map(Into::into),
        div(),
        cx,
    )
}

fn sound_profile(app: &UltraFastApp, cx: &AppCx<'_>) -> Div {
    let store = &app.store;
    let output = &store.audio_output;
    let active = output
        .devices
        .iter()
        .find(|device| device.id == output.active_device);
    let labels = crate::views::hardware_setup::profile_labels(
        AudioOptimizationProfile::detect_active(&store.config, active),
    );
    setting(
        store.t("Sound profile", "音質プロファイル"),
        store.t(labels.title.0, labels.title.1),
        act("audio-hardware-setup")
            .label(store.t("Check this PC…", "診断して選ぶ…"))
            .on_click(cx.listener(|app, _, window, cx| {
                app.dispatch(
                    ControlAction::Toggle(crate::app::Overlay::HardwareSetup),
                    window,
                    cx,
                )
            })),
        cx,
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
    let palette = app.active_palette();
    let device_row = |id: ElementId, name: String, detail: String, chosen: bool| {
        pressable(row(id, SLIM_ROW, chosen, &palette), name.clone(), &palette)
            .aria_selected(chosen)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().text_sm().line_height(px(20.0)).child(name))
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .line_height(px(space::L))
                            .text_color(cx.theme().muted_foreground)
                            .child(detail),
                    ),
            )
            .when(chosen, |row| {
                row.child(
                    icon(IconName::Check)
                        .size(px(16.0))
                        .flex_none()
                        .text_color(rgb(palette.accent)),
                )
            })
    };
    let listed = || {
        output
            .devices
            .iter()
            .filter(|d| d.id != "default" && !d.id.is_empty())
    };
    let system = listed()
        .find(|device| device.is_default)
        .map_or_else(String::new, |device| device.name.clone());
    let devices = rows()
        .when(missing, |v| {
            v.child(
                div()
                    .px(px(space::S))
                    .pb(px(space::S))
                    .text_xs()
                    .child(store.t(
                        "The selected device is offline. It will be used again when it reconnects.",
                        "選んだ機器が未接続です。再接続するとその機器に戻ります。",
                    )),
            )
        })
        .child(
            device_row(
                "audio-system-output".into(),
                store
                    .t("Follow the system default", "システムの既定に合わせる")
                    .to_owned(),
                system,
                pinned.is_none(),
            )
            .on_click(cx.listener(|app, _, _, cx| {
                set_output(app, None, app.store.config.wasapi_exclusive, cx)
            })),
        )
        .children(listed().enumerate().map(|(index, device)| {
            let id = device.id.clone();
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
            device_row(
                ("audio-output", index).into(),
                name,
                device_detail(device, ja),
                pinned == Some(&id),
            )
            .hint(tip)
            .on_click(cx.listener(move |app, _, _, cx| {
                set_output(app, Some(id.clone()), app.store.config.wasapi_exclusive, cx)
            }))
        }));
    let music = toggle(
        "bluetooth-music",
        store.t("Bluetooth music mode", "Bluetooth 音楽モード"),
        store.t(
            "On system default, prefer stereo on the same headset. Leave an extra 1 dB for encoding when the true-peak limiter is active.",
            "既定出力では同じヘッドセットのステレオを優先します。ピークリミッターが有効なら、無線変換に備えて上限を 1 dB 下げます。",
        ),
        store.config.bluetooth_music_mode,
        cx,
        |config| config.bluetooth_music_mode = !config.bluetooth_music_mode,
    );
    let exclusive_label = store.t("WASAPI Exclusive", "WASAPI 排他モード");
    let exclusive_control = noted_setting(
        exclusive_label,
        store.t(
            "Take direct control of the selected audio output.",
            "選択したオーディオ出力をこのアプリが直接制御します。",
        ),
        (exclusive && !store.playback.wasapi_exclusive_active).then(|| {
            store
                .t(
                    "Exclusive mode is unavailable on this output.",
                    "この出力では現在、排他モードを使用できません。",
                )
                .into()
        }),
        switch("audio-exclusive", exclusive_label, exclusive).on_change(cx.listener(
            move |app, _: &bool, _, cx| {
                set_output(
                    app,
                    app.store.config.audio_output_device.clone(),
                    !app.store.config.wasapi_exclusive,
                    cx,
                )
            },
        )),
        cx,
    );
    let equalizer = setting(
        store.t("EQ Studio", "EQ スタジオ"),
        store.t(
            "Shape the sound with ten bands.",
            "音の高さごとの強さを 10 本のつまみで整えます。",
        ),
        act("audio-eq")
            .label(store.t("Open", "開く"))
            .on_click(cx.listener(|app, _, window, cx| {
                app.dispatch(ControlAction::CloseOverlay, window, cx);
                app.dispatch(ControlAction::Music(MusicView::Eq), window, cx);
            })),
        cx,
    );
    div()
        .flex()
        .flex_col()
        .gap(px(space::XXL))
        .child(group(
            store.t("Current output", "現在の出力"),
            list()
                .child(output_panel(app, cx))
                .child(sound_profile(app, cx)),
            cx,
        ))
        .child(group(
            store.t("Playback", "再生"),
            list()
                .child(music)
                .child(exclusive_control)
                .child(equalizer),
            cx,
        ))
        .child(group_with(
            store.t("Output devices", "出力デバイス"),
            Some(
                Button::new("audio-refresh")
                    .ghost()
                    .small()
                    .icon(icon(IconName::RefreshCw))
                    .tooltip(store.t("Refresh devices", "機器を再検出"))
                    .on_click(
                        cx.listener(move |app, _, _, cx| request_devices(app, &refresh, true, cx)),
                    ),
            ),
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
