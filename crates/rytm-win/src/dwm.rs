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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(windows)]
    fn rejects_null_hwnd() {
        assert!(apply_windows_backdrop(0, true).is_err());
    }

    #[test]
    #[cfg(not(windows))]
    fn stub_is_ok() {
        assert!(apply_windows_backdrop(0, true).is_ok());
    }
}
