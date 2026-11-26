# Downrange Phase VIII brief: the app people open

Written 2026-11-24 from Joey's request. The web version is parked. This phase is the desktop
app.

> For each demo, a template that shows 3-D, data and graphs in one complete dashboard.
> Research what operators and decision makers need to see. When they first open the app they
> should be able to bring up their workflow, design a new one, see templates, or click an
> existing one. They must be able to connect real-time data, and parsing, telemetry
> definitions, receiving and display must be customizable. Deliver updates through the app.

## Requirements

### R1. Research before layout
- R1.1 Read primary or near-primary sources on what console displays are for. Write down what
  was read, what was not, and what each template takes from it.
- R1.2 Cover two readers: the operator who watches a system, and the person who decides go or
  no-go from many operators' reports.
- R1.3 No claim that Downrange complies with any of these standards.

### R2. Complete dashboards
- R2.1 One template per built-in scenario: sounding rocket, satellite, engine test stand, pump
  loop.
- R2.2 Page 1 of each is the whole picture on one screen: current state, the headline numbers,
  a spatial view (3-D trajectory, globe, attitude, P&ID or system diagram), trends, limit
  lamps and the alarm list. Later pages are detail.
- R2.3 A template names only channels its mission has. A test checks this with the
  workstation's own parser.
- R2.4 Templates are built into the program. No repository checkout, no network.
- R2.5 Using a template copies it to a new folder the user owns. Nothing is written over.

### R3. Start screen
- R3.1 Opening Downrange with nothing running shows: workspaces opened lately, the templates, a
  way to start a blank one in edit mode, and updates.
- R3.2 One click on a recent workspace opens it the way it was last useful: replay if it has
  a recording, otherwise live.
- R3.3 A workspace that has moved or broken stays on the list with the reason, and can be
  taken off the list. The folder is never deleted.
- R3.4 Dropping a workspace folder opens it. Dropping a CSV imports it.
- R3.5 Closing the console comes back to the start screen.
- R3.6 The recent list holds paths and names only, in one local file.

### R4. Live data without recompiling anything
- R4.1 A workspace says how its data arrives, in `workspace.toml`: serial, TCP, UDP or a
  growing file; CSV, JSON or name=value lines; which column is time; names to rename.
- R4.2 `downrange open --live` starts the right reader from that file.
- R4.3 A renamed input that points at a field the mission doesn't have fails at start, with
  the name.
- R4.4 Binary telemetry stays as it is: the mission file describes packets, calibration,
  bit fields and byte order.
- R4.5 Say what is still fixed: one frame format on the wire, no custom binary parsers
  without a plug-in.

### R5. Updates from inside the app
- R5.1 Only when the user asks. No background check, no schedule, nothing sent but the
  requests for the list and the files.
- R5.2 Before anything is replaced: the archive's SHA-256 matches the published checksum, and
  the new daemon runs and reports the promised version.
- R5.3 The old programs are kept. One command puts them back.
- R5.4 A failed or refused update changes nothing.
- R5.5 Downrange gains no HTTP or TLS code of its own. Every other program stays unable to reach
  a network, and the air-gap test still passes.
- R5.6 Say plainly what the checksum does not prove. Signed releases are the next step.

### R6. Evidence
Unit tests for each part, an end-to-end updater test against a release on disk, a headless
draw of the start screen, and screenshots labelled as screenshots.

## Not in this phase
Signed releases. A file-picker dialog. Editing `workspace.toml` in a window. Custom binary
parsers. Replay seek on the desktop. Anything in the browser.
