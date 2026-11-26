# Downrange Phase VI brief: first-run setup, data in, and a browser console

Written 2026-11-24 from Joey's request:

> I want it available for users to use it and connect to their things, and have a suggestion
> system where if they upload a CSV of how they parse data or their telemetry it will set it up
> that way, and come up with templates of pages they can select from and come up with a
> dashboard, and I want a web version of this up and running.

## The problem

Today a new user has to write a mission file by hand, pack binary frames, and write a layout
file before they see one number. Nobody outside this repository has done that. This phase
makes the first ten minutes work: hand Downrange a file you already have, get a working console,
then point your real data at it.

## Who it's for

A student rocketry, propulsion or robotics team with one laptop, a serial radio or a logging
script, and CSV logs from past tests. They don't know Downrange's formats and shouldn't need to.

## Requirements

### R1. Import from a CSV

- R1.1 Accept two kinds of CSV and tell them apart without being told:
  - a **data log**: one row per sample time, one column per channel;
  - a **definition table**: one row per field, with columns such as name, type, unit, packet,
    scale, offset, limits.
- R1.2 Tolerate what real files have: comma, semicolon or tab; quoted cells; a byte-order mark;
  comment lines; blank cells; a units row under the header.
- R1.3 For a data log, propose per column: channel name, unit (from `name [unit]`,
  `name (unit)` or a `_unit` suffix), numeric type, whether it is the time column and in what
  unit, whether it is a state with named values, and a role (pressure, temperature, altitude,
  latitude, ...). Propose the sample rate from the time column.
- R1.4 Every guess carries a reason in plain words and a confidence of high, medium or low.
  A column that can't be used is listed with why. Nothing is dropped silently.
- R1.5 Limits are **suggested, never switched on by the importer**. A range seen in one file is
  not a safety limit. Suggestions are written as comments and offered as tick boxes.
- R1.6 Output is a project folder: `mission.toml`, `layout.toml`, `import-report.json`, and for
  a data log `data.mcap`, the same rows as a recording that replay, report and evaluate accept.
- R1.7 The generated mission file must load with the same parser the daemon uses, and the
  generated layout with the same parser the workstation uses. Tests prove both.
- R1.8 Deterministic and offline. No language model. Same file in, same proposal out.

### R2. Page templates

- R2.1 A gallery of templates. Each says what it needs and why it is or isn't offered for this
  data ("3 pressures and 2 temperatures found").
- R2.2 First set: Overview, Trends, All channels, Fluids, Flight, Power, Alarms.
- R2.3 The user picks any subset. The result is an ordinary layout file they can edit after.
- R2.4 A template never invents a channel. A widget is only written for channels that exist.

### R3. Getting live data in without writing binary

- R3.1 `downrange-feed` reads text lines and sends them to the daemon as frames: CSV with a header
  row, or one JSON object per line. Sources: standard input, a file being appended to, a TCP
  server it connects to, a UDP port it listens on, a serial device.
- R3.2 Columns are matched to mission fields by name. Unknown columns are counted and reported
  once, not fatal. A line that doesn't parse is counted, not fatal.
- R3.3 Runs as its own process, so a bad input can't take the daemon down.
- R3.4 Serial has never been tried on hardware. The documentation says so.

### R4. Browser console

- R4.1 `--web` on the daemon serves a console at a loopback address. No install, no build
  step, no files fetched from the internet.
- R4.2 It draws the same layout file as the desktop workstation for these widget kinds: value,
  stat, bar, gauge, light, table, plot, alarms, text. Other kinds show a placeholder that names
  the kind and says it needs the desktop workstation.
- R4.3 Shows data age. A value older than 2 s is marked stale, as on the desktop.
- R4.4 The setup flow from R1 and R2 runs in the browser: choose a file, review the proposal,
  tick templates, open the dashboard.
- R4.5 Read-only. The browser can't send anything to a vehicle. There is nothing to send to.
- R4.6 A slow or closed browser tab can't stall the daemon.

### R5. Safety and honesty

- R5.1 The web server binds loopback only. There is no option to bind anything else until
  authentication exists. Requests whose Host header isn't a loopback name are refused
  (DNS rebinding). Uploads are size-limited.
- R5.2 All earlier constraints stand: no commanding, no cloud dependency, no accounts, no
  performance or compatibility claims without a measurement.
- R5.3 A public hosted demo is a separate decision. It needs either authentication or a
  build that carries only simulated data. Not done in this phase without Joey's say-so.

### R6. Evidence

- R6.1 Unit tests for CSV parsing and inference on hand-made awkward files.
- R6.2 A round trip: export a recording to CSV, import that CSV, and compare channel values.
- R6.3 The web server tested over real sockets: pages, stream, upload, refused Host.
- R6.4 The browser console loaded in headless Chrome at least once, with a screenshot, and
  described as exactly that.

## Out of scope

Replay seek and timeline, recorded events, video recording, commanding, authentication,
remote access, a wasm build of the desktop workstation, XTCE or DBC import.

## Decisions taken while writing this

1. **Browser console is plain HTML and JavaScript, not the desktop UI compiled to wasm.** It
   can be built and tested where this was written, it needs no toolchain from the user, and it
   behaves like a web page. The cost is a second renderer that covers fewer widget kinds.
   Recorded in ADR-019.
2. **Server-sent events, not WebSocket.** Data only flows one way. It needs no new dependency.
3. **Import is rules, not a model.** It has to be repeatable and explainable.
4. **Work happens on branch `phase6-onboarding`.** Nothing is merged or released by this brief.
