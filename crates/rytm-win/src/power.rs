//! Display/system sleep inhibition during active video Cinema playback.

/// RAII wake lock that keeps the display and system awake while enabled and
/// restores the thread execution state on disable or drop.
#[derive(Debug, Default)]
pub struct WakeGuard {
    active: bool,
}

impl WakeGuard {
    /// Creates an inactive wake guard.
    pub fn new() -> Self {
        Self { active: false }
    }

    /// Returns whether display/system wake inhibition is currently active.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Updates wake inhibition idempotently (only calls Win32 when the state
    /// actually changes).
    pub fn set_keep_display_awake(&mut self, active: bool) {
        if self.active == active {
            return;
        }
        apply_execution_state(active);
        self.active = active;
    }
}

impl Drop for WakeGuard {
    fn drop(&mut self) {
        self.set_keep_display_awake(false);
    }
}

#[cfg(windows)]
fn apply_execution_state(active: bool) {
    use windows::Win32::System::Power::{
        ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
    };

    let flags = if active {
        ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    // SAFETY: SetThreadExecutionState mutates only the calling thread's power-request flags.
    let prev = unsafe { SetThreadExecutionState(flags) };
    if prev.0 == 0 {
        tracing::debug!(active, "SetThreadExecutionState returned zero");
    }
}

#[cfg(not(windows))]
fn apply_execution_state(_active: bool) {}

#[cfg(test)]
mod tests {
    use super::WakeGuard;

    #[test]
    fn wake_guard_transitions_idempotently_and_clears_on_drop() {
        let mut guard = WakeGuard::new();
        assert!(!guard.is_active());

        guard.set_keep_display_awake(true);
        assert!(guard.is_active());
        guard.set_keep_display_awake(true);
        assert!(guard.is_active());

        guard.set_keep_display_awake(false);
        assert!(!guard.is_active());
        guard.set_keep_display_awake(false);
        assert!(!guard.is_active());

        guard.set_keep_display_awake(true);
        assert!(guard.is_active());
        drop(guard);
    }
}
