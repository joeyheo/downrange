#!/usr/bin/env bash
# The whole Downrange demo with one command. No network needed once dependencies are built.
#
# Starts the daemon, a simulated rocket with an accelerometer bias injected 2 s into coast,
# and the workstation. Close the workstation window (or press Ctrl-C) to stop. Then the
# recording is checked offline and replayed so you can look at the event again.
#
#   scripts/demo.sh             # live demo, then replay
#   scripts/demo.sh --headless  # no window: run one flight fast and print what was found
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --release --workspace
bin=target/release
out=${DOWNRANGE_DEMO_DIR:-$(mktemp -d)}
rec="$out/demo-flight.mcap"
rm -f "$rec"
trap 'kill $(jobs -p) 2>/dev/null || true' EXIT

if [ "${1:-}" = "--headless" ]; then
    "$bin/downranged" run --mission missions/demo-rocket.toml --record "$rec" --duration 8 2>"$out/daemon.log" &
    sleep 0.5
    "$bin/downrange-gen" --seconds 85 --speed 20 --fault accel-bias=1.0@9.0
    wait
    echo
    echo "== offline check of $rec =="
    "$bin/downranged" verify "$rec" --events
    "$bin/downranged" export "$rec" --out "$out/export" >/dev/null
    echo
    echo "CSV and JSON export: $out/export"
    exit 0
fi

echo "== live: one flight takes about 80 s. The bias appears at T+9 s, the monitor fires near T+10.8 s. =="
"$bin/downranged" run --mission missions/demo-rocket.toml --record "$rec" 2>"$out/daemon.log" &
daemon=$!
sleep 0.5
"$bin/downrange-gen" --fault accel-bias=1.0@9.0 2>/dev/null &
gen=$!
"$bin/downrange-ui" || true
kill "$gen" 2>/dev/null || true
kill -INT "$daemon" 2>/dev/null || true
wait "$daemon" 2>/dev/null || true

echo
echo "== offline check of $rec =="
"$bin/downranged" verify "$rec"
echo
echo "== replay: the same recording through the same decode and analysis path. Close the window to finish. =="
"$bin/downranged" replay "$rec" 2>"$out/replay.log" &
sleep 0.5
"$bin/downrange-ui" || true
echo "recording kept at $rec"
