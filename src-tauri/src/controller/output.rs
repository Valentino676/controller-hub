//! DualSense USB output report (HID report ID 0x02).
//! The common USB report contains the report ID plus the 47-byte SetStateData payload.
//! DualSense Edge declares a larger 63-byte payload; the remaining bytes are zero-padded.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerEffect {
    Off,
    Feedback { position: u8, strength: u8 },
    Weapon { start: u8, end: u8, strength: u8 },
}

impl TriggerEffect {
    pub fn encode(self) -> [u8; 11] {
        let mut out = [0u8; 11];
        match self {
            Self::Off => out[0] = 0x05,
            Self::Feedback { position, strength } => {
                if strength == 0 {
                    out[0] = 0x05;
                    return out;
                }
                let position = position.min(9);
                let strength = strength.min(8);
                let mut zones: u16 = 0;
                let mut forces: u64 = 0;
                for zone in position..10 {
                    zones |= 1u16 << zone;
                    forces |= u64::from(strength - 1) << (3 * zone);
                }
                out[0] = 0x21;
                out[1] = zones as u8;
                out[2] = (zones >> 8) as u8;
                out[3] = forces as u8;
                out[4] = (forces >> 8) as u8;
                out[5] = (forces >> 16) as u8;
                out[6] = (forces >> 24) as u8;
            }
            Self::Weapon { start, end, strength } => {
                if strength == 0 {
                    out[0] = 0x05;
                    return out;
                }
                let start = start.clamp(2, 7);
                let end = end.clamp(start + 1, 8);
                let zones = (1u16 << start) | (1u16 << end);
                out[0] = 0x25;
                out[1] = zones as u8;
                out[2] = (zones >> 8) as u8;
                out[3] = strength.min(8) - 1;
            }
        }
        out
    }
}

#[derive(Debug, Clone, Copy)]
pub struct UsbFeedback {
    pub rumble_left: u8,
    pub rumble_right: u8,
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub player_leds: u8,
    pub mute_led: u8,
    pub right_trigger: TriggerEffect,
    pub left_trigger: TriggerEffect,
    /// Send motor values, including zero to stop a previous rumble effect.
    pub update_rumble: bool,
    /// Send the R2 effect, including Off to clear a previous effect.
    pub update_right_trigger: bool,
    /// Send the L2 effect, including Off to clear a previous effect.
    pub update_left_trigger: bool,
    pub update_mute_led: bool,
    pub update_player_leds: bool,
    pub update_lightbar: bool,
    /// Reconfigure lightbar ownership/setup during controller initialization.
    pub update_lightbar_setup: bool,
    /// DualSense lightbar setup mode (0x02 = LIGHT_OUT/reset sequence).
    pub lightbar_setup: u8,
}

impl Default for UsbFeedback {
    fn default() -> Self {
        Self {
            rumble_left: 0,
            rumble_right: 0,
            red: 32,
            green: 120,
            blue: 255,
            player_leds: 0x04,
            mute_led: 0,
            right_trigger: TriggerEffect::Off,
            left_trigger: TriggerEffect::Off,
            update_rumble: false,
            update_right_trigger: false,
            update_left_trigger: false,
            update_mute_led: false,
            update_player_leds: false,
            update_lightbar: false,
            update_lightbar_setup: false,
            lightbar_setup: 0,
        }
    }
}

/// First connection command: hand control of the lightbar back to the host.
pub fn lightbar_setup_reset() -> UsbFeedback {
    let mut feedback = UsbFeedback::default();
    feedback.update_lightbar_setup = true;
    feedback.lightbar_setup = 0x02;
    feedback
}

/// Default Controller Hub LED state: blue lightbar and centered player indicator.
pub fn startup_leds() -> UsbFeedback {
    let mut feedback = UsbFeedback::default();
    feedback.update_lightbar = true;
    feedback.update_player_leds = true;
    feedback
}

/// Builds the common USB report for a standard DualSense (report ID + 47-byte payload).
///
/// The three valid-flag bytes are independent: a value is only applied when its matching
/// update flag is set. This distinction is essential for explicitly stopping rumble and
/// clearing an adaptive-trigger effect without overwriting unrelated controller state.
pub fn build_usb_output_report(feedback: UsbFeedback) -> [u8; 48] {
    let mut report = [0u8; 48];
    report[0] = 0x02;

    let mut valid_flag0 = 0u8;
    if feedback.update_rumble {
        // Enable rumble emulation and select the rumble motors. These flags must also be
        // present when both motor values are zero, otherwise the controller keeps its
        // previous motor state instead of applying the stop command.
        valid_flag0 |= 0x03;
    }
    if feedback.update_right_trigger {
        valid_flag0 |= 0x04;
    }
    if feedback.update_left_trigger {
        valid_flag0 |= 0x08;
    }
    report[1] = valid_flag0;

    if feedback.update_rumble {
        // USB payload bytes 2 and 3 are the right/high-frequency and left/low-frequency
        // rumble motors. Write zero values too when explicitly stopping rumble.
        report[3] = feedback.rumble_right;
        report[4] = feedback.rumble_left;
    }

    let mut valid_flag1 = 0u8;
    if feedback.update_mute_led {
        valid_flag1 |= 0x01;
        // Mute LED mode is payload byte 8, i.e. wire byte 9.
        report[9] = feedback.mute_led;
    }
    if feedback.update_lightbar {
        valid_flag1 |= 0x04;
        report[45] = feedback.red;
        report[46] = feedback.green;
        report[47] = feedback.blue;
    }
    if feedback.update_player_leds {
        valid_flag1 |= 0x10;
        report[44] = feedback.player_leds & 0x1f;
    }
    report[2] = valid_flag1;

    // valid_flag2 is at wire byte 39. Bit 1 releases/resets the lightbar setup
    // so the host can take control of LEDs after the controller is opened.
    if feedback.update_lightbar_setup {
        report[39] |= 0x02;
        report[42] = feedback.lightbar_setup;
    }

    // Trigger blocks are 11 bytes each in the common payload.
    // R2 payload bytes 10-20 => wire bytes 11-21.
    if feedback.update_right_trigger {
        report[11..22].copy_from_slice(&feedback.right_trigger.encode());
    }
    // L2 payload bytes 21-31 => wire bytes 22-32.
    if feedback.update_left_trigger {
        report[22..33].copy_from_slice(&feedback.left_trigger.encode());
    }

    report
}

/// Builds a report using the output-report size declared by the connected Sony product.
/// The DualSense uses 48 wire bytes; the DualSense Edge uses 64. The common 48-byte block
/// is identical and the Edge's additional descriptor bytes are zero-filled.
pub fn build_usb_output_report_for_product(
    feedback: UsbFeedback,
    product_id: u16,
) -> Result<Vec<u8>, String> {
    let wire_len = match product_id {
        0x0ce6 => 48, // DualSense
        0x0df2 => 64, // DualSense Edge
        other => return Err(format!("Nicht unterstützte DualSense-Produkt-ID: 0x{other:04x}")),
    };

    let common = build_usb_output_report(feedback);
    let mut report = vec![0u8; wire_len];
    report[..common.len()].copy_from_slice(&common);
    Ok(report)
}

/// Explicitly clear both adaptive triggers on connect, disconnect, and recovery.
pub fn trigger_reset() -> UsbFeedback {
    let mut feedback = UsbFeedback::default();
    feedback.right_trigger = TriggerEffect::Off;
    feedback.left_trigger = TriggerEffect::Off;
    feedback.update_right_trigger = true;
    feedback.update_left_trigger = true;
    feedback
}

pub fn preset(name: &str) -> Result<UsbFeedback, String> {
    let mut feedback = UsbFeedback::default();
    let effect = match name {
        "off" => TriggerEffect::Off,
        "soft" => TriggerEffect::Feedback { position: 5, strength: 3 },
        "firm" => TriggerEffect::Feedback { position: 2, strength: 6 },
        "weapon" => TriggerEffect::Weapon { start: 3, end: 6, strength: 5 },
        other => return Err(format!("Unbekanntes Triggerprofil: {other}")),
    };
    feedback.right_trigger = effect;
    feedback.left_trigger = effect;
    feedback.update_right_trigger = true;
    feedback.update_left_trigger = true;
    Ok(feedback)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_uses_usb_id_and_documented_field_offsets() {
        let mut feedback = UsbFeedback::default();
        feedback.rumble_left = 0x22;
        feedback.rumble_right = 0x77;
        feedback.red = 1;
        feedback.green = 2;
        feedback.blue = 3;
        feedback.player_leds = 0x1f;
        feedback.mute_led = 1;
        feedback.right_trigger = TriggerEffect::Feedback { position: 2, strength: 6 };
        feedback.update_rumble = true;
        feedback.update_right_trigger = true;
        feedback.update_left_trigger = true;
        feedback.update_mute_led = true;
        feedback.update_player_leds = true;
        feedback.update_lightbar = true;

        let report = build_usb_output_report(feedback);
        assert_eq!(report.len(), 48);
        assert_eq!(report[0], 0x02);
        assert_eq!(report[1] & 0x0f, 0x0f);
        assert_eq!(report[2], 0x15);
        assert_eq!(&report[3..5], &[0x77, 0x22]);
        assert_eq!(report[9], 1); // mute LED
        assert_eq!(report[10], 0); // power-save control remains untouched
        assert_eq!(report[11], 0x21); // R2 begins at wire byte 11
        assert_eq!(report[22], 0x05); // L2 begins at wire byte 22
        assert_eq!(report[44], 0x1f);
        assert_eq!(&report[45..48], &[1, 2, 3]);
    }

    #[test]
    fn lightbar_setup_reset_uses_the_dedicated_setup_flag_and_offset() {
        let report = build_usb_output_report(lightbar_setup_reset());

        assert_eq!(report[39], 0x02); // valid_flag2: lightbar setup control
        assert_eq!(report[42], 0x02); // lightbar_setup: LIGHT_OUT/reset sequence
    }

    #[test]
    fn startup_leds_enable_blue_lightbar_and_center_player_indicator() {
        let report = build_usb_output_report(startup_leds());

        assert_eq!(report[2], 0x14); // lightbar control + player indicator control
        assert_eq!(report[44], 0x04); // center player LED
        assert_eq!(&report[45..48], &[32, 120, 255]); // Controller Hub blue
    }

    #[test]
    fn zero_rumble_is_still_sent_as_an_update() {
        let mut feedback = UsbFeedback::default();
        feedback.update_rumble = true;
        let report = build_usb_output_report(feedback);

        assert_eq!(report[1] & 0x03, 0x03);
        assert_eq!(&report[3..5], &[0, 0]);
    }

    #[test]
    fn off_trigger_presets_are_explicitly_sent() {
        let feedback = preset("off").unwrap();
        let report = build_usb_output_report(feedback);

        assert_eq!(report[1] & 0x0c, 0x0c);
        assert_eq!(report[11], 0x05);
        assert_eq!(report[22], 0x05);
    }


    #[test]
    fn trigger_reset_updates_both_triggers_with_off_effects() {
        let report = build_usb_output_report(trigger_reset());

        assert_eq!(report[1] & 0x0c, 0x0c);
        assert_eq!(report[11], 0x05);
        assert_eq!(report[22], 0x05);
    }

    #[test]
    fn zero_strength_trigger_effects_encode_off() {
        let feedback = TriggerEffect::Feedback { position: 4, strength: 0 }.encode();
        let weapon = TriggerEffect::Weapon { start: 2, end: 5, strength: 0 }.encode();

        assert_eq!(feedback[0], 0x05);
        assert_eq!(weapon[0], 0x05);
    }

    #[test]
    fn feedback_encodes_active_zones_and_force() {
        let encoded = TriggerEffect::Feedback { position: 9, strength: 8 }.encode();
        assert_eq!(encoded[0], 0x21);
        assert_eq!(encoded[1], 0x00);
        assert_eq!(encoded[2], 0x02);
        assert_eq!(&encoded[3..7], &[0x00, 0x00, 0x00, 0x38]);
    }

    #[test]
    fn weapon_clamps_to_supported_zone_range() {
        let encoded = TriggerEffect::Weapon { start: 0, end: 9, strength: 99 }.encode();
        assert_eq!(encoded[0], 0x25);
        assert_eq!(encoded[3], 7);
    }

    #[test]
    fn standard_dualsense_report_is_48_bytes() {
        let report = build_usb_output_report_for_product(UsbFeedback::default(), 0x0ce6).unwrap();
        assert_eq!(report.len(), 48);
        assert_eq!(report[0], 0x02);
    }

    #[test]
    fn dualsense_edge_report_is_64_bytes_and_zero_padded() {
        let report = build_usb_output_report_for_product(UsbFeedback::default(), 0x0df2).unwrap();
        assert_eq!(report.len(), 64);
        assert!(report[48..].iter().all(|byte| *byte == 0));
    }

    #[test]
    fn unknown_product_id_is_rejected() {
        assert!(build_usb_output_report_for_product(UsbFeedback::default(), 0xffff).is_err());
    }

    #[test]
    fn report_is_zero_initialized_when_no_fields_are_updated() {
        let report = build_usb_output_report(UsbFeedback::default());
        assert_eq!(report[1], 0);
        assert_eq!(report[2], 0);
        assert!(report[3..].iter().all(|byte| *byte == 0));
    }
}
