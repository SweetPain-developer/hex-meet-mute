# hex-meet-mute

Mutes your Google Meet microphone while Hex (a macOS dictation app) is
dictating, and unmutes it the moment the dictation ends.

Built for the "dictate into another app while sitting in a call" workflow: you
press Hex's dictation shortcut as usual, Meet goes silent for the call, Hex
pastes the transcript into whatever app has focus, and the call microphone comes
back on its own.

- If the microphone was **already muted by hand**, nothing happens — it stays muted.
- If no Meet call is open, nothing happens.
- If the helper dies, the add-on unmutes on its own.

macOS only (launchd agent, `hex` CLI, Firefox add-on).

## How it works

```
Hex (dictation)                    hex-meet-mute                    Firefox
  hex logs -f -n 0  ──events──▶  serve (launchd)  ──HTTP/JSON──▶  add-on background page
                                 desired mic state                │
                                                                  ▼
                                                   meet.google.com content script
                                                   reads button[data-is-muted] and clicks it
```

1. **`hex-meet-mute serve`** (Rust, kept alive by a launchd user agent) tails
   Hex's live log (`~/Library/Application Support/hex/logs/live.ndjson`, read
   every 15 ms) and turns dictation events into one *desired* microphone state,
   served on `127.0.0.1:8799` behind a token. Tailing the file instead of
   running `hex logs --follow` matters: the CLI buffers the same lines for
   ~235 ms, the file shows them within ~15 ms.
2. The **Firefox add-on** keeps one request open against that endpoint (a long
   poll: the helper answers the moment the desired state changes, or after
   ~700 ms). There are no timers in the add-on on purpose — Firefox throttles
   them to about a second in background pages, and a throttled poll is a second
   of leaked audio. Before each poll the add-on asks its content script on
   `meet.google.com` for the live microphone state (`data-is-muted` plus the
   localized `aria-label`), so the helper always reconciles against the DOM and
   never against a cache, and the button is clicked only when the state has to
   change. An already-open Meet tab gets the content script injected without a
   reload.

State machine:

| Situation | Desired |
| --- | --- |
| Hex starts dictating and the Meet microphone is open | `muted` |
| Dictation ends and the helper muted it | `unmuted` |
| Hex starts dictating while the microphone is already muted | `none` |
| No Meet call open, or the add-on is not running | `none` |

Safety nets:

- The helper persists `muted_by_us`; if it restarts it asks the add-on to unmute.
- The add-on unmutes by itself if the helper stops answering for 4 seconds.
- Unknown state is never changed: the helper mutes only what it saw open, and
  unmutes only what it muted. A microphone button whose state cannot be read is
  never clicked, and it is logged as an add-on diagnostic instead.
- A mute that was requested but never confirmed is reverted when the dictation
  ends: a click that landed late still muted the call.

## Requirements

- macOS with the Hex dictation app installed (`hex` CLI on `PATH`; it ships
  inside the app at `/Applications/Hex.app`).
- Firefox with a Meet tab.
- Rust (stable) and `zip` to build.

## Install

```sh
./install.sh
```

It builds the binary with cargo, copies it to `bin/hex-meet-mute`, creates the
loopback token and `extension/config.js`, packs the add-on into
`hex-meet-mute.xpi`, then installs and starts the launchd agent
`~/Library/LaunchAgents/com.hexmeetmute.helper.plist`.

### Load the Firefox add-on

Firefox release builds require signed add-ons (`MOZ_REQUIRE_SIGNING`), so this
unsigned add-on can only be loaded as a **temporary** add-on — it lasts until
Firefox quits. Three options:

**A. Launcher script** (recommended while unsigned):

```sh
./start-firefox.sh
```

Opens a **dedicated Firefox profile** for calls
(`~/Library/Application Support/hex-meet-mute/firefox-profile`) in its own
process with `--marionette`, and installs the add-on over the Marionette
protocol. Sign in to Google in that window once; it keeps its own session.

Why a separate profile: Firefox started with `--marionette` reports
`navigator.webdriver = true` to every site in that process, and bot detection
(Cloudflare, login CAPTCHAs) reads that flag. With this isolation your everyday
Firefox never gets the flag — open it as usual, and open ChatGPT and anything
else there. Only sites opened inside the calls Firefox see the automation flag.

The Marionette port stays open on loopback while the calls Firefox runs.
Signing the add-on on addons.mozilla.org removes the need for any of this: one
permanent add-on, one normal browser, no second profile.

**B. Manual:**

1. `about:debugging#/runtime/this-firefox`
2. *Load Temporary Add-on…* → pick `extension/manifest.json`
3. Reload the Meet tab.

**C. Permanent:** sign the add-on on addons.mozilla.org
(`npx web-ext sign --channel=unlisted` with an AMO API key and secret) and open
the signed XPI. Then the launcher and the Marionette port are no longer needed.

A tab that was already open gets the content script injected on the first
poll, so no reload is needed (a manual reload never hurts).

## Use

1. Join a Meet call in Firefox.
2. Dictate with Hex as usual (default shortcut ⇧⌘H).
3. Meet's microphone mutes while Hex records and comes back when the recording
   stops. The transcript still lands in the app you were typing in.

Check what the helper sees:

```sh
curl -s "http://127.0.0.1:8799/health?token=$(cat ~/Library/Application\ Support/hex-meet-mute/token)"
```

`ext_seen_seconds_ago` near `0` means the add-on is loaded and talking;
`ext_in_call` turns true once a Meet tab reports the microphone button;
`pending_ms` shows how long a mute or unmute has been waiting for confirmation.

## Subcommands

```sh
hex-meet-mute serve          # run the helper (this is what launchd starts)
hex-meet-mute install-addon  # install the add-on over Marionette (--permanent tries a permanent install)
hex-meet-mute start-firefox  # launch Firefox with Marionette and install the add-on
```

Options: `--port <u16>` on every subcommand, `--xpi <path>` for the two
installers. Defaults: helper port 8799, Marionette port 2828, XPI next to the
binary.

Environment variables:

| Variable | Default | Purpose |
| --- | --- | --- |
| `HEX_MEET_MUTE_PORT` | `8799` | Helper loopback port |
| `HEX_MEET_MUTE_STATE_DIR` | `~/Library/Application Support/hex-meet-mute` | Token, `state.json`, `helper.log` |

## Verify

```sh
./selftest.sh           # drives real cancelled Hex dictations, plays the add-on over the API
node selftest-labels.js # microphone-button label interpretation
```

`selftest.sh` stops the launchd agent, starts a private helper on port 8798 with
a throwaway state directory, and restarts the agent on exit — so a live Meet
call is never touched by the test.

Logs: `~/Library/Application Support/hex-meet-mute/helper.log`.

## Troubleshooting

| Symptom | Check |
| --- | --- |
| A site shows a CAPTCHA / "you look like a robot" | You are browsing inside the calls Firefox (started with `--marionette`, so `navigator.webdriver` is true). Use the everyday Firefox instead |
| `ext_seen_seconds_ago` grows | The add-on is not loaded: reload the Meet tab, or rerun `./start-firefox.sh` |
| `ext_in_call: false` with a call open | Meet's UI did not expose the microphone button yet (lobby/in-call only) |
| `add-on diag: call without a microphone button` | Meet is in a layout without the button (e.g. after a UI change); `findMicButton` in `extension/meet.js` needs updating |
| `add-on diag: unreadable microphone button: ...` | The button was found but neither `data-is-muted` nor its label gave a state; the label text is logged so the selector can be fixed |
| `pending_ms` in `/health` above ~500 | The add-on is not confirming the change; check that Firefox is running with the add-on loaded |
| Nothing happens when dictating | `tail -f ~/Library/Application Support/hex-meet-mute/helper.log`; the agent must log `following /opt/homebrew/bin/hex logs` |
| `ssh: REMOTE HOST IDENTIFICATION HAS CHANGED` | Unrelated to this tool: your `known_hosts` holds GitHub's retired RSA host key |
| `ERROR_SIGNEDSTATE_REQUIRED` with `--permanent` | Expected: Firefox release requires signed add-ons. Use a temporary install |

## Privacy and security

- The helper listens on `127.0.0.1` only, and every request needs the token in
  `~/Library/Application Support/hex-meet-mute/token` (mode `600`).
- `extension/config.js` (the token) and `hex-meet-mute.xpi` (which embeds it)
  are generated locally and are in `.gitignore`. Never commit them.
- No audio or transcript ever leaves the machine: the helper reads Hex's event
  log, not audio.
- `--marionette` opens a loopback control port for as long as that Firefox
  runs. Use a signed add-on if you want to avoid it.

## Limitations

- Google Meet has no microphone API: the add-on clicks the in-call microphone
  button, so it depends on Meet's DOM (`data-is-muted` and the localized
  `aria-label`). If Google changes it, update `findMicButton` in
  `extension/meet.js`.
- The helper is event-driven, so the first ~100–400 ms of a dictation can still
  reach the call before Meet is muted. Measured: the helper asks for the mute
  ~45 ms after `hex dictation start`; the rest is the long poll waking up, the
  click and Meet updating its button (0.1–0.4 s end to end, sometimes slower
  when Meet itself takes longer to apply the change).
- Hex does not expose a "dictation started" hook, so the helper tails Hex's live
  log file. If Hex changes that format, the watcher in `rust/src/watcher.rs`
  needs updating.
- Dictations that start while the add-on is not loaded are left alone.

## Uninstall

```sh
launchctl bootout "gui/$(id -u)/com.hexmeetmute.helper"
rm ~/Library/LaunchAgents/com.hexmeetmute.helper.plist
rm -rf ~/Library/Application\ Support/hex-meet-mute
```

Then remove the add-on in `about:addons`.

## License

MIT — see [LICENSE](LICENSE).
