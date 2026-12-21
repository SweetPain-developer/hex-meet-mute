#!/bin/bash
# Launch Firefox with Marionette and load the hex-meet-mute add-on.
# Firefox release refuses unsigned permanent add-ons (MOZ_REQUIRE_SIGNING), so
# the add-on is installed as a temporary one on every launch of this script.
set -uo pipefail
ROOT="$(cd "$(dirname "$0")" && pwd)"
exec "$ROOT/bin/hex-meet-mute" start-firefox "$@"
