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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub executable: String,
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
    active: BTreeMap<u32, String>,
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
                next.entry(process.pid).or_insert(process.executable);
            }
        }

        let mut changes = Vec::new();
        for (pid, executable) in &self.active {
            if next.get(pid) != Some(executable) {
                changes.push(ProcessLifecycleChange::Exited(ProcessIdentity {
                    pid: *pid,
                    executable: executable.clone(),
                }));
            }
        }
        for (pid, executable) in &next {
            if self.active.get(pid) != Some(executable) {
                changes.push(ProcessLifecycleChange::Started(ProcessIdentity {
                    pid: *pid,
                    executable: executable.clone(),
                }));
            }
        }
        self.active = next;
        changes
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
        ProcessIdentity { pid, executable: executable.into() }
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
