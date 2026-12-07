# Starting from a file you already have

Status: on `main`, not in a release. Tested by unit tests, socket-level tests and
one scripted run in headless Chromium. Nobody outside the project has used it yet.

You have a CSV from a past test and a program or a board that prints numbers. This page gets
you from that to a working console without writing a mission file or packing a binary frame.

## 1. Import

```
downrange import hotfire.csv
```

or, in a browser:

```
downrange web          # then open http://127.0.0.1:48622
```

Both do the same thing. The browser version lets you untick columns, fix names and units, and
pick pages before anything is written.

The importer accepts two kinds of CSV and tells them apart itself.

**A data log.** One row per sample time, one column per channel:

```
time_ms,PT-OX [psi],TC chamber (degC),Vbat_V,valve_ox,state
0,14.7,22.0,12.4,0,IDLE
10,14.8,22.0,12.4,0,IDLE
```

**A definition table.** One row per field. It needs a name column and a type column. These
other columns are read if they are there: `unit`, `packet`, `scale`, `offset`, `states`
(`0=SAFE;1=ARMED`), `rate`, `warn_low`, `warn_high`, `alarm_low`, `alarm_high`, `min`, `max`.

```
Name,Type,Units,Packet,Scale,Min,Max
chamber_p,uint16,psi,engine,0.1,0,900
tank_temp,float,degC,engine,,,60
```

`min` and `max` are written as alarm limits. The importer tells you it did that.

### What it copes with

Comma, semicolon or tab. Quoted cells. A byte-order mark. Lines starting with `#`. Rows with
too few or too many cells. A units row under the header. Decimal commas in a semicolon file.
No header row at all (columns become `col1`, `col2`, ...). A few unreadable cells in a numeric
column (up to 1 in 20; they become "no sample"). A `sep=,` first line, as Excel writes. A
one-cell line at the end, such as "Logging stopped".

### Your own board's log

Most teams log from their own board, with headers nobody else uses. The importer does more
than read the header for those:

- **camelCase names.** `gpsLat` becomes `gps_lat`, `timeMPU` becomes `time_mpu`, so `gps_lat`
  is found as latitude and `time_mpu` as the time column. `PT1` stays `pt1`.
- **Units from the values** when the header has none. Latitude and longitude in degrees, `rssi`
  in dBm, a battery voltage in mV when it reads in the thousands and V when it doesn't, an
  accelerometer in m/s² when it sits near 9.8 at rest and g near 1, a gyro in deg/s when it
  goes past 20, an angle in degrees when it goes past 6.3. Altitude is taken as metres and speed
  as m/s, which the values can't tell. Every one of these is marked low confidence and says why.
- **Tagged columns.** A column whose cells read `G8.4`, `A3.1`, `S0.4` (a letter tag, then a
  number) is split into one channel per tag: `message G`, `message A`, `message S`. Two to
  eight tags, and at least 9 cells in 10 tagged.
- **GPS with no fix.** Rows where latitude and longitude are both 0 are left empty instead of
  drawn off the coast of Africa. So is a fix more than 100 km from the middle of the rest,
  which is a corrupted packet, not a flight. The notes say how many rows were dropped.
- **Attitude from the IMU.** A log with three accelerometer axes and three gyro axes (names
  ending in x, y and z) but no quaternion gets one, `att_qw` to `att_qz`, worked out with a
  complementary filter. It needs the board to sit still on the pad for a second or two at the
  start: that gives the gyro bias and which axis points up the rocket. Gravity is used to
  correct the tilt only while the board is still, never in flight, where drag and thrust would
  pull it off. The 3-D attitude view shows it, titled "estimated from accel and gyro". A log
  with its own quaternion is left alone. A log with only a tilt angle and a roll angle has
  nothing to rebuild a 3-D attitude from, and gets none.
- **T-0 at liftoff.** When there's an altitude column and the time doesn't already have a
  zero, the importer looks for the climb: more than 30 above the pad's height, reaching at
  least 50. T-0 is set where it left the pad, and the plots show the flight, from 10 s before
  liftoff to 20 s after landing, instead of the last two minutes of a log that ran for an hour
  on the pad. The layout says where it found it and how high apogee was.
- **Moving parts.** With an attitude, columns named for a rocket's systems (`servo1`,
  `fin`, `canard`, `airbrake`, `fairing`, `chute`, `camera`) are put on the attitude view as
  parts that move and light up with them, and three speeds named for x, y and z as a velocity
  arrow. See "Parts that move" in [dashboards](12-dashboards.md).
- **Mixed units.** Channels in metres beside channels in feet, or a battery in mV, set the
  console to show one system (`units` under `[ui]`, see [dashboards](12-dashboards.md)). The
  data isn't changed. Settings, Units switches between as recorded, metric and imperial.

Check a guess the way you check any other: read the reason next to it. Map and trajectory
widgets are offered whenever latitude and longitude are found, and the attitude view whenever
there's a quaternion, recorded or estimated.

### How good the estimated attitude is

On a real Blue Raven flight, the estimate from its accelerometers and gyros alone stayed within
about 2 degrees of the board's own attitude from liftoff to apogee. Under the parachute it
wanders, since there's nothing to correct it with. Treat it as a picture of what the rocket did,
not a measurement. When the log has its own quaternion, that's the one shown.

### Flight computer logs it knows

These vendor formats are recognised by their header and open with the right names, units and states, with nothing to guess:

| Log | What changes |
|---|---|
| AltOS CSV export, from AltosUI (TeleMega, TeleMetrum, EasyMega and the rest) | The `#version,...` header is read as the header, not skipped as a comment. Units are known for every column but the TeleMega's raw IMU axes, which the export doesn't state, and the notes say so. Flight states get AltOS's names (PAD, BOOST, DROGUE...). GPS rows without a lock are left empty instead of drawn at 0, 0. The serial, flight number, callsign and first GPS fix time go in the notes. |
| AltOS CSV export of received telemetry (`#version,...,time,rssi,lqi,...`), what AltosUI saves of what a TeleDongle heard | As the flight computer's own export, plus `rssi` in dBm and `lqi`. The notes say it's the radio's copy. |
| Featherweight Blue Raven, the two files its app exports: low rate (`...Baro_Altitude_AGL_(feet)...`) and high rate (`...Gyro_X...`) | Time is `Flight_Time_(s)`, seconds from liftoff, so the two files line up. Altitudes in ft, temperature in degF, pressure in atm, as the header says. Velocity and inertial position have no unit in the header and are read as ft/s and ft, the units the Blue Raven's summary file uses. Liftoff, burnout, apogee, the pyro-fired flags and Armed become YES/NO states. The FER hex words, reserved bits and each pyro channel's deployment-condition bits are left out, and the notes say so. Gyros in deg/s, accelerometers in g, the attitude quaternion as is. |
| CATS ground station log (`link,ts[deciseconds],...`) | Packets heard by both receivers are kept once, rows are put in time order, the 15-bit timestamp is unwrapped, latitude and longitude are scaled to degrees and battery to volts, and 0, 0 means no fix. States get CATS's names (THRUSTING, DROGUE...). |

Checked on real files: an AltOS TeleMega and TeleMetrum export from the same flight (Prometheus, Spaceport America Cup 2022), and all 22 CATS ground station logs from EuRoC 2023. The AESIR team's log tops out at 3385 m, the figure the team published. The Blue Raven reader was checked on a team's flight and test flight exports (firmware 74b3ab7): the largest inertial altitude in the low-rate file is within half a foot of the summary file's. Eggtimer logs go through the general importer until there are real files to check a reader against.

### Several logs of one flight

A team often flies two flight computers, and keeps the ground station's copy of the telemetry as well. Give them all at once, and they go into one workspace:

```
downranged import raven_lr.csv raven_hr.csv telemetrum.csv telemetrum-remote.csv --out my-flight
```

Or drop the files on the start screen together. Each file becomes its own packet, named after the file (`raven_lr.baro_alt_agl`, `telemetrum.height`), and every row goes into one recording on a shared clock. Files line up by their own time columns. That's right for flight computers that count from liftoff, as the Blue Raven and AltOS do, and wrong for logs whose zero is something else; a file whose time is a clock time ("17:21:17.089") is refused with that reason, to be imported on its own.

When the files count from a zero before which they already have data (a flight computer's time from liftoff starts a second or two before it), T-0 is set there, so plots read T+26.5 as the log does.

### The flight review page

When the files include a flight computer it knows (a Blue Raven, or an AltOS export), the import adds a "Flight review" page first:

- one altitude plot with every device's altitude, in one unit (feet when a Blue Raven is there, metres otherwise), over the whole flight;
- vertical speed and acceleration, the same way;
- a table of readings: every one of those, the inertial altitude, tilt, the AltOS flight state and the Blue Raven's apogee and pyro flags;
- the flight state as blocks along time, the pyro channel voltages, and the GPS track.

To read it: open the workspace, pick "Read it all now" in the File menu so the whole flight is loaded, and press analyze. Point at any plot and every plot, the table and the map show that moment, with its time on the pointer line. Click to keep that moment while you look around; Esc lets go. The bar at the bottom replays the flight at 0.25x to 16x.

### What it guesses, and how you can tell

Every guess has a reason and a confidence. The command prints them, the browser shows them,
and `import-report.json` keeps them.

| Guess | From |
|---|---|
| Unit | `name [unit]`, `name (unit)`, a `_unit` ending, or the units row. A one-letter ending such as `_V` only counts when the name agrees (`vbat_V` yes, `valve_a` no). |
| Time column | A column named like time whose values only go up. Its unit comes from the name (`time_ms`), from Unix-time magnitude, or is assumed and marked low confidence. Date-and-time text is read too. |
| Type | `f32`, or `f64` for latitude, longitude and numbers past 16.7 million. Whole numbers with a state-like name become `u8`. |
| States | A text column with 16 or fewer different words becomes a state, numbered in the order the words first appear. |
| Role | Pressure, temperature, altitude and so on, from the unit first and the name second. Roles decide which pages are offered. |
| Sample rate | The middle step of the time column. |
| Unit with none given | The role and the values: see "Your own board's log" above. Always low confidence. |

Left out, with the reason given: free-text columns, empty columns, a second time column.

**It gets things wrong.** A unit in a form it doesn't know is kept as text and can't be
converted. A time column in whole numbers with no unit in its name is a coin toss between
milliseconds and microseconds. Read the proposal.

### Limits are never switched on for you

For each numeric column the importer works out the range it saw and widens it. That is a
suggestion. It is written into `mission.toml` as a comment and offered as a tick box in the
browser. A range from one file is not a safety limit, and a console that alarms on invented
numbers teaches people to ignore alarms. Set real ones yourself.

### What you get

```
hotfire/
  mission.toml         the proposed mission file, with every guess as a comment
  layout.toml          the dashboard pages you picked
  data.mcap            a data log only: the rows as a recording
  import-report.json   the whole proposal, machine-readable
```

`data.mcap` is an ordinary recording. `downranged verify`, `report`, `export` and `evaluate` all
accept it. An existing project folder is not written over unless you pass `--force`; the
browser picks a new folder name.

## 2. Pages

Seven templates. Each is built only from channels that exist, and says what it found.

| Page | Offered when the data has | Shows |
|---|---|---|
| Overview | anything | up to six headline values, two plots, the alarm list |
| Trends | anything numeric | one plot per unit, six channels a plot |
| All channels | anything | tables, 16 channels each |
| Fluids | a pressure, flow or level | gauges, valve lamps, pressure, temperature and flow plots |
| Flight | altitude, speed, acceleration, position or a quaternion | plots, a map, a 3-D trajectory, attitude |
| Power | a voltage, current, power or battery charge | values and plots |
| Alarms | always | the alarm list, and a table of channels with limits |

`downrange import file.csv --pages overview,fluids` picks them on the command line. The result is
an ordinary layout file ([12-dashboards.md](12-dashboards.md)). Edit it by hand or in the
workstation's edit mode.

A mission with no layout file gets the same templates applied to its channel list in the
browser console.

## 3. Look at it

```
downrange open hotfire            # desktop window, replaying the file
downrange open hotfire --web      # browser console instead
```

## 4. Live data

Start the daemon on the project, then send it lines of text.

```
downrange open hotfire --live
python3 my_logger.py | downrange-feed --mission hotfire/mission.toml --time time_ms:ms
```

`downrange-feed` reads CSV (first line names the columns) or JSON (one object a line) and packs
each line into frames the way the mission file says. Columns are matched to fields by name.
The importer prints the exact command for your file.

| Where the lines come from | Option |
|---|---|
| Another program's output | pipe it in |
| A file being appended to | `--file log.csv --follow` |
| A TCP server | `--tcp 192.168.1.50:5000` |
| UDP datagrams | `--udp 0.0.0.0:9000` |
| A serial device | `--serial /dev/tty.usbmodem101 --baud 115200` |

Things to know:

- A line it can't read is counted and skipped. Counts print every 5 seconds.
- A value can be a number, one of the field's state names (`LANDED`), a word like `on` or
  `closed`, or a time of day (`14:03:27` or `14:03:27.250`), which becomes seconds since
  midnight.
- A float field with no value in a line is sent as "no sample". An integer field repeats its
  last value, because an integer has no way to say "nothing".
- Without `--time`, lines are stamped with `downrange-feed`'s own clock, so timing includes
  however long the line took to arrive.
- It refuses missions it can't pack correctly (raw framing, bit fields, big-endian fields,
  polynomial or table calibration) and names the field.
- `--udp` and `--tcp` read from the network. The daemon's own ports stay on loopback.
- **Serial has not been tried on real hardware.** It opens the device as a file and calls
  `stty` for the speed. That works on macOS and Linux in principle. Windows needs another way.

If you would rather send binary yourself, [examples/publish](../examples/publish) is 30 lines
of Python.

## 5. The browser console

`--web` on `downranged run`, `downranged replay`, or `downrange open` serves a console at
`http://127.0.0.1:48622`. Give `--layout file.toml` to use your layout.

It draws these widget kinds: value, stat, bar, gauge, light, table, plot, alarms, text. The
others (map, trajectory, globe, attitude, camera, schematic, system, timeline) show a box that
names the kind and says it needs the desktop workstation.

It marks a value stale after 2 seconds with no new sample, like the desktop. A replay that has
finished says so.

What it is not:

- **Not remote access.** It binds loopback only and has no login. There is no option to
  change that. For another computer, forward the port over SSH.
- **Not a control surface.** Nothing in it can send anything to a vehicle. The server has no
  code that could.
- **Not the full workstation.** No edit mode, no pop-out windows, no pan and zoom on plots, no
  units conversion, no Korean. Nine of 17 widget kinds.
- **Not every sample.** A channel with more than 1,000 new samples in a tenth of a second is
  thinned for display. The recording always has all of them.

## Not done

- Importing XTCE, DBC or a spreadsheet.
- Editing checks and requirements for the system model from an imported file.
- Units the table doesn't know, as anything but text.
- A hosted demo. That needs a login or a build that carries only simulated data.
