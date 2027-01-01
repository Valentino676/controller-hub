//! Read-only observation of OS-visible XInput user slots.
//! A changing slot proves that the Windows XInput API exposes changing state,
//! not that the slot belongs to Controller Hub or that a game consumes it.
use super::input_environment::VirtualDeviceObservation;
use std::ffi::c_void;
use std::time::Duration;

const XINPUT_USER_COUNT: u32 = 4;
const ERROR_DEVICE_NOT_CONNECTED: u32 = 1167;
const SAMPLE_COUNT: usize = 8;
const SAMPLE_INTERVAL: Duration = Duration::from_millis(25);
const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct XInputGamepad {
    buttons: u16,
    left_trigger: u8,
    right_trigger: u8,
    thumb_lx: i16,
    thumb_ly: i16,
    thumb_rx: i16,
    thumb_ry: i16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct XInputState {
    packet_number: u32,
    gamepad: XInputGamepad,
}

type XInputGetState = unsafe extern "system" fn(u32, *mut XInputState) -> u32;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    fn FreeLibrary(module: *mut c_void) -> i32;
}

struct XInputLibrary(*mut c_void);

impl Drop for XInputLibrary {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { FreeLibrary(self.0); }
        }
    }
}

fn load_xinput_get_state() -> Result<(XInputLibrary, XInputGetState), String> {
    let mut last_error = String::new();
    for library in ["xinput1_4.dll", "xinput1_3.dll"] {
        let wide = library.encode_utf16().chain(std::iter::once(0)).collect::<Vec<_>>();
        let handle = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if handle.is_null() {
            last_error = std::io::Error::last_os_error().to_string();
            continue;
        }
        let symbol = unsafe { GetProcAddress(handle, b"XInputGetState\0".as_ptr()) };
        if symbol.is_null() {
            last_error = std::io::Error::last_os_error().to_string();
            unsafe { FreeLibrary(handle); }
            continue;
        }
        let function = unsafe { std::mem::transmute::<*mut c_void, XInputGetState>(symbol) };
        return Ok((XInputLibrary(handle), function));
    }
    Err(if last_error.is_empty() { "XInput-DLL oder XInputGetState nicht verfügbar.".into() } else { last_error })
}

fn packet_changed(previous: u32, current: u32) -> bool {
    previous != current
}

pub fn observe_xinput_slots() -> Result<Vec<VirtualDeviceObservation>, String> {
    let (_library, get_state) = load_xinput_get_state()?;
    let mut observations = Vec::new();

    for user_index in 0..XINPUT_USER_COUNT {
        let mut initial = XInputState::default();
        let initial_result = unsafe { get_state(user_index, &mut initial) };
        if initial_result == ERROR_DEVICE_NOT_CONNECTED {
            continue;
        }
        if initial_result != 0 {
            continue;
        }

        let mut previous_packet = initial.packet_number;
        let mut packet_changes = 0u32;
        let mut disconnected_during_sample = false;
        for _ in 0..SAMPLE_COUNT {
            std::thread::sleep(SAMPLE_INTERVAL);
            let mut current = XInputState::default();
            let result = unsafe { get_state(user_index, &mut current) };
            if result == ERROR_DEVICE_NOT_CONNECTED {
                disconnected_during_sample = true;
                break;
            }
            if result != 0 {
                continue;
            }
            if packet_changed(previous_packet, current.packet_number) {
                packet_changes = packet_changes.saturating_add(1);
            }
            previous_packet = current.packet_number;
        }

        let evidence = if disconnected_during_sample {
            "XInput-Slot war zu Beginn sichtbar, wurde während der Stichprobe aber getrennt.".to_string()
        } else if packet_changes > 0 {
            format!("XInput-Slot war verbunden; {packet_changes} Paketnummernänderung(en) während der Stichprobe beobachtet.")
        } else {
            "XInput-Slot war verbunden; während der Stichprobe wurde keine Zustandsänderung beobachtet.".into()
        };
        let confidence = if disconnected_during_sample {
            "Kurzzeitige OS-Sichtbarkeit; keine stabile Gerätezuordnung.".into()
        } else if packet_changes > 0 {
            "Ändernde Zustände sind über die Windows-XInput-API sichtbar; Slot kann physisch oder virtuell sein und ist keinem Spiel zugeordnet.".into()
        } else {
            "OS-Sichtbarkeit bestätigt; ohne Zustandsänderung ist keine Eingabeübertragung nachgewiesen.".into()
        };
        observations.push(VirtualDeviceObservation {
            name: format!("Windows XInput User Slot {user_index}"),
            evidence,
            confidence,
        });
    }

    Ok(observations)
}

#[cfg(test)]
mod tests {
    use super::packet_changed;

    #[test]
    fn xinput_packet_change_is_detected_without_persisting_controls() {
        assert!(packet_changed(10, 11));
        assert!(!packet_changed(10, 10));
    }
}
