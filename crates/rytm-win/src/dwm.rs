//! DWM window chrome: immersive dark title bar + rounded corners.
//!
//! Best-effort by design: `DWMWA_USE_IMMERSIVE_DARK_MODE` needs Windows 10
//! 1809+ and `DWMWA_WINDOW_CORNER_PREFERENCE` needs Windows 11; on older
//! systems a failing attribute is logged as a warning. The call only fails
//! when *both* attributes are rejected (no usable DWM at all).

#[cfg(windows)]
use crate::error::WinError;
use crate::error::WinResult;

/// Applies the KODAMA backdrop to a top-level window:
///
/// * `DWMWA_USE_IMMERSIVE_DARK_MODE` (20) — dark title bar when `dark`,
/// * `DWMWA_WINDOW_CORNER_PREFERENCE` (33) — `DWMWCP_ROUND` corners.
///
/// `hwnd_raw` is the Win32 HWND as `isize` (e.g. from `tao`/`wry`).
#[cfg(windows)]
pub fn apply_windows_backdrop(hwnd_raw: isize, dark: bool) -> WinResult<()> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWA_USE_IMMERSIVE_DARK_MODE,
        DWMWCP_ROUND,
    };

    if hwnd_raw == 0 {
        return Err(WinError::Dwm("hwnd is 0 (null window handle)".into()));
    }
    // SAFETY: `hwnd_raw` is a caller-supplied top-level HWND; both calls are
    // plain attribute setters with no retained state.
    unsafe {
        let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);

        let dark_value: i32 = i32::from(dark);
        let dark_result = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_value as *const i32 as *const core::ffi::c_void,
            core::mem::size_of::<i32>() as u32,
        );

        let corner_value = DWMWCP_ROUND.0;
        let corner_result = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner_value as *const i32 as *const core::ffi::c_void,
            core::mem::size_of::<i32>() as u32,
        );

        match (dark_result, corner_result) {
            (Ok(()), Ok(())) => Ok(()),
            (Err(dark_err), Ok(())) => {
                tracing::warn!("DWM dark mode rejected by this Windows build: {dark_err}");
                Ok(())
            }
            (Ok(()), Err(corner_err)) => {
                tracing::warn!("DWM rounded corners rejected by this Windows build: {corner_err}");
                Ok(())
            }
            (Err(dark_err), Err(corner_err)) => Err(WinError::Dwm(format!(
                "DwmSetWindowAttribute failed for both attributes: dark mode ({dark_err}), \
                 corner preference ({corner_err})"
            ))),
        }
    }
}

/// Non-Windows stub: DWM does not exist there, so this is a logged no-op.
#[cfg(not(windows))]
pub fn apply_windows_backdrop(hwnd_raw: isize, dark: bool) -> WinResult<()> {
    let _ = (hwnd_raw, dark);
    tracing::debug!("apply_windows_backdrop: not supported on this platform; skipped");
    Ok(())
}

/// Applies the executable's embedded application icon (Win32 resource ID `1`)
/// to a top-level HWND so Windows taskbar and Alt+Tab match `ultrafastyt.ico`.
#[cfg(windows)]
pub fn apply_windows_app_icon(hwnd_raw: isize) -> WinResult<()> {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_SHARED, LoadImageW, SM_CXICON,
        SM_CXSMICON, SM_CYICON, SM_CYSMICON, SendMessageW, WM_SETICON,
    };
    use windows::core::PCWSTR;

    if hwnd_raw == 0 {
        return Err(WinError::Dwm("hwnd is 0 (null window handle)".into()));
    }
    // SAFETY: `hwnd_raw` is a valid top-level HWND supplied by the caller; `hmodule`
    // is the current process module handle and `LR_SHARED` icons are process-owned.
    unsafe {
        let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
        let Ok(hmodule) = GetModuleHandleW(None) else {
            return Ok(());
        };
        let resource = PCWSTR(std::ptr::without_provenance(1));
        let big_w = GetSystemMetrics(SM_CXICON).max(32);
        let big_h = GetSystemMetrics(SM_CYICON).max(32);
        if let Ok(big_icon) = LoadImageW(
            Some(hmodule.into()),
            resource,
            IMAGE_ICON,
            big_w,
            big_h,
            LR_SHARED,
        ) {
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(ICON_BIG as usize)),
                Some(LPARAM(big_icon.0 as isize)),
            );
        }
        let small_w = GetSystemMetrics(SM_CXSMICON).max(16);
        let small_h = GetSystemMetrics(SM_CYSMICON).max(16);
        if let Ok(small_icon) = LoadImageW(
            Some(hmodule.into()),
            resource,
            IMAGE_ICON,
            small_w,
            small_h,
            LR_SHARED,
        ) {
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(ICON_SMALL as usize)),
                Some(LPARAM(small_icon.0 as isize)),
            );
        }
    }
    Ok(())
}

/// Non-Windows stub: Win32 HWND icons do not apply outside Windows.
#[cfg(not(windows))]
pub fn apply_windows_app_icon(hwnd_raw: isize) -> WinResult<()> {
    let _ = hwnd_raw;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(windows)]
    fn rejects_null_hwnd() {
        assert!(apply_windows_backdrop(0, true).is_err());
        assert!(apply_windows_app_icon(0).is_err());
    }

    #[test]
    #[cfg(not(windows))]
    fn stub_is_ok() {
        assert!(apply_windows_backdrop(0, true).is_ok());
        assert!(apply_windows_app_icon(0).is_ok());
    }
}
