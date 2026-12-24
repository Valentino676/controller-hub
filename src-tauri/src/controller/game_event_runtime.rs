//! Production dispatcher between the game-independent Event Core and haptics.
//!
//! Event Core remains free of controller/HID dependencies. Adapter-owned
//! mappers live at this boundary and must explicitly opt an accepted event
//! into haptics. This runtime never infers mappings from event names or payloads.
use crate::games::event_core::{
    AcceptedGameEvent, AdapterInput, EventRejectReason, GameAdapter, GameEventPipeline, SourceTrust,
};
use crate::haptics::HapticEventKind;
use crate::controller::ControllerService;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HapticEventMapping {
    pub kind: HapticEventKind,
    pub intensity: f32,
}

/// Adapter-side policy for translating an accepted normalized event into a
/// compact haptic intent. Return None when the event must not produce haptics.
pub trait GameEventHapticMapper: Send + Sync {
    fn map_haptic(&self, accepted: &AcceptedGameEvent) -> Option<HapticEventMapping>;
}

#[derive(Debug, Clone, PartialEq)]
pub struct EventDispatchResult {
    pub accepted: AcceptedGameEvent,
    pub haptic_submitted: bool,
    /// Best-effort haptic submission errors do not undo Event Core acceptance.
    pub haptic_error: Option<String>,
}

struct RuntimeState {
    pipeline: GameEventPipeline,
    mappers: HashMap<String, Arc<dyn GameEventHapticMapper>>,
}

/// App-owned, game-independent Event Core dispatcher. Adapters register at
/// startup and submit through this one bounded validation/deduplication path.
pub struct GameEventRuntime {
    state: Mutex<RuntimeState>,
    controller: ControllerService,
}

impl GameEventRuntime {
    pub fn new(controller: ControllerService) -> Self {
        Self {
            state: Mutex::new(RuntimeState {
                pipeline: GameEventPipeline::default(),
                mappers: HashMap::new(),
            }),
            controller,
        }
    }

    pub fn register_adapter(
        &self,
        adapter: Arc<dyn GameAdapter>,
        trust: SourceTrust,
        mapper: Arc<dyn GameEventHapticMapper>,
    ) -> Result<(), &'static str> {
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let adapter_id = adapter.descriptor().adapter_id;
        if state.mappers.contains_key(&adapter_id) {
            return Err("adapter already registered");
        }
        state.pipeline.register_adapter(adapter, trust)?;
        state.mappers.insert(adapter_id, mapper);
        Ok(())
    }

    pub fn ingest(
        &self,
        adapter_id: &str,
        input: AdapterInput,
        received_at_unix_ms: u64,
    ) -> Result<EventDispatchResult, EventRejectReason> {
        let (accepted, mapper) = {
            let state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let accepted = state.pipeline.ingest(adapter_id, input, received_at_unix_ms)?;
            let mapper = state.mappers.get(adapter_id).cloned();
            (accepted, mapper)
        };

        let Some(mapping) = mapper.and_then(|mapper| mapper.map_haptic(&accepted)) else {
            return Ok(EventDispatchResult {
                accepted,
                haptic_submitted: false,
                haptic_error: None,
            });
        };

        if !mapping.intensity.is_finite() || !(0.0..=1.0).contains(&mapping.intensity) {
            return Ok(EventDispatchResult {
                accepted,
                haptic_submitted: false,
                haptic_error: Some("Adapter lieferte eine ungültige Haptik-Intensität.".into()),
            });
        }

        match self.controller.submit_accepted_game_event(
            &accepted,
            mapping.kind,
            mapping.intensity,
        ) {
            Ok(()) => Ok(EventDispatchResult {
                accepted,
                haptic_submitted: true,
                haptic_error: None,
            }),
            Err(error) => Ok(EventDispatchResult {
                accepted,
                haptic_submitted: false,
                haptic_error: Some(error),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::event_core::{
        AdapterDescriptor, EventContext, EVENT_SCHEMA_VERSION,
    };
    use serde_json::json;

    struct TestAdapter;

    impl GameAdapter for TestAdapter {
        fn descriptor(&self) -> AdapterDescriptor {
            AdapterDescriptor {
                adapter_id: "runtime.test".into(),
                game_id: "test.game".into(),
                protocol_versions: vec![EVENT_SCHEMA_VERSION],
            }
        }
    }

    struct DamageMapper;

    impl GameEventHapticMapper for DamageMapper {
        fn map_haptic(&self, accepted: &AcceptedGameEvent) -> Option<HapticEventMapping> {
            (accepted.event.event_type == "player.damage").then_some(HapticEventMapping {
                kind: HapticEventKind::Damage,
                intensity: accepted.effective_confidence,
            })
        }
    }

    fn input(event_type: &str) -> AdapterInput {
        AdapterInput {
            event_id: Some("runtime-event-1".into()),
            source_id: "runtime-source".into(),
            sequence: Some(1),
            occurred_at_unix_ms: Some(10_000),
            event_type: event_type.into(),
            confidence: 1.0,
            context: EventContext::default(),
            payload: json!({"value": 1}),
        }
    }

    #[test]
    fn production_dispatcher_requires_an_explicit_adapter_mapping() {
        let service = ControllerService::new().expect("controller service should start");
        service.set_haptic_profile(true, 70).expect("haptics should enable");
        let runtime = GameEventRuntime::new(service);
        runtime.register_adapter(
            Arc::new(TestAdapter),
            SourceTrust::AuthenticatedAdapter,
            Arc::new(DamageMapper),
        ).expect("adapter should register");

        let mapped = runtime.ingest("runtime.test", input("player.damage"), 10_000)
            .expect("Event Core should accept mapped event");
        assert!(mapped.haptic_submitted);
        assert!(mapped.haptic_error.is_none());

        let mut unmapped_input = input("world.weather");
        unmapped_input.event_id = Some("runtime-event-2".into());
        unmapped_input.sequence = Some(2);
        let unmapped = runtime.ingest("runtime.test", unmapped_input, 10_001)
            .expect("Event Core should accept event without haptic mapping");
        assert!(!unmapped.haptic_submitted);
        assert!(unmapped.haptic_error.is_none());
    }

    struct InvalidIntensityMapper;

    impl GameEventHapticMapper for InvalidIntensityMapper {
        fn map_haptic(&self, _accepted: &AcceptedGameEvent) -> Option<HapticEventMapping> {
            Some(HapticEventMapping {
                kind: HapticEventKind::Damage,
                intensity: f32::NAN,
            })
        }
    }

    #[test]
    fn invalid_adapter_intensity_is_rejected_without_haptic_submission() {
        let service = ControllerService::new().expect("controller service should start");
        service.set_haptic_profile(true, 70).expect("haptics should enable");
        let runtime = GameEventRuntime::new(service);
        runtime.register_adapter(
            Arc::new(TestAdapter),
            SourceTrust::AuthenticatedAdapter,
            Arc::new(InvalidIntensityMapper),
        ).expect("adapter should register");

        let result = runtime.ingest("runtime.test", input("player.damage"), 10_000)
            .expect("valid event should still be accepted by Event Core");

        assert!(!result.haptic_submitted);
        assert_eq!(
            result.haptic_error.as_deref(),
            Some("Adapter lieferte eine ungültige Haptik-Intensität."),
        );
    }

    #[test]
    fn duplicate_adapter_registration_is_rejected() {
        let service = ControllerService::new().expect("controller service should start");
        let runtime = GameEventRuntime::new(service);
        runtime.register_adapter(
            Arc::new(TestAdapter),
            SourceTrust::AuthenticatedAdapter,
            Arc::new(DamageMapper),
        ).expect("first registration should succeed");

        let duplicate = runtime.register_adapter(
            Arc::new(TestAdapter),
            SourceTrust::GameAdapter,
            Arc::new(DamageMapper),
        );

        assert_eq!(duplicate, Err("adapter already registered"));
    }

    #[test]
    fn unregistered_adapter_cannot_submit_events() {
        let service = ControllerService::new().expect("controller service should start");
        let runtime = GameEventRuntime::new(service);

        assert_eq!(
            runtime.ingest("runtime.missing", input("player.damage"), 10_000),
            Err(EventRejectReason::InvalidIdentifier),
        );
    }

}
