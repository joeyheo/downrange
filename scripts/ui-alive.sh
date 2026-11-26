#!/usr/bin/env bash
# Starts the daemon, the simulated rocket and the workstation, and checks the workstation is
# still running after 12 seconds of live telemetry. Works on macOS, Linux (needs a display)
# and Windows under Git Bash.
#
# This shows the window system and GPU backend initialise and that the app does not crash.
# It does not show that anything is drawn correctly. Only a person looking at the window does.
set -uo pipefail
cd "$(dirname "$0")/.."
ext=""; case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) ext=".exe";; esac
bin=target/release
out=${1:-$(mktemp -d)}; mkdir -p "$out"
"$bin/downranged$ext" run --mission missions/demo-rocket.toml --duration 20 2>"$out/daemon.log" &
d=$!
sleep 1
"$bin/downrange-gen$ext" --seconds 15 --fault accel-bias=1.0@9.0 2>/dev/null &
g=$!
"$bin/downrange-ui$ext" >"$out/ui.log" 2>&1 &
ui=$!
sleep 12
alive=1; kill -0 "$ui" 2>/dev/null || alive=0
if command -v screencapture >/dev/null 2>&1; then screencapture -x "$out/screen.png" 2>/dev/null || true; fi
kill "$ui" "$g" "$d" 2>/dev/null; wait 2>/dev/null
echo "--- ui.log"; cat "$out/ui.log"
if [ "$alive" -ne 1 ] || grep -qi "panicked" "$out/ui.log"; then
    echo "FAIL: the workstation was not running after 12 s"; exit 1
fi
echo "PASS: the workstation started and stayed up for 12 s against live telemetry"
