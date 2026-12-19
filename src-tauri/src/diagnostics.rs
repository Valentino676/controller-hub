use std::fs::OpenOptions;
use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

/// Append a best-effort diagnostic line without ever failing application startup.
pub fn record(component: &str, message: &str) {
    let path = std::env::temp_dir().join("ControllerHub-startup.log");
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis())
        .unwrap_or_default();
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(
            file,
            "unix_ms={} pid={} thread={:?} component={} message={}",
            timestamp,
            std::process::id(),
            std::thread::current().name().unwrap_or("unnamed"),
            component,
            message.replace('\r', " ").replace('\n', " ")
        );
    }
}
