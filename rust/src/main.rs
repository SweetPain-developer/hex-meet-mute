//! hex-meet-mute — mutes the Google Meet microphone while Hex dictates.
//!
//! Subcommands:
//!   serve            follow Hex's event stream and serve the desired mic state
//!   install-addon    install the Firefox add-on over Marionette
//!   start-firefox    launch Firefox with Marionette and install the add-on

mod http;
mod marionette;
mod state;
mod watcher;

use marionette::Marionette;
use serde_json::json;
use state::State;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const ADDON_ID: &str = "hex-meet-mute@example.invalid";
const DEFAULT_PORT: u16 = 8799;
const DEFAULT_MARIONETTE_PORT: u16 = 2828;
const FIREFOX_APP: &str = "/Applications/Firefox.app";

fn usage() {
    eprintln!(
        "hex-meet-mute {}\n\n\
         USAGE:\n  \
         hex-meet-mute serve [--port <u16>]\n  \
         hex-meet-mute install-addon [--port <u16>] [--xpi <path>] [--permanent]\n  \
         hex-meet-mute start-firefox [--port <u16>] [--xpi <path>]\n\n\
         serve listens on 127.0.0.1:8799 by default (HEX_MEET_MUTE_PORT overrides it).",
        env!("CARGO_PKG_VERSION")
    );
}

fn default_xpi() -> PathBuf {
    // Installed layout: <repo>/bin/hex-meet-mute next to <repo>/hex-meet-mute.xpi.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(bin_dir) = exe.parent() {
            for candidate in [bin_dir.join("hex-meet-mute.xpi"), bin_dir.join("../hex-meet-mute.xpi")] {
                if candidate.exists() {
                    return candidate;
                }
            }
        }
    }
    PathBuf::from("hex-meet-mute.xpi")
}

struct Options {
    port: Option<u16>,
    xpi: PathBuf,
    permanent: bool,
}

fn parse_options(args: &[String], allow_install_flags: bool) -> Result<Options, String> {
    let mut options = Options {
        port: None,
        xpi: default_xpi(),
        permanent: false,
    };
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--port" => {
                let value = args.get(index + 1).ok_or("--port needs a value")?;
                options.port = Some(value.parse().map_err(|_| format!("bad port: {value}"))?);
                index += 2;
            }
            "--xpi" => {
                let value = args.get(index + 1).ok_or("--xpi needs a path")?;
                options.xpi = PathBuf::from(value);
                index += 2;
            }
            "--permanent" if allow_install_flags => {
                options.permanent = true;
                index += 1;
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(options)
}

fn serve(args: &[String]) -> i32 {
    let options = match parse_options(args, false) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("{error}");
            return 2;
        }
    };
    let port = options.port.unwrap_or_else(|| {
        std::env::var("HEX_MEET_MUTE_PORT")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(DEFAULT_PORT)
    });

    let state = Arc::new(State::load());
    if state.take_recovery_notice() {
        // logged inside State::load
    }
    let token = state::load_token();
    let stop = Arc::new(AtomicBool::new(false));

    let follower_state = Arc::clone(&state);
    let follower_stop = Arc::clone(&stop);
    thread::spawn(move || watcher::follow(follower_state, follower_stop));

    let listener = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("cannot listen on 127.0.0.1:{port}: {error}");
            return 1;
        }
    };
    state.log(&format!("listening on 127.0.0.1:{port}"));

    // One thread per connection: a browser that opens an idle socket (preconnect,
    // closed tab) must never delay the poll that carries the mute.
    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => {
                let state = Arc::clone(&state);
                let token = token.clone();
                thread::spawn(move || http::handle_connection(stream, &state, &token));
            }
            Err(error) => {
                state.log(&format!("connection failed: {error}"));
            }
        }
    }
    stop.store(true, Ordering::SeqCst);
    0
}

fn install_over_marionette(port: u16, xpi: &std::path::Path, permanent: bool) -> Result<(), String> {
    // Reinstalling over a temporary add-on with the same id and version leaves
    // the old code running, so any previous copy is removed first. Removing it
    // can reset the connection, hence its own client.
    if let Ok(mut previous) = Marionette::connect(port, Duration::from_secs(5)) {
        if previous.new_session().is_ok() && previous.addon_uninstall(ADDON_ID).is_ok() {
            println!("removed the previous copy of {ADDON_ID}");
        }
    }

    let mut client = Marionette::connect(port, Duration::from_secs(20))?;
    client.new_session()?;

    if permanent {
        client.request("Marionette:SetContext", json!({ "value": "chrome" }))?;
        client.request(
            "WebDriver:ExecuteScript",
            json!({
                "script": "Services.prefs.setBoolPref(arguments[0], arguments[1]); return true;",
                "args": ["xpinstall.signatures.required", false],
            }),
        )?;
    }

    let addon_id = client.addon_install(xpi, !permanent)?;
    println!("installed: {addon_id}");

    match client.addon_state(&addon_id) {
        Ok(state) => {
            println!("state: {state}");
            let active = state.get("isActive").and_then(|value| value.as_bool()) == Some(true);
            if active {
                Ok(())
            } else {
                Err(String::from("add-on is not active"))
            }
        }
        Err(error) => {
            // Firefox only exposes chrome context with MOZ_REMOTE_ALLOW_SYSTEM_ACCESS=1.
            println!("state: unverified ({})", truncate(&error, 90));
            Ok(())
        }
    }
}

fn truncate(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

fn install_addon(args: &[String]) -> i32 {
    let options = match parse_options(args, true) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("{error}");
            return 2;
        }
    };
    let port = options.port.unwrap_or(DEFAULT_MARIONETTE_PORT);
    match install_over_marionette(port, &options.xpi, options.permanent) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("{error}");
            if error.contains("SIGNEDSTATE_REQUIRED") {
                eprintln!(
                    "Firefox release builds require signed add-ons (MOZ_REQUIRE_SIGNING); \
                     only a temporary install works. Run without --permanent."
                );
            }
            1
        }
    }
}

/// The dictation runs in its own Firefox profile with its own process. Firefox
/// started with --marionette reports `navigator.webdriver = true` to every
/// site in that process, which trips bot detection (CAPTCHAs, "you look like a
/// robot"). Keeping that process away from the everyday profile means daily
/// browsing never carries the automation flag.
fn calls_profile_dir() -> PathBuf {
    state::home_dir().join("Library/Application Support/hex-meet-mute/firefox-profile")
}

fn port_open(port: u16) -> bool {
    TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_millis(400),
    )
    .is_ok()
}

fn start_firefox(args: &[String]) -> i32 {
    let options = match parse_options(args, false) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("{error}");
            return 2;
        }
    };
    let port = options.port.unwrap_or(DEFAULT_MARIONETTE_PORT);

    if !port_open(port) {
        let profile = calls_profile_dir();
        let _ = std::fs::create_dir_all(&profile);
        let profile_arg = profile.to_string_lossy().to_string();
        // -n starts a new process even when the everyday Firefox is open, and
        // the separate profile keeps its tabs, logins and state isolated.
        let status = Command::new("open")
            .args([
                "-na",
                FIREFOX_APP,
                "--args",
                "--profile",
                &profile_arg,
                "--no-remote",
                "--marionette",
            ])
            .status();
        match status {
            Ok(status) if status.success() => {}
            other => {
                eprintln!("cannot launch the calls Firefox profile: {other:?}");
                return 1;
            }
        }
    }

    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && !port_open(port) {
        thread::sleep(Duration::from_millis(500));
    }

    match install_over_marionette(port, &options.xpi, false) {
        Ok(()) => {
            println!("Done: the add-on lives in the calls Firefox profile (sign in to Google there once).");
            println!("Your everyday Firefox is never started with --marionette.");
            0
        }
        Err(error) => {
            eprintln!("{error}");
            1
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        None => serve(&[]),
        Some("serve") => serve(&args[1..]),
        Some("install-addon") => install_addon(&args[1..]),
        Some("start-firefox") => start_firefox(&args[1..]),
        Some("-h") | Some("--help") | Some("help") => {
            usage();
            0
        }
        Some(other) => {
            eprintln!("unknown command: {other}");
            usage();
            2
        }
    };
    std::process::exit(code);
}
