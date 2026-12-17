use super::model::{ConnectionType, ControllerInput, ControllerSnapshot, DetectedController};

/// Windows HID discovery, one-shot input sampling, and experimental USB output.
/// HID handles are opened per operation; this is not yet a persistent low-latency session.
pub struct ControllerService;

impl ControllerService {
    pub fn snapshot() -> ControllerSnapshot {
        match Self::devices() {
            Ok(devices) => {
                if let Some(device) = devices.first() {
                    ControllerSnapshot {
                        connected: true,
                        name: Some(device.name.clone()),
                        connection: Some(device.connection.clone()),
                        battery_percent: None,
                        charging: None,
                        capabilities: super::model::InputCapabilities {
                            buttons: false, sticks: false, triggers: false,
                            battery: false, rumble_output: false, adaptive_triggers: false,
                        },
                        backend_state: "hid_discovered_read_only".into(),
                    }
                } else {
                    ControllerSnapshot::unavailable("waiting_for_dualsense")
                }
            }
            Err(_) => ControllerSnapshot::unavailable("hid_enumeration_error"),
        }
    }

    pub fn devices() -> Result<Vec<DetectedController>, String> {
        #[cfg(target_os = "windows")]
        {
            let api = hidapi::HidApi::new().map_err(|error| error.to_string())?;
            let mut found = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for device in api.device_list() {
                if device.vendor_id() != 0x054c { continue; }
                let product_id = device.product_id();
                let model = match product_id {
                    0x0ce6 => "DualSense",
                    0x0df2 => "DualSense Edge",
                    _ => continue,
                };
                // Controller Hub's first supported release is USB-only.
                if !matches!(device.bus_type(), hidapi::BusType::Usb) { continue; }
                // Ignore auxiliary sensor/audio collections; only expose the actual gamepad.
                if device.usage_page() != 0x01 || device.usage() != 0x05 { continue; }
                let connection = ConnectionType::Usb;
                let transport = "USB";
                if !seen.insert((product_id, transport.to_string(), device.interface_number())) { continue; }
                let product_name = device.product_string().unwrap_or(model);
                found.push(DetectedController {
                    name: product_name.to_string(),
                    model: model.to_string(),
                    connection,
                    transport: transport.to_string(),
                    vendor_id: device.vendor_id(),
                    product_id,
                    interface_number: device.interface_number(),
                });
            }
            // Apply the default blue lightbar once when a supported USB controller appears.
            // Avoid reopening the HID device and resending the output report on every UI poll.
            static LAST_LED_DEVICE: std::sync::OnceLock<std::sync::Mutex<Option<(u16, i32)>>> =
                std::sync::OnceLock::new();
            let last_led_device = LAST_LED_DEVICE.get_or_init(|| std::sync::Mutex::new(None));
            if let Some(first) = found.first() {
                let key = (first.product_id, first.interface_number);
                let mut last = last_led_device.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if *last != Some(key) {
                    let _ = Self::write_feedback(super::output::UsbFeedback::default());
                    *last = Some(key);
                }
            } else {
                let mut last = last_led_device.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                *last = None;
            }

            Ok(found)
        }
        #[cfg(not(target_os = "windows"))]
        { Ok(Vec::new()) }
    }

    pub fn apply_trigger_preset(name: &str) -> Result<(), String> {
        #[cfg(target_os = "windows")]
        {
            let feedback = super::output::preset(name)?;
            Self::write_feedback(feedback)
        }
        #[cfg(not(target_os = "windows"))]
        { let _ = name; Err("DualSense-Ausgabe ist nur unter Windows verfügbar.".into()) }
    }

    pub fn test_rumble() -> Result<(), String> {
        #[cfg(target_os = "windows")]
        {
            let mut feedback = super::output::UsbFeedback::default();
            feedback.rumble_left = 150;
            feedback.rumble_right = 210;
            Self::write_feedback(feedback)?;
            std::thread::sleep(std::time::Duration::from_millis(350));
            feedback.rumble_left = 0;
            feedback.rumble_right = 0;
            Self::write_feedback(feedback)
        }
        #[cfg(not(target_os = "windows"))]
        { Err("DualSense-Ausgabe ist nur unter Windows verfügbar.".into()) }
    }

    #[cfg(target_os = "windows")]
    fn write_feedback(feedback: super::output::UsbFeedback) -> Result<(), String> {
        let api = hidapi::HidApi::new().map_err(|e| e.to_string())?;
        let info = api.device_list().find(|d| {
            d.vendor_id() == 0x054c
                && (d.product_id() == 0x0ce6 || d.product_id() == 0x0df2)
                && matches!(d.bus_type(), hidapi::BusType::Usb)
                && d.usage_page() == 0x01
                && d.usage() == 0x05
        }).ok_or_else(|| "Kein passendes DualSense-USB-Gamepad-HID-Interface gefunden.".to_string())?;
        let device = api.open_path(info.path()).map_err(|e| e.to_string())?;
        let report = super::output::build_usb_output_report(feedback);
        let written = device.write(&report).map_err(|e| e.to_string())?;
        if written != report.len() {
            return Err(format!("Unvollständiger HID-Ausgabereport: {written}/{} Bytes", report.len()));
        }
        Ok(())
    }

    pub fn read_input() -> Result<Option<ControllerInput>, String> {
        #[cfg(target_os = "windows")]
        {
            let api = hidapi::HidApi::new().map_err(|e| e.to_string())?;
            let info = match api.device_list()
                .find(|d| d.vendor_id() == 0x054c
                    && (d.product_id() == 0x0ce6 || d.product_id() == 0x0df2)
                    && matches!(d.bus_type(), hidapi::BusType::Usb)
                    && d.usage_page() == 0x01
                    && d.usage() == 0x05) {
                Some(info) => info,
                None => return Ok(None),
            };
            let bus = info.bus_type();
            let device = api.open_path(info.path()).map_err(|e| e.to_string())?;
            let mut buffer = [0u8; 128];
            let count = device.read_timeout(&mut buffer, 20).map_err(|e| e.to_string())?;
            if count == 0 { return Ok(None); }
            parse_input_report(&buffer[..count], bus)
                .map(Some)
                .ok_or_else(|| format!("Nicht unterstütztes DualSense-Eingabeformat ({count} Bytes)"))
        }
        #[cfg(not(target_os = "windows"))]
        { Ok(None) }
    }
}

/// Parse the DualSense USB input report (0x01/64 bytes).
/// Bluetooth is deliberately excluded from the first Windows test milestone.
#[cfg(target_os = "windows")]
fn parse_input_report(data: &[u8], bus: hidapi::BusType) -> Option<ControllerInput> {
    let payload = match bus {
        hidapi::BusType::Usb if data.len() >= 64 && data[0] == 0x01 => &data[1..],
        _ => return None,
    };
    if payload.len() < 53 { return None; }

    let face = payload[7];
    let shoulder = payload[8];
    let special = payload[9];
    let battery_raw = payload[52];
    let battery_level = battery_raw & 0x0f;
    let charging_state = (battery_raw >> 4) & 0x0f;
    let battery_percent = match charging_state {
        0x0 | 0x1 => Some(((battery_level.min(10) as u16 * 10 + 5).min(100)) as u8),
        0x2 => Some(100),
        _ => None,
    };
    let charging = match charging_state {
        0x0 => Some(false),
        0x1 => Some(true),
        0x2 => Some(false),
        _ => None,
    };

    Some(ControllerInput {
        left_stick_x: payload[0], left_stick_y: payload[1],
        right_stick_x: payload[2], right_stick_y: payload[3],
        left_trigger: payload[4], right_trigger: payload[5],
        dpad: payload[7] & 0x0f,
        square: (face & 0x10) != 0, cross: (face & 0x20) != 0,
        circle: (face & 0x40) != 0, triangle: (face & 0x80) != 0,
        l1: (shoulder & 0x01) != 0, r1: (shoulder & 0x02) != 0,
        l2_pressed: (shoulder & 0x04) != 0, r2_pressed: (shoulder & 0x08) != 0,
        create: (shoulder & 0x10) != 0, options: (shoulder & 0x20) != 0,
        l3: (shoulder & 0x40) != 0, r3: (shoulder & 0x80) != 0,
        ps: (special & 0x01) != 0, touchpad_click: (special & 0x02) != 0,
        mute: (special & 0x04) != 0,
        battery_percent, charging, report_age_ms: None,
    })
}


#[cfg(all(test, target_os = "windows"))]
mod input_report_tests {
    use super::parse_input_report;

    #[test]
    fn parses_usb_axes_buttons_and_battery_from_documented_offsets() {
        let mut report = [0u8; 64];
        report[0] = 0x01; // USB input report ID
        report[1] = 0x11;
        report[2] = 0x22;
        report[3] = 0x33;
        report[4] = 0x44;
        report[5] = 0x55;
        report[6] = 0x66;
        report[8] = 0x92; // D-pad right + square + triangle
        report[9] = 0xff; // L1/R1/L2/R2/Create/Options/L3/R3
        report[10] = 0x07; // PS, touchpad click, mute
        report[53] = 0x12; // battery level 2, charging state 1

        let parsed = parse_input_report(&report, hidapi::BusType::Usb)
            .expect("valid DualSense USB report should parse");

        assert_eq!(parsed.left_stick_x, 0x11);
        assert_eq!(parsed.left_stick_y, 0x22);
        assert_eq!(parsed.right_stick_x, 0x33);
        assert_eq!(parsed.right_stick_y, 0x44);
        assert_eq!(parsed.left_trigger, 0x55);
        assert_eq!(parsed.right_trigger, 0x66);
        assert_eq!(parsed.dpad, 2);
        assert!(parsed.square);
        assert!(!parsed.cross);
        assert!(!parsed.circle);
        assert!(parsed.triangle);
        assert!(parsed.l1 && parsed.r1 && parsed.l2_pressed && parsed.r2_pressed);
        assert!(parsed.create && parsed.options && parsed.l3 && parsed.r3);
        assert!(parsed.ps && parsed.touchpad_click && parsed.mute);
        assert_eq!(parsed.battery_percent, Some(25));
        assert_eq!(parsed.charging, Some(true));
        assert_eq!(parsed.report_age_ms, None);
    }

    #[test]
    fn rejects_wrong_report_id_and_short_usb_report() {
        let mut report = [0u8; 64];
        report[0] = 0x02;
        assert!(parse_input_report(&report, hidapi::BusType::Usb).is_none());

        report[0] = 0x01;
        assert!(parse_input_report(&report[..20], hidapi::BusType::Usb).is_none());
    }
}
