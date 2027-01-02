//! Opt-in Windows WASAPI Exclusive Mode output driver (`AUDCLNT_SHAREMODE_EXCLUSIVE`).
//!
//! Uses event-driven rendering (`AUDCLNT_STREAMFLAGS_EVENTCALLBACK`) on a
//! dedicated Pro Audio thread with `WAVEFORMATEXTENSIBLE` negotiation in order:
//! `F32` (32-bit float) -> `I24` (24-bit left-justified in `i32`) -> `I16` (16-bit TPDF dither).
//! Any busy/unsupported/unplugged error returns `Err` cleanly so [`crate::engine::AudioEngine`]
//! falls back to WASAPI Shared Mode without interruption.

/// Negotiated exclusive sample format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExclusiveFormat {
    F32,
    I24InI32,
    I16,
}

impl ExclusiveFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::F32 => "32-bit Float (WASAPI Exclusive)",
            Self::I24InI32 => "24-bit PCM (WASAPI Exclusive)",
            Self::I16 => "16-bit PCM (WASAPI Exclusive)",
        }
    }

    pub fn bit_depth(self) -> u16 {
        match self {
            Self::F32 => 32,
            Self::I24InI32 => 24,
            Self::I16 => 16,
        }
    }
}

/// Active WASAPI Exclusive stream handle with bounded render thread shutdown.
pub struct ExclusiveStreamHandle {
    #[cfg(windows)]
    inner: Option<win_impl::ExclusiveHandleInner>,
    #[cfg(windows)]
    buffer_frames: u32,
    pub(crate) device_id: Option<String>,
}

impl ExclusiveStreamHandle {
    /// Hardware endpoint buffer size in frames.
    pub fn buffer_frames(&self) -> u32 {
        #[cfg(windows)]
        {
            self.buffer_frames
        }
        #[cfg(not(windows))]
        {
            0
        }
    }

    pub fn stop(&mut self) {
        #[cfg(windows)]
        if let Some(mut h) = self.inner.take() {
            h.stop();
        }
    }
}

impl Drop for ExclusiveStreamHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Zero-seed-safe xorshift64* TPDF (Triangular Probability Density Function)
/// dither noise strictly within `(-1.0, 1.0)` LSB.
#[inline]
pub(crate) fn next_tpdf_lsb(rng: &mut u64) -> f64 {
    if *rng == 0 {
        *rng = 0x9E37_79B9_7F4A_7C15;
    }
    let mut draw = || {
        let mut x = *rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        *rng = x;
        let v = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
        ((v >> 40) as f64) * (1.0 / 16_777_216.0)
    };
    draw() - draw()
}

/// Scrub non-finite samples to `0.0` and clamp finite values to `[-1.0, 1.0]` without dithering.
#[inline]
pub(crate) fn sanitize_unit_f32(s: f32) -> f32 {
    if s.is_finite() {
        s.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

/// Quantize a unit float sample to signed 16-bit PCM with TPDF triangular dithering.
#[inline]
pub(crate) fn quantize_i16_tpdf(s: f32, rng: &mut u64) -> i16 {
    let clamped = f64::from(sanitize_unit_f32(s));
    (clamped * 32_767.0 + next_tpdf_lsb(rng))
        .round()
        .clamp(-32_768.0, 32_767.0) as i16
}

/// Quantize a unit float sample to unsigned 16-bit PCM with TPDF triangular dithering.
#[inline]
pub(crate) fn quantize_u16_tpdf(s: f32, rng: &mut u64) -> u16 {
    let clamped = f64::from(sanitize_unit_f32(s));
    ((clamped * 0.5 + 0.5) * 65_535.0 + next_tpdf_lsb(rng))
        .round()
        .clamp(0.0, 65_535.0) as u16
}

/// Quantize a unit float sample to signed 24-bit PCM (`-8_388_608..=8_388_607`) with TPDF dithering.
#[inline]
pub(crate) fn quantize_i24_tpdf(s: f32, rng: &mut u64) -> i32 {
    let clamped = f64::from(sanitize_unit_f32(s));
    (clamped * 8_388_607.0 + next_tpdf_lsb(rng))
        .round()
        .clamp(-8_388_608.0, 8_388_607.0) as i32
}

/// Quantize a unit float sample to signed 32-bit PCM with TPDF triangular dithering.
#[inline]
pub(crate) fn quantize_i32_tpdf(s: f32, rng: &mut u64) -> i32 {
    let clamped = f64::from(sanitize_unit_f32(s));
    (clamped * 2_147_483_647.0 + next_tpdf_lsb(rng))
        .round()
        .clamp(-2_147_483_648.0, 2_147_483_647.0) as i32
}

/// Callback producing interleaved stereo `f32` frames into a pre-allocated buffer.
pub type ExclusiveRenderCallback = Box<dyn FnMut(&mut [f32]) + Send>;
/// Callback invoked if the exclusive stream invalidates (e.g. device unplugged).
pub type ExclusiveErrorCallback = Box<dyn Fn(String) + Send>;

#[cfg(windows)]
pub fn probe_exclusive_support(device_id: Option<&str>) -> (bool, Vec<u32>) {
    win_impl::probe_exclusive_support(device_id)
}

#[cfg(not(windows))]
pub fn probe_exclusive_support(_device_id: Option<&str>) -> (bool, Vec<u32>) {
    (false, Vec::new())
}

#[cfg(windows)]
pub fn open_exclusive_stream(
    device_id: Option<&str>,
    preferred_rate: u32,
    render_cb: ExclusiveRenderCallback,
    error_cb: ExclusiveErrorCallback,
) -> Result<(u32, u16, ExclusiveFormat, ExclusiveStreamHandle), crate::AudioError> {
    win_impl::open_exclusive_stream(device_id, preferred_rate, render_cb, error_cb)
}

#[cfg(not(windows))]
pub fn open_exclusive_stream(
    _device_id: Option<&str>,
    _preferred_rate: u32,
    _render_cb: ExclusiveRenderCallback,
    _error_cb: ExclusiveErrorCallback,
) -> Result<(u32, u16, ExclusiveFormat, ExclusiveStreamHandle), crate::AudioError> {
    Err(crate::AudioError::Unsupported(
        "WASAPI Exclusive Mode is only supported on Windows".into(),
    ))
}

#[cfg(windows)]
mod win_impl {
    use std::convert::Infallible;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, mpsc};
    use std::thread::JoinHandle;
    use std::time::Duration;

    use windows::Win32::Foundation::{
        CloseHandle, HANDLE, RPC_E_CHANGED_MODE, S_OK, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows::Win32::Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED, AUDCLNT_E_DEVICE_IN_USE,
        AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_SHAREMODE_EXCLUSIVE,
        AUDCLNT_STREAMFLAGS_EVENTCALLBACK, DEVICE_STATE_ACTIVE, IAudioClient, IAudioRenderClient,
        IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
        WAVEFORMATEXTENSIBLE_0, eMultimedia, eRender,
    };
    use windows::Win32::Media::KernelStreaming::{
        KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE,
    };
    use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        CoUninitialize,
    };
    use windows::Win32::System::Threading::{
        AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW, SetEvent,
        WaitForSingleObject,
    };
    use windows::core::{HSTRING, PWSTR, w};

    use super::{
        ExclusiveErrorCallback, ExclusiveFormat, ExclusiveRenderCallback, ExclusiveStreamHandle,
    };
    use crate::AudioError;

    const DRIVER_TIMEOUT: Duration = Duration::from_secs(2);
    const SPEAKER_FRONT_LEFT_RIGHT: u32 = 0x3;
    const CANDIDATE_RATES: [u32; 5] = [48_000, 44_100, 96_000, 192_000, 88_200];

    struct OwnedEvent(HANDLE);

    // Win32 event handles are kernel objects safe to signal/wait/close across threads when
    // shared behind Arc<OwnedEvent> so CloseHandle runs exactly once after all users drop.
    unsafe impl Send for OwnedEvent {}
    unsafe impl Sync for OwnedEvent {}

    impl OwnedEvent {
        fn create() -> windows::core::Result<Self> {
            let ev = unsafe { CreateEventW(None, false, false, None) }?;
            Ok(Self(ev))
        }

        #[inline]
        fn raw(&self) -> HANDLE {
            self.0
        }
    }

    impl Drop for OwnedEvent {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    struct StreamStopGuard<'a>(&'a IAudioClient);

    impl Drop for StreamStopGuard<'_> {
        fn drop(&mut self) {
            unsafe {
                let _ = self.0.Stop();
            }
        }
    }

    struct MmcssGuard(HANDLE);

    impl Drop for MmcssGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = AvRevertMmThreadCharacteristics(self.0);
            }
        }
    }

    pub(super) struct ExclusiveHandleInner {
        stop: Arc<AtomicBool>,
        wake_event: Arc<OwnedEvent>,
        thread: Option<JoinHandle<()>>,
        /// Disconnects once the render thread has released every WASAPI and COM
        /// object it owned.
        finished: mpsc::Receiver<Infallible>,
    }

    impl ExclusiveHandleInner {
        /// Returns once the render thread has exited. A driver that keeps the
        /// device past `DRIVER_TIMEOUT` leaves the thread detached instead.
        pub(super) fn stop(&mut self) {
            self.stop.store(true, Ordering::Release);
            unsafe {
                let _ = SetEvent(self.wake_event.raw());
            }
            if let Some(thread) = self.thread.take() {
                match self.finished.recv_timeout(DRIVER_TIMEOUT) {
                    Ok(never) => match never {},
                    // Only thread teardown is left once the device is released.
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        let _ = thread.join();
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        tracing::warn!("WASAPI Exclusive render thread did not stop in time");
                    }
                }
            }
        }
    }

    struct ComGuard {
        should_uninit: bool,
    }

    impl ComGuard {
        fn init_mta() -> Result<Self, AudioError> {
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if hr == RPC_E_CHANGED_MODE {
                Ok(Self {
                    should_uninit: false,
                })
            } else if hr.is_ok() {
                Ok(Self {
                    should_uninit: true,
                })
            } else {
                Err(AudioError::OutputStream(format!(
                    "COM init failed: 0x{:08X}",
                    hr.0 as u32
                )))
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.should_uninit {
                unsafe { CoUninitialize() };
            }
        }
    }

    /// Strip optional `"wasapi:"` host prefix emitted by `cpal::DeviceId::to_string()`.
    fn normalize_wasapi_id(raw: &str) -> &str {
        raw.strip_prefix("wasapi:").unwrap_or(raw).trim()
    }

    fn build_wfx_stereo(rate: u32, fmt: ExclusiveFormat) -> WAVEFORMATEXTENSIBLE {
        let (bits_container, valid_bits, subformat) = match fmt {
            ExclusiveFormat::F32 => (32_u16, 32_u16, KSDATAFORMAT_SUBTYPE_IEEE_FLOAT),
            ExclusiveFormat::I24InI32 => (32_u16, 24_u16, KSDATAFORMAT_SUBTYPE_PCM),
            ExclusiveFormat::I16 => (16_u16, 16_u16, KSDATAFORMAT_SUBTYPE_PCM),
        };
        let channels = 2_u16;
        let block_align = channels * (bits_container / 8);
        let avg_bytes = rate * u32::from(block_align);
        WAVEFORMATEXTENSIBLE {
            Format: WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
                nChannels: channels,
                nSamplesPerSec: rate,
                nAvgBytesPerSec: avg_bytes,
                nBlockAlign: block_align,
                wBitsPerSample: bits_container,
                cbSize: 22,
            },
            Samples: WAVEFORMATEXTENSIBLE_0 {
                wValidBitsPerSample: valid_bits,
            },
            dwChannelMask: SPEAKER_FRONT_LEFT_RIGHT,
            SubFormat: subformat,
        }
    }

    fn get_immdevice(device_id: Option<&str>) -> Result<IMMDevice, AudioError> {
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
                .map_err(|e| AudioError::NoOutputDevice(format!("MMDeviceEnumerator: {e}")))?;

        if let Some(raw_id) = device_id.map(normalize_wasapi_id).filter(|s| !s.is_empty()) {
            let wide = HSTRING::from(raw_id);
            if let Ok(dev) = unsafe { enumerator.GetDevice(&wide) } {
                return Ok(dev);
            }
            // Also check active endpoints if caller passed a friendly name or slightly different casing.
            if let Ok(coll) = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }
            {
                let count = unsafe { coll.GetCount().unwrap_or(0) };
                for idx in 0..count {
                    if let Ok(dev) = unsafe { coll.Item(idx) } {
                        if let Ok(pwstr) = unsafe { dev.GetId() } {
                            let id_str = pwstr_to_string_and_free(pwstr);
                            if id_str.eq_ignore_ascii_case(raw_id) {
                                return Ok(dev);
                            }
                        }
                    }
                }
            }
            return Err(AudioError::NoOutputDevice(format!(
                "WASAPI output device not found: {raw_id}"
            )));
        }

        unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) }
            .map_err(|e| AudioError::NoOutputDevice(format!("default audio endpoint: {e}")))
    }

    fn pwstr_to_string_and_free(pwstr: PWSTR) -> String {
        let s = unsafe { pwstr.to_string().unwrap_or_default() };
        unsafe {
            CoTaskMemFree(Some(pwstr.0 as *const _));
        }
        s
    }

    fn negotiate_exclusive_format(
        client: &IAudioClient,
        preferred_rate: u32,
    ) -> Option<(u32, ExclusiveFormat, WAVEFORMATEXTENSIBLE)> {
        let mut rates = Vec::with_capacity(6);
        if preferred_rate > 0 {
            rates.push(preferred_rate);
        }
        for r in CANDIDATE_RATES {
            if !rates.contains(&r) {
                rates.push(r);
            }
        }
        for rate in rates {
            for fmt in [
                ExclusiveFormat::F32,
                ExclusiveFormat::I24InI32,
                ExclusiveFormat::I16,
            ] {
                let wfx = build_wfx_stereo(rate, fmt);
                let hr = unsafe {
                    client.IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, &wfx.Format, None)
                };
                if hr == S_OK {
                    return Some((rate, fmt, wfx));
                }
            }
        }
        None
    }

    pub(super) fn probe_exclusive_support(device_id: Option<&str>) -> (bool, Vec<u32>) {
        let Ok(_com) = ComGuard::init_mta() else {
            return (false, Vec::new());
        };
        let Ok(dev) = get_immdevice(device_id) else {
            return (false, Vec::new());
        };
        let Ok(client) = (unsafe { dev.Activate::<IAudioClient>(CLSCTX_ALL, None) }) else {
            return (false, Vec::new());
        };
        let mut supported_rates = Vec::new();
        for rate in CANDIDATE_RATES {
            for fmt in [
                ExclusiveFormat::F32,
                ExclusiveFormat::I24InI32,
                ExclusiveFormat::I16,
            ] {
                let wfx = build_wfx_stereo(rate, fmt);
                let hr = unsafe {
                    client.IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, &wfx.Format, None)
                };
                if hr == S_OK {
                    supported_rates.push(rate);
                    break;
                }
            }
        }
        (!supported_rates.is_empty(), supported_rates)
    }

    fn init_exclusive_client(
        device: &IMMDevice,
        rate: u32,
        wfx: &WAVEFORMATEXTENSIBLE,
    ) -> Result<IAudioClient, AudioError> {
        let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }
            .map_err(|e| AudioError::OutputStream(format!("Activate IAudioClient: {e}")))?;

        let mut default_period = 0_i64;
        let mut min_period = 0_i64;
        unsafe {
            client
                .GetDevicePeriod(Some(&mut default_period), Some(&mut min_period))
                .map_err(|e| AudioError::OutputStream(format!("GetDevicePeriod: {e}")))?;
        }
        let min_p = min_period.max(10_000);
        let base_p = if default_period > 0 {
            default_period.max(min_p)
        } else {
            min_p.max(100_000)
        };
        let aligned_period = ((base_p + min_p - 1) / min_p) * min_p;

        let init_res = unsafe {
            client.Initialize(
                AUDCLNT_SHAREMODE_EXCLUSIVE,
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                aligned_period,
                aligned_period,
                &wfx.Format,
                None,
            )
        };

        match init_res {
            Ok(()) => Ok(client),
            Err(err) if err.code() == AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED => {
                // Retry ONCE on a fresh IAudioClient using exact buffer-aligned hns duration.
                let buf_frames = unsafe { client.GetBufferSize() }
                    .map_err(|e| AudioError::OutputStream(format!("GetBufferSize: {e}")))?;
                drop(client);
                let aligned_hns =
                    ((10_000_000.0 * f64::from(buf_frames) / f64::from(rate)) + 0.5) as i64;
                let fresh: IAudioClient =
                    unsafe { device.Activate(CLSCTX_ALL, None) }.map_err(|e| {
                        AudioError::OutputStream(format!("Re-activate IAudioClient: {e}"))
                    })?;
                unsafe {
                    fresh
                        .Initialize(
                            AUDCLNT_SHAREMODE_EXCLUSIVE,
                            AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                            aligned_hns,
                            aligned_hns,
                            &wfx.Format,
                            None,
                        )
                        .map_err(|e| {
                            AudioError::OutputStream(format!(
                                "WASAPI Exclusive aligned retry failed: {e}"
                            ))
                        })?;
                }
                Ok(fresh)
            }
            Err(err) if err.code() == AUDCLNT_E_DEVICE_IN_USE => Err(AudioError::OutputStream(
                "WASAPI Exclusive device is currently in use by another application".into(),
            )),
            Err(err) => Err(AudioError::OutputStream(format!(
                "WASAPI Exclusive Initialize failed: {err}"
            ))),
        }
    }

    #[inline]
    unsafe fn write_exclusive_samples(
        dst_ptr: *mut u8,
        stereo_f32: &[f32],
        fmt: ExclusiveFormat,
        rng: &mut u64,
    ) {
        match fmt {
            ExclusiveFormat::F32 => {
                let out = unsafe {
                    std::slice::from_raw_parts_mut(dst_ptr as *mut f32, stereo_f32.len())
                };
                for (d, &s) in out.iter_mut().zip(stereo_f32.iter()) {
                    *d = super::sanitize_unit_f32(s);
                }
            }
            ExclusiveFormat::I24InI32 => {
                // cpal 0.18 / Windows WASAPI 24-in-32 container expects LEFT-JUSTIFIED i32 (`<< 8`).
                let out = unsafe {
                    std::slice::from_raw_parts_mut(dst_ptr as *mut i32, stereo_f32.len())
                };
                for (d, &s) in out.iter_mut().zip(stereo_f32.iter()) {
                    *d = super::quantize_i24_tpdf(s, rng) << 8;
                }
            }
            ExclusiveFormat::I16 => {
                let out = unsafe {
                    std::slice::from_raw_parts_mut(dst_ptr as *mut i16, stereo_f32.len())
                };
                for (d, &s) in out.iter_mut().zip(stereo_f32.iter()) {
                    *d = super::quantize_i16_tpdf(s, rng);
                }
            }
        }
    }

    pub(super) fn open_exclusive_stream(
        device_id: Option<&str>,
        preferred_rate: u32,
        mut render_cb: ExclusiveRenderCallback,
        error_cb: ExclusiveErrorCallback,
    ) -> Result<(u32, u16, ExclusiveFormat, ExclusiveStreamHandle), AudioError> {
        let dev_id_owned = device_id.map(str::to_owned);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_worker = Arc::clone(&stop);
        let (tx, rx) = mpsc::sync_channel::<Result<StreamReady, AudioError>>(1);

        let (worker_lifetime, finished) = mpsc::channel();
        let join = std::thread::Builder::new()
            .name("rytm-wasapi-exclusive".into())
            .spawn(move || {
                // Declared first so it drops after every COM and WASAPI object below.
                let _worker_lifetime = worker_lifetime;
                let _com = match ComGuard::init_mta() {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        return;
                    }
                };
                let device = match get_immdevice(dev_id_owned.as_deref()) {
                    Ok(d) => d,
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        return;
                    }
                };
                let probe_client: IAudioClient = match unsafe { device.Activate(CLSCTX_ALL, None) }
                {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = tx.send(Err(AudioError::OutputStream(format!(
                            "Activate probe IAudioClient: {e}"
                        ))));
                        return;
                    }
                };
                let Some((rate, fmt, wfx)) =
                    negotiate_exclusive_format(&probe_client, preferred_rate)
                else {
                    let _ = tx.send(Err(AudioError::Unsupported(
                        "device supports no F32/I24/I16 WASAPI Exclusive stereo format".into(),
                    )));
                    return;
                };
                drop(probe_client);

                let client = match init_exclusive_client(&device, rate, &wfx) {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        return;
                    }
                };

                let event = match OwnedEvent::create().map(Arc::new) {
                    Ok(ev) => ev,
                    Err(e) => {
                        let _ =
                            tx.send(Err(AudioError::OutputStream(format!("CreateEventW: {e}"))));
                        return;
                    }
                };
                if let Err(e) = unsafe { client.SetEventHandle(event.raw()) } {
                    let _ = tx.send(Err(AudioError::OutputStream(format!(
                        "SetEventHandle: {e}"
                    ))));
                    return;
                }

                let render_client: IAudioRenderClient = match unsafe { client.GetService() } {
                    Ok(rc) => rc,
                    Err(e) => {
                        let _ = tx.send(Err(AudioError::OutputStream(format!(
                            "GetService IAudioRenderClient: {e}"
                        ))));
                        return;
                    }
                };

                let buffer_frames = match unsafe { client.GetBufferSize() } {
                    Ok(n) if n > 0 => n,
                    Ok(_) => {
                        let _ = tx.send(Err(AudioError::OutputStream(
                            "WASAPI Exclusive GetBufferSize returned 0".into(),
                        )));
                        return;
                    }
                    Err(e) => {
                        let _ =
                            tx.send(Err(AudioError::OutputStream(format!("GetBufferSize: {e}"))));
                        return;
                    }
                };

                // Pre-allocate stereo f32 scratch buffer outside the realtime loop.
                let mut stereo_scratch = vec![0.0_f32; buffer_frames as usize * 2];
                let mut rng = 0x9E37_79B9_7F4A_7C15_u64;

                // Pre-fill initial exclusive buffer with silence before Start().
                unsafe {
                    if let Ok(ptr) = render_client.GetBuffer(buffer_frames) {
                        let _ = ptr;
                        let _ = render_client
                            .ReleaseBuffer(buffer_frames, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32);
                    }
                }

                let mut task_index = 0_u32;
                let _mmcss_guard =
                    unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task_index) }
                        .ok()
                        .map(MmcssGuard);

                if stop_worker.load(Ordering::Acquire) {
                    return;
                }
                if let Err(e) = unsafe { client.Start() } {
                    let _ = tx.send(Err(AudioError::OutputStream(format!(
                        "WASAPI Exclusive Start: {e}"
                    ))));
                    return;
                }
                let _stream_guard = StreamStopGuard(&client);

                let device_id = unsafe { device.GetId() }
                    .ok()
                    .map(pwstr_to_string_and_free)
                    .filter(|id| !id.is_empty());
                if tx
                    .send(Ok((
                        rate,
                        fmt,
                        buffer_frames,
                        Arc::clone(&event),
                        device_id,
                    )))
                    .is_err()
                {
                    return;
                }

                while !stop_worker.load(Ordering::Acquire) {
                    let wait = unsafe { WaitForSingleObject(event.raw(), 100) };
                    if stop_worker.load(Ordering::Acquire) {
                        break;
                    }
                    if wait == WAIT_FAILED {
                        let err = std::io::Error::last_os_error();
                        error_cb(format!(
                            "WASAPI Exclusive WaitForSingleObject failed: {err}"
                        ));
                        break;
                    }
                    if wait != WAIT_OBJECT_0 && wait != WAIT_TIMEOUT {
                        error_cb(format!(
                            "WASAPI Exclusive WaitForSingleObject unexpected status: 0x{:08X}",
                            wait.0
                        ));
                        break;
                    }

                    let padding = match unsafe { client.GetCurrentPadding() } {
                        Ok(p) => p,
                        Err(e) => {
                            let msg = if e.code() == AUDCLNT_E_DEVICE_INVALIDATED {
                                "WASAPI Exclusive endpoint invalidated (unplugged)".to_string()
                            } else {
                                format!("WASAPI Exclusive GetCurrentPadding: {e}")
                            };
                            error_cb(msg);
                            break;
                        }
                    };

                    if wait == WAIT_TIMEOUT {
                        continue;
                    }

                    let avail = buffer_frames.saturating_sub(padding);
                    if avail == 0 {
                        continue;
                    }
                    let sample_count = (avail as usize * 2).min(stereo_scratch.len());
                    let frames_to_render = sample_count / 2;
                    if frames_to_render == 0 {
                        continue;
                    }

                    render_cb(&mut stereo_scratch[..frames_to_render * 2]);

                    match unsafe { render_client.GetBuffer(frames_to_render as u32) } {
                        Ok(ptr) => {
                            unsafe {
                                write_exclusive_samples(
                                    ptr,
                                    &stereo_scratch[..frames_to_render * 2],
                                    fmt,
                                    &mut rng,
                                );
                            }
                            if let Err(e) =
                                unsafe { render_client.ReleaseBuffer(frames_to_render as u32, 0) }
                            {
                                error_cb(format!("WASAPI Exclusive ReleaseBuffer: {e}"));
                                break;
                            }
                        }
                        Err(e) => {
                            error_cb(format!("WASAPI Exclusive GetBuffer: {e}"));
                            break;
                        }
                    }
                }
            })
            .map_err(|e| AudioError::OutputStream(format!("spawn exclusive render thread: {e}")))?;

        let (rate, fmt, buffer_frames, wake_event, device_id) =
            wait_for_stream_start(rx, &stop, DRIVER_TIMEOUT)?;
        Ok((
            rate,
            2,
            fmt,
            ExclusiveStreamHandle {
                inner: Some(ExclusiveHandleInner {
                    stop,
                    wake_event,
                    thread: Some(join),
                    finished,
                }),
                buffer_frames,
                device_id,
            },
        ))
    }

    type StreamReady = (u32, ExclusiveFormat, u32, Arc<OwnedEvent>, Option<String>);

    fn wait_for_stream_start(
        ready: mpsc::Receiver<Result<StreamReady, AudioError>>,
        stop: &AtomicBool,
        timeout: Duration,
    ) -> Result<StreamReady, AudioError> {
        match ready.recv_timeout(timeout) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                stop.store(true, Ordering::Release);
                Err(AudioError::OutputStream(
                    "WASAPI Exclusive render thread initialization timed out".into(),
                ))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(AudioError::OutputStream(
                "WASAPI Exclusive render thread exited unexpectedly".into(),
            )),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn exclusive_start_timeout_cancels_a_late_driver() {
            let (sender, ready) = mpsc::channel();
            let stop = AtomicBool::new(false);
            let result = wait_for_stream_start(ready, &stop, Duration::from_millis(10));
            assert!(matches!(
                result,
                Err(AudioError::OutputStream(message)) if message.contains("initialization timed out")
            ));
            assert!(stop.load(Ordering::Acquire));
            assert!(
                sender
                    .send(Err(AudioError::OutputStream("late result".into())))
                    .is_err()
            );
        }

        struct OnDrop<F: FnOnce()>(Option<F>);

        impl<F: FnOnce()> Drop for OnDrop<F> {
            fn drop(&mut self) {
                if let Some(run) = self.0.take() {
                    run();
                }
            }
        }

        #[test]
        fn stop_returns_only_after_the_render_thread_has_exited() {
            let stop = Arc::new(AtomicBool::new(false));
            let wake_event = Arc::new(OwnedEvent::create().unwrap());
            let (worker_lifetime, finished) = mpsc::channel();
            let exited = Arc::new(AtomicBool::new(false));
            let thread = std::thread::spawn({
                let stop = Arc::clone(&stop);
                let wake_event = Arc::clone(&wake_event);
                let exited = Arc::clone(&exited);
                move || {
                    // Outlives the lifetime sender, as the real worker's render callbacks do.
                    let _teardown = OnDrop(Some(move || {
                        std::thread::sleep(Duration::from_millis(100));
                        exited.store(true, Ordering::Release);
                    }));
                    let _worker_lifetime = worker_lifetime;
                    while !stop.load(Ordering::Acquire) {
                        let _ = unsafe { WaitForSingleObject(wake_event.raw(), 100) };
                    }
                }
            });
            let mut handle = ExclusiveHandleInner {
                stop,
                wake_event,
                thread: Some(thread),
                finished,
            };

            handle.stop();
            assert!(
                exited.load(Ordering::Acquire),
                "stop returned while the render thread was still tearing down"
            );
        }

        #[test]
        fn stop_gives_up_on_a_render_thread_stuck_in_the_driver() {
            let (worker_lifetime, finished) = mpsc::channel();
            let (unstick, stuck) = mpsc::channel::<()>();
            let thread = std::thread::spawn(move || {
                let _worker_lifetime = worker_lifetime;
                let _ = stuck.recv();
            });
            let mut handle = ExclusiveHandleInner {
                stop: Arc::new(AtomicBool::new(false)),
                wake_event: Arc::new(OwnedEvent::create().unwrap()),
                thread: Some(thread),
                finished,
            };

            let (stopped, stop_returned) = mpsc::channel();
            let stopper = std::thread::spawn(move || {
                handle.stop();
                let _ = stopped.send(());
            });
            let waited = stop_returned.recv_timeout(DRIVER_TIMEOUT * 3);
            let _ = unstick.send(());
            assert!(waited.is_ok(), "stop blocked on a hung driver");
            stopper.join().unwrap();
        }

        #[test]
        fn f32_exclusive_sanitizes_non_finite_and_clamps() {
            let input = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1.5, -2.0, 0.25];
            let mut out = [0.0_f32; 6];
            let mut rng = 1_u64;
            unsafe {
                write_exclusive_samples(
                    out.as_mut_ptr() as *mut u8,
                    &input,
                    ExclusiveFormat::F32,
                    &mut rng,
                );
            }
            assert_eq!(out, [0.0, 0.0, 0.0, 1.0, -1.0, 0.25]);
            assert!(out.iter().all(|s| s.is_finite()));
        }

        #[test]
        fn i24_exclusive_is_left_justified_with_tpdf_dither() {
            let input = [0.0_f32, 1.0, -1.0, f32::NAN];
            let mut out = [0_i32; 4];
            let mut rng = 42_u64;
            unsafe {
                write_exclusive_samples(
                    out.as_mut_ptr() as *mut u8,
                    &input,
                    ExclusiveFormat::I24InI32,
                    &mut rng,
                );
            }
            // Low 8 bits are always zero (24-bit left-justified in i32).
            assert!(out.iter().all(|&v| (v & 0xFF) == 0));
            // Silence stays within +-1 LSB of 24-bit range.
            assert!((-1..=1).contains(&(out[0] >> 8)));
            // Full scale remains bounded inside signed 24-bit range.
            assert!((out[1] >> 8) >= 8_388_606 && (out[1] >> 8) <= 8_388_607);
            assert!((out[2] >> 8) >= -8_388_608 && (out[2] >> 8) <= -8_388_606);
            assert!((-1..=1).contains(&(out[3] >> 8)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tpdf_dither_bounds_zero_mean_and_seed_recovery() {
        let mut rng = 0_u64; // Must recover from zero state instead of getting stuck at 0.
        let mut sum = 0.0_f64;
        let mut saw_positive = false;
        let mut saw_negative = false;
        let n = 20_000;
        for _ in 0..n {
            let d = next_tpdf_lsb(&mut rng);
            assert!(
                d.is_finite() && d > -1.0 && d < 1.0,
                "TPDF sample out of (-1, 1): {d}"
            );
            if d > 0.1 {
                saw_positive = true;
            }
            if d < -0.1 {
                saw_negative = true;
            }
            sum += d;
        }
        assert!(
            saw_positive && saw_negative,
            "TPDF RNG did not produce bipolar values"
        );
        let mean = sum / n as f64;
        assert!(mean.abs() < 0.02, "TPDF mean drifted from 0: {mean}");
    }

    #[test]
    fn integer_pcm_quantizers_dither_while_float_path_stays_undithered() {
        let mut rng = 0x1234_5678_9ABC_DEF0_u64;
        let mut i16_nonzero = 0;
        let mut i24_nonzero = 0;
        for _ in 0..2_000 {
            let s16 = quantize_i16_tpdf(0.0, &mut rng);
            assert!(
                (-1..=1).contains(&s16),
                "16-bit silence dither exceeded +-1 LSB: {s16}"
            );
            if s16 != 0 {
                i16_nonzero += 1;
            }
            let s24 = quantize_i24_tpdf(0.0, &mut rng);
            assert!(
                (-1..=1).contains(&s24),
                "24-bit silence dither exceeded +-1 LSB: {s24}"
            );
            if s24 != 0 {
                i24_nonzero += 1;
            }
            let u16s = quantize_u16_tpdf(0.0, &mut rng);
            assert!(
                (32_767..=32_769).contains(&u16s),
                "u16 center dither out of bounds: {u16s}"
            );
            let s32 = quantize_i32_tpdf(0.0, &mut rng);
            assert!(
                (-1..=1).contains(&s32),
                "32-bit silence dither exceeded +-1 LSB: {s32}"
            );
        }
        assert!(
            i16_nonzero > 100 && i24_nonzero > 100,
            "TPDF dither must stay active on silence"
        );

        // Extreme / non-finite values clamp safely.
        assert_eq!(quantize_i16_tpdf(2.0, &mut rng), i16::MAX);
        assert!(quantize_i16_tpdf(-2.0, &mut rng) <= -32_766);
        assert!((-1..=1).contains(&quantize_i16_tpdf(f32::NAN, &mut rng)));
        assert_eq!(quantize_i24_tpdf(2.0, &mut rng), 8_388_607);

        // Float path stays completely un-dithered and bit-exact on finite inputs.
        for &v in &[0.0_f32, 0.123_456_7, -0.875, 1.0, -1.0] {
            assert_eq!(sanitize_unit_f32(v).to_bits(), v.to_bits());
        }
        assert_eq!(sanitize_unit_f32(f32::NAN), 0.0);
        assert_eq!(sanitize_unit_f32(f32::INFINITY), 0.0);
        assert_eq!(sanitize_unit_f32(1.5), 1.0);
        assert_eq!(sanitize_unit_f32(-1.5), -1.0);
        assert_eq!(ExclusiveFormat::F32.bit_depth(), 32);
        assert_eq!(ExclusiveFormat::I24InI32.bit_depth(), 24);
        assert_eq!(ExclusiveFormat::I16.bit_depth(), 16);
    }
}
