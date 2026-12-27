//! Lightweight, deterministic core for Controller Hub's intelligent haptics.
//!
//! This module deliberately performs no device I/O and owns no HID handles.
//! Callers should run it on a dedicated worker and forward the resulting compact
//! output to the existing HID worker. The controller input path must never call
//! the evaluator directly.

use std::collections::VecDeque;
use std::time::Duration;

pub const MAX_PENDING_EVENTS: usize = 32;
const EVENT_TTL: Duration = Duration::from_millis(500);
const DEDUP_WINDOW: Duration = Duration::from_millis(45);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HapticEventKind {
    Impact,
    Damage,
    WeaponFire,
    Landing,
    MenuNavigation,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HapticEvent {
    pub kind: HapticEventKind,
    /// Normalized event strength. Invalid values are rejected at enqueue time.
    pub intensity: f32,
    pub occurred_at_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HapticProfile {
    pub enabled: bool,
    /// Global intensity multiplier, clamped to 0.0..=1.0.
    pub intensity: f32,
    /// Suppress effects below this normalized threshold.
    pub minimum_intensity: f32,
}

impl Default for HapticProfile {
    fn default() -> Self {
        Self {
            enabled: false,
            intensity: 0.7,
            minimum_intensity: 0.08,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HapticOutput {
    pub left_motor: u8,
    pub right_motor: u8,
    pub duration_ms: u16,
    pub priority: u8,
}

impl HapticOutput {
    pub const SILENT: Self = Self {
        left_motor: 0,
        right_motor: 0,
        duration_ms: 0,
        priority: 0,
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnqueueResult {
    Accepted,
    ReplacedOldest,
    DroppedLowPriority,
    Duplicate,
    Disabled,
    InvalidIntensity,
    InvalidContext,
    Expired,
}

/// Minimal universal provenance retained from an accepted Event Core event.
/// Raw payloads and adapter-specific identifiers deliberately stay outside the
/// haptics and learning paths.
#[derive(Debug, Clone, PartialEq)]
pub struct HapticLearningContext {
    pub game_id: String,
    pub adapter_id: String,
    pub event_type: String,
    pub effective_confidence: f32,
    /// Conservative cap learned only from repeated successful, positively rated deliveries.
    pub learned_intensity_cap: Option<f32>,
}

/// One selected event and its exact output decision. The context travels with
/// the decision instead of being reconstructed from timestamps or queue order.
#[derive(Debug, Clone, PartialEq)]
pub struct HapticDecision {
    pub output: HapticOutput,
    pub learning_context: Option<HapticLearningContext>,
    pub applied_intensity: f32,
}

#[derive(Debug, Clone)]
struct QueuedEvent {
    event: HapticEvent,
    queued_at_ms: u64,
    learning_context: Option<HapticLearningContext>,
}

/// Bounded deterministic rule evaluator. The legacy event path remains
/// allocation-free after construction; correlated Event Core metadata is a
/// bounded, owned sidecar. This module never spawns threads or performs I/O.
pub struct HapticEngine {
    profile: HapticProfile,
    pending: VecDeque<QueuedEvent>,
    last_event: Option<(HapticEventKind, u64)>,
}

impl HapticEngine {
    pub fn new(profile: HapticProfile) -> Self {
        Self {
            profile: sanitize_profile(profile),
            pending: VecDeque::with_capacity(MAX_PENDING_EVENTS),
            last_event: None,
        }
    }

    pub fn profile(&self) -> HapticProfile {
        self.profile
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.profile.enabled = enabled;
        if !enabled {
            self.pending.clear();
            self.last_event = None;
        }
    }

    pub fn set_profile(&mut self, profile: HapticProfile) {
        self.profile = sanitize_profile(profile);
        if !self.profile.enabled {
            self.pending.clear();
            self.last_event = None;
        }
    }

    pub fn pending_len(&self) -> usize {
        self.pending.len()
    }

    /// Enqueues one event. The caller supplies a monotonic millisecond clock;
    /// wall-clock timestamps must not be used.
    pub fn push(&mut self, event: HapticEvent, now_ms: u64) -> EnqueueResult {
        self.push_correlated(event, None, now_ms)
    }

    /// Enqueue an event with provenance from the universal Event Core.
    /// Validation and bounded-queue behavior are identical to the legacy API.
    pub fn push_correlated(
        &mut self,
        event: HapticEvent,
        learning_context: Option<HapticLearningContext>,
        now_ms: u64,
    ) -> EnqueueResult {
        if learning_context.as_ref().is_some_and(|context| {
            context.game_id.is_empty() || context.game_id.len() > 64
                || context.adapter_id.is_empty() || context.adapter_id.len() > 64
                || !context.game_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
                || !context.adapter_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
                || context.event_type.is_empty()
                || context.event_type.len() > 96
                || !context.event_type.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
                || !context.effective_confidence.is_finite()
                || !(0.0..=1.0).contains(&context.effective_confidence)
                || context.learned_intensity_cap.is_some_and(|cap| !cap.is_finite() || !(0.0..=1.0).contains(&cap))
        }) {
            return EnqueueResult::InvalidContext;
        }
        if !self.profile.enabled {
            return EnqueueResult::Disabled;
        }
        if !event.intensity.is_finite() || !(0.0..=1.0).contains(&event.intensity) {
            return EnqueueResult::InvalidIntensity;
        }

        // Event timestamps use the same monotonic clock as the evaluator. A zero
        // timestamp means "stamp on receipt" for integrations that cannot supply one.
        let event_at_ms = if event.occurred_at_ms == 0 {
            now_ms
        } else {
            event.occurred_at_ms.min(now_ms)
        };
        self.expire(now_ms);
        if now_ms.saturating_sub(event_at_ms) > EVENT_TTL.as_millis() as u64 {
            return EnqueueResult::Expired;
        }
        if self.last_event.is_some_and(|(kind, at)| {
            // Events from independent adapters can arrive out of timestamp order.
            // Saturating subtraction treated every older event as a zero-ms
            // duplicate, even when it was hundreds of milliseconds apart.
            kind == event.kind && event_at_ms.abs_diff(at) <= DEDUP_WINDOW.as_millis() as u64
        }) {
            return EnqueueResult::Duplicate;
        }

        let queued = QueuedEvent { event, queued_at_ms: event_at_ms, learning_context };
        let result = if self.pending.len() == MAX_PENDING_EVENTS {
            // Preserve high-value events under bursts: replace the oldest event
            // among the lowest priority, but never evict a higher-priority event.
            let lowest_priority = self.pending.iter()
                .map(|item| event_priority(item.event.kind))
                .min()
                .unwrap_or(0);
            if event_priority(event.kind) < lowest_priority {
                return EnqueueResult::DroppedLowPriority;
            }
            let replace_index = self.pending.iter().enumerate()
                .filter(|(_, item)| event_priority(item.event.kind) == lowest_priority)
                .min_by_key(|(_, item)| item.queued_at_ms)
                .map(|(index, _)| index)
                .unwrap_or(0);
            self.pending.remove(replace_index);
            self.pending.push_back(queued);
            EnqueueResult::ReplacedOldest
        } else {
            self.pending.push_back(queued);
            EnqueueResult::Accepted
        };
        self.last_event = Some((event.kind, event_at_ms));
        result
    }

    /// Evaluates the highest-priority non-expired event and returns one compact
    /// motor command. At most one event is consumed per call.
    pub fn next_output(&mut self, now_ms: u64) -> Option<HapticOutput> {
        self.next_decision(now_ms).map(|decision| decision.output)
    }

    /// Select the highest-priority event while preserving its exact provenance.
    /// Existing callers can continue using next_output without an API break.
    pub fn next_decision(&mut self, now_ms: u64) -> Option<HapticDecision> {
        if !self.profile.enabled {
            self.pending.clear();
            return None;
        }
        self.expire(now_ms);

        let index = self.pending.iter().enumerate()
            .max_by_key(|(_, queued)| event_priority(queued.event.kind))
            .map(|(index, _)| index)?;
        let queued = self.pending.remove(index)?;
        // One coalesced burst produces one prioritized pulse. Discard the lower
        // priority events from that same burst rather than leaving them stranded
        // until an unrelated future event wakes the evaluator.
        self.pending.clear();
        let event = queued.event;
        let learning_context = queued.learning_context;
        let learned_cap = learning_context.as_ref().and_then(|context| context.learned_intensity_cap).unwrap_or(1.0);
        let scaled = (event.intensity * self.profile.intensity).clamp(0.0, 1.0).min(learned_cap);
        if scaled < self.profile.minimum_intensity {
            return Some(HapticDecision {
                output: HapticOutput::SILENT,
                learning_context: None,
                applied_intensity: scaled,
            });
        }

        let (left, right, duration) = match event.kind {
            HapticEventKind::Impact => (0.90, 0.72, 85),
            HapticEventKind::Damage => (0.72, 1.00, 115),
            HapticEventKind::WeaponFire => (0.48, 0.82, 45),
            HapticEventKind::Landing => (1.00, 0.88, 125),
            HapticEventKind::MenuNavigation => (0.18, 0.18, 18),
        };

        Some(HapticDecision {
            output: HapticOutput {
                left_motor: (left * scaled * 255.0).round() as u8,
                right_motor: (right * scaled * 255.0).round() as u8,
                duration_ms: duration,
                priority: event_priority(event.kind),
            },
            learning_context,
            applied_intensity: scaled,
        })
    }

    fn expire(&mut self, now_ms: u64) {
        let ttl = EVENT_TTL.as_millis() as u64;
        self.pending.retain(|queued| now_ms.saturating_sub(queued.queued_at_ms) <= ttl);
    }
}

fn sanitize_profile(mut profile: HapticProfile) -> HapticProfile {
    profile.intensity = if profile.intensity.is_finite() {
        profile.intensity.clamp(0.0, 1.0)
    } else {
        0.0
    };
    profile.minimum_intensity = if profile.minimum_intensity.is_finite() {
        profile.minimum_intensity.clamp(0.0, 1.0)
    } else {
        1.0
    };
    profile
}

fn event_priority(kind: HapticEventKind) -> u8 {
    match kind {
        HapticEventKind::Damage => 5,
        HapticEventKind::Impact => 4,
        HapticEventKind::Landing => 3,
        HapticEventKind::WeaponFire => 2,
        HapticEventKind::MenuNavigation => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled_engine() -> HapticEngine {
        HapticEngine::new(HapticProfile { enabled: true, intensity: 1.0, minimum_intensity: 0.0 })
    }

    fn event(kind: HapticEventKind, intensity: f32, at: u64) -> HapticEvent {
        HapticEvent { kind, intensity, occurred_at_ms: at }
    }

    #[test]
    fn correlated_decision_preserves_the_selected_event_context() {
        let mut engine = enabled_engine();
        let context = HapticLearningContext {
            game_id: "gta-v".into(),
            adapter_id: "fivem.telemetry".into(),
            event_type: "combat.impact".into(),
            effective_confidence: 0.9,
            learned_intensity_cap: None,
        };
        assert_eq!(
            engine.push_correlated(
                event(HapticEventKind::Impact, 0.8, 10),
                Some(context.clone()),
                10,
            ),
            EnqueueResult::Accepted,
        );
        let decision = engine.next_decision(10).unwrap();
        assert_eq!(decision.learning_context, Some(context));
        assert_eq!(decision.output, engine_output_for(HapticEventKind::Impact, 0.8));
        assert!((decision.applied_intensity - 0.8).abs() < f32::EPSILON);
    }

    #[test]
    fn prioritized_burst_keeps_context_of_the_selected_event_only() {
        let mut engine = enabled_engine();
        let low_context = HapticLearningContext {
            game_id: "gta-v".into(),
            adapter_id: "fivem.telemetry".into(),
            event_type: "world.impact".into(),
            effective_confidence: 0.8,
            learned_intensity_cap: None,
        };
        let high_context = HapticLearningContext {
            game_id: "gta-v".into(),
            adapter_id: "fivem.telemetry".into(),
            event_type: "player.damage".into(),
            effective_confidence: 0.95,
            learned_intensity_cap: None,
        };
        assert_eq!(
            engine.push_correlated(event(HapticEventKind::Impact, 0.7, 10), Some(low_context), 10),
            EnqueueResult::Accepted,
        );
        assert_eq!(
            engine.push_correlated(event(HapticEventKind::Damage, 0.9, 11), Some(high_context.clone()), 11),
            EnqueueResult::Accepted,
        );
        let decision = engine.next_decision(11).unwrap();
        assert_eq!(decision.learning_context, Some(high_context));
        assert_eq!(decision.output.priority, event_priority(HapticEventKind::Damage));
        assert_eq!(engine.pending_len(), 0);
    }

    #[test]
    fn legacy_push_and_next_output_remain_compatible() {
        let mut engine = enabled_engine();
        assert_eq!(engine.push(event(HapticEventKind::Impact, 0.8, 10), 10), EnqueueResult::Accepted);
        assert!(engine.next_output(10).is_some());
    }

    fn engine_output_for(kind: HapticEventKind, intensity: f32) -> HapticOutput {
        let mut engine = enabled_engine();
        engine.push(event(kind, intensity, 10), 10);
        engine.next_output(10).unwrap()
    }

    #[test]
    fn correlated_context_rejects_invalid_confidence_and_event_types() {
        let mut engine = enabled_engine();
        let invalid = HapticLearningContext {
            game_id: "gta-v".into(),
            adapter_id: "fivem.telemetry".into(),
            event_type: "bad event".into(),
            effective_confidence: 0.9,
            learned_intensity_cap: None,
        };
        assert_eq!(
            engine.push_correlated(event(HapticEventKind::Impact, 0.8, 10), Some(invalid), 10),
            EnqueueResult::InvalidContext,
        );
    }

    #[test]
    fn confirmed_learning_cap_is_applied_without_exceeding_user_profile_intensity() {
        let mut engine = enabled_engine();
        let context = HapticLearningContext {
            game_id: "gta-v".into(),
            adapter_id: "fivem.telemetry".into(),
            event_type: "player.damage".into(),
            effective_confidence: 0.95,
            learned_intensity_cap: Some(0.3),
        };
        assert_eq!(
            engine.push_correlated(event(HapticEventKind::Damage, 0.9, 10), Some(context), 10),
            EnqueueResult::Accepted,
        );
        let decision = engine.next_decision(10).unwrap();
        assert!((decision.applied_intensity - 0.3).abs() < 0.001);
        assert!(decision.output.left_motor <= 77);
        assert!(decision.output.right_motor <= 77);
    }

    #[test]
    fn learning_provenance_does_not_change_the_haptic_output() {
        let mut plain = enabled_engine();
        let mut correlated = enabled_engine();
        let input = event(HapticEventKind::Landing, 0.64, 15);
        assert_eq!(plain.push(input, 15), EnqueueResult::Accepted);
        assert_eq!(
            correlated.push_correlated(
                input,
                Some(HapticLearningContext {
                    game_id: "gta-v".into(),
                    adapter_id: "fivem.telemetry".into(),
                    event_type: "movement.landing".into(),
                    effective_confidence: 0.88,
                    learned_intensity_cap: None,
                }),
                15,
            ),
            EnqueueResult::Accepted,
        );
        assert_eq!(plain.next_output(15), correlated.next_decision(15).map(|d| d.output));
    }

    #[test]
    fn disabled_by_default_and_ignores_events() {
        let mut engine = HapticEngine::new(HapticProfile::default());
        assert_eq!(engine.push(event(HapticEventKind::Impact, 1.0, 10), 10), EnqueueResult::Disabled);
        assert_eq!(engine.next_output(10), None);
    }

    #[test]
    fn disabling_clears_queued_events() {
        let mut engine = enabled_engine();
        assert_eq!(engine.push(event(HapticEventKind::Impact, 1.0, 10), 10), EnqueueResult::Accepted);
        engine.set_enabled(false);
        assert_eq!(engine.pending_len(), 0);
        assert_eq!(engine.next_output(10), None);
    }

    #[test]
    fn higher_priority_events_are_evaluated_first() {
        let mut engine = enabled_engine();
        engine.push(event(HapticEventKind::MenuNavigation, 1.0, 10), 10);
        engine.push(event(HapticEventKind::Damage, 1.0, 11), 11);
        assert_eq!(engine.next_output(11).unwrap().priority, 5);
        assert_eq!(engine.next_output(11), None);
    }

    #[test]
    fn duplicate_events_within_window_are_coalesced() {
        let mut engine = enabled_engine();
        assert_eq!(engine.push(event(HapticEventKind::WeaponFire, 0.5, 10), 10), EnqueueResult::Accepted);
        assert_eq!(engine.push(event(HapticEventKind::WeaponFire, 0.5, 20), 20), EnqueueResult::Duplicate);
        assert_eq!(engine.pending_len(), 1);
    }

    #[test]
    fn out_of_order_events_are_only_deduplicated_inside_the_time_window() {
        let mut engine = enabled_engine();
        assert_eq!(
            engine.push(event(HapticEventKind::Impact, 0.7, 500), 500),
            EnqueueResult::Accepted,
        );
        assert_eq!(
            engine.push(event(HapticEventKind::Impact, 0.8, 300), 500),
            EnqueueResult::Accepted,
        );
        assert_eq!(
            engine.push(event(HapticEventKind::Impact, 0.9, 320), 500),
            EnqueueResult::Duplicate,
        );
        assert_eq!(engine.pending_len(), 2);
    }

    #[test]
    fn queue_is_bounded_and_replaces_lowest_priority_oldest_event() {
        let mut engine = enabled_engine();
        // Keep all entries inside the 500ms TTL and space repeated event
        // kinds beyond the 45ms deduplication window.
        let kinds = [
            HapticEventKind::MenuNavigation,
            HapticEventKind::Impact,
            HapticEventKind::WeaponFire,
            HapticEventKind::Landing,
            HapticEventKind::Damage,
        ];
        for index in 0..MAX_PENDING_EVENTS {
            let at = index as u64 * 10;
            engine.push(event(kinds[index % kinds.len()], 0.5, at), at);
        }
        assert_eq!(engine.pending_len(), MAX_PENDING_EVENTS);
        assert_eq!(engine.push(event(HapticEventKind::Impact, 0.8, 400), 400), EnqueueResult::ReplacedOldest);
        assert_eq!(engine.pending_len(), MAX_PENDING_EVENTS);
        assert_eq!(engine.next_output(400).unwrap().priority, 5);
    }

    #[test]
    fn low_priority_event_cannot_evict_higher_priority_events() {
        let mut engine = enabled_engine();
        let kinds = [
            HapticEventKind::Damage,
            HapticEventKind::Impact,
            HapticEventKind::Landing,
            HapticEventKind::WeaponFire,
        ];
        for index in 0..MAX_PENDING_EVENTS {
            let at = index as u64 * 10;
            engine.push(event(kinds[index % kinds.len()], 0.5, at), at);
        }
        assert_eq!(
            engine.push(event(HapticEventKind::MenuNavigation, 0.9, 400), 400),
            EnqueueResult::DroppedLowPriority
        );
        assert_eq!(engine.pending_len(), MAX_PENDING_EVENTS);
        assert_eq!(engine.next_output(400).unwrap().priority, 5);
    }

    #[test]
    fn expired_events_are_discarded() {
        let mut engine = enabled_engine();
        engine.push(event(HapticEventKind::Impact, 1.0, 10), 10);
        assert_eq!(engine.next_output(511), None);
    }

    #[test]
    fn stale_events_are_rejected() {
        let mut engine = enabled_engine();
        assert_eq!(engine.push(event(HapticEventKind::Impact, 1.0, 1), 600), EnqueueResult::Expired);
        assert_eq!(engine.pending_len(), 0);
    }

    #[test]
    fn invalid_intensities_are_rejected() {
        let mut engine = enabled_engine();
        assert_eq!(engine.push(event(HapticEventKind::Impact, f32::NAN, 1), 1), EnqueueResult::InvalidIntensity);
        assert_eq!(engine.push(event(HapticEventKind::Impact, 1.5, 1), 1), EnqueueResult::InvalidIntensity);
    }

    #[test]
    fn profile_values_are_clamped_and_non_finite_values_are_safe() {
        let engine = HapticEngine::new(HapticProfile {
            enabled: true, intensity: f32::INFINITY, minimum_intensity: -2.0,
        });
        assert_eq!(engine.profile().intensity, 0.0);
        assert_eq!(engine.profile().minimum_intensity, 0.0);
    }

    #[test]
    fn output_is_scaled_by_profile_intensity() {
        let mut engine = HapticEngine::new(HapticProfile {
            enabled: true, intensity: 0.5, minimum_intensity: 0.0,
        });
        engine.push(event(HapticEventKind::Impact, 1.0, 1), 1);
        let output = engine.next_output(1).unwrap();
        assert_eq!(output.left_motor, 115);
        assert_eq!(output.right_motor, 92);
    }
}
