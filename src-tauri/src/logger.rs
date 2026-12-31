use crate::config::app_data_dir;
use std::backtrace::Backtrace;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024; // 2 MB cap (keep 1 backup)

static LOG_LOCK: Mutex<()> = Mutex::new(());
static PANIC_HOOK_INSTALLED: OnceLock<()> = OnceLock::new();

pub fn log_file_path() -> PathBuf {
    app_data_dir().join("logs").join("titan.log")
}

fn backup_log_path() -> PathBuf {
    app_data_dir().join("logs").join("titan.log.bak")
}

fn timestamp_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Appends a formatted line to `titan.log`, rotating to `titan.log.bak` above 2 MB.
pub fn log_line(level: &str, message: &str) {
    let _guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = log_file_path();
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() >= MAX_LOG_BYTES {
            let bak = backup_log_path();
            let _ = fs::remove_file(&bak);
            let _ = fs::rename(&path, &bak);
        }
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let ts = timestamp_secs();
        let line = format!("[{ts}] [{level}] {message}\n");
        let _ = file.write_all(line.as_bytes());
    }
}

pub fn log_info(msg: &str) {
    log::info!("{msg}");
    log_line("INFO", msg);
}

pub fn log_warn(msg: &str) {
    log::warn!("{msg}");
    log_line("WARN", msg);
}

pub fn log_error(msg: &str) {
    log::error!("{msg}");
    log_line("ERROR", msg);
}

/// Installs a process-wide persistent panic hook that logs thread name, payload,
/// location, and backtrace to `titan.log` (safe to call multiple times).
pub fn install_panic_hook() {
    PANIC_HOOK_INSTALLED.get_or_init(|| {
        std::panic::set_hook(Box::new(|info| {
            let thread_name = std::thread::current()
                .name()
                .unwrap_or("<unnamed>")
                .to_string();
            let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = info.payload().downcast_ref::<String>() {
                s.clone()
            } else {
                "non-string panic payload".to_string()
            };
            let loc = info
                .location()
                .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
                .unwrap_or_else(|| "unknown location".to_string());
            let bt = Backtrace::force_capture();
            let msg = format!(
                "PANIC on thread '{thread_name}' at {loc}: {payload}\nBacktrace:\n{bt}"
            );
            log::error!("{msg}");
            log_line("PANIC", &msg);
        }));
    });
}

/// Returns the last `max_lines` non-empty lines from `titan.log` for Diagnostics.
pub fn tail_lines(max_lines: usize) -> Vec<String> {
    let path = log_file_path();
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    let lines: Vec<&str> = raw.lines().filter(|l| !l.trim().is_empty()).collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].iter().map(|s| s.to_string()).collect()
}

/// Returns true if any ERROR or PANIC entries exist in the recent log tail.
pub fn has_recent_errors() -> bool {
    tail_lines(20)
        .iter()
        .any(|l| l.contains("[ERROR]") || l.contains("[PANIC]"))
}
