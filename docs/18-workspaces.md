# Workspaces, the start screen, live input and updates

Status: on branch `phase8-app`, not in a release. Covered by tests. The start screen has been
drawn headless and seen in one screenshot. Nobody has clicked through it by hand yet.

## The start screen

Run `downrange` with nothing after it.

- **Pick up where you left off.** The workspaces you opened lately, newest first. Click the
  name to open one: it replays its recording if it has one, otherwise it listens. "Go live"
  listens even when there is a recording. "Edit layout" opens with the editor on. "forget"
  takes it off the list and leaves the folder alone.
- **Start from a template.** Thirteen complete consoles, each shown as a picture. Click one to see it
  large, then open it. See below.
- **Design a new one.** Name it and you get a small mission file and the layout editor.
- **Drop things on the window.** A workspace folder opens. A CSV is imported
  ([16-first-run.md](16-first-run.md)) and then opens.
- **Updates.** A button. See the end of this page.

Close the console and the start screen comes back.

The list of recent workspaces is one file, `recent.toml`, in Downrange's settings folder
(`~/Library/Application Support/downrange` on macOS, `~/.config/downrange` on Linux,
`%APPDATA%\downrange` on Windows). It holds folder paths and names. It is never sent anywhere.

## What a workspace is

A folder.

```
my-stand/
  mission.toml      what arrives and what each number means        (needed)
  layout.toml       your pages                                     (made for you if missing)
  workspace.toml    its name and how live data gets in             (optional)
  system.toml       components, checks and requirements            (optional)
  data.mcap         a recording to replay                          (optional)
  live-*.mcap       what was recorded each time you went live
```

`downrange open my-stand` opens it. `downrange new --template stand` or `downrange new --name "My stand"`
makes one. `downrange new --list` lists the templates. New ones go in
`Documents/Downrange Workspaces` unless you say `--in <folder>`.

## The templates

| Template | Data | Page 1 shows |
|---|---|---|
| Sounding rocket | A real flight's log, real time | The flight computer's state; a map of the range; the flight sequence; height, vertical speed, acceleration and igniter voltage plots; a simulated attitude view; a 3-D trajectory; limits |
| Engine test stand | Simulated, real time | Sequence state; the P&ID with live values; the hot-fire sequence; thrust, tank, chamber pressure, level and temperature plots; limits |
| CubeSat ground pass | Simulated, 10 times fast | The receiver's state; a sky plot; the pass from AOS to LOS; signal, elevation, range, Doppler and battery plots; the beacon and station tables; limits |
| Thermal vacuum test | Simulated, 10 times fast | The test phase; chamber pressure on a log scale; the test profile; shroud and unit temperatures; a dwell clock; battery temperature and supply current; a chamber schematic; limits |
| High-altitude balloon | Simulated, 10 times fast | Flight state; a map; the flight plan to burst and landing; altitude, vertical speed, temperature, air pressure and radio plots; a 3-D flight path; limits |
| Survey drone | Simulated, real time | Flight mode; a map of the survey; the mission; an attitude indicator; height, battery, current and RC signal plots; limits |
| Satellite | Simulated, 60 times fast | Power mode, eclipse, altitude, speed, battery, pointing error; a 3-D globe with the orbit; a 3-D attitude view; power plots; ground track; limits |
| Pump loop | Simulated, real time | State, speed, flow, pressure, current, level; the system diagram with each part's data state; flow and pressure plots; limits |
| Formula SAE | Simulated, real time | Session state; lap times; the engine table; the lap on a map; the session from pits to parked; speed, engine speed, throttle, brake pressure, lateral g, coolant and oil plots; limits |
| Formula SAE Electric | Simulated, real time | Vehicle state; the shutdown circuit and safety devices; the accumulator table; the lap on a map; endurance with a driver change; power at the energy meter, state of charge, cell temperature and voltage, inverter and motor temperature; limits |
| Baja SAE | Simulated, 4 times fast | Race state; lap times; the drivetrain table; the loop on a map; endurance with a refuelling stop; speed, engine speed, CVT ratio, belt temperature, fuel and suspension plots; limits |
| Solar car | Simulated, 60 times fast | What the car is doing; speed and charge; power; charge against the plan; the race day; array, motor and net power, speed against target, the sun; the route; limits |
| CanSat Competition | Simulated, real time | One page only, light, with large text: flight software state; the telemetry and GPS tables; altitude, acceleration, battery voltage and rotation rate plots; the flight; a map; limits |

All of them have clocks. All but the satellite and the pump loop also have a planned sequence
and a procedure that ticks itself ([20-operations-time.md](20-operations-time.md)). Maps show
satellite imagery from a pack each template ships (`imagery.pmtiles`, copied into the
workspace); `scripts/build-template-imagery.sh` rebuilds the packs.

Page 1 is three columns: state, a dense status table and two trends on the left; the big view
in the middle; alarms, one more trend and raw telemetry on the right. It needs a window about
1,100 points wide; narrower, it reflows.

Pages 2 and 3 of each are plots by subsystem and every channel in tables. The CanSat template
is the exception: its competition's ground station rules ask for one page with no tabs, so it
has one.

The five competition templates (Formula SAE, Formula SAE Electric, Baja SAE, solar car and
CanSat) have the channels those teams log and the limits their rules set, where the rules set
one. Check the limits against this year's rules and your own parts. The cars and flights are
simulated; the ground is real. The Formula SAE cars lap Blue Max Kart Club in Davis,
California (666 m), the Baja car a lap of the motocross lanes at Budds Creek, Maryland
(1,291 m), and the solar car drives US-24 and I-70 west from Topeka. Each course was traced
from public-domain USGS imagery or Natural Earth roads; how is written at the top of its file
in `apps/downrange-gen/src/courses`. The CanSat template follows the 2026 mission guide's telemetry packet;
the guide changes every year.

Each template carries `simulator = "..."` in its `workspace.toml`, so it moves as soon as you
open it. Delete that line when you connect your own data.

## Setting conditions: limits

Press "limits" in the tab row. Each channel has four boxes: alarm below, warn below, warn
above, alarm above. Leave a box empty for no limit on that side. "save limits" writes
`limits.toml` in the workspace.

Limits are checked by the daemon, not the window. The daemon looks at `limits.toml` every
0.4 s and applies a change while it runs. No need to reopen. A channel that was in alarm
under an old limit and has no limit now is cleared, and that shows in the alarm log. If the
file has a mistake in it, the daemon keeps the limits it had and writes `limits_not_reloaded`
to its log.

When any channel is out of limits, a band runs across the top of the window: amber for a
warning, red for an alarm, naming the channel and its value. It can't be scrolled away, and it
goes when the value comes back.

Limits here are bands on one channel. For conditions across channels, write a derived channel
in the mission file (`expr = "tank_p - chamber_p"`) and put a limit on that. For conditions
against a model of the system, see [15-model-based-monitoring.md](15-model-based-monitoring.md).

One thing to know: a recording carries its mission file, not `limits.toml`. Replaying an old
recording uses whatever `limits.toml` is in the folder now.

## Replaying: pause, speed, skip

When a workspace opens on its recording, the tab row has "Pause", four speeds (0.25x, 1x,
4x, 16x) and "+10 s" / "+60 s". `downrange replay <file>` has them too.

Skipping decodes the frames in between without waiting, so limits, events and estimates
come out the same as if you had watched them.

There is no going back. The daemon reads a recording forward only. To see an earlier moment
again, open the workspace again. A real seek bar needs the daemon to restart its state at a
chosen time, and that isn't built.

The plots keep their own history, so pausing the replay and scrolling a plot back works.

## Moving widgets

In edit mode, drag a widget by its bar and drop it on any grid cell. An outline shows where
it will land. It stays in that cell: `at = [column, row]` in `layout.toml`. Widgets you
haven't placed flow into the free cells around it. Rows can be left empty on purpose.

If a dropped widget lands on another placed one, the one you just dropped keeps the cell and
the other moves down. Widgets snap to the grid; there's no pixel placement and no overlap.

In a window too narrow for all the page's columns, placement is ignored and everything
flows, as before.

## Procedures

Press "procedure" in the tab row for a side panel of steps.

- Type a step and press Enter. End it with `@ channel.name` to show that channel's value under
  the step: `Tanks pressurised @ prop.lox_tank_p`.
- Tick a step and it is stamped with the vehicle time.
- "reset" unticks everything for the next run.
- Turn on Layout, Edit this page to reword, reorder or remove steps.
- Layout, Save layout keeps the list in the layout file, so whoever runs it next gets the same steps.

### The as-run record

Type your name in "Operator" at the top of the panel. From then on the console writes what happens to the procedure into the workspace's `as-run` folder, one file per session, a line per event as it happens. Each line is one of:
- a tick or untick, with who, the mission time, and the value of the step's channel at that moment
- a step that ticked itself
- a reset
- a note typed in "a note for the record"
- a change saved in the limits window, with each old and new value

A crash loses nothing already written.

`downranged as-run as-run/20261129-214622.jsonl` turns a file into a page: every step and where it ended up (done, ticked itself, unticked, or not done), then the whole log in order. `downranged report data.mcap --out report.html --as-run as-run/20261129-214622.jsonl` puts the same thing in the flight report.

The name is whatever was typed: there are no accounts, so it says who was at the console, not who signed in. In the browser version the record stays in the tab and isn't saved yet. A console started without a workspace says so in the panel and keeps it in memory only.

## Reading it outdoors or across a room

View settings (More, or V) has three presets: outdoors (light background, larger text, thick plot lines), wall
screen, and desk. "Line thickness" and "Text size" under them set each part by hand, and
Layout, Save layout keeps them.

## Connecting your own data

Two things are yours to define, and neither needs a rebuild.

**What the numbers mean** is the mission file: packets, field types, byte order, bit fields,
scale and offset, polynomial and lookup-table calibration, named states, limits, derived
channels. [11-mission-file.md](11-mission-file.md).

**How they arrive** is the `[input]` table in `workspace.toml`, for senders that print text:

```toml
downrange_workspace = 1
name = "My stand"

[input]
source = "serial"                 # serial, tcp, udp or file
address = "/dev/tty.usbmodem101"  # device, host:port, listen address, or file path
baud = 115200
format = "kv"                     # csv, json, or kv for name=value pairs
time = "ms:ms"                    # <name>:<unit>. Leave out to stamp lines on arrival

[input.map]                       # a name in your text, and the field it is
"PT1" = "tm.pt_ox"
"TC-3" = "tm.tc_chamber"
```

`downrange open my-stand --live` then starts the daemon, starts `downrange-feed` with those settings,
records to `live-<time>.mcap`, and opens the console.

| Format | A line looks like |
|---|---|
| `csv` | `120,310.2,FIRE` after a header line `t,pc,state` (or give `columns = [...]`) |
| `json` | `{"t": 120, "pc": 310.2, "state": "FIRE"}` |
| `kv` | `t=120 pc=310.2 state=FIRE` (spaces, commas or semicolons between; `:` works for `=`) |

A mapping to a field the mission doesn't have stops at start and names the field. A line that
can't be read is counted and skipped. Counts print every 5 seconds.

For a DAQ or PLC that speaks Modbus TCP, such as a LabJack T7 over Ethernet or WiFi, `source = "modbus"` polls it:

```toml
[input]
source = "modbus"
address = "192.168.1.50"          # port 502 unless you give one
poll_hz = 100
[input.map]
"AIN0" = "stand.pc"               # a LabJack analog input: FLOAT32 at address 2n
"AIN1" = "stand.thrust"
"ir10:i16" = "stand.status"       # input register 10; "hr10" or "10" is a holding register
```

Downrange only reads: it sends function 3 and 4 requests and nothing that writes. Registers next to each other go in one request. A register the device refuses (an exception) is counted and named in the feed's output, and the rest still arrive. If the connection drops, the feed reconnects every second. 32-bit values are read most significant word first, as Modbus and LabJack do; `word_order = "swapped"` reads devices that send the low word first.

This is command-response polling, so the rate it can keep up is set by the round trip to the device. The feed counts polls that ran late, so you can see when you've asked for more than it gets. LabJack's stream mode, for kilohertz rates, isn't supported yet. Checked against a request and reply LabJack published, and against a simulated device; not yet against a real T7.

For a ground device that has its own format, `device = "aprs"` or `device = "altos"` in `[input]` reads that format instead of text, and `callsign` follows one sender. "Connect a device" on the start screen writes these for you. `docs/22-ground-devices.md` has the devices.

If your sender packs binary itself, leave `[input]` out and send frames to the mission's UDP
port. `examples/publish` is 30 lines of Python that does it.

What is still fixed: binary telemetry must be in Downrange's frame format or the mission's raw
framing. A custom binary protocol needs a small sender-side adapter. Serial input has not
been tried on hardware.

## Updates

On the start screen press "Check for updates", or run `downrange update`.

```
downrange update            is there a newer release for this computer?
downrange update install    download, verify, replace
downrange update rollback   put the old version back
```

What happens on install:

1. The release list is fetched from GitHub with your system's `curl`.
2. The archive for your platform and its checksum file are downloaded.
3. The archive's SHA-256 must match the checksum file.
4. The new `downranged` is run with `--version` and must report the release's version.
5. The programs next to `downrange-update` are moved to `.downrange-previous` and the new ones are
   put in their place.

If step 3 or 4 fails, nothing is changed.

What you should know:

- **It only runs when you ask.** No background check. Nothing is sent but the requests for the
  list and the files. No other Downrange program can reach a network.
- **The checksum is not a signature.** It comes from the same place as the archive. It catches
  a broken download. It does not prove who published the release. Signed releases are not
  done yet.
- **The repository is private today.** A private repository's releases can't be fetched
  without a login, so the check will report that it could not fetch the list until the
  releases are public.
- **Releases exist for** macOS on Apple silicon, Linux x86-64 and Windows x86-64. On anything
  else the updater says so.
- **Stop Downrange before installing.** Close the console first.
- **Tested** against a release kept on disk: find, verify, install, refuse a bad checksum,
  refuse a release that lies about its version, roll back. Not yet tested against GitHub, on
  macOS or on Windows.
