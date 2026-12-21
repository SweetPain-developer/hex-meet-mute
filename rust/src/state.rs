use chrono::Local;
use serde_json::{json, Value};
use std::fs;
use std::io::Read;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Desired {
    None,
    Muted,
    Unmuted,
}

impl Desired {
    pub fn as_str(self) -> &'static str {
        match self {
            Desired::None => "none",
            Desired::Muted => "muted",
            Desired::Unmuted => "unmuted",
        }
    }
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn state_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("HEX_MEET_MUTE_STATE_DIR") {
        return PathBuf::from(dir);
    }
    home_dir().join("Library/Application Support/hex-meet-mute")
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

use std::sync::atomic::{AtomicBool, Ordering};

struct Inner {
    dictating: bool,
    desired: Desired,
    desired_since_ms: Option<u64>,
    muted_by_us: bool,
    ext_muted: Option<bool>,
    ext_in_call: bool,
    ext_seen_ms: Option<u64>,
    last_diag: Option<(String, u64)>,
}

pub struct State {
    inner: Mutex<Inner>,
    state_path: PathBuf,
    log_path: PathBuf,
    recovering: AtomicBool,
}

impl State {
    pub fn load() -> State {
        let dir = state_dir();
        let _ = fs::create_dir_all(&dir);
        let state_path = dir.join("state.json");
        let log_path = dir.join("helper.log");

        let mut inner = Inner {
            dictating: false,
            desired: Desired::None,
            desired_since_ms: None,
            muted_by_us: false,
            ext_muted: None,
            ext_in_call: false,
            ext_seen_ms: None,
            last_diag: None,
        };

        if let Ok(text) = fs::read_to_string(&state_path) {
            if let Ok(value) = serde_json::from_str::<Value>(&text) {
                if value.get("muted_by_us").and_then(Value::as_bool) == Some(true) {
                    inner.muted_by_us = true;
                    inner.desired = Desired::Unmuted;
                    inner.desired_since_ms = Some(now_ms());
                }
            }
        }

        let recovering = inner.muted_by_us;
        let state = State {
            inner: Mutex::new(inner),
            state_path,
            log_path,
            recovering: AtomicBool::new(recovering),
        };
        if recovering {
            state.log("recovered an unfinished mute from a previous run; asking the extension to unmute");
        }
        state
    }

    pub fn take_recovery_notice(&self) -> bool {
        self.recovering.swap(false, Ordering::SeqCst)
    }

    pub fn log(&self, message: &str) {
        let line = format!("{} {}\n", Local::now().format("%Y-%m-%d %H:%M:%S%.3f"), message);
        if let Some(parent) = self.log_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(mut file) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log_path)
        {
            let _ = file.write_all(line.as_bytes());
        }
        eprint!("{line}");
    }

    fn persist(&self, muted_by_us: bool) {
        if let Some(parent) = self.state_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let payload = json!({ "muted_by_us": muted_by_us }).to_string();
        if let Err(error) = fs::write(&self.state_path, payload) {
            self.log(&format!("could not persist state: {error}"));
        }
    }

    /// Records what the extension reports and returns the desired state.
    pub fn report(&self, in_call: bool, muted: Option<bool>) -> &'static str {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.ext_in_call = in_call;
        inner.ext_seen_ms = Some(now_ms());
        if in_call {
            if let Some(muted) = muted {
                if inner.desired == Desired::Muted && muted && !inner.muted_by_us {
                    inner.muted_by_us = true;
                    self.persist(true);
                    drop(inner);
                    self.log("Meet microphone muted");
                    return Desired::Muted.as_str();
                }
                if inner.desired == Desired::Unmuted && !muted {
                    inner.muted_by_us = false;
                    self.persist(false);
                    inner.desired = Desired::None;
                    inner.desired_since_ms = None;
                    drop(inner);
                    self.log("Meet microphone restored");
                    return Desired::None.as_str();
                }
            }
        }
        if in_call {
            inner.desired.as_str()
        } else {
            Desired::None.as_str()
        }
    }

    pub fn start_dictation(&self, event_lag_ms: Option<u64>) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.dictating {
            return;
        }
        inner.dictating = true;
        let next = match (inner.desired, inner.ext_muted) {
            (Desired::Unmuted, _) => Desired::Muted,
            (_, Some(false)) => Desired::Muted,
            _ => Desired::None,
        };
        if next != inner.desired {
            inner.desired = next;
            inner.desired_since_ms = Some(now_ms());
        }
        let lag = event_lag_ms.map(|ms| format!(", event lag {ms}ms")).unwrap_or_default();
        let line = format!(
            "dictation started; desired={} (extension says muted={:?}{})",
            inner.desired.as_str(),
            inner.ext_muted,
            lag
        );
        drop(inner);
        self.log(&line);
    }

    pub fn end_dictation(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if !inner.dictating {
            return;
        }
        inner.dictating = false;
        let next = if inner.muted_by_us {
            Desired::Unmuted
        } else {
            Desired::None
        };
        if next != inner.desired {
            inner.desired = next;
            inner.desired_since_ms = if next == Desired::None { None } else { Some(now_ms()) };
        }
        let line = format!("dictation ended; desired={}", inner.desired.as_str());
        drop(inner);
        self.log(&line);
    }

    /// Logs a short note from the add-on (e.g. a microphone button whose state
    /// could not be read), at most once every five seconds per distinct text.
    pub fn diag(&self, text: &str) {
        let clean: String = text.chars().filter(|c| !c.is_control()).take(120).collect();
        if clean.is_empty() {
            return;
        }
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let stamp = now_ms();
        let repeat = matches!(&inner.last_diag, Some((last, at)) if last == &clean && stamp.saturating_sub(*at) < 5_000);
        if !repeat {
            inner.last_diag = Some((clean.clone(), stamp));
            drop(inner);
            self.log(&format!("add-on diag: {clean}"));
        }
    }

    pub fn note(&self, in_call: bool, muted: Option<bool>) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.ext_muted = if in_call { muted } else { None };
        inner.ext_in_call = in_call;
    }

    pub fn snapshot(&self) -> Value {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let seen_ago = inner
            .ext_seen_ms
            .map(|seen| ((now_ms().saturating_sub(seen)) as f64 / 1000.0 * 10.0).round() / 10.0);
        let pending_ms = inner.desired_since_ms.map(|since| now_ms().saturating_sub(since));
        json!({
            "dictating": inner.dictating,
            "desired": inner.desired.as_str(),
            "muted_by_us": inner.muted_by_us,
            "ext_muted": inner.ext_muted,
            "ext_in_call": inner.ext_in_call,
            "ext_seen_seconds_ago": seen_ago,
            "pending_ms": pending_ms,
        })
    }
}

pub fn load_token() -> String {
    let path = state_dir().join("token");
    if let Ok(text) = fs::read_to_string(&path) {
        let trimmed = text.trim().to_string();
        if !trimmed.is_empty() {
            return trimmed;
        }
    }
    let token = random_hex(24);
    let _ = fs::create_dir_all(state_dir());
    let _ = fs::write(&path, format!("{token}\n"));
    chmod_600(&path);
    token
}

pub fn random_hex(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    if let Ok(mut file) = fs::File::open("/dev/urandom") {
        let _ = file.read_exact(&mut buffer);
    } else {
        let seed = now_ms();
        for (index, slot) in buffer.iter_mut().enumerate() {
            *slot = (seed.wrapping_add(index as u64) & 0xff) as u8;
        }
    }
    buffer.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn chmod_600(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
}
