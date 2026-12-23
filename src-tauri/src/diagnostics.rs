use std::fs::OpenOptions;
use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};
use std::sync::{mpsc::SyncSender, OnceLock};
use std::sync::atomic::{AtomicU64, Ordering};

static ASYNC_SENDER: OnceLock<SyncSender<(String, String)>> = OnceLock::new();
static ASYNC_DROPPED: AtomicU64 = AtomicU64::new(0);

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
    if sender.try_send((component.to_owned(), message.to_owned())).is_err() {
        ASYNC_DROPPED.fetch_add(1, Ordering::Relaxed);
    }
}

/// Number of asynchronous diagnostics dropped because initialization was absent
/// or the bounded writer queue was full.
pub fn dropped_async_records() -> u64 {
    ASYNC_DROPPED.load(Ordering::Relaxed)
}
