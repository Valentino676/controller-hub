//! Game-independent normalized event contract and bounded ingress processor.
//!
//! This module deliberately has no controller or HID dependencies. Game adapters
//! translate native telemetry into this contract; central consumers decide what
//! those events mean.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, Write};
use std::sync::{Arc, Mutex};

pub const EVENT_SCHEMA_VERSION: u16 = 1;
pub const MAX_REGISTERED_ADAPTERS: usize = 32;
pub const MAX_EVENT_ID_BYTES: usize = 128;
pub const MAX_IDENTIFIER_BYTES: usize = 64;
pub const MAX_EVENT_TYPE_BYTES: usize = 96;
pub const MAX_PAYLOAD_BYTES: usize = 1_024;
pub const MAX_DEDUPLICATION_ENTRIES: usize = 4_096;
pub const MAX_TRACKED_SOURCES: usize = 32;
pub const MAX_EVENT_AGE_MS: u64 = 2_000;
pub const MAX_FUTURE_SKEW_MS: u64 = 500;
const DEDUPLICATION_WINDOW_MS: u64 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceTrust {
    Unverified,
    LocalProcess,
    GameAdapter,
    AuthenticatedAdapter,
}

impl SourceTrust {
    pub fn baseline_confidence(self) -> f32 {
        match self {
            Self::Unverified => 0.20,
            Self::LocalProcess => 0.55,
            Self::GameAdapter => 0.80,
            Self::AuthenticatedAdapter => 0.95,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventQuality {
    pub confidence: f32,
    pub trust: SourceTrust,
}

impl Default for EventQuality {
    fn default() -> Self {
        Self { confidence: 1.0, trust: SourceTrust::Unverified }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityScope {
    SelfEntity,
    OtherEntity,
    Scene,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventEntity {
    pub id: String,
    pub kind: String,
    pub scope: EntityScope,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventContext {
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub entity: Option<EventEntity>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NormalizedGameEvent {
    pub schema_version: u16,
    pub event_id: Option<String>,
    pub game_id: String,
    pub adapter_id: String,
    pub source_id: String,
    pub sequence: Option<u64>,
    pub occurred_at_unix_ms: Option<u64>,
    pub event_type: String,
    pub quality: EventQuality,
    #[serde(default)]
    pub context: EventContext,
    pub payload: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AcceptedGameEvent {
    pub event: NormalizedGameEvent,
    pub received_at_unix_ms: u64,
    pub effective_confidence: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventRejectReason {
    UnsupportedSchema,
    InvalidIdentifier,
    InvalidEventType,
    InvalidQuality,
    PayloadTooLarge,
    IncompleteOrderingMetadata,
    MissingEventId,
    MissingSequence,
    MissingTimestamp,
    Duplicate,
    Stale,
    FutureTimestamp,
    OutOfOrder,
    SourceCapacityReached,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterDescriptor {
    pub adapter_id: String,
    pub game_id: String,
    pub protocol_versions: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdapterInput {
    pub event_id: Option<String>,
    pub source_id: String,
    pub sequence: Option<u64>,
    pub occurred_at_unix_ms: Option<u64>,
    pub event_type: String,
    pub confidence: f32,
    pub context: EventContext,
    pub payload: Value,
}

pub trait GameAdapter: Send + Sync {
    /// Returns stable adapter metadata. Event normalization is deliberately
    /// owned by the shared registry so adapters cannot override core fields.
    fn descriptor(&self) -> AdapterDescriptor;
}

pub fn normalize_adapter_event(
    descriptor: AdapterDescriptor,
    input: AdapterInput,
) -> Result<NormalizedGameEvent, EventRejectReason> {
    if !descriptor.protocol_versions.contains(&EVENT_SCHEMA_VERSION) {
        return Err(EventRejectReason::UnsupportedSchema);
    }
    if !input.confidence.is_finite() || !(0.0..=1.0).contains(&input.confidence) {
        return Err(EventRejectReason::InvalidQuality);
    }
    Ok(NormalizedGameEvent {
        schema_version: EVENT_SCHEMA_VERSION,
        event_id: input.event_id,
        game_id: descriptor.game_id,
        adapter_id: descriptor.adapter_id,
        source_id: input.source_id,
        sequence: input.sequence,
        occurred_at_unix_ms: input.occurred_at_unix_ms,
        event_type: input.event_type,
        quality: EventQuality { confidence: input.confidence, trust: SourceTrust::Unverified },
        context: input.context,
        payload: input.payload,
    })
}

struct RegisteredAdapter {
    implementation: Arc<dyn GameAdapter>,
    descriptor: AdapterDescriptor,
    trust: SourceTrust,
}

#[derive(Default)]
pub struct AdapterRegistry {
    adapters: HashMap<String, RegisteredAdapter>,
}

impl AdapterRegistry {
    pub fn register(&mut self, adapter: Arc<dyn GameAdapter>, trust: SourceTrust) -> Result<(), &'static str> {
        let descriptor = adapter.descriptor();
        if !valid_identifier(&descriptor.adapter_id) || !valid_identifier(&descriptor.game_id)
            || descriptor.protocol_versions.is_empty()
            || !descriptor.protocol_versions.contains(&EVENT_SCHEMA_VERSION)
        {
            return Err("invalid adapter descriptor");
        }
        if self.adapters.contains_key(&descriptor.adapter_id) {
            return Err("adapter already registered");
        }
        if self.adapters.len() >= MAX_REGISTERED_ADAPTERS {
            return Err("adapter registry capacity reached");
        }
        self.adapters.insert(descriptor.adapter_id.clone(), RegisteredAdapter {
            implementation: adapter,
            descriptor,
            trust,
        });
        Ok(())
    }

    pub fn descriptor(&self, adapter_id: &str) -> Option<AdapterDescriptor> {
        self.adapters.get(adapter_id).map(|registered| registered.descriptor.clone())
    }

    pub fn normalize(
        &self,
        adapter_id: &str,
        input: AdapterInput,
    ) -> Result<NormalizedGameEvent, EventRejectReason> {
        let registered = self.adapters.get(adapter_id)
            .ok_or(EventRejectReason::InvalidIdentifier)?;
        let mut event = normalize_adapter_event(registered.descriptor.clone(), input)?;
        // Trust is assigned only by the desktop registration boundary.
        event.quality.trust = registered.trust;
        Ok(event)
    }

    pub fn len(&self) -> usize {
        self.adapters.len()
    }

    pub fn is_empty(&self) -> bool {
        self.adapters.is_empty()
    }
}

#[derive(Default)]
struct EventProcessor {
    seen_ids: HashSet<String>,
    recent_ids: VecDeque<(String, u64)>,
    last_sequences: HashMap<String, (u64, u64)>,
}

impl EventProcessor {
    fn ingest(
        &mut self,
        event: NormalizedGameEvent,
        received_at_unix_ms: u64,
    ) -> Result<AcceptedGameEvent, EventRejectReason> {
        if event.schema_version != EVENT_SCHEMA_VERSION {
            return Err(EventRejectReason::UnsupportedSchema);
        }
        if !valid_identifier(&event.game_id)
            || !valid_identifier(&event.adapter_id)
            || !valid_identifier(&event.source_id)
        {
            return Err(EventRejectReason::InvalidIdentifier);
        }
        if event.event_type.is_empty() || event.event_type.len() > MAX_EVENT_TYPE_BYTES
            || !event.event_type.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
        {
            return Err(EventRejectReason::InvalidEventType);
        }
        if !event.quality.confidence.is_finite()
            || !(0.0..=1.0).contains(&event.quality.confidence)
        {
            return Err(EventRejectReason::InvalidQuality);
        }
        if event.context.session_id.as_deref().is_some_and(|id| !valid_identifier(id))
            || event.context.entity.as_ref().is_some_and(|entity| {
                !valid_identifier(&entity.id) || !valid_identifier(&entity.kind)
            })
        {
            return Err(EventRejectReason::InvalidIdentifier);
        }
        let mut payload_size = BoundedPayloadWriter { written: 0 };
        serde_json::to_writer(&mut payload_size, &event.payload)
            .map_err(|_| EventRejectReason::PayloadTooLarge)?;

        let has_ordering_metadata = event.event_id.is_some()
            || event.sequence.is_some()
            || event.occurred_at_unix_ms.is_some();
        if has_ordering_metadata {
            if event.event_id.is_none() { return Err(EventRejectReason::MissingEventId); }
            if event.sequence.is_none() { return Err(EventRejectReason::MissingSequence); }
            if event.occurred_at_unix_ms.is_none() { return Err(EventRejectReason::MissingTimestamp); }
        }
        // Session identity is part of the stream key: sequence counters and event IDs may restart with a new session.
        let session_id = event.context.session_id.as_deref().unwrap_or("");
        let source_key = format!("{}:{}:{}:{}", event.game_id, event.adapter_id, event.source_id, session_id);
        let deduplication_key = event.event_id.as_deref().map(|id| format!("{source_key}:{id}"));
        if let Some(id) = event.event_id.as_deref() {
            if id.is_empty() || id.len() > MAX_EVENT_ID_BYTES
                || !id.bytes().all(|b| b.is_ascii_graphic())
            {
                return Err(EventRejectReason::InvalidIdentifier);
            }
            self.prune_ids(received_at_unix_ms);
            if deduplication_key.as_ref().is_some_and(|key| self.seen_ids.contains(key)) {
                return Err(EventRejectReason::Duplicate);
            }
        }
        if let Some(timestamp) = event.occurred_at_unix_ms {
            if timestamp > received_at_unix_ms.saturating_add(MAX_FUTURE_SKEW_MS) {
                return Err(EventRejectReason::FutureTimestamp);
            }
            if received_at_unix_ms.saturating_sub(timestamp) > MAX_EVENT_AGE_MS {
                return Err(EventRejectReason::Stale);
            }
        }

        if let Some(sequence) = event.sequence {
            if sequence == 0 { return Err(EventRejectReason::OutOfOrder); }
            self.last_sequences.retain(|_, (_, last_seen)| {
                received_at_unix_ms.saturating_sub(*last_seen) <= 60_000
            });
            if let Some((previous, _)) = self.last_sequences.get(&source_key) {
                if sequence <= *previous { return Err(EventRejectReason::OutOfOrder); }
            } else if self.last_sequences.len() >= MAX_TRACKED_SOURCES {
                return Err(EventRejectReason::SourceCapacityReached);
            }
            self.last_sequences.insert(source_key, (sequence, received_at_unix_ms));
        }

        if let Some(key) = deduplication_key {
            self.seen_ids.insert(key.clone());
            self.recent_ids.push_back((key, received_at_unix_ms));
            while self.recent_ids.len() > MAX_DEDUPLICATION_ENTRIES {
                if let Some((expired, _)) = self.recent_ids.pop_front() {
                    self.seen_ids.remove(&expired);
                }
            }
        }

        let effective_confidence = event.quality.confidence.min(event.quality.trust.baseline_confidence());
        Ok(AcceptedGameEvent { event, received_at_unix_ms, effective_confidence })
    }

    fn expire_inactive_sources(&mut self, now_ms: u64, timeout_ms: u64) -> Vec<String> {
        let expired: Vec<String> = self.last_sequences.iter()
            .filter_map(|(source, (_, last_seen))| {
                (now_ms.saturating_sub(*last_seen) > timeout_ms).then(|| source.clone())
            })
            .collect();
        for source in &expired {
            self.last_sequences.remove(source);
        }
        expired
    }

    fn prune_ids(&mut self, now_ms: u64) {
        // Receipt timestamps can arrive out of order when concurrent callers
        // capture them before taking the processor lock. Scan the bounded cache
        // rather than assuming the deque is timestamp-sorted.
        let mut expired_ids = Vec::new();
        self.recent_ids.retain(|(key, seen_at)| {
            let keep = now_ms.saturating_sub(*seen_at) <= DEDUPLICATION_WINDOW_MS;
            if !keep {
                expired_ids.push(key.clone());
            }
            keep
        });
        for key in expired_ids {
            self.seen_ids.remove(&key);
        }
    }
}

/// Shared adapter-to-consumer pipeline. Register adapters before starting ingress
/// workers, then submit every source through the same normalization and validation path.
pub struct GameEventPipeline {
    registry: AdapterRegistry,
    processor: Mutex<EventProcessor>,
}

impl Default for GameEventPipeline {
    fn default() -> Self {
        Self {
            registry: AdapterRegistry::default(),
            processor: Mutex::new(EventProcessor::default()),
        }
    }
}

impl GameEventPipeline {
    pub fn register_adapter(&mut self, adapter: Arc<dyn GameAdapter>, trust: SourceTrust) -> Result<(), &'static str> {
        self.registry.register(adapter, trust)
    }

    pub fn ingest(
        &self,
        adapter_id: &str,
        input: AdapterInput,
        received_at_unix_ms: u64,
    ) -> Result<AcceptedGameEvent, EventRejectReason> {
        let normalized = self.registry.normalize(adapter_id, input)?;
        self.processor.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
            .ingest(normalized, received_at_unix_ms)
    }

    pub fn expire_inactive_sources(&self, now_ms: u64, timeout_ms: u64) -> Vec<String> {
        self.processor.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
            .expire_inactive_sources(now_ms, timeout_ms)
    }
}

struct BoundedPayloadWriter {
    written: usize,
}

impl Write for BoundedPayloadWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let next = self.written.saturating_add(buffer.len());
        if next > MAX_PAYLOAD_BYTES {
            return Err(io::Error::new(io::ErrorKind::Other, "payload limit exceeded"));
        }
        self.written = next;
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn valid_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_IDENTIFIER_BYTES
        && value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;

    fn event(id: &str, sequence: u64, timestamp: u64) -> NormalizedGameEvent {
        NormalizedGameEvent {
            schema_version: EVENT_SCHEMA_VERSION,
            event_id: Some(id.into()),
            game_id: "example.game".into(),
            adapter_id: "example.adapter".into(),
            source_id: "process-1".into(),
            sequence: Some(sequence),
            occurred_at_unix_ms: Some(timestamp),
            event_type: "player.state".into(),
            quality: EventQuality { confidence: 0.9, trust: SourceTrust::GameAdapter },
            context: EventContext::default(),
            payload: json!({"active": true}),
        }
    }

    struct ExampleAdapter;
    impl GameAdapter for ExampleAdapter {
        fn descriptor(&self) -> AdapterDescriptor {
            AdapterDescriptor {
                adapter_id: "example.adapter".into(),
                game_id: "example.game".into(),
                protocol_versions: vec![EVENT_SCHEMA_VERSION],
            }
        }
    }

    #[test]
    fn registry_accepts_independent_adapters_and_rejects_duplicates() {
        let mut registry = AdapterRegistry::default();
        assert!(registry.register(Arc::new(ExampleAdapter), SourceTrust::GameAdapter).is_ok());
        assert_eq!(registry.descriptor("example.adapter").unwrap().game_id, "example.game");
        assert!(registry.register(Arc::new(ExampleAdapter), SourceTrust::GameAdapter).is_err());
        let normalized = registry.normalize("example.adapter", AdapterInput {
            event_id: Some("example-1".into()),
            source_id: "process-1".into(),
            sequence: Some(1),
            occurred_at_unix_ms: Some(10_000),
            event_type: "player.state".into(),
            confidence: 1.0,
            context: EventContext::default(),
            payload: json!({"active": true}),
        }).unwrap();
        assert_eq!(normalized.adapter_id, "example.adapter");
    }

    #[test]
    fn processor_accepts_fresh_event_and_caps_source_confidence() {
        let accepted = EventProcessor::default().ingest(event("evt-1", 1, 10_000), 10_000).unwrap();
        assert_eq!(accepted.effective_confidence, 0.8);
        assert_eq!(accepted.received_at_unix_ms, 10_000);
    }

    #[test]
    fn shared_pipeline_normalizes_and_processes_adapter_events() {
        let mut pipeline = GameEventPipeline::default();
        pipeline.register_adapter(Arc::new(ExampleAdapter), SourceTrust::GameAdapter).unwrap();
        let input = AdapterInput {
            event_id: Some("pipeline-event-1".into()),
            source_id: "process-1".into(),
            sequence: Some(1),
            occurred_at_unix_ms: Some(10_000),
            event_type: "player.state".into(),
            confidence: 1.0,
            context: EventContext::default(),
            payload: json!({"active": true}),
        };
        let accepted = pipeline.ingest("example.adapter", input.clone(), 10_000).unwrap();
        assert_eq!(accepted.event.game_id, "example.game");
        assert_eq!(accepted.effective_confidence, 0.8);
        assert_eq!(
            pipeline.ingest("example.adapter", input, 10_001),
            Err(EventRejectReason::Duplicate)
        );
    }

    #[test]
    fn processor_rejects_duplicate_and_non_monotonic_sequence() {
        let mut processor = EventProcessor::default();
        assert!(processor.ingest(event("evt-1", 1, 10_000), 10_000).is_ok());
        assert_eq!(processor.ingest(event("evt-1", 2, 10_001), 10_001), Err(EventRejectReason::Duplicate));
        assert_eq!(processor.ingest(event("evt-2", 1, 10_001), 10_001), Err(EventRejectReason::OutOfOrder));
    }

    #[test]
    fn processor_rejects_stale_future_and_oversized_payloads() {
        let mut processor = EventProcessor::default();
        assert_eq!(processor.ingest(event("old", 1, 1), 10_000), Err(EventRejectReason::Stale));
        assert_eq!(processor.ingest(event("future", 2, 10_600), 10_000), Err(EventRejectReason::FutureTimestamp));
        let mut oversized = event("large", 3, 10_000);
        oversized.payload = json!({"blob": "x".repeat(MAX_PAYLOAD_BYTES)});
        assert_eq!(processor.ingest(oversized, 10_000), Err(EventRejectReason::PayloadTooLarge));
    }

    #[test]
    fn payload_at_exact_byte_limit_is_accepted() {
        let mut item = event("boundary", 1, 10_000);
        item.payload = json!({"blob": "x".repeat(MAX_PAYLOAD_BYTES - 11)});
        assert_eq!(serde_json::to_vec(&item.payload).unwrap().len(), MAX_PAYLOAD_BYTES);
        assert!(EventProcessor::default().ingest(item, 10_000).is_ok());
    }

    #[test]
    fn legacy_events_without_ordering_metadata_remain_accepted() {
        let mut legacy = event("unused", 1, 10_000);
        legacy.event_id = None;
        legacy.sequence = None;
        legacy.occurred_at_unix_ms = None;
        assert!(EventProcessor::default().ingest(legacy, 10_000).is_ok());
    }

    #[test]
    fn event_ids_are_scoped_to_their_source_stream() {
        let mut processor = EventProcessor::default();
        assert!(processor.ingest(event("same-id", 1, 10_000), 10_000).is_ok());
        let mut other_source = event("same-id", 1, 10_000);
        other_source.source_id = "process-2".into();
        assert!(processor.ingest(other_source, 10_000).is_ok());
    }

    #[test]
    fn source_sequence_state_expires_after_inactivity() {
        let mut processor = EventProcessor::default();
        assert!(processor.ingest(event("first", 1, 10_000), 10_000).is_ok());
        let mut restarted = event("restart", 1, 71_001);
        assert!(processor.ingest(restarted.clone(), 71_001).is_ok());
        restarted.event_id = Some("restart-2".into());
        restarted.sequence = Some(2);
        restarted.occurred_at_unix_ms = Some(71_002);
        assert!(processor.ingest(restarted, 71_002).is_ok());
    }

    #[test]
    fn pipeline_reports_inactive_source_streams() {
        let mut pipeline = GameEventPipeline::default();
        pipeline.register_adapter(Arc::new(ExampleAdapter), SourceTrust::GameAdapter).unwrap();
        pipeline.ingest("example.adapter", AdapterInput {
            event_id: Some("heartbeat-1".into()),
            source_id: "process-1".into(),
            sequence: Some(1),
            occurred_at_unix_ms: Some(10_000),
            event_type: "player.state".into(),
            confidence: 1.0,
            context: EventContext::default(),
            payload: json!({"active": true}),
        }, 10_000).unwrap();

        let expired = pipeline.expire_inactive_sources(12_001, 2_000);
        assert_eq!(expired, vec!["example.game:example.adapter:process-1:".to_string()]);
    }

    #[test]
    fn partial_ordering_metadata_is_rejected() {
        let mut partial = event("partial", 1, 10_000);
        partial.sequence = None;
        assert_eq!(
            EventProcessor::default().ingest(partial, 10_000),
            Err(EventRejectReason::MissingSequence)
        );
    }

    #[test]
    fn session_and_entity_context_is_validated() {
        let mut invalid_session = event("bad-session", 1, 10_000);
        invalid_session.context.session_id = Some("session id with spaces".into());
        assert_eq!(
            EventProcessor::default().ingest(invalid_session, 10_000),
            Err(EventRejectReason::InvalidIdentifier)
        );

        let mut invalid_entity = event("bad-entity", 1, 10_000);
        invalid_entity.context.entity = Some(EventEntity {
            id: "entity-1".into(),
            kind: "vehicle type".into(),
            scope: EntityScope::SelfEntity,
        });
        assert_eq!(
            EventProcessor::default().ingest(invalid_entity, 10_000),
            Err(EventRejectReason::InvalidIdentifier)
        );

        let mut valid = event("valid-context", 1, 10_000);
        valid.context = EventContext {
            session_id: Some("session-1".into()),
            entity: Some(EventEntity {
                id: "entity-1".into(),
                kind: "vehicle".into(),
                scope: EntityScope::SelfEntity,
            }),
        };
        assert!(EventProcessor::default().ingest(valid, 10_000).is_ok());
    }
    #[test]
    fn registration_assigns_trust_instead_of_accepting_adapter_claims() {
        let mut registry = AdapterRegistry::default();
        registry.register(Arc::new(ExampleAdapter), SourceTrust::AuthenticatedAdapter).unwrap();
        let normalized = registry.normalize("example.adapter", AdapterInput {
            event_id: Some("trust-test".into()),
            source_id: "process-1".into(),
            sequence: Some(1),
            occurred_at_unix_ms: Some(10_000),
            event_type: "player.state".into(),
            confidence: 1.0,
            context: EventContext::default(),
            payload: json!({"active": true}),
        }).unwrap();
        assert_eq!(normalized.quality.trust, SourceTrust::AuthenticatedAdapter);
    }

    #[test]
    fn new_session_resets_sequence_and_deduplication_scope() {
        let mut processor = EventProcessor::default();
        let mut first = event("reused-id", 1, 10_000);
        first.context.session_id = Some("session-a".into());
        assert!(processor.ingest(first, 10_000).is_ok());

        let mut next_session = event("reused-id", 1, 10_001);
        next_session.context.session_id = Some("session-b".into());
        assert!(processor.ingest(next_session, 10_001).is_ok());
    }

    #[test]
    fn source_capacity_is_bounded_at_configured_limit() {
        let mut processor = EventProcessor::default();
        for index in 0..MAX_TRACKED_SOURCES {
            let mut item = event(&format!("evt-{index}"), 1, 10_000);
            item.source_id = format!("source-{index}");
            assert!(processor.ingest(item, 10_000).is_ok());
        }
        let mut overflow = event("overflow", 1, 10_000);
        overflow.source_id = "source-overflow".into();
        assert_eq!(processor.ingest(overflow, 10_000), Err(EventRejectReason::SourceCapacityReached));
    }

    #[test]
    fn adapter_registry_is_bounded_at_configured_limit() {
        struct NamedAdapter(String);
        impl GameAdapter for NamedAdapter {
            fn descriptor(&self) -> AdapterDescriptor {
                AdapterDescriptor {
                    adapter_id: self.0.clone(),
                    game_id: "example.game".into(),
                    protocol_versions: vec![EVENT_SCHEMA_VERSION],
                }
            }
        }
        let mut registry = AdapterRegistry::default();
        for index in 0..MAX_REGISTERED_ADAPTERS {
            assert!(registry.register(
                Arc::new(NamedAdapter(format!("adapter-{index}"))),
                SourceTrust::Unverified
            ).is_ok());
        }
        assert_eq!(registry.len(), MAX_REGISTERED_ADAPTERS);
        assert!(registry.register(
            Arc::new(NamedAdapter("adapter-overflow".into())),
            SourceTrust::Unverified
        ).is_err());
    }

    #[test]
    fn deduplication_prunes_expired_ids_even_when_receipt_times_arrive_out_of_order() {
        let mut processor = EventProcessor::default();
        assert!(processor.ingest(event("newer-first", 1, 20_000), 20_000).is_ok());
        assert!(processor.ingest(event("older-second", 2, 5_000), 5_000).is_ok());

        let mut retry = event("older-second", 3, 16_000);
        assert!(processor.ingest(retry.clone(), 16_000).is_ok());
        retry.event_id = Some("newer-first".into());
        retry.sequence = Some(4);
        retry.occurred_at_unix_ms = Some(16_001);
        assert_eq!(
            processor.ingest(retry, 16_001),
            Err(EventRejectReason::Duplicate)
        );
    }

}
