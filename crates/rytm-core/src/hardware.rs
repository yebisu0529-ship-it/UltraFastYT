use serde::{Deserialize, Serialize};

use crate::{AppConfig, AudioDeviceInfo, SheetSageStatus};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioOptimizationProfile {
    BitPerfect,
    WirelessSafe,
    #[default]
    #[serde(other)]
    StudioBalanced,
}

impl AudioOptimizationProfile {
    pub const ALL: [Self; 3] = [Self::BitPerfect, Self::StudioBalanced, Self::WirelessSafe];

    pub fn apply_to(self, config: &mut AppConfig) {
        config.wasapi_exclusive = self == Self::BitPerfect;
        config.bluetooth_music_mode = true;
        config.eq.pure_direct = self == Self::BitPerfect;
        if self != Self::BitPerfect {
            config.eq.enabled = true;
            config.eq.loudness_norm = true;
            config.eq.true_peak_limiter = true;
            config.eq.auto_headroom = true;
        }
        config.audio_profile = Some(self);
        config.hardware_setup_completed = true;
    }

    pub fn detect_active(config: &AppConfig, active_device: Option<&AudioDeviceInfo>) -> Self {
        if let Some(saved) = config.audio_profile {
            saved
        } else if config.wasapi_exclusive && config.eq.pure_direct {
            Self::BitPerfect
        } else if active_device.is_some_and(|d| d.interface_kind == "bluetooth")
            && config.bluetooth_music_mode
        {
            Self::WirelessSafe
        } else {
            Self::StudioBalanced
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuVendor {
    Nvidia,
    AppleSilicon,
    Amd,
    Intel,
    Other,
    #[default]
    #[serde(other)]
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedGpu {
    pub name: String,
    pub vendor: GpuVendor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vram_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compute_capability: Option<(u8, u8)>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SheetSageBackendTier {
    Cuda128,
    Cuda126,
    Mps,
    SkipLightweight,
    #[default]
    #[serde(other)]
    Cpu,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SheetSageInstallCommands {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cuda128: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cuda126: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mps: Option<String>,
    pub cpu: String,
}

impl SheetSageInstallCommands {
    pub fn for_os(os: &str, arch: &str) -> Self {
        let prefix = if os == "windows" {
            "powershell -NoProfile -ExecutionPolicy Bypass -File scripts/install-sheetsage2.ps1 -Backend"
        } else {
            "bash scripts/install-sheetsage2.sh --backend"
        };
        Self {
            cuda128: (os != "macos").then(|| format!("{prefix} cu128")),
            cuda126: (os != "macos").then(|| format!("{prefix} cu126")),
            mps: (os == "macos" && arch == "aarch64").then(|| format!("{prefix} mps")),
            cpu: format!("{prefix} cpu"),
        }
    }

    pub fn command_for(&self, tier: SheetSageBackendTier) -> &str {
        match tier {
            SheetSageBackendTier::Cuda128 => self.cuda128.as_deref(),
            SheetSageBackendTier::Cuda126 => self.cuda126.as_deref(),
            SheetSageBackendTier::Mps => self.mps.as_deref(),
            SheetSageBackendTier::Cpu | SheetSageBackendTier::SkipLightweight => None,
        }
        .unwrap_or(&self.cpu)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareDiagnosis {
    pub os: String,
    pub arch: String,
    pub cpu_brand: Option<String>,
    pub logical_cores: u16,
    pub total_ram_mb: u64,
    pub free_disk_mb: Option<u64>,
    pub gpus: Vec<DetectedGpu>,
    pub active_audio_device: Option<AudioDeviceInfo>,
    pub audio_devices: Vec<AudioDeviceInfo>,
    pub recommended_audio_profile: AudioOptimizationProfile,
    pub os_mix_resample_hint_hz: Option<u32>,
    pub bluetooth_handsfree_warning: bool,
    pub recommended_sheetsage_tier: SheetSageBackendTier,
    pub recommended_sheetsage_threads: u8,
    pub sheetsage_install_commands: SheetSageInstallCommands,
    pub sheetsage_status: SheetSageStatus,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApplyHardwareSetupRequest {
    pub dismiss_only: bool,
    /// The ID of the output the listener said yes to. When another one is active by now,
    /// nothing is applied: exclusive output silences other apps on the device it takes.
    pub for_device: Option<String>,
    #[serde(deserialize_with = "deserialize_audio_profile")]
    pub audio_profile: Option<AudioOptimizationProfile>,
    pub set_audio_output_device: bool,
    pub audio_output_device: Option<String>,
    #[serde(deserialize_with = "deserialize_sheetsage_tier")]
    pub sheetsage_tier: Option<SheetSageBackendTier>,
    pub enable_sheetsage: Option<bool>,
    pub sheetsage_idle_unload_secs: Option<u32>,
}

fn deserialize_audio_profile<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<AudioOptimizationProfile>, D::Error> {
    match Option::<String>::deserialize(deserializer)?.as_deref() {
        None => Ok(None),
        Some("bit_perfect") => Ok(Some(AudioOptimizationProfile::BitPerfect)),
        Some("wireless_safe") => Ok(Some(AudioOptimizationProfile::WirelessSafe)),
        Some("studio_balanced") => Ok(Some(AudioOptimizationProfile::StudioBalanced)),
        Some(value) => Err(serde::de::Error::custom(format!(
            "unknown audio_profile: {value}"
        ))),
    }
}

fn deserialize_sheetsage_tier<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<SheetSageBackendTier>, D::Error> {
    match Option::<String>::deserialize(deserializer)?.as_deref() {
        None => Ok(None),
        Some("cuda128") => Ok(Some(SheetSageBackendTier::Cuda128)),
        Some("cuda126") => Ok(Some(SheetSageBackendTier::Cuda126)),
        Some("mps") => Ok(Some(SheetSageBackendTier::Mps)),
        Some("skip_lightweight") => Ok(Some(SheetSageBackendTier::SkipLightweight)),
        Some("cpu") => Ok(Some(SheetSageBackendTier::Cpu)),
        Some(value) => Err(serde::de::Error::custom(format!(
            "unknown sheetsage_tier: {value}"
        ))),
    }
}

impl ApplyHardwareSetupRequest {
    /// Whether the request still speaks about the output that is active now.
    pub fn holds_for(&self, active: Option<&AudioDeviceInfo>) -> bool {
        self.for_device
            .as_deref()
            .is_none_or(|wanted| active.is_some_and(|device| device.id == wanted))
    }

    pub fn apply_to(self, config: &mut AppConfig) {
        let was_completed = config.hardware_setup_completed;
        config.hardware_setup_completed = true;
        if self.dismiss_only {
            return;
        }
        if let Some(profile) = self.audio_profile
            && (!was_completed || config.audio_profile != Some(profile))
        {
            profile.apply_to(config);
        }
        if self.set_audio_output_device {
            config.audio_output_device = self.audio_output_device;
        }
        if let Some(tier) = self.sheetsage_tier {
            config.sheetsage.preferred_tier = Some(tier);
        }
        if self.sheetsage_tier == Some(SheetSageBackendTier::SkipLightweight) {
            config.sheetsage.enabled = false;
        } else if let Some(enabled) = self.enable_sheetsage {
            config.sheetsage.enabled = enabled;
        }
        if let Some(secs) = self.sheetsage_idle_unload_secs {
            config.sheetsage.idle_unload_secs = secs;
        }
    }
}

pub fn infer_nvidia_cc_from_name(name: &str) -> Option<(u8, u8)> {
    let name = name.to_ascii_lowercase();
    let matches = |patterns: &[&str]| patterns.iter().any(|p| name.contains(p));
    let words = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty());
    let datacenter_blackwell = words
        .clone()
        .any(|w| matches!(w, "gb200" | "b100" | "b200"));
    let rtx_50_series = words.clone().zip(words.skip(1)).any(|(brand, model)| {
        brand == "rtx" && matches!(model, "5090" | "5080" | "5070" | "5060" | "5050")
    });
    if datacenter_blackwell {
        Some((10, 0))
    } else if matches(&["rtx 40", "l40", "l4", "ada"]) {
        Some((8, 9))
    } else if rtx_50_series || matches(&["blackwell"]) {
        Some((12, 0))
    } else if matches(&["quadro rtx 5000"]) {
        Some((7, 5))
    } else if matches(&["rtx 30", "a100", "a10", "a40", "a6000"]) {
        Some((8, 6))
    } else if matches(&["rtx 20", "gtx 16", "t4"]) {
        Some((7, 5))
    } else {
        None
    }
}

fn is_dedicated_dac_name(name: &str) -> bool {
    const BRANDS_OR_ROLES: &[&str] = &[
        "dac",
        "fiio",
        "topping",
        "focusrite",
        "scarlett",
        "steinberg",
        "schiit",
        "ifi",
        "smsl",
        "chord",
        "dragonfly",
        "shanling",
        "moondrop",
        "rme",
        "motu",
        "audient",
    ];
    let lower = name.to_ascii_lowercase();
    lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|token| BRANDS_OR_ROLES.contains(&token))
}

#[allow(clippy::too_many_arguments)]
/// The output that plays: the one chosen in Settings, or the one the system uses.
pub fn active_audio_device<'a>(
    devices: &'a [AudioDeviceInfo],
    pinned: Option<&str>,
) -> Option<&'a AudioDeviceInfo> {
    let real = || devices.iter().filter(|device| device.id != "default");
    pinned
        .and_then(|id| real().find(|device| device.id == id))
        .or_else(|| real().find(|device| device.is_default))
        .or_else(|| real().next())
        .or_else(|| devices.first())
}

pub fn build_hardware_diagnosis(
    os: String,
    arch: String,
    cpu_brand: Option<String>,
    logical_cores: u16,
    total_ram_mb: u64,
    free_disk_mb: Option<u64>,
    gpus: Vec<DetectedGpu>,
    audio_devices: Vec<AudioDeviceInfo>,
    pinned_device_id: Option<&str>,
    sheetsage_status: SheetSageStatus,
) -> HardwareDiagnosis {
    use AudioOptimizationProfile::*;
    use SheetSageBackendTier::*;

    let active_audio_device = active_audio_device(&audio_devices, pinned_device_id).cloned();
    let bluetooth = active_audio_device
        .as_ref()
        .is_some_and(|d| d.interface_kind == "bluetooth");
    let bluetooth_handsfree_warning = bluetooth
        && active_audio_device
            .as_ref()
            .is_some_and(|d| d.mix_channels == 1 || (1..=16_000).contains(&d.mix_rate_hz));
    let recommended_audio_profile = if bluetooth {
        WirelessSafe
    } else if active_audio_device.as_ref().is_some_and(|d| {
        d.supports_exclusive && (d.device_kind == "dac" || is_dedicated_dac_name(&d.name))
    }) {
        BitPerfect
    } else {
        StudioBalanced
    };
    let os_mix_resample_hint_hz = active_audio_device
        .as_ref()
        .map(|d| d.mix_rate_hz)
        .filter(|rate| !bluetooth && rate % 48_000 != 0);

    let low_ram = (1..7_168).contains(&total_ram_mb);
    let low_disk = !sheetsage_status.installed && free_disk_mb.is_some_and(|mb| mb < 5_120);
    let recommended_sheetsage_tier = if low_ram || low_disk {
        SkipLightweight
    } else if (os == "macos" && arch == "aarch64")
        || gpus.iter().any(|gpu| gpu.vendor == GpuVendor::AppleSilicon)
    {
        Mps
    } else {
        match gpus
            .iter()
            .filter(|gpu| {
                gpu.vendor == GpuVendor::Nvidia && gpu.vram_mb.is_none_or(|mb| mb >= 4_000)
            })
            .filter_map(|gpu| {
                gpu.compute_capability
                    .or_else(|| infer_nvidia_cc_from_name(&gpu.name))
            })
            .max()
        {
            Some((10.., _)) => Cuda128,
            Some((7.., _)) => Cuda126,
            _ => Cpu,
        }
    };
    let sheetsage_install_commands = SheetSageInstallCommands::for_os(&os, &arch);

    HardwareDiagnosis {
        os,
        arch,
        cpu_brand,
        logical_cores,
        total_ram_mb,
        free_disk_mb,
        gpus,
        active_audio_device,
        audio_devices,
        recommended_audio_profile,
        os_mix_resample_hint_hz,
        bluetooth_handsfree_warning,
        recommended_sheetsage_tier,
        recommended_sheetsage_threads: (logical_cores / 2).clamp(2, 8) as u8,
        sheetsage_install_commands,
        sheetsage_status,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use AudioOptimizationProfile::*;
    use SheetSageBackendTier::*;

    fn nvidia(name: &str, vram: u64) -> DetectedGpu {
        DetectedGpu {
            name: name.into(),
            vendor: GpuVendor::Nvidia,
            vram_mb: Some(vram),
            compute_capability: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn diagnosis(
        os: &str,
        arch: &str,
        ram: u64,
        disk: u64,
        installed: bool,
        gpus: Vec<DetectedGpu>,
        devices: Vec<AudioDeviceInfo>,
        pinned: Option<&str>,
    ) -> HardwareDiagnosis {
        build_hardware_diagnosis(
            os.into(),
            arch.into(),
            None,
            16,
            ram,
            Some(disk),
            gpus,
            devices,
            pinned,
            SheetSageStatus {
                installed,
                running: false,
                busy: false,
                managed_by_app: false,
                endpoint: crate::DEFAULT_SHEETSAGE_ENDPOINT.into(),
                device: None,
                model_name: None,
                engine_label: String::new(),
                license: String::new(),
                install_hint: String::new(),
                error: None,
            },
        )
    }

    fn speaker() -> AudioDeviceInfo {
        AudioDeviceInfo {
            id: "speakers".into(),
            is_default: true,
            mix_rate_hz: 44_100,
            ..Default::default()
        }
    }

    #[test]
    fn blackwell_usb_dac_overrides_default_speakers() {
        let dac = AudioDeviceInfo {
            id: "usb".into(),
            name: "FiiO K7 USB".into(),
            supports_exclusive: true,
            interface_kind: "usb".into(),
            mix_rate_hz: 96_000,
            ..Default::default()
        };
        let report = diagnosis(
            "windows",
            "x86_64",
            32_768,
            10_240,
            false,
            vec![nvidia("RTX 3080", 10_240), nvidia("RTX 5090", 32_768)],
            vec![speaker(), dac.clone()],
            Some("usb"),
        );
        assert_eq!(report.active_audio_device, Some(dac));
        assert_eq!(report.recommended_audio_profile, BitPerfect);
        assert_eq!(report.os_mix_resample_hint_hz, None);
        assert_eq!(report.recommended_sheetsage_tier, Cuda128);
        assert_eq!(report.recommended_sheetsage_threads, 8);
    }

    #[test]
    fn onboard_usb_speakers_stay_balanced_while_external_dacs_recommend_bit_perfect() {
        for (name, device_kind, expected) in [
            ("Realtek USB Audio", "speakers", StudioBalanced),
            ("USB Microphone Audio", "speakers", StudioBalanced),
            ("Focusrite Scarlett Solo", "speakers", BitPerfect),
            ("USB Audio DAC", "dac", BitPerfect),
            ("FiiO K7 USB", "speakers", BitPerfect),
        ] {
            let device = AudioDeviceInfo {
                id: "dev".into(),
                name: name.into(),
                is_default: true,
                supports_exclusive: true,
                device_kind: device_kind.into(),
                interface_kind: "usb".into(),
                mix_rate_hz: 48_000,
                ..Default::default()
            };
            let report = diagnosis(
                "windows",
                "x86_64",
                16_384,
                10_240,
                false,
                vec![],
                vec![device],
                None,
            );
            assert_eq!(
                report.recommended_audio_profile, expected,
                "unexpected profile for {name}"
            );
        }
    }

    #[test]
    fn ampere_and_ada_with_44k1_shared_output() {
        for name in ["NVIDIA RTX 3070", "NVIDIA RTX 4080"] {
            let report = diagnosis(
                "windows",
                "x86_64",
                16_384,
                10_240,
                false,
                vec![nvidia(name, 8192)],
                vec![speaker()],
                Some("missing"),
            );
            assert_eq!(report.active_audio_device, Some(speaker()));
            assert_eq!(report.recommended_audio_profile, StudioBalanced);
            assert_eq!(report.os_mix_resample_hint_hz, Some(44_100));
            assert_eq!(report.recommended_sheetsage_tier, Cuda126);
        }
    }

    #[test]
    fn apple_silicon_recommends_mps() {
        let report = diagnosis(
            "macos",
            "aarch64",
            16_384,
            10_240,
            false,
            vec![],
            vec![],
            None,
        );
        assert_eq!(report.recommended_sheetsage_tier, Mps);
        assert_eq!(report.active_audio_device, None);
    }

    #[test]
    fn amd_and_intel_with_bluetooth_warn_for_handsfree_formats() {
        for (vendor, rate, channels, warn) in [
            (GpuVendor::Amd, 16_000, 2, true),
            (GpuVendor::Intel, 48_000, 1, true),
            (GpuVendor::Intel, 44_100, 2, false),
        ] {
            let gpu = DetectedGpu {
                name: "Graphics".into(),
                vendor,
                vram_mb: Some(8192),
                compute_capability: None,
            };
            let bluetooth = AudioDeviceInfo {
                interface_kind: "bluetooth".into(),
                mix_rate_hz: rate,
                mix_channels: channels,
                ..Default::default()
            };
            let report = diagnosis(
                "windows",
                "x86_64",
                16_384,
                10_240,
                false,
                vec![gpu],
                vec![bluetooth],
                None,
            );
            assert_eq!(report.recommended_audio_profile, WirelessSafe);
            assert_eq!(report.bluetooth_handsfree_warning, warn);
            assert_eq!(report.os_mix_resample_hint_hz, None);
            assert_eq!(report.recommended_sheetsage_tier, Cpu);
        }
    }

    #[test]
    fn nvidia_below_four_gb_recommends_cpu() {
        let report = diagnosis(
            "linux",
            "x86_64",
            16_384,
            10_240,
            false,
            vec![nvidia("RTX 2060", 3072)],
            vec![],
            None,
        );
        assert_eq!(report.recommended_sheetsage_tier, Cpu);
    }

    #[test]
    fn netbook_skips_for_ram_or_disk_but_installed_model_needs_no_disk_minimum() {
        for (ram, disk, installed, expected) in [
            (7167, 10_240, true, SkipLightweight),
            (8192, 5119, false, SkipLightweight),
            (8192, 5119, true, Cpu),
            (7168, 5120, false, Cpu),
        ] {
            let report = diagnosis(
                "windows",
                "x86_64",
                ram,
                disk,
                installed,
                vec![],
                vec![],
                None,
            );
            assert_eq!(report.recommended_sheetsage_tier, expected);
        }
    }

    #[test]
    fn applies_profiles_and_prefers_saved_profile_over_legacy_flags() {
        let mut config = AppConfig::default();
        let bluetooth = AudioDeviceInfo {
            interface_kind: "bluetooth".into(),
            ..Default::default()
        };
        assert_eq!(
            AudioOptimizationProfile::detect_active(&config, None),
            StudioBalanced
        );
        assert_eq!(
            AudioOptimizationProfile::detect_active(&config, Some(&bluetooth)),
            WirelessSafe
        );
        BitPerfect.apply_to(&mut config);
        assert!(config.eq.pure_direct && config.wasapi_exclusive && config.bluetooth_music_mode);
        config.audio_profile = None;
        assert_eq!(
            AudioOptimizationProfile::detect_active(&config, Some(&bluetooth)),
            BitPerfect
        );
        for profile in [StudioBalanced, WirelessSafe] {
            profile.apply_to(&mut config);
            assert!(config.hardware_setup_completed && config.bluetooth_music_mode);
            assert!(!config.eq.pure_direct && !config.wasapi_exclusive);
            assert!(
                config.eq.enabled
                    && config.eq.loudness_norm
                    && config.eq.true_peak_limiter
                    && config.eq.auto_headroom
            );
            assert_eq!(
                AudioOptimizationProfile::detect_active(&config, None),
                profile
            );
        }
    }

    #[test]
    fn a_yes_counts_only_for_the_output_it_was_given_for() {
        let device = |id: &str, is_default| AudioDeviceInfo {
            id: id.into(),
            is_default,
            ..Default::default()
        };
        let devices = [
            device("default", true),
            device("speakers", true),
            device("dac", false),
        ];
        let active = |pinned| active_audio_device(&devices, pinned).map(|d| d.id.as_str());
        assert_eq!(active(None), Some("speakers"));
        assert_eq!(active(Some("dac")), Some("dac"));
        assert_eq!(active(Some("unplugged")), Some("speakers"));

        let yes = ApplyHardwareSetupRequest {
            for_device: Some("dac".into()),
            audio_profile: Some(BitPerfect),
            ..Default::default()
        };
        assert!(yes.holds_for(active_audio_device(&devices, Some("dac"))));
        assert!(!yes.holds_for(active_audio_device(&devices, None)));
        assert!(!yes.holds_for(None));
        assert!(ApplyHardwareSetupRequest::default().holds_for(None));
    }

    #[test]
    fn reapplying_completed_profile_preserves_custom_eq() {
        let mut config = AppConfig::default();
        StudioBalanced.apply_to(&mut config);
        config.eq.loudness_norm = false;
        ApplyHardwareSetupRequest {
            audio_profile: Some(StudioBalanced),
            ..Default::default()
        }
        .apply_to(&mut config);
        assert!(!config.eq.loudness_norm);
    }

    #[test]
    fn infers_nvidia_generations_and_uses_os_install_commands() {
        for (name, cc) in [
            ("NVIDIA B200", Some((10, 0))),
            ("NVIDIA GB200 Blackwell", Some((10, 0))),
            ("Quadro RTX 5000", Some((7, 5))),
            ("RTX 5000 Ada", Some((8, 9))),
            ("RTX 5090 Laptop GPU", Some((12, 0))),
            ("RTX 50900", None),
            ("Blackwell", Some((12, 0))),
            ("RTX 6000 Ada", Some((8, 9))),
            ("NVIDIA L4", Some((8, 9))),
            ("NVIDIA A6000", Some((8, 6))),
            ("GTX 1660", Some((7, 5))),
            ("Unrecognized", None),
        ] {
            assert_eq!(infer_nvidia_cc_from_name(name), cc);
        }
        let windows = SheetSageInstallCommands::for_os("windows", "x86_64");
        assert_eq!(
            windows.command_for(Cuda128),
            "powershell -NoProfile -ExecutionPolicy Bypass -File scripts/install-sheetsage2.ps1 -Backend cu128"
        );
        assert_eq!(windows.command_for(Mps), windows.cpu);
        let mac = SheetSageInstallCommands::for_os("macos", "aarch64");
        assert_eq!(
            mac.command_for(Mps),
            "bash scripts/install-sheetsage2.sh --backend mps"
        );
        assert_eq!(mac.command_for(Cuda126), mac.cpu);
        assert!(
            SheetSageInstallCommands::for_os("macos", "x86_64")
                .mps
                .is_none()
        );
        let linux = SheetSageInstallCommands::for_os("linux", "x86_64");
        assert_eq!(
            linux.command_for(Cuda126),
            "bash scripts/install-sheetsage2.sh --backend cu126"
        );
        assert_eq!(linux.command_for(SkipLightweight), linux.cpu);
    }
}
