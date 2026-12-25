use std::fs::OpenOptions;
use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};
use std::sync::{mpsc::SyncSender, Mutex, OnceLock};
use std::sync::atomic::{AtomicU64, Ordering};

static ASYNC_SENDER: OnceLock<SyncSender<(String, String)>> = OnceLock::new();
static ASYNC_DROPPED: AtomicU64 = AtomicU64::new(0);
static LOG_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;
const MAX_MESSAGE_BYTES: usize = 2 * 1024;
const MAX_COMPONENT_BYTES: usize = 64;

fn bounded_text(value: &str, max_bytes: usize) -> String {
    let mut bounded = String::with_capacity(value.len().min(max_bytes));
    for character in value.chars() {
        if bounded.len() + character.len_utf8() > max_bytes {
            break;
        }
        bounded.push(character);
    }
    bounded
}

fn append_bounded_line(path: &std::path::Path, line: &str, max_bytes: u64) -> std::io::Result<()> {
    let line_bytes = line.len() as u64;
    let current_bytes = std::fs::metadata(path).map(|metadata| metadata.len()).unwrap_or(0);
    if current_bytes.saturating_add(line_bytes) > max_bytes && current_bytes > 0 {
        let backup = path.with_extension("log.1");
        if backup.exists() {
            std::fs::remove_file(&backup)?;
        }
        std::fs::rename(path, backup)?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(line.as_bytes())
}

/// Append a best-effort diagnostic line without ever failing application startup.
pub fn record(component: &str, message: &str) {
    let path = std::env::temp_dir().join("ControllerHub-startup.log");
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis())
        .unwrap_or_default();
    let component = bounded_text(component, MAX_COMPONENT_BYTES);
    let message = bounded_text(message, MAX_MESSAGE_BYTES)
        .replace('\r', " ")
        .replace('\n', " ");
    let line = format!(
        "unix_ms={} pid={} thread={:?} component={} message={}\n",
        timestamp,
        std::process::id(),
        std::thread::current().name().unwrap_or("unnamed"),
        component,
        message,
    );
    let _guard = LOG_LOCK.get_or_init(|| Mutex::new(()))
        .lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let _ = append_bounded_line(&path, &line, MAX_LOG_BYTES);
}


/// Start the bounded diagnostics writer before latency-sensitive workers are created.
/// File I/O is performed only by this background thread.
pub fn initialize_async() {
    ASYNC_SENDER.get_or_init(|| {
        let (sender, receiver) = std::sync::mpsc::sync_channel::<(String, String)>(256);
        let _ = std::thread::Builder::new()
            .name("controller-hub-diagnostics".into())
            .spawn(move || {
                while let Ok((component, message)) = receiver.recv() {
                    record(&component, &message);
                }
            });
        sender
    });
}

/// Queue a diagnostic without waiting for disk I/O or for queue capacity.
/// When the bounded queue is full, the message is deliberately dropped.
pub fn record_async(component: &str, message: &str) {
    let Some(sender) = ASYNC_SENDER.get() else {
        ASYNC_DROPPED.fetch_add(1, Ordering::Relaxed);
        return;
    };
    let component = bounded_text(component, MAX_COMPONENT_BYTES);
    let message = bounded_text(message, MAX_MESSAGE_BYTES);
    if sender.try_send((component, message)).is_err() {
        ASYNC_DROPPED.fetch_add(1, Ordering::Relaxed);
    }
}

/// Number of asynchronous diagnostics dropped because initialization was absent
/// or the bounded writer queue was full.
pub fn dropped_async_records() -> u64 {
    ASYNC_DROPPED.load(Ordering::Relaxed)
}


#[cfg(test)]
mod tests {
    use super::{append_bounded_line, bounded_text};

    #[test]
    fn diagnostic_text_is_bounded_without_splitting_utf8() {
        let value = "ab🕹️cd";
        let bounded = bounded_text(value, 5);
        assert!(bounded.len() <= 5);
        assert!(bounded.is_char_boundary(bounded.len()));
    }

    #[test]
    fn diagnostic_log_rotates_before_exceeding_its_size_limit() {
        let path = std::env::temp_dir().join(format!(
            "controller-hub-diagnostics-test-{}-{}.log",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        let backup = path.with_extension("log.1");
        append_bounded_line(&path, "12345\\n", 10).unwrap();
        append_bounded_line(&path, "abcdef\\n", 10).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "abcdef\\n");
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "12345\\n");
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(backup);
    }
}
