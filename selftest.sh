#!/bin/bash
# End-to-end check of hex-meet-mute against a live Hex.
# Runs a private helper (own port and state dir) while the launchd agent is
# stopped, so a real Meet call in Firefox is never touched. Drives real
# (cancelled) dictations and plays the part of the extension over the API.
set -uo pipefail

ROOT="$(cd "$(dirname "$0")" && pwd)"
BIN="$ROOT/bin/hex-meet-mute"
LABEL="com.hexmeetmute.helper"
PLIST="$HOME/Library/LaunchAgents/$LABEL.plist"
PORT="${HEX_MEET_MUTE_TEST_PORT:-8798}"
WORK="$(mktemp -d)"
OUT="$WORK/poll.json"
pass=0
fail=0

live_was_loaded=0
if launchctl print "gui/$(id -u)/$LABEL" >/dev/null 2>&1; then
  live_was_loaded=1
  launchctl bootout "gui/$(id -u)/$LABEL" 2>/dev/null
  sleep 1
fi

cleanup() {
  [ -n "${helper_pid:-}" ] && kill "$helper_pid" 2>/dev/null
  if [ "$live_was_loaded" -eq 1 ]; then
    sleep 1
    launchctl bootstrap "gui/$(id -u)" "$PLIST" 2>/dev/null
  fi
  rm -rf "$WORK"
}
trap cleanup EXIT

HEX_MEET_MUTE_STATE_DIR="$WORK" HEX_MEET_MUTE_PORT="$PORT" "$BIN" serve >"$WORK/helper.out" 2>&1 &
helper_pid=$!

for _ in $(seq 1 40); do
  [ -s "$WORK/token" ] && break
  sleep 0.25
done
TOKEN="$(cat "$WORK/token" 2>/dev/null)"
if [ -z "$TOKEN" ]; then
  echo "private helper did not start:"
  cat "$WORK/helper.out" 2>/dev/null
  exit 1
fi

poll() { # inCall muted
  curl -sS -o "$OUT" "http://127.0.0.1:$PORT/poll?token=$TOKEN&inCall=$1&muted=$2" >/dev/null
}

desired() {
  sed -n 's/.*"desired":"\([a-z]*\)".*/\1/p' "$OUT"
}

expect() { # label expected
  if [ "$2" = "$3" ]; then
    echo "ok   $1"
    pass=$((pass + 1))
  else
    echo "FAIL $1: want '$3' got '$2'"
    fail=$((fail + 1))
  fi
}

code="$(curl -s -o /dev/null -w '%{http_code}' "http://127.0.0.1:$PORT/poll?token=nope&inCall=1&muted=0")"
expect "a wrong token is refused" "$code" "403"

poll 1 0
expect "idle, in a call, microphone open: nothing to do" "$(desired)" "none"

now_ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time*1000'; }

hex dictation start >/dev/null
t0="$(now_ms)"
lat=""
for _ in $(seq 1 100); do
  poll 1 0
  if [ "$(desired)" = "muted" ]; then
    lat=$(( $(now_ms) - t0 ))
    break
  fi
  sleep 0.02
done
expect "dictating with the microphone open: mute" "${lat:+muted}" "muted"
if [ -n "$lat" ] && [ "$lat" -lt 300 ]; then
  echo "ok   mute requested ${lat}ms after the dictation started"
  pass=$((pass + 1))
else
  echo "FAIL mute request took ${lat:-never}ms (want < 300)"
  fail=$((fail + 1))
fi

poll 1 1
expect "muted and still dictating: stay muted" "$(desired)" "muted"

hex dictation cancel >/dev/null
sleep 1.5
poll 1 1
expect "dictation over: unmute" "$(desired)" "unmuted"

poll 1 0
expect "unmute confirmed: settle" "$(desired)" "none"

poll 1 1
hex dictation start >/dev/null
sleep 1.5
poll 1 1
expect "already muted by hand: leave it alone" "$(desired)" "none"
hex dictation cancel >/dev/null
sleep 1.5
poll 1 1
expect "already muted by hand: stays muted afterwards" "$(desired)" "none"
poll 1 0

# a mute that was requested but never confirmed must still be reverted
poll 1 0
hex dictation start >/dev/null
sleep 1.5
poll 1 0
expect "unconfirmed mute while dictating" "$(desired)" "muted"
hex dictation cancel >/dev/null
sleep 1.5
poll 1 1
expect "unconfirmed mute at the end: ask to unmute anyway" "$(desired)" "unmuted"
poll 1 0
expect "unconfirmed mute settled" "$(desired)" "none"

hex dictation start >/dev/null
sleep 1.5
poll 0 ""
expect "no call open: nothing to do" "$(desired)" "none"
hex dictation cancel >/dev/null
sleep 1

poll 1 0
expect "back to idle: nothing pending" "$(desired)" "none"

echo
echo "passed=$pass failed=$fail"
[ "$fail" -eq 0 ]
