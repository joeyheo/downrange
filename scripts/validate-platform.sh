#!/usr/bin/env bash
# Platform validation for Downrange. Run it on the machine you want to add to the support matrix.
# macOS and Linux; on Windows use Git Bash.
#
#   scripts/validate-platform.sh            # automated part, 5 to 15 minutes on a first build
#   scripts/validate-platform.sh --ui       # then the interactive part: you look at the window
#
# It writes validation-<os>-<arch>.txt in the repository root. Nothing leaves the machine.
# Send that file back, or commit it under docs/validation/, to move the platform up the matrix.
set -uo pipefail
cd "$(dirname "$0")/.."
os=$(uname -s | tr '[:upper:]' '[:lower:]'); arch=$(uname -m)
report="validation-${os}-${arch}.txt"
ext=""; case "$os" in mingw*|msys*|cygwin*) ext=".exe";; esac
bin=target/release
pass=0; fail=0

step() { # step <name> <command...>
    local name=$1; shift
    printf '%-52s' "$name"
    local t0=$SECONDS
    if "$@" >"/tmp/downrange-validate-$$.log" 2>&1; then
        echo "ok    ($((SECONDS - t0)) s)"; echo "PASS  $name ($((SECONDS - t0)) s)" >>"$report"; pass=$((pass + 1))
    else
        echo "FAIL"; echo "FAIL  $name" >>"$report"
        tail -n 25 "/tmp/downrange-validate-$$.log" | sed 's/^/      | /' >>"$report"; fail=$((fail + 1))
    fi
}

if [ "${1:-}" != "--ui" ]; then
    {
        echo "Downrange platform validation"
        echo "date:    $(date -u +%Y-%m-%dT%H:%M:%SZ)"
        echo "system:  $(uname -a)"
        [ "$os" = darwin ] && echo "macos:   $(sw_vers -productVersion 2>/dev/null) on $(sysctl -n machdep.cpu.brand_string 2>/dev/null)"
        echo "rustc:   $(rustc --version 2>&1)"
        echo "cargo:   $(cargo --version 2>&1)"
        echo "commit:  $(git rev-parse --short HEAD 2>/dev/null || echo 'not a git checkout')"
        echo
    } >"$report"

    step "clean build, release, whole workspace"   cargo build --release --workspace --locked
    step "unit and integration tests"              cargo test --release --workspace --locked
    step "clippy, warnings are errors"             cargo clippy --release --workspace --all-targets --locked -- -D warnings
    step "every binary reports its version"        sh -c "$bin/downranged$ext --version && $bin/downrange-gen$ext --version && $bin/downrange-ui$ext --version && $bin/downrange$ext --version"
    out=$(mktemp -d)
    step "offline demo, headless: generator, daemon, recording, analysis, verify" "$bin/downrange$ext" demo --headless --out "$out/demo"
    # No `tee /dev/stderr` here: stderr is the step's log file, and reopening it truncates it.
    detected() { v=$("$bin/downranged$ext" verify "$out/demo/demo-flight.mcap"); ls -la "$out/demo"; echo "daemon.log:"; head -n 4 "$out/demo/daemon.log" | cut -c1-300; echo "verify: $v" | cut -c1-500; echo "$v" | grep -q '"events":1,'; }
    step "the injected fault was detected"         detected
    step "recording file permissions are owner-writable" test -w "$out/demo/demo-flight.mcap"
    step "a second run refuses to overwrite the recording" sh -c "! $bin/downrange$ext demo --headless --out $out/demo"
    step "replay to end, daemon exits cleanly"     "$bin/downranged$ext" replay "$out/demo/demo-flight.mcap" --speed 0 --exit-at-end --tcp 127.0.0.1:0
    step "export to CSV and JSON"                  "$bin/downranged$ext" export "$out/demo/demo-flight.mcap" --out "$out/export"
    step "benchmark smoke, w1b, 10 s"              sh -c "$bin/downrange-bench$ext --workload w1b --seconds 10 > $out/w1b.json"
    if [ -f "$out/w1b.json" ]; then { echo; echo "w1b, 10 s:"; grep -E 'frames_sent|frames_received|dropped|lost_before|p50|p99|"max"' "$out/w1b.json" | sed 's/^/    /'; } >>"$report"; fi
    {
        echo
        echo "automated: $pass passed, $fail failed"
        echo "interactive UI: NOT YET CHECKED. Run scripts/validate-platform.sh --ui"
    } >>"$report"
    echo
    echo "$pass passed, $fail failed. Report: $report"
    echo "Next: scripts/validate-platform.sh --ui   (opens the workstation; you answer six questions)"
    [ "$fail" -eq 0 ]; exit $?
fi

# Interactive part. A person has to look at the window; a build that compiles proves nothing about rendering.
[ -x "$bin/downrange$ext" ] || { echo "Run the automated part first."; exit 1; }
echo "The workstation will open with a live simulated flight. Watch one flight to apogee (about 20 s), then close the window."
"$bin/downrange$ext" demo --out "$(mktemp -d)/demo"
ask() { printf '%s [y/n] ' "$1"; read -r a; if [ "$a" = y ]; then echo "PASS  ui: $1" >>"$report"; else echo "FAIL  ui: $1" >>"$report"; fi; }
{ echo; echo "interactive UI, answered by a person on $(date -u +%Y-%m-%dT%H:%M:%SZ):"; } >>"$report"
ask "Did the window open and show plots that moved smoothly?"
ask "Did the top bar say LIVE and 'telemetry flowing'?"
ask "Did the analysis panel show an apogee prediction with a +/- band during coast?"
ask "Did a monitor event appear near T+10.8 s with amber/red marker lines on the plots?"
ask "Did the bottom bar show the recorder as recording, with zero dropped frames?"
ask "Did closing the window stop everything and return you to the prompt?"
echo "Report updated: $report"
