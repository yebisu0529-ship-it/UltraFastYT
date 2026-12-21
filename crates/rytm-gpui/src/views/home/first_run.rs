//! The first start. The app looks at the PC by itself and sets the sound, and Home says what it
//! did. Exclusive output is the one thing it asks about first, because it silences other apps.

use gpui::{
    Context, Div, FontWeight, IntoElement, ParentElement, Styled, div, prelude::FluentBuilder as _,
    px, rgb,
};
use gpui_component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
};
use rytm_core::{
    AppConfig, ApplyHardwareSetupRequest, AudioOptimizationProfile, GlassMode, HardwareDiagnosis,
};
use rytm_server::{BackendResult, RytmBackend};

use crate::{
    app::{ControlAction, UltraFastApp},
    glass::{Surface, plate},
    i18n::{Locale, tr_pair},
    icons::{IconName, icon},
    state::{AppStore, SettingsTab},
    theme::RytmThemePalette,
    views::{hardware_setup::dismiss_request, settings::CONFIG_WRITE},
};

/// What the first start does about the sound of this PC.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Plan {
    /// The listener finished the setup in its own dialog in the meantime.
    Done,
    /// The listener already changed how the app sounds. That stays, without a word.
    KeepOwnSound,
    /// Shared output surprises nobody.
    Apply(AudioOptimizationProfile),
    Ask {
        device: String,
    },
}

impl Plan {
    fn for_pc(config: &AppConfig, diagnosis: &HardwareDiagnosis) -> Self {
        if config.hardware_setup_completed {
            return Self::Done;
        }
        if tuned_by_hand(config) {
            return Self::KeepOwnSound;
        }
        match (
            diagnosis.recommended_audio_profile,
            &diagnosis.active_audio_device,
        ) {
            (AudioOptimizationProfile::BitPerfect, Some(device)) => Self::Ask {
                device: if diagnosis.os == "windows" {
                    adapter_name(&device.name).to_owned()
                } else {
                    device.name.clone()
                },
            },
            (AudioOptimizationProfile::BitPerfect, None) => {
                Self::Apply(AudioOptimizationProfile::StudioBalanced)
            }
            (shared, _) => Self::Apply(shared),
        }
    }

    /// What is saved at once. A question saves nothing, so it returns at the next start until it
    /// is answered.
    fn request(&self) -> Option<ApplyHardwareSetupRequest> {
        match self {
            Self::Done | Self::Ask { .. } => None,
            Self::KeepOwnSound => Some(dismiss_request()),
            Self::Apply(profile) => Some(sound_only(*profile)),
        }
    }

    fn card(self) -> Option<SoundCard> {
        match self {
            Self::Done | Self::KeepOwnSound => None,
            Self::Apply(profile) => Some(SoundCard::Tuned(profile)),
            Self::Ask { device } => Some(SoundCard::Offer { device }),
        }
    }
}

fn tuned_by_hand(config: &AppConfig) -> bool {
    let stock = AppConfig::default();
    config.eq != stock.eq
        || config.audio_profile != stock.audio_profile
        || config.audio_output_device != stock.audio_output_device
        || config.wasapi_exclusive != stock.wasapi_exclusive
        || config.bluetooth_music_mode != stock.bluetooth_music_mode
}

/// Leaves the chord engine and the output device as they are.
fn sound_only(profile: AudioOptimizationProfile) -> ApplyHardwareSetupRequest {
    ApplyHardwareSetupRequest {
        audio_profile: Some(profile),
        ..Default::default()
    }
}

/// Windows names an output "Speakers (FiiO K7)". The part in brackets is the device.
fn adapter_name(output: &str) -> &str {
    output
        .strip_suffix(')')
        .and_then(|name| name.split_once('('))
        .map(|(_, adapter)| adapter.trim())
        .filter(|adapter| !adapter.is_empty())
        .unwrap_or(output)
}

/// What Home says about the sound on a first start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SoundCard {
    Tuned(AudioOptimizationProfile),
    Offer { device: String },
}

impl SoundCard {
    /// The full dialog can finish or change the setup while the card is up.
    fn still_holds(&self, config: &AppConfig) -> bool {
        match self {
            Self::Tuned(profile) => config.audio_profile == Some(*profile),
            Self::Offer { .. } => !config.hardware_setup_completed,
        }
    }

    fn text(&self, locale: Locale) -> String {
        match self {
            Self::Tuned(profile) => {
                let suits = match profile {
                    AudioOptimizationProfile::WirelessSafe => tr_pair(
                        locale,
                        "It suits Bluetooth headphones and speakers.",
                        "Bluetooth のイヤホンやスピーカー向けの設定です。",
                    ),
                    AudioOptimizationProfile::StudioBalanced
                    | AudioOptimizationProfile::BitPerfect => tr_pair(
                        locale,
                        "It suits speakers and wired headphones.",
                        "スピーカーや有線イヤホン向けの設定です。",
                    ),
                };
                match locale {
                    Locale::En => format!("The sound is set for this PC. {suits}"),
                    Locale::Ja => format!("この PC に合わせて音を整えました。{suits}"),
                }
            }
            Self::Offer { device } => match locale {
                Locale::En => format!(
                    "{device} can play the original sound as it is. Other apps stay silent while music plays."
                ),
                Locale::Ja => {
                    format!("{device} で原音のまま聴けます。再生中はほかのアプリの音が鳴りません。")
                }
            },
        }
    }
}

/// Decides and saves in one step under the config lock, so a change made in Settings while the
/// PC was being looked at counts as the listener's own.
async fn settle(backend: &dyn RytmBackend) -> BackendResult<(Plan, Option<AppConfig>)> {
    let diagnosis = backend.hardware_diagnosis().await?;
    let _guard = CONFIG_WRITE.lock().await;
    let mut config = backend.get_config().await?;
    // The equalizer applies live and reaches the config later.
    config.eq = backend.snapshot().await?.eq;
    let plan = Plan::for_pc(&config, &diagnosis);
    let saved = match plan.request() {
        Some(request) => Some(backend.apply_hardware_setup(request).await?),
        None => None,
    };
    Ok((plan, saved))
}

/// Sets the sound in the background. A failure leaves the setup open for the next start.
pub(crate) fn begin(app: &mut UltraFastApp, cx: &mut Context<UltraFastApp>) {
    let job = app
        .store
        .spawn_backend(|backend| async move { settle(&*backend).await });
    cx.spawn(async move |view, cx| {
        let outcome = job.await;
        let _ = view.update(cx, |app, cx| match outcome {
            Ok(Ok((plan, saved))) => {
                if let Some(config) = saved {
                    app.apply_config(config, cx);
                }
                app.store.sound_card = plan.card();
                cx.notify();
            }
            Ok(Err(error)) => tracing::debug!(%error, "first-run sound setup was skipped"),
            Err(error) => tracing::debug!(%error, "first-run sound setup was skipped"),
        });
    })
    .detach();
}

fn answer(app: &mut UltraFastApp, use_exclusive: bool, cx: &mut Context<UltraFastApp>) {
    let offer = app.store.sound_card.take();
    let request = if use_exclusive {
        sound_only(AudioOptimizationProfile::BitPerfect)
    } else {
        dismiss_request()
    };
    let confirmed = app.store.t(
        "Playing the original sound. You can change this in Settings, under Audio & output.",
        "原音のまま再生します。設定の「音声と出力」でいつでも戻せます。",
    );
    app.run_backend_with_err(
        move |backend| async move {
            let _guard = CONFIG_WRITE.lock().await;
            backend.apply_hardware_setup(request).await
        },
        move |app, config, cx| {
            app.apply_config(config, cx);
            if use_exclusive {
                app.store.toast("success", confirmed);
            }
        },
        move |app, _| app.store.sound_card = offer,
        cx,
    );
    cx.notify();
}

pub(super) fn card(
    store: &AppStore,
    palette: &RytmThemePalette,
    glass: Option<GlassMode>,
    radius: gpui::Pixels,
    cx: &Context<UltraFastApp>,
) -> Option<Div> {
    let card = store
        .sound_card
        .as_ref()
        .filter(|card| card.still_holds(&store.config))?;
    let choices = match card {
        SoundCard::Tuned(_) => [
            Button::new("home-sound-settings")
                .label(store.t("Sound settings", "音の設定"))
                .on_click(cx.listener(|app, _, window, cx| {
                    app.store.sound_card = None;
                    app.dispatch(ControlAction::SettingsTab(SettingsTab::Audio), window, cx);
                })),
            Button::new("home-sound-close")
                .ghost()
                .label(store.t("Close", "閉じる"))
                .on_click(cx.listener(|app, _, _, cx| {
                    app.store.sound_card = None;
                    cx.notify();
                })),
        ],
        SoundCard::Offer { .. } => [
            Button::new("home-sound-use")
                .primary()
                .label(store.t("Use it", "使う"))
                .on_click(cx.listener(|app, _, _, cx| answer(app, true, cx))),
            Button::new("home-sound-decline")
                .label(store.t("Don't use it", "使わない"))
                .on_click(cx.listener(|app, _, _, cx| answer(app, false, cx))),
        ],
    };
    Some(
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_x_4()
            .gap_y_2()
            .px_4()
            .py_3()
            .rounded(radius)
            .border_1()
            .map(|panel| {
                plate(
                    panel,
                    glass,
                    palette,
                    Surface::Card,
                    rgb(palette.elevated),
                    rgb(palette.border),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w(px(260.0))
                    .items_center()
                    .gap_3()
                    .child(
                        icon(IconName::Headphones)
                            .size(px(16.0))
                            .flex_shrink_0()
                            .text_color(rgb(palette.accent)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.0))
                            .line_height(px(20.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.foreground))
                            .child(card.text(store.locale)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .children(choices.map(|choice| choice.small().into_any_element())),
            ),
    )
}

#[cfg(test)]
mod tests {
    use rytm_core::{AudioDeviceInfo, SheetSageBackendTier};

    use super::*;
    use crate::state::tests::{sample_diagnosis, test_store};

    fn output(name: &str, device_kind: &str, interface_kind: &str) -> HardwareDiagnosis {
        let device = AudioDeviceInfo {
            id: "out".into(),
            name: name.into(),
            is_default: true,
            supports_exclusive: true,
            device_kind: device_kind.into(),
            interface_kind: interface_kind.into(),
            mix_rate_hz: 48_000,
            mix_channels: 2,
            ..Default::default()
        };
        sample_diagnosis("windows", "x86_64", Vec::new(), vec![device])
    }

    fn speakers() -> HardwareDiagnosis {
        output("スピーカー (Realtek Audio)", "speakers", "pci")
    }

    fn earbuds() -> HardwareDiagnosis {
        output("ヘッドホン (WF-1000XM5)", "headphones", "bluetooth")
    }

    fn dac() -> HardwareDiagnosis {
        output("スピーカー (FiiO K7)", "speakers", "usb")
    }

    #[test]
    fn speakers_and_bluetooth_are_set_without_a_question_and_only_the_sound_changes() {
        for (pc, profile) in [
            (speakers(), AudioOptimizationProfile::StudioBalanced),
            (earbuds(), AudioOptimizationProfile::WirelessSafe),
        ] {
            let mut config = AppConfig::default();
            config.sheetsage.enabled = true;
            config.sheetsage.preferred_tier = Some(SheetSageBackendTier::Cuda126);
            let before = config.clone();

            let plan = Plan::for_pc(&config, &pc);
            assert_eq!(plan, Plan::Apply(profile));
            plan.request().unwrap().apply_to(&mut config);
            assert_eq!(config.audio_profile, Some(profile));
            assert!(config.hardware_setup_completed && !config.wasapi_exclusive);
            assert_eq!(config.sheetsage, before.sheetsage);
            assert_eq!(config.audio_output_device, before.audio_output_device);

            let card = plan.card().unwrap();
            assert!(card.still_holds(&config));
            config.audio_profile = Some(AudioOptimizationProfile::BitPerfect);
            assert!(!card.still_holds(&config), "the dialog chose another sound");
        }
    }

    #[test]
    fn a_dac_is_asked_about_by_name_and_nothing_is_saved_before_the_answer() {
        let config = AppConfig::default();
        let plan = Plan::for_pc(&config, &dac());
        assert_eq!(plan.request(), None);
        let card = plan.card().unwrap();
        assert!(card.text(Locale::Ja).starts_with("FiiO K7 で"));
        assert!(card.still_holds(&config));

        let mut used = config.clone();
        sound_only(AudioOptimizationProfile::BitPerfect).apply_to(&mut used);
        assert!(used.wasapi_exclusive && used.hardware_setup_completed);
        let mut declined = config.clone();
        dismiss_request().apply_to(&mut declined);
        assert!(!card.still_holds(&used) && !card.still_holds(&declined));
        declined.hardware_setup_completed = false;
        assert_eq!(declined, config);
    }

    #[test]
    fn a_sound_the_listener_already_tuned_stays_as_it_is_on_every_pc() {
        let changes: [fn(&mut AppConfig); 6] = [
            |config| config.eq.preset = "Rock".into(),
            |config| config.eq.bands_db[0] = 3.0,
            |config| config.audio_output_device = Some("dac".into()),
            |config| config.wasapi_exclusive = true,
            |config| config.bluetooth_music_mode = false,
            |config| config.audio_profile = Some(AudioOptimizationProfile::WirelessSafe),
        ];
        for change in changes {
            let mut config = AppConfig::default();
            change(&mut config);
            for pc in [speakers(), earbuds(), dac()] {
                let plan = Plan::for_pc(&config, &pc);
                let mut after = config.clone();
                plan.request().unwrap().apply_to(&mut after);
                assert!(after.hardware_setup_completed);
                after.hardware_setup_completed = false;
                assert_eq!(after, config);
                assert_eq!(plan.card(), None);
            }
        }
    }

    #[test]
    fn a_question_returns_until_it_is_answered_and_a_tuned_sound_ends_the_setup() {
        let (runtime, store) = test_store();
        let starts = store.spawn_backend(|backend| async move {
            let mut config = backend.get_config().await?;
            config.hardware_setup_completed = false;
            backend.update_config(config.clone()).await?;
            // The mock PC plays through a DAC.
            let asked = [settle(&*backend).await?, settle(&*backend).await?];

            config.bluetooth_music_mode = false;
            backend.update_config(config).await?;
            let tuned = settle(&*backend).await?;
            BackendResult::Ok((asked, tuned, settle(&*backend).await?))
        });
        let (asked, tuned, later) = runtime.block_on(starts).unwrap().unwrap();
        for (plan, saved) in asked {
            assert!(matches!(plan, Plan::Ask { .. }), "{plan:?}");
            assert_eq!(saved, None);
        }
        assert_eq!(tuned.0, Plan::KeepOwnSound);
        let saved = tuned.1.unwrap();
        assert!(saved.hardware_setup_completed && !saved.bluetooth_music_mode);
        assert_eq!(later, (Plan::Done, None));
    }

    #[test]
    fn only_a_bracketed_adapter_shortens_the_name_of_an_output() {
        assert_eq!(adapter_name("スピーカー (FiiO K7)"), "FiiO K7");
        assert_eq!(adapter_name("Speakers (Chord (Mojo 2))"), "Chord (Mojo 2)");
        for whole in ["FiiO K7", "Output ()", "DAC (left"] {
            assert_eq!(adapter_name(whole), whole);
        }
    }
}
