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
    #[cfg(not(windows))]
    {
        tracing::debug!("current_process_ram_mb: unsupported on this platform");
        0.0
    }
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
