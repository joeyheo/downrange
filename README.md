# Downrange

**Mission control for rockets, engine test stands and small satellites. Open source (AGPL-3.0), with a commercial licence for organisations that need one.**

[Website](https://joeyheo.github.io/downrange/) | [Download](https://joeyheo.github.io/downrange/download/) | [Try it in your browser](https://joeyheo.github.io/downrange/try/) | [Docs](https://joeyheo.github.io/downrange/docs/) | [Feedback](https://github.com/joeyheo/downrange/issues/new/choose)

![The engine test stand console after a firing: P&ID with live values, thrust and pressure plots, the sequence timeline and a procedure panel](docs/img/template-stand.png)

Downrange shows telemetry live, checks it against your limits, walks the crew through the procedure and records everything for replay. It decodes vehicle telemetry from a schema file, and runs an analysis layer beside it that keeps four things apart: what was **measured**, what is **estimated**, what is **predicted**, and what a monitor has **flagged**, each with its evidence and uncertainty.

It runs entirely offline. There is no account, no licence server and no cloud service.

Downrange was called VECTRA until November 2026. Files from then still load.

Status: **0.3.0-alpha.1, early preview.** For evaluation and feedback. Used on Linux x86-64 and macOS (Apple silicon) with simulated telemetry and one real flight's log played back. The Windows build is cross-compiled and hasn't been run on Windows yet. It is not certified, hasn't been used during a real flight or test, and must not be used to make safety decisions about a vehicle.

## Eight templates to start from

Each is a whole console: pages, limits, a planned sequence, clocks and a procedure that ticks itself off as the run goes. Each opens with data flowing within seconds. The sounding rocket plays a real flight's log; the others are simulators, and the slow ones play faster than real time (the template says how much). Screenshots are from the current `main` branch.

| | |
|---|---|
| ![Sounding rocket under the drogue, 32 s after liftoff](docs/img/template-rocket.png) **Sounding rocket, on a real flight.** Prometheus, by the Western Engineering Rocketry Team, at Spaceport America Cup 2022, from its own TeleMega log: flight computer state, the sequence from liftoff to landing, height, vertical speed, acceleration, igniter voltages, ground track. The attitude is simulated, because the logger's gyro data was unusable. | ![Engine test stand during the firing](docs/img/template-stand.png) **Engine test stand.** P&ID with live pressures and valve states, the hot-fire sequence from pressurisation to safing, thrust and chamber pressure against redlines, a procedure that ticks itself as each step happens. |
| ![CubeSat pass at 35 degrees elevation](docs/img/template-pass.png) **CubeSat ground pass.** A sky plot of the pass over the station, AOS to LOS on a timeline, signal, range and Doppler at 437.2 MHz, and the beacon's battery and temperatures, heard only while locked. | ![Thermal vacuum test ramping to the hot plateau](docs/img/template-tvac.png) **Thermal vacuum test.** Chamber pressure on a log scale, the hot and cold plateaus with a dwell clock, thermocouples against the unit's qualification limits, the pumps on a schematic. |
| ![High-altitude balloon climbing through 3 km](docs/img/template-balloon.png) **High-altitude balloon.** Release, burst near 31 km and landing on one timeline, altitude, vertical speed, air pressure and temperature from the standard atmosphere, the radio link, the track for the chase team. | ![Survey drone flying its pattern](docs/img/template-drone.png) **Survey drone.** An attitude indicator, the lawnmower survey on a map, height, battery, current and RC signal, tilt and battery limits. |
| ![Satellite with globe, attitude and ground track](docs/img/template-satellite.png) **Satellite.** Orbit on a globe and a map, attitude in 3-D, power mode, eclipse, battery and panel temperature. Runs 60 times faster than real time. | ![Pump loop with its system diagram](docs/img/template-loop.png) **Pump loop.** A system diagram drawn from a system definition file, each part's data state, and model checks that flag a drifting sensor. |

Maps show satellite imagery when the workspace has map tiles. Downrange never fetches them while it runs: `scripts/fetch-template-tiles.sh` downloads the templates' tiles once (USGS imagery, public domain), and without them the map falls back to a coastline drawing and says so.

## What it's for

| | |
|---|---|
| ![The import screen for a hot-fire CSV](docs/img/csv-proposal.png) **Bring a log you already have.** Drop a CSV on the start screen. Downrange proposes names, units and pages, with a reason for each guess, and you check it before anything is written. | ![An imported hot-fire log replaying](docs/img/replay.png) **Replay any run.** Recorded raw, replayed through the same decoder and checks. Pause, 0.25x to 16x, skip ahead. Export to CSV or a one-file HTML report. |
| ![Amber warning band naming the channel out of limits](docs/img/detail-alarm.png) **Limits that shout.** Past a warning level, a band across the top names the channel and value. Set limits in the app; they apply within a second. | ![The procedure panel beside the plots](docs/img/detail-procedure.png) **Procedures beside the data.** Steps the next crew can follow, each showing the value it depends on. |
| ![Edit mode with per-widget controls](docs/img/detail-edit.png) **Lay it out your way.** Drag widgets to any grid cell, resize, add pages. Layouts are plain text files. | ![The outdoor preset: light theme, larger text](docs/img/detail-outdoors.png) **Readable outdoors.** A light preset with larger text and thicker lines for a laptop in the sun. |
| ![The sequence timeline and the clock strip](docs/img/detail-sequence.png) **See what's coming.** The whole sequence is on screen before it starts, each step with its planned time, and a line at now moves along it. Clocks for UTC, site time, T- and T+, L- and T-time with holds, the next step, time in step and data age: add and remove them as you like. | ![A held display](docs/img/detail-hold.png) **Nothing moves under your hand.** While operating, plots don't zoom, pan or scroll, every axis says what it measures, and the page fits the window. Hold (Space) freezes the display at that instant while recording goes on. Analyze mode gives the pointer back. |

![Live workstation during a simulated flight with an injected accelerometer bias](docs/img/ui-analysis-coast.png)

*The analysis layer, from an earlier run of the demo: coast phase, 2.8 s after the monitor flagged an inconsistency between the barometer and the accelerometer-driven estimate. Measured traces are coloured, the estimate is white, the predicted apogee is the blue dashed line, and the prediction is marked SUSPECT because its inputs are in question.*

## Try it

**Download** the latest build from the [download page](https://joeyheo.github.io/downrange/download/) or [Releases](https://github.com/joeyheo/downrange/releases), unpack it, and open it:

| Computer | File | Open with |
|---|---|---|
| Windows 10/11, 64-bit | `downrange-v…-windows-x86_64.zip` | `Start Downrange.exe` |
| Mac with Apple silicon (M1 and later) | `downrange-v…-macos-arm64.zip` | `Downrange.app` |
| Linux x86-64 (glibc 2.31+) | `downrange-v…-linux-x86_64.tar.gz` | `./start-downrange` |

The builds aren't signed yet, so Windows and macOS warn the first time. The `README.txt` inside each download says what to click. Intel Macs: build from source for now.

Or [try it in your browser](https://joeyheo.github.io/downrange/try/) with nothing to install: it runs the CSV import and the console on a sample hot-fire log.

The start screen shows the eight templates with a picture of each. Click one to see it large, then open it. Each opens with data flowing, so there's something live in a few seconds. Then try your own data: drop a CSV log on the start screen and Downrange proposes a mission file and dashboards from it ([docs/16-first-run.md](docs/16-first-run.md), [docs/18-workspaces.md](docs/18-workspaces.md)).

**Tell me what you think.** The "feedback" button in the app, or [open an issue](https://github.com/joeyheo/downrange/issues/new/choose). The app itself sends nothing anywhere.

### From source

Needs Rust 1.95 or newer ([rustup.rs](https://rustup.rs)). On Linux the workstation also needs the usual X11 or Wayland libraries, including `libxkbcommon-x11` (on Debian and Ubuntu: `sudo apt install libxkbcommon-x11-0`). No account, no network connection after the first build, no hardware.

```sh
cargo build --release --workspace       # about 6 minutes the first time
target/release/downrange demo              # daemon + simulated rocket + workstation, one command
```

A simulated rocket flies. At T+9 s its accelerometer picks up a 1 m/s^2 bias. Near T+10.8 s the monitor flags it. Close the window to stop. The command prints where the recording is.

```sh
target/release/downrange demo --headless          # no window: one flight in 5 s, then what the analysis found
target/release/downrange replay <recording.mcap>  # the same flight again, through the same decode and analysis
target/release/downranged export <recording.mcap> --out csv/   # CSV and JSON
```

**Your own telemetry.** Describe your UDP packets in a mission file and point the daemon at it. Nothing changes on the vehicle. Start from `examples/custom-udp/legacy-vehicle.toml`.

```sh
target/release/downrange run --mission my-vehicle.toml --record flight-001.mcap
```

`downrange` only starts and stops the three programs. By hand, in three terminals:

```sh
target/release/downranged run --mission missions/demo-rocket.toml --record flight.mcap
target/release/downrange-gen --fault accel-bias=1.0@9.0
target/release/downrange-ui
```

The [evaluation guide](docs/08-evaluation-guide.md) has the step-by-step version: what you should see and when, how to write a mission file, how to investigate the anomaly, and how to run Downrange beside a ground system you already have.

## What works today

Every line is covered by an automated test on Linux unless it says otherwise.

**Telemetry**
- Receive frames over UDP, timestamp them, never block on disk, analysis or clients.
- Decode from a mission file (TOML): packets, fields, types, units, frames. No code per vehicle.
- Calibrate in the mission file: scale and offset, polynomials, lookup tables, big- or little-endian fields, bit fields, named states.
- Derived channels from expressions (`expr = "baro.alt - gps.alt"`, `expr = "ema(rate(baro.alt), 0.3)"`), computed in the daemon and reproduced exactly on replay. Rates, integrals, moving averages, peaks and edge counts are built in.
- Limits per channel with warning and alarm bands, persistence and hysteresis. The alarm log is deterministic: replay gives the same changes in the same order.
- Two framings: VTP (sequence, time, CRC-32) and **raw**, for packets an existing system already sends. The example in `examples/custom-udp` connects a "legacy" vehicle without touching its software.
- Count every loss, per stage: sequence gaps, duplicates, CRC failures, bad frames, queue drops, late samples, and samples that aged out of memory. Received always equals recorded plus dropped. Duplicates cannot hide a loss.
- Bounded memory: channel buffers are sized by rate and retention under a budget (512 MB by default). Risky settings in a mission file produce warnings at start.
- Survive a vehicle reboot or a wrapping time counter without a restart. Clock resets start a new epoch and are flagged.

**Recording and replay**
- Record every datagram raw, before validation, to [MCAP](https://mcap.dev). Never overwrite a file.
- Recover everything up to the last sync (1 s by default) after a crash.
- When storage fails: say so, count what wasn't saved, keep decoding, and resume in a new file when storage returns.
- Replay through the same decode and analysis path. Decoded samples and analysis outputs are identical to the live run, checked by digest.

**Analysis** (module `rocket-vertical`, optional, configured in the mission file)
- Estimate altitude and vertical velocity with a two-state Kalman filter, with uncertainty.
- Detect flight phases, each transition with the numbers that triggered it.
- Predict apogee during coast with a 2-sigma band, labelled valid, suspect or not applicable.
- Monitor the barometer against the accelerometer-driven estimate. A persistent inconsistency raises one event with its statistic, threshold, time window and candidate explanations. It never claims which sensor failed.
- A crash or stall in an analysis module cannot stop acquisition or recording.
- **A system definition** (`systems/*.system.toml`): components with stable ids, typed ports, connections by kind, telemetry bindings with unit checks. One file feeds the diagram, the monitors and the requirements.
- **Model-based checks** declared in that file: residual, CUSUM, frozen and missing, gated by operating mode and data freshness. Events name the components involved and list the explanations the other checks do not rule out. More than one is reported as ambiguous.
- **Requirements** evaluated against a recording with PASS, FAIL, INCONCLUSIVE or NOT EVALUATED, and the evidence for each: `downranged evaluate run.mcap`.
- `downrange demo --scenario loop`: a simulated pump loop, a fault, detection, recording, and the requirement results, in one command.
- Your own estimator or detector as a separate program in any language, with no recompiling: `module = "external"` and `--plugin name=command`. The mission file names a plug-in and can never name a command. A plug-in that hangs, exits or sends rubbish is stopped; telemetry and recording carry on. Example in Python: `examples/plugins/apogee_watch.py`.

**Workstation**
- Live values, six stacked plots with min/max decimation, link, recorder and memory health.
- Dashboard pages built from the mission's channels with no configuration, edited in the window or as a file: value tiles, stats with sparklines, bars, gauges, status lights, tables, plots, state timelines, an alarm list, a world map with coastlines, a 3-D trajectory, a 3-D attitude view and a globe with the orbit path. `downrange demo --scenario orbit` shows the orbit views.
- System diagrams drawn from the system definition, showing each component's data state, with an editor: palette, drag, connect ports, bind channels, undo and redo.
- Schematic (P&ID) pages: tanks, valves, pumps, pipes and sensors bound to live channels. Read-only. `downrange demo --scenario stand` shows one on a simulated engine test stand.
- Camera tiles: an MJPEG stream or an image file another program rewrites, each on its own thread, marked FROZEN when frames stop. Live view only.
- Your organisation's name, logo and accent colour in place of Downrange's.
- Any page pops out into its own window, for a second monitor. Several vehicles (one daemon each) in one workstation, and on one page.
- Your own vehicle in the attitude view: load an STL or OBJ file. Drawn as lines, not shaded.
- The look is yours: hide any bar or banner, set scale, text size, fonts, colours, spacing; dark and light themes; English and Korean. Pages reflow to the window, and the window has a smallest and a largest size.
- Plots share one time range and one time cursor, and mark limit bands, limit changes and monitor events.
- Estimate overlay with band, predicted apogee, event markers, and an analysis panel with evidence.
- Reconnects on its own. Shows a failed recorder in red and says data is not being saved.
- *What the operator is told is under test. The drawing itself is checked by a smoke run on a virtual display and by eye, not by automated image comparison.*

**Integration**
- A one-way TCP stream any language can read. `examples/python/stream_client.py` does it with the standard library.
- CSV and JSON export. Use `downranged` as a Rust library, or plug in your own estimator through one trait.
- `downranged report flight.mcap --out report.html`: one self-contained HTML file with the link counters, limits, alarm log, analysis results and plots. No scripts, nothing fetched. Takes your own template.

## What it measured

On a 2-vCPU cloud VM, with the sender, daemon and a client sharing the machine. Full tables, method and what isn't measured: [docs/05-benchmarks.md](docs/05-benchmarks.md). Nothing here is a comparison with other software.

| Workload | Channels | Samples/s | Loss in daemon | Latency p50 / p99 / max | CPU of one core | Peak RSS |
|---|---|---|---|---|---|---|
| W1a, radio downlink | 30 | 340 | 0 | 39 us / 172 us / 1.5 ms | 2.5% | 4 MB |
| W1b, wired or HIL | 70 | 40,300 | 0 | 32 us / 82 us / 3.4 ms | 7.4% | 18 MB |
| W2, large vehicle | 2,000 | 551,000 | 0 | 37 us / 229 us / 15.7 ms | 14.8% | 169 MB |
| W3, 30 s backlog bursts | 10,000 | 314,700 | 0 | 14.7 ms / 79.7 ms / 80.1 ms | 6.4% | 228 MB |
| Overload, no pacing | 2,000 | 12.7 M | counted per stage, sums exact | 63 ms / 101 ms / 108 ms | 192% | 310 MB |

Latency is socket read to sample stored, 20 s runs (overload 8 s), recording on, one client attached, default 512 MB memory budget.

**One hour** at the W1b rate with recording, a client, and the analysis module fed at 1 kHz: 3,672,000 frames sent, received, recorded and decoded, none lost. Latency p50 30 us, p95 53 us, p99 86 us, maximum 60.8 ms (one stall, cause not identified, on a shared VM). Memory 196 MB, growing 2.7 MB per hour at the end. A 32-bit clock wrap and a vehicle reboot were handled mid-run, and the 834 MB recording replayed to the same decode and analysis digests.

In simulation, across 500 seeded flights: median apogee prediction error 0.38% two seconds after burnout; the true apogee fell inside the 2-sigma band 94.8% of the time when the drag prior was right and 67.8% when it was too confident by a factor of two; a 1 m/s^2 accelerometer bias was flagged in all 500 flights, median 1.7 s after onset, with 1 false event in 500 clean flights. That false-event rate holds at the sensor rates it was tuned for (100 Hz accelerometer, 50 Hz barometer). At 1 kHz it rises to about 1 clean flight in 9. Truth and estimator share one physics model here, so this shows the code is right. It doesn't show it matches a real rocket.

## What's missing

- **Platforms.** Linux x86-64 and macOS on Apple silicon are validated; the Linux workstation only on a virtual display. The Windows build is cross-compiled and hasn't been run on Windows. Intel Macs need a build from source. `scripts/validate-platform.sh` produces the evidence for a new platform.
- **Inputs.** UDP built in. Serial ports and text lines (CSV, JSON, key=value) through `downrange-feed`, which hasn't been tried with real serial hardware. No CAN, MAVLink or CCSDS. Fixed-size packets only: no arrays, strings or variable length.
- **Analysis.** One-dimensional. No landing prediction, no wind, no attitude. Not validated against an independent simulator or flight data. The monitor's thresholds are only valid near the sensor rates it was tuned at.
- **Workstation.** Cameras are live view only: no RTSP or H.264 without ffmpeg in front, no video recording, no video in replay. Schematics are typed by hand, read-only, with a small symbol set. Downrange cannot command anything. The map is a 1:110m coastline with no tiles, terrain or imagery. 3-D is line drawing with no hidden-line removal or shading. The globe draws telemetry; it does not propagate orbits or read TLEs. No undo in edit mode. Editing by mouse has been checked by screenshot, not by an automated click test. Two languages, and the Korean has had one reader.
- **Model-driven work.** Proven on one simulated loop whose simulator shares the model's equations. Replay can pause, change speed and skip ahead, but not go back. Analysis results are recomputed on replay, not recorded. Requirements run after the run, not during it. No import from DEXPI, XTCE, DBC or OPC UA.
- **Customization.** Plug-ins are separate programs, not sandboxed, one per mission, with no measured throughput limit. Derived channels with memory may read one channel each. One vehicle per daemon; the workstation joins several but does not align their clocks. No template variables or query language in dashboards.
- **Operations.** No installer and no signed binaries: Windows and macOS warn on first open. The longest run is one hour.
- **Security.** No authentication on the telemetry input or the client stream. The stream is only served on loopback; use an SSH tunnel for remote viewing. A damaged recording can make the offline tools request up to 4 GB (docs/10-fuzzing.md). Coverage-guided fuzzing is set up and has not run yet.
- **People.** Few people outside the project have tried it yet. The time-to-first-plot targets are unmeasured.

Every release requirement, its evidence and what is still open: [RELEASE_CHECKLIST.toml](RELEASE_CHECKLIST.toml). Plan: [docs/06-roadmap.md](docs/06-roadmap.md).

## Documentation

All of it is also on the website, easier to read: [joeyheo.github.io/downrange/docs](https://joeyheo.github.io/downrange/docs/).

| | |
|---|---|
| [Evaluation guide](docs/08-evaluation-guide.md) | Ten-minute demo, supported platforms, connecting your own system, security assumptions, limits |
| [Architecture](docs/02-architecture.md) | Processes, threads, queues, operating envelope, failure behaviour |
| [Intelligence spec](docs/03-intelligence-spec.md) | The four record types, the maths, measured results, acceptance tests |
| [Benchmarks](docs/05-benchmarks.md) | Workloads, results, what isn't measured |
| [Roadmap](docs/06-roadmap.md) | Alpha checklist, release milestones, next tasks |
| [Decisions](docs/adr/README.md) | Eighteen decision records, each with its evidence and its revisit condition |
| [Versions and compatibility](docs/09-versioning.md) | What is versioned, what is refused, the pre-1.0 policy |
| [Mission file](docs/11-mission-file.md) | Packets, calibration, bit fields, states, limits, derived channels and the expression language |
| [Dashboards](docs/12-dashboards.md) | Editing, operate and analyze modes, holding the display, windows, several vehicles, the twenty widget kinds, maps with imagery, system diagrams and their editor, schematics, cameras, branding, your own 3-D model, fonts and colours, window sizes, and how it compares with Grafana |
| [T-0, sequences and clocks](docs/20-operations-time.md) | T-0 from a plan or from what happened, the planned sequence, the twelve kinds of clock and where each matters, procedures that tick themselves, and why plots don't move |
| [System definition](docs/14-system-definition.md) | Components, ports, connections, checks, requirements, the four outcomes, every validation error |
| [Model-based monitoring](docs/15-model-based-monitoring.md) | How checks decide, detection against isolation, measured delays and false events, what the numbers are not |
| [Starting from a file you have](docs/16-first-run.md) | CSV import, what it guesses and how to tell, page templates, `downrange-feed`, the browser console and its limits |
| [Audit](docs/audit/phase5-audit.md) and [research](docs/research/competitive-architecture.md) | What was wrong in 0.2.0-alpha.1, how ten other systems are built, which standards matter |
| [Plug-ins](docs/13-plugins.md) | Your own estimator or detector as a separate program: the protocol, the failure cases, what it is not |
| [Fuzzing and dependency checks](docs/10-fuzzing.md) | Six fuzz targets, what has been run, three findings |
| [Release notes](RELEASE_NOTES.md) and [release checklist](RELEASE_CHECKLIST.toml) | What this release is, and the evidence for each requirement |
| [Architecture audit](docs/01-audit.md) | What the first design got wrong, with experiments |
| [UX spec](docs/04-ux-spec.md) | Workspaces, visual language, state model |
| [Research direction](docs/07-research.md) | A fault-detection benchmark for rocket telemetry |

## Repository layout

```
crates/downrange-core     wire formats, mission schema, decoder, clock tracking, channel store, decimation, client protocol
crates/downrange-flight   rocket module: simulator, Kalman filter, phase detection, apogee predictor, monitor
apps/downranged           daemon: receive, record, decode, analyse, serve, replay, verify, export; the `downrange` launcher; benchmark and soak harnesses
apps/downrange-gen        simulated telemetry with loss, corruption, reordering, duplication, bursts, sensor faults
apps/downrange-ui         workstation
missions/              example mission file
examples/              a legacy vehicle over raw UDP; a Python stream client
scripts/               demo, platform validation, air-gap acceptance test, UI smoke tests
fuzz/                  libFuzzer targets (nightly toolchain)
docs/                  design documents and decision records
bench/results/         raw benchmark output
```

## Tests

```sh
cargo test --release --workspace      # 266 tests, including a mutation fuzz smoke test
scripts/validate-platform.sh          # build, test, lint, offline demo, replay, export; writes a report
scripts/airgap-test.sh                # Linux: build and run with loopback as the only network
scripts/ui-smoke.sh                   # Linux: workstation on a virtual display, saves screenshots
cargo run --release -p downranged --bin downrange-soak -- --seconds 3600 --out soak/   # one-hour soak
```

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). The most useful things right now: a test run on macOS or Windows, and a capture of real telemetry with its packet layout.

## License

[AGPL-3.0-only](LICENSE). Free to use for any purpose. Templates, examples, sample missions and systems are MIT, so what you build from them is yours. The file formats and protocols may be implemented by anyone. A commercial licence and support are available for organisations that can't use the AGPL: see [COMMERCIAL.md](COMMERCIAL.md). Full breakdown in [LICENSING.md](LICENSING.md).

Contributions need a one-time [CLA](CLA.md). The name is covered by [TRADEMARKS.md](TRADEMARKS.md).
