# Downrange

**A ground station for rockets, engine test stands, small satellites, CanSats, student race cars, balloons, drones and lab rigs. Open source (AGPL-3.0).**

[Website](https://downrange.site/) | [Download](https://downrange.site/download/) | [Try it in your browser](https://downrange.site/app/) | [Docs](https://downrange.site/docs/) | [How it compares](https://downrange.site/compare/) | [Feedback](https://github.com/joeyheo/downrange/issues/new/choose)

![The sounding rocket console 38 s into a real flight, under the drogue: flight computer state, ground track and impact point on aerial imagery of Spaceport America, the flight sequence, height, vertical speed and igniter plots, and a procedure that ticks itself](docs/img/template-rocket.png)

Downrange is what you run on the laptop at the pad, the test cell or the trackside. Describe your vehicle's packets once in a mission file, plug in its radio, serial port, network link, CAN bus or DAQ, and run the test or flight from it. It shows the telemetry live, checks it against your limits, walks the crew through the procedure and records every packet raw. Afterwards the same console replays the run, and logs you already have come in as CSV.

Beside the live data it runs an analysis layer that keeps four things apart: what was **measured**, what is **estimated**, what is **predicted**, and what a monitor has **flagged**, each with its evidence and uncertainty.

It runs entirely offline. There is no account, no licence server and no cloud service.

Status: **0.3.0-alpha.2, early preview.** For evaluation and feedback. Used on Linux x86-64 and macOS (Apple silicon) with simulated telemetry and one real flight's log played back. The Windows build is cross-compiled and hasn't been run on Windows yet. It is not certified, hasn't been used during a real flight or test, and must not be used to make safety decisions about a vehicle.

## Use it as your ground station

1. **Start from the closest template.** `downrange new --template rocket --name my-rocket`, or pick one on the start screen. You get a workspace folder with a console laid out for that kind of vehicle.
2. **Describe your telemetry** in the workspace's `mission.toml`: packets, field types, byte order, units, calibration, named states and limits. No code, and no rebuild. If you already have a CAN DBC or an XTCE file, `downranged dbc` and `downranged xtce` write the mission for you. [The mission file](docs/11-mission-file.md).
3. **Say how it arrives** in `workspace.toml`, in place of the template's `simulator` line. For a flight computer or Arduino that prints lines over USB serial:

   ```toml
   [input]
   source = "serial"                 # serial, tcp, udp or file
   address = "/dev/tty.usbmodem101"
   baud = 115200
   format = "csv"                    # csv, json, or kv for name=value pairs
   ```

   "Connect a device" on the start screen writes this for you. [Live input](docs/18-workspaces.md#connecting-your-own-data).
4. **Go live.** `downrange open my-rocket --live`, or "Go live" on the start screen. It starts the daemon and the feed, records every packet to `live-<time>.mcap`, and opens the console.

The ways in, and how far each has been tried:

| Your link | How Downrange reads it | Tried with |
|---|---|---|
| Binary packets over UDP, your own or an existing system's | The mission file's packets, with Downrange's framing or your raw one. Nothing changes on the vehicle ([example](examples/custom-udp)) | Simulated senders and the test suite |
| Text lines over serial, TCP, UDP or a growing file: CSV, JSON or `name=value` | `downrange-feed`, set up by `[input]` | Simulated senders; not yet real serial hardware |
| Altus Metrum TeleMega or TeleMetrum, through a TeleDongle | `device = "altos"`, no mission file to write ([ground devices](docs/22-ground-devices.md)) | The published format; not yet a real TeleDongle |
| A GPS tracker sending APRS, through Dire Wolf or a KISS TNC | `device = "aprs"` | A fake Dire Wolf end to end; not yet a real TNC |
| CAN bus | A mission made from your DBC; frames from `candump`, live on Linux with `candump -L can0` | candump logs; not a CAN interface directly |
| CCSDS space packets | A mission made from your XTCE file | The test suite |
| A LabJack, a PLC or a meter over Modbus TCP | `source = "modbus"`, read only | A simulated device; not yet a real T7 |
| A serial port from the browser version | Web Serial in Chrome or Edge, text lines and ground devices | Headless Chrome with a simulated port |

None of these send anything to the vehicle. Downrange listens and records; it can't command.

## On the day

| | |
|---|---|
| ![A red alarm band naming the channel and value out of limits, during the drogue descent](docs/img/detail-alarm.png) **Limits that shout.** Past a warning level, a band across the top names the channel and value. Set limits in the app; they apply within a second. | ![The procedure panel beside the plots](docs/img/detail-procedure.png) **Procedures beside the data.** Steps the next crew can follow, each showing the value it depends on. |
| ![Edit mode with per-widget controls](docs/img/detail-edit.png) **Lay it out your way.** Drag widgets to any grid cell, resize, add pages. Layouts are plain text files. | ![The outdoor preset: light theme, larger text](docs/img/detail-outdoors.png) **Readable outdoors.** A light preset with larger text and thicker lines for a laptop in the sun. |
| ![The sequence timeline of a hot fire](docs/img/detail-sequence.png) **See what's coming.** The whole sequence is on screen before it starts, each step with its planned time, and a line at now moves along it. Clocks for UTC, site time, T- and T+, L- and T-time with holds, the next step, time in step and data age: add and remove them as you like. | ![A held display](docs/img/detail-hold.png) **Nothing moves under your hand.** While operating, plots don't zoom, pan or scroll, every axis says what it measures, and the page fits the window. Hold (Space) freezes the display at that instant while recording goes on. Analyze mode gives the pointer back. |

## Thirteen templates to start from

Each is a whole console: pages, limits, a planned sequence, clocks and a procedure that ticks itself off as the run goes. Each opens with data flowing within seconds. The sounding rocket plays a real flight's log; the others are simulators, and the slow ones play faster than real time (the template says how much). Screenshots are from the current `main` branch.

| | |
|---|---|
| ![The rocket's Recovery page under the drogue: ground track and predicted impact point on Spaceport America, the flight from the side and in 3-D](docs/img/recovery.png) **Sounding rocket, on a real flight.** Prometheus, by the Western Engineering Rocketry Team, at Spaceport America Cup 2022, from its own TeleMega log: flight computer state, the sequence from liftoff to landing, height, vertical speed, acceleration, igniter voltages, ground track. The attitude is simulated, because the logger's gyro data was unusable. | ![Engine test stand during the firing](docs/img/template-stand.png) **Engine test stand.** P&ID with live pressures and valve states, the hot-fire sequence from pressurisation to safing, thrust and chamber pressure against redlines, a procedure that ticks itself as each step happens, and a run log. A training run: each hot-fire after the first trips a different limit (a hard start, a hot nozzle, regulator creep). |
| ![CubeSat pass at 62 degrees elevation](docs/img/template-pass.png) **CubeSat ground pass.** A sky plot of the pass over the station, AOS to LOS on a timeline, signal, range and Doppler at 437.2 MHz, and the beacon's battery and temperatures, heard only while locked. | ![Thermal vacuum test at the hot plateau](docs/img/template-tvac.png) **Thermal vacuum test.** Chamber pressure on a log scale, the hot and cold plateaus with a dwell clock, thermocouples against the unit's qualification limits, the pumps on a schematic. |
| ![High-altitude balloon climbing through 3 km](docs/img/template-balloon.png) **High-altitude balloon.** Release, burst near 31 km and landing on one timeline, altitude, vertical speed, air pressure and temperature from the standard atmosphere, the radio link, the track for the chase team. | ![Survey drone flying its pattern](docs/img/template-drone.png) **Survey drone.** An attitude indicator, the lawnmower survey on a map, height, battery, current and RC signal, tilt and battery limits. |
| ![Satellite with globe, attitude and ground track](docs/img/template-satellite.png) **Satellite.** Orbit on a globe and a map, attitude in 3-D, power mode, eclipse, battery and panel temperature. Runs 60 times faster than real time. | ![Pump loop with its system diagram](docs/img/template-loop.png) **Pump loop.** A system diagram drawn from a system definition file, each part's data state, and model checks that flag a drifting sensor. |

Five more are for student competition teams. They have the channels those teams log and the limits their rules set, where the rules set one. The cars and flights are simulated, on real ground: the Formula SAE cars lap Blue Max Kart Club in Davis, California, the Baja car the motocross lanes at Budds Creek, Maryland, and the solar car drives US-24 across Kansas, traced from public-domain imagery and road data. [examples/competitions](examples/competitions) plays a CanSat flight in the 2026 guide's format and a car's CAN log through `downrange-feed`.

| | |
|---|---|
| ![Formula SAE car on a flying lap](docs/img/template-fsae.png) **Formula SAE.** A 600 cc car at Blue Max Kart Club in Davis: lap times, speed, engine speed, throttle, brake pressures, coolant and oil, with a check for low oil pressure at speed. Wheel speeds, dampers, steering and g on the next page. | ![Formula SAE Electric car at the driver change](docs/img/template-fsae-ev.png) **Formula SAE Electric.** Endurance with a driver change: power at the energy meter against 80 kW, the shutdown circuit, IMD, AMS and BSPD, state of charge, the hottest cell against 60 C, the weakest and strongest cell, and how far the two pedal sensors disagree. |
| ![Baja SAE car in endurance](docs/img/template-baja.png) **Baja SAE.** Endurance on the Budds Creek motocross lanes: engine speed against the CH440's 3,800 rpm governor, the CVT's ratio and belt temperature, suspension travel, fuel, a refuelling stop. Runs 4 times faster than real time. | ![Solar car strategy in the early afternoon](docs/img/template-solar.png) **Solar car.** A race day from the chase car: state of charge against the strategy's plan, array and motor power, speed against target, the sun, the route on US-24 across Kansas. Runs 60 times faster than real time. |
| ![CanSat ground station during descent](docs/img/template-cansat.png) **CanSat Competition.** A ground station laid out the way the 2026 mission guide asks: one light page with large text, the guide's 25-field telemetry packet, packets received and lost, altitude, voltage, acceleration and rotation rates. It reads the XBee's lines; it doesn't send the guide's commands. | |

Maps show satellite imagery kept on your computer, so they work with no network. The map templates ship theirs (USGS imagery, public domain, 2.6 MB for all of them), and the globe has a picture of the Earth built in. More, Map imagery... downloads any other area once, or adds imagery you already have (a PMTiles pack, or a tile folder from QGIS or gdal2tiles). The download runs `downrange-tiles`, a separate program; the console itself has no HTTP client.

## After the run

| | |
|---|---|
| ![The import screen for a hot-fire CSV](docs/img/csv-proposal.png) **Bring logs from before.** Drop a CSV on the start screen. Downrange proposes names, units and pages, with a reason for each guess, and you check it before anything is written. Your own board's log gets units guessed from its values, GPS dropouts cleaned up, T-0 found at liftoff, and an attitude worked out from its accelerometers and gyros when it has no quaternion. AltOS and Featherweight Blue Raven exports open with nothing to guess, and several logs of one flight go into one workspace with a flight review page: every device's altitude on one plot, and in analyze mode the exact values at any moment. | ![The rocket's flight log replaying on its Trends page, with the playback bar at the bottom](docs/img/replay.png) **Replay any run.** Recorded raw, replayed through the same decoder and checks. Pause, 0.25x to 16x, skip ahead. Export to CSV or a one-file HTML report. |

![Live workstation during a simulated flight with an injected accelerometer bias](docs/img/ui-analysis-coast.png)

*The analysis layer in the demo: coast phase, about 2 s after the monitor flagged an inconsistency between the barometer and the accelerometer-driven estimate. Measured traces are coloured, the estimate is white with its band, and the panel on the right says what was flagged and when.*

## Try it

**Download** the latest build from the [download page](https://downrange.site/download/) or [Releases](https://github.com/joeyheo/downrange/releases), unpack it, and open it:

| Computer | File | Open with |
|---|---|---|
| Windows 10/11, 64-bit | `downrange-v…-windows-x86_64.zip` | `Start Downrange.exe` |
| Mac with Apple silicon (M1 and later) | `downrange-v…-macos-arm64.zip` | `Downrange.app` |
| Mac with Intel, from the next release | `downrange-v…-macos-x86_64.zip` | `Downrange.app` |
| Linux x86-64 (glibc 2.31+) | `downrange-v…-linux-x86_64.tar.gz` | `./start-downrange` |

The builds aren't signed yet, so Windows and macOS warn the first time. The `README.txt` inside each download says what to click. The Intel Mac build is cross-compiled and hasn't been run on an Intel Mac yet. Until it's in a release, Intel Macs build from source.

Or [try it in your browser](https://downrange.site/app/) with nothing to install: the same console, with the daemon's code running in the tab. Templates, your CSV logs and recordings, a serial port or ground device in Chrome or Edge, limits, layout editing, the procedure's as-run record and recording. What it can't do yet is in [the web version](docs/17-web-version.md).

The start screen shows the thirteen templates with a picture of each. Click one to see it large, then open it. Each opens with data flowing, so there's something live in a few seconds. Then connect your own vehicle, as above. To look back at an earlier test first, drop its CSV log on the start screen and Downrange proposes a mission file and dashboards from it ([docs/16-first-run.md](docs/16-first-run.md)).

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
- Recordings in pandas: `examples/python/downrange_recording.py` gives one DataFrame per packet, with units and state names.
- Modbus TCP input for DAQs and PLCs, such as a LabJack T7, read only. See [workspaces](docs/18-workspaces.md).
- CCSDS space packets with a mission made from an XTCE file, PUS services on one APID and CUC or CDS time codes included, and CAN with a mission made from a DBC file, multiplexed messages included, and frames from candump. See [the mission file](docs/11-mission-file.md).
- UTC from a GPS receiver's NMEA, with this computer's offset from it shown and recorded. See [operations time](docs/20-operations-time.md).
- A camera recorded in the same file as the telemetry and shown in step with the replay. See [dashboards](docs/12-dashboards.md).
- Calibration records per sensor, and an as-run record of the procedure, in the report.
- CSV and JSON export. Use `downranged` as a Rust library, or plug in your own estimator through one trait.
- `downranged report flight.mcap --out report.html`: one self-contained HTML file with the link counters, limits, alarm log, analysis results and plots. No scripts, nothing fetched. Takes your own template.

## What's missing

- **Platforms.** Linux x86-64 and macOS on Apple silicon are validated; the Linux workstation only on a virtual display. The Windows build is cross-compiled and hasn't been run on Windows. The Intel Mac build is cross-compiled from the Apple silicon runner and hasn't been run on an Intel Mac. `scripts/validate-platform.sh` produces the evidence for a new platform.
- **Inputs.** UDP built in. Serial ports and text lines (CSV, JSON, key=value) through `downrange-feed`, which hasn't been tried with real serial hardware. CCSDS and CAN over UDP or candump, not from a CAN interface directly. No MAVLink. Fixed-size packets only: no arrays, strings or variable length. GPS time from NMEA is good to tens of milliseconds, not better.
- **Analysis.** One-dimensional. No landing prediction, no wind, no attitude. Not validated against an independent simulator or flight data. The monitor's thresholds are only valid near the sensor rates it was tuned at.
- **Workstation.** Cameras need ffmpeg in front for RTSP or H.264. Recorded video is matched to the data by arrival time, has been tried only with a simulated camera, and is held in memory on replay. Schematics are typed by hand, read-only, with a small symbol set. Downrange cannot command anything. Map imagery has to be downloaded once per area (Map imagery...); without it a map is a grid or a 1:110m coastline. The browser version can't download imagery. No terrain. 3-D is line drawing with no hidden-line removal or shading. The globe draws telemetry; it does not propagate orbits or read TLEs. No undo in edit mode. Editing by mouse has been checked by screenshot, not by an automated click test. Two languages, and the Korean has had one reader.
- **Model-driven work.** Proven on one simulated loop whose simulator shares the model's equations. Replay can pause, change speed and skip ahead, but not go back. Analysis results are recomputed on replay, not recorded. Requirements run after the run, not during it. No import from DEXPI or OPC UA.
- **Customization.** Plug-ins are separate programs, not sandboxed, one per mission, with no measured throughput limit. Derived channels with memory may read one channel each. One vehicle per daemon; the workstation joins several but does not align their clocks. No template variables or query language in dashboards.
- **Operations.** No installer and no signed binaries: Windows and macOS warn on first open. The longest run is one hour.
- **Security.** No authentication on the telemetry input or the client stream. The stream is only served on loopback; use an SSH tunnel for remote viewing. A damaged recording can make the offline tools request up to 4 GB.
- **People.** Few people outside the project have tried it yet. The time-to-first-plot targets are unmeasured.

## Documentation

All of it is also on the website, easier to read: [downrange.site/docs](https://downrange.site/docs/).

| | |
|---|---|
| [Evaluation guide](docs/08-evaluation-guide.md) | Ten-minute demo, supported platforms, connecting your own system, security assumptions, limits |
| [Workspaces and live input](docs/18-workspaces.md) | Templates, connecting your own data over serial, TCP, UDP, Modbus or a ground device, going live, limits, procedures, replay controls, updates |
| [The web version](docs/17-web-version.md) | The browser console on your own computer, and the static version on the website |
| [Mission file](docs/11-mission-file.md) | Packets, calibration, bit fields, states, limits, derived channels and the expression language |
| [Ground devices](docs/22-ground-devices.md) | An APRS tracker through Dire Wolf, or an Altus Metrum flight computer through a TeleDongle, with no mission file to write |
| [Dashboards](docs/12-dashboards.md) | Editing, operate and analyze modes, holding the display, windows, several vehicles, the widget kinds, maps with imagery, system diagrams, schematics, cameras, branding, your own 3-D model, fonts and colours, window sizes |
| [T-0, sequences and clocks](docs/20-operations-time.md) | T-0 from a plan or from what happened, the planned sequence, the twelve kinds of clock, procedures that tick themselves, and why plots don't move |
| [System definition](docs/14-system-definition.md) | Components, ports, connections, checks, requirements, the four outcomes, every validation error |
| [Model-based monitoring](docs/15-model-based-monitoring.md) | How checks decide, detection against isolation, measured delays and false events, what the numbers are not |
| [Starting from a log you have](docs/16-first-run.md) | CSV import, what it guesses and how to tell, page templates, `downrange-feed`, the browser console and its limits |
| [Static fire report](docs/21-static-fire-report.md) | `downranged hotfire`: the IREC CSV, total impulse, burn time, motor class, Isp and a RASP .eng file from a recording or CSV |
| [How the console looks](docs/23-design.md) | The rules behind its colours, type and layout, and where they come from: ISA-101, Astro UXDS, the B612 cockpit typeface, motorsport analysis tools |
| [Plug-ins](docs/13-plugins.md) | Your own estimator or detector as a separate program: the protocol, the failure cases, what it is not |
| [Versions and compatibility](docs/09-versioning.md) | What is versioned, what is refused, the pre-1.0 policy |
| [Release notes](RELEASE_NOTES.md) and [changelog](CHANGELOG.md) | What this release is, and every change |

## Repository layout

```
crates/downrange-core     wire formats, mission schema, decoder, clock tracking, channel store, decimation, client protocol
crates/downrange-flight   rocket module: simulator, Kalman filter, phase detection, apogee predictor, monitor
apps/downranged           daemon: receive, record, decode, analyse, serve, replay, verify, export; the `downrange` launcher; benchmark and soak harnesses
apps/downrange-gen        simulated telemetry with loss, corruption, reordering, duplication, bursts, sensor faults
apps/downrange-ui         workstation
templates/             the thirteen workspace templates
missions/, systems/    example mission files and system definitions
examples/              a legacy vehicle over raw UDP, a Python stream client, layouts, plug-ins,
                       a CanSat flight and a car's CAN log for the competition templates
scripts/               packaging, map tiles, platform validation, smoke tests
fuzz/                  libFuzzer targets (nightly toolchain)
docs/                  user documentation
website/               the website
```

## Tests

```sh
cargo test --release --workspace      # includes a mutation fuzz smoke test
scripts/validate-platform.sh          # build, test, lint, offline demo, replay, export; writes a report
scripts/airgap-test.sh                # Linux: build and run with loopback as the only network
scripts/ui-smoke.sh                   # Linux: workstation on a virtual display, saves screenshots
cargo run --release -p downranged --bin downrange-soak -- --seconds 3600 --out soak/   # one-hour soak
```

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). The most useful things right now: a test run on macOS or Windows, and a capture of real telemetry with its packet layout.

## License

[AGPL-3.0-only](LICENSE). Free to use for any purpose. Templates, examples, sample missions and systems are MIT, so what you build from them is yours. The file formats and protocols may be implemented by anyone. Full breakdown in [LICENSING.md](LICENSING.md).

Contributions need a one-time [CLA](CLA.md).
