//! Localhost-only event bridge for FiveM client resources.
//! The listener is isolated from the controller input worker and accepts only
//! small, explicitly supported gameplay events.
use crate::controller::ControllerService;
use crate::haptics::HapticEventKind;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

const ADDRESS: &str = "127.0.0.1:47831";
const MAX_BODY_BYTES: usize = 1024;

#[derive(serde::Deserialize)]
struct IncomingEvent {
    event: String,
    #[serde(default)]
    intensity: f32,
    #[serde(default)]
    throttle: f32,
    #[serde(default)]
    brake: f32,
}

pub fn start(service: ControllerService) {
    let _ = thread::Builder::new()
        .name("controller-hub-fivem-bridge".into())
        .spawn(move || {
            let listener = match TcpListener::bind(ADDRESS) {
                Ok(listener) => listener,
                Err(error) => {
                    crate::diagnostics::record(
                        "fivem_bridge",
                        &format!("listener_unavailable address={ADDRESS} error={error}"),
                    );
                    return;
                }
            };
            crate::diagnostics::record("fivem_bridge", &format!("listening address={ADDRESS}"));
            for incoming in listener.incoming() {
                match incoming {
                    Ok(stream) => handle_connection(stream, &service),
                    Err(error) => crate::diagnostics::record(
                        "fivem_bridge",
                        &format!("accept_failed error={error}"),
                    ),
                }
            }
        });
}

fn handle_connection(stream: TcpStream, service: &ControllerService) {
    let peer = match stream.peer_addr() {
        Ok(peer) if peer.ip().is_loopback() => peer,
        _ => return,
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    let mut parts = request_line.split_whitespace();
    if parts.next() != Some("POST") || parts.next() != Some("/event") {
        respond(reader.into_inner(), "404 Not Found");
        return;
    }

    let mut content_length = None;
    let mut header = String::new();
    loop {
        header.clear();
        if reader.read_line(&mut header).is_err() {
            return;
        }
        if header == "\r\n" || header == "\n" {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse::<usize>().ok();
            }
        }
    }

    let Some(length) = content_length.filter(|length| *length > 0 && *length <= MAX_BODY_BYTES) else {
        respond(reader.into_inner(), "400 Bad Request");
        return;
    };
    let mut body = vec![0u8; length];
    if reader.read_exact(&mut body).is_err() {
        respond(reader.into_inner(), "400 Bad Request");
        return;
    }
    let stream = reader.into_inner();

    let event: IncomingEvent = match serde_json::from_slice(&body) {
        Ok(event) => event,
        Err(_) => {
            respond(stream, "400 Bad Request");
            return;
        }
    };
    if event.event == "vehicle" {
        if !event.throttle.is_finite() || !event.brake.is_finite()
            || !(0.0..=1.0).contains(&event.throttle)
            || !(0.0..=1.0).contains(&event.brake)
        {
            respond(stream, "400 Bad Request");
            return;
        }
        match service.set_vehicle_trigger_input(event.throttle, event.brake) {
            Ok(()) => respond(stream, "204 No Content"),
            Err(error) => {
                crate::diagnostics::record("fivem_bridge", &format!("vehicle_trigger_rejected error={error}"));
                respond(stream, "503 Service Unavailable");
            }
        }
        return;
    }

    let kind = match event.event.as_str() {
        "damage" => HapticEventKind::Damage,
        _ => {
            respond(stream, "422 Unprocessable Entity");
            return;
        }
    };
    if !event.intensity.is_finite() || !(0.0..=1.0).contains(&event.intensity) {
        respond(stream, "400 Bad Request");
        return;
    }

    match service.submit_haptic_event(kind, event.intensity) {
        Ok(()) => {
            crate::diagnostics::record("fivem_bridge", &format!("event_accepted type={} peer={}", event.event, peer.ip()));
            respond(stream, "204 No Content");
        }
        Err(error) => {
            crate::diagnostics::record("fivem_bridge", &format!("event_rejected error={error}"));
            respond(stream, "503 Service Unavailable");
        }
    }
}

fn respond(mut stream: TcpStream, status: &str) {
    let body = if status == "204 No Content" { "" } else { " " };
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\nAccess-Control-Allow-Origin: *\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
}
