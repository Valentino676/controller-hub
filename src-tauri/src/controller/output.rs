//! DualSense USB output report (report ID 0x02).
//!
//! The common USB report is 48 bytes total (report ID + 47-byte payload).
//! DualSense Edge exposes a 64-byte USB output report; its extra trailing bytes
//! are reserved and remain zero. Bluetooth framing is intentionally not supported.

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
                let position = position.min(9);
                let strength = strength.clamp(1, 8);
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
                let start = start.clamp(2, 7);
                let end = end.clamp(start + 1, 8);
                let zones = (1u16 << start) | (1u16 << end);
                out[0] = 0x25;
                out[1] = zones as u8;
                out[2] = (zones >> 8) as u8;
                out[3] = strength.clamp(1, 8) - 1;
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
    /// Explicitly send motor values even when both are zero (required to stop rumble).
    pub rumble_control_enabled: bool,
    /// Explicitly send both trigger blocks, including Off (required to clear old effects).
    pub trigger_control_enabled: bool,
    pub right_trigger: TriggerEffect,
    pub left_trigger: TriggerEffect,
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
            rumble_control_enabled: false,
            trigger_control_enabled: false,
            right_trigger: TriggerEffect::Off,
            left_trigger: TriggerEffect::Off,
        }
    }
}

/// Builds the 48-byte DualSense USB report: report ID plus the common 47-byte payload.
pub fn build_usb_output_report(feedback: UsbFeedback) -> [u8; 48] {
    let mut report = [0u8; 48];
    report[0] = 0x02;

    let mut flags0 = 0u8;
    if feedback.rumble_control_enabled
        || feedback.rumble_left != 0
        || feedback.rumble_right != 0
    {
        flags0 |= 0x03; // rumble emulation + use motor rumble
    }
    if feedback.trigger_control_enabled || feedback.right_trigger != TriggerEffect::Off {
        flags0 |= 0x04; // allow R2 trigger effect
    }
    if feedback.trigger_control_enabled || feedback.left_trigger != TriggerEffect::Off {
        flags0 |= 0x08; // allow L2 trigger effect
    }
    report[1] = flags0;

    // Valid flag 1: mute LED, lightbar color and player indicator control.
    report[2] = 0x15;
    report[3] = feedback.rumble_right;
    report[4] = feedback.rumble_left;

    // USB report ID is byte 0. Mute LED is payload byte 8 (report byte 9);
    // report byte 10 is the separate power-save control and remains untouched.
    report[9] = feedback.mute_led;

    // Trigger blocks are 11 bytes each in the reserved output payload area:
    // R2 = report bytes 11..21; L2 = report bytes 22..32.
    report[11..22].copy_from_slice(&feedback.right_trigger.encode());
    report[22..33].copy_from_slice(&feedback.left_trigger.encode());

    // Player LEDs and RGB lightbar are payload bytes 43..46.
    report[44] = feedback.player_leds & 0x1f;
    report[45] = feedback.red;
    report[46] = feedback.green;
    report[47] = feedback.blue;
    report
}

/// Returns a USB output report sized for the selected controller model.
///
/// DualSense uses 48 wire bytes. DualSense Edge declares a 64-byte output report;
/// its additional trailing bytes are reserved and sent as zeroes.
pub fn build_usb_output_report_for_product(
    feedback: UsbFeedback,
    product_id: u16,
) -> Result<Vec<u8>, String> {
    let common = build_usb_output_report(feedback);
    match product_id {
        0x0ce6 => Ok(common.to_vec()),
        0x0df2 => {
            let mut report = vec![0u8; 64];
            report[..common.len()].copy_from_slice(&common);
            Ok(report)
        }
        other => Err(format!("Nicht unterstützte DualSense-Produkt-ID: 0x{other:04x}")),
    }
}

pub fn preset(name: &str) -> Result<UsbFeedback, String> {
    let mut feedback = UsbFeedback {
        trigger_control_enabled: true,
        ..UsbFeedback::default()
    };
    let effect = match name {
        "off" => TriggerEffect::Off,
        "soft" => TriggerEffect::Feedback { position: 5, strength: 3 },
        "firm" => TriggerEffect::Feedback { position: 2, strength: 6 },
        "weapon" => TriggerEffect::Weapon { start: 3, end: 6, strength: 5 },
        other => return Err(format!("Unbekanntes Triggerprofil: {other}")),
    };
    feedback.right_trigger = effect;
    feedback.left_trigger = effect;
    Ok(feedback)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_uses_usb_id_and_documented_offsets() {
        let mut f = UsbFeedback::default();
        f.rumble_left = 0x22;
        f.rumble_right = 0x77;
        f.red = 1;
        f.green = 2;
        f.blue = 3;
        f.player_leds = 0x1f;
        f.right_trigger = TriggerEffect::Feedback { position: 2, strength: 6 };

        let report = build_usb_output_report(f);
        assert_eq!(report.len(), 48);
        assert_eq!(report[0], 0x02);
        assert_eq!(&report[3..5], &[0x77, 0x22]);
        assert_eq!(report[11], 0x21);
        assert_eq!(report[22], 0x05);
        assert_eq!(report[44], 0x1f);
        assert_eq!(&report[45..48], &[1, 2, 3]);
    }

    #[test]
    fn mute_led_does_not_overwrite_power_save_control() {
        let f = UsbFeedback { mute_led: 0x02, ..UsbFeedback::default() };
        let report = build_usb_output_report(f);

        assert_eq!(report[9], 0x02);
        assert_eq!(report[10], 0x00);
        assert_ne!(report[2] & 0x01, 0);
    }

    #[test]
    fn zero_rumble_can_be_sent_as_an_explicit_stop_command() {
        let f = UsbFeedback {
            rumble_control_enabled: true,
            rumble_left: 0,
            rumble_right: 0,
            ..UsbFeedback::default()
        };
        let report = build_usb_output_report(f);

        assert_eq!(report[1] & 0x03, 0x03);
        assert_eq!(&report[3..5], &[0, 0]);
    }

    #[test]
    fn off_preset_enables_both_trigger_blocks_to_clear_previous_effects() {
        let feedback = preset("off").expect("off preset should exist");
        let report = build_usb_output_report(feedback);

        assert_eq!(report[1] & 0x0c, 0x0c);
        assert_eq!(report[11], 0x05);
        assert_eq!(report[22], 0x05);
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
    fn report_is_zero_initialized() {
        let report = build_usb_output_report(UsbFeedback::default());
        assert_eq!(report[5], 0);
        assert_eq!(report[10], 0);
        assert_eq!(report[11 + 10], 0);
        assert_eq!(report[22 + 10], 0);
    }

    #[test]
    fn dualsense_edge_report_has_64_bytes_and_zeroed_reserved_tail() {
        let feedback = UsbFeedback::default();
        let report = build_usb_output_report_for_product(feedback, 0x0df2)
            .expect("DualSense Edge should be supported");

        assert_eq!(report.len(), 64);
        assert_eq!(report[0], 0x02);
        assert!(report[48..].iter().all(|byte| *byte == 0));
    }

    #[test]
    fn unsupported_product_id_is_rejected() {
        assert!(build_usb_output_report_for_product(UsbFeedback::default(), 0x0001).is_err());
    }
}
