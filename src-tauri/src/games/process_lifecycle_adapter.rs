//! Game-independent process lifecycle normalization.
//!
//! This source reports only that a configured process appeared or disappeared.
//! It does not claim that a process is producing gameplay telemetry and never
//! maps lifecycle events to haptics.
use crate::games::event_core::{
    AcceptedGameEvent, AdapterDescriptor, AdapterInput, EventContext, GameAdapter,
    EVENT_SCHEMA_VERSION,
};
use crate::controller::game_event_runtime::GameEventHapticMapper;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;

pub const PROCESS_LIFECYCLE_ADAPTER_ID: &str = "windows.process.lifecycle";
pub const PROCESS_LIFECYCLE_GAME_ID: &str = "local.processes";
const PROCESS_SOURCE_ID: &str = "windows.process.snapshot";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeGameCandidate {
    /// Provisional, installation-scoped identity derived from the verified image path.
    /// It is not a verified title identity and must not authorize learning or capture.
    pub game_id: String,
    pub display_name: String,
    pub executable: String,
    pub image_path: String,
    pub process_id: u32,
    pub process_started_at_100ns: u64,
    pub window_title: String,
    pub identity_state: &'static str,
    pub verified: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub executable: String,
    /// Full image path read from the same verified process handle as the creation time.
    pub image_path: String,
    /// Windows FILETIME creation timestamp (100 ns ticks since 1601-01-01).
    /// Together with PID this distinguishes a process from a later PID reuse.
    pub started_at_100ns: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessLifecycleChange {
    Started(ProcessIdentity),
    Exited(ProcessIdentity),
}

/// Bounded diff state. A PID whose executable changes is treated as an exit
/// followed by a start, protecting against PID reuse.
#[derive(Default)]
pub struct ProcessLifecycleTracker {
    active: BTreeMap<u32, ProcessIdentity>,
    sequence: u64,
}

impl ProcessLifecycleTracker {
    pub fn update(
        &mut self,
        snapshot: impl IntoIterator<Item = ProcessIdentity>,
    ) -> Vec<ProcessLifecycleChange> {
        let mut next = BTreeMap::new();
        for process in snapshot {
            if process.pid != 0 && !process.executable.is_empty() {
                next.entry(process.pid).or_insert(process);
            }
        }

        let mut changes = Vec::new();
        for (pid, process) in &self.active {
            if next.get(pid) != Some(process) {
                changes.push(ProcessLifecycleChange::Exited(process.clone()));
            }
        }
        for (pid, process) in &next {
            if self.active.get(pid) != Some(process) {
                changes.push(ProcessLifecycleChange::Started(process.clone()));
            }
        }
        self.active = next;
        changes
    }

    /// Apply only complete process snapshots. Errors leave the last confirmed
    /// active set untouched so transient access failures cannot emit false exits.
    pub fn update_if_complete(
        &mut self,
        snapshot: Result<Vec<ProcessIdentity>, String>,
    ) -> Result<Vec<ProcessLifecycleChange>, String> {
        snapshot.map(|processes| self.update(processes))
    }

    pub fn into_adapter_inputs(
        &mut self,
        changes: impl IntoIterator<Item = ProcessLifecycleChange>,
        occurred_at_unix_ms: u64,
    ) -> Vec<AdapterInput> {
        changes.into_iter().map(|change| {
            self.sequence = self.sequence.saturating_add(1);
            let (event_type, process) = match change {
                ProcessLifecycleChange::Started(process) => ("process.started", process),
                ProcessLifecycleChange::Exited(process) => ("process.exited", process),
            };
            AdapterInput {
                event_id: Some(format!("process-{}-{}-{}", process.pid, self.sequence, occurred_at_unix_ms)),
                source_id: PROCESS_SOURCE_ID.into(),
                sequence: Some(self.sequence),
                occurred_at_unix_ms: Some(occurred_at_unix_ms),
                event_type: event_type.into(),
                confidence: 1.0,
                context: EventContext::default(),
                payload: json!({
                    "pid": process.pid,
                    "executable": process.executable,
                    "process_start_time_100ns": process.started_at_100ns,
                }),
            }
        }).collect()
    }
}

pub struct ProcessLifecycleAdapter;

impl GameAdapter for ProcessLifecycleAdapter {
    fn descriptor(&self) -> AdapterDescriptor {
        AdapterDescriptor {
            adapter_id: PROCESS_LIFECYCLE_ADAPTER_ID.into(),
            game_id: PROCESS_LIFECYCLE_GAME_ID.into(),
            protocol_versions: vec![EVENT_SCHEMA_VERSION],
        }
    }
}

/// Process lifecycle is context only; it must never trigger controller output.
pub struct ProcessLifecycleNoHaptics;

impl GameEventHapticMapper for ProcessLifecycleNoHaptics {
    fn map_haptic(&self, _accepted: &AcceptedGameEvent) -> Option<crate::controller::game_event_runtime::HapticEventMapping> {
        None
    }
}

pub fn adapter_registration() -> (Arc<dyn GameAdapter>, Arc<dyn GameEventHapticMapper>) {
    (Arc::new(ProcessLifecycleAdapter), Arc::new(ProcessLifecycleNoHaptics))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, executable: &str) -> ProcessIdentity {
        ProcessIdentity { pid, executable: executable.into(), image_path: String::new(), started_at_100ns: 1 }
    }

    #[test]
    fn emits_only_new_processes_and_exits() {
        let mut tracker = ProcessLifecycleTracker::default();
        assert_eq!(
            tracker.update([process(10, "game.exe")]),
            vec![ProcessLifecycleChange::Started(process(10, "game.exe"))],
        );
        assert!(tracker.update([process(10, "game.exe")]).is_empty());
        assert_eq!(
            tracker.update([]),
            vec![ProcessLifecycleChange::Exited(process(10, "game.exe"))],
        );
    }

    #[test]
    fn incomplete_snapshot_preserves_last_confirmed_process_context() {
        let mut tracker = ProcessLifecycleTracker::default();
        assert_eq!(
            tracker.update([process(10, "game.exe")]),
            vec![ProcessLifecycleChange::Started(process(10, "game.exe"))],
        );

        assert!(tracker.update_if_complete(Err("simulated access denied".into())).is_err());
        assert!(tracker.update_if_complete(Ok(vec![process(10, "game.exe")])).unwrap().is_empty());
        assert_eq!(
            tracker.update_if_complete(Ok(Vec::new())).unwrap(),
            vec![ProcessLifecycleChange::Exited(process(10, "game.exe"))],
        );
    }

    #[test]
    fn treats_pid_reuse_as_exit_then_start() {
        let mut tracker = ProcessLifecycleTracker::default();
        tracker.update([process(10, "old.exe")]);
        assert_eq!(
            tracker.update([process(10, "new.exe")]),
            vec![
                ProcessLifecycleChange::Exited(process(10, "old.exe")),
                ProcessLifecycleChange::Started(process(10, "new.exe")),
            ],
        );
    }

    #[test]
    fn detects_pid_reuse_when_executable_name_is_unchanged() {
        let mut tracker = ProcessLifecycleTracker::default();
        tracker.update([ProcessIdentity {
            pid: 10,
            executable: "game.exe".into(),
            image_path: String::new(),
            started_at_100ns: 100,
        }]);

        assert_eq!(
            tracker.update([ProcessIdentity {
                pid: 10,
                executable: "game.exe".into(),
                image_path: String::new(),
                started_at_100ns: 200,
            }]),
            vec![
                ProcessLifecycleChange::Exited(ProcessIdentity {
                    pid: 10,
                    executable: "game.exe".into(),
                    image_path: String::new(),
                    started_at_100ns: 100,
                }),
                ProcessLifecycleChange::Started(ProcessIdentity {
                    pid: 10,
                    executable: "game.exe".into(),
                    image_path: String::new(),
                    started_at_100ns: 200,
                }),
            ],
        );
    }

    #[test]
    fn ignores_zero_pid_and_empty_executable() {
        let mut tracker = ProcessLifecycleTracker::default();
        assert!(tracker.update([process(0, "system.exe"), process(11, "")]).is_empty());
    }

    #[test]
    fn emits_monotonic_ordered_adapter_inputs() {
        let mut tracker = ProcessLifecycleTracker::default();
        let changes = tracker.update([process(42, "game.exe")]);
        let inputs = tracker.into_adapter_inputs(changes, 50_000);
        assert_eq!(inputs.len(), 1);
        assert_eq!(inputs[0].event_type, "process.started");
        assert_eq!(inputs[0].sequence, Some(1));
        assert_eq!(inputs[0].occurred_at_unix_ms, Some(50_000));
        assert_eq!(inputs[0].payload["pid"], 42);
    }

    #[test]
    fn process_lifecycle_event_reaches_shared_event_core_without_haptics() {
        let service = crate::controller::ControllerService::new()
            .expect("controller service should initialize");
        let runtime = crate::controller::game_event_runtime::GameEventRuntime::new(service);
        let (adapter, mapper) = adapter_registration();
        runtime.register_adapter(
            adapter,
            crate::games::event_core::SourceTrust::LocalProcess,
            mapper,
        ).expect("process adapter should register");

        let mut tracker = ProcessLifecycleTracker::default();
        let changes = tracker.update([process(77, "sample-game.exe")]);
        let mut inputs = tracker.into_adapter_inputs(changes, 60_000);
        let result = runtime.ingest(
            PROCESS_LIFECYCLE_ADAPTER_ID,
            inputs.remove(0),
            60_000,
        ).expect("process event should pass Event Core validation");

        assert_eq!(result.accepted.event.event_type, "process.started");
        assert_eq!(result.accepted.event.quality.trust, crate::games::event_core::SourceTrust::LocalProcess);
        assert!(!result.haptic_submitted);
        assert!(result.haptic_error.is_none());
    }

    #[test]
    fn lifecycle_mapper_never_requests_haptics() {
        let mapper = ProcessLifecycleNoHaptics;
        let event = AcceptedGameEvent {
            event: crate::games::event_core::NormalizedGameEvent {
                schema_version: EVENT_SCHEMA_VERSION,
                event_id: None,
                game_id: PROCESS_LIFECYCLE_GAME_ID.into(),
                adapter_id: PROCESS_LIFECYCLE_ADAPTER_ID.into(),
                source_id: PROCESS_SOURCE_ID.into(),
                sequence: None,
                occurred_at_unix_ms: None,
                event_type: "process.started".into(),
                quality: crate::games::event_core::EventQuality::default(),
                context: EventContext::default(),
                payload: json!({}),
            },
            received_at_unix_ms: 50_000,
            effective_confidence: 0.55,
        };
        assert!(mapper.map_haptic(&event).is_none());
    }
}


/// Return the foreground application as an unverified runtime candidate.
/// This is intentionally separate from profile matching and never enables
/// capture, controller routing or learning by itself.
#[cfg(windows)]
pub fn detect_foreground_game_candidate() -> Result<Option<RuntimeGameCandidate>, String> {
    windows_source::foreground_game_candidate()
}

#[cfg(not(windows))]
pub fn detect_foreground_game_candidate() -> Result<Option<RuntimeGameCandidate>, String> {
    Ok(None)
}

fn provisional_game_id(image_path: &str) -> String {
    // Stable FNV-1a identity for the same installed executable path. This is
    // deliberately provisional: paths cannot prove that two installs are the
    // same title, and the identifier must not be treated as verified metadata.
    let normalized = image_path.replace('/', "\\").to_ascii_lowercase();
    let mut hash = 0xcbf29ce484222325u64;
    for byte in normalized.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("runtime-exe-{hash:016x}")
}

#[cfg(test)]
mod runtime_identity_tests {
    use super::provisional_game_id;

    #[test]
    fn provisional_identity_is_stable_across_path_case_and_separator_changes() {
        assert_eq!(
            provisional_game_id(r"C:\Games\Example\Game.exe"),
            provisional_game_id("c:/games/example/game.EXE"),
        );
    }

    #[test]
    fn different_installation_paths_do_not_collapse_to_one_identity() {
        assert_ne!(
            provisional_game_id(r"C:\Games\Example\Game.exe"),
            provisional_game_id(r"D:\Games\Example\Game.exe"),
        );
    }
}

#[cfg(windows)]
pub fn process_identity_is_current(process_id: u32, started_at_100ns: u64) -> bool {
    windows_source::process_identity_is_current(process_id, started_at_100ns)
}

#[cfg(windows)]
mod windows_source {
    use super::*;
    use crate::controller::game_event_runtime::GameEventRuntime;
    use crate::games::event_core::SourceTrust;
    use std::collections::HashSet;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const MAX_PATH: usize = 260;
    const POLL_INTERVAL: Duration = Duration::from_secs(2);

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

    #[link(name = "user32")]
    extern "system" {
        fn GetForegroundWindow() -> *mut c_void;
        fn GetWindowThreadProcessId(window: *mut c_void, process_id: *mut u32) -> u32;
        fn IsWindowVisible(window: *mut c_void) -> i32;
        fn GetWindowTextW(window: *mut c_void, text: *mut u16, max_count: i32) -> i32;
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

    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    pub(super) fn process_identity_is_current(process_id: u32, started_at_100ns: u64) -> bool {
        process_identity_details(process_id).is_some_and(|(created_at, _)| created_at == started_at_100ns)
    }

    pub(super) fn foreground_game_candidate() -> Result<Option<RuntimeGameCandidate>, String> {
        let window = unsafe { GetForegroundWindow() };
        if window.is_null() || unsafe { IsWindowVisible(window) } == 0 {
            return Ok(None);
        }

        let mut process_id = 0u32;
        if unsafe { GetWindowThreadProcessId(window, &mut process_id) } == 0
            || process_id == 0
            || process_id == std::process::id()
        {
            return Ok(None);
        }

        let mut title_buffer = [0u16; 1024];
        let title_length = unsafe {
            GetWindowTextW(window, title_buffer.as_mut_ptr(), title_buffer.len() as i32)
        };
        let window_title = if title_length > 0 {
            String::from_utf16_lossy(&title_buffer[..title_length as usize])
                .chars()
                .filter(|character| !character.is_control())
                .take(256)
                .collect::<String>()
                .trim()
                .to_string()
        } else {
            String::new()
        };

        let Some((started_at_100ns, image_path)) = process_identity_details(process_id) else {
            // Foreground process can exit between window lookup and OpenProcess.
            // Treat that race as no candidate, not as a detection failure.
            return Ok(None);
        };
        let path = std::path::Path::new(&image_path);
        let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
            return Ok(None);
        };
        let executable = file_name.to_string();
        let normalized_name = executable.to_ascii_lowercase();
        if is_non_game_shell_process(&normalized_name) {
            return Ok(None);
        }
        let display_name = path.file_stem()
            .and_then(|name| name.to_str())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(&executable)
            .to_string();

        Ok(Some(RuntimeGameCandidate {
            game_id: provisional_game_id(&image_path),
            display_name,
            executable,
            image_path,
            process_id,
            process_started_at_100ns: started_at_100ns,
            window_title,
            identity_state: "provisional",
            verified: false,
        }))
    }

    fn is_non_game_shell_process(executable: &str) -> bool {
        matches!(
            executable,
            "explorer.exe"
                | "searchhost.exe"
                | "startmenuexperiencehost.exe"
                | "shellexperiencehost.exe"
                | "textinputhost.exe"
                | "lockapp.exe"
                | "dwm.exe"
                | "taskmgr.exe"
                | "applicationframehost.exe"
                | "systemsettings.exe"
                | "ctfmon.exe"
                | "widgets.exe"
                | "widgetservice.exe"
                | "steam.exe"
                | "epicgameslauncher.exe"
                | "galaxyclient.exe"
                | "xboxpcapp.exe"
                | "battle.net.exe"
                | "ubisoftconnect.exe"
                | "eadesktop.exe"
                | "riotclientux.exe"
                | "riotclientservices.exe"
        )
    }

    /// Read the creation time and image path through the same process handle.
    /// A Toolhelp snapshot can outlive its process: if Windows reuses that PID
    /// before OpenProcess, combining the snapshot's old executable name with
    /// the new process's creation time would manufacture a false identity.
    fn process_identity_details(process_id: u32) -> Option<(u64, String)> {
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
        unsafe { CloseHandle(handle); }

        if times_ok == 0 || image_ok == 0 || image_length == 0 || image_length as usize > image.len() {
            return None;
        }
        let executable_path = String::from_utf16_lossy(&image[..image_length as usize]);
        Some((
            ((creation.high as u64) << 32) | creation.low as u64,
            executable_path,
        ))
    }

    fn snapshot_name_matches(snapshot_name: &str, actual_path: &str) -> bool {
        std::path::Path::new(actual_path)
            .file_name()
            .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case(snapshot_name))
    }

    #[cfg(test)]
    mod identity_tests {
        use super::snapshot_name_matches;

        #[test]
        fn snapshot_executable_must_match_the_opened_process_image() {
            assert!(snapshot_name_matches(
                "FiveM_b3095_GTAProcess.exe",
                r"C:\Games\FiveM_b3095_GTAProcess.exe",
            ));
            assert!(!snapshot_name_matches(
                "FiveM_b3095_GTAProcess.exe",
                r"C:\Games\unrelated.exe",
            ));
        }
    }

    pub(super) fn snapshot_processes(executable_names: impl IntoIterator<Item = String>) -> Result<Vec<ProcessIdentity>, String> {
        let tracked = executable_names.into_iter().map(|name| name.to_ascii_lowercase()).collect::<HashSet<_>>();
        enumerate_processes(&tracked)
    }

    fn matches_tracked_executable(tracked: &HashSet<String>, executable: &str) -> bool {
        let normalized = executable.to_ascii_lowercase();
        tracked.contains(&normalized) || tracked.iter().any(|pattern| {
            (pattern.contains('*') || pattern.contains("xxxx"))
                && crate::games::profile::executable_matches(pattern, &normalized)
        })
    }

    fn enumerate_processes(tracked: &HashSet<String>) -> Result<Vec<ProcessIdentity>, String> {
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot as isize == -1 {
            return Err(std::io::Error::last_os_error().to_string());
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

        let mut processes = Vec::new();
        let mut ok = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
        while ok {
            let end = entry.executable.iter().position(|unit| *unit == 0).unwrap_or(MAX_PATH);
            let executable = String::from_utf16_lossy(&entry.executable[..end]);
            if !executable.is_empty() {
                // A PID plus executable name is not a stable process identity:
                // Windows can reuse both after a process exits between polls.
                // Skip processes whose creation time cannot be verified rather
                // than silently treating an ambiguous identity as trustworthy.
                if matches_tracked_executable(tracked, &executable) {
                    let Some((started_at_100ns, actual_path)) = process_identity_details(entry.process_id) else {
                        // A configured game process exists in the Toolhelp snapshot
                        // but its identity could not be verified. Treat the whole
                        // snapshot as incomplete; never infer that a previously
                        // active game exited because OpenProcess was denied/raced.
                        unsafe { CloseHandle(snapshot); }
                        return Err(format!("Process identity for tracked executable '{executable}' (PID {}) could not be verified.", entry.process_id));
                    };
                    // The PID may have been reused after Toolhelp captured its
                    // executable name. Require the opened process image to match
                    // that snapshot entry before granting profile consent.
                    if !snapshot_name_matches(&executable, &actual_path) {
                        unsafe { CloseHandle(snapshot); }
                        return Err(format!("Process identity changed during snapshot for PID {}.", entry.process_id));
                    }
                    processes.push(ProcessIdentity {
                        pid: entry.process_id,
                        executable,
                        image_path: actual_path,
                        started_at_100ns,
                    });
                }
            }
            ok = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
        }
        let last_error = std::io::Error::last_os_error();
        unsafe { CloseHandle(snapshot); }
        // ERROR_NO_MORE_FILES is the only normal end condition. Returning a
        // partial snapshot would falsely report every omitted process as exited.
        if last_error.raw_os_error().unwrap_or(0) != 18 {
            return Err(last_error.to_string());
        }
        Ok(processes)
    }

    fn unix_time_ms() -> u64 {
        SystemTime::now().duration_since(UNIX_EPOCH)
            .unwrap_or_default().as_millis().min(u64::MAX as u128) as u64
    }

    pub struct ProcessLifecycleMonitor {
        stop: Arc<AtomicBool>,
        worker: Option<JoinHandle<()>>,
        tracked: Arc<std::sync::RwLock<HashSet<String>>>,
    }

    impl ProcessLifecycleMonitor {
        /// Replace the executable allowlist without restarting the polling worker.
        /// The next complete snapshot reconciles newly added and removed names.
        pub fn update_executable_names(&self, executable_names: impl IntoIterator<Item = String>) {
            let tracked = executable_names.into_iter()
                .map(|name| name.to_ascii_lowercase())
                .filter(|name| !name.is_empty())
                .collect::<HashSet<_>>();
            *self.tracked.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = tracked;
        }
    }

    impl ProcessLifecycleMonitor {
        pub fn start(
            runtime: Arc<GameEventRuntime>,
            executable_names: impl IntoIterator<Item = String>,
        ) -> Result<Self, String> {
            Self::start_with_observer(runtime, executable_names, Arc::new(|_| {}))
        }

        /// Starts process tracking and forwards lifecycle changes to a session
        /// owner. The observer runs on this background worker, never on HID.
        pub fn start_with_observer(
            runtime: Arc<GameEventRuntime>,
            executable_names: impl IntoIterator<Item = String>,
            observer: Arc<dyn Fn(ProcessLifecycleChange) + Send + Sync>,
        ) -> Result<Self, String> {
            let tracked = Arc::new(std::sync::RwLock::new(
                executable_names.into_iter()
                    .map(|name| name.to_ascii_lowercase())
                    .filter(|name| !name.is_empty())
                    .collect::<HashSet<_>>(),
            ));
            let stop = Arc::new(AtomicBool::new(false));
            let worker_stop = stop.clone();
            let worker_tracked = Arc::clone(&tracked);
            let worker = thread::Builder::new()
                .name("process-lifecycle".into())
                .spawn(move || {
                    let mut tracker = ProcessLifecycleTracker::default();
                    // Do not emit "started" events until a complete baseline
                    // snapshot has succeeded. A transient Toolhelp failure must
                    // never turn all already-running games into false starts.
                    let baseline = loop {
                        if worker_stop.load(Ordering::Acquire) {
                            return;
                        }
                        let baseline_allowlist = worker_tracked.read()
                            .unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
                        match enumerate_processes(&baseline_allowlist) {
                            Ok(snapshot) => break (snapshot, baseline_allowlist),
                            Err(_) => {
                                for _ in 0..20 {
                                    if worker_stop.load(Ordering::Acquire) {
                                        return;
                                    }
                                    thread::sleep(Duration::from_millis(100));
                                }
                            }
                        }
                    };
                    let (baseline, baseline_allowlist) = baseline;
                    let baseline = baseline.into_iter()
                        .filter(|process| matches_tracked_executable(&baseline_allowlist, &process.executable))
                        .collect::<Vec<_>>();
                    // Existing processes establish the initial session state but
                    // do not create synthetic process.started Event Core events.
                    for process in &baseline {
                        observer(ProcessLifecycleChange::Started(process.clone()));
                    }
                    let _ = tracker.update(baseline);
                    let mut active_allowlist = baseline_allowlist;

                    while !worker_stop.load(Ordering::Acquire) {
                        let mut waited = Duration::ZERO;
                        while waited < POLL_INTERVAL && !worker_stop.load(Ordering::Acquire) {
                            let slice = Duration::from_millis(100);
                            thread::sleep(slice);
                            waited += slice;
                        }
                        if worker_stop.load(Ordering::Acquire) {
                            break;
                        }
                        let current_allowlist = worker_tracked.read()
                            .unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
                        // An access-denied/raced configured process makes this
                        // poll incomplete. Keep the last confirmed tracker state.
                        let Ok(snapshot) = enumerate_processes(&current_allowlist) else {
                            continue;
                        };
                        let current_processes = snapshot.into_iter()
                            .filter(|process| matches_tracked_executable(&current_allowlist, &process.executable))
                            .collect::<Vec<_>>();
                        if current_allowlist != active_allowlist {
                            // A profile edit changes what we track; it does not
                            // mean the old processes actually exited. Rebaseline
                            // silently for Event Core and refresh session context.
                            active_allowlist = current_allowlist;
                            // Keep the source sequence monotonic across profile
                            // edits. Refresh session context for both additions
                            // and removals, but do not publish synthetic process
                            // lifecycle events to Event Core for a filter change.
                            for change in tracker.update_if_complete(Ok(current_processes)).unwrap_or_default() {
                                observer(change);
                            }
                            continue;
                        }
                        let changes = tracker.update_if_complete(Ok(current_processes)).unwrap_or_default();
                        let now = unix_time_ms();
                        for change in &changes {
                            observer(change.clone());
                        }
                        for input in tracker.into_adapter_inputs(changes, now) {
                            // This worker is independent of HID input/output. A
                            // failed or stale event is dropped rather than retried.
                            let _ = runtime.ingest(PROCESS_LIFECYCLE_ADAPTER_ID, input, now);
                        }
                    }
                })
                .map_err(|error| format!("process lifecycle worker could not start: {error}"))?;
            Ok(Self { stop, worker: Some(worker), tracked })
        }
    }

    impl Drop for ProcessLifecycleMonitor {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
    }
}

#[cfg(windows)]
pub use windows_source::ProcessLifecycleMonitor;

#[cfg(windows)]
pub fn enumerate_running_processes(executable_names: impl IntoIterator<Item = String>) -> Result<Vec<ProcessIdentity>, String> {
    windows_source::snapshot_processes(executable_names)
}


