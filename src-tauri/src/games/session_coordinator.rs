//! Game-independent process-to-session lifecycle coordination.
//!
//! Process discovery updates session state. Audio capture is started only when
//! the matching profile explicitly opts in; it is stopped when the process exits
//! or consent is revoked. This worker is separate from process polling and HID.
use crate::controller::game_event_runtime::GameEventRuntime;
use crate::games::process_audio_adapter::ProcessAudioFeatureMonitor;
use crate::games::process_lifecycle_adapter::{ProcessIdentity, ProcessLifecycleChange};
use crate::games::profile::GameProfile;
use crate::games::local_game_store::LocalGameStore;
use std::path::Path;
use std::collections::HashMap;
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

enum CoordinatorMessage {
    ProcessChanged(ProcessLifecycleChange),
    ProfilesUpdated(Vec<GameProfile>, SyncSender<()>),
    Barrier(SyncSender<()>),
    Shutdown,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedGameSession {
    pub profile_id: String,
    pub display_name: String,
    pub process_id: u32,
    pub executable: String,
    pub process_started_at_100ns: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedInstalledGameSession {
    pub game_id: String,
    pub installation_id: String,
    pub provider_id: String,
    pub external_game_id: String,
    pub display_name: String,
    pub process_id: u32,
    pub executable: String,
    pub image_path: String,
    pub process_started_at_100ns: u64,
}

#[derive(Clone, Default)]
struct ResolverSnapshot {
    profiles: Vec<GameProfile>,
    active: HashMap<u32, ProcessIdentity>,
    local_game_store: LocalGameStore,
}

pub struct GameSessionCoordinator {
    sender: SyncSender<CoordinatorMessage>,
    resolver: Arc<RwLock<ResolverSnapshot>>,
    worker: Option<JoinHandle<()>>,
}

impl GameSessionCoordinator {
    pub fn new(
        runtime: Arc<GameEventRuntime>,
        profiles: Vec<GameProfile>,
    ) -> Result<Self, String> {
        let (sender, receiver) = mpsc::sync_channel::<CoordinatorMessage>(64);
        let resolver = Arc::new(RwLock::new(ResolverSnapshot {
            profiles: profiles.clone(),
            active: HashMap::new(),
            local_game_store: LocalGameStore::default(),
        }));
        let worker_resolver = Arc::clone(&resolver);
        let worker = thread::Builder::new()
            .name("game-session-coordinator".into())
            .spawn(move || {
                let mut profiles = profiles;
                let mut active: HashMap<u32, ProcessIdentity> = HashMap::new();
                let mut audio_sessions: HashMap<u32, ProcessAudioFeatureMonitor> = HashMap::new();

                loop {
                    let message = match receiver.recv_timeout(Duration::from_secs(5)) {
                        Ok(message) => message,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            reconcile_audio_sessions(&profiles, &active, &runtime, &mut audio_sessions);
                            continue;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    };
                    match message {
                        CoordinatorMessage::ProcessChanged(ProcessLifecycleChange::Started(process)) => {
                            let duplicate = active.get(&process.pid)
                                .is_some_and(|existing| existing == &process);
                            if duplicate { continue; }
                            if active.insert(process.pid, process.clone()).is_some() {
                                audio_sessions.remove(&process.pid);
                            }
                            if profile_for_process(&profiles, &process).is_some_and(|profile| profile.audio_capture_enabled) {
                                start_audio_session(&process, &runtime, &mut audio_sessions);
                            }
                            publish_resolver_snapshot(&worker_resolver, &profiles, &active);
                        }
                        CoordinatorMessage::ProcessChanged(ProcessLifecycleChange::Exited(process)) => {
                            if active.get(&process.pid).is_some_and(|existing| existing == &process) {
                                active.remove(&process.pid);
                                audio_sessions.remove(&process.pid);
                                publish_resolver_snapshot(&worker_resolver, &profiles, &active);
                            }
                        }
                        CoordinatorMessage::ProfilesUpdated(updated, completed) => {
                            profiles = updated;
                            reconcile_audio_sessions(&profiles, &active, &runtime, &mut audio_sessions);
                            publish_resolver_snapshot(&worker_resolver, &profiles, &active);
                            let _ = completed.send(());
                        }
                        CoordinatorMessage::Barrier(completed) => { let _ = completed.send(()); }
                        CoordinatorMessage::Shutdown => break,
                    }
                }
                // Dropping the map stops and joins every capture/publisher worker.
                drop(audio_sessions);
            })
            .map_err(|error| format!("Game-session coordinator could not start: {error}"))?;

        Ok(Self { sender, resolver, worker: Some(worker) })
    }

    /// Observer callback consumed by the process lifecycle monitor. The
    /// bounded queue prevents unbounded growth; send is off the HID path.
    pub fn observer(&self) -> Arc<dyn Fn(ProcessLifecycleChange) + Send + Sync> {
        let sender = self.sender.clone();
        Arc::new(move |change| {
            if sender.send(CoordinatorMessage::ProcessChanged(change)).is_err() {
                crate::diagnostics::record("game_sessions", "coordinator_channel_closed");
            }
        })
    }

    /// Resolve a single active, catalogued game for HUD targeting. This lookup
    /// is deliberately not a gate for controller input or universal XInput:
    /// those shared paths do not require a game profile. Unknown processes are
    /// simply unavailable as verified HUD targets until generic process/window
    /// discovery can identify them safely. Multiple active games or ambiguous
    /// profile mappings are rejected; callers must never guess a capture target.
    pub fn resolve_unique_active_game(&self) -> Result<ResolvedGameSession, String> {
        let snapshot = self.resolver.read()
            .map_err(|_| "Game-session resolver state is unavailable.".to_string())?;
        let mut matches = Vec::new();
        for process in snapshot.active.values() {
            // Launcher processes are never promoted to game sessions even if a
            // user accidentally adds their executable to a profile.
            if process.executable.eq_ignore_ascii_case("steam.exe") {
                continue;
            }
            let matching = snapshot.profiles.iter().filter(|profile| {
                profile.executable_names.iter().any(|name|
                    super::profile::executable_matches(name, &process.executable))
            }).collect::<Vec<_>>();
            if matching.len() > 1 {
                return Err("Mehrere Spielprofile passen auf denselben Prozess. HUD-Aufnahme wurde aus Sicherheitsgründen abgebrochen.".into());
            }
            if let Some(profile) = matching.first() {
                matches.push(ResolvedGameSession {
                    profile_id: profile.id.clone(),
                    display_name: profile.display_name.clone(),
                    process_id: process.pid,
                    executable: process.executable.clone(),
                    process_started_at_100ns: process.started_at_100ns,
                });
            }
        }
        match matches.len() {
            0 => Err("Kein eindeutig zuordenbares Spiel für die HUD-Aufnahme gefunden. Die universellen Controller-Funktionen bleiben davon unabhängig verfügbar.".into()),
            1 => Ok(matches.remove(0)),
            _ => Err("Mehrere unterstützte Spiele laufen gleichzeitig. Bitte wähle das Spiel ausdrücklich aus; automatische HUD-Aufnahme wurde nicht gestartet.".into()),
        }
    }


    /// Replace the local installation inventory used for path-verified runtime
    /// attribution. This state is independent from user profiles and the
    /// compatibility catalog.
    pub fn update_local_game_store(&self, store: LocalGameStore) -> Result<(), String> {
        store.validate()?;
        let mut snapshot = self.resolver.write()
            .map_err(|_| "Game-session resolver state is unavailable.".to_string())?;
        snapshot.local_game_store = store;
        Ok(())
    }

    /// Resolve a single active process whose verified image path is contained
    /// by exactly one discovered installation. The process monitor only tracks
    /// bounded executable-name hints; the full canonical path is authoritative.
    pub fn resolve_unique_installed_game(&self) -> Result<ResolvedInstalledGameSession, String> {
        let snapshot = self.resolver.read()
            .map_err(|_| "Game-session resolver state is unavailable.".to_string())?;
        let mut matches = Vec::new();
        for process in snapshot.active.values() {
            if process.executable.eq_ignore_ascii_case("steam.exe") || process.image_path.is_empty() {
                continue;
            }
            let Ok(image_path) = Path::new(&process.image_path).canonicalize() else { continue; };
            let matching = snapshot.local_game_store.installations.iter()
                .filter(|record| {
                    record.primary_executable.as_deref()
                        .is_some_and(|primary| primary.eq_ignore_ascii_case(&process.executable))
                        && record.identity.install_root.canonicalize()
                            .is_ok_and(|root| root.is_dir() && image_path.starts_with(root))
                })
                .collect::<Vec<_>>();
            if matching.len() > 1 {
                return Err("Der Prozess liegt in mehreren lokalen Spielinstallationen. Die Spielzuordnung wurde aus Sicherheitsgründen abgebrochen.".into());
            }
            if let Some(record) = matching.first() {
                let game = snapshot.local_game_store.games.iter()
                    .find(|game| game.id == record.identity.game_id)
                    .ok_or_else(|| "Lokale Spielidentität fehlt im Installationsspeicher.".to_string())?;
                matches.push(ResolvedInstalledGameSession {
                    game_id: game.id.as_str().to_string(),
                    installation_id: record.identity.id.as_str().to_string(),
                    provider_id: record.identity.provider_key.provider_id.clone(),
                    external_game_id: record.identity.provider_key.external_game_id.clone(),
                    display_name: game.display_name.clone(),
                    process_id: process.pid,
                    executable: process.executable.clone(),
                    image_path: image_path.to_string_lossy().into_owned(),
                    process_started_at_100ns: process.started_at_100ns,
                });
            }
        }
        match matches.len() {
            0 => Err("Kein eindeutig zuordenbarer Prozess innerhalb einer bekannten lokalen Spielinstallation gefunden. Die universellen Controller-Funktionen bleiben unabhängig davon verfügbar.".into()),
            1 => Ok(matches.remove(0)),
            _ => Err("Mehrere Prozesse aus lokalen Spielinstallationen sind aktiv. Eine automatische Spielauswahl wäre mehrdeutig.".into()),
        }
    }

    fn flush(&self) -> Result<(), String> {
        let (completed_sender, completed_receiver) = mpsc::sync_channel(1);
        self.sender.send(CoordinatorMessage::Barrier(completed_sender))
            .map_err(|_| "Game-session coordinator is unavailable.".to_string())?;
        completed_receiver.recv_timeout(Duration::from_secs(5))
            .map_err(|error| format!("Game-session resolver did not synchronize: {error}"))
    }

    pub fn update_profiles(&self, profiles: Vec<GameProfile>) -> Result<(), String> {
        let (completed_sender, completed_receiver) = mpsc::sync_channel(1);
        self.sender.try_send(CoordinatorMessage::ProfilesUpdated(profiles, completed_sender))
            .map_err(|error| match error {
                mpsc::TrySendError::Full(_) => "Game-session coordinator queue is full; profile update was not applied.".to_string(),
                mpsc::TrySendError::Disconnected(_) => "Game-session coordinator is unavailable.".to_string(),
            })?;
        completed_receiver.recv_timeout(Duration::from_secs(10))
            .map_err(|error| format!("Game-session profile update was not applied: {error}"))
    }
}

impl Drop for GameSessionCoordinator {
    fn drop(&mut self) {
        let _ = self.sender.send(CoordinatorMessage::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn publish_resolver_snapshot(
    resolver: &Arc<RwLock<ResolverSnapshot>>,
    profiles: &[GameProfile],
    active: &HashMap<u32, ProcessIdentity>,
) {
    if let Ok(mut snapshot) = resolver.write() {
        snapshot.profiles = profiles.to_vec();
        snapshot.active = active.clone();
    } else {
        crate::diagnostics::record("game_sessions", "resolver_snapshot_lock_poisoned");
    }
}

fn profile_for_process<'a>(profiles: &'a [GameProfile], process: &ProcessIdentity) -> Option<&'a GameProfile> {
    // Steam is a launcher rather than a game process.
    if process.executable.eq_ignore_ascii_case("steam.exe") {
        return None;
    }
    let mut matching_profiles = profiles.iter().filter(|profile| {
        profile.executable_names.iter().any(|name|
            super::profile::executable_matches(name, &process.executable))
    });
    let profile = matching_profiles.next()?;
    // A process mapped to multiple profiles has ambiguous consent. Fail closed:
    // capture is allowed only when exactly one profile owns this executable.
    if matching_profiles.next().is_some() {
        return None;
    }
    Some(profile)
}

fn reconcile_audio_sessions(
    profiles: &[GameProfile],
    active: &HashMap<u32, ProcessIdentity>,
    runtime: &Arc<GameEventRuntime>,
    sessions: &mut HashMap<u32, ProcessAudioFeatureMonitor>,
) {
    for process in active.values() {
        let allowed = profile_for_process(profiles, process)
            .is_some_and(|profile| profile.audio_capture_enabled);
        if !allowed {
            // Dropping the monitor stops capture and joins its publisher before
            // consent revocation is acknowledged.
            sessions.remove(&process.pid);
            continue;
        }

        let needs_restart = sessions.get(&process.pid)
            .is_none_or(|session| !session.is_running());
        if needs_restart {
            // A capture/publisher can terminate after startup (for example after
            // a WASAPI device error). Remove the dead monitor and retry on this
            // reconciliation pass instead of treating its map entry as healthy.
            sessions.remove(&process.pid);
            start_audio_session(process, runtime, sessions);
        }
    }
}

fn start_audio_session(
    process: &ProcessIdentity,
    runtime: &Arc<GameEventRuntime>,
    sessions: &mut HashMap<u32, ProcessAudioFeatureMonitor>,
) {
    match ProcessAudioFeatureMonitor::start(process.pid, process.started_at_100ns, Arc::clone(runtime)) {
        Ok(session) => {
            sessions.insert(process.pid, session);
            crate::diagnostics::record("game_sessions", &format!("audio_capture_started:{}", process.pid));
        }
        Err(error) => {
            crate::diagnostics::record(
                "game_sessions",
                &format!("audio_capture_start_failed:{}:{error}", process.pid),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::ControllerService;

    fn profile(audio_capture_enabled: bool) -> GameProfile {
        GameProfile {
            id: "sample-game".into(),
            display_name: "Sample Game".into(),
            executable_names: vec!["sample.exe".into()],
            preferred_strategy: "native_first".into(),
            deadzone_left: 0.05,
            deadzone_right: 0.05,
            invert_x: false,
            invert_y: false,
            audio_capture_enabled,
        }
    }

    #[test]
    fn audio_capture_is_disabled_by_default_for_legacy_profile_json() {
        let raw = r#"{
            "id":"sample-game",
            "displayName":"Sample Game",
            "executableNames":["sample.exe"],
            "preferredStrategy":"native_first",
            "deadzoneLeft":0.05,
            "deadzoneRight":0.05,
            "invertX":false,
            "invertY":false
        }"#;
        let parsed: GameProfile = serde_json::from_str(raw).expect("legacy profile should load");
        assert!(!parsed.audio_capture_enabled);
    }

    #[test]
    fn matching_is_case_insensitive_and_requires_exact_executable_name() {
        let profiles = vec![profile(true)];
        assert!(profile_for_process(&profiles, &ProcessIdentity {
            pid: 44, executable: "SAMPLE.EXE".into(), image_path: String::new(), started_at_100ns: 1,
        }).is_some());
        assert!(profile_for_process(&profiles, &ProcessIdentity {
            pid: 44, executable: "sample-helper.exe".into(), image_path: String::new(), started_at_100ns: 1,
        }).is_none());
    }

    #[test]
    fn ambiguous_executable_profile_mapping_disables_audio_capture() {
        let first = profile(true);
        let mut second = profile(false);
        second.id = "second-profile".into();
        second.display_name = "Second Profile".into();
        let process = ProcessIdentity { pid: 44, executable: "sample.exe".into(), image_path: String::new(), started_at_100ns: 1 };

        assert!(profile_for_process(&[first, second], &process).is_none());
    }

    #[test]
    fn resolver_requires_exactly_one_active_supported_game() {
        let service = ControllerService::new().expect("controller service should initialize");
        let coordinator = GameSessionCoordinator::new(
            Arc::new(GameEventRuntime::new(service)),
            vec![profile(false)],
        ).expect("coordinator should start");

        assert!(coordinator.resolve_unique_active_game().is_err());
        let observer = coordinator.observer();
        observer(ProcessLifecycleChange::Started(ProcessIdentity {
            pid: 44,
            executable: "sample.exe".into(),
            image_path: String::new(),
            started_at_100ns: 123,
        }));
        // The barrier is sent after the observer callback has enqueued its event.
        coordinator.flush().expect("resolver should synchronize");
        let resolved = coordinator.resolve_unique_active_game().expect("one active game should resolve");
        assert_eq!(resolved.profile_id, "sample-game");
        assert_eq!(resolved.process_id, 44);
        assert_eq!(resolved.process_started_at_100ns, 123);
    }

    #[test]
    fn resolver_rejects_multiple_active_games_and_ambiguous_profiles() {
        let service = ControllerService::new().expect("controller service should initialize");
        let mut second = profile(false);
        second.id = "second-game".into();
        second.display_name = "Second Game".into();
        second.executable_names = vec!["other.exe".into()];
        let coordinator = GameSessionCoordinator::new(
            Arc::new(GameEventRuntime::new(service)),
            vec![profile(false), second.clone()],
        ).expect("coordinator should start");
        let observer = coordinator.observer();
        observer(ProcessLifecycleChange::Started(ProcessIdentity {
            pid: 44, executable: "sample.exe".into(), image_path: String::new(), started_at_100ns: 123,
        }));
        observer(ProcessLifecycleChange::Started(ProcessIdentity {
            pid: 45, executable: "other.exe".into(), image_path: String::new(), started_at_100ns: 456,
        }));
        coordinator.flush().expect("resolver should synchronize");
        assert!(coordinator.resolve_unique_active_game().unwrap_err().contains("Mehrere unterstützte Spiele"));
    }

    #[test]
    fn resolver_rejects_one_process_matching_multiple_profiles() {
        let service = ControllerService::new().expect("controller service should initialize");
        let first = profile(false);
        let mut second = profile(false);
        second.id = "duplicate-profile".into();
        second.display_name = "Duplicate Profile".into();
        let coordinator = GameSessionCoordinator::new(
            Arc::new(GameEventRuntime::new(service)),
            vec![first, second],
        ).expect("coordinator should start");
        let observer = coordinator.observer();
        observer(ProcessLifecycleChange::Started(ProcessIdentity {
            pid: 44, executable: "sample.exe".into(), image_path: String::new(), started_at_100ns: 123,
        }));
        coordinator.flush().expect("resolver should synchronize");
        assert!(coordinator.resolve_unique_active_game().unwrap_err().contains("Mehrere Spielprofile"));
    }


    #[test]
    fn resolves_discovered_installation_by_canonical_process_path_not_name_prefix() {
        use crate::games::identity::{GameId, GameIdentity, InstallationId, InstallationIdentity, ProviderGameKey};
        use crate::games::local_game_store::{LocalGameStore, LocalInstallationRecord};
        use std::time::{SystemTime, UNIX_EPOCH};

        let root = std::env::temp_dir().join(format!(
            "controller-hub-session-install-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        let install = root.join("Example");
        let sibling = root.join("Example2");
        std::fs::create_dir_all(&install).unwrap();
        std::fs::create_dir_all(&sibling).unwrap();
        let executable = install.join("game.exe");
        let sibling_executable = sibling.join("game.exe");
        std::fs::write(&executable, b"test executable placeholder").unwrap();
        std::fs::write(&sibling_executable, b"test executable placeholder").unwrap();

        let store = LocalGameStore {
            schema_version: crate::games::local_game_store::LOCAL_GAME_STORE_SCHEMA_VERSION,
            games: vec![GameIdentity {
                id: GameId::new("steam-123").unwrap(),
                display_name: "Example Game".into(),
            }],
            installations: vec![LocalInstallationRecord {
                identity: InstallationIdentity {
                    id: InstallationId::new("steam-123-install").unwrap(),
                    game_id: GameId::new("steam-123").unwrap(),
                    provider_key: ProviderGameKey::new("steam", "123").unwrap(),
                    install_root: install.canonicalize().unwrap(),
                },
                executable_names: vec!["game.exe".into()],
                primary_executable: Some("game.exe".into()),
            }],
        };

        let coordinator = GameSessionCoordinator::new(
            Arc::new(GameEventRuntime::new(
                ControllerService::new().expect("controller service should initialize"),
            )),
            vec![profile(false)],
        ).expect("coordinator should start");
        coordinator.update_local_game_store(store).unwrap();

        let observer = coordinator.observer();
        observer(ProcessLifecycleChange::Started(ProcessIdentity {
            pid: 51,
            executable: "game.exe".into(),
            image_path: executable.canonicalize().unwrap().to_string_lossy().into_owned(),
            started_at_100ns: 999,
        }));
        coordinator.flush().unwrap();
        let resolved = coordinator.resolve_unique_installed_game().unwrap();
        assert_eq!(resolved.game_id, "steam-123");
        assert_eq!(resolved.installation_id, "steam-123-install");
        assert_eq!(resolved.process_id, 51);

        drop(coordinator);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn does_not_attribute_an_unconfirmed_helper_executable_to_an_installed_game() {
        use crate::games::identity::{GameId, GameIdentity, InstallationId, InstallationIdentity, ProviderGameKey};
        use crate::games::local_game_store::{LocalGameStore, LocalInstallationRecord};
        use std::time::{SystemTime, UNIX_EPOCH};

        let root = std::env::temp_dir().join(format!(
            "controller-hub-session-unconfirmed-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let executable = root.join("crash-handler.exe");
        std::fs::write(&executable, b"test executable placeholder").unwrap();

        let store = LocalGameStore {
            schema_version: crate::games::local_game_store::LOCAL_GAME_STORE_SCHEMA_VERSION,
            games: vec![GameIdentity {
                id: GameId::new("steam-123").unwrap(),
                display_name: "Example Game".into(),
            }],
            installations: vec![LocalInstallationRecord {
                identity: InstallationIdentity {
                    id: InstallationId::new("steam-123-install").unwrap(),
                    game_id: GameId::new("steam-123").unwrap(),
                    provider_key: ProviderGameKey::new("steam", "123").unwrap(),
                    install_root: root.canonicalize().unwrap(),
                },
                executable_names: vec!["crash-handler.exe".into()],
                primary_executable: None,
            }],
        };

        let coordinator = GameSessionCoordinator::new(
            Arc::new(GameEventRuntime::new(
                ControllerService::new().expect("controller service should initialize"),
            )),
            vec![profile(false)],
        ).expect("coordinator should start");
        coordinator.update_local_game_store(store).unwrap();
        let observer = coordinator.observer();
        observer(ProcessLifecycleChange::Started(ProcessIdentity {
            pid: 53,
            executable: "crash-handler.exe".into(),
            image_path: executable.canonicalize().unwrap().to_string_lossy().into_owned(),
            started_at_100ns: 1000,
        }));
        coordinator.flush().unwrap();
        assert!(coordinator.resolve_unique_installed_game().is_err());

        drop(coordinator);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_process_from_sibling_directory_with_similar_name() {
        use crate::games::identity::{GameId, GameIdentity, InstallationId, InstallationIdentity, ProviderGameKey};
        use crate::games::local_game_store::{LocalGameStore, LocalInstallationRecord};
        use std::time::{SystemTime, UNIX_EPOCH};

        let root = std::env::temp_dir().join(format!(
            "controller-hub-session-sibling-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        let install = root.join("Example");
        let sibling = root.join("Example2");
        std::fs::create_dir_all(&install).unwrap();
        std::fs::create_dir_all(&sibling).unwrap();
        let executable = sibling.join("game.exe");
        std::fs::write(&executable, b"test executable placeholder").unwrap();

        let store = LocalGameStore {
            schema_version: crate::games::local_game_store::LOCAL_GAME_STORE_SCHEMA_VERSION,
            games: vec![GameIdentity {
                id: GameId::new("steam-123").unwrap(),
                display_name: "Example Game".into(),
            }],
            installations: vec![LocalInstallationRecord {
                identity: InstallationIdentity {
                    id: InstallationId::new("steam-123-install").unwrap(),
                    game_id: GameId::new("steam-123").unwrap(),
                    provider_key: ProviderGameKey::new("steam", "123").unwrap(),
                    install_root: install.canonicalize().unwrap(),
                },
                executable_names: vec!["game.exe".into()],
            }],
        };

        let coordinator = GameSessionCoordinator::new(
            Arc::new(GameEventRuntime::new(
                ControllerService::new().expect("controller service should initialize"),
            )),
            vec![profile(false)],
        ).expect("coordinator should start");
        coordinator.update_local_game_store(store).unwrap();
        let observer = coordinator.observer();
        observer(ProcessLifecycleChange::Started(ProcessIdentity {
            pid: 52,
            executable: "game.exe".into(),
            image_path: executable.canonicalize().unwrap().to_string_lossy().into_owned(),
            started_at_100ns: 1000,
        }));
        coordinator.flush().unwrap();
        assert!(coordinator.resolve_unique_installed_game().is_err());

        drop(coordinator);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn coordinator_accepts_profile_updates_without_starting_capture_by_default() {
        let service = ControllerService::new().expect("controller service should initialize");
        let runtime = Arc::new(GameEventRuntime::new(service));
        let coordinator = GameSessionCoordinator::new(runtime, vec![profile(false)])
            .expect("coordinator should start");
        coordinator.update_profiles(vec![profile(false)])
            .expect("profile update should enqueue");
        drop(coordinator);
    }
}
