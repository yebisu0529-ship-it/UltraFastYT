//! Physical identity of Windows output endpoints, read from device properties.
//!
//! A `true` answer can authorize an automatic output switch, so everything
//! Windows does not confirm is `false`. Device and container IDs identify the
//! user's hardware: their types have no `Debug`, and nothing here logs them.

use std::cell::OnceCell;

/// `GUID_NULL`, reported for a device node that belongs to no container.
const NO_CONTAINER: u128 = 0;
/// `{00000000-0000-0000-FFFF-FFFFFFFFFFFF}`, shared by every device built into
/// the computer.
const SYSTEM_CONTAINER: u128 = 0xffff_ffff_ffff_ffff;

/// Whether two cpal output device IDs name different endpoints of one physical
/// accessory, such as the stereo and hands-free outputs of a headset.
pub(crate) fn same_physical_device(a: &str, b: &str) -> bool {
    let endpoints = OnceCell::new();
    same_physical_device_by(a, b, |id| {
        endpoints
            .get_or_init(platform::Endpoints::open)
            .as_ref()?
            .container(id)
    })
}

/// Whether Windows enumerates the output behind this cpal device ID on a
/// Bluetooth bus.
pub(crate) fn is_bluetooth(id: &str) -> bool {
    is_bluetooth_by(id, |id| {
        platform::Endpoints::open().as_ref()?.enumerator(id)
    })
}

/// MMDevice endpoint ID taken from a cpal `wasapi:<id>` device ID.
#[derive(Clone, Copy)]
struct EndpointId<'a>(&'a str);

impl<'a> EndpointId<'a> {
    fn parse(device_id: &'a str) -> Option<Self> {
        let (host, id) = device_id.trim().split_once(':')?;
        let id = id.trim_start();
        // An embedded NUL would end the wide string early and name another endpoint.
        let usable =
            host.eq_ignore_ascii_case("wasapi") && !id.is_empty() && !id.contains(char::is_control);
        usable.then_some(Self(id))
    }
}

impl PartialEq for EndpointId<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.0.eq_ignore_ascii_case(other.0)
    }
}

/// Container ID that belongs to one accessory.
#[derive(Clone, Copy, PartialEq)]
struct ContainerId(u128);

impl ContainerId {
    fn specific(raw: u128) -> Option<Self> {
        (raw != NO_CONTAINER && raw != SYSTEM_CONTAINER).then_some(Self(raw))
    }
}

fn same_physical_device_by(
    a: &str,
    b: &str,
    container: impl Fn(EndpointId<'_>) -> Option<u128>,
) -> bool {
    let (Some(a), Some(b)) = (EndpointId::parse(a), EndpointId::parse(b)) else {
        return false;
    };
    if a == b {
        return false;
    }
    let specific = |id| container(id).and_then(ContainerId::specific);
    specific(a).is_some_and(|first| specific(b) == Some(first))
}

fn is_bluetooth_by(id: &str, enumerator: impl FnOnce(EndpointId<'_>) -> Option<String>) -> bool {
    EndpointId::parse(id)
        .and_then(enumerator)
        .is_some_and(|bus| is_bluetooth_enumerator(&bus))
}

/// The Windows Bluetooth stack enumerates its devices under `BTH*` buses:
/// `BTHENUM` for A2DP, `BTHHFENUM` for Hands-Free, `BTHLEDEVICE` for LE.
fn is_bluetooth_enumerator(bus: &str) -> bool {
    bus.get(..3)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("BTH"))
}

#[cfg(windows)]
mod platform {
    use windows::Win32::Devices::Properties::{
        DEVPKEY_Device_ContainerId, DEVPKEY_Device_EnumeratorName,
    };
    use windows::Win32::Foundation::{DEVPROPKEY, PROPERTYKEY, RPC_E_CHANGED_MODE};
    use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantClear};
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
        STGM_READ,
    };
    use windows::Win32::System::Variant::{VT_CLSID, VT_LPWSTR};
    use windows::core::HSTRING;

    use super::EndpointId;

    const CONTAINER_ID: PROPERTYKEY = property_key(DEVPKEY_Device_ContainerId);
    const ENUMERATOR_NAME: PROPERTYKEY = property_key(DEVPKEY_Device_EnumeratorName);

    /// The endpoint property store takes device property keys as `PROPERTYKEY`.
    const fn property_key(key: DEVPROPKEY) -> PROPERTYKEY {
        PROPERTYKEY {
            fmtid: key.fmtid,
            pid: key.pid,
        }
    }

    /// COM on the calling thread, which keeps the apartment it already had.
    struct Com {
        joined: bool,
    }

    impl Com {
        fn enter() -> Option<Self> {
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            // RPC_E_CHANGED_MODE: the thread already owns an STA, which serves as is.
            (hr.is_ok() || hr == RPC_E_CHANGED_MODE).then_some(Self { joined: hr.is_ok() })
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            if self.joined {
                unsafe { CoUninitialize() };
            }
        }
    }

    pub(super) struct Endpoints {
        enumerator: IMMDeviceEnumerator,
        // Fields drop in order: the enumerator must be released before COM is left.
        _com: Com,
    }

    impl Endpoints {
        pub(super) fn open() -> Option<Self> {
            let com = Com::enter()?;
            let enumerator =
                unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok()?;
            Some(Self {
                enumerator,
                _com: com,
            })
        }

        pub(super) fn container(&self, id: EndpointId<'_>) -> Option<u128> {
            self.property(id, &CONTAINER_ID)?.guid()
        }

        pub(super) fn enumerator(&self, id: EndpointId<'_>) -> Option<String> {
            self.property(id, &ENUMERATOR_NAME)?.string()
        }

        fn property(&self, id: EndpointId<'_>, key: &PROPERTYKEY) -> Option<Property> {
            unsafe {
                let device = self.enumerator.GetDevice(&HSTRING::from(id.0)).ok()?;
                let store = device.OpenPropertyStore(STGM_READ).ok()?;
                store.GetValue(key).ok().map(Property)
            }
        }
    }

    struct Property(PROPVARIANT);

    impl Property {
        fn guid(&self) -> Option<u128> {
            // SAFETY: every variant carries its type tag, and VT_CLSID makes `puuid`
            // the active member, pointing at a GUID the variant owns.
            unsafe {
                let value = &self.0.Anonymous.Anonymous;
                if value.vt != VT_CLSID {
                    return None;
                }
                value.Anonymous.puuid.as_ref().map(|guid| guid.to_u128())
            }
        }

        fn string(&self) -> Option<String> {
            // SAFETY: VT_LPWSTR makes `pwszVal` the active member, pointing at a
            // NUL-terminated string the variant owns.
            unsafe {
                let value = &self.0.Anonymous.Anonymous;
                if value.vt != VT_LPWSTR || value.Anonymous.pwszVal.is_null() {
                    return None;
                }
                value.Anonymous.pwszVal.to_string().ok()
            }
        }
    }

    impl Drop for Property {
        fn drop(&mut self) {
            let _ = unsafe { PropVariantClear(&mut self.0) };
        }
    }

    #[cfg(test)]
    mod tests {
        use windows::Win32::System::Com::CoTaskMemAlloc;
        use windows::Win32::System::Variant::VARENUM;
        use windows::core::{GUID, PWSTR};

        use super::*;

        /// As raw bytes, this GUID is also the NUL-terminated wide string "BTHENUM",
        /// so a read that ignored the type tag would still find a value.
        const BTHENUM_BYTES: u128 = 0x0054_0042_0048_0045_4e00_5500_4d00_0000;

        fn variant(vt: VARENUM) -> PROPVARIANT {
            let mut value = PROPVARIANT::default();
            unsafe { (*value.Anonymous.Anonymous).vt = vt };
            value
        }

        /// A copy that `PropVariantClear` can free.
        fn com_owned<T: Copy>(payload: &[T]) -> *mut T {
            unsafe {
                let copy = CoTaskMemAlloc(size_of_val(payload)).cast::<T>();
                copy.copy_from_nonoverlapping(payload.as_ptr(), payload.len());
                copy
            }
        }

        fn clsid(guid: u128) -> Property {
            let mut value = variant(VT_CLSID);
            let payload = com_owned(&[GUID::from_u128(guid)]);
            unsafe { (*value.Anonymous.Anonymous).Anonymous.puuid = payload };
            Property(value)
        }

        fn lpwstr(text: &str) -> Property {
            let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
            let mut value = variant(VT_LPWSTR);
            let payload = PWSTR(com_owned(&wide));
            unsafe { (*value.Anonymous.Anonymous).Anonymous.pwszVal = payload };
            Property(value)
        }

        #[test]
        fn a_variant_is_read_only_as_its_own_type() {
            let container = clsid(BTHENUM_BYTES);
            assert_eq!(container.guid(), Some(BTHENUM_BYTES));
            assert_eq!(container.string(), None);

            let bus = lpwstr("BTHENUM");
            assert_eq!(bus.string().as_deref(), Some("BTHENUM"));
            assert_eq!(bus.guid(), None);
        }

        #[test]
        fn a_variant_without_a_payload_has_no_value() {
            for vt in [VARENUM::default(), VT_CLSID, VT_LPWSTR] {
                let property = Property(variant(vt));
                assert_eq!(property.guid(), None);
                assert_eq!(property.string(), None);
            }
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::EndpointId;

    /// No endpoint properties exist off Windows, so none can be opened.
    pub(super) enum Endpoints {}

    impl Endpoints {
        pub(super) fn open() -> Option<Self> {
            None
        }

        pub(super) fn container(&self, _: EndpointId<'_>) -> Option<u128> {
            match *self {}
        }

        pub(super) fn enumerator(&self, _: EndpointId<'_>) -> Option<String> {
            match *self {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    const ENDPOINT: &str = "{0.0.0.00000000}.{6d1f0c2e-5a3b-4c8d-9e7f-1a2b3c4d5e6f}";
    const STEREO: &str = "wasapi:{0.0.0.00000000}.{6d1f0c2e-5a3b-4c8d-9e7f-1a2b3c4d5e6f}";
    const HANDS_FREE: &str = "wasapi:{0.0.0.00000000}.{0b9e8d7c-6f5a-4e3d-8c2b-1a0f9e8d7c6b}";
    const SPEAKERS: &str = "wasapi:{0.0.0.00000000}.{3c4d5e6f-7a8b-4c9d-a0e1-f2a3b4c5d6e7}";
    const HEADSET: u128 = 0x1234_5678_9abc_def0_1234_5678_9abc_def0;
    const DOCK: u128 = HEADSET + 1;

    fn bare(device_id: &str) -> Option<&str> {
        EndpointId::parse(device_id).map(|id| id.0)
    }

    fn same(containers: &[(&str, u128)], a: &str, b: &str) -> bool {
        same_physical_device_by(a, b, |id| {
            let known = |row: &&(&str, u128)| bare(row.0) == Some(id.0);
            containers.iter().find(known).map(|row| row.1)
        })
    }

    fn bluetooth(bus: &str) -> bool {
        is_bluetooth_by(STEREO, |_| Some(bus.to_string()))
    }

    #[test]
    fn only_cpal_wasapi_ids_name_an_endpoint() {
        assert_eq!(bare(STEREO), Some(ENDPOINT));
        assert_eq!(bare(&format!("  WASAPI: {ENDPOINT}\r\n")), Some(ENDPOINT));

        let other_host = format!("wasapi2:{ENDPOINT}");
        let spaced_host = format!("wasapi :{ENDPOINT}");
        let truncating = format!("{STEREO}\0junk");
        for other in [
            "",
            "   ",
            "wasapi:",
            "wasapi:   ",
            ENDPOINT,
            "Headphones (WH-1000XM5 Stereo)",
            "asio:Focusrite USB ASIO",
            "alsa:hw:0,0",
            "jack:system",
            other_host.as_str(),
            spaced_host.as_str(),
            truncating.as_str(),
        ] {
            assert!(bare(other).is_none(), "{other:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn cpal_writes_wasapi_ids_in_the_parsed_form() {
        let id = cpal::DeviceId::new(cpal::HostId::Wasapi, ENDPOINT).to_string();
        assert_eq!(id, STEREO);
        assert_eq!(bare(&id), Some(ENDPOINT));
    }

    #[test]
    fn only_a_specific_container_identifies_a_device() {
        assert!(ContainerId::specific(HEADSET).is_some());
        assert!(ContainerId::specific(NO_CONTAINER).is_none());
        assert!(ContainerId::specific(SYSTEM_CONTAINER).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn reserved_containers_match_the_windows_guids() {
        let raw = |guid: &str| windows::core::GUID::try_from(guid).unwrap().to_u128();
        let none = raw("00000000-0000-0000-0000-000000000000");
        let system = raw("00000000-0000-0000-FFFF-FFFFFFFFFFFF");
        assert_eq!(none, NO_CONTAINER);
        assert_eq!(system, SYSTEM_CONTAINER);
    }

    #[test]
    fn two_endpoints_of_one_accessory_are_the_same_device() {
        let devices = [(STEREO, HEADSET), (HANDS_FREE, HEADSET), (SPEAKERS, DOCK)];
        assert!(same(&devices, STEREO, HANDS_FREE));
        assert!(same(&devices, HANDS_FREE, STEREO));
        assert!(!same(&devices, STEREO, SPEAKERS));
        assert!(!same(&devices, SPEAKERS, HANDS_FREE));
    }

    #[test]
    fn one_endpoint_is_never_its_own_sibling() {
        let upper = STEREO.to_ascii_uppercase();
        let padded = format!(" {STEREO} ");
        for alias in [STEREO, upper.as_str(), padded.as_str()] {
            assert!(!same_physical_device_by(STEREO, alias, |_| Some(HEADSET)));
            assert!(!same_physical_device_by(alias, STEREO, |_| Some(HEADSET)));
        }
    }

    #[test]
    fn a_shared_reserved_or_missing_container_proves_nothing() {
        for shared in [NO_CONTAINER, SYSTEM_CONTAINER] {
            let devices = [(STEREO, shared), (HANDS_FREE, shared)];
            assert!(!same(&devices, STEREO, HANDS_FREE));
        }
        let devices = [(STEREO, HEADSET)];
        assert!(!same(&devices, STEREO, HANDS_FREE));
        assert!(!same(&devices, HANDS_FREE, STEREO));
        assert!(!same(&[], STEREO, HANDS_FREE));
    }

    #[test]
    fn other_hosts_are_rejected_before_any_lookup() {
        let lookups = Cell::new(0);
        let container = |_: EndpointId<'_>| {
            lookups.set(lookups.get() + 1);
            Some(HEADSET)
        };
        let asio = STEREO.replace("wasapi:", "asio:");
        for other in [asio.as_str(), ENDPOINT, "Headphones (Stereo)", ""] {
            assert!(!same_physical_device_by(other, HANDS_FREE, container));
            assert!(!same_physical_device_by(HANDS_FREE, other, container));
            assert!(!is_bluetooth_by(other, |_| Some("BTHENUM".into())));
        }
        assert_eq!(lookups.get(), 0);
        assert!(same_physical_device_by(STEREO, HANDS_FREE, container));
    }

    #[test]
    fn bluetooth_is_read_from_the_enumerator_bus() {
        for bus in ["BTHENUM", "BTHHFENUM", "BTHLEDEVICE", "BTHLE", "bthenum"] {
            assert!(bluetooth(bus), "{bus}");
        }
        for bus in ["USB", "HDAUDIO", "SWD", "MMDEVAPI", "BT", "USBTH", ""] {
            assert!(!bluetooth(bus), "{bus}");
        }
        assert!(!is_bluetooth_by(STEREO, |_| None));
    }

    #[test]
    fn the_system_confirms_nothing_about_unknown_endpoints() {
        let asio = STEREO.replace("wasapi:", "asio:");
        for (a, b) in [
            ("", ""),
            (STEREO, ""),
            (STEREO, STEREO),
            (STEREO, asio.as_str()),
            (STEREO, HANDS_FREE),
        ] {
            assert!(!same_physical_device(a, b));
            assert!(!same_physical_device(b, a));
        }
        for id in ["", asio.as_str(), STEREO] {
            assert!(!is_bluetooth(id));
        }
    }

    #[cfg(windows)]
    mod live {
        use cpal::traits::{DeviceTrait, HostTrait};
        use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK};
        use windows::Win32::System::Com::{
            COINIT, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize,
        };

        use super::super::*;
        use super::{HANDS_FREE, STEREO};

        fn on_new_thread<T: Send + 'static>(test: impl FnOnce() -> T + Send + 'static) -> T {
            std::thread::spawn(test).join().unwrap()
        }

        fn enter(mode: COINIT) -> windows::core::HRESULT {
            unsafe { CoInitializeEx(None, mode) }
        }

        fn leave() {
            unsafe { CoUninitialize() };
        }

        fn opens() -> bool {
            platform::Endpoints::open().is_some()
        }

        fn query_unknown_endpoints() {
            assert!(!same_physical_device(STEREO, HANDS_FREE));
            assert!(!is_bluetooth(STEREO));
        }

        #[test]
        fn a_thread_without_com_is_left_without_com() {
            on_new_thread(|| {
                query_unknown_endpoints();
                assert_eq!(enter(COINIT_APARTMENTTHREADED), S_OK);
                leave();
            });
        }

        #[test]
        fn a_single_threaded_apartment_keeps_its_mode_and_count() {
            let reachable = on_new_thread(opens);
            on_new_thread(move || {
                assert_eq!(enter(COINIT_APARTMENTTHREADED), S_OK);
                query_unknown_endpoints();
                assert_eq!(opens(), reachable);
                assert_eq!(enter(COINIT_MULTITHREADED), RPC_E_CHANGED_MODE);
                leave();
                assert_eq!(enter(COINIT_MULTITHREADED), S_OK);
                leave();
            });
        }

        #[test]
        fn a_multithreaded_apartment_keeps_its_count() {
            let reachable = on_new_thread(opens);
            on_new_thread(move || {
                assert_eq!(enter(COINIT_MULTITHREADED), S_OK);
                query_unknown_endpoints();
                assert_eq!(opens(), reachable);
                assert_eq!(enter(COINIT_MULTITHREADED), S_FALSE);
                leave();
                leave();
                assert_eq!(enter(COINIT_APARTMENTTHREADED), S_OK);
                leave();
            });
        }

        #[test]
        fn installed_outputs_are_symmetric_and_never_their_own_sibling() {
            let ids: Vec<String> = cpal::default_host()
                .output_devices()
                .map(|devices| {
                    devices
                        .filter_map(|device| Some(device.id().ok()?.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            for a in &ids {
                assert!(EndpointId::parse(a).is_some());
                assert!(!same_physical_device(a, a));
                let _ = is_bluetooth(a);
                for b in &ids {
                    assert_eq!(same_physical_device(a, b), same_physical_device(b, a));
                }
            }
        }
    }
}
