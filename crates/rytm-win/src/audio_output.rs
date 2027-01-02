//! Audio output device classification and Windows WASAPI endpoint hot-swap watcher.

use std::sync::mpsc::{self, Receiver};
#[cfg(windows)]
use std::sync::{Arc, Condvar, Mutex};

/// Endpoint change events emitted by [`AudioOutputWatcher`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioOutputEvent {
    DefaultChanged(Option<String>),
    DevicesChanged,
}

/// Classifies an audio device friendly name into `(device_kind, interface_kind)`.
pub fn classify_audio_device(name: &str) -> (&'static str, &'static str) {
    let lower = name.trim().to_ascii_lowercase();
    if lower == "system default" || lower == "system default output" || lower == "default output" {
        return (
            "system",
            if cfg!(windows) { "wasapi" } else { "system" },
        );
    }

    let interface_kind = if lower.contains("bluetooth")
        || lower.contains("a2dp")
        || lower.contains("hands-free")
        || lower.contains("airpods")
        || lower.contains("sony wh-")
        || lower.contains("sony wf-")
        || lower.contains("buds")
        || lower.contains(" bt")
    {
        "bluetooth"
    } else if lower.contains("usb")
        || lower.contains("dac")
        || lower.contains("fiio")
        || lower.contains("topping")
        || lower.contains("focusrite")
        || lower.contains("scarlett")
        || lower.contains("steinberg")
        || lower.contains("schiit")
        || lower.contains("ifi")
    {
        "usb"
    } else if lower.contains("hdmi")
        || lower.contains("displayport")
        || lower.contains("nvidia")
        || lower.contains("amd high definition")
    {
        "hdmi"
    } else if cfg!(windows) {
        "wasapi"
    } else {
        "system"
    };

    let device_kind = if lower.contains("headphone")
        || lower.contains("headset")
        || lower.contains("earbud")
        || lower.contains("earphone")
        || lower.contains("airpods")
        || lower.contains("buds")
        || lower.contains("sony wh-")
        || lower.contains("sony wf-")
        || lower.contains("hands-free")
        || lower.contains("qc35")
        || lower.contains("qc45")
        || lower.contains("bose qc")
    {
        "headphones"
    } else if interface_kind == "hdmi"
        || lower.contains("display")
        || lower.contains("monitor")
        || lower.contains("tv")
    {
        "hdmi"
    } else if lower.contains("dac") || lower.contains("interface") {
        "dac"
    } else {
        "speakers"
    };

    (device_kind, interface_kind)
}

/// Watches Windows WASAPI endpoint changes (`IMMNotificationClient`) and surfaces
/// hot-swap/default-device events via non-blocking [`Self::poll`].
///
/// On non-Windows targets this is an inert, zero-overhead stub.
pub struct AudioOutputWatcher {
    rx: Receiver<AudioOutputEvent>,
    #[cfg(windows)]
    stop_signal: Arc<(Mutex<bool>, Condvar)>,
    #[cfg(windows)]
    worker: Option<std::thread::JoinHandle<()>>,
    active: bool,
}

impl AudioOutputWatcher {
    /// Starts watching audio endpoint notifications on Windows, or returns a
    /// dormant no-op watcher on other OSes.
    pub fn start() -> Self {
        let (tx, rx) = mpsc::channel();

        #[cfg(windows)]
        {
            let stop_signal = Arc::new((Mutex::new(false), Condvar::new()));
            let worker_stop = Arc::clone(&stop_signal);
            let (ready_tx, ready_rx) = mpsc::sync_channel(1);
            let worker = std::thread::Builder::new()
                .name("rytm-wasapi-watch".into())
                .spawn(move || {
                    win_impl::run_watcher_thread(tx, worker_stop, ready_tx);
                })
                .ok();
            let active = if worker.is_some() {
                ready_rx.recv_timeout(std::time::Duration::from_millis(500)).unwrap_or(false)
            } else {
                false
            };
            Self {
                rx,
                stop_signal,
                worker,
                active,
            }
        }

        #[cfg(not(windows))]
        {
            drop(tx);
            Self { rx, active: false }
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Non-blocking drain of pending endpoint change notifications.
    pub fn poll(&self) -> Vec<AudioOutputEvent> {
        let mut events = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            events.push(ev);
        }
        events
    }
}

#[cfg(windows)]
impl Drop for AudioOutputWatcher {
    fn drop(&mut self) {
        let (lock, cv) = &*self.stop_signal;
        if let Ok(mut stopped) = lock.lock() {
            *stopped = true;
            cv.notify_all();
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(windows)]
mod win_impl {
    use std::sync::mpsc::{Sender, SyncSender};
    use std::sync::{Arc, Condvar, Mutex};

    use windows::core::{implement, PCWSTR};
    use windows::Win32::Foundation::{PROPERTYKEY, RPC_E_CHANGED_MODE};
    use windows::Win32::Media::Audio::{
        DEVICE_STATE, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient,
        IMMNotificationClient_Impl, MMDeviceEnumerator, PKEY_AudioEngine_DeviceFormat, eConsole,
        eMultimedia, eRender,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    use super::AudioOutputEvent;

    struct ComInitGuard {
        should_uninit: bool,
    }

    impl Drop for ComInitGuard {
        fn drop(&mut self) {
            if self.should_uninit {
                unsafe { CoUninitialize() };
            }
        }
    }

    #[implement(IMMNotificationClient)]
    struct NotificationClient {
        tx: Sender<AudioOutputEvent>,
    }

    impl IMMNotificationClient_Impl for NotificationClient_Impl {
        fn OnDeviceStateChanged(
            &self,
            _pwstrdeviceid: &PCWSTR,
            _dwnewstate: DEVICE_STATE,
        ) -> windows::core::Result<()> {
            let _ = self.tx.send(AudioOutputEvent::DevicesChanged);
            Ok(())
        }

        fn OnDeviceAdded(&self, _pwstrdeviceid: &PCWSTR) -> windows::core::Result<()> {
            let _ = self.tx.send(AudioOutputEvent::DevicesChanged);
            Ok(())
        }

        fn OnDeviceRemoved(&self, _pwstrdeviceid: &PCWSTR) -> windows::core::Result<()> {
            let _ = self.tx.send(AudioOutputEvent::DevicesChanged);
            Ok(())
        }

        fn OnDefaultDeviceChanged(
            &self,
            flow: EDataFlow,
            role: ERole,
            pwstrdefaultdeviceid: &PCWSTR,
        ) -> windows::core::Result<()> {
            if flow == eRender && (role == eMultimedia || role == eConsole) {
                let id = if pwstrdefaultdeviceid.is_null() {
                    None
                } else {
                    unsafe { pwstrdefaultdeviceid.to_string() }.ok()
                };
                let _ = self.tx.send(AudioOutputEvent::DefaultChanged(id));
            }
            Ok(())
        }

        fn OnPropertyValueChanged(
            &self,
            _pwstrdeviceid: &PCWSTR,
            key: &PROPERTYKEY,
        ) -> windows::core::Result<()> {
            if *key == PKEY_AudioEngine_DeviceFormat {
                let _ = self.tx.send(AudioOutputEvent::DevicesChanged);
            }
            Ok(())
        }
    }

    pub(super) fn run_watcher_thread(
        tx: Sender<AudioOutputEvent>,
        stop_signal: Arc<(Mutex<bool>, Condvar)>,
        ready_tx: SyncSender<bool>,
    ) {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let should_uninit = if hr.is_ok() {
            true
        } else if hr == RPC_E_CHANGED_MODE {
            false
        } else {
            let _ = ready_tx.send(false);
            return;
        };
        let _com_guard = ComInitGuard { should_uninit };

        let enumerator: IMMDeviceEnumerator =
            match unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) } {
                Ok(enum_obj) => enum_obj,
                Err(_) => {
                    let _ = ready_tx.send(false);
                    return;
                }
            };

        let client: IMMNotificationClient = NotificationClient { tx }.into();
        if unsafe { enumerator.RegisterEndpointNotificationCallback(&client) }.is_err() {
            let _ = ready_tx.send(false);
            return;
        }

        let _ = ready_tx.send(true);

        let (lock, cv) = &*stop_signal;
        if let Ok(mut stopped) = lock.lock() {
            while !*stopped {
                stopped = match cv.wait(stopped) {
                    Ok(guard) => guard,
                    Err(poisoned) => poisoned.into_inner(),
                };
            }
        }

        unsafe {
            let _ = enumerator.UnregisterEndpointNotificationCallback(&client);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_audio_device_identifies_interfaces_and_kinds() {
        assert_eq!(
            classify_audio_device("Sony WH-1000XM5 (Bluetooth A2DP)"),
            ("headphones", "bluetooth")
        );
        assert_eq!(
            classify_audio_device("FiiO K7 USB DAC"),
            ("dac", "usb")
        );
        assert_eq!(
            classify_audio_device("NVIDIA High Definition Audio HDMI"),
            ("hdmi", "hdmi")
        );
        assert_eq!(
            classify_audio_device("System Default"),
            ("system", if cfg!(windows) { "wasapi" } else { "system" })
        );
    }

    #[test]
    fn audio_output_watcher_lifecycle_starts_polls_and_drops_cleanly() {
        let watcher = AudioOutputWatcher::start();
        #[cfg(windows)]
        assert!(watcher.is_active());
        #[cfg(not(windows))]
        assert!(!watcher.is_active());
        let _ = watcher.poll();
        drop(watcher);
    }
}
