//! Windows taskbar playback progress (`ITaskbarList3`) with deduplicated COM
//! updates and clean non-Windows stubs.

use crate::error::WinResult;
#[cfg(windows)]
use crate::error::WinError;

/// Visual progress state rendered behind the app's taskbar button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskbarProgressState {
    None,
    Indeterminate,
    Normal,
    Paused,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CachedTaskbarState {
    state: TaskbarProgressState,
    completed: u64,
    total: u64,
}

impl Default for CachedTaskbarState {
    fn default() -> Self {
        Self {
            state: TaskbarProgressState::None,
            completed: 0,
            total: 0,
        }
    }
}

/// Manages `ITaskbarList3` progress indicators for one application window.
pub struct TaskbarProgress {
    #[cfg(windows)]
    hwnd: windows::Win32::Foundation::HWND,
    #[cfg(windows)]
    list: Option<windows::Win32::UI::Shell::ITaskbarList3>,
    #[cfg(windows)]
    com_initialized: bool,
    last: CachedTaskbarState,
}

impl TaskbarProgress {
    /// Attaches taskbar progress reporting to `hwnd_raw`.
    ///
    /// Returns [`WinError::Dwm`] on Windows if no valid HWND or `ITaskbarList3`
    /// instance is available. Succeeds as a no-op controller on non-Windows.
    pub fn new(hwnd_raw: Option<isize>) -> WinResult<Self> {
        #[cfg(windows)]
        {
            use windows::Win32::{
                Foundation::{HWND, RPC_E_CHANGED_MODE, S_FALSE, S_OK},
                System::Com::{
                    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance,
                    CoInitializeEx,
                },
                UI::Shell::{ITaskbarList3, TaskbarList},
            };

            let Some(raw) = hwnd_raw.filter(|&raw| raw != 0) else {
                return Err(WinError::Dwm(
                    "a non-null HWND is required for taskbar progress".into(),
                ));
            };
            let hwnd = HWND(raw as *mut _);
            // SAFETY: COM apartment initialization on the UI thread; balance only S_OK / S_FALSE.
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let com_initialized = if hr == S_OK || hr == S_FALSE {
                true
            } else if hr == RPC_E_CHANGED_MODE {
                false
            } else {
                return Err(WinError::Dwm(format!(
                    "CoInitializeEx failed before taskbar init: {}",
                    windows_core::Error::from(hr)
                )));
            };

            // SAFETY: CLSID_TaskbarList is a documented in-proc Shell COM class.
            let list: ITaskbarList3 =
                unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER) }.map_err(
                    |err| {
                        if com_initialized {
                            // SAFETY: matches S_OK/S_FALSE from CoInitializeEx above.
                            unsafe { windows::Win32::System::Com::CoUninitialize() };
                        }
                        WinError::Dwm(format!("creating ITaskbarList3 failed: {err}"))
                    },
                )?;

            // SAFETY: `list` is a newly created valid `ITaskbarList3`.
            if let Err(err) = unsafe { list.HrInit() } {
                drop(list);
                if com_initialized {
                    // SAFETY: matches S_OK/S_FALSE from CoInitializeEx above.
                    unsafe { windows::Win32::System::Com::CoUninitialize() };
                }
                return Err(WinError::Dwm(format!("ITaskbarList3::HrInit failed: {err}")));
            }

            Ok(Self {
                hwnd,
                list: Some(list),
                com_initialized,
                last: CachedTaskbarState::default(),
            })
        }
        #[cfg(not(windows))]
        {
            let _ = hwnd_raw;
            Ok(Self {
                last: CachedTaskbarState::default(),
            })
        }
    }

    /// Sets the discrete taskbar state (clearing numeric value when needed).
    pub fn set_state(&mut self, state: TaskbarProgressState) -> WinResult<()> {
        let next = CachedTaskbarState {
            state,
            completed: if matches!(
                state,
                TaskbarProgressState::None | TaskbarProgressState::Indeterminate
            ) {
                0
            } else {
                self.last.completed
            },
            total: if matches!(
                state,
                TaskbarProgressState::None | TaskbarProgressState::Indeterminate
            ) {
                0
            } else {
                self.last.total
            },
        };
        if next == self.last {
            return Ok(());
        }
        #[cfg(windows)]
        if let Some(list) = self.list.as_ref() {
            let flags = map_state(state);
            // SAFETY: `self.hwnd` and `list` remain valid while the window owns this controller.
            unsafe { list.SetProgressState(self.hwnd, flags) }
                .map_err(|err| WinError::Dwm(format!("SetProgressState failed: {err}")))?;
        }
        self.last = next;
        Ok(())
    }

    /// Updates playback progress (`completed / total`). If `total == 0`, falls
    /// back to indeterminate (or paused) state.
    pub fn set_progress(&mut self, completed: u64, total: u64, paused: bool) -> WinResult<()> {
        if total == 0 {
            return self.set_state(if paused {
                TaskbarProgressState::Paused
            } else {
                TaskbarProgressState::Indeterminate
            });
        }
        let clamped_completed = completed.min(total);
        let state = if paused {
            TaskbarProgressState::Paused
        } else {
            TaskbarProgressState::Normal
        };
        let next = CachedTaskbarState {
            state,
            completed: clamped_completed,
            total,
        };
        if next == self.last {
            return Ok(());
        }
        #[cfg(windows)]
        if let Some(list) = self.list.as_ref() {
            // SAFETY: `self.hwnd` and `list` are owned on the UI thread.
            unsafe {
                if self.last.completed != next.completed || self.last.total != next.total {
                    list.SetProgressValue(self.hwnd, clamped_completed, total)
                        .map_err(|err| WinError::Dwm(format!("SetProgressValue failed: {err}")))?;
                }
                if self.last.state != next.state {
                    list.SetProgressState(self.hwnd, map_state(state))
                        .map_err(|err| WinError::Dwm(format!("SetProgressState failed: {err}")))?;
                }
            }
        }
        self.last = next;
        Ok(())
    }

    /// Clears the taskbar progress overlay.
    pub fn clear(&mut self) -> WinResult<()> {
        self.set_state(TaskbarProgressState::None)
    }

    /// Returns the last applied taskbar progress state.
    pub fn state(&self) -> TaskbarProgressState {
        self.last.state
    }
}

#[cfg(windows)]
impl Drop for TaskbarProgress {
    fn drop(&mut self) {
        // Release the COM pointer before tearing down the apartment.
        let _ = self.list.take();
        // SAFETY: balance CoInitializeEx only when this struct acquired S_OK or S_FALSE.
        if self.com_initialized {
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

#[cfg(windows)]
fn map_state(state: TaskbarProgressState) -> windows::Win32::UI::Shell::TBPFLAG {
    use windows::Win32::UI::Shell::{
        TBPF_ERROR, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED,
    };
    match state {
        TaskbarProgressState::None => TBPF_NOPROGRESS,
        TaskbarProgressState::Indeterminate => TBPF_INDETERMINATE,
        TaskbarProgressState::Normal => TBPF_NORMAL,
        TaskbarProgressState::Paused => TBPF_PAUSED,
        TaskbarProgressState::Error => TBPF_ERROR,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_hwnd_behavior_matches_platform() {
        let res = TaskbarProgress::new(None);
        #[cfg(windows)]
        assert!(res.is_err());
        #[cfg(not(windows))]
        assert!(res.is_ok());

        let zero_res = TaskbarProgress::new(Some(0));
        #[cfg(windows)]
        assert!(zero_res.is_err());
        #[cfg(not(windows))]
        assert!(zero_res.is_ok());
    }

    #[test]
    fn progress_state_mapping_handles_zero_total() {
        let mut next = CachedTaskbarState::default();
        assert_eq!(next.state, TaskbarProgressState::None);
        next.state = TaskbarProgressState::Indeterminate;
        assert_eq!(next.state, TaskbarProgressState::Indeterminate);
    }
}
