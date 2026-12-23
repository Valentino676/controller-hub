//! First concrete implementation of the generic game-adapter contract.
use super::event_core::{normalize_adapter_event, AdapterDescriptor, AdapterInput, EventRejectReason, GameAdapter, NormalizedGameEvent, SourceTrust, EVENT_SCHEMA_VERSION};

pub struct FiveMAdapter;

impl GameAdapter for FiveMAdapter {
    fn descriptor(&self) -> AdapterDescriptor {
        AdapterDescriptor {
            adapter_id: "fivem".into(),
            game_id: "gta5".into(),
            protocol_versions: vec![EVENT_SCHEMA_VERSION],
            // The desktop ingress additionally enforces the exact NUI origin.
            trust: SourceTrust::GameAdapter,
        }
    }

    fn normalize(&self, mut input: AdapterInput) -> Result<NormalizedGameEvent, EventRejectReason> {
        input.event_type = match input.event_type.as_str() {
            "player.damage" | "damage" => "player.damage".into(),
            "vehicle.state" | "vehicle" => "vehicle.state".into(),
            _ => return Err(EventRejectReason::InvalidEventType),
        };
        normalize_adapter_event(self.descriptor(), input)
    }
}

#[cfg(test)]
mod tests {
    use super::FiveMAdapter;
    use crate::games::event_core::{AdapterInput, EventContext, GameAdapter, SourceTrust, EVENT_SCHEMA_VERSION};
    use serde_json::json;

    #[test]
    fn normalizes_fivem_telemetry_into_shared_event_contract() {
        let event = FiveMAdapter.normalize(AdapterInput {
            event_id: Some("fivem-instance-vehicle:1".into()),
            source_id: "fivem-instance-vehicle".into(),
            sequence: Some(1),
            occurred_at_unix_ms: Some(10_000),
            event_type: "vehicle.state".into(),
            confidence: 1.0,
            context: EventContext::default(),
            payload: json!({"throttle": 0.5, "brake": 0.0}),
        }).unwrap();

        assert_eq!(event.game_id, "gta5");
        assert_eq!(event.adapter_id, "fivem");
        assert_eq!(event.schema_version, EVENT_SCHEMA_VERSION);
        assert_eq!(event.quality.trust, SourceTrust::GameAdapter);
        assert_eq!(event.payload["throttle"], 0.5);

        let legacy = FiveMAdapter.normalize(AdapterInput {
            event_id: None,
            source_id: "legacy-fivem".into(),
            sequence: None,
            occurred_at_unix_ms: None,
            event_type: "damage".into(),
            confidence: 1.0,
            context: EventContext::default(),
            payload: json!({"intensity": 0.4}),
        }).unwrap();
        assert_eq!(legacy.event_type, "player.damage");
    }
}
