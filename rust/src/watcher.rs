use crate::state::State;
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

const HEX_CANDIDATES: [&str; 3] = ["/opt/homebrew/bin/hex", "/usr/local/bin/hex", "/usr/bin/hex"];

fn hex_binary() -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    for candidate in HEX_CANDIDATES {
        let path = PathBuf::from(candidate);
        if let Ok(meta) = std::fs::metadata(&path) {
            if meta.permissions().mode() & 0o111 != 0 {
                return path;
            }
        }
    }
    PathBuf::from("hex")
}

pub fn handle_event(line: &str, state: &State) {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') {
        return;
    }
    let event: Value = match serde_json::from_str(trimmed) {
        Ok(value) => value,
        Err(_) => return,
    };
    match event.get("kind").and_then(Value::as_str) {
        Some("state") => match event.get("state").and_then(Value::as_str) {
            Some("dictating") => state.start_dictation(),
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

pub fn follow(state: Arc<State>, stop: Arc<AtomicBool>) {
    let binary = hex_binary();
    while !stop.load(Ordering::SeqCst) {
        state.log(&format!("following {} logs", binary.display()));
        let child = Command::new(&binary)
            .args(["logs", "-f", "-n", "0"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        match child {
            Ok(mut child) => {
                if let Some(stdout) = child.stdout.take() {
                    for line in BufReader::new(stdout).lines() {
                        if stop.load(Ordering::SeqCst) {
                            break;
                        }
                        match line {
                            Ok(line) => handle_event(&line, &state),
                            Err(_) => break,
                        }
                    }
                }
                let _ = child.kill();
                let _ = child.wait();
            }
            Err(error) => {
                state.log(&format!("cannot run hex: {error}"));
            }
        }
        if !stop.load(Ordering::SeqCst) {
            state.log("hex log stream ended; reconnecting");
            thread::sleep(Duration::from_secs(2));
        }
    }
}
