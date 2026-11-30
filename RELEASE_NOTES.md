# Downrange 0.3.0-alpha.2

The second preview. It reads more of what teams already have: rocketry trackers and altimeter
logs, LabJack and Modbus devices, CCSDS space packets and CAN. It also makes the reports a test
needs. Still early: expect rough edges, and please say where you hit them.

## Download and open

| Computer | Download | Open |
|---|---|---|
| Windows 10/11, 64-bit | `downrange-v0.3.0-alpha.2-windows-x86_64.zip` | `Start Downrange.exe` |
| Mac, Apple silicon | `downrange-v0.3.0-alpha.2-macos-arm64.zip` | `Downrange.app` |
| Mac, Intel | `downrange-v0.3.0-alpha.2-macos-x86_64.zip` | `Downrange.app` |
| Linux x86-64, glibc 2.31+ | `downrange-v0.3.0-alpha.2-linux-x86_64.tar.gz` | `./start-downrange` |

Not signed yet. Windows: "More info", then "Run anyway". macOS: System Settings, Privacy &
Security, "Open Anyway". `README.txt` in each download has the details. Check a download
against `SHA256SUMS-<platform>.txt`.

## New since 0.3.0-alpha.1

- **Ground devices.** An APRS tracker through Dire Wolf or a KISS TNC, and an Altus Metrum
  flight computer through a TeleDongle, each with a console that comes with it.
- **Flight computer logs.** AltOS CSV exports and CATS ground station logs open with the right
  names, units and flight states.
- **Static fire report.** The CSV IREC asks for, thrust and pressure plots, total impulse, burn
  time, motor class and a RASP thrust curve, from a recording or a CSV.
- **Test stand records.** Calibration records per sensor, with a warning when one is past due,
  and an as-run record of the procedure. Both go in the report.
- **LabJack and Modbus TCP**, read only.
- **CCSDS space packets** from an XTCE database, PUS services and CUC or CDS time codes
  included. **CAN** from a DBC file, multiplexed messages included, with frames from candump.
- **GPS time.** UTC from a receiver's NMEA, with this computer's offset shown and recorded.
- **Video.** A camera recorded in the same file as the telemetry, shown in step on replay.
- **Recordings in pandas**, one DataFrame per packet.
- **Operate and analyze modes**, hold, T-0 and a planned sequence, a timeline, clocks, and
  procedure steps that tick themselves.
- **Four more templates**: CubeSat ground pass, thermal vacuum test, high-altitude balloon and
  survey drone. The sounding rocket template plays a real flight's log.
- **The console in a browser**, at downrange.site/app/, with the daemon's code in the tab.
- **An Intel Mac build.**

`CHANGELOG.md` has every change, with what each was checked against.

## What it is not

- **Not for operating a vehicle.** It hasn't been used during a real flight or test.
- **Not certified** for anything, by anyone.
- **It can't command a vehicle.** There's no uplink.
- **The new device readers haven't met real hardware**: no real TeleDongle, TNC, LabJack, CAN
  bus, GPS receiver or camera yet. Each was checked against published formats, real log files
  where there are some, and simulated devices.

## Tested how

On Linux the full test suite passes (367 tests). Each platform's release job builds and runs
it again on that platform before packaging. The browser version was built and driven in
headless Chrome. The Windows download is cross-compiled from Linux, and the Intel Mac one from
an Apple silicon Mac. **Neither has been opened by a person on a Windows PC or an Intel Mac
yet.** If you're on either, a report saying whether it opens at all is the most useful feedback
right now.
