use std::{path::Path, sync::OnceLock};

use rytm_core::{DetectedGpu, GpuVendor};

const MIB: u64 = 1024 * 1024;

#[derive(Debug, Clone)]
pub struct HostHardwareSnapshot {
    pub os: String,
    pub arch: String,
    pub cpu_brand: Option<String>,
    pub logical_cores: u16,
    pub total_ram_mb: u64,
    pub free_disk_mb: Option<u64>,
    pub gpus: Vec<DetectedGpu>,
}

pub fn probe_host_hardware(target_dir: &Path) -> HostHardwareSnapshot {
    static HOST: OnceLock<HostHardwareSnapshot> = OnceLock::new();
    static GPUS: OnceLock<Vec<DetectedGpu>> = OnceLock::new();
    let mut snapshot = HOST
        .get_or_init(|| HostHardwareSnapshot {
            os: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            cpu_brand: platform::cpu_brand(),
            logical_cores: std::thread::available_parallelism()
                .map_or(1, |n| n.get().min(u16::MAX as usize) as u16),
            total_ram_mb: platform::total_ram_mb().unwrap_or(0),
            free_disk_mb: None,
            gpus: Vec::new(),
        })
        .clone();
    snapshot.gpus = if let Some(gpus) = GPUS.get() {
        gpus.clone()
    } else {
        let gpus = platform::gpus();
        if !gpus.is_empty() {
            GPUS.get_or_init(|| gpus).clone()
        } else {
            gpus
        }
    };
    let target_dir = std::path::absolute(target_dir).ok();
    snapshot.free_disk_mb = target_dir
        .as_deref()
        .and_then(|path| path.ancestors().find(|dir| dir.is_dir()))
        .and_then(platform::free_disk_mb);
    snapshot
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn command_output(program: &str, args: &[&str], timeout_ms: u64) -> Option<String> {
    use std::{
        io::Read,
        process::{Command, Stdio},
        sync::mpsc,
        time::{Duration, Instant},
    };

    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut child = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take().expect("piped stdout");
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = stdout.take(128 * 1024).read_to_end(&mut bytes);
        let _ = send.send(result.map(|_| bytes));
    });
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let bytes = receive
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .ok()?
                    .ok()?;
                return Some(String::from_utf8_lossy(&bytes).into_owned());
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(15)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

#[cfg(any(windows, target_os = "linux"))]
fn nvidia_gpus() -> Vec<DetectedGpu> {
    let query = |fields, has_compute_cap| {
        command_output(
            "nvidia-smi",
            &[fields, "--format=csv,noheader,nounits"],
            1_500,
        )
        .map_or_else(Vec::new, |output| {
            parse_nvidia_smi_csv(&output, has_compute_cap)
        })
    };
    let gpus = query("--query-gpu=name,memory.total,compute_cap", true);
    if gpus.is_empty() {
        query("--query-gpu=name,memory.total", false)
    } else {
        gpus
    }
}

#[cfg(any(test, windows, target_os = "linux"))]
fn parse_nvidia_smi_csv(output: &str, has_compute_cap: bool) -> Vec<DetectedGpu> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line
                .rsplitn(if has_compute_cap { 3 } else { 2 }, ',')
                .map(str::trim);
            let capability = if has_compute_cap { fields.next()? } else { "" };
            let vram_mb = fields.next()?.parse().ok();
            let name = fields.next()?.trim_matches('"');
            if name.is_empty() {
                return None;
            }
            let compute_capability = capability
                .split_once('.')
                .and_then(|(major, minor)| Some((major.parse().ok()?, minor.parse().ok()?)));
            Some(DetectedGpu {
                name: name.into(),
                vendor: GpuVendor::Nvidia,
                vram_mb,
                compute_capability,
            })
        })
        .collect()
}

#[cfg(any(test, windows))]
fn parse_win_video_controller_json(output: &str) -> Vec<DetectedGpu> {
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Controller {
        name: Option<String>,
        #[serde(rename = "AdapterRAM")]
        adapter_ram: Option<u64>,
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Controllers {
        Multiple(Vec<Controller>),
        Single(Controller),
    }

    let controllers = match serde_json::from_str(output.trim_start_matches('\u{feff}')) {
        Ok(Controllers::Multiple(values)) => values,
        Ok(Controllers::Single(value)) => vec![value],
        Err(_) => return Vec::new(),
    };
    controllers
        .into_iter()
        .filter_map(|controller| {
            let name = controller.name.filter(|name| !name.trim().is_empty())?;
            let lower = name.to_ascii_lowercase();
            let vendor = if lower.contains("nvidia") {
                GpuVendor::Nvidia
            } else if lower.contains("amd") || lower.contains("radeon") {
                GpuVendor::Amd
            } else if lower.contains("intel") {
                GpuVendor::Intel
            } else {
                GpuVendor::Other
            };
            Some(DetectedGpu {
                name,
                vendor,
                vram_mb: controller
                    .adapter_ram
                    .filter(|&bytes| bytes > 0)
                    .map(|bytes| bytes / MIB),
                compute_capability: None,
            })
        })
        .collect()
}

#[cfg(any(test, target_os = "linux", target_os = "macos"))]
fn parse_df_available_mb(output: &str) -> Option<u64> {
    output
        .lines()
        .last()?
        .split_whitespace()
        .nth(3)?
        .parse::<u64>()
        .ok()
        .map(|kb| kb / 1024)
}

#[cfg(any(test, target_os = "linux"))]
fn parse_meminfo_total_mb(output: &str) -> Option<u64> {
    output
        .lines()
        .find_map(|line| {
            line.strip_prefix("MemTotal:")?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()
        })
        .map(|kb| kb / 1024)
}

#[cfg(any(test, target_os = "linux"))]
fn parse_cpuinfo_brand(output: &str) -> Option<String> {
    output
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find_map(|(key, value)| {
            (key.trim() == "model name" && !value.trim().is_empty())
                .then(|| value.trim().to_owned())
        })
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::os::windows::ffi::OsStrExt;

    #[repr(C)]
    #[derive(Default)]
    struct MemoryStatusEx {
        length: u32,
        memory_load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page_file: u64,
        avail_page_file: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended_virtual: u64,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(status: *mut MemoryStatusEx) -> i32;
        fn GetDiskFreeSpaceExW(
            path: *const u16,
            available: *mut u64,
            total: *mut u64,
            free: *mut u64,
        ) -> i32;
    }

    pub(super) fn total_ram_mb() -> Option<u64> {
        let mut status = MemoryStatusEx {
            length: std::mem::size_of::<MemoryStatusEx>() as u32,
            ..Default::default()
        };
        (unsafe { GlobalMemoryStatusEx(&mut status) } != 0).then_some(status.total_phys / MIB)
    }

    pub(super) fn free_disk_mb(dir: &Path) -> Option<u64> {
        let mut wide: Vec<u16> = dir.as_os_str().encode_wide().collect();
        if wide.contains(&0) {
            return None;
        }
        wide.push(0);
        let mut available = 0;
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut available,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        (ok != 0).then_some(available / MIB)
    }

    pub(super) fn cpu_brand() -> Option<String> {
        command_output(
            "reg.exe",
            &[
                "query",
                r"HKLM\HARDWARE\DESCRIPTION\System\CentralProcessor\0",
                "/v",
                "ProcessorNameString",
            ],
            1_000,
        )
        .and_then(|output| {
            output.lines().find_map(|line| {
                let value = line
                    .trim()
                    .strip_prefix("ProcessorNameString")?
                    .trim_start()
                    .strip_prefix("REG_SZ")?
                    .trim();
                (!value.is_empty()).then(|| value.to_owned())
            })
        })
        .or_else(|| {
            std::env::var("PROCESSOR_IDENTIFIER")
                .ok()
                .filter(|value| !value.is_empty())
        })
    }

    pub(super) fn gpus() -> Vec<DetectedGpu> {
        let gpus = nvidia_gpus();
        if !gpus.is_empty() {
            return gpus;
        }
        command_output("powershell.exe", &[
            "-NoProfile", "-NonInteractive", "-Command",
            "Get-CimInstance Win32_VideoController | Select-Object Name,AdapterRAM | ConvertTo-Json -Compress",
        ], 2_000).map_or_else(Vec::new, |output| parse_win_video_controller_json(&output))
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn unix_free_disk_mb(dir: &Path) -> Option<u64> {
    command_output("df", &["-Pk", dir.to_str()?], 1_500)
        .and_then(|output| parse_df_available_mb(&output))
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use std::ffi::{c_char, c_int, c_void};

    unsafe extern "C" {
        fn sysctlbyname(
            name: *const c_char,
            old: *mut c_void,
            old_len: *mut usize,
            new: *mut c_void,
            new_len: usize,
        ) -> c_int;
    }

    pub(super) fn total_ram_mb() -> Option<u64> {
        let mut bytes = 0u64;
        let mut len = std::mem::size_of_val(&bytes);
        let status = unsafe {
            sysctlbyname(
                c"hw.memsize".as_ptr(),
                (&mut bytes as *mut u64).cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        (status == 0 && len == std::mem::size_of_val(&bytes)).then_some(bytes / MIB)
    }

    pub(super) fn cpu_brand() -> Option<String> {
        command_output("sysctl", &["-n", "machdep.cpu.brand_string"], 1_000)
            .map(|output| output.trim().to_owned())
            .filter(|brand| !brand.is_empty())
    }

    pub(super) fn free_disk_mb(dir: &Path) -> Option<u64> {
        unix_free_disk_mb(dir)
    }

    pub(super) fn gpus() -> Vec<DetectedGpu> {
        if cfg!(target_arch = "aarch64") {
            vec![DetectedGpu {
                name: "Apple Silicon".into(),
                vendor: GpuVendor::AppleSilicon,
                vram_mb: None,
                compute_capability: None,
            }]
        } else {
            Vec::new()
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use std::fs;

    pub(super) fn total_ram_mb() -> Option<u64> {
        parse_meminfo_total_mb(&fs::read_to_string("/proc/meminfo").ok()?)
    }

    pub(super) fn cpu_brand() -> Option<String> {
        parse_cpuinfo_brand(&fs::read_to_string("/proc/cpuinfo").ok()?)
    }

    pub(super) fn free_disk_mb(dir: &Path) -> Option<u64> {
        unix_free_disk_mb(dir)
    }

    pub(super) fn gpus() -> Vec<DetectedGpu> {
        let gpus = nvidia_gpus();
        if !gpus.is_empty() {
            return gpus;
        }
        fs::read_dir("/sys/class/drm")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let card = entry.file_name();
                let number = card.to_str()?.strip_prefix("card")?;
                number.parse::<u32>().ok()?;
                let device = entry.path().join("device");
                let vendor_id = fs::read_to_string(device.join("vendor")).ok()?;
                let (name, vendor) = match vendor_id.trim() {
                    "0x10de" => ("NVIDIA", GpuVendor::Nvidia),
                    "0x1002" => ("AMD", GpuVendor::Amd),
                    "0x8086" => ("Intel", GpuVendor::Intel),
                    _ => ("Unknown GPU", GpuVendor::Other),
                };
                let vram_mb = fs::read_to_string(device.join("mem_info_vram_total"))
                    .ok()
                    .and_then(|value| value.trim().parse::<u64>().ok())
                    .map(|bytes| bytes / MIB);
                Some(DetectedGpu {
                    name: format!("{name} {number}"),
                    vendor,
                    vram_mb,
                    compute_capability: None,
                })
            })
            .collect()
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod platform {
    use super::*;

    pub(super) fn total_ram_mb() -> Option<u64> {
        None
    }
    pub(super) fn cpu_brand() -> Option<String> {
        None
    }
    pub(super) fn free_disk_mb(_: &Path) -> Option<u64> {
        None
    }
    pub(super) fn gpus() -> Vec<DetectedGpu> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nvidia_csv() {
        let gpus = parse_nvidia_smi_csv(
            "NVIDIA RTX 5090, 32768, 12.0\nTesla T4, 15360, [N/A]\ninvalid",
            true,
        );
        assert_eq!(gpus.len(), 2);
        assert_eq!(gpus[0].vram_mb, Some(32768));
        assert_eq!(gpus[0].compute_capability, Some((12, 0)));
        assert_eq!(gpus[1].compute_capability, None);
    }

    #[test]
    fn parses_single_and_multiple_windows_controllers() {
        let output = r#"{"Name":"Intel Graphics","AdapterRAM":1073741824}"#;
        assert_eq!(
            parse_win_video_controller_json(output)[0].vram_mb,
            Some(1024)
        );
        let gpus = parse_win_video_controller_json(&format!(
            r#"[{output},{{"Name":"AMD Radeon","AdapterRAM":null}}]"#
        ));
        assert_eq!(gpus[0].vendor, GpuVendor::Intel);
        assert_eq!(gpus[1].vendor, GpuVendor::Amd);
        assert_eq!(gpus[1].vram_mb, None);
    }

    #[test]
    fn parses_unix_reports() {
        assert_eq!(
            parse_df_available_mb(
                "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sda 8192 2048 6144 25% /"
            ),
            Some(6)
        );
        assert_eq!(
            parse_meminfo_total_mb("MemTotal:   16777216 kB\nMemFree: 512 kB"),
            Some(16384)
        );
        assert_eq!(
            parse_cpuinfo_brand("processor : 0\nmodel name : AMD Ryzen"),
            Some("AMD Ryzen".into())
        );
        assert_eq!(parse_df_available_mb(""), None);
    }

    #[test]
    fn probes_live_host_with_missing_target() {
        let host = probe_host_hardware(
            &std::env::temp_dir()
                .join("rytm-probe-missing")
                .join("nested"),
        );
        assert_eq!(host.os, std::env::consts::OS);
        assert_eq!(host.arch, std::env::consts::ARCH);
        assert!(host.logical_cores > 0);
        if cfg!(any(windows, target_os = "linux", target_os = "macos")) {
            assert!(host.total_ram_mb > 0);
            assert!(host.free_disk_mb.is_some());
        }
    }
}
