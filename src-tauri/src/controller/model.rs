use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ConnectionType {
    Usb,
    Bluetooth,
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedController {
    pub name: String,
    pub model: String,
    pub connection: ConnectionType,
    pub transport: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub interface_number: i32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputCapabilities {
    pub buttons: bool,
    pub sticks: bool,
    pub triggers: bool,
    pub battery: bool,
    pub rumble_output: bool,
    pub adaptive_triggers: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ControllerSnapshot {
    pub connected: bool,
    pub name: Option<String>,
    pub connection: Option<ConnectionType>,
    pub battery_percent: Option<u8>,
    pub charging: Option<bool>,
    pub capabilities: InputCapabilities,
    pub backend_state: String,
}

impl ControllerSnapshot {
    pub fn unavailable(state: &str) -> Self {
        Self {
            connected: false,
            name: None,
            connection: None,
            battery_percent: None,
            charging: None,
            capabilities: InputCapabilities {
                buttons: false,
                sticks: false,
                triggers: false,
                battery: false,
                rumble_output: false,
                adaptive_triggers: false,
            },
            backend_state: state.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ControllerState {
    pub devices: Vec<DetectedController>,
    pub input: Option<ControllerInput>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ControllerInput {
    pub left_stick_x: u8,
    pub left_stick_y: u8,
    pub right_stick_x: u8,
    pub right_stick_y: u8,
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub dpad: u8,
    pub cross: bool,
    pub circle: bool,
    pub square: bool,
    pub triangle: bool,
    pub l1: bool,
    pub r1: bool,
    pub l2_pressed: bool,
    pub r2_pressed: bool,
    pub create: bool,
    pub options: bool,
    pub l3: bool,
    pub r3: bool,
    pub ps: bool,
    pub touchpad_click: bool,
    pub mute: bool,
    pub battery_percent: Option<u8>,
    pub charging: Option<bool>,
    pub report_age_ms: Option<u64>,
}

impl ControllerInput {
    pub fn neutral() -> Self {
        Self {
            left_stick_x: 128,
            left_stick_y: 128,
            right_stick_x: 128,
            right_stick_y: 128,
            left_trigger: 0,
            right_trigger: 0,
            dpad: 8,
            cross: false,
            circle: false,
            square: false,
            triangle: false,
            l1: false,
            r1: false,
            l2_pressed: false,
            r2_pressed: false,
            create: false,
            options: false,
            l3: false,
            r3: false,
            ps: false,
            touchpad_click: false,
            mute: false,
            battery_percent: None,
            charging: None,
            report_age_ms: None,
        }
    }
}


/// Rolling USB HID receive telemetry. Intervals are measured with a monotonic clock
/// at the point where hidapi returns a complete DualSense input report.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HidLatencyMetrics {
    pub connected: bool,
    pub report_count: u64,
    pub interval_samples: usize,
    /// Most recent USB report intervals, oldest first, for the live dashboard sparkline.
    pub recent_intervals_us: Vec<u64>,
    pub average_interval_us: Option<f64>,
    pub median_interval_us: Option<f64>,
    pub p95_interval_us: Option<f64>,
    pub p99_interval_us: Option<f64>,
    pub maximum_interval_us: Option<u64>,
    pub jitter_us: Option<f64>,
    pub last_interval_us: Option<u64>,
    pub last_report_age_us: Option<u64>,
    pub delayed_report_intervals: u64,
    pub forward_count: u64,
    pub average_forward_age_us: Option<f64>,
    pub maximum_forward_age_us: Option<u64>,
    pub p50_forward_age_us: Option<u64>,
    pub p95_forward_age_us: Option<u64>,
    pub p99_forward_age_us: Option<u64>,
    pub average_pipe_write_us: Option<f64>,
    pub maximum_pipe_write_us: Option<u64>,
    pub p50_pipe_write_us: Option<u64>,
    pub p95_pipe_write_us: Option<u64>,
    pub p99_pipe_write_us: Option<u64>,
}
