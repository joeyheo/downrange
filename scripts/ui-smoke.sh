#!/usr/bin/env bash
# UI smoke test for machines without a screen (CI, containers). Linux only.
#
# Runs the bias demo with the workstation on a virtual X display, checks that the
# workstation stays up for the whole run, and saves two screenshots for a human to look at.
# This is a crash test and a way to produce screenshots. It does not compare pixels.
#
# Needs Xvfb and ImageMagick (`import`).
#
#   scripts/ui-smoke.sh [output-dir]
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-$(mktemp -d)}
mkdir -p "$out"
bin=target/release
cargo build --release --workspace
display=:97
Xvfb "$display" -screen 0 1600x950x24 >/dev/null 2>&1 &
trap 'kill $(jobs -p) 2>/dev/null || true' EXIT
sleep 1
"$bin/downranged" run --mission missions/demo-rocket.toml --duration 32 2>"$out/daemon.log" &
sleep 0.4
DISPLAY=$display "$bin/downrange-ui" >"$out/ui.log" 2>&1 &
ui=$!
sleep 1.5
"$bin/downrange-gen" --seconds 30 --fault accel-bias=1.0@9.0 2>/dev/null &
sleep 13.6
DISPLAY=$display import -window root "$out/ui-coast.png"
sleep 12
DISPLAY=$display import -window root "$out/ui-descent.png"
if ! kill -0 "$ui" 2>/dev/null; then
    echo "FAIL: the workstation exited during the run. See $out/ui.log" >&2
    exit 1
fi
if grep -qi "panicked" "$out/ui.log"; then
    echo "FAIL: the workstation panicked. See $out/ui.log" >&2
    exit 1
fi
echo "PASS: workstation ran for 27 s against live telemetry. Screenshots in $out"
