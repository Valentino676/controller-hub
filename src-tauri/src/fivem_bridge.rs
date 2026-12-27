//! Localhost-only, versioned game-event ingress. Adapters submit normalized events here.
//! The bridge is isolated from the controller input worker and never writes HID input.
use crate::controller::ControllerService;
use crate::haptics::HapticEventKind;
use crate::controller::game_event_runtime::{GameEventHapticMapper, GameEventRuntime, HapticEventMapping};
use crate::games::event_core::{AcceptedGameEvent, AdapterDescriptor, AdapterInput, EventContext, GameAdapter, SourceTrust, EVENT_SCHEMA_VERSION};
use serde_json::json;
use crate::games::telemetry_runtime::FiveMTelemetryRuntime;
use crate::learning_host::LearningHost;
use crate::learning_types::{CombatActionKind, DataSource, EventContext as LearningEventContext, GameContextKind, GameIdentity, InputControl, LearningModuleId, LearningObservation, ObservationData, VehicleAttribution, LEARNING_DATA_SCHEMA_VERSION};
use std::io::{BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{atomic::{AtomicBool, AtomicU64, Ordering}, Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use std::thread;
use std::time::{Duration, Instant};
use std::sync::OnceLock;

const ADDRESS: &str = "127.0.0.1:47831";
const MAX_BODY_BYTES: usize = 1024;
const MAX_HEADER_BYTES: usize = 8192;
const MAX_HEADER_COUNT: usize = 32;
const MAX_REQUEST_LINE_BYTES: usize = 256;
const MAX_REQUESTS_PER_SECOND: u32 = 30;
const VEHICLE_WATCHDOG: Duration = Duration::from_millis(750);
const WATCHDOG_TICK: Duration = Duration::from_millis(100);
const REQUEST_DEADLINE: Duration = Duration::from_secs(2);
const INPUT_LEARNING_SAMPLE_INTERVAL_MS: u64 = 200;
static LAST_INPUT_LEARNING_SAMPLE_MS: AtomicU64 = AtomicU64::new(0);
static INPUT_LEARNING_CLOCK_START: OnceLock<Instant> = OnceLock::new();

/// Process-local monotonic milliseconds used only for sampling throttles.
/// Observation timestamps continue to use the accepted game event timestamp.
fn input_learning_monotonic_ms() -> u64 {
    INPUT_LEARNING_CLOCK_START
        .get_or_init(Instant::now)
        .elapsed()
        .as_millis()
        .min(u64::MAX as u128) as u64
}

fn should_sample_input(now_ms: u64) -> bool {
    LAST_INPUT_LEARNING_SAMPLE_MS.fetch_update(
        Ordering::Relaxed,
        Ordering::Relaxed,
        |last| (now_ms.saturating_sub(last) >= INPUT_LEARNING_SAMPLE_INTERVAL_MS).then_some(now_ms),
    ).is_ok()
}

#[cfg(windows)]
mod peer_auth {
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::net::Ipv4Addr;

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const MAX_PATH: usize = 260;
    const AF_INET: u32 = 2;
    const TCP_TABLE_OWNER_PID_ALL: u32 = 5;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
    const MIB_TCP_STATE_ESTAB: u32 = 5;
    const BRIDGE_LOCAL_PORT: u16 = 47831;

    #[repr(C)]
    struct ProcessEntry32W {
        size: u32,
        usage: u32,
        process_id: u32,
        default_heap_id: usize,
        module_id: u32,
        threads: u32,
        parent_process_id: u32,
        base_priority: i32,
        flags: u32,
        executable: [u16; MAX_PATH],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MibTcpRowOwnerPid {
        state: u32,
        local_addr: u32,
        local_port: u32,
        remote_addr: u32,
        remote_port: u32,
        owning_pid: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> *mut c_void;
        fn Process32FirstW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn OpenProcess(desired_access: u32, inherit_handle: i32, process_id: u32) -> *mut c_void;
        fn GetProcessTimes(
            process: *mut c_void,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
        fn QueryFullProcessImageNameW(
            process: *mut c_void,
            flags: u32,
            image_name: *mut u16,
            size: *mut u32,
        ) -> i32;
    }

    #[link(name = "ntdll")]
    extern "system" {
        fn NtQueryInformationProcess(
            process: *mut c_void,
            information_class: u32,
            information: *mut c_void,
            information_length: u32,
            return_length: *mut u32,
        ) -> i32;
    }

    #[repr(C)]
    #[allow(dead_code)] // Fields not consumed by authorization still preserve the native Windows ABI layout.
    struct ProcessBasicInformation {
        exit_status: i32,
        #[cfg(target_pointer_width = "64")]
        _padding: u32,
        peb_base_address: *mut c_void,
        affinity_mask: usize,
        base_priority: i32,
        #[cfg(target_pointer_width = "64")]
        _padding2: u32,
        unique_process_id: usize,
        inherited_from_unique_process_id: usize,
    }

    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[derive(Clone)]
    struct ProcessInfo {
        parent_pid: u32,
        started_at_100ns: u64,
        executable: String,
    }

    fn process_info(process_id: u32) -> Option<(u64, String, u32)> {
        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id) };
        if handle.is_null() {
            return None;
        }
        let mut creation = FileTime::default();
        let mut exit = FileTime::default();
        let mut kernel = FileTime::default();
        let mut user = FileTime::default();
        let times_ok = unsafe {
            GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user)
        };
        let mut image = vec![0u16; 32_768];
        let mut image_length = image.len() as u32;
        let image_ok = unsafe {
            QueryFullProcessImageNameW(handle, 0, image.as_mut_ptr(), &mut image_length)
        };
        let mut basic = ProcessBasicInformation {
            exit_status: 0,
            #[cfg(target_pointer_width = "64")]
            _padding: 0,
            peb_base_address: std::ptr::null_mut(),
            affinity_mask: 0,
            base_priority: 0,
            #[cfg(target_pointer_width = "64")]
            _padding2: 0,
            unique_process_id: 0,
            inherited_from_unique_process_id: 0,
        };
        let basic_ok = unsafe {
            NtQueryInformationProcess(
                handle,
                0,
                (&mut basic as *mut ProcessBasicInformation).cast(),
                std::mem::size_of::<ProcessBasicInformation>() as u32,
                std::ptr::null_mut(),
            )
        } >= 0;
        unsafe { CloseHandle(handle); }
        if times_ok == 0 || image_ok == 0 || !basic_ok
            || image_length == 0 || image_length as usize > image.len()
        {
            return None;
        }
        let parent_pid = u32::try_from(basic.inherited_from_unique_process_id).ok()?;
        Some((
            ((creation.high as u64) << 32) | creation.low as u64,
            String::from_utf16_lossy(&image[..image_length as usize]),
            parent_pid,
        ))
    }

    fn snapshot_name_matches(snapshot_name: &str, actual_path: &str) -> bool {
        std::path::Path::new(actual_path)
            .file_name()
            .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case(snapshot_name))
    }

    #[link(name = "iphlpapi")]
    extern "system" {
        fn GetExtendedTcpTable(
            table: *mut c_void,
            size: *mut u32,
            order: i32,
            address_family: u32,
            table_class: u32,
            reserved: u32,
        ) -> u32;
    }

    fn is_fivem_game_executable(name: &str) -> bool {
        let name = name.to_ascii_lowercase();
        name.starts_with("fivem_b") && name.ends_with("_gtaprocess.exe")
    }

    fn is_fivem_process_or_descendant(
        process_id: u32,
        processes: &HashMap<u32, ProcessInfo>,
    ) -> bool {
        let mut current = process_id;
        for _ in 0..32 {
            let Some(info) = processes.get(&current) else {
                return false;
            };
            if is_fivem_game_executable(&info.executable) {
                return true;
            }
            let parent = info.parent_pid;
            if parent == 0 || parent == current {
                return false;
            }
            // A real parent must predate its child. If a parent PID was reused
            // after the child started, reject the ancestry rather than trusting
            // the unrelated process now occupying that PID.
            let Some(parent_info) = processes.get(&parent) else {
                return false;
            };
            if parent_info.started_at_100ns > info.started_at_100ns {
                return false;
            }
            current = parent;
        }
        false
    }

    fn process_snapshot() -> Option<HashMap<u32, ProcessInfo>> {
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot as isize == -1 {
            return None;
        }
        let mut entry = ProcessEntry32W {
            size: std::mem::size_of::<ProcessEntry32W>() as u32,
            usage: 0,
            process_id: 0,
            default_heap_id: 0,
            module_id: 0,
            threads: 0,
            parent_process_id: 0,
            base_priority: 0,
            flags: 0,
            executable: [0; MAX_PATH],
        };
        let mut processes = HashMap::new();
        let mut ok = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
        while ok {
            let end = entry.executable.iter().position(|unit| *unit == 0).unwrap_or(MAX_PATH);
            let snapshot_name = String::from_utf16_lossy(&entry.executable[..end]);
            if entry.process_id != 0 && !snapshot_name.is_empty() {
                // Toolhelp's name/parent fields and the live process identity
                // must refer to the same process. A PID can be reused between
                // snapshot creation and this handle-based query.
                if let Some((started_at_100ns, actual_path, parent_pid)) = process_info(entry.process_id) {
                    if snapshot_name_matches(&snapshot_name, &actual_path) {
                        processes.insert(entry.process_id, ProcessInfo {
                            // Query the live process handle for its actual parent
                            // PID too; Toolhelp's parent field can be stale after
                            // PID reuse just like its executable field.
                            parent_pid,
                            started_at_100ns,
                            executable: snapshot_name,
                        });
                    }
                }
            }
            ok = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
        }
        let last_error = std::io::Error::last_os_error();
        unsafe { CloseHandle(snapshot); }
        if last_error.raw_os_error().unwrap_or(0) != 18 {
            return None;
        }
        Some(processes)
    }

    fn is_peer_tcp_row(row: &MibTcpRowOwnerPid, peer_port: u16) -> bool {
        let local_port = u16::from_be(row.local_port as u16);
        let remote_port = u16::from_be(row.remote_port as u16);
        let loopback = u32::from_ne_bytes(Ipv4Addr::LOCALHOST.octets());
        row.state == MIB_TCP_STATE_ESTAB
            && row.local_addr == loopback
            && row.remote_addr == loopback
            && local_port == peer_port
            && remote_port == BRIDGE_LOCAL_PORT
    }

    fn tcp_owner_pid(remote_port: u16) -> Option<u32> {
        let mut size = 0u32;
        let first = unsafe {
            GetExtendedTcpTable(
                std::ptr::null_mut(),
                &mut size,
                0,
                AF_INET,
                TCP_TABLE_OWNER_PID_ALL,
                0,
            )
        };
        if first != ERROR_INSUFFICIENT_BUFFER || size < 4 {
            return None;
        }
        // u32 storage guarantees the alignment required by the native table.
        let mut storage = vec![0u32; (size as usize + 3) / 4];
        let result = unsafe {
            GetExtendedTcpTable(
                storage.as_mut_ptr().cast(),
                &mut size,
                0,
                AF_INET,
                TCP_TABLE_OWNER_PID_ALL,
                0,
            )
        };
        if result != 0 {
            return None;
        }
        let base = storage.as_ptr().cast::<u8>();
        let count = unsafe { std::ptr::read_unaligned(base.cast::<u32>()) } as usize;
        let row_size = std::mem::size_of::<MibTcpRowOwnerPid>();
        let max_rows = (size as usize).saturating_sub(4) / row_size;
        if count > max_rows {
            return None;
        }
        for index in 0..count {
            let row = unsafe {
                std::ptr::read_unaligned(base.add(4 + index * row_size).cast::<MibTcpRowOwnerPid>())
            };
            // The peer is the TCP client: its ephemeral local port connects
            // to Controller Hub's fixed listener port. Matching the inverse
            // orientation would return Controller Hub's own PID instead.
            if is_peer_tcp_row(&row, remote_port) {
                return Some(row.owning_pid);
            }
        }
        None
    }

    pub fn authorize_peer(remote_port: u16) -> bool {
        let Some(process_id) = tcp_owner_pid(remote_port) else {
            return false;
        };
        let Some(processes) = process_snapshot() else {
            return false;
        };
        // Re-read the socket owner through a live process handle after the
        // snapshot. If its PID was reused during enumeration, the creation
        // timestamp and executable must still match the captured process info.
        let Some((started_at_100ns, actual_path, _parent_pid)) = process_info(process_id) else {
            return false;
        };
        let Some(snapshot_owner) = processes.get(&process_id) else {
            return false;
        };
        if snapshot_owner.started_at_100ns != started_at_100ns
            || !snapshot_name_matches(&snapshot_owner.executable, &actual_path)
        {
            return false;
        }
        is_fivem_process_or_descendant(process_id, &processes)
    }

    #[cfg(test)]
    mod tests {
        use super::{
            is_fivem_game_executable, is_fivem_process_or_descendant,
            snapshot_name_matches, ProcessInfo,
        };
        use std::collections::HashMap;

        #[test]
        fn recognizes_only_fivem_gta_game_process_names() {
            assert!(is_fivem_game_executable("FiveM_b3095_GTAProcess.exe"));
            assert!(!is_fivem_game_executable("FiveM.exe"));
            assert!(!is_fivem_game_executable("FiveM_CEF.exe"));
            assert!(!is_fivem_game_executable("GTA5.exe"));
        }

        #[test]
        fn authorizes_only_a_process_inside_the_fivem_game_process_tree() {
            let processes = HashMap::from([
                (1, ProcessInfo { parent_pid: 0, started_at_100ns: 10, executable: "explorer.exe".into() }),
                (100, ProcessInfo { parent_pid: 1, started_at_100ns: 20, executable: "FiveM_b3095_GTAProcess.exe".into() }),
                (101, ProcessInfo { parent_pid: 100, started_at_100ns: 30, executable: "FiveM_CEF.exe".into() }),
                (200, ProcessInfo { parent_pid: 1, started_at_100ns: 30, executable: "other.exe".into() }),
            ]);
            assert!(is_fivem_process_or_descendant(100, &processes));
            assert!(is_fivem_process_or_descendant(101, &processes));
            assert!(!is_fivem_process_or_descendant(200, &processes));
            assert!(!is_fivem_process_or_descendant(999, &processes));
        }

        #[test]
        fn rejects_reused_parent_pid_that_started_after_the_child() {
            let processes = HashMap::from([
                (10, ProcessInfo { parent_pid: 11, started_at_100ns: 100, executable: "child.exe".into() }),
                (11, ProcessInfo { parent_pid: 1, started_at_100ns: 200, executable: "FiveM_b3095_GTAProcess.exe".into() }),
                (1, ProcessInfo { parent_pid: 0, started_at_100ns: 1, executable: "explorer.exe".into() }),
            ]);
            assert!(!is_fivem_process_or_descendant(10, &processes));
        }

        #[test]
        fn rejects_broken_or_excessively_deep_process_ancestry() {
            let processes = HashMap::from([
                (10, ProcessInfo { parent_pid: 11, started_at_100ns: 30, executable: "child.exe".into() }),
                (11, ProcessInfo { parent_pid: 12, started_at_100ns: 20, executable: "middle.exe".into() }),
                (12, ProcessInfo { parent_pid: 0, started_at_100ns: 10, executable: "parent.exe".into() }),
            ]);
            assert!(!is_fivem_process_or_descendant(10, &processes));
        }

        #[test]
        fn snapshot_executable_must_match_the_opened_process_image() {
            assert!(snapshot_name_matches("FiveM.exe", r"C:\Games\FiveM.exe"));
            assert!(!snapshot_name_matches("FiveM.exe", r"C:\Games\other.exe"));
        }

        #[test]
        fn tcp_peer_lookup_matches_client_row_not_server_row() {
            use super::{is_peer_tcp_row, MibTcpRowOwnerPid, MIB_TCP_STATE_ESTAB};
            let loopback = u32::from_ne_bytes(std::net::Ipv4Addr::LOCALHOST.octets());
            let peer_port = 51_234u16;
            let encode_port = |port: u16| u32::from(port.to_be());

            let client_row = MibTcpRowOwnerPid {
                state: MIB_TCP_STATE_ESTAB,
                local_addr: loopback,
                local_port: encode_port(peer_port),
                remote_addr: loopback,
                remote_port: encode_port(47_831),
                owning_pid: 4242,
            };
            assert!(is_peer_tcp_row(&client_row, peer_port));

            let accepted_server_row = MibTcpRowOwnerPid {
                state: MIB_TCP_STATE_ESTAB,
                local_addr: loopback,
                local_port: encode_port(47_831),
                remote_addr: loopback,
                remote_port: encode_port(peer_port),
                owning_pid: 1000,
            };
            assert!(!is_peer_tcp_row(&accepted_server_row, peer_port));
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct IncomingEvent {
    #[serde(default = "default_schema_version")]
    schema_version: u8,
    #[serde(default = "default_source")]
    source: String,
    event: String,
    #[serde(default)]
    intensity: f32,
    #[serde(default)]
    throttle: f32,
    #[serde(default)]
    brake: f32,
    #[serde(default)]
    speed_kmh: Option<f32>,
    #[serde(default)]
    rpm: Option<f32>,
    #[serde(default)]
    gear: Option<i8>,
    #[serde(default)]
    vehicle_model_hash: Option<i64>,
    #[serde(default)]
    engine_rev_ratio: Option<f32>,
    #[serde(default)]
    is_driver: bool,
    #[serde(default)]
    driving_vehicle: bool,
    #[serde(default)]
    seated_vehicle: bool,
}
fn default_schema_version() -> u8 { 1 }
fn default_source() -> String { "legacy-fivem".to_string() }

fn normalize_vehicle_model_hash(value: i64) -> Option<i32> {
    if value < i32::MIN as i64 || value > u32::MAX as i64 {
        return None;
    }
    Some(value as u32 as i32)
}

#[derive(Default)]
struct RateWindow { started_at: Option<Instant>, requests: u32 }

struct BridgeState {
    last_vehicle_heartbeat: Mutex<Option<Instant>>,
    rate_window: Mutex<RateWindow>,
    event_sequence: AtomicU64,
}
impl BridgeState {
    fn new() -> Self {
        Self { last_vehicle_heartbeat: Mutex::new(None), rate_window: Mutex::new(RateWindow::default()), event_sequence: AtomicU64::new(1) }
    }
    fn allow_request(&self) -> bool {
        let now = Instant::now();
        let mut w = self.rate_window.lock().unwrap_or_else(|p| p.into_inner());
        if w.started_at.map_or(true, |at| now.duration_since(at) >= Duration::from_secs(1)) {
            w.started_at = Some(now);
            w.requests = 0;
        }
        if w.requests >= MAX_REQUESTS_PER_SECOND { return false; }
        w.requests += 1;
        true
    }
    fn heartbeat(&self) {
        *self.last_vehicle_heartbeat.lock().unwrap_or_else(|p| p.into_inner()) = Some(Instant::now());
    }
    fn heartbeat_is_fresh(&self) -> bool {
        self.last_vehicle_heartbeat.lock().unwrap_or_else(|p| p.into_inner())
            .is_some_and(|at| at.elapsed() <= VEHICLE_WATCHDOG)
    }
    fn clear_heartbeat(&self) {
        *self.last_vehicle_heartbeat.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
}

const FIVEM_ADAPTER_ID: &str = "fivem.telemetry";

struct FiveMEventAdapter;

impl GameAdapter for FiveMEventAdapter {
    fn descriptor(&self) -> AdapterDescriptor {
        AdapterDescriptor {
            adapter_id: FIVEM_ADAPTER_ID.into(),
            game_id: "gta-v".into(),
            protocol_versions: vec![EVENT_SCHEMA_VERSION],
        }
    }
}

struct FiveMEventMapper;

impl GameEventHapticMapper for FiveMEventMapper {
    fn map_haptic(&self, accepted: &AcceptedGameEvent) -> Option<HapticEventMapping> {
        if accepted.event.event_type != "player.damage" {
            return None;
        }
        let intensity = accepted.event.payload.get("intensity")?.as_f64()? as f32;
        Some(HapticEventMapping {
            kind: HapticEventKind::Damage,
            intensity: (intensity * accepted.effective_confidence).clamp(0.0, 1.0),
        })
    }
}

pub fn adapter_registration() -> (Arc<dyn GameAdapter>, Arc<dyn GameEventHapticMapper>) {
    (Arc::new(FiveMEventAdapter), Arc::new(FiveMEventMapper))
}

/// Convert the current USB HID snapshot into bounded, normalized learning channels.
/// Stick center maps to zero; triggers map to the closed/open interval [0, 1].
fn normalized_input_learning_samples(
    input: &crate::controller::model::ControllerInput,
) -> [(&'static str, InputControl, f32); 6] {
    [
        ("controller.left_stick_x", InputControl::LeftStickX, (input.left_stick_x as f32 - 127.5) / 127.5),
        ("controller.left_stick_y", InputControl::LeftStickY, (input.left_stick_y as f32 - 127.5) / 127.5),
        ("controller.right_stick_x", InputControl::RightStickX, (input.right_stick_x as f32 - 127.5) / 127.5),
        ("controller.right_stick_y", InputControl::RightStickY, (input.right_stick_y as f32 - 127.5) / 127.5),
        ("controller.left_trigger", InputControl::LeftTrigger, input.left_trigger as f32 / 255.0),
        ("controller.right_trigger", InputControl::RightTrigger, input.right_trigger as f32 / 255.0),
    ]
}

fn game_context_from_event(
    event_type: &str,
    payload: &serde_json::Value,
) -> Option<GameContextKind> {
    match event_type {
        "vehicle.state" => payload
            .get("seated_vehicle")
            .and_then(serde_json::Value::as_bool)
            .map(|seated| if seated {
                GameContextKind::InVehicle
            } else {
                GameContextKind::OnFoot
            }),
        "player.damage" => Some(GameContextKind::Combat),
        _ => None,
    }
}

fn ingest_normalized_event(
    runtime: &GameEventRuntime,
    state: &BridgeState,
    learning_host: &LearningHost,
    service: &ControllerService,
    event_type: &str,
    payload: serde_json::Value,
) -> Result<bool, String> {
    let sequence = state.event_sequence.fetch_add(1, Ordering::Relaxed);
    if sequence == u64::MAX {
        return Err("FiveM event sequence exhausted".into());
    }
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)
        .map_err(|error| format!("system clock unavailable: {error}"))?
        .as_millis().min(u64::MAX as u128) as u64;
    let input = AdapterInput {
        event_id: Some(format!("fivem-{sequence}")),
        source_id: "fivem-client".into(),
        sequence: Some(sequence),
        occurred_at_unix_ms: Some(timestamp),
        event_type: event_type.into(),
        confidence: 1.0,
        context: EventContext::default(),
        payload,
    };
    let dispatched = runtime.ingest(FIVEM_ADAPTER_ID, input, timestamp)
        .map_err(|reason| format!("Event Core rejected FiveM event: {reason:?}"))?;

    // FiveM-specific event interpretation stays inside this optional adapter.
    // Only accepted, explicitly recognized events are normalized for the central
    // learning modules; unknown payloads are never guessed or synthesized.
    if dispatched.accepted.event.event_type == "player.damage"
        && learning_host.module_enabled(LearningModuleId::CombatAction)
    {
        let event = &dispatched.accepted.event;
        let magnitude = event.payload.get("intensity")
            .and_then(serde_json::Value::as_f64)
            .map(|value| value as f32);
        if magnitude.is_some_and(|value| value.is_finite() && (0.0..=1.0).contains(&value)) {
            let observation = LearningObservation {
                schema_version: LEARNING_DATA_SCHEMA_VERSION,
                game: GameIdentity {
                    game_id: event.game_id.clone(),
                    adapter_id: event.adapter_id.clone(),
                    adapter_version: "1".into(),
                },
                context: LearningEventContext {
                    event_type: event.event_type.clone(),
                    session_id: event.context.session_id.clone()
                        .unwrap_or_else(|| "fivem-bridge".into()),
                    timestamp_ms: event.occurred_at_unix_ms.unwrap_or(timestamp),
                    sequence: event.sequence.unwrap_or(sequence),
                },
                module_id: LearningModuleId::CombatAction,
                source: DataSource::GameAdapter,
                quality: event.quality.confidence.clamp(0.0, 1.0),
                confidence: dispatched.accepted.effective_confidence.clamp(0.0, 1.0),
                data: ObservationData::CombatAction {
                    action: CombatActionKind::Hit,
                    category: Some("player_damage".into()),
                    magnitude,
                },
                feedback: None,
            };
            match learning_host.submit_observation(observation) {
                Ok(crate::learning_engine::SubmitResult::Queued)
                | Ok(crate::learning_engine::SubmitResult::Disabled) => {}
                Ok(result) => crate::diagnostics::record_async(
                    "game_bridge",
                    &format!("combat_learning_not_queued result={result:?}"),
                ),
                Err(error) => crate::diagnostics::record_async(
                    "game_bridge",
                    &format!("combat_learning_rejected error={error}"),
                ),
            }
        }
    }

    // Context is derived only from explicit adapter fields. A vehicle.state
    // packet can describe a player who is not seated; do not label every packet
    // as in-vehicle. Missing fields remain unknown rather than being guessed.
    let context_observation = game_context_from_event(
        &dispatched.accepted.event.event_type,
        &dispatched.accepted.event.payload,
    );
    if let Some(context_kind) = context_observation {
        let module_id = LearningModuleId::GameContext;
        if learning_host.module_enabled(module_id) {
            let event = &dispatched.accepted.event;
            let observation = LearningObservation {
                schema_version: LEARNING_DATA_SCHEMA_VERSION,
                game: GameIdentity {
                    game_id: event.game_id.clone(),
                    adapter_id: event.adapter_id.clone(),
                    adapter_version: "1".into(),
                },
                context: LearningEventContext {
                    event_type: event.event_type.clone(),
                    session_id: event.context.session_id.clone()
                        .unwrap_or_else(|| "fivem-bridge".into()),
                    timestamp_ms: event.occurred_at_unix_ms.unwrap_or(timestamp),
                    sequence: event.sequence.unwrap_or(sequence),
                },
                module_id,
                source: DataSource::GameAdapter,
                quality: event.quality.confidence.clamp(0.0, 1.0),
                confidence: dispatched.accepted.effective_confidence.clamp(0.0, 1.0),
                data: ObservationData::GameContext {
                    context: context_kind,
                    active: true,
                },
                feedback: None,
            };
            match learning_host.submit_observation(observation) {
                Ok(crate::learning_engine::SubmitResult::Queued)
                | Ok(crate::learning_engine::SubmitResult::Disabled) => {}
                Ok(result) => crate::diagnostics::record_async(
                    "game_bridge",
                    &format!("context_learning_not_queued result={result:?}"),
                ),
                Err(error) => crate::diagnostics::record_async(
                    "game_bridge",
                    &format!("context_learning_rejected error={error}"),
                ),
            }
        }
    }

    // Associate controller samples only with an accepted game event and a
    // fresh USB HID state snapshot. Controller activity alone never establishes
    // a game identity; the optional Input module remains independently gated.
    if learning_host.module_enabled(LearningModuleId::Input) {
        // Check the controller snapshot first. A stale/missing HID report must
        // not consume the next sampling slot. The throttle uses monotonic local
        // time rather than wall-clock game-event timestamps.
        if let Ok(controller_state) = service.state() {
            if let Some(input) = controller_state.input {
                if should_sample_input(input_learning_monotonic_ms()) {
                let samples = normalized_input_learning_samples(&input);
                let event = &dispatched.accepted.event;
                for (input_event_type, control, value) in samples {
                    let observation = LearningObservation {
                        schema_version: LEARNING_DATA_SCHEMA_VERSION,
                        game: GameIdentity {
                            game_id: event.game_id.clone(),
                            adapter_id: event.adapter_id.clone(),
                            adapter_version: "1".into(),
                        },
                        context: LearningEventContext {
                            event_type: input_event_type.into(),
                            session_id: event.context.session_id.clone()
                                .unwrap_or_else(|| "fivem-bridge".into()),
                            timestamp_ms: event.occurred_at_unix_ms.unwrap_or(timestamp),
                            sequence: event.sequence.unwrap_or(sequence),
                        },
                        module_id: LearningModuleId::Input,
                        source: DataSource::ControllerInput,
                        quality: 1.0,
                        confidence: dispatched.accepted.effective_confidence.clamp(0.0, 1.0),
                        data: ObservationData::Input {
                            control,
                            value: value.clamp(-1.0, 1.0),
                            deadzone: None,
                            latency_ms: None,
                        },
                        feedback: None,
                    };
                    match learning_host.submit_observation(observation) {
                        Ok(crate::learning_engine::SubmitResult::Queued)
                        | Ok(crate::learning_engine::SubmitResult::Disabled) => {}
                        Ok(result) => crate::diagnostics::record_async(
                            "game_bridge",
                            &format!("input_learning_not_queued control={input_event_type} result={result:?}"),
                        ),
                        Err(error) => crate::diagnostics::record_async(
                            "game_bridge",
                            &format!("input_learning_rejected control={input_event_type} error={error}"),
                        ),
                    }
                }
                }
            }
        }
    }

    Ok(dispatched.haptic_submitted)
}

pub fn start(
    service: ControllerService,
    telemetry: Arc<FiveMTelemetryRuntime>,
    event_runtime: Arc<GameEventRuntime>,
    learning_host: Arc<LearningHost>,
) -> Result<(), String> {
    // Bind before starting either background worker. If the port is occupied,
    // startup fails cleanly without leaving a watchdog thread behind.
    let listener = TcpListener::bind(ADDRESS)
        .map_err(|error| format!("FiveM-Bridge konnte {ADDRESS} nicht binden: {error}"))?;
    let state = Arc::new(BridgeState::new());
    let shutdown = Arc::new(AtomicBool::new(false));

    let watchdog_state = Arc::clone(&state);
    let watchdog_service = service.clone();
    let watchdog_shutdown = Arc::clone(&shutdown);
    thread::Builder::new().name("controller-hub-game-event-watchdog".into()).spawn(move || {
        let mut reset_sent = true;
        let mut next_reset_retry = Instant::now();
        while !watchdog_shutdown.load(Ordering::Acquire) {
            thread::sleep(WATCHDOG_TICK);
            if watchdog_shutdown.load(Ordering::Acquire) {
                break;
            }
            // Serialize watchdog reset with heartbeat refresh. Without holding
            // this lock through queue submission, a fresh driving event could
            // arrive after the stale check and then be overwritten by this reset.
            let mut heartbeat = watchdog_state.last_vehicle_heartbeat.lock().unwrap_or_else(|p| p.into_inner());
            let now = Instant::now();
            let expired = heartbeat.is_some_and(|at| now.duration_since(at) > VEHICLE_WATCHDOG);
            if should_reset_vehicle_watchdog(*heartbeat, reset_sent, now, next_reset_retry) {
                match watchdog_service.set_vehicle_trigger_input(0.0, 0.0) {
                    Ok(()) => {
                        crate::diagnostics::record("game_bridge", "vehicle_watchdog_reset");
                        // Clear only after the neutral command was accepted.
                        *heartbeat = None;
                        reset_sent = true;
                    }
                    Err(error) => {
                        crate::diagnostics::record("game_bridge", &format!("watchdog_reset_failed error={error}"));
                        next_reset_retry = Instant::now() + Duration::from_secs(1);
                    }
                }
            } else if heartbeat.is_some() && !expired {
                reset_sent = false;
                next_reset_retry = Instant::now();
            }
        }
    }).map_err(|error| format!("FiveM-Watchdog konnte nicht gestartet werden: {error}"))?;

    let bridge_shutdown = Arc::clone(&shutdown);
    let bridge_state = Arc::clone(&state);
    let bridge_learning_host = Arc::clone(&learning_host);
    if let Err(error) = thread::Builder::new().name("controller-hub-game-event-bridge".into()).spawn(move || {
        crate::diagnostics::record("game_bridge", &format!("listening address={ADDRESS}"));
        for incoming in listener.incoming() {
            if bridge_shutdown.load(Ordering::Acquire) {
                break;
            }
            match incoming {
                Ok(stream) => handle_connection(stream, &service, &bridge_state, &telemetry, &event_runtime, bridge_learning_host.as_ref()),
                Err(error) => crate::diagnostics::record("game_bridge", &format!("accept_failed error={error}")),
            }
        }
    }) {
        shutdown.store(true, Ordering::Release);
        return Err(format!("FiveM-Bridge konnte nicht gestartet werden: {error}"));
    }
    Ok(())
}

fn should_reset_vehicle_watchdog(
    heartbeat: Option<Instant>,
    reset_sent: bool,
    now: Instant,
    next_reset_retry: Instant,
) -> bool {
    !reset_sent && now >= next_reset_retry &&
        heartbeat.is_some_and(|at| now.duration_since(at) > VEHICLE_WATCHDOG)
}

fn handle_connection(stream: TcpStream, service: &ControllerService, state: &BridgeState, telemetry: &FiveMTelemetryRuntime, event_runtime: &GameEventRuntime, learning_host: &LearningHost) {
    let peer = match stream.peer_addr() {
        Ok(peer) if peer.ip().is_loopback() => peer,
        _ => return,
    };
    #[cfg(windows)]
    if !peer_auth::authorize_peer(peer.port()) {
        let mut stream = stream;
        respond(&mut stream, "403 Forbidden", None);
        return;
    }
    let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(300)));
    let mut reader = BufReader::new(stream);
    let request_deadline = Instant::now() + REQUEST_DEADLINE;
    let mut request_line = Vec::new();
    if read_bounded_line(&mut reader, &mut request_line, MAX_REQUEST_LINE_BYTES, request_deadline).is_err() { return; }
    let request = match std::str::from_utf8(&request_line) {
        Ok(line) => line.trim_end_matches(&['\r', '\n'][..]),
        Err(_) => { respond(reader.get_mut(), "400 Bad Request", None); return; }
    };
    let mut parts = request.split_whitespace();
    if parts.next() != Some("POST") || parts.next() != Some("/event") || parts.next() != Some("HTTP/1.1") {
        respond(reader.get_mut(), "404 Not Found", None);
        return;
    }

    let mut content_length = None;
    let mut content_length_seen = false;
    let mut origin: Option<String> = None;
    let mut total_header_bytes = 0usize;
    let mut header_count = 0usize;
    let mut header = Vec::new();
    loop {
        header.clear();
        if read_bounded_line(&mut reader, &mut header, MAX_HEADER_BYTES, request_deadline).is_err() { return; }
        total_header_bytes = total_header_bytes.saturating_add(header.len());
        header_count += 1;
        if total_header_bytes > MAX_HEADER_BYTES || header_count > MAX_HEADER_COUNT {
            respond(reader.get_mut(), "431 Request Header Fields Too Large", None);
            return;
        }
        if header == b"\r\n" || header == b"\n" { break; }
        let Ok(line) = std::str::from_utf8(&header) else {
            respond(reader.get_mut(), "400 Bad Request", None);
            return;
        };
        let Some((name, value)) = line.trim_end_matches(&['\r', '\n'][..]).split_once(':') else {
            respond(reader.get_mut(), "400 Bad Request", None);
            return;
        };
        if name.eq_ignore_ascii_case("transfer-encoding") {
            respond(reader.get_mut(), "400 Bad Request", None);
            return;
        }
        if name.eq_ignore_ascii_case("content-length") {
            if content_length_seen {
                respond(reader.get_mut(), "400 Bad Request", None);
                return;
            }
            content_length_seen = true;
            let Ok(parsed_length) = value.trim().parse::<usize>() else {
                respond(reader.get_mut(), "400 Bad Request", None);
                return;
            };
            content_length = Some(parsed_length);
        }
        if name.eq_ignore_ascii_case("origin") { origin = Some(value.trim().to_string()); }
    }

    // Browser-origin filtering is only a CSRF/CORS mitigation. Native loopback
    // clients can forge this header; it is deliberately not treated as adapter
    // authentication or as evidence for elevating SourceTrust.
    if !origin.as_deref().is_some_and(is_allowed_nui_origin) {
        respond(reader.get_mut(), "403 Forbidden", None);
        return;
    }

    let Some(length) = content_length.filter(|n| *n > 0 && *n <= MAX_BODY_BYTES) else {
        respond(reader.get_mut(), "413 Payload Too Large", origin.as_deref());
        return;
    };
    if !state.allow_request() {
        respond(reader.get_mut(), "429 Too Many Requests", origin.as_deref());
        return;
    }
    let mut body = vec![0u8; length];
    if read_exact_bounded(&mut reader, &mut body, request_deadline).is_err() {
        respond(reader.get_mut(), "400 Bad Request", origin.as_deref());
        return;
    }

    let event: IncomingEvent = match serde_json::from_slice(&body) {
        Ok(event) => event,
        Err(_) => { respond(reader.get_mut(), "400 Bad Request", origin.as_deref()); return; }
    };
    if event.schema_version != 1 || !matches!(event.source.as_str(), "fivem" | "legacy-fivem") {
        respond(reader.get_mut(), "400 Bad Request", origin.as_deref());
        return;
    }
    // Previous adapter messages remain available for legacy damage feedback,
    // but only the explicit current adapter schema may carry driving controls.
    if matches!(event.event.as_str(), "vehicle.state" | "vehicle") && event.source != "fivem" {
        respond(reader.get_mut(), "403 Forbidden", origin.as_deref());
        return;
    }

    match event.event.as_str() {
        "vehicle.state" | "vehicle" => {
            if !event.throttle.is_finite() || !event.brake.is_finite()
                || !(0.0..=1.0).contains(&event.throttle) || !(0.0..=1.0).contains(&event.brake) {
                respond(reader.get_mut(), "400 Bad Request", origin.as_deref());
                return;
            }
            if event.speed_kmh.is_some_and(|v| !v.is_finite() || !(0.0..=600.0).contains(&v))
                || event.rpm.is_some_and(|v| !v.is_finite() || !(0.0..=30_000.0).contains(&v))
                || event.engine_rev_ratio.is_some_and(|v| !v.is_finite() || !(0.0..=1.0).contains(&v))
                || event.gear.is_some_and(|v| !(-1..=16).contains(&v))
                // GTA model hashes are unsigned 32-bit values; some runtimes
                // serialize them as signed i32, others as positive u32.
                || event.vehicle_model_hash.is_some_and(|v| normalize_vehicle_model_hash(v).is_none()) {
                respond(reader.get_mut(), "400 Bad Request", origin.as_deref());
                return;
            }
            if let Err(error) = ingest_normalized_event(event_runtime, state, learning_host, service, "vehicle.state", json!({
                "throttle": event.throttle,
                "brake": event.brake,
                "speed_kmh": event.speed_kmh,
                "rpm": event.rpm,
                "gear": event.gear,
                "vehicle_model_hash": event.vehicle_model_hash,
                "engine_rev_ratio": event.engine_rev_ratio,
                "is_driver": event.is_driver,
                "driving_vehicle": event.driving_vehicle,
                "seated_vehicle": event.seated_vehicle
            })) {
                crate::diagnostics::record("game_bridge", &format!("event_core_rejected error={error}"));
                respond(reader.get_mut(), "422 Unprocessable Entity", origin.as_deref());
                return;
            }
            state.heartbeat();
            telemetry.ingest_bridge_vehicle_state(
                event.source.clone(), event.throttle, event.brake,
                event.speed_kmh, event.rpm, event.gear, event.vehicle_model_hash.and_then(normalize_vehicle_model_hash), event.engine_rev_ratio, event.is_driver && event.driving_vehicle, event.seated_vehicle,
            );
            // Feed only validated, explicitly self-attributed vehicle telemetry to
            // the central learning worker. The adapter remains a data provider;
            // it does not own a learning model or bypass module/global opt-in.
            if event.is_driver && event.driving_vehicle && event.seated_vehicle {
                let timestamp_ms = SystemTime::now().duration_since(UNIX_EPOCH)
                    .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
                    .unwrap_or(0);
                if timestamp_ms != 0 {
                    let observation = LearningObservation {
                        schema_version: LEARNING_DATA_SCHEMA_VERSION,
                        game: GameIdentity {
                            game_id: "gta-v".into(),
                            adapter_id: FIVEM_ADAPTER_ID.into(),
                            adapter_version: "1".into(),
                        },
                        context: LearningEventContext {
                            event_type: "vehicle.telemetry".into(),
                            session_id: "fivem-bridge".into(),
                            timestamp_ms,
                            sequence: state.event_sequence.load(Ordering::Relaxed).saturating_sub(1),
                        },
                        module_id: LearningModuleId::Vehicle,
                        source: DataSource::GameAdapter,
                        quality: 0.90,
                        // The current FiveM adapter is deliberately registered as
                        // Unverified. Preserve that low trust rather than inflating it.
                        confidence: crate::games::event_core::SourceTrust::Unverified.baseline_confidence(),
                        data: ObservationData::Vehicle {
                            speed_mps: event.speed_kmh.map(|value| value / 3.6),
                            engine_rpm: event.rpm,
                            acceleration_mps2: None,
                            lateral_load: None,
                            vehicle_class: None,
                            attribution: VehicleAttribution::SelfVehicle,
                        },
                        feedback: None,
                    };
                    match learning_host.submit_observation(observation) {
                        Ok(crate::learning_engine::SubmitResult::Queued)
                        | Ok(crate::learning_engine::SubmitResult::Disabled) => {}
                        Ok(result) => {
                            crate::diagnostics::record_async(
                                "game_bridge",
                                &format!("learning_observation_not_queued result={result:?}"),
                            );
                        }
                        Err(error) => {
                            crate::diagnostics::record_async(
                                "game_bridge",
                                &format!("learning_observation_rejected error={error}"),
                            );
                        }
                    }
                }
            }
            // Vehicle output is only applied after the shared fusion gate confirms
            // a fresh local self sample. Never let raw adapter input bypass fusion.
            let fused = match telemetry.snapshot() {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    crate::diagnostics::record("game_bridge", &format!("telemetry_snapshot_failed error={error}"));
                    respond(reader.get_mut(), "503 Service Unavailable", origin.as_deref());
                    return;
                }
            };
            let (throttle, brake) = if state.heartbeat_is_fresh()
                && fused.self_learning_authorized
                && fused.fused_telemetry.may_drive_self_haptics
                && fused.attribution.may_drive_self_haptics {
                fused.adaptive_triggers.map(|value|
                    (value.throttle_resistance, value.brake_resistance)
                ).unwrap_or((0.0, 0.0))
            } else { (0.0, 0.0) };
            match service.set_vehicle_trigger_input(throttle, brake) {
                Ok(()) => {
                    respond(reader.get_mut(), "204 No Content", origin.as_deref());
                }
                Err(error) => {
                    crate::diagnostics::record("game_bridge", &format!("vehicle_state_rejected error={error}"));
                    respond(reader.get_mut(), "503 Service Unavailable", origin.as_deref());
                }
            }
        }
        "player.damage" | "damage" => {
            if !matches!(event.source.as_str(), "fivem" | "legacy-fivem") {
                respond(reader.get_mut(), "403 Forbidden", origin.as_deref());
                return;
            }
            if !event.intensity.is_finite() || !(0.0..=1.0).contains(&event.intensity) {
                respond(reader.get_mut(), "400 Bad Request", origin.as_deref());
                return;
            }
            match ingest_normalized_event(
                event_runtime,
                state,
                learning_host,
                service,
                "player.damage",
                json!({ "intensity": event.intensity }),
            ) {
                Ok(submitted) => {
                    crate::diagnostics::record("game_bridge", &format!(
                        "event_accepted source={} type=player.damage haptic_submitted={} peer={}",
                        event.source, submitted, peer.ip()
                    ));
                    respond(reader.get_mut(), "204 No Content", origin.as_deref());
                }
                Err(error) => {
                    crate::diagnostics::record("game_bridge", &format!("event_rejected error={error}"));
                    respond(reader.get_mut(), "422 Unprocessable Entity", origin.as_deref());
                }
            }
        }
        _ => respond(reader.get_mut(), "422 Unprocessable Entity", origin.as_deref()),
    }
}

fn read_bounded_line<R: Read>(
    reader: &mut R,
    line: &mut Vec<u8>,
    limit: usize,
    deadline: Instant,
) -> std::io::Result<()> {
    let mut byte = [0u8; 1];
    loop {
        if Instant::now() >= deadline {
            return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "request deadline exceeded"));
        }
        reader.read_exact(&mut byte)?;
        if Instant::now() >= deadline {
            return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "request deadline exceeded"));
        }
        line.push(byte[0]);
        if line.len() > limit {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "line too long"));
        }
        if byte[0] == b'\n' { return Ok(()); }
    }
}

fn read_exact_bounded<R: Read>(
    reader: &mut R,
    buffer: &mut [u8],
    deadline: Instant,
) -> std::io::Result<()> {
    let mut offset = 0;
    while offset < buffer.len() {
        if Instant::now() >= deadline {
            return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "request deadline exceeded"));
        }
        let count = reader.read(&mut buffer[offset..])?;
        if count == 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "request body ended early"));
        }
        offset += count;
        if Instant::now() >= deadline && offset < buffer.len() {
            return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "request deadline exceeded"));
        }
    }
    Ok(())
}

fn is_allowed_nui_origin(origin: &str) -> bool {
    // Narrow browser CORS policy only. This is not authentication: any native
    // loopback client can forge Origin, so the registered adapter remains
    // SourceTrust::Unverified until a real credential handshake is implemented.
    origin == "https://cfx-nui-fivem-resource"
}

fn respond(stream: &mut TcpStream, status: &str, origin: Option<&str>) {
    let allowed_origin = origin.filter(|value| is_allowed_nui_origin(value));
    let cors = allowed_origin.map(|value| format!("Access-Control-Allow-Origin: {value}\r\nVary: Origin\r\n")).unwrap_or_default();
    let body = if status == "204 No Content" { "" } else { " " };
    let response = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{cors}\r\n{body}", body.len());
    let _ = stream.write_all(response.as_bytes());
}


#[cfg(test)]
mod event_core_tests {
    use super::*;
    use crate::games::event_core::{
        EventQuality, NormalizedGameEvent, SourceTrust,
    };

    #[test]
    fn fivem_adapter_registers_with_the_shared_game_event_contract() {
        let (adapter, _) = adapter_registration();
        let descriptor = adapter.descriptor();
        assert_eq!(descriptor.adapter_id, FIVEM_ADAPTER_ID);
        assert_eq!(descriptor.game_id, "gta-v");
        assert!(descriptor.protocol_versions.contains(&EVENT_SCHEMA_VERSION));
    }

    #[test]
    fn fivem_mapper_only_maps_damage_events_and_caps_unverified_intensity() {
        let accepted = AcceptedGameEvent {
            event: NormalizedGameEvent {
                schema_version: EVENT_SCHEMA_VERSION,
                event_id: Some("fivem-1".into()),
                game_id: "gta-v".into(),
                adapter_id: FIVEM_ADAPTER_ID.into(),
                source_id: "fivem-client".into(),
                sequence: Some(1),
                occurred_at_unix_ms: Some(10_000),
                event_type: "player.damage".into(),
                quality: EventQuality {
                    confidence: 1.0,
                    trust: SourceTrust::Unverified,
                },
                context: EventContext::default(),
                payload: json!({ "intensity": 0.65 }),
            },
            received_at_unix_ms: 10_000,
            effective_confidence: SourceTrust::Unverified.baseline_confidence(),
        };

        let mapped = FiveMEventMapper.map_haptic(&accepted).expect("damage should map");
        assert_eq!(mapped.kind, HapticEventKind::Damage);
        assert!((mapped.intensity - 0.13).abs() < 0.0001);

        let mut vehicle_event = accepted;
        vehicle_event.event.event_type = "vehicle.state".into();
        assert!(FiveMEventMapper.map_haptic(&vehicle_event).is_none());
    }
}

#[cfg(test)]
mod origin_tests {
    use super::{is_allowed_nui_origin, should_reset_vehicle_watchdog, VEHICLE_WATCHDOG};
    use std::time::{Duration, Instant};

    #[test]
    fn watchdog_resets_only_after_a_stale_heartbeat_and_retry_deadline() {
        let now = Instant::now();
        assert!(!should_reset_vehicle_watchdog(Some(now), false, now, now));
        assert!(!should_reset_vehicle_watchdog(Some(now - VEHICLE_WATCHDOG), false, now, now));
        assert!(!should_reset_vehicle_watchdog(Some(now - VEHICLE_WATCHDOG - Duration::from_millis(1)), true, now, now));
        assert!(!should_reset_vehicle_watchdog(Some(now - VEHICLE_WATCHDOG - Duration::from_millis(1)), false, now, now + Duration::from_secs(1)));
        assert!(should_reset_vehicle_watchdog(Some(now - VEHICLE_WATCHDOG - Duration::from_millis(1)), false, now, now));
        assert!(!should_reset_vehicle_watchdog(None, false, now, now));
    }

    #[test]
    fn bridge_readers_reject_an_expired_total_request_deadline() {
        let deadline = Instant::now() - Duration::from_millis(1);
        let mut line = Vec::new();
        let line_error = super::read_bounded_line(
            &mut std::io::Cursor::new(b"POST /event HTTP/1.1\\r\\n"),
            &mut line,
            128,
            deadline,
        ).unwrap_err();
        assert_eq!(line_error.kind(), std::io::ErrorKind::TimedOut);

        let mut body = [0u8; 4];
        let body_error = super::read_exact_bounded(
            &mut std::io::Cursor::new(b"data"),
            &mut body,
            deadline,
        ).unwrap_err();
        assert_eq!(body_error.kind(), std::io::ErrorKind::TimedOut);
    }

    #[test]
    fn browser_origin_filter_accepts_only_the_expected_fivem_nui_origin() {
        assert!(is_allowed_nui_origin("https://cfx-nui-fivem-resource"));
        assert!(!is_allowed_nui_origin("https://cfx-nui-controller-hub"));
        assert!(!is_allowed_nui_origin("https://cfx-nui-unrelated_resource"));
        assert!(!is_allowed_nui_origin("https://example.com"));
        assert!(!is_allowed_nui_origin("https://cfx-nui-resource.example.com"));
        assert!(!is_allowed_nui_origin("https://cfx-nui-resource:443"));
        assert!(!is_allowed_nui_origin("https://cfx-nui-"));
        assert!(!is_allowed_nui_origin("null"));
    }
}


#[cfg(test)]
mod vehicle_hash_tests {
    use super::normalize_vehicle_model_hash;

    #[test]
    fn accepts_signed_and_unsigned_gta_hash_representations() {
        assert_eq!(normalize_vehicle_model_hash(0xB779A091), Some(0xB779A091u32 as i32));
        assert_eq!(normalize_vehicle_model_hash(0xB779A091u32 as i32 as i64), Some(0xB779A091u32 as i32));
    }

    #[test]
    fn rejects_values_outside_the_gta_u32_hash_range() {
        assert_eq!(normalize_vehicle_model_hash(i32::MIN as i64 - 1), None);
        assert_eq!(normalize_vehicle_model_hash(u32::MAX as i64 + 1), None);
    }
}

#[cfg(test)]
mod input_learning_normalization_tests {
    use super::normalized_input_learning_samples;
    use crate::controller::model::ControllerInput;
    use crate::learning_types::InputControl;

    fn sample(left_x: u8, left_y: u8, right_x: u8, right_y: u8, left_trigger: u8, right_trigger: u8) -> ControllerInput {
        let mut input = ControllerInput::neutral();
        input.left_stick_x = left_x;
        input.left_stick_y = left_y;
        input.right_stick_x = right_x;
        input.right_stick_y = right_y;
        input.left_trigger = left_trigger;
        input.right_trigger = right_trigger;
        input
    }

    #[test]
    fn normalizes_stick_centers_and_trigger_endpoints() {
        let samples = normalized_input_learning_samples(&sample(128, 128, 128, 128, 0, 255));
        assert_eq!(samples.len(), 6);
        for (_, control, value) in samples {
            match control {
                InputControl::LeftStickX | InputControl::LeftStickY
                | InputControl::RightStickX | InputControl::RightStickY => {
                    assert!(value.abs() <= 0.01, "stick center should be near zero: {value}");
                }
                InputControl::LeftTrigger => assert_eq!(value, 0.0),
                InputControl::RightTrigger => assert_eq!(value, 1.0),
                InputControl::Button => panic!("button is not part of the six analog channels"),
            }
        }
    }

    #[test]
    fn normalized_analog_channels_stay_inside_their_contract_ranges() {
        let samples = normalized_input_learning_samples(&sample(0, 255, 0, 255, 0, 255));
        for (name, control, value) in samples {
            assert!(value.is_finite(), "{name} must be finite");
            match control {
                InputControl::LeftStickX | InputControl::LeftStickY
                | InputControl::RightStickX | InputControl::RightStickY => {
                    assert!((-1.0..=1.0).contains(&value));
                }
                InputControl::LeftTrigger | InputControl::RightTrigger => {
                    assert!((0.0..=1.0).contains(&value));
                }
                InputControl::Button => panic!("button is not part of the six analog channels"),
            }
        }
    }
}

#[cfg(test)]
mod game_context_tests {
    use super::game_context_from_event;
    use crate::learning_types::GameContextKind;
    use serde_json::json;

    #[test]
    fn vehicle_context_uses_explicit_seated_state() {
        assert_eq!(
            game_context_from_event("vehicle.state", &json!({"seated_vehicle": true})),
            Some(GameContextKind::InVehicle),
        );
        assert_eq!(
            game_context_from_event("vehicle.state", &json!({"seated_vehicle": false})),
            Some(GameContextKind::OnFoot),
        );
    }

    #[test]
    fn missing_or_unrelated_context_is_not_inferred() {
        assert_eq!(game_context_from_event("vehicle.state", &json!({})), None);
        assert_eq!(game_context_from_event("unknown.event", &json!({"seated_vehicle": true})), None);
    }

    #[test]
    fn damage_event_marks_combat_context() {
        assert_eq!(
            game_context_from_event("player.damage", &json!({"intensity": 0.4})),
            Some(GameContextKind::Combat),
        );
    }
}
