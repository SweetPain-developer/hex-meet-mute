use crate::state::{home_dir, now_ms, State};
use serde_json::Value;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

const POLL: Duration = Duration::from_millis(15);

fn live_log() -> PathBuf {
    home_dir().join("Library/Application Support/hex/logs/live.ndjson")
}

/// Turns one Hex event line into helper transitions.
pub fn handle_event(line: &str, state: &State) {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') {
        return;
    }
    let event: Value = match serde_json::from_str(trimmed) {
        Ok(value) => value,
        Err(_) => return,
    };
    let lag_ms = event
        .get("timestamp_ms")
        .and_then(Value::as_u64)
        .map(|stamp| now_ms().saturating_sub(stamp));
    match event.get("kind").and_then(Value::as_str) {
        Some("state") => match event.get("state").and_then(Value::as_str) {
            Some("dictating") => state.start_dictation(lag_ms),
            Some("transcribing") | Some("listening") => state.end_dictation(),
            _ => {}
        },
        Some("dictation") => match event.get("phase").and_then(Value::as_str) {
            Some("transcribing") | Some("pasted") | Some("discarded") => state.end_dictation(),
            _ => {}
        },
        _ => {}
    }
}

/// Reads the last state event of Hex's log so a helper started mid-dictation
/// picks up from the truth instead of from the beginning of the file.
fn seed_from_tail(path: &PathBuf) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let Ok(meta) = file.metadata() else {
        return false;
    };
    let size = meta.len();
    let start = size.saturating_sub(64 * 1024);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return false;
    }
    let mut buffer = String::new();
    if file.read_to_string(&mut buffer).is_err() {
        return false;
    }
    let mut dictating = false;
    for line in buffer.lines() {
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if event.get("kind").and_then(Value::as_str) == Some("state") {
            match event.get("state").and_then(Value::as_str) {
                Some("dictating") => dictating = true,
                Some("transcribing") | Some("listening") => dictating = false,
                _ => {}
            }
        }
    }
    dictating
}

/// Tails Hex's live log file directly. `hex logs --follow` buffers the same
/// lines for ~235 ms; reading the file sees them within ~15 ms, which is a
/// quarter second less of a dictation that can reach the call.
pub fn follow(state: Arc<State>, stop: Arc<AtomicBool>) {
    let path = live_log();
    let mut position: Option<u64> = None;
    let mut partial = String::new();
    let mut waiting_logged = false;

    while !stop.load(Ordering::SeqCst) {
        let Ok(meta) = std::fs::metadata(&path) else {
            if !waiting_logged {
                state.log(&format!("waiting for Hex's live log at {}", path.display()));
                waiting_logged = true;
            }
            thread::sleep(Duration::from_millis(250));
            continue;
        };

        if position.is_none() {
            let size = meta.len();
            if seed_from_tail(&path) {
                state.start_dictation(None);
            }
            position = Some(size);
            state.log(&format!("following {} from byte {}", path.display(), size));
            waiting_logged = false;
        }

        let offset = position.unwrap_or(0);
        let size = meta.len();
        if size < offset {
            position = Some(0);
            partial.clear();
        } else if size > offset {
            if let Ok(mut file) = File::open(&path) {
                if file.seek(SeekFrom::Start(offset)).is_ok() {
                    let mut bytes = Vec::new();
                    if file.read_to_end(&mut bytes).is_ok() {
                        position = Some(offset + bytes.len() as u64);
                        partial.push_str(&String::from_utf8_lossy(&bytes));
                        while let Some(index) = partial.find('\n') {
                            let line: String = partial.drain(..=index).collect();
                            handle_event(&line, &state);
                        }
                    }
                }
            }
        }
        thread::sleep(POLL);
    }
}
