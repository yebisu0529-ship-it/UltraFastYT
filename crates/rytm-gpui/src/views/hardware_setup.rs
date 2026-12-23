//! First-run hardware diagnosis and sound profile setup. It changes this app's own
//! configuration only and never touches OS or registry audio settings.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Context, Div, ElementId, Entity, Hsla, InteractiveElement, IntoElement, ParentElement,
    Stateful, StatefulInteractiveElement, Styled, Window, div, px, rgb,
};
use gpui_component::{
    ActiveTheme, Disableable, Sizable,
    button::{Button, ButtonVariants},
};
use rytm_core::{
    AppConfig, ApplyHardwareSetupRequest, AudioDeviceInfo, AudioOptimizationProfile,
    DEFAULT_SHEETSAGE_IDLE_UNLOAD_SECS, DetectedGpu, HardwareDiagnosis, SHEETSAGE_LICENSE_LABEL,
    SheetSageBackendTier, SheetSageStatus,
};

use super::settings::{audio::device_detail, close_button, group, panel_surface, property, scrim};
use crate::{
    app::UltraFastApp,
    components::loading,
    i18n::Locale,
    icons::{IconName, icon},
    theme::RytmThemePalette,
};

type AppCx<'a> = Context<'a, UltraFastApp>;
type Pair = (&'static str, &'static str);

const PANEL_WIDTH: f32 = 740.0;
const TITLEBAR_INSET: f32 = crate::components::titlebar::TITLEBAR_HEIGHT;
const SCREEN_MARGIN: f32 = 32.0;
const HEADER_AND_FOOTER: f32 = 120.0;
const MIN_BODY_HEIGHT: f32 = 160.0;
const SPEC_LABEL_WIDTH: f32 = 104.0;
const OUTPUT_LIST_HEIGHT: f32 = 160.0;
const TITLE: Pair = ("Hardware & sound setup", "環境診断と音質プロファイル");
const RECOMMENDED: Pair = ("Recommended", "推奨");
const AUTO_UNLOAD: Pair = (
    "Auto-stop when idle to free about 2.8 GB RAM",
    "アイドル時に自動停止してメモリを解放（約 2.8 GB）",
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Labels {
    pub title: Pair,
    pub detail: Pair,
}

pub const fn profile_labels(profile: AudioOptimizationProfile) -> Labels {
    match profile {
        AudioOptimizationProfile::BitPerfect => Labels {
            title: ("Bit-Perfect", "ビットパーフェクト"),
            detail: (
                "Use exclusive playback where supported. Other apps are muted while it is active. EQ and other processing are bypassed.",
                "対応機器で排他再生を使います。排他再生中は他のアプリの音が出なくなります。EQ などの加工は行いません。",
            ),
        },
        AudioOptimizationProfile::StudioBalanced => Labels {
            title: ("Studio Balanced", "スタジオバランス"),
            detail: (
                "Use shared playback for speakers and wired headphones. Loudness normalization and the true-peak limiter are turned on.",
                "スピーカーや有線ヘッドホンで共有再生を使います。ラウドネス正規化と True-Peak リミッターをオンにします。",
            ),
        },
        AudioOptimizationProfile::WirelessSafe => Labels {
            title: ("Wireless Safe", "ワイヤレス優先"),
            detail: (
                "Use shared playback with Bluetooth music mode. Loudness normalization and the true-peak limiter are turned on.",
                "Bluetooth音楽モードで共有再生を使います。ラウドネス正規化と True-Peak リミッターをオンにします。",
            ),
        },
    }
}

pub const fn tier_labels(tier: SheetSageBackendTier) -> Labels {
    match tier {
        SheetSageBackendTier::Cuda128 => Labels {
            title: ("NVIDIA CUDA 12.8", "NVIDIA CUDA 12.8"),
            detail: (
                "For RTX 50 series (Blackwell) GPUs.",
                "RTX 50 シリーズ（Blackwell）の GPU 向けです。",
            ),
        },
        SheetSageBackendTier::Cuda126 => Labels {
            title: ("NVIDIA CUDA 12.6", "NVIDIA CUDA 12.6"),
            detail: (
                "For RTX 20, 30 and 40 series GPUs.",
                "RTX 20、30、40 シリーズの GPU 向けです。",
            ),
        },
        SheetSageBackendTier::Mps => Labels {
            title: ("Apple Silicon (MPS)", "Apple Silicon (MPS)"),
            detail: (
                "Uses the GPU in Apple Silicon Macs.",
                "Apple Silicon Mac の GPU を使います。",
            ),
        },
        SheetSageBackendTier::Cpu => Labels {
            title: ("CPU", "CPU"),
            detail: (
                "Works on any PC. It is slower than a GPU.",
                "どの PC でも動きます。GPU より遅くなります。",
            ),
        },
        SheetSageBackendTier::SkipLightweight => Labels {
            title: ("Skip SheetSage2", "SheetSage2を使わない"),
            detail: (
                "Installs nothing. This saves disk space and memory, and chord charts stay off.",
                "何もインストールしません。ディスクとメモリを節約し、コード譜は使えません。",
            ),
        },
    }
}

/// The engines this OS can run, in the order they are offered.
pub fn available_tiers(diagnosis: &HardwareDiagnosis) -> Vec<SheetSageBackendTier> {
    let commands = &diagnosis.sheetsage_install_commands;
    [
        (SheetSageBackendTier::Cuda128, commands.cuda128.is_some()),
        (SheetSageBackendTier::Cuda126, commands.cuda126.is_some()),
        (SheetSageBackendTier::Mps, commands.mps.is_some()),
        (SheetSageBackendTier::Cpu, true),
        (SheetSageBackendTier::SkipLightweight, true),
    ]
    .into_iter()
    .filter_map(|(tier, offered)| offered.then_some(tier))
    .collect()
}

/// An installed engine of unknown device is left alone. Only a known mismatch asks for a
/// reinstall. Both CUDA tiers report `cuda`, so they cannot be told apart here.
pub fn needs_install_command(tier: SheetSageBackendTier, status: &SheetSageStatus) -> bool {
    let wanted = match tier {
        SheetSageBackendTier::Cuda128 | SheetSageBackendTier::Cuda126 => "cuda",
        SheetSageBackendTier::Mps => "mps",
        SheetSageBackendTier::Cpu => "cpu",
        SheetSageBackendTier::SkipLightweight => return false,
    };
    !status.installed
        || status
            .device
            .as_deref()
            .filter(|device| !device.is_empty())
            .is_some_and(|device| device != wanted)
}

pub fn format_gpu_summary(gpu: &DetectedGpu) -> String {
    let mut parts = vec![gpu.name.clone()];
    parts.extend(gpu.vram_mb.map(|mb| format!("{} GiB VRAM", format_gib(mb))));
    parts.extend(
        gpu.compute_capability
            .map(|(major, minor)| format!("CC {major}.{minor}")),
    );
    parts.join(" · ")
}

pub fn dismiss_request() -> ApplyHardwareSetupRequest {
    ApplyHardwareSetupRequest {
        dismiss_only: true,
        ..Default::default()
    }
}

fn format_gib(mb: u64) -> String {
    let gib = mb as f64 / 1024.0;
    if gib >= 10.0 || (gib - gib.round()).abs() < 0.05 {
        format!("{gib:.0}")
    } else {
        format!("{gib:.1}")
    }
}

fn os_label(os: &str) -> String {
    match os {
        "windows" => "Windows".into(),
        "macos" => "macOS".into(),
        "linux" => "Linux".into(),
        other => other.to_owned(),
    }
}

fn output_summary(device: &AudioDeviceInfo, ja: bool) -> String {
    let detail = device_detail(device, ja);
    if detail.is_empty() {
        device.name.clone()
    } else {
        format!("{} · {detail}", device.name)
    }
}

fn cpu_summary(diagnosis: &HardwareDiagnosis, ja: bool) -> String {
    let cores = if ja {
        format!("論理コア {} 個", diagnosis.logical_cores)
    } else {
        format!("{} logical cores", diagnosis.logical_cores)
    };
    match diagnosis
        .cpu_brand
        .as_deref()
        .map(str::trim)
        .filter(|brand| !brand.is_empty())
    {
        Some(brand) => format!("{brand} · {cores}"),
        None => cores,
    }
}

fn resample_hint(diagnosis: &HardwareDiagnosis, profile: AudioOptimizationProfile) -> Option<u32> {
    diagnosis
        .os_mix_resample_hint_hz
        .filter(|_| profile != AudioOptimizationProfile::BitPerfect)
}

fn resample_tip(locale: Locale, hz: u32) -> String {
    let khz = f64::from(hz) / 1000.0;
    match locale {
        Locale::En => format!(
            "Your OS shared output is {khz} kHz. YouTube Music 48 kHz audio may be resampled in shared mode. You can leave your OS settings as they are."
        ),
        Locale::Ja => format!(
            "OSの共有出力は {khz} kHz です。YouTube Music の 48 kHz 音声は共有モードで変換されることがあります。OSの設定はそのままで使えます。"
        ),
    }
}

fn install_lead(locale: Locale, status: &SheetSageStatus) -> String {
    let device = status
        .device
        .as_deref()
        .filter(|device| status.installed && !device.is_empty());
    match (locale, device) {
        (Locale::En, Some(device)) => format!(
            "The installed engine runs on {device}. Run this command in a terminal to switch."
        ),
        (Locale::En, None) => {
            "SheetSage2 is not installed. Run this command in a terminal to add it.".into()
        }
        (Locale::Ja, Some(device)) => format!(
            "インストール済みのエンジンは {device} で動作しています。ターミナルで次のコマンドを実行すると切り替えられます。"
        ),
        (Locale::Ja, None) => {
            "SheetSage2 は未インストールです。ターミナルで次のコマンドを実行すると追加できます。"
                .into()
        }
    }
}

/// What the form shows. It is seeded once for each opening of the setup and then holds the
/// picks until Apply, so a refresh of the diagnosis never resets them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct HardwareSetupUi {
    audio_profile: AudioOptimizationProfile,
    set_output_device: bool,
    audio_output_device: Option<String>,
    /// The last name seen for the pinned device, so it stays readable once it is offline.
    audio_output_name: Option<String>,
    output_list_open: bool,
    sheetsage_tier: SheetSageBackendTier,
    tier_dirty: bool,
    idle_unload_secs: u32,
    idle_unload_dirty: bool,
    seeded_for_session: Option<u64>,
}

impl HardwareSetupUi {
    fn seeded(diagnosis: &HardwareDiagnosis, config: &AppConfig, session: u64) -> Self {
        let audio_profile = if config.hardware_setup_completed {
            AudioOptimizationProfile::detect_active(config, diagnosis.active_audio_device.as_ref())
        } else {
            diagnosis.recommended_audio_profile
        };
        let tiers = available_tiers(diagnosis);
        let sheetsage_tier = [
            config.sheetsage.preferred_tier,
            Some(diagnosis.recommended_sheetsage_tier),
        ]
        .into_iter()
        .flatten()
        .find(|tier| tiers.contains(tier))
        .unwrap_or(SheetSageBackendTier::Cpu);
        let audio_output_device = config.audio_output_device.clone();
        let audio_output_name = audio_output_device.as_deref().and_then(|pin| {
            diagnosis
                .audio_devices
                .iter()
                .find(|device| device.id == pin)
                .map(|device| device.name.clone())
        });
        Self {
            audio_profile,
            set_output_device: false,
            audio_output_device,
            audio_output_name,
            output_list_open: false,
            sheetsage_tier,
            tier_dirty: false,
            idle_unload_secs: if config.hardware_setup_completed {
                config.sheetsage.idle_unload_secs
            } else {
                DEFAULT_SHEETSAGE_IDLE_UNLOAD_SECS
            },
            idle_unload_dirty: false,
            seeded_for_session: Some(session),
        }
    }

    fn needs_seed(&self, session: u64) -> bool {
        self.seeded_for_session != Some(session)
    }

    /// `None` follows the system default. A pick closes the list.
    fn choose_device(&mut self, device: Option<(String, String)>) {
        self.set_output_device = true;
        (self.audio_output_device, self.audio_output_name) = match device {
            Some((id, name)) => (Some(id), Some(name)),
            None => (None, None),
        };
        self.output_list_open = false;
    }

    fn choose_tier(&mut self, tier: SheetSageBackendTier) {
        self.sheetsage_tier = tier;
        self.tier_dirty = true;
    }

    fn toggle_idle_unload(&mut self) {
        self.idle_unload_secs = if self.idle_unload_secs == 0 {
            DEFAULT_SHEETSAGE_IDLE_UNLOAD_SECS
        } else {
            0
        };
        self.idle_unload_dirty = true;
    }

    /// A saved idle length and a saved engine switch are sent only when the form changes them
    /// or when this is the first run, so an audio-only Apply cannot rewrite either.
    fn apply_request(
        &self,
        diagnosis: &HardwareDiagnosis,
        config: &AppConfig,
    ) -> ApplyHardwareSetupRequest {
        let first_run = !config.hardware_setup_completed;
        let installed = diagnosis.sheetsage_status.installed;
        let tier_changed =
            self.tier_dirty && config.sheetsage.preferred_tier != Some(self.sheetsage_tier);
        let enable_sheetsage = match self.sheetsage_tier {
            SheetSageBackendTier::SkipLightweight => Some(false),
            _ if first_run && installed => Some(true),
            _ if first_run || tier_changed => Some(installed || config.sheetsage.enabled),
            _ => None,
        };
        ApplyHardwareSetupRequest {
            dismiss_only: false,
            // The form names the output itself.
            for_device: None,
            audio_profile: Some(self.audio_profile),
            set_audio_output_device: self.set_output_device,
            audio_output_device: self.audio_output_device.clone(),
            sheetsage_tier: Some(self.sheetsage_tier),
            enable_sheetsage,
            sheetsage_idle_unload_secs: (first_run || self.idle_unload_dirty)
                .then_some(self.idle_unload_secs),
        }
    }
}

fn idle_unload_label(locale: Locale, secs: u32) -> String {
    match (locale, secs) {
        (Locale::En, 0) => "Off".into(),
        (Locale::Ja, 0) => "オフ".into(),
        (Locale::En, secs) if secs % 60 == 0 => format!("{} min", secs / 60),
        (Locale::Ja, secs) if secs % 60 == 0 => format!("{}分", secs / 60),
        (Locale::En, secs) => format!("{secs} sec"),
        (Locale::Ja, secs) => format!("{secs}秒"),
    }
}

#[derive(Debug, PartialEq, Eq)]
struct PinnedOutput {
    label: String,
    offline: bool,
}

/// A pinned device that is no longer listed keeps the last name seen for it and reads as
/// offline. Nothing reads as offline while no device is listed at all, because that says
/// nothing about this one.
fn pinned_output(
    locale: Locale,
    choice: &HardwareSetupUi,
    devices: &[&AudioDeviceInfo],
) -> Option<PinnedOutput> {
    let pin = choice.audio_output_device.as_deref()?;
    let listed = devices.iter().copied().find(|device| device.id == pin);
    let name = listed
        .map(|device| device.name.as_str())
        .or(choice.audio_output_name.as_deref())
        .unwrap_or(match locale {
            Locale::En => "Saved output device",
            Locale::Ja => "保存済みの出力先",
        });
    let offline = listed.is_none() && !devices.is_empty();
    let label = match (offline, locale) {
        (false, _) => name.to_owned(),
        (true, Locale::En) => format!("{name} (Offline)"),
        (true, Locale::Ja) => format!("{name} (未接続)"),
    };
    Some(PinnedOutput { label, offline })
}

pub fn render(
    app: &UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let ui = window.use_keyed_state("hardware-setup-ui", cx, |_, _| HardwareSetupUi::default());
    let store = &app.store;
    let session = store.hardware_setup_session;
    if let Some(diagnosis) = &store.hardware_diagnosis
        && ui.read(cx).needs_seed(session)
    {
        let seeded = HardwareSetupUi::seeded(diagnosis, &store.config, session);
        ui.update(cx, |ui, _| *ui = seeded);
    }
    let choice = ui.read(cx).clone();
    let loading = store.hardware_diagnosis_loading;
    let border = cx.theme().border;
    let surface = panel_surface(app, cx);
    let top_inset = if store.fullscreen || store.focus_mode {
        0.0
    } else {
        TITLEBAR_INSET
    };
    let available = (f32::from(window.viewport_size().height) - top_inset - SCREEN_MARGIN)
        .max(MIN_BODY_HEIGHT + HEADER_AND_FOOTER);

    let mut body = div().flex().flex_col().gap_4().child(assurance(app));
    if let Some(message) = &store.hardware_diagnosis_error {
        body = body.child(failure(app, message, cx));
    }
    body = match &store.hardware_diagnosis {
        Some(diagnosis) => body
            .child(audio_group(app, diagnosis, &choice, &ui, cx))
            .child(pc_group(app, diagnosis, &choice, &ui, cx)),
        None if store.hardware_diagnosis_error.is_none() => body.child(checking(app, cx)),
        None => body,
    };

    let header = div()
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .border_b_1()
        .border_color(border)
        .py_3()
        .px_5()
        .child(
            div()
                .text_lg()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(store.t(TITLE.0, TITLE.1)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    Button::new("hardware-refresh")
                        .ghost()
                        .small()
                        .icon(icon(IconName::RefreshCw))
                        .label(if loading {
                            store.t("Checking…", "確認中…")
                        } else {
                            store.t("Refresh", "再検出")
                        })
                        .disabled(loading)
                        .on_click(cx.listener(|app, _, _, cx| app.refresh_hardware_diagnosis(cx))),
                )
                .child(close_button("hardware-setup-close", app, cx)),
        );
    let applying = store.hardware_setup_applying;
    let can_apply = store.hardware_diagnosis.is_some() && !loading && !applying;
    let apply_ui = ui.clone();
    let footer = div()
        .flex_none()
        .flex()
        .items_center()
        .justify_end()
        .gap_2()
        .border_t_1()
        .border_color(border)
        .py_3()
        .px_5()
        .child(
            Button::new("hardware-keep")
                .small()
                .label(store.t("Keep current", "変更せず閉じる"))
                .on_click(cx.listener(|app, _, window, cx| {
                    app.dismiss_hardware_setup(cx);
                    app.window_focus.focus(window, cx);
                })),
        )
        .child(
            Button::new("hardware-apply")
                .small()
                .primary()
                .label(if applying {
                    store.t("Applying…", "適用中…")
                } else {
                    store.t("Apply optimization", "最適化を適用")
                })
                .disabled(!can_apply)
                .on_click(cx.listener(move |app, _, window, cx| {
                    let Some(diagnosis) = &app.store.hardware_diagnosis else {
                        return;
                    };
                    let request = apply_ui
                        .read(cx)
                        .apply_request(diagnosis, &app.store.config);
                    app.apply_hardware_setup(request, cx);
                    app.window_focus.focus(window, cx);
                })),
        );

    div()
        .absolute()
        .top(px(top_inset))
        .left_0()
        .right_0()
        .bottom_0()
        .flex()
        .items_center()
        .justify_center()
        .p_4()
        .child(scrim("hardware-setup-scrim", cx))
        .child(
            div()
                .occlude()
                .w(px(PANEL_WIDTH))
                .max_w_full()
                .max_h(px(available))
                .flex()
                .flex_col()
                .rounded_xl()
                .bg(surface)
                .border_1()
                .border_color(border)
                .overflow_hidden()
                .child(header)
                .child(
                    div()
                        .id("hardware-setup-body")
                        .max_h(px(available - HEADER_AND_FOOTER))
                        .overflow_y_scroll()
                        .p_4()
                        .child(body),
                )
                .child(footer),
        )
}

fn callout(name: IconName, color: u32, body: impl IntoElement) -> Div {
    let tint = rgb(color);
    div()
        .flex()
        .items_start()
        .gap_2()
        .px_3()
        .py_2()
        .rounded_md()
        .border_1()
        .border_color(tint.alpha(0.4))
        .bg(tint.alpha(0.1))
        .text_sm()
        .child(
            div()
                .flex_none()
                .pt(px(2.0))
                .text_color(tint)
                .child(icon(name)),
        )
        .child(div().flex_1().min_w_0().child(body))
}

fn assurance(app: &UltraFastApp) -> Div {
    callout(
        IconName::ShieldCheck,
        app.active_palette().accent,
        app.store.t(
            "Setup never changes your OS or registry settings. It only tunes this app. You can change it anytime in Settings.",
            "OSやレジストリの設定は変更しません。調整するのはこのアプリの設定だけです。設定画面でいつでも変更できます。",
        ),
    )
}

fn checking(app: &UltraFastApp, cx: &AppCx<'_>) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .py_8()
        .child(loading::music_wave_indicator(
            app.store.anim_phase,
            app.active_palette().accent,
            96.0,
            22.0,
        ))
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(
                    app.store
                        .t("Checking this PC…", "PCの構成を確認しています…"),
                ),
        )
}

fn failure(app: &UltraFastApp, message: &str, cx: &AppCx<'_>) -> Div {
    callout(
        IconName::CircleAlert,
        app.active_palette().danger,
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(app.store.t(
                        "Could not check this PC.",
                        "PCの構成を確認できませんでした。",
                    )),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(message.to_owned()),
            )
            .child(
                div().flex().child(
                    Button::new("hardware-retry")
                        .small()
                        .label(app.store.t("Retry", "再試行"))
                        .on_click(cx.listener(|app, _, _, cx| app.refresh_hardware_diagnosis(cx))),
                ),
            ),
    )
}

struct Card {
    title: &'static str,
    detail: &'static str,
    selected: bool,
    badge: Option<&'static str>,
}

fn toggled(selected: bool) -> gpui::accesskit::Toggled {
    if selected {
        gpui::accesskit::Toggled::True
    } else {
        gpui::accesskit::Toggled::False
    }
}

/// A focusable surface that reads as picked when `selected`. The click handler is the caller's.
/// Enter and Space on the focused surface already click it, so it has no key handler of its own.
/// A mouse click hands the focus back to the window, or Space would press the surface again
/// instead of pausing the music. Keyboard focus is a border and a tint, because a spread shadow
/// fills a surface solid on D3D11.
fn pick_surface(
    id: impl Into<ElementId>,
    selected: bool,
    p: &RytmThemePalette,
    cx: &AppCx<'_>,
) -> Stateful<Div> {
    let accent = rgb(p.accent);
    let hover = rgb(p.hover);
    div()
        .id(id)
        .tab_index(0)
        .role(gpui::accesskit::Role::RadioButton)
        .aria_toggled(toggled(selected))
        .border_1()
        .border_color(if selected { accent } else { rgb(p.border) })
        .cursor_pointer()
        .when(selected, |el| el.bg(accent.alpha(0.12)))
        .when(!selected, |el| el.hover(move |s| s.bg(hover.alpha(0.6))))
        .focus_visible(move |s| s.border_color(accent).bg(accent.alpha(0.26)))
        .on_any_mouse_down(cx.listener(|app, _, window, cx| {
            app.window_focus.focus(window, cx);
            window.prevent_default();
        }))
}

fn choice_card(
    id: impl Into<ElementId>,
    card: &Card,
    p: &RytmThemePalette,
    cx: &AppCx<'_>,
) -> Stateful<Div> {
    let accent = rgb(p.accent);
    let selected = card.selected;
    pick_surface(id, selected, p, cx)
        .aria_label(card.title)
        .aria_description(card.detail)
        .flex_1()
        .min_w(px(200.0))
        .flex()
        .flex_col()
        .gap_1()
        .p_3()
        .rounded_lg()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(p.foreground))
                        .child(card.title),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .when_some(card.badge, |row, badge| {
                            row.child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_full()
                                    .whitespace_nowrap()
                                    .text_xs()
                                    .bg(accent.alpha(0.18))
                                    .text_color(accent)
                                    .child(badge),
                            )
                        })
                        .when(selected, |row| {
                            row.child(div().text_color(accent).child(icon(IconName::Check)))
                        }),
                ),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(p.secondary_text))
                .child(card.detail),
        )
}

fn update_ui(
    ui: &Entity<HardwareSetupUi>,
    cx: &mut App,
    change: impl FnOnce(&mut HardwareSetupUi),
) {
    ui.update(cx, |ui, cx| {
        change(ui);
        cx.notify();
    });
}

fn output_row(
    id: impl Into<ElementId>,
    label: String,
    detail: String,
    selected: bool,
    p: &RytmThemePalette,
    cx: &AppCx<'_>,
) -> Stateful<Div> {
    let accent = rgb(p.accent);
    pick_surface(id, selected, p, cx)
        .aria_label(label.clone())
        .flex_none()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_1p5()
        .rounded_md()
        .text_sm()
        .child(div().flex_1().min_w_0().truncate().child(label))
        .when(!detail.is_empty(), |row| {
            row.child(
                div()
                    .max_w(px(280.0))
                    .truncate()
                    .text_xs()
                    .text_color(rgb(p.secondary_text))
                    .child(detail),
            )
        })
        .when(selected, |row| {
            row.child(
                div()
                    .flex_none()
                    .text_color(accent)
                    .child(icon(IconName::Check)),
            )
        })
}

fn output_picker(
    app: &UltraFastApp,
    diagnosis: &HardwareDiagnosis,
    choice: &HardwareSetupUi,
    ui: &Entity<HardwareSetupUi>,
    cx: &AppCx<'_>,
) -> Div {
    let store = &app.store;
    let p = app.active_palette();
    let accent = rgb(p.accent);
    let ja = store.locale == Locale::Ja;
    let system_label = store.t("Follow system default", "システム既定に追従");
    let devices: Vec<&AudioDeviceInfo> = diagnosis
        .audio_devices
        .iter()
        .filter(|device| device.id != "default" && !device.id.is_empty())
        .collect();
    let pinned = pinned_output(store.locale, choice, &devices);
    let offline = pinned.as_ref().is_some_and(|pin| pin.offline);
    let open = choice.output_list_open;

    let active = div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_1p5()
        .rounded_md()
        .border_1()
        .border_color(accent)
        .bg(accent.alpha(0.12))
        .text_sm()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(
            div().flex_1().min_w_0().truncate().child(
                pinned
                    .as_ref()
                    .map_or_else(|| system_label.to_owned(), |pin| pin.label.clone()),
            ),
        )
        .child(
            div()
                .flex_none()
                .text_color(accent)
                .child(icon(IconName::Check)),
        );
    let toggle_ui = ui.clone();
    let toggle = Button::new("hardware-output-toggle")
        .small()
        .label(if open {
            store.t("Close", "閉じる")
        } else {
            store.t("Change output", "出力先を変更")
        })
        .on_click(cx.listener(move |_, _, _, cx| {
            update_ui(&toggle_ui, cx, |ui| {
                ui.output_list_open = !ui.output_list_open;
            });
        }));

    let list = open.then(|| {
        let system_ui = ui.clone();
        let mut rows = vec![
            output_row(
                "hardware-output-system",
                system_label.to_owned(),
                String::new(),
                pinned.is_none(),
                &p,
                cx,
            )
            .on_click(cx.listener(move |app, _, window, cx| {
                update_ui(&system_ui, cx, |ui| ui.choose_device(None));
                app.window_focus.focus(window, cx);
            })),
        ];
        if let Some(pin) = pinned.as_ref().filter(|pin| pin.offline) {
            let keep_ui = ui.clone();
            rows.push(
                output_row(
                    "hardware-output-offline",
                    pin.label.clone(),
                    String::new(),
                    true,
                    &p,
                    cx,
                )
                .on_click(cx.listener(move |app, _, window, cx| {
                    update_ui(&keep_ui, cx, |ui| ui.output_list_open = false);
                    app.window_focus.focus(window, cx);
                })),
            );
        }
        rows.extend(devices.iter().enumerate().map(|(index, device)| {
            let picked = (device.id.clone(), device.name.clone());
            let ui = ui.clone();
            output_row(
                ("hardware-output", index),
                device.name.clone(),
                device_detail(device, ja),
                choice.audio_output_device.as_deref() == Some(device.id.as_str()),
                &p,
                cx,
            )
            .on_click(cx.listener(move |app, _, window, cx| {
                update_ui(&ui, cx, |ui| ui.choose_device(Some(picked.clone())));
                app.window_focus.focus(window, cx);
            }))
        }));
        div()
            .id("hardware-output-list")
            .max_h(px(OUTPUT_LIST_HEIGHT))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1()
            .children(rows)
    });

    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(active)
                .child(toggle),
        )
        .children(list)
        .when(offline, |view| {
            view.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(store.t(
                        "The selected device is offline. It will be used again when it reconnects.",
                        "選んだ機器が未接続です。再接続するとその機器に戻ります。",
                    )),
            )
        })
}

fn audio_group(
    app: &UltraFastApp,
    diagnosis: &HardwareDiagnosis,
    choice: &HardwareSetupUi,
    ui: &Entity<HardwareSetupUi>,
    cx: &AppCx<'_>,
) -> Div {
    let store = &app.store;
    let p = app.active_palette();
    let ja = store.locale == Locale::Ja;
    let muted = cx.theme().muted_foreground;
    let current = diagnosis.active_audio_device.as_ref().map_or_else(
        || {
            store
                .t("No audio output found.", "音声出力が見つかりません。")
                .to_owned()
        },
        |device| output_summary(device, ja),
    );
    let output = div()
        .flex()
        .flex_col()
        .gap_1()
        .rounded_lg()
        .bg(cx.theme().muted)
        .p_3()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_xs()
                .text_color(muted)
                .child(icon(IconName::Volume2))
                .child(store.t("Current output", "現在の出力")),
        )
        .child(
            div()
                .text_sm()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(current),
        );

    let tip = resample_hint(diagnosis, choice.audio_profile)
        .map(|hz| callout(IconName::Info, p.muted_text, resample_tip(store.locale, hz)));
    let warning = diagnosis.bluetooth_handsfree_warning.then(|| {
        callout(
            IconName::TriangleAlert,
            p.warning,
            store.t(
                "This headset is using the Hands-Free format. That format is low-rate mono. Choose the stereo output, or stop using the headset microphone.",
                "このヘッドセットはハンズフリー通話の形式で接続されています。この形式は低いサンプリング周波数のモノラルです。ステレオ出力を選ぶか、ヘッドセットのマイクを使わないでください。",
            ),
        )
    });
    let cards = AudioOptimizationProfile::ALL
        .into_iter()
        .enumerate()
        .map(|(index, profile)| {
            let labels = profile_labels(profile);
            let ui = ui.clone();
            let card = Card {
                title: store.t(labels.title.0, labels.title.1),
                detail: store.t(labels.detail.0, labels.detail.1),
                selected: choice.audio_profile == profile,
                badge: (diagnosis.recommended_audio_profile == profile)
                    .then_some(store.t(RECOMMENDED.0, RECOMMENDED.1)),
            };
            choice_card(("hardware-profile", index), &card, &p, cx).on_click(cx.listener(
                move |_, _, _, cx| {
                    ui.update(cx, |ui, cx| {
                        ui.audio_profile = profile;
                        cx.notify();
                    });
                },
            ))
        });

    group(
        store.t("Audio output & sound profile", "音声出力と音質プロファイル"),
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(output)
            .child(output_picker(app, diagnosis, choice, ui, cx))
            .children(tip)
            .children(warning)
            .child(div().flex().flex_wrap().gap_2().children(cards)),
        cx,
    )
}

fn spec_row(label: &'static str, values: Vec<String>, muted: Hsla) -> Div {
    div()
        .flex()
        .gap_3()
        .text_sm()
        .child(
            div()
                .w(px(SPEC_LABEL_WIDTH))
                .flex_none()
                .text_color(muted)
                .child(label),
        )
        .child(div().flex_1().min_w_0().flex().flex_col().children(values))
}

fn install_block(
    app: &UltraFastApp,
    diagnosis: &HardwareDiagnosis,
    tier: SheetSageBackendTier,
    cx: &AppCx<'_>,
) -> Div {
    let store = &app.store;
    let command = diagnosis
        .sheetsage_install_commands
        .command_for(tier)
        .to_owned();
    let copied = command.clone();
    div()
        .flex()
        .flex_col()
        .gap_2()
        .rounded_lg()
        .bg(cx.theme().muted)
        .p_3()
        .child(
            div()
                .text_sm()
                .child(install_lead(store.locale, &diagnosis.sheetsage_status)),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .border_1()
                        .border_color(cx.theme().border)
                        .text_xs()
                        .child(command),
                )
                .child(
                    Button::new("hardware-copy-command")
                        .small()
                        .icon(icon(IconName::Copy))
                        .label(store.t("Copy command", "コピー"))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(copied.clone()));
                            let message = app.store.t(
                                "Install command copied.",
                                "インストールコマンドをコピーしました。",
                            );
                            app.store.toast("info", message);
                            cx.notify();
                        })),
                ),
        )
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(store.t(SHEETSAGE_LICENSE_LABEL, "CC BY-NC 4.0 (非商用)")),
        )
}

fn pc_group(
    app: &UltraFastApp,
    diagnosis: &HardwareDiagnosis,
    choice: &HardwareSetupUi,
    ui: &Entity<HardwareSetupUi>,
    cx: &AppCx<'_>,
) -> Div {
    let store = &app.store;
    let p = app.active_palette();
    let ja = store.locale == Locale::Ja;
    let muted = cx.theme().muted_foreground;
    let memory = if diagnosis.total_ram_mb == 0 {
        store.t("Unknown", "不明").to_owned()
    } else {
        format!("{} GiB", format_gib(diagnosis.total_ram_mb))
    };
    let gpus = if diagnosis.gpus.is_empty() {
        vec![store.t("None found", "検出されません").to_owned()]
    } else {
        diagnosis.gpus.iter().map(format_gpu_summary).collect()
    };
    let mut rows = vec![
        (
            store.t("System", "システム"),
            vec![format!("{} · {}", os_label(&diagnosis.os), diagnosis.arch)],
        ),
        (store.t("CPU", "CPU"), vec![cpu_summary(diagnosis, ja)]),
        (store.t("Memory", "メモリ"), vec![memory]),
    ];
    if let Some(mb) = diagnosis.free_disk_mb {
        rows.push((
            store.t("Free disk", "ディスク空き容量"),
            vec![format!("{} GiB", format_gib(mb))],
        ));
    }
    rows.push((store.t("GPU", "GPU"), gpus));
    let specs = div().flex().flex_col().gap_1().children(
        rows.into_iter()
            .map(|(label, values)| spec_row(label, values, muted)),
    );

    let tiers = available_tiers(diagnosis)
        .into_iter()
        .enumerate()
        .map(|(index, tier)| {
            let labels = tier_labels(tier);
            let ui = ui.clone();
            let card = Card {
                title: store.t(labels.title.0, labels.title.1),
                detail: store.t(labels.detail.0, labels.detail.1),
                selected: choice.sheetsage_tier == tier,
                badge: (diagnosis.recommended_sheetsage_tier == tier)
                    .then_some(store.t(RECOMMENDED.0, RECOMMENDED.1)),
            };
            choice_card(("hardware-tier", index), &card, &p, cx)
                .min_w(px(300.0))
                .on_click(cx.listener(move |_, _, _, cx| {
                    update_ui(&ui, cx, |ui| ui.choose_tier(tier));
                }))
        });
    let install = needs_install_command(choice.sheetsage_tier, &diagnosis.sheetsage_status)
        .then(|| install_block(app, diagnosis, choice.sheetsage_tier, cx));
    let unload = idle_unload_control(app, choice, ui, cx);

    group(
        store.t(
            "PC specs & SheetSage2 chord charts",
            "PCスペックと SheetSage2 コード譜",
        ),
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(specs)
            .child(div().flex().flex_wrap().gap_2().children(tiers))
            .children(install)
            .child(unload),
        cx,
    )
}

/// The switch for auto-unload. It stays on screen when SheetSage2 is skipped, with a note,
/// so a saved value is never dropped without a word.
fn idle_unload_control(
    app: &UltraFastApp,
    choice: &HardwareSetupUi,
    ui: &Entity<HardwareSetupUi>,
    cx: &AppCx<'_>,
) -> Div {
    let store = &app.store;
    let p = app.active_palette();
    let on = choice.idle_unload_secs != 0;
    let toggle_ui = ui.clone();
    let switch = pick_surface("hardware-auto-unload", on, &p, cx)
        .role(gpui::accesskit::Role::Switch)
        .aria_label(store.t(AUTO_UNLOAD.0, AUTO_UNLOAD.1))
        .flex()
        .items_center()
        .gap_1()
        .px_3()
        .py_1()
        .rounded_md()
        .text_sm()
        .child(idle_unload_label(store.locale, choice.idle_unload_secs))
        .when(on, |switch| {
            switch.child(div().text_color(rgb(p.accent)).child(icon(IconName::Check)))
        })
        .on_click(cx.listener(move |_, _, _, cx| {
            update_ui(&toggle_ui, cx, HardwareSetupUi::toggle_idle_unload);
        }));
    let skipped = choice.sheetsage_tier == SheetSageBackendTier::SkipLightweight;
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(property(store.t(AUTO_UNLOAD.0, AUTO_UNLOAD.1), switch))
        .when(skipped, |view| {
            view.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(store.t(
                        "This setting is saved. It has no effect while SheetSage2 is skipped.",
                        "この設定は保存されますが、SheetSage2 を使わない間は働きません。",
                    )),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::tests::sample_diagnosis;
    use rytm_core::GpuVendor;

    fn nvidia(name: &str, vram_mb: u64) -> DetectedGpu {
        DetectedGpu {
            name: name.into(),
            vendor: GpuVendor::Nvidia,
            vram_mb: Some(vram_mb),
            compute_capability: None,
        }
    }

    fn usb_dac() -> AudioDeviceInfo {
        AudioDeviceInfo {
            id: "usb".into(),
            name: "USB DAC".into(),
            is_default: true,
            supports_exclusive: true,
            interface_kind: "usb".into(),
            mix_rate_hz: 96_000,
            mix_channels: 2,
            ..Default::default()
        }
    }

    fn headset() -> AudioDeviceInfo {
        AudioDeviceInfo {
            id: "headset".into(),
            name: "Headset".into(),
            is_default: true,
            interface_kind: "bluetooth".into(),
            mix_rate_hz: 44_100,
            mix_channels: 2,
            ..Default::default()
        }
    }

    fn status(installed: bool, device: Option<&str>) -> SheetSageStatus {
        let mut status =
            sample_diagnosis("linux", "x86_64", Vec::new(), Vec::new()).sheetsage_status;
        status.installed = installed;
        status.device = device.map(str::to_owned);
        status
    }

    fn windows_with_dac() -> HardwareDiagnosis {
        sample_diagnosis(
            "windows",
            "x86_64",
            vec![nvidia("NVIDIA GeForce RTX 5090", 32_768)],
            vec![usb_dac()],
        )
    }

    #[test]
    fn a_first_run_seeds_the_recommendations_of_this_pc() {
        let diagnosis = windows_with_dac();
        let seeded = HardwareSetupUi::seeded(&diagnosis, &AppConfig::default(), 3);
        assert_eq!(seeded.audio_profile, AudioOptimizationProfile::BitPerfect);
        assert_eq!(seeded.sheetsage_tier, SheetSageBackendTier::Cuda128);
        assert_eq!(seeded.idle_unload_secs, 300);
        assert!(!seeded.idle_unload_dirty && !seeded.tier_dirty);
        assert!(!seeded.set_output_device && !seeded.output_list_open);
        assert_eq!(seeded.audio_output_device, None);
        assert_eq!(seeded.seeded_for_session, Some(3));
    }

    #[test]
    fn a_reopened_setup_shows_what_is_saved_not_what_is_recommended() {
        let diagnosis = windows_with_dac();
        let mut config = AppConfig {
            hardware_setup_completed: true,
            audio_profile: Some(AudioOptimizationProfile::WirelessSafe),
            audio_output_device: Some("usb".into()),
            ..AppConfig::default()
        };
        config.sheetsage.preferred_tier = Some(SheetSageBackendTier::Cuda126);
        config.sheetsage.idle_unload_secs = 0;
        let saved = HardwareSetupUi::seeded(&diagnosis, &config, 1);
        assert_eq!(saved.audio_profile, AudioOptimizationProfile::WirelessSafe);
        assert_eq!(saved.sheetsage_tier, SheetSageBackendTier::Cuda126);
        assert_eq!(saved.idle_unload_secs, 0);
        assert_eq!(saved.audio_output_name.as_deref(), Some("USB DAC"));
        assert_eq!(saved.audio_output_device.as_deref(), Some("usb"));
        assert!(!saved.set_output_device);

        config.audio_profile = None;
        let detected = HardwareSetupUi::seeded(&diagnosis, &config, 1);
        assert_eq!(
            detected.audio_profile,
            AudioOptimizationProfile::StudioBalanced
        );
        let wireless = sample_diagnosis("windows", "x86_64", Vec::new(), vec![headset()]);
        let detected = HardwareSetupUi::seeded(&wireless, &config, 1);
        assert_eq!(
            detected.audio_profile,
            AudioOptimizationProfile::WirelessSafe
        );
    }

    #[test]
    fn a_saved_tier_this_os_cannot_run_falls_back_to_one_it_can() {
        let mut config = AppConfig::default();
        config.sheetsage.preferred_tier = Some(SheetSageBackendTier::Mps);
        let windows = sample_diagnosis(
            "windows",
            "x86_64",
            vec![nvidia("RTX 3070", 8192)],
            Vec::new(),
        );
        assert_eq!(
            HardwareSetupUi::seeded(&windows, &config, 1).sheetsage_tier,
            SheetSageBackendTier::Cuda126
        );
        let rosetta_gpu = DetectedGpu {
            name: "Apple GPU".into(),
            vendor: GpuVendor::AppleSilicon,
            vram_mb: None,
            compute_capability: None,
        };
        let rosetta = sample_diagnosis("macos", "x86_64", vec![rosetta_gpu], Vec::new());
        assert_eq!(
            rosetta.recommended_sheetsage_tier,
            SheetSageBackendTier::Mps
        );
        assert_eq!(
            HardwareSetupUi::seeded(&rosetta, &AppConfig::default(), 1).sheetsage_tier,
            SheetSageBackendTier::Cpu
        );
    }

    #[test]
    fn engines_follow_what_the_os_can_run() {
        use SheetSageBackendTier::*;
        for (os, arch, expected) in [
            (
                "windows",
                "x86_64",
                vec![Cuda128, Cuda126, Cpu, SkipLightweight],
            ),
            (
                "linux",
                "x86_64",
                vec![Cuda128, Cuda126, Cpu, SkipLightweight],
            ),
            ("macos", "aarch64", vec![Mps, Cpu, SkipLightweight]),
            ("macos", "x86_64", vec![Cpu, SkipLightweight]),
        ] {
            let diagnosis = sample_diagnosis(os, arch, Vec::new(), Vec::new());
            assert_eq!(available_tiers(&diagnosis), expected, "{os} {arch}");
        }
    }

    #[test]
    fn the_install_command_shows_only_for_a_missing_or_mismatched_engine() {
        use SheetSageBackendTier::*;
        let missing = status(false, None);
        for tier in [Cuda128, Cuda126, Mps, Cpu] {
            assert!(needs_install_command(tier, &missing), "{tier:?}");
        }
        assert!(!needs_install_command(SkipLightweight, &missing));

        for (device, matching) in [
            ("cuda", [Cuda128, Cuda126]),
            ("cpu", [Cpu, Cpu]),
            ("mps", [Mps, Mps]),
        ] {
            let installed = status(true, Some(device));
            for tier in [Cuda128, Cuda126, Mps, Cpu] {
                assert_eq!(
                    needs_install_command(tier, &installed),
                    !matching.contains(&tier),
                    "{tier:?} on {device}"
                );
            }
            assert!(!needs_install_command(SkipLightweight, &installed));
        }
        for unknown in [None, Some("")] {
            for tier in [Cuda128, Cuda126, Mps, Cpu] {
                assert!(!needs_install_command(tier, &status(true, unknown)));
            }
        }
    }

    #[test]
    fn dismissing_only_records_that_the_setup_was_seen() {
        let request = dismiss_request();
        assert_eq!(
            request,
            ApplyHardwareSetupRequest {
                dismiss_only: true,
                ..Default::default()
            }
        );
        let before = AppConfig::default();
        let mut after = before.clone();
        request.apply_to(&mut after);
        assert!(after.hardware_setup_completed);
        after.hardware_setup_completed = false;
        assert_eq!(after, before);
    }

    #[test]
    fn applying_sends_the_picks_and_leaves_an_untouched_device_alone() {
        use SheetSageBackendTier::*;
        let mut installed = windows_with_dac();
        installed.sheetsage_status.installed = true;
        let first_run = AppConfig::default();
        let picks = HardwareSetupUi {
            audio_profile: AudioOptimizationProfile::BitPerfect,
            set_output_device: true,
            audio_output_device: Some("usb".into()),
            sheetsage_tier: Cuda128,
            idle_unload_secs: 300,
            seeded_for_session: Some(1),
            ..Default::default()
        };
        assert_eq!(
            picks.apply_request(&installed, &first_run),
            ApplyHardwareSetupRequest {
                dismiss_only: false,
                for_device: None,
                audio_profile: Some(AudioOptimizationProfile::BitPerfect),
                set_audio_output_device: true,
                audio_output_device: Some("usb".into()),
                sheetsage_tier: Some(Cuda128),
                enable_sheetsage: Some(true),
                sheetsage_idle_unload_secs: Some(300),
            }
        );

        let fresh = windows_with_dac();
        assert_eq!(
            picks.apply_request(&fresh, &first_run).enable_sheetsage,
            Some(false)
        );
        let mut enabled = first_run.clone();
        enabled.sheetsage.enabled = true;
        assert_eq!(
            picks.apply_request(&fresh, &enabled).enable_sheetsage,
            Some(true)
        );

        let skip = HardwareSetupUi {
            sheetsage_tier: SkipLightweight,
            idle_unload_secs: 0,
            idle_unload_dirty: true,
            ..picks.clone()
        };
        let request = skip.apply_request(&installed, &enabled);
        assert_eq!(request.enable_sheetsage, Some(false));
        assert_eq!(request.sheetsage_idle_unload_secs, Some(0));
        let mut config = AppConfig::default();
        config.sheetsage.enabled = true;
        request.apply_to(&mut config);
        assert!(!config.sheetsage.enabled);
        assert_eq!(config.sheetsage.preferred_tier, Some(SkipLightweight));

        let pinned = AppConfig {
            audio_output_device: Some("usb".into()),
            ..AppConfig::default()
        };
        let seeded = HardwareSetupUi::seeded(&installed, &pinned, 2);
        let request = seeded.apply_request(&installed, &pinned);
        assert!(!request.set_audio_output_device);
        let mut applied = pinned.clone();
        request.apply_to(&mut applied);
        assert_eq!(applied.audio_output_device.as_deref(), Some("usb"));
        assert!(applied.hardware_setup_completed);
    }

    #[test]
    fn an_untouched_idle_length_is_left_alone_and_a_touched_one_is_sent() {
        let diagnosis = windows_with_dac();
        let mut reopened = AppConfig {
            hardware_setup_completed: true,
            ..AppConfig::default()
        };
        reopened.sheetsage.idle_unload_secs = 900;
        let secs = |form: &HardwareSetupUi| {
            form.apply_request(&diagnosis, &reopened)
                .sheetsage_idle_unload_secs
        };

        let mut form = HardwareSetupUi::seeded(&diagnosis, &reopened, 1);
        assert_eq!(form.idle_unload_secs, 900);
        assert_eq!(secs(&form), None);
        form.toggle_idle_unload();
        assert_eq!(secs(&form), Some(0));
        form.toggle_idle_unload();
        assert_eq!(secs(&form), Some(300));

        let first_run = AppConfig::default();
        let form = HardwareSetupUi::seeded(&diagnosis, &first_run, 1);
        assert_eq!(
            form.apply_request(&diagnosis, &first_run)
                .sheetsage_idle_unload_secs,
            Some(300)
        );
    }

    #[test]
    fn the_idle_length_reads_in_the_unit_that_fits() {
        for (locale, secs, text) in [
            (Locale::En, 0, "Off"),
            (Locale::Ja, 0, "オフ"),
            (Locale::En, 300, "5 min"),
            (Locale::Ja, 900, "15分"),
            (Locale::En, 90, "90 sec"),
            (Locale::Ja, 90, "90秒"),
        ] {
            assert_eq!(idle_unload_label(locale, secs), text);
        }
    }

    #[test]
    fn an_audio_only_apply_keeps_a_disabled_sheetsage_disabled() {
        use SheetSageBackendTier::*;
        let mut installed = windows_with_dac();
        installed.sheetsage_status.installed = true;
        let enable = |form: &HardwareSetupUi, config: &AppConfig| {
            form.apply_request(&installed, config).enable_sheetsage
        };
        let mut reopened = AppConfig {
            hardware_setup_completed: true,
            ..AppConfig::default()
        };
        reopened.sheetsage.preferred_tier = Some(Cpu);

        let mut form = HardwareSetupUi::seeded(&installed, &reopened, 1);
        form.audio_profile = AudioOptimizationProfile::WirelessSafe;
        assert_eq!(enable(&form, &reopened), None);
        let mut applied = reopened.clone();
        form.apply_request(&installed, &reopened)
            .apply_to(&mut applied);
        assert!(!applied.sheetsage.enabled);

        form.choose_tier(Cpu);
        assert_eq!(enable(&form, &reopened), None, "the saved tier again");
        form.choose_tier(Cuda128);
        assert_eq!(enable(&form, &reopened), Some(true));
        form.choose_tier(SkipLightweight);
        assert_eq!(enable(&form, &reopened), Some(false));

        let dismissed = AppConfig {
            hardware_setup_completed: true,
            ..AppConfig::default()
        };
        let untouched = HardwareSetupUi::seeded(&installed, &dismissed, 1);
        assert_eq!(enable(&untouched, &dismissed), None);

        let first_run = AppConfig::default();
        let untouched = HardwareSetupUi::seeded(&installed, &first_run, 1);
        assert_eq!(enable(&untouched, &first_run), Some(true));
    }

    #[test]
    fn each_opening_seeds_once_and_a_refresh_keeps_the_picks() {
        let diagnosis = windows_with_dac();
        let mut form = HardwareSetupUi::default();
        assert!(
            form.needs_seed(1),
            "nothing is seeded before the first diagnosis"
        );

        form = HardwareSetupUi::seeded(&diagnosis, &AppConfig::default(), 1);
        form.audio_profile = AudioOptimizationProfile::WirelessSafe;
        form.choose_tier(SheetSageBackendTier::Cpu);
        assert!(
            !form.needs_seed(1),
            "a refresh in the same opening keeps these picks"
        );
        assert!(form.needs_seed(2), "the next opening seeds again");
    }

    #[test]
    fn picking_an_output_collapses_the_list_and_records_the_device() {
        let mut form = HardwareSetupUi {
            output_list_open: true,
            ..Default::default()
        };
        form.choose_device(Some(("usb".into(), "USB DAC".into())));
        assert!(!form.output_list_open && form.set_output_device);
        assert_eq!(form.audio_output_device.as_deref(), Some("usb"));
        assert_eq!(form.audio_output_name.as_deref(), Some("USB DAC"));

        form.output_list_open = true;
        form.choose_device(None);
        assert!(!form.output_list_open && form.set_output_device);
        assert_eq!(
            (form.audio_output_device, form.audio_output_name),
            (None, None)
        );
    }

    #[test]
    fn the_pinned_output_keeps_its_name_when_it_goes_offline() {
        let dac = usb_dac();
        let listed = [&dac];
        let pinned = |id: &str, name: Option<&str>| HardwareSetupUi {
            audio_output_device: Some(id.into()),
            audio_output_name: name.map(str::to_owned),
            ..Default::default()
        };

        assert_eq!(
            pinned_output(Locale::En, &HardwareSetupUi::default(), &listed),
            None
        );
        assert_eq!(
            pinned_output(Locale::En, &pinned("usb", Some("Old name")), &listed),
            Some(PinnedOutput {
                label: "USB DAC".into(),
                offline: false
            })
        );

        let gone = pinned("studio", Some("Studio DAC"));
        assert_eq!(
            pinned_output(Locale::En, &gone, &listed),
            Some(PinnedOutput {
                label: "Studio DAC (Offline)".into(),
                offline: true
            })
        );
        assert_eq!(
            pinned_output(Locale::Ja, &gone, &listed).map(|pin| pin.label),
            Some("Studio DAC (未接続)".into())
        );
        assert_eq!(
            pinned_output(Locale::En, &pinned("studio", None), &listed).map(|pin| pin.label),
            Some("Saved output device (Offline)".into())
        );
        assert_eq!(
            pinned_output(Locale::En, &gone, &[]),
            Some(PinnedOutput {
                label: "Studio DAC".into(),
                offline: false
            })
        );
    }

    #[test]
    fn the_mixer_tip_shows_for_shared_profiles_only() {
        let diagnosis = sample_diagnosis(
            "windows",
            "x86_64",
            Vec::new(),
            vec![AudioDeviceInfo {
                is_default: true,
                mix_rate_hz: 44_100,
                mix_channels: 2,
                ..Default::default()
            }],
        );
        assert_eq!(diagnosis.os_mix_resample_hint_hz, Some(44_100));
        for shared in [
            AudioOptimizationProfile::StudioBalanced,
            AudioOptimizationProfile::WirelessSafe,
        ] {
            assert_eq!(resample_hint(&diagnosis, shared), Some(44_100));
        }
        assert_eq!(
            resample_hint(&diagnosis, AudioOptimizationProfile::BitPerfect),
            None
        );
        let tip = resample_tip(Locale::En, 44_100);
        assert!(tip.contains("Your OS shared output is 44.1 kHz."), "{tip}");
        assert!(
            tip.contains("YouTube Music 48 kHz audio may be resampled in shared mode"),
            "{tip}"
        );
        let tip = resample_tip(Locale::Ja, 44_100);
        assert!(tip.contains("OSの共有出力は 44.1 kHz です"), "{tip}");
        assert!(
            tip.contains("YouTube Music の 48 kHz 音声は共有モードで変換されることがあります"),
            "{tip}"
        );
    }

    #[test]
    fn windows_installs_through_powershell() {
        let commands = windows_with_dac().sheetsage_install_commands;
        assert_eq!(
            commands.command_for(SheetSageBackendTier::Cuda128),
            "powershell -NoProfile -ExecutionPolicy Bypass -File scripts/install-sheetsage2.ps1 -Backend cu128"
        );
    }

    #[test]
    fn hardware_is_summarized_in_gib_with_the_compute_capability() {
        let gpu = DetectedGpu {
            compute_capability: Some((12, 0)),
            ..nvidia("NVIDIA GeForce RTX 5090", 32_768)
        };
        assert_eq!(
            format_gpu_summary(&gpu),
            "NVIDIA GeForce RTX 5090 · 32 GiB VRAM · CC 12.0"
        );
        let bare = DetectedGpu {
            name: "Intel Arc".into(),
            vendor: GpuVendor::Intel,
            vram_mb: None,
            compute_capability: None,
        };
        assert_eq!(format_gpu_summary(&bare), "Intel Arc");
        assert_eq!(
            format_gpu_summary(&nvidia("RTX 4070", 12_282)),
            "RTX 4070 · 12 GiB VRAM"
        );
        for (mb, text) in [
            (0, "0"),
            (3_072, "3"),
            (7_680, "7.5"),
            (16_164, "16"),
            (10_240, "10"),
        ] {
            assert_eq!(format_gib(mb), text, "{mb} MB");
        }
        assert_eq!(
            output_summary(&usb_dac(), false),
            "USB DAC · 96 kHz · Stereo · System default · Exclusive available"
        );
        assert_eq!(
            output_summary(&usb_dac(), true),
            "USB DAC · 96 kHz · ステレオ · システム既定 · 排他対応"
        );
    }

    #[test]
    fn every_choice_is_labeled_in_both_languages() {
        let labels = AudioOptimizationProfile::ALL
            .map(profile_labels)
            .into_iter()
            .chain(
                [
                    SheetSageBackendTier::Cuda128,
                    SheetSageBackendTier::Cuda126,
                    SheetSageBackendTier::Mps,
                    SheetSageBackendTier::Cpu,
                    SheetSageBackendTier::SkipLightweight,
                ]
                .map(tier_labels),
            );
        for label in labels {
            assert!(!label.title.0.is_empty() && !label.title.1.is_empty());
            assert!(!label.detail.0.is_empty() && !label.detail.1.is_empty());
            assert_ne!(label.detail.0, label.detail.1);
        }
        let bit_perfect = profile_labels(AudioOptimizationProfile::BitPerfect).detail;
        assert!(bit_perfect.0.contains("Other apps are muted"));
        assert!(bit_perfect.1.contains("他のアプリの音が出なくなります"));
    }

    fn string_literals(source: &str) -> Vec<String> {
        let mut literals = Vec::new();
        for line in source
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
        {
            let (mut inside, mut escaped, mut text) = (false, false, String::new());
            for ch in line.chars() {
                if !inside {
                    inside = ch == '"';
                    escaped = false;
                } else if ch == '"' && !escaped {
                    literals.push(std::mem::take(&mut text));
                    inside = false;
                } else {
                    escaped = ch == '\\' && !escaped;
                    text.push(ch);
                }
            }
        }
        literals
    }

    #[test]
    fn the_copy_has_no_long_dashes_and_no_colons_inside_sentences() {
        let source = include_str!("hardware_setup.rs");
        let shipped = source.split("#[cfg(test)]").next().unwrap();
        let em_dash = char::from_u32(0x2014).unwrap();
        let en_dash = char::from_u32(0x2013).unwrap();
        let wide_colon = char::from_u32(0xFF1A).unwrap();
        assert!(!shipped.contains([em_dash, en_dash]));
        let literals = string_literals(shipped);
        assert!(
            literals.len() > 40,
            "the scan found {} literals",
            literals.len()
        );
        for literal in literals {
            let (mut depth, mut plain) = (0_u32, String::new());
            for ch in literal.chars() {
                match ch {
                    '{' => depth += 1,
                    '}' => depth = depth.saturating_sub(1),
                    _ if depth == 0 => plain.push(ch),
                    _ => {}
                }
            }
            assert!(!plain.contains([':', wide_colon]), "{literal}");
        }
    }
}
