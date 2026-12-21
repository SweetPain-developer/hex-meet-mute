use crate::state::State;
use serde_json::json;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

fn split_target(target: &str) -> (&str, &str) {
    match target.split_once('?') {
        Some((path, query)) => (path, query),
        None => (target, ""),
    }
}

fn parse_query(query: &str) -> HashMap<String, String> {
    let mut params = HashMap::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = match pair.split_once('=') {
            Some((key, value)) => (key, value),
            None => (pair, ""),
        };
        params.insert(key.to_string(), value.to_string());
    }
    params
}

/// `URLSearchParams` percent-encodes values; make diagnostics readable in the log.
fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                let hex = &value[index + 1..index + 3];
                match u8::from_str_radix(hex, 16) {
                    Ok(byte) => {
                        out.push(byte as char);
                        index += 3;
                    }
                    Err(_) => {
                        out.push('%');
                        index += 1;
                    }
                }
            }
            b'+' => {
                out.push(' ');
                index += 1;
            }
            byte => {
                out.push(byte as char);
                index += 1;
            }
        }
    }
    out
}

fn respond(stream: &mut TcpStream, code: u16, reason: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

/// Handles one request per connection: the Firefox add-on polls every 120 ms and
/// the browser opens a fresh connection each time (`Connection: close`).
pub fn handle_connection(mut stream: TcpStream, state: &State, token: &str) {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(400)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    let mut buffer = [0u8; 4096];
    let read = match stream.read(&mut buffer) {
        Ok(0) | Err(_) => return,
        Ok(read) => read,
    };
    let request = String::from_utf8_lossy(&buffer[..read]);
    let first_line = request.lines().next().unwrap_or("");
    let target = first_line.split_whitespace().nth(1).unwrap_or("");
    let (path, query) = split_target(target);
    let params = parse_query(query);

    if params.get("token").map(String::as_str) != Some(token) {
        respond(&mut stream, 403, "Forbidden", &json!({"error": "bad token"}).to_string());
        return;
    }

    match path {
        "/health" => respond(&mut stream, 200, "OK", &state.snapshot().to_string()),
        "/poll" => {
            let in_call = params.get("inCall").map(String::as_str) == Some("1");
            let muted = match params.get("muted").map(String::as_str) {
                Some("1") => Some(true),
                Some("0") => Some(false),
                _ => None,
            };
            if let Some(diag) = params.get("diag") {
                state.diag(&percent_decode(diag));
            }
            let desired = state.poll(in_call, muted);
            respond(&mut stream, 200, "OK", &json!({ "desired": desired }).to_string());
        }
        _ => respond(&mut stream, 404, "Not Found", &json!({"error": "not found"}).to_string()),
    }
}
