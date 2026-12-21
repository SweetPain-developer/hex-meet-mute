use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

/// Minimal Firefox Marionette client: `<length>:<json>` frames over TCP.
pub struct Marionette {
    stream: TcpStream,
    buffer: Vec<u8>,
    next_id: u64,
    pub hello: Value,
}

impl Marionette {
    pub fn connect(port: u16, timeout: Duration) -> Result<Marionette, String> {
        let deadline = Instant::now() + timeout;
        let mut last;
        loop {
            match TcpStream::connect(("127.0.0.1", port)) {
                Ok(stream) => {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
                    let mut client = Marionette {
                        stream,
                        buffer: Vec::new(),
                        next_id: 1,
                        hello: Value::Null,
                    };
                    let greeting = client.read_frame()?;
                    client.hello = serde_json::from_str(&greeting)
                        .map_err(|error| format!("bad Marionette greeting: {error}"))?;
                    return Ok(client);
                }
                Err(error) => {
                    last = error.to_string();
                    if Instant::now() >= deadline {
                        return Err(format!(
                            "cannot connect to Marionette on port {port}: {last}"
                        ));
                    }
                    thread::sleep(Duration::from_millis(250));
                }
            }
        }
    }

    fn read_exact(&mut self, count: usize) -> Result<Vec<u8>, String> {
        while self.buffer.len() < count {
            let mut chunk = [0u8; 8192];
            let read = self
                .stream
                .read(&mut chunk)
                .map_err(|error| format!("Marionette read failed: {error}"))?;
            if read == 0 {
                return Err(String::from("Marionette closed the connection"));
            }
            self.buffer.extend_from_slice(&chunk[..read]);
        }
        let rest = self.buffer.split_off(count);
        Ok(std::mem::replace(&mut self.buffer, rest))
    }

    fn read_frame(&mut self) -> Result<String, String> {
        let mut digits = String::new();
        loop {
            let byte = self.read_exact(1)?[0];
            if byte == b':' {
                break;
            }
            digits.push(byte as char);
        }
        let length: usize = digits
            .trim()
            .parse()
            .map_err(|_| format!("bad Marionette frame length: {digits:?}"))?;
        let payload = self.read_exact(length)?;
        String::from_utf8(payload).map_err(|error| format!("bad Marionette frame: {error}"))
    }

    pub fn request(&mut self, name: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let payload = json!([0, id, name, params]).to_string();
        let framed = format!("{}:{}", payload.len(), payload);
        self.stream
            .write_all(framed.as_bytes())
            .map_err(|error| format!("Marionette write failed: {error}"))?;
        loop {
            let frame = self.read_frame()?;
            let value: Value =
                serde_json::from_str(&frame).map_err(|error| format!("bad frame: {error}"))?;
            let array = value
                .as_array()
                .ok_or_else(|| String::from("Marionette frame is not an array"))?;
            if array.first().and_then(Value::as_u64) == Some(1)
                && array.get(1).and_then(Value::as_u64) == Some(id)
            {
                let error = array.get(2).cloned().unwrap_or(Value::Null);
                if !error.is_null() {
                    let message = error.get("message").and_then(Value::as_str).unwrap_or("");
                    let kind = error.get("error").and_then(Value::as_str).unwrap_or("");
                    return Err(format!("{name} failed: {kind}: {message}"));
                }
                return Ok(array.get(3).cloned().unwrap_or(Value::Null));
            }
        }
    }

    pub fn new_session(&mut self) -> Result<(), String> {
        self.request("WebDriver:NewSession", json!({ "capabilities": {} }))?;
        Ok(())
    }

    /// Removes an installed add-on; a temporary add-on with the same id and
    /// version would otherwise keep running the previous code.
    pub fn addon_uninstall(&mut self, id: &str) -> Result<(), String> {
        self.request("Addon:Uninstall", json!({ "id": id }))?;
        Ok(())
    }

    pub fn addon_install(&mut self, path: &Path, temporary: bool) -> Result<String, String> {
        let absolute = std::fs::canonicalize(path)
            .map_err(|error| format!("cannot resolve {}: {error}", path.display()))?;
        let result = self.request(
            "Addon:Install",
            json!({ "path": absolute.to_string_lossy(), "temporary": temporary }),
        )?;
        Ok(result
            .get("value")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string())
    }

    /// Reads the add-on state through chrome context; needs Firefox started with
    /// MOZ_REMOTE_ALLOW_SYSTEM_ACCESS=1.
    pub fn addon_state(&mut self, addon_id: &str) -> Result<Value, String> {
        self.request("Marionette:SetContext", json!({ "value": "chrome" }))?;
        let script = "const done = arguments[arguments.length - 1];\
            AddonManager.getAddonByID(arguments[0]).then(a => done(a ? \
            {id: a.id, isActive: a.isActive, userDisabled: a.userDisabled, \
            appDisabled: a.appDisabled, signedState: a.signedState, version: a.version} : null));";
        self.request(
            "WebDriver:ExecuteAsyncScript",
            json!({ "script": script, "args": [addon_id] }),
        )
    }
}
