//! Explicit host lifecycle for the universal Learning Engine.
//!
//! The worker exists only while the user has enabled learning. It sleeps on a
//! bounded wake channel between event batches and never polls on a timer.
use crate::learning_engine::{
    LearningEngine, LearningIngress, ProcessResult, SubmitResult, MAX_BATCH_SIZE, MAX_STORE_BYTES,
};
use crate::learning_modules::LearningModuleManager;
use crate::learning_types::{LearningModelKey, LearningModuleId, LearningObservation};
use crate::learning_vehicle::{VehicleProfileMatch, VehicleProfileRole, VehicleProfileScope, VehicleProfileStore};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

const HOST_DISABLED: u8 = 0;
const HOST_ENABLED: u8 = 1;
const HOST_PAUSED: u8 = 2;
const HOST_ERROR: u8 = 3;

#[derive(Clone)]
pub struct LearningHost {
    inner: Arc<LearningHostInner>,
}

struct LearningHostInner {
    state: Arc<AtomicU8>,
    last_error: Arc<Mutex<Option<String>>>,
    // Serialize full enable/disable transitions, including joining the old worker.
    // Without this guard, a concurrent enable could race the previous worker's final store write.
    transition: Mutex<()>,
    lifecycle: Mutex<WorkerLifecycle>,
    modules: Arc<LearningModuleManager>,
    vehicle_profiles: Arc<Mutex<VehicleProfileStore>>,
}

#[derive(Default)]
struct WorkerLifecycle {
    worker: Option<JoinHandle<()>>,
    ingress: Option<LearningIngress>,
    stop: Option<Arc<AtomicBool>>,
}

impl Default for LearningHost {
    fn default() -> Self {
        Self {
            inner: Arc::new(LearningHostInner {
                state: Arc::new(AtomicU8::new(HOST_DISABLED)),
                last_error: Arc::new(Mutex::new(None)),
                transition: Mutex::new(()),
                lifecycle: Mutex::new(WorkerLifecycle::default()),
                modules: Arc::new(LearningModuleManager::new()),
                vehicle_profiles: Arc::new(Mutex::new(VehicleProfileStore::default())),
            }),
        }
    }
}

impl LearningHost {
    /// Start or stop learning only in response to an explicit user action.
    pub fn set_enabled(&self, enabled: bool, store_path: PathBuf) -> Result<(), String> {
        if enabled {
            self.start(store_path)
        } else {
            self.stop()
        }
    }

    /// Enable or disable one learning module without changing the others.
    pub fn set_module_enabled(&self, module: LearningModuleId, enabled: bool) {
        self.inner.modules.set_enabled(module, enabled);
        if !enabled {
            if let Some(ingress) = self.ingress() {
                ingress.discard_module(module);
            }
        }
    }

    pub fn module_enabled(&self, module: LearningModuleId) -> bool {
        self.inner.modules.is_enabled(module)
    }

    /// Validate and resolve an observation to its isolated game/module model.
    pub fn admit_observation(&self, observation: &LearningObservation) -> Result<LearningModelKey, &'static str> {
        self.inner.modules.admit(observation)
    }

    /// Admit and enqueue a typed observation through the same bounded worker used
    /// by Haptic Learning. The producer never performs model updates itself.
    pub fn submit_observation(&self, observation: LearningObservation) -> Result<crate::learning_engine::SubmitResult, &'static str> {
        let model_key = self.admit_observation(&observation)?;
        let ingress = self.ingress().ok_or("Learning worker is not running.")?;
        Ok(ingress.submit_typed(observation, &model_key))
    }

    /// Replace the validated central vehicle-profile store during startup migration.
    pub fn set_vehicle_profiles(&self, store: VehicleProfileStore) -> Result<(), String> {
        store.validate().map_err(str::to_owned)?;
        let mut current = self.inner.vehicle_profiles.lock()
            .map_err(|_| "Vehicle profile store lock is unavailable".to_string())?;
        *current = store;
        Ok(())
    }

    pub fn vehicle_profiles(&self) -> Result<VehicleProfileStore, String> {
        self.inner.vehicle_profiles.lock().map(|store| store.clone())
            .map_err(|_| "Vehicle profile store lock is unavailable".to_string())
    }

    pub fn label_vehicle_profile(
        &self, game_id: &str, adapter_id: &str, role: VehicleProfileRole,
        label: &str, features: [f32; 7], confidence: f32,
    ) -> Result<SubmitResult, String> {
        if !self.module_enabled(LearningModuleId::Vehicle) {
            return Err("Vehicle Learning module is disabled.".into());
        }
        let ingress = self.ingress().ok_or("Learning worker is not running.")?;
        Ok(ingress.submit_vehicle_label(VehicleProfileScope {
            game_id: game_id.to_owned(), adapter_id: adapter_id.to_owned(), role,
        }, label.to_owned(), features, confidence))
    }

    pub fn classify_vehicle_profile(
        &self, game_id: &str, adapter_id: &str, role: VehicleProfileRole,
        features: [f32; 7],
    ) -> Result<VehicleProfileMatch, String> {
        let store = self.inner.vehicle_profiles.lock()
            .map_err(|_| "Vehicle profile store lock is unavailable".to_string())?;
        Ok(store.classify(&VehicleProfileScope {
            game_id: game_id.to_owned(), adapter_id: adapter_id.to_owned(), role,
        }, features))
    }

    pub fn state_label(&self) -> &'static str {
        match self.inner.state.load(Ordering::Acquire) {
            HOST_ENABLED => "enabled",
            HOST_PAUSED => "paused",
            HOST_ERROR => "error",
            _ => "disabled",
        }
    }

    pub fn last_error(&self) -> Option<String> {
        self.inner.last_error.lock().ok().and_then(|error| error.clone())
    }

    /// The controller service attaches this ingress when the user explicitly
    /// enables learning. Accepted universal events reach it only after their
    /// correlated haptic command receives an actual HID completion.
    pub fn ingress(&self) -> Option<LearningIngress> {
        self.inner.lifecycle.lock().ok()?.ingress.clone()
    }

    fn start(&self, store_path: PathBuf) -> Result<(), String> {
        let _transition = self.inner.transition.lock()
            .map_err(|_| "Learning transition lock is unavailable".to_string())?;
        let mut lifecycle = self.inner.lifecycle.lock()
            .map_err(|_| "Learning lifecycle lock is unavailable".to_string())?;

        if lifecycle.worker.as_ref().is_some_and(|worker| !worker.is_finished()) {
            return Ok(());
        }
        if let Some(finished) = lifecycle.worker.take() {
            let _ = finished.join();
        }
        lifecycle.ingress = None;
        lifecycle.stop = None;

        if let Ok(mut error) = self.inner.last_error.lock() {
            *error = None;
        }

        let (mut engine, ingress, receiver) = LearningEngine::new_with_shared_modules(
            Arc::clone(&self.inner.vehicle_profiles),
            Some(Arc::clone(&self.inner.modules)),
        );
        if let Err(error) = load_store(&mut engine, &store_path) {
            if let Ok(mut last) = self.inner.last_error.lock() {
                *last = Some(error.clone());
            }
            self.inner.state.store(HOST_ERROR, Ordering::Release);
            return Err(error);
        }
        engine.set_enabled(true);

        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let state = Arc::clone(&self.inner.state);
        let last_error = Arc::clone(&self.inner.last_error);
        let panic_state = Arc::clone(&state);
        let panic_error = Arc::clone(&last_error);
        let panic_ingress = ingress.clone();
        let worker_path = store_path.clone();

        self.inner.state.store(HOST_ENABLED, Ordering::Release);
        let worker = match thread::Builder::new()
            .name("controller-hub-learning".into())
            .spawn(move || {
                // Keep background learning below normal application priority so it
                // cannot compete aggressively with controller input or haptics.
                if let Err(error) = set_worker_priority() {
                    panic_ingress.disable_after_worker_failure();
                    if let Ok(mut last) = panic_error.lock() {
                        *last = Some(format!("Learning worker priority could not be lowered: {error}"));
                    }
                    panic_state.store(HOST_ERROR, Ordering::Release);
                    return;
                }
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run_worker(engine, receiver, worker_stop, worker_path, state, last_error);
                }));
                if result.is_err() {
                    panic_ingress.disable_after_worker_failure();
                    if let Ok(mut error) = panic_error.lock() {
                        *error = Some("Learning worker terminated after an internal panic".into());
                    }
                    panic_state.store(HOST_ERROR, Ordering::Release);
                }
            }) {
            Ok(worker) => worker,
            Err(error) => {
                let message = format!("Learning worker could not be started: {error}");
                if let Ok(mut last) = self.inner.last_error.lock() {
                    *last = Some(message.clone());
                }
                self.inner.state.store(HOST_ERROR, Ordering::Release);
                return Err(message);
            }
        };

        lifecycle.worker = Some(worker);
        lifecycle.ingress = Some(ingress);
        lifecycle.stop = Some(stop);
        Ok(())
    }

    fn stop(&self) -> Result<(), String> {
        let _transition = self.inner.transition.lock()
            .map_err(|_| "Learning transition lock is unavailable".to_string())?;
        let worker = {
            let mut lifecycle = self.inner.lifecycle.lock()
                .map_err(|_| "Learning lifecycle lock is unavailable".to_string())?;
            if let Some(stop) = lifecycle.stop.as_ref() {
                stop.store(true, Ordering::Release);
            }
            if let Some(ingress) = lifecycle.ingress.as_ref() {
                ingress.wake_worker();
            }
            lifecycle.ingress = None;
            lifecycle.stop = None;
            lifecycle.worker.take()
        };

        if let Some(worker) = worker {
            worker.join().map_err(|_| {
                self.inner.state.store(HOST_ERROR, Ordering::Release);
                "Learning worker terminated unexpectedly".to_string()
            })?;
        }
        if self.inner.state.load(Ordering::Acquire) != HOST_ERROR {
            self.inner.state.store(HOST_DISABLED, Ordering::Release);
        }
        Ok(())
    }
}

impl Drop for LearningHostInner {
    fn drop(&mut self) {
        let lifecycle = match self.lifecycle.get_mut() {
            Ok(lifecycle) => lifecycle,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(stop) = lifecycle.stop.as_ref() {
            stop.store(true, Ordering::Release);
        }
        if let Some(ingress) = lifecycle.ingress.as_ref() {
            ingress.wake_worker();
        }
        if let Some(worker) = lifecycle.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(windows)]
fn set_worker_priority() -> std::io::Result<()> {
    use std::ffi::c_void;
    const THREAD_PRIORITY_BELOW_NORMAL: i32 = -1;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThread() -> *mut c_void;
        fn SetThreadPriority(thread: *mut c_void, priority: i32) -> i32;
    }

    let result = unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL)
    };
    if result == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn set_worker_priority() -> std::io::Result<()> {
    Ok(())
}

fn run_worker(
    mut engine: LearningEngine,
    receiver: Receiver<()>,
    stop: Arc<AtomicBool>,
    store_path: PathBuf,
    state: Arc<AtomicU8>,
    last_error: Arc<Mutex<Option<String>>>,
) {
    let mut paused = false;
    let mut dirty = false;
    let mut last_persist = std::time::Instant::now();
    const AUTOSAVE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

    // Establish the thread CPU baseline before the first event can be processed.
    match engine.process_pending_measured(1) {
        ProcessResult::Processed(0) => {}
        ProcessResult::ResourceLimitReached | ProcessResult::InvalidResourceSample | ProcessResult::Paused => {
            paused = true;
        }
        _ => {}
    }
    if !paused {
        thread::sleep(std::time::Duration::from_millis(100));
    }

    // The worker blocks on the wake channel. A 30-second timeout is used only
    // for dirty-model autosave; it is not an event polling loop. Busy sessions
    // also check elapsed time after each drained batch so continuous input does
    // not postpone persistence indefinitely.
    'worker: while !paused {
        match receiver.recv_timeout(AUTOSAVE_INTERVAL) {
            Ok(()) => {
                // The service detaches producers before signalling stop. Drain
                // every already-accepted item before the final atomic save.
                let mut first_attempt = true;
                loop {
                    match engine.process_pending_measured(MAX_BATCH_SIZE) {
                        ProcessResult::Processed(count) if count == MAX_BATCH_SIZE => {
                            dirty = true;
                            continue;
                        }
                        ProcessResult::Processed(0) if first_attempt => {
                            first_attempt = false;
                            continue;
                        }
                        ProcessResult::Processed(count) => {
                            dirty |= count > 0;
                            break;
                        }
                        ProcessResult::QueueBusy => break,
                        ProcessResult::ResourceLimitReached
                        | ProcessResult::InvalidResourceSample
                        | ProcessResult::Paused => {
                            paused = true;
                            break 'worker;
                        }
                        ProcessResult::Disabled => break 'worker,
                    }
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }

        if dirty && last_persist.elapsed() >= AUTOSAVE_INTERVAL {
            if let Err(error) = persist_store(&engine, &store_path) {
                engine.set_enabled(false);
                if let Ok(mut last) = last_error.lock() {
                    *last = Some(format!("Learning autosave failed: {error}"));
                }
                state.store(HOST_ERROR, Ordering::Release);
                return;
            }
            dirty = false;
            last_persist = std::time::Instant::now();
        }
        if stop.load(Ordering::Acquire) {
            break;
        }
    }

    if stop.load(Ordering::Acquire) {
        engine.set_enabled(false);
    }

    match persist_store(&engine, &store_path) {
        Ok(()) => {
            state.store(if paused { HOST_PAUSED } else { HOST_DISABLED }, Ordering::Release);
        }
        Err(error) => {
            if let Ok(mut last) = last_error.lock() {
                *last = Some(error);
            }
            state.store(HOST_ERROR, Ordering::Release);
        }
    }
}

fn load_store(engine: &mut LearningEngine, path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    use std::io::Read;

    let file = std::fs::File::open(path).map_err(|error| {
        format!("Stored learning model could not be opened: {error}")
    })?;
    let metadata = file.metadata().map_err(|error| {
        format!("Learning model metadata could not be read: {error}")
    })?;
    if metadata.len() > MAX_STORE_BYTES as u64 {
        return Err("Stored learning model exceeds the 64 KiB limit; file left untouched".into());
    }
    // Bound the actual read too: metadata can become stale if another process
    // replaces or grows the file between the size check and the read.
    let mut bytes = Vec::with_capacity(metadata.len().min(MAX_STORE_BYTES as u64) as usize);
    file.take(MAX_STORE_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(|error| {
        format!("Stored learning model could not be read: {error}")
    })?;
    if bytes.len() > MAX_STORE_BYTES {
        return Err("Stored learning model exceeds the 64 KiB limit; file left untouched".into());
    }
    engine.import_store(&bytes).map_err(|error| {
        format!("Stored learning model is invalid and was left untouched: {error}")
    })
}

fn persist_store(engine: &LearningEngine, path: &Path) -> Result<(), String> {
    let bytes = engine.export_store().map_err(str::to_string)?;
    if bytes.len() > MAX_STORE_BYTES {
        return Err("Learning model exceeds the 64 KiB persistence limit".into());
    }
    let parent = path.parent().ok_or("Learning model path has no parent directory")?;
    std::fs::create_dir_all(parent).map_err(|error| {
        format!("Learning model directory could not be created: {error}")
    })?;
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, bytes).map_err(|error| {
        format!("Learning model temporary file could not be written: {error}")
    })?;
    replace_atomically(&temporary, path).map_err(|error| {
        format!("Learning model could not be committed atomically: {error}")
    })
}

#[cfg(windows)]
fn replace_atomically(source: &Path, destination: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(existing_file_name: *const u16, new_file_name: *const u16, flags: u32) -> i32;
    }
    let source_wide: Vec<u16> = source.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let destination_wide: Vec<u16> = destination.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let result = unsafe {
        MoveFileExW(
            source_wide.as_ptr(),
            destination_wide.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if result == 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
}

#[cfg(not(windows))]
fn replace_atomically(source: &Path, destination: &Path) -> std::io::Result<()> {
    std::fs::rename(source, destination)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn host_starts_disabled_without_worker_or_ingress() {
        let host = LearningHost::default();
        assert_eq!(host.state_label(), "disabled");
        assert!(host.ingress().is_none());
    }


    #[cfg(windows)]
    #[test]
    fn explicit_enable_and_disable_starts_and_joins_the_worker() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "controller-hub-learning-worker-{}-{nonce}",
            std::process::id()
        ));
        let path = directory.join("learning_engine_v2.json");
        let host = LearningHost::default();

        host.set_enabled(true, path.clone()).unwrap();
        assert_eq!(host.state_label(), "enabled");
        assert!(host.ingress().is_some());

        host.set_enabled(false, path.clone()).unwrap();
        assert_eq!(host.state_label(), "disabled");
        assert!(host.ingress().is_none());
        assert!(path.exists());

        std::fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn shutdown_drains_accepted_vehicle_labels_before_persisting() {
        use crate::learning_types::LearningModuleId;

        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "controller-hub-learning-drain-{}-{nonce}",
            std::process::id()
        ));
        let path = directory.join("learning_engine_v2.json");
        let host = LearningHost::default();
        host.set_module_enabled(LearningModuleId::Vehicle, true);
        host.set_enabled(true, path.clone()).unwrap();

        assert_eq!(
            host.label_vehicle_profile(
                "gta-v",
                "fivem.telemetry",
                VehicleProfileRole::SelfVehicle,
                "Shutdown Coupe",
                [0.35; 7],
                0.9,
            ).unwrap(),
            SubmitResult::Queued,
        );

        host.set_enabled(false, path.clone()).unwrap();

        let mut restored = LearningEngine::new();
        load_store(&mut restored, &path).unwrap();
        let persisted: serde_json::Value =
            serde_json::from_slice(&restored.export_store().unwrap()).unwrap();
        let profiles = persisted["vehicle_profiles"]["profiles"].as_array().unwrap();
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0]["label"], "Shutdown Coupe");
        assert_eq!(profiles[0]["scope"]["gameId"], "gta-v");

        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn corrupt_store_reports_host_error_without_starting_a_worker() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "controller-hub-learning-invalid-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("learning_engine_v2.json");
        std::fs::write(&path, b"not-json").unwrap();

        let host = LearningHost::default();
        assert!(host.set_enabled(true, path.clone()).is_err());
        assert_eq!(host.state_label(), "error");
        assert!(host.last_error().is_some());
        assert!(host.ingress().is_none());

        std::fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn concurrent_enable_disable_requests_are_serialized() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "controller-hub-learning-race-{}-{nonce}",
            std::process::id()
        ));
        let path = directory.join("learning_engine_v2.json");
        let host = LearningHost::default();

        let workers: Vec<_> = (0..6)
            .map(|index| {
                let host = host.clone();
                let path = path.clone();
                thread::spawn(move || host.set_enabled(index % 2 == 0, path))
            })
            .collect();
        for worker in workers {
            worker.join().unwrap().unwrap();
        }

        host.set_enabled(false, path.clone()).unwrap();
        assert_eq!(host.state_label(), "disabled");
        assert!(host.ingress().is_none());
        assert!(path.exists());

        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn central_vehicle_profiles_are_shared_and_isolated_by_game_and_role() {
        use crate::learning_vehicle::{VehicleProfileRole, VehicleProfileScope, VehicleProfileStore};
        use crate::learning_types::LearningModuleId;

        let host = LearningHost::default();
        host.set_module_enabled(LearningModuleId::Vehicle, true);
        let scope = VehicleProfileScope {
            game_id: "gta-v".into(),
            adapter_id: "fivem.telemetry".into(),
            role: VehicleProfileRole::SelfVehicle,
        };
        let mut profiles = VehicleProfileStore::default();
        profiles.label_sample(scope.clone(), "Coupe", [0.2; 7], 0.9).unwrap();
        host.set_vehicle_profiles(profiles).unwrap();
        assert_eq!(host.vehicle_profiles().unwrap().profiles.len(), 1);
        assert_eq!(host.classify_vehicle_profile(
            "gta-v", "fivem.telemetry", VehicleProfileRole::SelfVehicle, [0.2; 7]
        ).unwrap().label.as_deref(), Some("Coupe"));
        assert!(host.classify_vehicle_profile(
            "racing-game", "fivem.telemetry", VehicleProfileRole::SelfVehicle, [0.2; 7]
        ).unwrap().label.is_none());
        assert!(host.classify_vehicle_profile(
            "gta-v", "fivem.telemetry", VehicleProfileRole::AmbientVehicle, [0.2; 7]
        ).unwrap().label.is_none());
        assert_eq!(host.vehicle_profiles().unwrap().profiles[0].scope, scope);
    }

    #[test]
    fn local_model_store_round_trips_within_the_size_limit() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "controller-hub-learning-{}-{nonce}",
            std::process::id()
        ));
        let path = directory.join("learning_engine_v2.json");

        let engine = LearningEngine::new();
        persist_store(&engine, &path).unwrap();
        let mut restored = LearningEngine::new();
        load_store(&mut restored, &path).unwrap();

        assert_eq!(restored.export_store().unwrap(), engine.export_store().unwrap());
        assert!(std::fs::metadata(&path).unwrap().len() <= MAX_STORE_BYTES as u64);
        std::fs::remove_dir_all(directory).unwrap();
    }
}
