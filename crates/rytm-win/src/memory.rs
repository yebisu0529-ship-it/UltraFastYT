//! Current-process working-set reporting for the audiophile status bar.
//!
//! The `Win32_System_ProcessStatus` feature of the `windows` crate is not
//! enabled in the workspace manifest, so this module declares the tiny FFI
//! binding it needs directly (`K32GetProcessMemoryInfo`, exported by
//! `kernel32.dll` since Windows 7) instead of touching the root
//! `Cargo.toml`.

/// Working set (physical RAM) of the current process, in MiB.
///
/// Returns `0.0` when the query fails (logged as a warning), so callers
/// can render a dash instead of blowing up the status bar.
pub fn current_process_ram_mb() -> f32 {
    #[cfg(windows)]
    {
        windows_working_set_mb()
    }
    #[cfg(target_os = "linux")]
    {
        linux_working_set_mb()
    }
    #[cfg(target_os = "macos")]
    {
        macos_working_set_mb()
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        tracing::debug!("current_process_ram_mb: unsupported on this platform");
        0.0
    }
}

#[cfg(target_os = "macos")]
fn macos_working_set_mb() -> f32 {
    #[derive(Default)]
    #[repr(C, packed(4))]
    struct MachTaskBasicInfo {
        virtual_size: u64,
        resident_size: u64,
        resident_size_max: u64,
        user_time: [u32; 2],
        system_time: [u32; 2],
        policy: i32,
        suspend_count: i32,
    }

    unsafe extern "C" {
        static mach_task_self_: u32;
        fn task_info(task: u32, flavor: u32, info: *mut i32, count: *mut u32) -> i32;
    }

    const MACH_TASK_BASIC_INFO: u32 = 20;
    let mut info = MachTaskBasicInfo::default();
    let mut count = (size_of::<MachTaskBasicInfo>() / size_of::<u32>()) as u32;
    // Darwin's mach_task_self() returns this cached port. The buffer matches the Mach ABI.
    let result = unsafe {
        task_info(
            mach_task_self_,
            MACH_TASK_BASIC_INFO,
            (&raw mut info).cast(),
            &mut count,
        )
    };
    if result == 0 {
        info.resident_size as f32 / (1024.0 * 1024.0)
    } else {
        tracing::warn!(result, "Mach task_info failed");
        0.0
    }
}

#[cfg(target_os = "linux")]
fn linux_working_set_mb() -> f32 {
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        if let Some(mb) = parse_proc_status_vm_rss_mb(&status) {
            return mb;
        }
    }
    if let Ok(statm) = std::fs::read_to_string("/proc/self/statm") {
        if let Some(mb) = parse_proc_statm_rss_mb(&statm, 4096) {
            return mb;
        }
    }
    tracing::debug!("current_process_ram_mb: failed to parse /proc/self/status or /proc/self/statm");
    0.0
}

#[cfg(any(target_os = "linux", test))]
fn parse_proc_status_vm_rss_mb(contents: &str) -> Option<f32> {
    for line in contents.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kb as f32 / 1024.0);
        }
    }
    None
}

#[cfg(any(target_os = "linux", test))]
fn parse_proc_statm_rss_mb(contents: &str, page_size_bytes: u64) -> Option<f32> {
    let rss_pages: u64 = contents.split_whitespace().nth(1)?.parse().ok()?;
    Some((rss_pages.saturating_mul(page_size_bytes)) as f32 / (1024.0 * 1024.0))
}

#[cfg(windows)]
fn windows_working_set_mb() -> f32 {
    // SAFETY: both calls are parameterless/buffered queries against the
    // current process pseudo-handle; the buffer is fully initialized and
    // sized by us before the call.
    unsafe {
        let mut counters = ProcessMemoryCounters::default();
        counters.cb = core::mem::size_of::<ProcessMemoryCounters>() as u32;

        let process = get_current_process();
        if k32_get_process_memory_info(process, &mut counters, counters.cb) != 0 {
            counters.working_set_size as f32 / (1024.0 * 1024.0)
        } else {
            let err = std::io::Error::last_os_error();
            tracing::warn!("K32GetProcessMemoryInfo failed: {err}");
            0.0
        }
    }
}

/// Mirror of `PROCESS_MEMORY_COUNTERS` (psapi.h). `SIZE_T` → `usize`.
///
/// `Default` yields the all-zero pattern, which is valid for every field;
/// `cb` is set to the real size right before the call.
#[cfg(windows)]
#[derive(Default)]
#[repr(C)]
struct ProcessMemoryCounters {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    #[link_name = "GetCurrentProcess"]
    fn get_current_process() -> *mut core::ffi::c_void;

    /// `K32GetProcessMemoryInfo` from `kernel32.dll` (Windows 7+; the same
    /// symbol also lives in `psapi.dll`). Declared here so the workspace
    /// manifest does not need the `Win32_System_ProcessStatus` feature.
    #[link_name = "K32GetProcessMemoryInfo"]
    fn k32_get_process_memory_info(
        process: *mut core::ffi::c_void,
        counters: *mut ProcessMemoryCounters,
        cb: u32,
    ) -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proc_status_vm_rss() {
        let sample = "\
Name:\trytm
State:\tS (sleeping)
VmSize:\t  512000 kB
VmRSS:\t   98304 kB
Threads:\t8
";
        let mb = parse_proc_status_vm_rss_mb(sample).expect("VmRSS should parse");
        assert!((mb - 96.0).abs() < 0.01, "expected 96.0 MiB, got {mb}");
        assert!(parse_proc_status_vm_rss_mb("Name:\trytm\n").is_none());
    }

    #[test]
    fn parses_proc_statm_rss() {
        let mb = parse_proc_statm_rss_mb("128000 24576 4096 100 0 8000 0\n", 4096)
            .expect("statm should parse");
        assert!((mb - 96.0).abs() < 0.01, "expected 96.0 MiB, got {mb}");
        assert!(parse_proc_statm_rss_mb("128000\n", 4096).is_none());
    }

    #[test]
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    fn process_ram_is_reported() {
        let mb = current_process_ram_mb();
        assert!(mb > 0.5, "expected positive working set, got {mb} MiB");
    }
}
