//! The first start. The app looks at the PC by itself and sets the sound, and Home says what it
//! did. Exclusive output is the one thing it only asks about, because it silences other apps.

use gpui::{
    Context, Div, FontWeight, IntoElement, ParentElement, Styled, Window, div,
    prelude::FluentBuilder as _, px, rgb,
};
use gpui_component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
};
use rytm_core::{
    AppConfig, ApplyHardwareSetupRequest, AudioOptimizationProfile, GlassMode, HardwareDiagnosis,
};
use rytm_server::{BackendError, BackendResult, RytmBackend};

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
    /// Shared output surprises nobody, so it is set at once. The card says so, or asks whether
    /// a DAC may have more.
    Set(SoundCard),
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
            (AudioOptimizationProfile::BitPerfect, Some(device)) => Self::Set(SoundCard::Offer {
                id: device.id.clone(),
                name: if diagnosis.os == "windows" {
                    adapter_name(&device.name).to_owned()
                } else {
                    device.name.clone()
                },
            }),
            (AudioOptimizationProfile::BitPerfect, None) => {
                Self::Set(SoundCard::Tuned(AudioOptimizationProfile::StudioBalanced))
            }
            (shared, _) => Self::Set(SoundCard::Tuned(shared)),
        }
    }

    /// What is saved at once. It always finishes the setup, so nothing here returns at the next
    /// start.
    fn request(&self) -> Option<ApplyHardwareSetupRequest> {
        match self {
            Self::Done => None,
            Self::KeepOwnSound => Some(dismiss_request()),
            Self::Set(SoundCard::Tuned(profile)) => Some(sound_only(*profile)),
            Self::Set(SoundCard::Offer { .. }) => {
                Some(sound_only(AudioOptimizationProfile::StudioBalanced))
            }
        }
    }

    fn card(self) -> Option<SoundCard> {
        match self {
            Self::Done | Self::KeepOwnSound => None,
            Self::Set(card) => Some(card),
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

/// The original sound for one output, and for no other that may be active by then.
fn exclusive_on(id: &str) -> ApplyHardwareSetupRequest {
    ApplyHardwareSetupRequest {
        for_device: Some(id.to_owned()),
        ..sound_only(AudioOptimizationProfile::BitPerfect)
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
    /// Asks about the output with this ID, and stands only while that one is active.
    Offer {
        id: String,
        name: String,
    },
}

impl SoundCard {
    /// Settings can change the sound, and the PC its output, while the card is up.
    fn still_holds(&self, config: &AppConfig, active_output: &str) -> bool {
        match self {
            Self::Tuned(profile) => config.audio_profile == Some(*profile),
            Self::Offer { id, .. } => id == active_output && !config.wasapi_exclusive,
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
            Self::Offer { name, .. } => match locale {
                Locale::En => format!(
                    "{name} can play the original sound as it is. Other apps stay silent while music plays. You can change this in Settings later."
                ),
                Locale::Ja => format!(
                    "{name} で原音のまま聴けます。再生中はほかのアプリの音が鳴りません。あとから設定で変えられます。"
                ),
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

/// Asks which output is active whenever that may have changed, as long as the card asks about
/// one of them.
pub(super) fn follow_output(
    app: &UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    if !matches!(app.store.sound_card, Some(SoundCard::Offer { .. })) {
        return;
    }
    let revision = app.store.playback.output_revision;
    let asked = window.use_keyed_state("home-output-revision", cx, |_, _| None);
    if *asked.read(cx) == Some(revision) {
        return;
    }
    asked.update(cx, |asked, _| *asked = Some(revision));
    app.run_backend(
        |backend| async move { backend.audio_devices().await },
        move |app, output, _| {
            if app.store.playback.output_revision == revision {
                app.store.audio_output = output;
            }
        },
        cx,
    );
}

/// Takes a yes to the output with this ID. The answer is `None` when another one is active by
/// now, and then everything stays as it was.
async fn consent(backend: &dyn RytmBackend, id: &str) -> BackendResult<Option<AppConfig>> {
    let _guard = CONFIG_WRITE.lock().await;
    match backend.apply_hardware_setup(exclusive_on(id)).await {
        Err(BackendError::BadRequest(reason)) if reason == "output_changed" => Ok(None),
        answer => answer.map(Some),
    }
}

fn accept(app: &mut UltraFastApp, id: String, cx: &mut Context<UltraFastApp>) {
    let offer = app.store.sound_card.take();
    app.run_backend_with_err(
        move |backend| async move { consent(&*backend, &id).await },
        |app, config, cx| {
            if let Some(config) = config {
                app.apply_config(config, cx);
                let message = app.store.t(
                    "Playing the original sound. You can change this in Settings, under Audio & output.",
                    "原音のまま再生します。設定の「音声と出力」でいつでも戻せます。",
                );
                app.store.toast("success", message);
            } else {
                let message = app.store.t(
                    "The output has changed, so nothing was changed.",
                    "出力先が変わったため、設定は変えていません。",
                );
                app.store.toast("info", message);
            }
        },
        move |app, _| app.store.sound_card = offer,
        cx,
    );
    cx.notify();
}

fn close(app: &mut UltraFastApp, cx: &mut Context<UltraFastApp>) {
    app.store.sound_card = None;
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
        .filter(|card| card.still_holds(&store.config, &store.audio_output.active_device))?;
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
                .on_click(cx.listener(|app, _, _, cx| close(app, cx))),
        ],
        SoundCard::Offer { id, .. } => {
            let id = id.clone();
            [
                Button::new("home-sound-use")
                    .primary()
                    .label(store.t("Use it", "使う"))
                    .on_click(cx.listener(move |app, _, _, cx| accept(app, id.clone(), cx))),
                Button::new("home-sound-decline")
                    .label(store.t("Don't use it", "使わない"))
                    .on_click(cx.listener(|app, _, _, cx| close(app, cx))),
            ]
        }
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
                            .text_size(px(14.0))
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
            assert_eq!(plan, Plan::Set(SoundCard::Tuned(profile)));
            plan.request().unwrap().apply_to(&mut config);
            assert_eq!(config.audio_profile, Some(profile));
            assert!(config.hardware_setup_completed && !config.wasapi_exclusive);
            assert_eq!(config.sheetsage, before.sheetsage);
            assert_eq!(config.audio_output_device, before.audio_output_device);

            let card = plan.card().unwrap();
            assert!(card.still_holds(&config, "out"));
            config.audio_profile = Some(AudioOptimizationProfile::BitPerfect);
            assert!(
                !card.still_holds(&config, "out"),
                "the dialog chose another sound"
            );
        }
    }

    #[test]
    fn a_dac_gets_the_ordinary_sound_at_once_and_the_question_leaves_nothing_open() {
        let mut config = AppConfig::default();
        let plan = Plan::for_pc(&config, &dac());
        plan.request().unwrap().apply_to(&mut config);
        assert!(config.hardware_setup_completed && !config.wasapi_exclusive);
        assert_eq!(
            config.audio_profile,
            Some(AudioOptimizationProfile::StudioBalanced)
        );
        assert_eq!(Plan::for_pc(&config, &dac()), Plan::Done);

        let card = plan.card().unwrap();
        assert!(card.still_holds(&config, "out"));
        assert_eq!(
            card.text(Locale::Ja),
            "FiiO K7 で原音のまま聴けます。再生中はほかのアプリの音が鳴りません。\
             あとから設定で変えられます。"
        );
        assert_eq!(
            card.text(Locale::En),
            "FiiO K7 can play the original sound as it is. Other apps stay silent while music \
             plays. You can change this in Settings later."
        );
    }

    #[test]
    fn the_question_stands_only_while_its_output_is_active_and_not_exclusive_already() {
        let mut config = AppConfig::default();
        let card = Plan::for_pc(&config, &dac()).card().unwrap();
        assert!(card.still_holds(&config, "out"));
        for elsewhere in ["speakers", "Headless Clock"] {
            assert!(!card.still_holds(&config, elsewhere), "{elsewhere}");
        }
        config.wasapi_exclusive = true;
        assert!(!card.still_holds(&config, "out"), "nothing is left to ask");
    }

    #[test]
    fn a_yes_turns_exclusive_output_on_for_the_output_it_named_and_for_no_other() {
        let (runtime, store) = test_store();
        let answers = store.spawn_backend(|backend| async move {
            // The mock PC plays through a DAC with the ID "wasapi-dac".
            let before = backend.get_config().await?;
            let elsewhere = consent(&*backend, "speakers").await?;
            let after = backend.get_config().await?;
            let here = consent(&*backend, "wasapi-dac").await?;
            BackendResult::Ok((before, elsewhere, after, here))
        });
        let (before, elsewhere, after, here) = runtime.block_on(answers).unwrap().unwrap();
        assert_eq!(elsewhere, None);
        assert_eq!(after, before);
        let used = here.unwrap();
        assert!(used.wasapi_exclusive && used.hardware_setup_completed);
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
    fn the_first_start_finishes_the_setup_whatever_it_finds_and_the_next_one_is_silent() {
        let (runtime, store) = test_store();
        let starts = store.spawn_backend(|backend| async move {
            let mut config = backend.get_config().await?;
            config.hardware_setup_completed = false;
            backend.update_config(config.clone()).await?;
            // The mock PC plays through a DAC.
            let dac = [settle(&*backend).await?, settle(&*backend).await?];

            config.bluetooth_music_mode = false;
            backend.update_config(config).await?;
            let tuned = [settle(&*backend).await?, settle(&*backend).await?];
            BackendResult::Ok((dac, tuned))
        });
        let ([asked, later], [tuned, later_too]) = runtime.block_on(starts).unwrap().unwrap();
        assert!(matches!(asked.0.card(), Some(SoundCard::Offer { .. })));
        let saved = asked.1.unwrap();
        assert!(saved.hardware_setup_completed && !saved.wasapi_exclusive);
        assert_eq!(later, (Plan::Done, None));

        assert_eq!(tuned.0, Plan::KeepOwnSound);
        let saved = tuned.1.unwrap();
        assert!(saved.hardware_setup_completed && !saved.bluetooth_music_mode);
        assert_eq!(later_too, (Plan::Done, None));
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
