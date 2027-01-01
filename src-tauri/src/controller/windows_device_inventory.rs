//! Read-only Windows inventory for known virtual gamepad evidence.
use super::input_environment::VirtualDeviceObservation;
use std::ffi::c_void;

const MAX_RAW_INPUT_DEVICES: usize = 8192;
const RAW_INPUT_DEVICE_INFO: u32 = 0x2000_000B;
const RAW_INPUT_TYPE_HID: u32 = 2;
const VALVE_VIRTUAL_GAMEPAD_VID: u32 = 0x28DE;
const VALVE_VIRTUAL_GAMEPAD_PID: u32 = 0x11FF;
const HID_USAGE_PAGE_GENERIC_DESKTOP: u16 = 0x01;
const HID_USAGE_JOYSTICK: u16 = 0x04;
const HID_USAGE_GAMEPAD: u16 = 0x05;

#[repr(C)]
#[derive(Clone, Copy)]
struct RawInputDeviceList {
    device: *mut c_void,
    device_type: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RawInputHidInfo {
    vendor_id: u32,
    product_id: u32,
    version_number: u32,
    usage_page: u16,
    usage: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
union RawInputDeviceInfoData {
    hid: RawInputHidInfo,
    padding: [u64; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RawInputDeviceInfo {
    size: u32,
    device_type: u32,
    data: RawInputDeviceInfoData,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[repr(C)]
struct DeviceInfoData {
    size: u32,
    class_guid: Guid,
    dev_inst: u32,
    reserved: usize,
}

#[link(name = "user32")]
extern "system" {
    fn GetRawInputDeviceList(
        devices: *mut RawInputDeviceList,
        device_count: *mut u32,
        device_list_size: u32,
    ) -> u32;
    fn GetRawInputDeviceInfoW(
        device: *mut c_void,
        command: u32,
        data: *mut c_void,
        data_size: *mut u32,
    ) -> u32;
}

#[link(name = "setupapi")]
extern "system" {
    fn SetupDiGetClassDevsW(
        class_guid: *const Guid,
        enumerator: *const u16,
        parent: *mut c_void,
        flags: u32,
    ) -> *mut c_void;
    fn SetupDiEnumDeviceInfo(
        device_info_set: *mut c_void,
        member_index: u32,
        device_info_data: *mut DeviceInfoData,
    ) -> i32;
    fn SetupDiGetDeviceRegistryPropertyW(
        device_info_set: *mut c_void,
        device_info_data: *mut DeviceInfoData,
        property: u32,
        property_reg_data_type: *mut u32,
        property_buffer: *mut u8,
        property_buffer_size: u32,
        required_size: *mut u32,
    ) -> i32;
    fn SetupDiDestroyDeviceInfoList(device_info_set: *mut c_void) -> i32;
}

fn is_hid_game_controller(info: &RawInputHidInfo) -> bool {
    info.usage_page == HID_USAGE_PAGE_GENERIC_DESKTOP
        && (info.usage == HID_USAGE_JOYSTICK || info.usage == HID_USAGE_GAMEPAD)
}

fn raw_input_steam_virtual_gamepad() -> Result<Vec<VirtualDeviceObservation>, String> {
    let mut count = 0u32;
    let first = unsafe {
        GetRawInputDeviceList(
            std::ptr::null_mut(),
            &mut count,
            std::mem::size_of::<RawInputDeviceList>() as u32,
        )
    };
    if first == u32::MAX {
        return Err(std::io::Error::last_os_error().to_string());
    }
    if count as usize > MAX_RAW_INPUT_DEVICES {
        return Err(format!("Raw-Input-Geräteliste überschreitet das Limit ({count})."));
    }
    if count == 0 {
        return Ok(Vec::new());
    }

    let mut devices = vec![RawInputDeviceList { device: std::ptr::null_mut(), device_type: 0 }; count as usize];
    let mut capacity = count;
    let read = unsafe {
        GetRawInputDeviceList(
            devices.as_mut_ptr(),
            &mut capacity,
            std::mem::size_of::<RawInputDeviceList>() as u32,
        )
    };
    if read == u32::MAX {
        return Err(std::io::Error::last_os_error().to_string());
    }
    devices.truncate(read as usize);

    let mut found = false;
    let mut game_controller_count = 0usize;
    for device in devices.iter().filter(|device| device.device_type == RAW_INPUT_TYPE_HID) {
        let mut info = RawInputDeviceInfo {
            size: std::mem::size_of::<RawInputDeviceInfo>() as u32,
            device_type: 0,
            data: RawInputDeviceInfoData { padding: [0; 3] },
        };
        let mut info_size = std::mem::size_of::<RawInputDeviceInfo>() as u32;
        let result = unsafe {
            GetRawInputDeviceInfoW(
                device.device,
                RAW_INPUT_DEVICE_INFO,
                &mut info as *mut _ as *mut c_void,
                &mut info_size,
            )
        };
        if result == u32::MAX {
            let error = std::io::Error::last_os_error();
            // Device removal between list and detail query is a normal hotplug race.
            if error.raw_os_error() == Some(6) {
                continue;
            }
            return Err(format!("Raw-Input-Geräteinformationen konnten nicht gelesen werden: {error}"));
        }
        let hid = unsafe { info.data.hid };
        if is_hid_game_controller(&hid) {
            game_controller_count = game_controller_count.saturating_add(1);
        }
        if hid.vendor_id == VALVE_VIRTUAL_GAMEPAD_VID && hid.product_id == VALVE_VIRTUAL_GAMEPAD_PID {
            found = true;
        }
    }

    let mut observations = Vec::new();
    if found {
        observations.push(VirtualDeviceObservation {
            name: "Steam Virtual Gamepad".into(),
            evidence: "Virtuelles Steam-Gamepad in der Windows-Raw-Input-Geräteliste vorhanden.".into(),
            confidence: "Gerätefund bestätigt; Spielzuordnung unbekannt.".into(),
        });
    }
    if game_controller_count > 0 {
        observations.push(VirtualDeviceObservation {
            name: "HID-Gamecontroller (nicht klassifiziert)".into(),
            evidence: format!("{game_controller_count} HID-Gerät(e) mit Generic-Desktop-Joystick/Gamepad-Usage sichtbar."),
            confidence: "Gerätepräsenz bestätigt; physisch/virtuell und aktive Eingabe nicht unterscheidbar.".into(),
        });
    }
    Ok(observations)
}

fn classify_virtual_bus(service: &str, hardware_ids: &str, friendly_name: &str) -> Option<VirtualDeviceObservation> {
    if service.contains("vigembus") || hardware_ids.contains("root\\vigembus") {
        Some(VirtualDeviceObservation {
            name: if friendly_name.is_empty() { "ViGEm virtual gamepad bus".into() } else { friendly_name.into() },
            evidence: "ViGEmBus-Geräteinstanz ist in Windows als vorhanden gelistet.".into(),
            confidence: "Bus-Präsenz bestätigt; aktive virtuelle Controllerinstanz nicht bestätigt.".into(),
        })
    } else if service.contains("rewasd") || hardware_ids.contains("root\\rewasd") {
        Some(VirtualDeviceObservation {
            name: if friendly_name.is_empty() { "reWASD virtual device bus".into() } else { friendly_name.into() },
            evidence: "reWASD-Geräteinstanz ist in Windows als vorhanden gelistet.".into(),
            confidence: "Geräte-/Bus-Präsenz bestätigt; aktive virtuelle Controllerinstanz nicht bestätigt.".into(),
        })
    } else if service.contains("scpvbus") || hardware_ids.contains("root\\scpvbus") {
        Some(VirtualDeviceObservation {
            name: if friendly_name.is_empty() { "SCP Virtual Bus".into() } else { friendly_name.into() },
            evidence: "SCP Virtual Bus-Geräteinstanz ist in Windows als vorhanden gelistet.".into(),
            confidence: "Bus-Präsenz bestätigt; aktive virtuelle Controllerinstanz nicht bestätigt.".into(),
        })
    } else if service == "vjoy" || hardware_ids.contains("root\\vjoy") {
        Some(VirtualDeviceObservation {
            name: if friendly_name.is_empty() { "vJoy virtual joystick".into() } else { friendly_name.into() },
            evidence: "vJoy-Geräteinstanz ist in Windows als vorhanden gelistet.".into(),
            confidence: "Virtuelle Joystick-Gerätepräsenz bestätigt; Spielzuordnung und aktive Reports unbekannt.".into(),
        })
    } else {
        None
    }
}

fn setupapi_virtual_bus_observations() -> Result<Vec<VirtualDeviceObservation>, String> {
    const DIGCF_PRESENT: u32 = 0x0000_0002;
    const DIGCF_ALLCLASSES: u32 = 0x0000_0004;
    const SPDRP_HARDWAREID: u32 = 0x0000_0001;
    const SPDRP_SERVICE: u32 = 0x0000_0004;
    const SPDRP_FRIENDLYNAME: u32 = 0x0000_000C;
    const ERROR_NO_MORE_ITEMS: i32 = 259;
    const MAX_DEVICE_COUNT: u32 = 16_384;

    let set = unsafe {
        SetupDiGetClassDevsW(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), DIGCF_PRESENT | DIGCF_ALLCLASSES)
    };
    if set as isize == -1 {
        return Err(std::io::Error::last_os_error().to_string());
    }

    let mut observations = Vec::new();
    let mut complete = false;
    for index in 0..MAX_DEVICE_COUNT {
        let mut data = DeviceInfoData {
            size: std::mem::size_of::<DeviceInfoData>() as u32,
            class_guid: Guid::default(),
            dev_inst: 0,
            reserved: 0,
        };
        let ok = unsafe { SetupDiEnumDeviceInfo(set, index, &mut data) };
        if ok == 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_NO_MORE_ITEMS) {
                complete = true;
                break;
            }
            unsafe { SetupDiDestroyDeviceInfoList(set); }
            return Err(format!("Windows-Geräteinventar konnte nicht vollständig gelesen werden: {error}"));
        }

        let service = device_property_strings(set, &mut data, SPDRP_SERVICE)
            .map_err(|error| format!("Gerätedienst für Instanz {index} konnte nicht gelesen werden: {error}"))?
            .join(" ")
            .to_ascii_lowercase();
        let hardware_ids = device_property_strings(set, &mut data, SPDRP_HARDWAREID)
            .map_err(|error| format!("Hardware-IDs für Instanz {index} konnten nicht gelesen werden: {error}"))?
            .join(" ")
            .to_ascii_lowercase();
        let friendly_name = device_property_strings(set, &mut data, SPDRP_FRIENDLYNAME)
            .map_err(|error| format!("Gerätename für Instanz {index} konnte nicht gelesen werden: {error}"))?
            .join(" ");

        let observation = classify_virtual_bus(&service, &hardware_ids, &friendly_name);
        if let Some(item) = observation {
            observations.push(item);
        }
    }
    unsafe { SetupDiDestroyDeviceInfoList(set); }
    if !complete {
        return Err("Windows-Geräteinventar hat das Sicherheitslimit erreicht.".into());
    }
    match super::windows_xinput_observer::observe_xinput_slots() {
        Ok(slots) => observations.extend(slots),
        Err(error) => observations.push(VirtualDeviceObservation {
            name: "XInput-API-Prüfung".into(),
            evidence: format!("Windows-XInput-Zustand konnte nicht abgefragt werden: {error}"),
            confidence: "Keine Aussage über virtuelle Geräte oder Spieleingabe möglich.".into(),
        }),
    }
    observations.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
    observations.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name) && a.evidence == b.evidence);
    Ok(observations)
}

fn device_property_strings(
    set: *mut c_void,
    data: &mut DeviceInfoData,
    property: u32,
) -> Result<Vec<String>, String> {
    const ERROR_INVALID_DATA: i32 = 13;
    const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
    const MAX_PROPERTY_BYTES: usize = 64 * 1024;

    let mut buffer = vec![0u16; 4096];
    let mut required = 0u32;
    let mut reg_type = 0u32;
    let mut ok = unsafe {
        SetupDiGetDeviceRegistryPropertyW(
            set,
            data,
            property,
            &mut reg_type,
            buffer.as_mut_ptr() as *mut u8,
            (buffer.len() * std::mem::size_of::<u16>()) as u32,
            &mut required,
        )
    };

    if ok == 0 {
        let error = std::io::Error::last_os_error();
        // Missing optional registry properties are normal for many PnP nodes.
        if error.raw_os_error() == Some(ERROR_INVALID_DATA) {
            return Ok(Vec::new());
        }
        if error.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER) {
            return Err(error.to_string());
        }
        let required_bytes = required as usize;
        if required_bytes == 0 || required_bytes > MAX_PROPERTY_BYTES {
            return Err(format!("Geräteigenschaft überschreitet das Größenlimit ({required_bytes} Bytes)."));
        }
        buffer.resize((required_bytes + 1) / 2, 0);
        required = 0;
        reg_type = 0;
        ok = unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                set,
                data,
                property,
                &mut reg_type,
                buffer.as_mut_ptr() as *mut u8,
                (buffer.len() * std::mem::size_of::<u16>()) as u32,
                &mut required,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
    }

    if required as usize > buffer.len() * std::mem::size_of::<u16>() {
        return Err("Windows lieferte eine inkonsistente Geräteigenschaftsgröße.".into());
    }
    if reg_type != 1 && reg_type != 7 {
        return Err(format!("Unerwarteter Registry-Datentyp {reg_type} für Geräteigenschaft."));
    }

    let units = (required as usize / std::mem::size_of::<u16>()).min(buffer.len());
    let mut values = Vec::new();
    let mut start = 0usize;
    for index in 0..units {
        if buffer[index] == 0 {
            if index > start {
                values.push(String::from_utf16_lossy(&buffer[start..index]));
            } else if start == index {
                break;
            }
            start = index + 1;
        }
    }
    Ok(values)
}

pub fn scan_virtual_controller_devices() -> Result<Vec<VirtualDeviceObservation>, String> {
    let mut observations = raw_input_steam_virtual_gamepad()?;
    observations.extend(setupapi_virtual_bus_observations()?);
    observations.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
    observations.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name) && a.evidence == b.evidence);
    Ok(observations)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steam_virtual_gamepad_identifier_is_specific() {
        assert_eq!(VALVE_VIRTUAL_GAMEPAD_VID, 0x28DE);
        assert_eq!(VALVE_VIRTUAL_GAMEPAD_PID, 0x11FF);
        assert_ne!(VALVE_VIRTUAL_GAMEPAD_PID, 0x0000);
    }

    #[test]
    fn known_virtual_bus_services_are_classified_without_guessing_from_names() {
        assert!(classify_virtual_bus("vigembus", "", "").is_some());
        assert!(classify_virtual_bus("", "root\\rewasd\\device", "").is_some());
        assert!(classify_virtual_bus("scpvbus", "", "").is_some());
        assert!(classify_virtual_bus("", "root\\scpvbus", "").is_some());
        assert!(classify_virtual_bus("vjoy", "", "").is_some());
        assert!(classify_virtual_bus("", "root\\vjoy", "").is_some());
        assert!(classify_virtual_bus("hidusb", "usb\\vid_054c&pid_0ce6", "DualSense").is_none());
        assert!(classify_virtual_bus("steam", "", "Steam Client").is_none());
    }

    #[test]
    fn generic_desktop_joystick_and_gamepad_usages_are_detected_without_calling_them_virtual() {
        let joystick = RawInputHidInfo { vendor_id: 1, product_id: 2, version_number: 0, usage_page: 0x01, usage: 0x04 };
        let gamepad = RawInputHidInfo { usage: 0x05, ..joystick };
        let keyboard = RawInputHidInfo { usage: 0x06, ..joystick };
        assert!(is_hid_game_controller(&joystick));
        assert!(is_hid_game_controller(&gamepad));
        assert!(!is_hid_game_controller(&keyboard));
    }

    #[test]
    fn raw_input_struct_layout_matches_windows_pointer_alignment() {
        assert_eq!(std::mem::size_of::<RawInputDeviceList>(), if std::mem::size_of::<usize>() == 8 { 16 } else { 8 });
        assert!(std::mem::size_of::<RawInputDeviceInfo>() >= 32);
    }
}
