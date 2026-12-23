//! Localhost-only, versioned game-event ingress. Adapters submit normalized events here.
//! The bridge is isolated from the controller input worker and never writes HID input.
use crate::controller::ControllerService;
use crate::haptics::HapticEventKind;
use crate::games::telemetry_runtime::FiveMTelemetryRuntime;
use crate::games::event_core::{AdapterInput, EventContext, GameEventPipeline};
use crate::games::fivem_adapter::FiveMAdapter;
use std::io::{BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const ADDRESS: &str = "127.0.0.1:47831";
const MAX_BODY_BYTES: usize = 1024;
const MAX_HEADER_BYTES: usize = 8192;
const MAX_HEADER_COUNT: usize = 32;
const MAX_REQUEST_LINE_BYTES: usize = 256;
const MAX_REQUESTS_PER_SECOND: u32 = 30;
const VEHICLE_WATCHDOG: Duration = Duration::from_millis(750);
const WATCHDOG_TICK: Duration = Duration::from_millis(100);
const MAX_ACTIVE_CONNECTIONS: usize = 8;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct IncomingEvent {
    #[serde(default = "default_schema_version")]
    schema_version: u8,
    #[serde(default = "default_source")]
    source: String,
    event: String,
    #[serde(default)]
    event_id: Option<String>,
    #[serde(default)]
    source_id: Option<String>,
    #[serde(default)]
    sequence: Option<u64>,
    #[serde(default)]
    occurred_at_unix_ms: Option<u64>,
    #[serde(default)]
    intensity: Option<f32>,
    #[serde(default)]
    throttle: Option<f32>,
    #[serde(default)]
    brake: Option<f32>,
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
    is_driver: Option<bool>,
    #[serde(default)]
    driving_vehicle: Option<bool>,
    #[serde(default)]
    seated_vehicle: Option<bool>,
}

impl IncomingEvent {
    fn damage_intensity(&self) -> Option<f32> {
        if self.throttle.is_some() || self.brake.is_some()
            || self.speed_kmh.is_some() || self.rpm.is_some() || self.gear.is_some()
            || self.vehicle_model_hash.is_some() || self.engine_rev_ratio.is_some()
            || self.is_driver.is_some() || self.driving_vehicle.is_some() || self.seated_vehicle.is_some() {
            return None;
        }
        let intensity = self.intensity?;
        (intensity.is_finite() && (0.0..=1.0).contains(&intensity)).then_some(intensity)
    }

    fn vehicle_controls(&self) -> Option<(f32, f32)> {
        if self.intensity.is_some() { return None; }
        let (throttle, brake) = (self.throttle?, self.brake?);
        if !throttle.is_finite() || !brake.is_finite()
            || !(0.0..=1.0).contains(&throttle) || !(0.0..=1.0).contains(&brake) {
            return None;
        }
        Some((throttle, brake))
    }
}

fn default_schema_version() -> u8 { 1 }
fn default_source() -> String { "legacy-fivem".to_string() }

fn normalize_vehicle_model_hash(value: i64) -> Option<i32> {
    if value < i32::MIN as i64 || value > u32::MAX as i64 {
        return None;
    }
    Some(value as u32 as i32)
}

struct ConnectionSlot(Arc<AtomicUsize>);

impl ConnectionSlot {
    fn try_acquire(active: &Arc<AtomicUsize>) -> Option<Self> {
        active.fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
            (count < MAX_ACTIVE_CONNECTIONS).then_some(count + 1)
        }).ok().map(|_| Self(Arc::clone(active)))
    }
}

impl Drop for ConnectionSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

#[derive(Default)]
struct RateWindow { started_at: Option<Instant>, requests: u32 }

struct BridgeState {
    last_vehicle_heartbeat: Mutex<Option<Instant>>,
    rate_window: Mutex<RateWindow>,
    event_pipeline: GameEventPipeline,
}
impl BridgeState {
    fn new() -> Self {
        let mut event_pipeline = GameEventPipeline::default();
        let _ = event_pipeline.register_adapter(Arc::new(FiveMAdapter));
        Self {
            last_vehicle_heartbeat: Mutex::new(None),
            rate_window: Mutex::new(RateWindow::default()),
            event_pipeline,
        }
    }
    fn accept_normalized_event(&self, incoming: &IncomingEvent) -> Result<crate::games::event_core::AcceptedGameEvent, crate::games::event_core::EventRejectReason> {
        let metadata_fields = [
            incoming.event_id.is_some(),
            incoming.source_id.is_some(),
            incoming.sequence.is_some(),
            incoming.occurred_at_unix_ms.is_some(),
        ];
        let metadata_count = metadata_fields.iter().filter(|present| **present).count();
        if metadata_count != 0 && metadata_count != metadata_fields.len() {
            return Err(crate::games::event_core::EventRejectReason::IncompleteOrderingMetadata);
        }
        let payload = match incoming.event.as_str() {
            "player.damage" | "damage" => serde_json::json!({
                "intensity": incoming.intensity,
            }),
            "vehicle.state" | "vehicle" => serde_json::json!({
                "throttle": incoming.throttle,
                "brake": incoming.brake,
                "speed_kmh": incoming.speed_kmh,
                "rpm": incoming.rpm,
                "gear": incoming.gear,
                "vehicle_model_hash": incoming.vehicle_model_hash,
                "engine_rev_ratio": incoming.engine_rev_ratio,
                "is_driver": incoming.is_driver,
                "driving_vehicle": incoming.driving_vehicle,
                "seated_vehicle": incoming.seated_vehicle,
            }),
            _ => return Err(crate::games::event_core::EventRejectReason::InvalidEventType),
        };
        let input = AdapterInput {
            event_id: incoming.event_id.clone(),
            source_id: incoming.source_id.clone().unwrap_or_else(|| incoming.source.clone()),
            sequence: incoming.sequence,
            occurred_at_unix_ms: incoming.occurred_at_unix_ms,
            event_type: incoming.event.clone(),
            confidence: 1.0,
            context: EventContext::default(),
            payload,
        };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default().as_millis().min(u64::MAX as u128) as u64;
        self.event_pipeline.ingest("fivem", input, now)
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

pub fn start(service: ControllerService, telemetry: Arc<FiveMTelemetryRuntime>) {
    let state = Arc::new(BridgeState::new());
    let watchdog_state = Arc::clone(&state);
    let watchdog_service = service.clone();
    let _ = thread::Builder::new().name("controller-hub-game-event-watchdog".into()).spawn(move || {
        let mut reset_sent = true;
        let mut next_reset_retry = Instant::now();
        loop {
            thread::sleep(WATCHDOG_TICK);
            // Serialize watchdog reset with heartbeat refresh. Without holding
            // this lock through queue submission, a fresh driving event could
            // arrive after the stale check and then be overwritten by this reset.
            let mut heartbeat = watchdog_state.last_vehicle_heartbeat.lock().unwrap_or_else(|p| p.into_inner());
            let expired = heartbeat.is_some_and(|at| at.elapsed() > VEHICLE_WATCHDOG);
            if expired && !reset_sent && Instant::now() >= next_reset_retry {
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
    });

    let _ = thread::Builder::new().name("controller-hub-game-event-bridge".into()).spawn(move || {
        let listener = match TcpListener::bind(ADDRESS) {
            Ok(listener) => listener,
            Err(error) => {
                crate::diagnostics::record("game_bridge", &format!("listener_unavailable address={ADDRESS} error={error}"));
                return;
            }
        };
        crate::diagnostics::record("game_bridge", &format!("listening address={ADDRESS}"));
        let active_connections = Arc::new(AtomicUsize::new(0));
        for incoming in listener.incoming() {
            match incoming {
                Ok(stream) => {
                    let Some(slot) = ConnectionSlot::try_acquire(&active_connections) else {
                        crate::diagnostics::record("game_bridge", "connection_limit_reached");
                        drop(stream);
                        continue;
                    };
                    let connection_service = service.clone();
                    let connection_state = Arc::clone(&state);
                    let connection_telemetry = Arc::clone(&telemetry);
                    let spawn = thread::Builder::new()
                        .name("controller-hub-game-event-request".into())
                        .spawn(move || {
                            let _slot = slot;
                            handle_connection(
                                stream,
                                &connection_service,
                                &connection_state,
                                &connection_telemetry,
                            );
                        });
                    if let Err(error) = spawn {
                        crate::diagnostics::record("game_bridge", &format!("connection_worker_spawn_failed error={error}"));
                    }
                }
                Err(error) => crate::diagnostics::record("game_bridge", &format!("accept_failed error={error}")),
            }
        }
    });
}

fn handle_connection(stream: TcpStream, service: &ControllerService, state: &BridgeState, telemetry: &FiveMTelemetryRuntime) {
    let _peer = match stream.peer_addr() {
        Ok(peer) if peer.ip().is_loopback() => peer,
        _ => return,
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(300)));
    let mut reader = BufReader::new(stream);
    let mut request_line = Vec::new();
    if read_bounded_line(&mut reader, &mut request_line, MAX_REQUEST_LINE_BYTES).is_err() { return; }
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
        if read_bounded_line(&mut reader, &mut header, MAX_HEADER_BYTES).is_err() { return; }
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

    // This listener is for the FiveM NUI adapter only. A loopback POST from
    // an arbitrary website must not be able to trigger local haptics (simple
    // text/plain requests do not require a browser CORS preflight).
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
    if reader.read_exact(&mut body).is_err() {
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
    if matches!(event.event.as_str(), "vehicle.state" | "vehicle") && event.source != "fivem" {
        respond(reader.get_mut(), "403 Forbidden", origin.as_deref());
        return;
    }
    let payload_valid = match event.event.as_str() {
        "vehicle.state" | "vehicle" => {
            if event.source != "fivem" { false }
            else if let Some((_throttle, _brake)) = event.vehicle_controls() {
                !event.speed_kmh.is_some_and(|v| !v.is_finite() || !(0.0..=600.0).contains(&v))
                    && !event.rpm.is_some_and(|v| !v.is_finite() || !(0.0..=30_000.0).contains(&v))
                    && !event.engine_rev_ratio.is_some_and(|v| !v.is_finite() || !(0.0..=1.0).contains(&v))
                    && !event.gear.is_some_and(|v| !(-1..=16).contains(&v))
                    && !event.vehicle_model_hash.is_some_and(|v| normalize_vehicle_model_hash(v).is_none())
            } else { false }
        }
        "player.damage" | "damage" => event.damage_intensity().is_some(),
        _ => {
            respond(reader.get_mut(), "422 Unprocessable Entity", origin.as_deref());
            return;
        }
    };
    if !payload_valid {
        respond(reader.get_mut(), "400 Bad Request", origin.as_deref());
        return;
    }
    let accepted_event = match state.accept_normalized_event(&event) {
        Ok(accepted) => accepted,
        Err(reason) => {
            let status = match reason {
                crate::games::event_core::EventRejectReason::Duplicate
                | crate::games::event_core::EventRejectReason::Stale
                | crate::games::event_core::EventRejectReason::FutureTimestamp
                | crate::games::event_core::EventRejectReason::OutOfOrder => "409 Conflict",
                _ => "400 Bad Request",
            };
            respond(reader.get_mut(), status, origin.as_deref());
            return;
        }
    };
    match accepted_event.event.event_type.as_str() {
        "vehicle.state" | "vehicle" => {
            let Some((throttle, brake)) = event.vehicle_controls() else {
                respond(reader.get_mut(), "400 Bad Request", origin.as_deref());
                return;
            };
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
            state.heartbeat();
            telemetry.ingest_bridge_vehicle_state(
                event.source.clone(), throttle, brake,
                event.speed_kmh, event.rpm, event.gear, event.vehicle_model_hash.and_then(normalize_vehicle_model_hash), event.engine_rev_ratio,
                event.is_driver.unwrap_or(false) && event.driving_vehicle.unwrap_or(false),
                event.seated_vehicle.unwrap_or(false),
            );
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
            let Some(intensity) = event.damage_intensity() else {
                respond(reader.get_mut(), "400 Bad Request", origin.as_deref());
                return;
            };
            match service.submit_haptic_event(HapticEventKind::Damage, intensity) {
                Ok(()) => {
                    // Avoid synchronous file I/O for high-frequency accepted events.
                    respond(reader.get_mut(), "204 No Content", origin.as_deref());
                }
                Err(error) => {
                    crate::diagnostics::record("game_bridge", &format!("event_rejected error={error}"));
                    respond(reader.get_mut(), "503 Service Unavailable", origin.as_deref());
                }
            }
        }
        _ => respond(reader.get_mut(), "422 Unprocessable Entity", origin.as_deref()),
    }
}

fn read_bounded_line<R: Read>(reader: &mut R, line: &mut Vec<u8>, limit: usize) -> std::io::Result<()> {
    let mut byte = [0u8; 1];
    loop {
        reader.read_exact(&mut byte)?;
        line.push(byte[0]);
        if line.len() > limit { return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "line too long")); }
        if byte[0] == b'\n' { return Ok(()); }
    }
}

fn is_allowed_nui_origin(origin: &str) -> bool {
    // The adapter folder/resource name is intentionally fixed. Accepting any
    // cfx-nui-* origin would let an unrelated server resource submit localhost
    // events and potentially trigger local haptics.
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
mod event_payload_tests {
    use super::{BridgeState, IncomingEvent};

    fn parse(raw: &str) -> IncomingEvent {
        serde_json::from_str(raw).expect("event JSON should deserialize")
    }

    #[test]
    fn damage_requires_intensity_and_rejects_vehicle_fields() {
        assert_eq!(
            parse(r#"{"event":"player.damage","intensity":0.65}"#).damage_intensity(),
            Some(0.65)
        );
        assert!(parse(r#"{"event":"player.damage"}"#).damage_intensity().is_none());
        assert!(parse(r#"{"event":"player.damage","intensity":0.65,"throttle":0.2}"#)
            .damage_intensity().is_none());
        assert!(parse(r#"{"event":"player.damage","intensity":1.1}"#)
            .damage_intensity().is_none());
    }

    #[test]
    fn unknown_json_fields_are_rejected() {
        assert!(serde_json::from_str::<IncomingEvent>(
            r#"{"event":"player.damage","intensity":0.3,"unexpected":true}"#
        ).is_err());
    }

    #[test]
    fn vehicle_requires_both_pedals_and_rejects_damage_intensity() {
        assert_eq!(
            parse(r#"{"event":"vehicle.state","throttle":0.4,"brake":0.1}"#).vehicle_controls(),
            Some((0.4, 0.1))
        );
        assert!(parse(r#"{"event":"vehicle.state","throttle":0.4}"#)
            .vehicle_controls().is_none());
        assert!(parse(r#"{"event":"vehicle.state","throttle":0.4,"brake":0.1,"intensity":0.5}"#)
            .vehicle_controls().is_none());
        assert!(parse(r#"{"event":"vehicle.state","throttle":-0.1,"brake":0.1}"#)
            .vehicle_controls().is_none());
    }

    #[test]
    fn bridge_rejects_partial_ordering_metadata() {
        let state = BridgeState::new();
        let event = parse(r#"{"source":"fivem","event":"player.damage","event_id":"only-one-field"}"#);
        assert_eq!(
            state.accept_normalized_event(&event),
            Err(crate::games::event_core::EventRejectReason::IncompleteOrderingMetadata)
        );
    }

    #[test]
    fn bridge_deduplicates_a_normalized_event() {
        let state = BridgeState::new();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default().as_millis() as u64;
        let event: IncomingEvent = serde_json::from_value(serde_json::json!({
            "schema_version": 1,
            "source": "fivem",
            "event": "player.damage",
            "event_id": "fivem-test-damage:1",
            "source_id": "fivem-test-damage",
            "sequence": 1,
            "occurred_at_unix_ms": now,
            "intensity": 0.4
        })).unwrap();

        assert!(state.accept_normalized_event(&event).is_ok());
        assert_eq!(
            state.accept_normalized_event(&event),
            Err(crate::games::event_core::EventRejectReason::Duplicate)
        );
    }
}

#[cfg(test)]
mod connection_limit_tests {
    use super::{ConnectionSlot, MAX_ACTIVE_CONNECTIONS};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[test]
    fn active_request_workers_are_strictly_bounded() {
        let active = Arc::new(AtomicUsize::new(0));
        let mut slots: Vec<_> = (0..MAX_ACTIVE_CONNECTIONS)
            .map(|_| ConnectionSlot::try_acquire(&active).expect("slot should be available"))
            .collect();

        assert_eq!(active.load(Ordering::Acquire), MAX_ACTIVE_CONNECTIONS);
        assert!(ConnectionSlot::try_acquire(&active).is_none());

        drop(slots.pop());
        assert_eq!(active.load(Ordering::Acquire), MAX_ACTIVE_CONNECTIONS - 1);

        let replacement = ConnectionSlot::try_acquire(&active).expect("released slot should be reusable");
        assert_eq!(active.load(Ordering::Acquire), MAX_ACTIVE_CONNECTIONS);
        drop(replacement);
        drop(slots);
        assert_eq!(active.load(Ordering::Acquire), 0);
    }
}

#[cfg(test)]
mod origin_tests {
    use super::is_allowed_nui_origin;

    #[test]
    fn accepts_only_plain_fivem_nui_resource_origins() {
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
