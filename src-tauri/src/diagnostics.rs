use serde_json::{json, Value};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager};

const LOG_NAME: &str = "transport.jsonl";
const MAX_LOG_BYTES: u64 = 3 * 1024 * 1024;

fn log_path(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_log_dir().ok().map(|directory| directory.join(LOG_NAME))
}

fn rotate(path: &PathBuf) {
    let Ok(metadata) = fs::metadata(path) else {
        return;
    };
    if metadata.len() < MAX_LOG_BYTES {
        return;
    }
    let previous = path.with_extension("jsonl.1");
    let _ = fs::remove_file(&previous);
    let _ = fs::rename(path, previous);
}

pub(crate) fn append(
    app: &AppHandle,
    event: &str,
    request_id: &str,
    connection_id: &str,
    details: Value,
) {
    let Some(path) = log_path(app) else {
        return;
    };
    let Some(directory) = path.parent() else {
        return;
    };
    if fs::create_dir_all(directory).is_err() {
        return;
    }
    rotate(&path);
    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) else {
        return;
    };
    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let line = json!({
        "timestampMs": timestamp_ms,
        "event": event,
        // Request and connection ids are random correlation ids. Room codes,
        // public addresses, nicknames and encryption material are never logged.
        "requestId": request_id,
        "connectionId": connection_id,
        "details": details,
    });
    let _ = writeln!(file, "{line}");
}

pub(crate) fn current_path(app: &AppHandle) -> Option<String> {
    log_path(app).map(|path| path.to_string_lossy().into_owned())
}
