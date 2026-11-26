# Downrange 0.3.0-alpha.1

The first release meant for people to download and try, and the first under an open-source
licence. Early preview: expect rough edges, and please say where you hit them.

## Download and open

| Computer | Download | Open |
|---|---|---|
| Windows 10/11, 64-bit | `downrange-v0.3.0-alpha.1-windows-x86_64.zip` | `Start Downrange.exe` |
| Mac, Apple silicon | `downrange-v0.3.0-alpha.1-macos-arm64.zip` | `Downrange.app` |
| Linux x86-64, glibc 2.31+ | `downrange-v0.3.0-alpha.1-linux-x86_64.tar.gz` | `./start-downrange` |

Not signed yet. Windows: "More info", then "Run anyway". macOS: System Settings, Privacy &
Security, "Open Anyway". `README.txt` in each download has the details. Check a download
against `SHA256SUMS-<platform>.txt`.

## New since 0.2.0-alpha.1

- **Start screen.** Recent workspaces, four complete templates (rocket, orbit, test stand,
  loop), a blank workspace, and updates.
- **Templates with live data.** Each template is a full dashboard, with 3-D view, values,
  plots and alarms on one page, and a simulator feeding it.
- **Bring your own data.** Drop a CSV log on the start screen and Downrange proposes a mission
  file and pages from it. Live input from serial, UDP, or lines of CSV, JSON or key=value.
- **Limits you set in the app**, applied while running. Warnings show in a band across the
  top of the screen.
- **Procedures.** A side panel of steps, each able to show a live value, for the next person
  to follow.
- **Replay controls.** Pause, 0.25x to 16x, skip ahead.
- **Layout editing.** Drop widgets on any grid cell. Thicker lines and an outdoor preset for
  bright screens.
- **Browser console.** `downrange web` serves the same thing on this computer only.
- **Updates from inside the app**, only when you press the button.
- **Feedback button**, which opens the issue page in your browser.
- **Open source.** AGPL-3.0, with a commercial licence for organisations that need one. See
  `LICENSING.md`.

## What it is not

- **Not for operating a vehicle.** It has never processed telemetry from a real flight.
- **Not certified** for anything, by anyone.
- **It can't command a vehicle.** There's no uplink.
- **Serial input hasn't been tried with real hardware.**

## Tested how

On Linux the full test suite passes (266 tests), and the packaged Linux build was unpacked
and started from a clean home folder on a virtual display. The macOS build is made on an
M1 Pro with `scripts/package.sh macos`. The Windows build is cross-compiled from Linux and
**hasn't been run on Windows yet**: it links only against DLLs that ship with Windows, and
the starter and the window are built as window programs, but that's all that was checked.
If you're on Windows, a report saying whether it opens at all is the most useful feedback
right now.
