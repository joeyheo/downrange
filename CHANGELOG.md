# Changelog

Versions before 1.0 may change the mission file, the recording layout and the client stream. Each such change is listed here.

## Unreleased

### Added
- Several logs of one flight in one workspace: `downranged import a.csv b.csv ...`, or drop the files on the start screen together. Each file is its own packet, and the rows go into one recording lined up by the files' own time columns.
- Featherweight Blue Raven logs: the low-rate and high-rate CSV files open with names, units (ft, ft/s, degF, atm, g, deg/s) and the flight flags as states. AltOS exports of received telemetry (with rssi and lqi) open as AltOS exports do. "feet" is read as ft.
- A "Flight review" page, added first when an import has a flight computer Downrange knows: every device's altitude, speed and acceleration on shared plots in one unit over the whole flight, a table of readings, the flight state, the pyro channels and the GPS track.
- Parts on the attitude view that move with their channels: fins and canards on servos, airbrakes, fairing halves, a parachute, a camera, or any shape or STL/OBJ file of your own, repeated round the long axis, each lit and listed ON when its `active` rule holds. Arrows for velocity, acceleration or a force, in world or body axes. Built or changed in the widget window from presets. `model = "none"` makes the parts the whole vehicle, and `angles = [roll, pitch, yaw]` turns it when there's no quaternion. An import proposes the parts from column names such as `servo1` and `airbrake`. `examples/active-rocket` is a made-up flight using them.
- The importer reads a team's own logs with less to fix by hand: camelCase headers (`gpsLat`), Excel's `sep=,` line and a one-line footer, units guessed from the values when the header has none (marked low confidence), and a column of tagged numbers (`G8.4`, `A3.1`) split into one channel per tag.
- GPS rows at 0, 0 and fixes more than 100 km from the rest are left empty on import, with a note.
- An attitude estimated from three accelerometers and three gyros when a log has no quaternion, shown in the 3-D attitude view as an estimate. The Blue Raven's own quaternion is now used as the attitude, turned so the rocket's long axis is the model's nose.
- An imported log with an altitude column and no zero of its own gets T-0 at liftoff, and its plots show the flight instead of the last two minutes.
- `units` under `[ui]`, and Settings, Units: show every channel in metric or imperial, or as recorded. Limits convert with the value. Imports that mix the two set it.
- Analysis mode reads values anywhere: values, gauges, tables and plot readings show the moment under the pointer, the pointer line says when it is, and a click keeps it there (Esc lets go).
- Plots draw channels in different units of one quantity in one unit, the widget's `unit` or the first channel's. A table's `unit` can list units, one per kind of row. Two series that would read the same name get their packet's name in front.
- An imported log whose time starts before zero and runs past it gets T-0 at its zero, so plots read T+ as the log does.
- "Read it all now" in the File menu reads the rest of a replay at once.
- Five templates for student competition teams, each with its own simulator, on the start screen, in `downrange new --template` and in the browser version:
  - Formula SAE (`fsae`): a 600 cc car on a made-up lap, with ECU and chassis channels, lap times, and a check for low oil pressure at speed.
  - Formula SAE Electric (`fsae-ev`): endurance with a driver change, power at the energy meter against 80 kW, the shutdown circuit and its devices, cell temperatures against 60 C, and the accelerator pedal sensors' disagreement.
  - Baja SAE (`baja`): endurance on a dirt loop, engine speed against the CH440's 3,800 rpm governor, the CVT's ratio and belt temperature, suspension travel and a refuelling stop. Runs 4 times faster than real time.
  - Solar car (`solar`): a race day from the chase car, with the battery's charge against the strategy's plan. Runs 60 times faster than real time.
  - CanSat Competition (`cansat`): a ground station laid out the way the 2026 mission guide asks, on one light page with large text, reading the guide's 25-field telemetry packet and counting packets received and lost on the ground. It doesn't send the guide's commands.

  The limits are the ones the rules set, where they set one; the laps, routes and flights are made up. `scripts/fetch-template-tiles.sh` fetches map imagery for four of them.
- `examples/competitions`: a simulated CanSat flight in the 2026 guide's CSV format, and a made-up ECU's DBC file with 10 seconds of `candump -L` frames, each played through `downrange-feed`.
- `samples(x)` in derived channels: how many samples of x have arrived. `count(x > 0)` counts the times a condition turns true, which isn't the same.
- Text input (`downrange-feed` and workspace input) reads a time of day, hh:mm:ss or hh:mm:ss.sss, as seconds since midnight.
- The website runs the real console. Every template screenshot on the home and use-cases pages has "Run it here": the browser version starts in its place with its simulator, laid out as in the screenshot and opened partway into the run. One runs at a time, and it stops when it scrolls away or its tab is hidden. On a phone the button opens it in its own tab.
- `app/?embed#template-<id>` for showing a template inside another page, and `&start=<seconds>` to open partway into the run. The data before that plays through in about four seconds, so the sequence, the procedure and the limits still see all of it.
- A "CAN bus" way in on the home page, and a race car and a CanSat in the drawing at the top.
- `label` and `decimals` on mission fields and derived channels. `label` is the name the console shows ("Manifold pressure" for `map`). `decimals` sets the places a value is shown to. Integer fields without one get the places their scale resolves, so a u16 with `scale = 0.01` reads "12.34" and a counter reads "179". The demo missions set both where the field name or the default read badly.
- A `laps` widget for Formula SAE and Baja teams. A list of laps with lap and sector times, fastest in purple, and lap A against lap B by distance round the lap: the time gained or lost at each point, then speed, throttle, brake and any other channels for both laps, with the lowest speed through each corner marked for both. Crossings are timed by the car's own lap timer when it sends one. The `fsae`, `fsae-ev` and `baja` templates have a new Laps page.
- The impact point, `impact = true` on a map or trajectory: where the vehicle would come down from its last fix, under the vacuum model (no thrust, no air) or, under a parachute, its present sink rate and drift. It says which model it used, shows how the prediction moved, and says why when there isn't one. The `rocket` template has a new Recovery page with it.
- Maps take `color_by` (a channel painted along the path, with a legend), `heading` (the vehicle drawn as an arrow), and `lap`, `lap_timer` and `sectors` (the start/finish line, sector starts, and earlier laps faded). Trajectories take `channel` (state changes marked on the path), `side = true` (height against distance from the pad) and `quat` (the vehicle's axes).
- A run log, `kind = "log"`, in the console and in the browser dashboard: every alarm and return to limits, each sequence step, procedure ticks and notes, and link trouble (frames that failed CRC or decoding or never arrived, and silences), timestamped, newest at the bottom, with filters and a copy button. It replaces the alarm list on the engine test stand's first page, and imported projects get one on their Alarms page.
- `menu = "<name>"` on a page puts it in a drop-down on the tab row with the other pages that name it. The templates put subsystem pages and All channels under "Channels", and imported projects do the same with Fluids, Power, Alarms and All channels.
- The engine test stand is a training run: each hot-fire after the first trips a different limit, in turn (a hard start past chamber-pressure alarm, a hot nozzle past warn, tank pressure creep past warn), and its mission file says which and why. Its limits now use `persist` and `hysteresis` too.
- The browser importer's made-up hot-fire sample comes with its limits ticked, and three set so they trip during the burn, with `persist` and `hysteresis` so they don't flicker. Imported limits can carry `persist` and `hysteresis`.
- A playback bar along the bottom of the console. Pause, then play back at 0.25x to 16x, or click or drag to any moment kept in memory; LIVE follows live data again. Every page follows it: plots, values, maps, lap charts, the sky plot, the sequence and the clocks. Ticks on the bar mark T-0, each sequence step and each limit crossed, and clicking one goes to it. Held, the arrow keys step a second (ten with Shift). It moves the display only: telemetry keeps arriving and being recorded, and the limit band stays live.
- Orbits on the globe and ground track: `predict = true` works the orbit out from the last fixes (perigee, apogee, inclination, period, revolutions a day, inertial speed) and draws the next revolution dashed, two-body with no drag or J2, and says so. `footprint_el` outlines the ground that sees the spacecraft above that elevation. The globe turns to keep the spacecraft facing you while operating. The `orbit` template uses both.
- The sky plot marks where the newest pass rose and set and its highest point, and lists their times, azimuths and the time in view. Earlier passes are drawn faint.
- Corners are numbered T1, T2 and so on, on the lap chart and on the map alike, from the reference lap. The lap list shows each lap's gap to the best when there is room.
- Status rolled up the way control rooms do it. Every page tab carries a dot in amber or red when a channel on that page is out of limits, and a drop-down shows the worst of its pages. A `status` widget gives one tile per page, grey and quiet while in limits, out-of-limits pages first with the channels named; clicking a tile opens the page. The Formula SAE template has an Overview page with it.
- Click any value, gauge, lamp, stat, bar or table row for that channel's detail: its reading and level, when the last sample came, its limits, low, high and mean over the last ten minutes kept, a plot of them with the limit lines, and its last limit changes.
- Alarms stay on the band until acknowledged, even after the channel is back in limits, and need acknowledging again if they get worse, as ISA-18.2 and the COSMOS Limits Monitor have it. "Shelve 15 min" hides one for a quarter of an hour. Both are written to the as-run record and the run log.
- `docs/23-design.md` adds what SpaceX ("quiet-dark"), Blue Origin, Rocket Lab, COSMOS, ESA and NASA's flight control rooms show about their consoles, and the overview, detail and alarm rules that came from it.
- Stale data is marked: a widget whose channels have all stopped while others carry on gets a dashed edge and "no data for 16 s", and a table row that stopped is greyed with the same words. A channel counts as stopped after three of its usual gaps, never before 2 s.
- A go/no-go poll ("poll" in the tab row): each page is a station, shown with what the console sees on it, with GO and NO GO for the station to give. It adds them up and writes every answer to the as-run record.
- Wall display (More, or W): the page alone, a third larger, with clocks and the alarm band, for a screen the room reads. W or Esc leaves.
- "snapshot" in the procedure panel saves a picture of the window beside the as-run record and lists it in the record.
- Map imagery library, for maps with no network: More, Map imagery... lists the imagery on this computer, adds a PMTiles pack or a `z/x/y` tile folder you have (QGIS, gdal2tiles, `pmtiles convert` from MBTiles), and downloads an area (USGS, Sentinel-2 cloudless, or your own tile server) with a count and size before it starts and a progress bar while it runs. A map with no `tiles` uses whatever in the library covers its area. See "Map imagery" in docs/12-dashboards.md.
- `downrange-tiles`, a separate program, does the downloading: areas, boxes or a corridor along a route (`--along`), into one PMTiles pack; also `pack`, `info` and `sources`. It is the only part of Downrange with an HTTP client: `deny.toml` allows `ureq` (and `rustls` under it) for this program alone, and a check that added `ureq` to the daemon was refused. It refuses OpenStreetMap's tile servers, whose policy forbids bulk downloads.
- `crates/downrange-maps`: tile maths, a PMTiles v3 reader and writer (gzip directories, leaf directories past 16 KiB, identical tiles stored once) and tile folders, with no network. Tile ids match the specification's reference values.
- Template imagery ships as one compact pack per template (`templates/<id>/imagery.pmtiles`): WebP at quality 70, 2.6 MB for all seven map templates where the loose JPEG folders were about 6 MB. `scripts/build-template-imagery.sh` rebuilds them; `scripts/fetch-template-tiles.sh` now runs it. The console decodes WebP tiles.
- The demos drive real places, traced from public-domain sources (`apps/downrange-gen/src/courses`, each file says how). Formula SAE and Formula SAE Electric: the Blue Max Kart Club circuit in Davis, California, where the UC Davis team tests, 666 m traced from USGS imagery (every point within 4.2 m of asphalt). Baja SAE: a 1,291 m lap of the motocross lanes at Budds Creek, Maryland, home of Baja SAE Maryland. Solar car: US-24 west from Topeka to Colby, then I-70 into Colorado, 663 km, from Natural Earth's roads. The site clocks follow (Pacific for Davis, Eastern for Budds Creek).
- The globe and world-scale maps show the Earth as a picture: Natural Earth II, public domain, 2048 x 1024, built in, dimmed on the dark theme so data stays brightest. The coastline outline is drawn only where the picture isn't.
- The browser version shows map imagery: a template's tiles are fetched from beside the page as the map needs them, and `scripts/build-site.sh` copies them there.
- `scripts/fetch-template-tiles.sh` also fetches tiles for the solar car's 640 km route across Kansas (about 60 coarse tiles), and the solar template's map uses them.
- The survey drone moves from over the Davis airport ramp to a field west of town, and the CanSat pad from Monterey's main street to a pasture north-east of it, so both sit sensibly on the imagery.
- `priority` on a widget (1 to 3) and `scroll` under `[ui]` ("Let pages scroll" in Settings). See "Changed" for what they do.

### Changed
- The README, the website and the start screen lead with using Downrange as the ground station for a live test or flight: describe the packets, say where they come from, go live. The README has the steps and a table of every way in with how far each has been tried. CSV import comes after, for logs from earlier tests. The README's top image is the sounding rocket under the drogue, and its other screenshots are retaken.
- The console has a new look, worked out from the guidance for operator displays rather than web dashboards, and written down in [docs/23-design.md](docs/23-design.md) with its sources:
  - Grey surfaces (charcoal on the dark theme, mid grey on the light) instead of near-black, as ISA-101 and the ASM Consortium's high-performance HMI guidance ask. Normal states are drawn without colour: the in-limits part of a gauge is grey, "all channels in range" is plain text, and LIVE is an outline with a small lit dot.
  - Red and amber mean a limit and nothing else. Plot series no longer use orange, green or yellow, and the colour painted along a lap goes violet to blue to near white instead of blue to yellow to red.
  - B612, the typeface Airbus had designed for cockpit screens, for all text and figures, with B612 Bold for titles and large readouts. Its digits are one width, so numbers line up without the gaps a monospaced "." or ":" leaves. IBM Plex Mono is no longer built into the app (the website still uses it).
  - Widget titles are in bold sentence case instead of small grey capitals.
  - Buttons and menus are quiet outlines; the open tab is an accent outline with a faint tint instead of a block of colour.
  - The limits panel, alarm history and run log line up by measured columns instead of padding with spaces, and cut long lines to the panel's width.
- The browser version draws with WebGL 2 through glow instead of wgpu, which also compiled WGSL shaders in the page. The download is 6.8 MB instead of 9.4 MB, 2.9 MB instead of 4.0 MB compressed. In headless Chrome with software rendering, the Formula SAE console kept the page's main thread busy 32% of the time instead of 65%, and drew 47 frames a second instead of 27. Not measured on a real GPU.
- egui's own fonts (Ubuntu Light and Hack, 670 KB) are no longer built in. Inter is the fallback for every family, and a test checks it has every character the app writes. Hangul still comes from the computer's fonts.
- The website and README describe everything Downrange is for, not only rockets, satellites and test stands. The templates are one section, in two groups.
- The console reads less like a debugger. Numbers show the places the channel has, not a fixed three decimals, and exactly zero shows as "0". Field names are tidied for display when there's no `label` ("Oil temp", "Cell V min", "Travel RR"), state names lose their underscores ("DRIVER CHANGE"), and units are typeset (°C, m/s², kΩ, N·s, µs).
- Plots show the newest reading in the header, in the series' colour, instead of a badge on the trace. Limits are shaded bands with thin lines and labels that skip each other when they would overlap. Only the value axis has grid lines.
- The gauge's reading sits under the dial with its unit beside it, and the scale ends use the places the span needs. A state value shows only the state name.
- Timeline steps are dim unless active (accent) or on hold (amber). Labels and slip notes are measured and left out when they would overlap. The header's "next" text shortens or drops before it collides with the step name.
- The limits panel says how far each channel is from its nearest limit in its own unit ("0.695 V to warn below 7.2") instead of a percentage, and alarm times read as T+hh:mm:ss when the run has a T-0, otherwise vehicle seconds.
- A map with no imagery shows one dim line on fetching it instead of an amber overlay. Clock tiles shrink the value to fit, the 3-D path's readout wraps in a narrow panel, and system diagram readouts use the tidied names.
- The template screenshots in the docs, the README and the start screen are new.
- Maps without imagery draw a plain grid in metres and say so, instead of a coastline map that has no coastline at a track's scale. Analysing, maps pan, zoom and answer the pointer, and the moment under the pointer is shared between maps, lap charts, the trajectory side view and plots.
- The trajectory measures from the pad and marks apogee, and is coloured brighter on the way up than on the way down.
- Channel lists and plot titles on the Plots page show typeset units.
- The tab row is shorter. "operate" and "analyze" sit together, then "procedure" and "limits"; edit, pop out and save layout are in a "Layout" menu; view settings, clocks and feedback are under "More". While editing, a "Done editing" button stays in view. The hold button is gone: the playback bar has it. A replay file's speed, pause and skip are in one "File" menu.
- The globe draws the Earth as a shaded disc under its coastlines, so the far side of a track reads as behind it.
- The lap chart puts each strip's name and range in a line above its trace, where they no longer sit on the data.
- The racing simulators' speed plan joined up wrongly at the start line: it was worked out over two laps and the second kept, so nothing braked at the end of the lap for a corner just after the line. The old made-up courses started on a long straight and hid it; on Blue Max the car reached a corner 16 m after the line at 25 m/s where 17 was the limit (3.4 g). The plan now covers three laps and keeps the middle one, and the driver brakes at the 1.5 g the plans assume.
- A page too big for its window no longer shrinks every widget until its words collide, and no longer scrolls. Each kind of widget has a smallest readable height (52 points for a value, 100 for a plot, 120 for a map). When the window can't give every widget that, the least important are left out, `priority = 3` first, and the rest grow into the room. A line under the page names what was left out; a click opens one in its own window. In edit mode the page says what won't fit at the current size, outlines it, and won't take another widget until something goes. Scrolling is back only with `scroll = true`.
- A narrow window that reflows a page to fewer columns no longer leaves holes: widgets beside an empty cell grow into it.
- The procedure panel opens on its own only while steps are left and the window is at least 1400 points wide. Otherwise the next step sits on one line under the page, with its channel's value and "done"; "all steps" opens the list. The reasons are in [docs/20-operations-time.md](docs/20-operations-time.md).
- Labels on schematics, the sky plot and gauges are placed where they don't cover each other or a symbol, and left out when there's nowhere clear. Plots keep their reading in a small window and drop the header only when tiny. Table names are cut with an ellipsis instead of running into the value. The orbit readouts shorten on a small globe. The alarm band is one line, with "N more" to open it.
- The demo FSAE, FSAE Electric and Baja missions label the lap counter "Laps completed". It counts crossings of the line, so it read one less than the lap the lap chart called running.

### Fixed

- A finished replay said "NO TELEMETRY FOR 9.8 s" in red. It now says nothing new has come from the file for that long.
- The edit-mode "Taller" button stopped at 12 rows, like the layout did.
- A map's "fix ... old" was measured from the newest data, not from the moment the display shows.
- A suggested limit from the importer could sit inside the file's own range, because it was rounded to three significant figures: a battery between 12.25 and 12.43 V got a warn line at 12.4 V and flickered all through the sample. Suggestions are now rounded outwards on a step a twentieth of the span.
- A planned sequence no longer stops when a state it waits for lasts a single packet and is missed, at 1 Hz or when that packet is lost. When a later step's event happens first, the steps before it that wait on events are marked as passed at that moment. Steps that go by time are never jumped over.
- The same sequence also stalled when data came in faster than the screen was drawn, as when the website's console catches up to its start time: the look that started one step could be the last before a later event. A later condition that is false in the sample that starts a step now counts as seen false.
- `downrange new --help` prints the usage instead of making a workspace called "workspace".
- A widget could only be 12 rows tall, though four templates lay out maps 15 or 16 rows tall on pages with short rows. The rocket's Recovery map stopped three quarters of the way down with empty space under it. Rows now go to 64, in the layout and in the edit-mode controls.
- Range-ring labels on a map move to another side of the ring instead of being cut off at the map's edge, and the side view's event labels (LANDED) sit left of their point near the right edge.
- The test stand's "LOX line chilled" step ticked itself when the Chill step started, with the line still at 15 C. It now ticks when the line reads -150 C or colder.

## 0.3.0-alpha.2

### Changed
- Renamed from VECTRA to Downrange, because Vectra AI already uses that name for software. The programs are now `downrange`, `downranged`, `downrange-ui`, `downrange-gen`, `downrange-feed`, `downrange-update` and `downrange-app`; the crates, the environment variables (`DOWNRANGE_*`) and the version keys at the top of each file (`downrange_schema`, `downrange_layout`, `downrange_workspace`, `downrange_system`) follow. Files with the old `vectra_*` keys still load.
- One set of fonts in the app and on the website: Inter for text, IBM Plex Mono for numbers and code, Funnel Display for the name. All three under the SIL Open Font License, built in.
- The website is redesigned around a pixel drawing of a launch range at dawn, which fills the top of the home page behind the text: a rocket lifts off every 26 seconds, an engine fires on a test stand, a survey drone works the range and a dish follows the satellites. A card beside it reads the rocket like telemetry, and the strip at the bottom counts down to the next launch. It says how to connect real data: a log file, a serial port or text stream, or binary packets over UDP.
- The website footer says "Proudly made by an Oliner", with the Olin College of Engineering identifier in white, linking to olin.edu.
- On the home page, a pixel plane tows a "Proudly made by an Oliner" banner across the sky, ending in Olin's oval in its own blues. The banner links to olin.edu, and pointing at it or tabbing to it holds the plane still.
- The documentation keeps to what you need to use Downrange, and the website has a page on how it compares with other tools.
- Plots: the unit sits over the value axis instead of down its side, there are no axis titles (the ticks read T-15, T+0), the value axis is as narrow as its numbers, there are more value labels, and only labelled grid lines are drawn.

### Added
- Calibration records: a `[packet.field.sensor]` table gives a field's sensor, serial, calibration date, due date or interval, who did it and the certificate. The daemon warns at start for anything past due or due within 30 days. The console marks a past-due channel CAL, with the record in its tooltip. `downranged calibration <mission.toml | file.mcap>` lists them all, and the report has a Calibration section. A recording is judged as of the day it was made.
- As-run records: with an operator name typed in, the procedure panel writes every tick, untick, self-tick, reset, note and limit change, with who, when and the step's value, to the workspace's `as-run` folder as it happens. `downranged as-run <file>` makes a page from it, with steps nobody ticked marked "not done", and `downranged report --as-run <file>` adds it to the flight report.
- CCSDS space packets: `framing = "ccsds"`, with an `apid` on each packet. Each APID's sequence count is checked for gaps. `downranged xtce <file.xml>` writes a mission and layout from an XTCE database, and prints what it couldn't bring across.
- CCSDS time codes: `[packet.timecode]` reads a CUC or CDS time code in the packet as its time, with the epoch and widths given.
- Packets that share an APID or CAN identifier, told apart by `select` on values in the data, such as a PUS service and subservice. `downranged xtce` writes them from container restrictions, and places included containers in line. Yamcs's BogusSAT-2 now imports 7 packets, 5 of them PUS packets on one APID.
- CAN: `framing = "can"`, with a `can_id` on each packet. `downranged dbc <file.dbc>` writes a mission and layout from a DBC file, with Intel and Motorola signals, signed and unsigned. A multiplexed message becomes one packet per multiplexor value. `downrange-feed --candump` sends candump output, live from a pipe or from a log at its own pace. All 111 DBC files in opendbc that have messages import, multiplexed signals included.
- GPS time: `downranged run --gps-time <serial device | tcp:host:port>` reads UTC from a receiver's NMEA (RMC and ZDA). The top bar says how far this computer's clock is from GPS, the UTC, local and site clocks are corrected, and the recording keeps the offset as it went. `downranged time <file.mcap>` lists it and the report has a Time source row. Good to tens of milliseconds; `docs/20-operations-time.md` says how to do better with PPS or PTP. Checked against a simulated receiver, not a real one.
- Video with the data: `downranged run --camera pad=<source>` records a camera's frames in the same file as the telemetry, on one clock. `--camera-out <dir>` keeps the newest frame as a file for the `camera` widget, live and on replay, where each frame appears when the replay reaches it. `downranged export` writes the frames with their times. Checked with a simulated MJPEG camera, not a real one.
- The browser version reads ground devices (APRS through a KISS TNC, Altus Metrum through a TeleDongle) through Web Serial, with "A ground device" on its start screen, and keeps the procedure panel's as-run record in the browser's storage with a download.
- `signed = true` on a `bits` field reads it as a two's-complement number.
- A bill of materials with every release: `scripts/sbom.py`, CycloneDX 1.5, with licences and `Cargo.lock` checksums.
- Four more fuzz targets: CCSDS and CAN datagrams, the device readers (GPS time sentences included), and the importers.
- Modbus TCP input: `downrange-feed --modbus <host> --register AIN0=stand.pc ...`, or `source = "modbus"` in a workspace. Polls a LabJack T-series, a PLC or a meter for values, with neighbouring registers in one request, and reconnects when the link drops. Read only: it sends function 3 and 4 and nothing that writes. Checked against an exchange LabJack published and a simulated device at 50 polls a second, not yet a real T7.
- Recordings in pandas: `examples/python/downrange_recording.py`, one DataFrame per packet with units and state names, and Parquet with pyarrow. `downranged export` now also writes `channels.json`, saying what each column is.
- Flight computer logs that open with no questions: an AltOS CSV export (TeleMega, TeleMetrum and the rest) and a CATS ground station log are recognised by their header and get the right names, units and flight state names. The AltOS header was being skipped as a comment, so the first row of data became the column names. CATS packets heard by both receivers are kept once and put in time order. Checked on two real AltOS exports and the 22 CATS logs from EuRoC 2023.
- Maps show the last fix's distance and bearing from `station` (the pad or ground station), its altitude, and how old it is, on the coastline map as well as over imagery.
- A "Static fire report" button on the start screen, for a workspace with a recording and a force channel.
- `downranged hotfire`: a static fire report from a recording or a CSV log. The CSV IREC asks for (Time (sec), Pressure (Pa), Thrust (N)), a page with the thrust and pressure plots, total impulse, burn time, peak and average thrust and pressure, motor class, Isp with `--propellant-kg`, and a RASP `.eng` thrust curve for OpenRocket and RockSim. `docs/21-static-fire-report.md` says how each number is found.
- Ground devices, read in their own format with a mission and layout that come with them: `aprs`, an APRS GPS tracker through Dire Wolf or a KISS TNC (uncompressed, compressed, objects and Mic-E), and `altos`, an Altus Metrum TeleMetrum or TeleMega through a TeleDongle's TELEM lines. `downrange-feed --device <id>`, `--callsign` to follow one sender, and "Connect a device" on the start screen, which makes the workspace and opens it live. Checked against the published formats, not yet on hardware. `docs/22-ground-devices.md`.
- Signed releases, when the repository has the secrets: Developer ID signing, notarization and stapling on macOS, and osslsigncode signing of the Windows programs. With no secrets the release builds as before. `docs/09-versioning.md` lists them.
- A build for Intel Macs, `downrange-v…-macos-x86_64.zip`, cross-compiled on the Apple silicon runner. Not yet run on an Intel Mac. `downrange update` finds it.
- The website's download button goes straight to the file for the visitor's computer: Windows, Linux, or a Mac, where Chrome and Edge also tell Apple silicon from Intel. Phones and tablets get the browser version instead. The download page marks the visitor's computer.
- Operate and analyze modes. Operating (the default), plots don't zoom, pan or scroll, 3-D views don't turn, and pages fit the window without scrolling. Analyzing gives back the shared time cursor, turning views and the time range.
- Plots say what they show: "time from T-0" on the time axis, the unit on the value axis, round tick steps, limit lines with their values, a dot and the newest value at the end of the trace, and the sequence's steps as dotted lines. The time axis is fixed relative to T-0 (`x_range`) or fills from the left and then moves on. The value scale is `min`/`max`, or grows to fit the run and never shrinks back within it. `log = true` for a logarithmic scale.
- Hold (Space, or the button in the tab row) freezes every page at that instant: plots, values, the sequence, the mission clocks and the procedure's values. Telemetry is still received and recorded, and the limit band stays live.
- T-0 and a planned sequence in the layout (`[time]`, `[[sequence]]`): T-0 planned, or moved to the moment a condition such as `prop.state == FIRE` first holds; steps that start on time or on a condition; built-in holds; runs that repeat.
- The `timeline` widget shows the whole sequence before it happens, with names and planned times, a line at now moving along it, how late or early each step really started, and what the state channel did underneath.
- Clocks: a strip under the top bar and a `clock` widget, with UTC, local, site, mission (T-/T+), L-time, T-time, vehicle, next step, time since a step, time in step, data age and run time. Add, remove, rename and reorder them in the clocks window; they are saved with the layout. `docs/20-operations-time.md`.
- Procedure steps that tick themselves, when a step of the sequence starts (`after`) or when a condition first holds (`when`), with the mission time. A hand step left unticked when a later step has happened is marked.
- New widgets: `horizon` (attitude indicator with pitch ladder, bank scale and heading tape) and `sky` (azimuth and elevation over a ground station).
- Maps with satellite imagery: `tiles`, `centre` and `radius_m` on a `map` widget draw imagery tiles kept in the workspace, at a fixed scale, with range rings, a scale bar, north and the credit. `scripts/fetch-tiles.py` and `scripts/fetch-template-tiles.sh` download them once; nothing is fetched while Downrange runs. Packaged builds carry the templates' tiles in `share/tiles` when they have been fetched.
- The sounding rocket template plays a real flight: Prometheus, Western Engineering Rocketry Team, Spaceport America Cup 2022, from its TeleMega log (`downrange-gen --scenario flight`, data from RocketPy, MIT). It adds 30 s on the pad, vertical speed from height, and a simulated attitude, and the mission file says so.
- Four new templates and simulators: CubeSat ground pass (`pass`), thermal vacuum test (`tvac`), high-altitude balloon (`balloon`) and survey drone (`drone`). Every template now has a sequence, clocks and a self-ticking procedure.
- The start screen shows each template as a picture; clicking one shows it large before it is opened. Three steps at the top say what to do first.
- A website, https://downrange.site/: home page, downloads, use cases, the docs from `docs/` and the top-level files, and the browser version at `/try/`. Source in `website/`, built by `scripts/build-website.py`, published by the `pages` workflow when the site's sources change on `main`.
- New screenshots of all eight templates, CSV import, replay, limits, procedures, edit mode, the outdoor preset and the browser console, in `docs/img/` and the README.
- The console runs in a browser, at /app/ on the website: the desktop UI compiled to WebAssembly, with the daemon's decode, limits, derived channels, analysis and model checks running in the tab (`downranged::tab`). It has a start screen with all eight templates and their simulators, opens CSV logs, recordings and mission files, reads a serial port through Web Serial, records to a downloaded `.mcap`, and keeps layouts and limits in the browser's storage. What it can't do yet is listed in `docs/17-web-version.md`.
- An app icon, the same mark as the website: on the Mac app, the Windows programs, the Linux menu entry and every window. `scripts/make-icons.py` draws it from `website/assets/mark.svg`.
- A comparison page on the website: Downrange next to Open MCT, Yamcs, OpenC3 COSMOS, Synnax, LabVIEW, QGroundControl, Mission Planner and Grafana, including when to pick something else.

### Fixed
- A raw-framing timestamp field marked `endian = "big"` was read little-endian.
- Two crashes found by the new fuzz targets, both from slicing text inside a multi-byte character: an APRS position with a byte past 127, and a TeleDongle line with one.
- Pausing could show the view a moment back from where it was stopped, as reported. The plots page relied on egui_plot's remembered bounds while paused; it now sets the view from the moment of the hold every frame, and dashboard pages hold too. Checked by two screenshots 5 s apart while held: the pages are identical.
- A sped-up simulator or replay was reported as a vehicle clock running 900% fast, as a warning. It is now said plainly, as information.
- Pages made by `downrange import` dropped to 9 columns on a 1600-pixel window and left a gap on the right. They now keep all 12, like the templates (`min_column_width = 84`).
- With large text (the outdoor preset), a table split into two columns could draw names on top of values. It now stays in one column until both fit, and cuts a name short rather than overlap.
- `docs/12-dashboards.md` still described dragging as swapping widgets.
- In a window narrower than about 1,300 points, the buttons right of the page tabs were drawn on top of the tabs and under the channel list. They now move to a row of their own, and wrap if that row is too narrow.
- With larger text (the outdoor preset), a state value such as DROGUE ran into the number under it, lines in the limits widget overlapped and long ones were cut off at the edge, and the joining lines of the sequence timeline ran through the labels beside them. Each now leaves room for the text size.
- The docs index on the website ran each card's title and description together as one underlined link.
- The release workflow assembled its own archives, which didn't match the downloads the website and release notes describe: no Downrange.app, no start-downrange, no "Start Downrange.exe", and a macOS .tar.gz where the site links a .zip. It now uploads what `scripts/package.sh` makes. It also failed before building anything when the tag already existed, because it passed the tag name where GitHub wants a branch or a commit.
- A browser that had the old stylesheet cached could show new pages with old styles. The stylesheet and script links now carry a version, so a changed file is always fetched fresh.

## 0.3.0-alpha.1: first public preview

### Changed
- Open source: AGPL-3.0-only (`LICENSING.md`). Templates, examples, sample missions and systems are MIT. Contributors sign `CLA.md`. Replaces the closed-source licence from the same day.

### Added
- Downloadable builds: `scripts/package.sh linux|windows|macos` makes the archives, with a double-click starter (`Start Downrange.exe`, `Downrange.app`, `start-downrange`) and a `README.txt` that says how to get past the unsigned-app warnings.
- `downrange-app`: the starter. On Windows it runs with no console window.
- Feedback: a button in the console and a link on the start screen open the GitHub issue page. Issue forms for feedback and bugs. Nothing is sent by the app.
- An About section (start screen and view window) with the copyright, the AGPL notice and a link to the source.
- `scripts/history-scan.sh` looks through the git history for secrets before the repository goes public.

## Controls (was branch `phase13-controls`)

Not released. Tests ran on Linux only. Each of the three was also tried once in a real window on Linux under a virtual display: limits changed with the daemon running, the replay buttons clicked, a widget dragged and the layout saved. Not tried on macOS or Windows.

### Added
- Limits apply while running. The daemon re-reads `limits.toml` every 0.4 s. `downrange open` always passes the file, even before it exists.
- Replay controls in the window: pause, 0.25x to 16x, skip ahead 10 s or 60 s. Forward only. The window writes a small control file that the daemon reads (`DOWNRANGE_REPLAY_CONTROL`).
- Edit mode: drop a widget on any grid cell and it stays there. Saved as `at = [column, row]` on the widget. Layout files without `at` read as before; `downrange_layout` stays 1.

### Changed
- CI no longer runs on push. It is manual only (`workflow_dispatch`). The checks are run locally before a merge.

## Unreleased: licence (branch `phase12-licence`)

### Changed
- Downrange is no longer offered under MIT or Apache-2.0. It is free to use under LICENSE.md, a draft that a lawyer has not reviewed. File formats and interfaces may be implemented by anyone; the `examples` folder is MIT.
- Release and container builds are stripped of debug information and symbols.
- Release archives carry LICENSE.md and THIRD-PARTY-NOTICES.txt.

## Unreleased: display changes from HMI research (branch `phase11-hmi`)

Not released.

### Changed
- A value inside its limits is drawn in plain text colour. Amber and red are the only colours on a healthy page. Lamps stay green when good. `[ui] quiet = false` or the view window turns this off.
- Table rows for channels with limits draw a range bar: the bands and a marker at the value.
- Tables show four significant figures unless the widget sets `decimals`.
- With nothing out of limits, the alarm list shows the channels nearest to a limit.

## Unreleased: no wasted space in the templates (branch `phase10-density`)

Not released.

### Changed
- Tables grow their text to fill their box, up to twice the base size, in place of leaving the lower half blank. They also follow the text-size setting now.
- A state or value fills its box by height and width.
- A schematic scales to what is drawn in it, not to its declared grid.
- A narrow plot with several lines names them in one line along its top edge. The legend box, which sat on the data, is kept for wide plots.
- Template first pages use half-height rows so each box is sized to its contents. A test checks every cell of the page is covered.

## Unreleased: changes from the first users' feedback (branch `phase9-feedback`)

Not released.

### Added
- Line thickness for plots: `[ui] line_width`, 0.5 to 6, and a slider in the view window.
- Viewing presets in the view window: outdoors (light, larger text, thick lines), wall screen, desk.
- An alarm band across the top of the window whenever a channel is out of limits: red for alarm, amber for warning, with the channel, value and level. It goes when the condition clears.
- A limits window: warning and alarm levels per channel, saved to `limits.toml` in the workspace. The daemon takes `--limits <file>`; `downrange open` passes it. Applies when the workspace is reopened.
- A procedure panel: steps to tick off, each stamped with vehicle time, optionally showing a channel's value. Steps are saved in the layout file (`[[procedure]]`), so the next person gets the same list.

### Changed
- The four templates' first pages are three columns: state, a dense status table and two trends on the left; the big view in the middle; alarms, a trend and raw telemetry on the right. The row of large lamps is gone; those values are rows in the status table.

### Fixed
- A display unit that the channel's unit can't be converted to now says so in the widget editor.
- Two labels in the plots page showed code text.
- The recorder now corrects its counts before it reports FAILED, so a reader never sees the failed state with unsynced frames still counted as recorded.
- The full-disk test required the file to hold exactly the frames the recorder claimed. On macOS CI the last chunk reached the file before the sync failed, so the file held more. The promise is one-way (nothing claimed that can't be read) and the test now checks that.

### Not changed
- Dragging a widget in edit mode still swaps it with the one it is dropped on. Free placement was asked for and is not done.

## Unreleased: workspaces, complete templates, live input, updates (branch `phase8-app`)

Not released. See docs/18-workspaces.md.

### Added
- Start screen: `downrange` with no arguments shows recent workspaces, the templates, a blank workspace in edit mode, and updates. A dropped folder opens; a dropped CSV is imported.
- Workspaces: a folder with `mission.toml`, `layout.toml`, and optional `workspace.toml`, `system.toml` and recordings. `downrange new`, `downrange open` reads all of it.
- Four built-in templates, one per scenario. Page 1 of each is the whole picture: state, headline values, a 3-D or diagram view, plots, limit lamps, alarms.
- `[input]` in `workspace.toml`: serial, TCP, UDP or a growing file; CSV, JSON or name=value lines; a time column; names to rename. `downrange open --live` starts the reader.
- `downrange-feed --format kv` and `--map <name>=<field>`.
- `downrange-update` and `downrange update`: check, install with checksum and version checks, rollback. Only when asked; uses the system's curl. Not a signature check.

## Unreleased: first-run setup and the web versions

On `main`, not in a release. The version is still 0.2.0-alpha.1. See docs/16-first-run.md.

### Added
- `downrange import <file.csv>` / `downranged import`: reads a CSV data log or a CSV table of fields and writes a project folder with a proposed mission file, dashboard pages, a report of every guess with its reason, and for a data log the rows as a recording. Rules only; the same file gives the same proposal.
- Page templates: Overview, Trends, All channels, Fluids, Flight, Power, Alarms. Built only from channels that exist. `--pages` picks them.
- `downrange-feed`: reads CSV or JSON lines from standard input, a growing file, TCP, UDP or a serial device and sends them to the daemon as frames. Serial is untested on hardware.
- Browser console: `--web` on `downranged run` and `downranged replay`, `downranged web`, `downrange web`, `downrange open <dir> --web`. Loopback only, no login, read-only. Draws value, stat, bar, gauge, light, table, plot, alarms and text widgets from the same layout file as the desktop. Runs the import flow in the page.
- `downrange open <project dir>`: replay a project's recording, or with `--live` listen and record.
- New crate `downrange-setup`: CSV reading, inference, templates, text-to-frame packing.
- `scripts/web-smoke.py`: drives the setup flow in headless Chromium. Not in CI.
- A static web version: `scripts/build-site.sh` builds `site-dist/`, six files, 1.3 MB. The import, dashboards, limits and replay with pause, speed and seek run in the visitor's tab as WebAssembly (new crate `downrange-wasm`). No server; the engine module has no imports. Not hosted yet. See docs/17-web-version.md.
- CI job `site` builds that folder on every push, checks the module has no imports, and keeps it as the artifact `downrange-site`. Workflow `pages` publishes it to GitHub Pages when started by hand.
- `scripts/site-smoke.py`: drives the static version in headless Chromium. Not in CI.

### Changed
- Suggested limits are never active. They are comments in the proposed mission file.

### Fixed
- The latency histogram's top bucket overflowed in debug builds.

## Unreleased: system model and model-based monitoring

On `main`, not in a release. The version is still 0.2.0-alpha.1.

### Added
- System definition files (`downrange_system = 1`): components, typed ports, connections by kind, telemetry bindings with unit checks. `downranged system check`. See docs/14-system-definition.md.
- Model-based checks from the system definition: residual, CUSUM, frozen, missing, with mode and data-freshness gating, and suspects narrowed by the other checks. See docs/15-model-based-monitoring.md.
- Requirements evaluation: `downranged evaluate <file.mcap>`, four outcomes, JSON evidence, exit code 2 on a failure.
- `--system <file>` on `downranged run` and the offline commands. The system definition is recorded with the run.
- System diagram widget (`kind = "system"`) with an editor: palette, drag, port connections, bindings, duplicate, delete, undo and redo.
- Circulation-loop simulator with six faults: `downrange-gen --scenario loop --loop-fault ...`, `missions/demo-loop.toml`, `systems/demo-loop.system.toml`, `downrange demo --scenario loop`.
- `examples/publish`: a 30-line Python publisher and its mission file.
- Interaction tests that drive the diagram editor with pointer and key events.
- Derived channels can be analysis inputs.

### Fixed
- Schematic symbols showed a valve as open from data of any age. Older than 2 s is now "don't know".
- Camera HTTP header lines are read with an 8 kB ceiling.
- The daemon keeps at most 4,096 monitor events.

## 0.2.0-alpha.1 (2026-11-24)

The customization release: mission schema 2, dashboards, plug-ins, schematics, cameras, branding.

### Added
- Mission schema 2. Field calibration by polynomial or lookup table, per-field byte order, bit fields, byte offsets, named states. See docs/11-mission-file.md.
- Derived channels: `[[derived]]` with an expression over other channels. Stateless, so replay reproduces them exactly.
- Limits and alarms: warning and alarm bands per channel with persistence and hysteresis, evaluated in the daemon. `downranged verify --alarms` prints the log from a recording.
- Dashboards: pages of widgets generated from the mission or read from a layout file. Widgets: value, gauge, light, table, plot, alarms, attitude, map, trajectory, globe, text. See docs/12-dashboards.md.
- World map with a built-in coastline (Natural Earth 1:110m, public domain), 3-D trajectory, 3-D attitude and globe views. All offline.
- Light theme. `downrange-ui --theme light`, or the toggle in the top bar.
- Orbit scenario: `downrange-gen --scenario orbit`, `missions/demo-orbit.toml`, `downrange demo --scenario orbit`.
- `downranged report <file.mcap> --out report.html`: a self-contained HTML flight report with inline SVG plots. `--template` takes your own HTML with placeholders.
- Functions with memory in derived channels: rate, delta, prev, integral, ema, mean, peak, valley, rising, count. Stepped on vehicle time, identical on replay. A derived channel using one may read one channel.
- Analysis plug-ins: `module = "external"`, `plugin = "<name>"` in the mission, `--plugin <name>=<command>` on the daemon. JSON lines over stdin and stdout. See docs/13-plugins.md. `downrange-plugin-demo` and `examples/plugins/apogee_watch.py` are the references.
- Workstation: pop any dashboard page out into its own window; `[[window]]` in a layout opens windows at start.
- Workstation: edit mode (E). Add, drag, resize, reconfigure and delete widgets; add, rename and delete pages.
- Workstation: several `--connect` flags for several vehicles; `vehicle = "..."` on a widget.
- Workstation: your own 3-D model (`.stl`, `.obj`) in the attitude widget.
- Workstation: `[ui]` table and a view window (V): hide bars and banners, scale, text size, fonts, colours, spacing, language. `--kiosk`, `--lang`, `--size`, F11.
- Workstation: Korean interface language for the dashboard pages and editors.
- Workstation: pages reflow to the window width; minimum window 640 x 420, maximum 7680 x 4320.
- Widgets: stat, bar, timeline. Plots: shared time cursor and time range, limit bands, limit-change and event markers.
- Example layouts in `examples/layouts`, an example model in `examples/models`.
- Schematic (P&ID) widget: tank, valve, pump, engine, pipe, sensor and label items bound to channels. Read-only.
- Camera widget: MJPEG over HTTP or a rewritten image file, read on its own thread, marked FROZEN when frames stop. Loopback only unless `--allow-remote-cameras`.
- `[brand]` in a layout: name, logo and accent colour replace Downrange's in the window.
- `downrange_layout = 1`: layout files now carry a format version. A newer one is refused with a reason.
- Paths in a layout file are relative to the file.
- Plots: `values = true` lists channels and newest values beside the plot. `decimals` on value widgets.
- Test-stand scenario: `downrange-gen --scenario stand`, `missions/demo-stand.toml`, `downrange demo --scenario stand`, `examples/layouts/stand-console.layout.toml`.
- A new default dark theme: darker background, hairline panel borders, small-capital titles.
- Headless container image on GitHub Packages (`ghcr.io/joeyheo/downrange`), built and smoke-tested by a new `package` workflow.
- Release archives per platform are now published as a GitHub pre-release.

### Breaking
- Client stream protocol 3 -> 4: HELLO carries channel kind, expression, states and limits; new ALARMS message; health has alarm counters. A protocol-3 client is refused with a message naming both versions.
- Mission schema 1 -> 2. Schema 1 files still load unchanged.

### Fixed
- Health queue depths could read zero while a frame was between two threads. A frame now counts as queued before it counts as received, and as dequeued only when fully handled. A test that waited on "queues empty" failed once on Windows CI because of this.
- Release workflow: the checksum step failed on every platform because it listed archive types that platform does not produce.

## 0.1.0-alpha.1 (2026-11-24)

First public alpha. For evaluation and development. Not for operating a vehicle.
Validated on Linux x86-64. See docs/08-evaluation-guide.md for the state of other platforms.

### Added
- **`downrange` launcher.** `downrange demo`, `downrange run --mission ...`, `downrange replay <file>` start the daemon and the workstation together and stop them together. They remain separate processes.
- **Version numbers** for the mission schema (`downrange_schema = 1`), the recording format, the stream protocol and the analysis models, with `--version` on every binary. Policy in docs/09-versioning.md.
- **Mission warnings.** The daemon logs settings that are legal but risky: a budget that scaled the buffers, retention without packet rates, a non-loopback telemetry port, a very large budget, a missing schema version.
- **Counters.** `store_evicted` (samples overwritten in memory, which is retention and not loss), `seq_dup` (duplicate frames), p95 latency, analysis latency and analysis call time percentiles.
- **`downrange-soak`.** Long-running test of the full live path with analysis, a clock wrap and a vehicle reboot. Writes a time series and a summary.
- **Fuzzing.** Six fuzz entry points, libFuzzer targets in `fuzz/`, and a mutation test that runs on stable. `deny.toml` for licence, advisory and banned-crate checks.
- **Scripts.** `scripts/validate-platform.sh` produces a validation report for a platform. `scripts/ui-alive.sh` checks the workstation starts.
- **CI.** Platform validation on Linux, macOS and Windows, minimum Rust version, `cargo-deny`, fuzz smoke test, soak smoke test. Release workflow builds draft archives with checksums.

### Changed
- Default memory budget for channel buffers is 512 MB (was 1,024 MB). The benchmark harness now uses the same default instead of no limit.
- A budget too small to give every channel its minimum buffer is an error when the mission loads.
- The recording reader returns an error on a file that makes the MCAP library panic.
- The workstation no longer links the `webbrowser` crate.

### Fixed
- **Duplicate frames hid upstream loss.** `seq_lost` subtracted every late frame from the gap count, so a duplicated frame cancelled a lost one. Late frames are now matched against the sequence numbers actually missing.

- A mission file with `store.capacity` below 64 and `store.retention_s` set no longer panics the loader.
- Windows: a datagram larger than the receive buffer is counted as oversize instead of as a socket error.

### Breaking
- **Default ports are now UDP 48620 and TCP 48621** (were 47000 and 47001). Windows Remote Management listens on TCP 47001, so on Windows the daemon could not bind it and the launcher talked to WinRM instead. The launcher now waits for a Downrange HELLO, not just an open port.
- Stream protocol 3. Health has new fields; protocol 2 clients are refused with a message naming both versions.
- Recordings carry `recording_format = 1`. Older recordings still read.

## 0.1.0-dev.1 (developer preview, never tagged)

Tested on Linux x86-64 only. See docs/08-evaluation-guide.md for the support matrix.

### Added
- **Live analysis.** The estimator, apogee predictor and innovation monitor run inside `downranged` on live telemetry, on their own thread behind a bounded queue. Results are streamed to clients and recomputed identically on replay.
- **Client stream protocol 2.** New message kinds for estimated series (3) and for predictions, monitor events and phase transitions (4). `HELLO` describes the analysis module, its components and its assumptions.
- **Workstation.** Estimate overlay with 2-sigma band, predicted apogee, monitor event markers, an analysis panel with evidence and candidate explanations, a separate list for computed series.
- **Mission file.** `[analysis]` section; `rate_hz` per packet; `store.retention_s` and `store.memory_budget_mb`; `link.time_wrap_bits`, `link.clock_reset_s`; `link.framing = "raw"` with `raw_id_offset` and per-field `time` for systems that already send their own packets.
- **Vehicle clock handling.** Counter wrap, clock reset (new epoch, no daemon restart) and drift reporting.
- **Recorder.** Explicit FAILED state, unsynced frames counted as lost on failure, automatic resume in a new segment file.
- **`downranged export`.** CSV per packet, plus estimates, predictions, transitions and events.
- **Scripts.** `scripts/demo.sh`, `scripts/airgap-test.sh`, `scripts/ui-smoke.sh`.
- **Examples.** A legacy vehicle that sends its own UDP structs; a Python client using only the standard library.

### Changed
- Channel buffers allocate on first use and are sized per channel. A 10,000-channel mission no longer costs gigabytes at startup.
- The client stream is refused on any non-loopback address.
- JSON numbers round-trip exactly (`serde_json` `float_roundtrip`).
- `Message::Hello` is boxed; `DecodeCore::handle` takes the receive time; `verify` returns the analysis state. (Rust API.)

### Breaking
- Protocol 1 clients cannot read a protocol 2 daemon.
- `downranged run --tcp 0.0.0.0:...` now fails.

## 0.0.1

First vertical slice: UDP in, raw MCAP recording, schema-driven decode, bounded store, TCP stream, egui workstation, replay, and the flight analysis as a command-line tool.
