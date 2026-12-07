# Dashboards

The workstation has a "Plots" tab (the six fixed plots from the first release) and any number of dashboard pages. Pages are made of widgets on a grid. You can edit pages in the window, pop any page out into its own window, and change how the whole interface looks.

![A test-stand console](img/console-stand.png)

That page is `examples/layouts/stand-console.layout.toml`: a schematic, plots with their values beside them, a camera tile, under an example company's name and logo. `downrange demo --scenario stand` opens it.

## You don't have to write anything

With no layout file, the workstation builds pages from the channel list the daemon sends:

- **Overview**: the alarm list, a tile for every channel with a limit or state names, one table per packet, and a table of derived channels.
- **Map & 3-D**: appears when the mission has channels that look like latitude and longitude (and altitude, and a quaternion).

Choose Layout, Save layout in the tab row to write that generated layout to `<mission>.layout.toml`. Edit the file and load it:

```
downrange-ui --layout my-vehicle.layout.toml [--page "Power"] [--theme light]
```

A widget that names a channel the mission doesn't have shows that, in place, and the rest of the page still draws.

## Editing in the window

Choose Layout, Edit this page in the tab row, or press E. Every widget gets a grey bar:

![Edit mode: each widget has controls to move, resize, edit or remove it](img/edit-mode.png)

- Drag a widget by its bar and drop it on any grid cell. It stays there (`at = [column, row]` in the layout file) and the other widgets flow around it. `<` and `>` move it one step in the flow order instead.
- `w-` `w+` `h-` `h+` change how many columns and rows it covers.
- "edit" opens its settings: kind, title, channels, unit, range, time window, 3-D model file.
- `x` deletes it. "add widget" at the bottom of the page adds one.
- The line under the tabs renames the page, sets its columns and row height, and adds or deletes pages.

Edits last until you quit. Layout, Save layout writes them, the open windows and the view settings to a file. Escape leaves edit mode.

Editing was checked by screenshots of edit mode. Dragging and the buttons have not been exercised by an automated test, because the test machines have no way to click.

## More than one window

Layout, Pop out this page opens the current page in its own window. Open up to eight, put them on other monitors, close them when you like. Each keeps updating from the same connection. A layout file can open windows at start:

```toml
[[window]]
page = "Attitude"
vehicle = "demo-orbit"      # only needed with several vehicles
size = [700.0, 520.0]
```

Only dashboard pages pop out. The Plots page stays in the main window.

## More than one vehicle

One daemon is one vehicle. Give the workstation several:

```
downrange-ui --connect 127.0.0.1:48621 --connect 127.0.0.1:48631
```

A menu in the tab row picks the vehicle the bars, the Plots page and the pages show. A widget can name the vehicle it draws, by mission name or by number from 1, so two vehicles or two stages sit on one page:

```toml
  [[page.widget]]
  kind = "stat"
  vehicle = "demo-rocket"
  channel = "baro.alt"
```

`examples/layouts/two-vehicles.layout.toml` does this with the rocket and the satellite. Each mission file needs its own pair of ports. There is no time alignment between vehicles: each widget shows its own vehicle's clock.

## The file

```toml
theme = "dark"              # or "light"

[[page]]
name = "Power"
columns = 4                 # equal columns across the page, 1 to 12
row_height = 150            # points

  [[page.widget]]
  kind = "gauge"
  channel = "eps.vbat"
  min = 6.5
  max = 8.5

  [[page.widget]]
  kind = "plot"
  channels = ["eps.vbat", "eps.i_solar"]
  span = [3, 2]             # columns wide, rows tall
  window_s = 600
  priority = 2              # 1 stays longest when the window is small, 3 goes first
```

A page can go in a drop-down on the tab row instead of having a tab of its own:
`menu = "Channels"` on each page that should share it. Use it for detail pages an operator opens
now and then, so the tabs that matter during a test stay few. The templates put each
subsystem's page and "All channels" under "Channels"; imported projects do the same with
Fluids, Power, Alarms and All channels when there are two or more of them.

Widgets fill the grid left to right, top to bottom, each in the first free space it fits.

## Widget kinds

| Kind | Shows | Keys |
|---|---|---|
| `value` | One number, large, coloured by its limit level. State names in place of numbers when the channel has them. | `channel`, `unit` |
| `gauge` | A dial with the limit bands drawn on it. | `channel`, `min`, `max`, `unit` |
| `light` | A status light: green, amber or red from the channel's limit level. Grey until the channel has data. | `channel` |
| `table` | Name, value, unit and level for a list of channels. | `channels` |
| `stat` | One number over a sparkline of its recent history. | `channel`, `unit`, `window_s` |
| `bar` | A horizontal bar against the channel's range, limit bands marked. | `channel`, `min`, `max`, `unit` |
| `timeline` | The planned sequence on a fixed axis, every step named with its planned time before it happens, and a line at now moving along it. Underneath, what the state channel really did. Without a sequence, the state channel alone. See [operations time](20-operations-time.md). | `channel`, `x_range`, `window_s` |
| `plot` | Line plot against time from T-0 (or vehicle time). Axes are labelled with what they measure and the channel's unit. The scale is fixed: `min`/`max`, or else it grows to fit the run and never shrinks back. One channel: its limit lines are drawn with their values. The sequence's steps are dotted lines. `values = true` lists the channels and their newest values beside the plot. | `channels`, `x_range`, `window_s`, `min`, `max`, `log`, `values` |
| `alarms` | Channels outside limits now, then the log of changes. | |
| `status` | The overview: one tile per page with the worst limit state on it and the channels out of limits, out-of-limits pages first. In limits, a tile is grey and says so. Click a tile to open its page. Pages with a `status` widget of their own don't get a tile. | `channels` (page names, to show only those) |
| `log` | The run log, as a terminal shows it: every alarm and return to limits (from the daemon's own log, so a replay gives the same lines), each sequence step as it started, procedure ticks and notes from the as-run record, and link trouble (frames that failed CRC or decoding, never arrived, or were dropped, and silences of 2 s or more), timestamped to the hundredth, newest at the bottom. Filters for alarms, steps, procedure and link; "copy" puts the lines shown on the clipboard as tab-separated text. Link trouble is what this console has seen since it connected. | |
| `attitude` | A 3-D body turned by a quaternion, with roll, pitch and yaw, and the parts you give it moved by their channels. Drag to orbit, scroll to zoom. | `quat = [w, x, y, z]` or `angles = [roll, pitch, yaw]`, `model = "rocket"`, `"satellite"`, `"axes"`, `"none"`, or a path to your own `.stl` or `.obj` file, and `[[page.widget.part]]`, `[[page.widget.vector]]` (see "Parts that move") |
| `map` | Ground track. With `tiles`, over satellite imagery kept in the workspace. Without, a plain grid in metres that says it is only a grid; a track spread over more than about 40 km goes on a world map with coastlines instead. The view is `centre` and `radius_m`, or fitted to the data. It shows north, a scale bar, the vehicle as an arrow along `heading` (or along its last stretch), and the last fix's distance and bearing from `station` (else `centre`, else the first fix) with its age, in the warning colour from 30 s. `color_by` paints a channel along the path, blue for low to red for high, with a legend in its unit. `lap` and `lap_timer` mark the start/finish line and sector starts and fade laps before this one. `impact = true` adds the impact point (below). `predict` and `footprint_el` show an orbit on a world map (below). Corners are numbered T1, T2 and so on where `color_by` is lowest on the reference lap, the same numbers the lap chart uses. Analysing: scroll zooms, drag pans, double-click resets, and the pointer shows coordinates, the nearest fix's time and painted value, and marks that moment in every plot. | `lat`, `lon`, `alt`, `station`, `tiles`, `centre`, `radius_m`, `window_s`, `color_by`, `heading`, `lap`, `lap_timer`, `sectors`, `impact`, `predict`, `footprint_el` |
| `laps` | Laps compared by distance round the lap. A list of laps with lap and sector times and, with room, each lap's gap to the best, the fastest in purple. Lap A (the lap being driven, or the last) against lap B (the fastest other lap): the time gained or lost at every point, then each channel for both laps, the lowest point through each corner marked T1, T2 (as on the map) with both laps' values. Each strip's name and range sit in a line above its trace. Analysing: click a lap for A, right-click for B; the pointer reads both laps at that point and marks it on the map and in the plots. | `lat`, `lon`, `lap`, `lap_timer`, `channels` (the first is the one corners are found on, usually speed), `sectors`, `window_s` |
| `horizon` | An attitude indicator: sky over ground, pitch ladder, bank scale, heading tape. | `quat`, or `angles = [roll, pitch, heading]` |
| `sky` | A sky plot from a ground station: north up, zenith in the middle, the pass drawn so far with earlier passes faint. Marks where the newest pass rose (AOS), its highest point and where it set (LOS), and lists their times, azimuths and how long it has been in view. An antenna parked at 0 degrees counts as below the horizon. | `angles = [azimuth, elevation]` |
| `clock` | Clocks from the console's list, or the ones named. | `clocks = ["dwell", "next"]` |
| `trajectory` | The flight in 3-D, east, north and up from the pad (the `station`, else the first fix), one scale on all three axes, with a ground shadow; or from the side, height against distance from the pad along the flight (`side = true`, or switch while analysing). Marks the pad, apogee, each change of the state `channel`, and the vehicle, with its axes when `quat` is set. `impact = true` adds the impact point. | `lat`, `lon`, `alt`, `channel`, `station`, `quat`, `side`, `impact` |
| `globe` | The Earth as a picture (Natural Earth II), the orbit path, the ground track, and the vehicle. Operating, it turns to keep the vehicle facing you; analysing, drag turns it. `predict` and `footprint_el` as on `map` (below). | `lat`, `lon`, `alt`, `quat`, `predict`, `footprint_el` |
| `camera` | The newest frame from a camera. Says FROZEN, with how long, when frames stop. | `source`, `fps` |
| `schematic` | A P&ID: tanks, valves, pumps, pipes and sensors bound to channels. Read-only. | `grid`, `[[page.widget.item]]` |
| `text` | A fixed note. | `text` |

`channels` takes names or a pattern ending in `.*` for every channel of a packet: `channels = ["eps.*"]`.

### Laps

![The Formula SAE template's Laps page: the list of laps with sector times and gaps to the best, the lap being driven against the fastest lap, and speed painted round the track with its corners numbered](img/laps.png)

A lap runs from where the `lap` counter goes up to where it goes up again. The data before the first crossing (the out lap from the pits) isn't a lap. When the car also sends its own time into the lap (`lap_timer`), the crossing is timed from it: the timer in the packet that shows the new lap number says how long ago the line was. Without it the crossing is the time of that packet, so a counter sent twice a second times laps to half a second. Distance round a lap is the sum of the straight lines between fixes, and two laps are compared by share of the lap, so laps of slightly different length line up. A complete lap with a gap of more than 1.5 s in its fixes says "gap in the fixes" and isn't used as the fastest lap. Sectors split each lap at `sectors`, shares of its length, `[0.333, 0.667]` by default. Values are always samples; nothing is smoothed or filled in between them.

### Impact point

![The rocket template's Recovery page under the drogue: the ground track with the impact point and its trail, the flight from the side, and in three dimensions](img/recovery.png)

`impact = true` on a `map` or `trajectory` works out where the vehicle would come down from its last fix, and shows how that prediction moved: a red cross now, red dots before. It's a calculation on measured positions, and says which model it used:

- **vacuum**: no thrust and no air from now on, constant gravity, flat ground at the pad's height. This is the range-safety convention. It lands further out than a real rocket, which loses speed to drag.
- **steady descent**: when the vehicle has been sinking at a near-constant rate for 3 s (under a parachute), it keeps that rate and its present drift over the ground.

Velocity comes from two fixes at least 0.5 s apart, so a 1 Hz GPS gives one new impact point a second. With fewer fixes, on the ground, or across a gap in the data, there's no impact point and the widget says why. There's no uncertainty footprint yet: that needs the receiver's own velocity accuracy, which most flight computers don't send.

### Orbit prediction and footprint

![The orbit template: the globe turned to the spacecraft, with the ground that sees it and the next revolution dashed; the ground track on a world map](img/template-satellite.png)

`predict = true` on a `globe` or `map` works out the orbit from the last fixes and draws the next revolution, dashed. It needs `alt`. Velocity is the slope at the newest fix of the parabola through it and two fixes about 10 s and 20 s back, in the Earth-fixed frame; adding the Earth's turning gives the inertial velocity. From that state come the numbers printed with it: perigee and apogee (or one height when they are within 2 km), inclination, period, revolutions a day and inertial speed. The path ahead is a two-body propagation: no drag, no J2, no Sun or Moon. Over one revolution in low orbit, J2 alone moves the real track a few tens of kilometres from the dashed one.

These are osculating values: the two-body orbit through one state. Perturbations swing them round the orbit, so a circular orbit can read a perigee 10 to 15 km under its apogee. A perigee under 100 km is not called an orbit: the widget says "not in orbit" and draws no path.

`footprint_el = 10` outlines the ground that sees the spacecraft at least 10 degrees above the horizon, in green, round the point under it, and prints how many kilometres across that is. It's the textbook circle for a sphere: no terrain, no antenna pattern.

There are no TLEs, no Sun and no terminator: the vehicle clock is not tied to UTC, and the prediction needs neither.

Every widget takes `vehicle` (above).

### Operate and analyze

The console has two modes, switched in the tab row.

- **operate** (the default): nothing on a page moves except the data. Plots don't pan, zoom or scroll, 3-D views don't turn, and the page fills the window exactly, so nothing scrolls either. A plot's time axis is fixed by the layout (`x_range`) or fills from the left and then moves on, like a strip chart. Every axis says what it measures.
- **analyze**: the time under the pointer in one plot is marked in all of them, and on maps, lap charts and side views; pointing at a map, a lap chart or a side view marks that time in the plots too. Values, gauges, tables and the readings beside plots show the data at that moment, and the pointer line says when it is (T+26.52 s). Click a plot to keep the moment there when the pointer leaves; click again to move it, Esc to let go. 3-D views turn and zoom, maps pan and zoom, lap charts take a pick of laps, and "Time range" in the tab row sets one range for every plot and timeline. For looking back at data, not for running a test.

### Status, detail and alarms

**Every tab shows its page's state.** A dot in amber or red before a page's name means a channel on that page is past warn or alarm. A drop-down shows the worst of its pages. The `status` widget shows the same for every page, as tiles.

**Click a value for its detail.** A click on a value, gauge, lamp, stat or bar, or on a row of a table, opens a window for that channel. It shows its reading and limit level, when the last sample came, its limits (and how many samples must agree), the low, high and mean over the last ten minutes kept, a plot of those ten minutes with the limit lines, and its last limit changes. It follows the playback bar like everything else. Not in edit mode, where a click picks the widget up.

**Alarms stay until acknowledged.** The band across the top lists each alarm until someone presses Acknowledge, even after its channel is back in limits ("back in limits"), so a limit crossed for a second while nobody was looking is still there to see. An alarm that gets worse (warn to alarm) has to be acknowledged again. Shelve 15 min hides one from the band for 15 minutes; it is still recorded, and the band says how many are shelved. Acknowledging and shelving go into the as-run record and the run log. This is how ISA-18.2 and the COSMOS Limits Monitor treat alarms. The daemon still decides what is out of limits; acknowledging changes only what this console shows.

**Stale data is marked.** When every channel a widget reads has stopped while the rest of the stream carries on (a sensor unplugged, a packet no longer sent), the widget gets a dashed edge and says how long: "no data for 16 s". In a table, a stopped row is greyed and says the same where its bar goes. A channel counts as stopped after three of its usual gaps between samples, and never before 2 s, so a 1 Hz GPS isn't flagged between fixes. When nothing arrives at all, the line at the top of the page says so instead.

**Go/no-go poll.** "poll" in the tab row opens the flight director's round of the room: every page is a station, with what this console sees on it (in limits, or how many channels are past warn or alarm) beside GO and NO GO. The answer is the station's, not the console's. The window adds them up ("3 of 4 go", "ALL GO", or "NO GO:" and who), and every answer goes into the as-run record. "New poll" clears them for the next step.

**Wall display.** More, Wall display (or W) shows the page alone, a third larger, with the clocks and the alarm band but without the tabs, the procedure, the playback bar or the health bar: for a screen the room reads from across it. W or Esc leaves.

**Snapshots.** "snapshot", beside the note box in the procedure panel, saves a picture of the window as a PNG beside the as-run record (`<record>-snapshot-1.png` and on) and adds a line to the record naming the page and the file, like a notebook entry in Open MCT. It needs a workspace folder; the browser version doesn't have the button.

### Playback

The bar along the bottom moves the whole display through the data kept in memory. Every page follows: plots, values, maps, lap charts, the sky plot, the sequence and the mission clocks all show the moment the bar is at.

- The pause button, or Space, holds the display at this moment. Play then plays it back at the speed picked (0.25x to 16x). Reaching the newest data goes back to live.
- Click or drag on the bar to go to any moment. Ticks mark T-0 (accent colour), each step of the sequence (grey) and each limit crossed (amber for a warning, red for an alarm). Pointing at a tick names it; clicking on one goes to it exactly.
- Held, the left and right arrow keys step back and forward a second, ten with Shift.
- LIVE follows live data again.

Telemetry keeps arriving and being recorded the whole time. The limit band across the top stays live, so an alarm can't hide behind a hold, and a band says the display is held or playing back. The bar moves the display only. A replay file's own reading speed, pause and skip are in the "File" menu in the tab row.

When no telemetry has arrived for 2 s, the page says so in a line at the top. Widgets keep showing the last value.

## Display units

`unit = "ft"` on a `value` or `gauge` shows a channel stored in metres as feet. On a `plot` it draws every channel that converts in that unit, so a TeleMetrum's height in metres and a Blue Raven's in feet share one scale; a plot without `unit` whose channels are in different units of one quantity is drawn in the first channel's. On a `table`, `unit` is a list, `"ft, ft/s, g"`: each row in the first one its unit converts to. The stored data and the recording don't change. Known units:

- length: `m km cm mm ft mi nmi`
- speed: `m/s km/s km/h ft/s mph kn`
- acceleration: `m/s^2 g`
- pressure: `Pa kPa MPa bar psi atm`
- angle: `rad deg`, rate: `rad/s deg/s rpm`
- force: `N kN lbf`, mass: `kg lb`
- temperature: `K degC degF`

If the pair isn't known, the widget shows the value in the channel's own unit, labelled with that unit. There is no unit checking anywhere else.

## Maps, 3-D and the orbit views: what they are

![The sounding rocket template: 3-D trajectory, ground track and altitude](img/template-rocket.png)

- The globe and a world-scale map show one picture of the Earth built into the binary: Natural Earth II, public domain, 2048 x 1024, shaded relief coloured by land cover. It is a painted map, not a photograph: no clouds, cities or fields. A map closer in than about 2000 km across in a 500-point widget would blow it up past four screen points to a pixel, so there the picture is left off and the coastlines drawn instead.
- Without `tiles`, a local map's ground is a grid in metres, or for a track spread wider than 40 km the Natural Earth 1:110m coastlines (5,127 points). There are no borders, cities or terrain, and at 1:110m a launch site is a dot near a rough coast.
- With imagery, the map draws it under the track. See "Map imagery" below.
- The 3-D views are line drawings projected in plain code. No GPU scene, no lighting, no vehicle CAD models. The "rocket" and "satellite" bodies are simple wireframes.
- The globe treats the Earth as a sphere and draws what the telemetry says: latitude, longitude, altitude. With `predict` it propagates two-body from the fixes, and with `footprint_el` it outlines the ground that can see the spacecraft. It does not read TLEs, predict passes over a station, or draw the Sun and the terminator.
- The trajectory view uses a flat local frame. Past a few tens of kilometres from the first point it is wrong.

## Map imagery

A map draws satellite imagery kept on this computer. The console never downloads anything to draw it, so a map works the same with no network: at a test site, in a field, on a plane.

**Where it comes from.** `tiles` on a `map` names it:

- a PMTiles pack (`imagery.pmtiles`): a whole tile set in one file, the open format from Protomaps;
- a folder of `z/x/y` tiles (`.jpg`, `.png` or `.webp`) in the usual web-map layout, with an optional `source.toml` giving `credit`, `licence`, `zoom` and `scheme = "tms"` for folders numbered from the south;
- the name of something in the imagery library.

A map with no `tiles` uses whatever in the library covers where the vehicle is (or the map's `centre`), the sharpest first. The library is a folder: `~/Library/Application Support/downrange/imagery` on a Mac, `%APPDATA%\downrange\imagery` on Windows, `~/.local/share/downrange/imagery` on Linux, or `DOWNRANGE_IMAGERY`. The credit the imagery asks for is drawn on the map.

**Your own imagery.** QGIS (Generate XYZ tiles), `gdal2tiles` and most tile tools write a `z/x/y` folder; `pmtiles convert` turns an MBTiles file into a pack. Point `tiles` at it, or add it to the library: More, Map imagery..., then "Add", or drop it on that window. Drone orthomosaics work the same way once tiled.

**Downloading an area.** More, Map imagery... sets a centre, a radius and a zoom range, shows how many tiles that is and roughly how big, and downloads it into the library with a progress bar. Sources: USGS The National Map orthoimagery (the United States, about 1 m per pixel at zoom 16, public domain), Sentinel-2 cloudless 2016 by EOX (worldwide, about 10 m per pixel, CC BY 4.0), or a tile server of your own whose terms let you keep tiles. It refuses OpenStreetMap's tile servers, whose policy forbids downloading areas.

The download is the only network use in Downrange, and the console doesn't do it itself: it runs `downrange-tiles`, a separate program shipped beside it. The same program works from a terminal, for areas or for a corridor along a route:

```
downrange-tiles fetch --source usgs --around 38.5758,-121.7331 --radius-km 1 --zoom 12-16 --out site.pmtiles
downrange-tiles fetch --source usgs --along route.csv --buffer-m 2000 --zoom 6-10 --out route.pmtiles
downrange-tiles fetch --source "https://tiles.example.org/{z}/{x}/{y}.jpg" --credit "Imagery: Example" ...
downrange-tiles pack <tile folder> site.pmtiles
downrange-tiles info site.pmtiles
```

`--estimate` prints the count and size and stops. A corridor fetches only the tiles within `--buffer-m` of the route: 186 tiles for 2 km either side of the solar template's 663 km at zooms 6 to 10, where a box round the route would need thousands. `deny.toml` allows an HTTP client in `downrange-tiles` only, so nothing else can grow one unnoticed.

**Sizes.** A 256-pixel satellite tile is about 20 kB as the server sends it. One square kilometre at zoom 16 (about 1.8 m per pixel at 40 degrees latitude, a tile 470 m across) is about 5 tiles; each zoom level out quarters the count. The templates' packs are re-encoded as WebP at quality 70 by `scripts/build-template-imagery.sh`, about 46% of the JPEG size, and come to 2.6 MB for all seven map templates together. Identical tiles (open sea, blank edges) are stored once in a pack.

**In the browser version** a template's pack is fetched whole from `tiles/<template>.pmtiles` beside the page; `scripts/build-site.sh` copies them there. The browser has no imagery library and no downloads.

**The Earth.** The globe and world-scale maps use one picture built into the program: Natural Earth II, public domain, 2048 by 1024 (see `apps/downrange-ui/assets/earth`).

## The orbit demo

```
downrange demo --scenario orbit
```

A simulated satellite: circular 500 km orbit, 51.64 degrees, with the J2 drift of the orbit plane, sped up 60 times. It exists to exercise the map, globe and attitude widgets. It is not an orbit model you should trust for anything: spherical Earth, no drag, no eccentricity.

## Your name on it

```toml
downrange_layout = 1           # the layout format. This build reads 1

[brand]
name = "ACME SPACE"         # replaces "Downrange" in the top bar and window titles
logo = "logo.png"           # PNG or JPEG, shown before the name
accent = "#ff8a3d"          # selected tabs, sliders, flowing pipes
```

The same three settings are at the top of the "view" window. Nothing in the window says Downrange once a name is set. `downrange-ui --version` still does.

File paths in a layout (logo, fonts, 3-D model, camera file) are relative to the layout file. A console is then a folder you can copy: layout, logo, model. Save layout writes them back as absolute paths.

## Schematics (P&ID)

```toml
  [[page.widget]]
  kind = "schematic"
  span = [7, 6]
  grid = [100.0, 62.0]              # your own drawing units: width, height

    [[page.widget.item]]
    kind = "tank"
    at = [22.0, 33.0]               # centre
    size = [14.0, 22.0]
    label = "LOX"
    channel = "prop.lox_level"      # fill level, between min and max (default 0 and 100)

    [[page.widget.item]]
    kind = "valve"
    at = [32.0, 50.0]
    channel = "prop.lox_mv"         # open when not zero, or when equal to open_when
    label = "LOX-MV"

    [[page.widget.item]]
    kind = "pipe"
    points = [[22.0, 44.0], [22.0, 50.0], [42.0, 50.0]]
    channel = "prop.lox_mv"         # drawn as flowing when not zero
```

| Item | Drawn as | With a channel |
|---|---|---|
| `tank` | A vessel. | Filled to the value. Colour from the channel's limit level. |
| `valve` | A bow tie. `vertical = true` for a vertical line. | Solid green when open, outline when closed, amber when there is no data. The state name is written beside it. |
| `pump` | A circle with an arrow. | Lit when not zero. |
| `engine` | A nozzle. | A flame when not zero. |
| `pipe` | A line through `points`. | Thick and in the accent colour when not zero. |
| `sensor` | A boxed live value. | Coloured by limit level. |
| `label` | Text. | |

What this is, today:

- A drawing bound to channels. It is **read-only**. Nothing on it can be clicked to open a valve, and Downrange has no path to send a command. That is a decision, not an oversight: a console that commands hardware needs authorization, interlocks and an audit trail that have each been validated, and none of that exists here.
- "Flowing" means the channel you bound is not zero. Nothing computes flow from valve positions.
- Placed by typing coordinates in the layout file. There is no drawing editor, and no import from a CAD or P&ID tool.
- A small symbol set. No check valves, regulators, relief valves, filters, heat exchangers, instrument bubbles or ISA line types yet.

## System diagrams

```toml
  [[page.widget]]
  kind = "system"
  system = "../../systems/demo-loop.system.toml"
  span = [7, 6]
    [page.widget.place]         # where each component sits on this diagram, by id
    TK1 = [8.0, 8.0]
    P1 = [34.0, 8.0]
```

This widget draws a system definition (`14-system-definition.md`): its components, ports and connections. The positions belong to the diagram, so the same system can be drawn several ways. Components with no position are placed on a grid.

Each box shows the state of the **data** bound to it, which is not the health of the hardware:

| Shown | Means |
|---|---|
| thin grey outline | nothing is bound to this component |
| dashed outline, NO DATA | a bound channel has never arrived |
| grey, STALE | a bound channel stopped arriving more than 2 s ago |
| red, INVALID | a bound channel is not a number |
| outline in the text, amber or red colour | the worst limit level of its channels |
| an amber diamond | a model-based check that involves this component is firing. A separate question, a separate mark |

Under each box: every bound value, and what the model expects when a check supplies it. Line styles say what a connection is: solid for material, heavy grey for mechanical, dashed for electrical, dotted for signal and logical.

### Editing a system

In the page's edit mode (E) the diagram becomes an editor, labelled EDITING:

![The diagram in edit mode](img/loop-editing.png)

- `+ pump`, `+ valve` and the rest add a component with the usual ports for its type.
- Drag to move, on a grid. Shift-click or Ctrl-click to select several.
- Click a port, then another, to connect them. The kind follows from the ports. A connection that is not valid is refused, and the reason is shown.
- With one component selected: rename it, and bind a channel to a role.
- Delete, Ctrl+D to duplicate (bindings are not copied), Ctrl+Z and Ctrl+Y, 200 steps.
- "find" dims everything that does not match by id, name, type or channel.
- "save system file" writes the definition. Layout, Save layout writes the positions.

Every edit is validated before it is applied. Deleting a component that a check or a requirement names is refused.

How this was tested: the editing operations are unit-tested without a window (`sysedit.rs`), and three tests drive the widget with synthetic pointer and key events: click to select, drag to move with Ctrl+Z, port clicks to connect, a refused connection, the Delete key (`sysview.rs`). The palette buttons, the inspector fields, pan and zoom have **not** been driven by a test or a person. Checks, requirements, ports and parameters cannot be edited in the window yet: edit the file.

The older `schematic` widget still works and is unchanged. It is a drawing with channels on shapes, not a system model, and nothing converts one into the other.

## Cameras

```toml
  [[page.widget]]
  kind = "camera"
  title = "Pad north"
  source = "http://127.0.0.1:8080/stream"     # or a file path
  fps = 15.0
```

Two kinds of source:

- **An MJPEG stream over HTTP** (`multipart/x-mixed-replace`), which many IP cameras and USB camera servers provide. A plain image URL also works and is fetched again for every frame.
- **An image file that another program keeps rewriting.** For an RTSP or H.264 camera, let ffmpeg do the decoding: `ffmpeg -i rtsp://camera/stream -vf fps=10 -update 1 -y /tmp/pad.jpg`, and set `source = "/tmp/pad.jpg"`.

Rules it follows:

- Each camera is read on its own thread. A slow or dead camera cannot stall the interface or the telemetry.
- When frames stop for 2 s, the last one stays up with **FROZEN** and the time since, in red. A picture of the pad must never pass for live when it isn't.
- Only this computer is contacted unless you start with `downrange-ui --allow-remote-cameras`. A layout file is something people pass around. Opening one must not make your computer connect to an address its author chose.
- Frames over 16 MB or 8192 pixels a side are refused. Wide frames are scaled to 1920 before drawing.

### Recording a camera with the data

The widget only shows frames. To keep them, the daemon reads the camera too and records it in the same file as the telemetry:

```
downranged run --mission m.toml --record run.mcap \
  --camera pad=http://127.0.0.1:8080/stream --camera-out video
downranged replay run.mcap --camera-out video
```

with the widget's `source = "video/pad.jpg"`. Then:

- Each frame is recorded on the channel `camera/pad`, as the camera sent it, stamped with this computer's clocks the way telemetry frames are. Both come off one clock, so they stay in step.
- `--camera-out video` keeps `video/pad.jpg` as the newest frame. Live, the widget shows the camera through it, so the camera has one reader, not two. On replay, each frame is written when the replay reaches its time, so the picture follows the plots, pauses with them and jumps with a skip.
- `--camera` can be given more than once. `--camera-fps` (default 10) caps frames a second per camera. The camera's extra frames are dropped, not queued.
- A frame that doesn't look like a whole JPEG or PNG is dropped and logged. If writing falls behind, frames are dropped and counted in `cam_dropped`, and telemetry recording carries on.
- `downranged export` writes each frame to `camera/pad/` with a `frames.csv` of its `t_rx_s`, the same column the packet CSVs have.

Tested with a simulated MJPEG camera on loopback: frames are recorded at the capped rate, in order, between telemetry frames, and the replay writes the frame due at each point. Not tested with a real camera yet.

Sizes: a 640 x 480 JPEG is tens of kilobytes. At 80 KB a frame, 10 a second is about 3 GB an hour. Replay reads the whole recording into memory, so long runs with video need the memory, or a lower `--camera-fps`, or a smaller picture (ffmpeg's `-vf scale=640:-1`).

A replay that's paused shows FROZEN on the picture after 2 s, as a live camera that stops would. The picture is still the one for the paused moment.

What it does not do: no RTSP, H.264 or HTTPS by itself (bridge with ffmpeg as above), no audio, no video file out. Frames are matched to telemetry by the time they arrived, not by vehicle time, so a camera's own delay, which can be a few hundred milliseconds for an IP camera, is in the recording as it was live.

## Your own 3-D model

```toml
  [[page.widget]]
  kind = "attitude"
  quat = ["att.qw", "att.qx", "att.qy", "att.qz"]
  model = "examples/models/rocket.stl"
```

STL (binary or text) and Wavefront OBJ load. Export one from your CAD tool. The model's own x, y, z are used as the body axes, so export it in body axes. It is centred and scaled to fit.

It is drawn as lines, not as a shaded solid: outline edges, edges where the surface bends by more than 25 degrees, and the silhouette of curved surfaces from where you look. No hidden-line removal, no colours, no textures. Moving parts are added as parts, below. Limits: 256 MB file, 4 million triangles, 60,000 edges drawn (a larger model is sampled, and the widget says so). A file that does not parse shows the reason and the built-in rocket.

## Parts that move

An attitude widget can carry the vehicle's own parts: fins on servos, canards, airbrakes, fairing halves, a parachute, a camera. Each is drawn where you put it, turned or slid by its channel, and lit when its system is on. A list at the right of the view gives each one's reading and ON or off at the moment you're looking at, so in analyze mode, pointing at a plot shows what every part was doing then.

```toml
  [[page.widget]]
  kind = "attitude"
  quat = ["fc.qw", "fc.qx", "fc.qy", "fc.qz"]

  [[page.widget.part]]
  name = "Fins"
  shape = "fin"
  at = [0.14, 0.0, -0.9]          # root on the body, at the tail
  size = [0.3, 0.0, 0.32]         # span, thickness, root chord
  copies = 4                      # round the long axis
  channels = ["fc.servo1", "fc.servo2", "fc.servo3", "fc.servo4"]
  move = "turn"                   # about its span, x
  pivot = [0.14, 0.0, -0.74]
  input = [1000.0, 2000.0]        # servo pulse, microseconds
  output = [-20.0, 20.0]          # degrees

  [[page.widget.part]]
  name = "Airbrakes"
  shape = "plate"
  at = [0.12, 0.0, -0.35]
  size = [0.0, 0.1, 0.16]
  roll = 45.0
  copies = 4
  channel = "fc.airbrake"
  move = "slide"                  # outward, x
  input = [0.0, 100.0]
  output = [0.0, 0.12]
  active = "> 5"

  [[page.widget.part]]
  name = "Parachute"
  shape = "cone"
  at = [0.0, 0.0, 1.35]
  size = [1.0, 0.0, 0.3]
  channel = "fc.state"
  move = "show"
  active = "MAIN"                 # a state name

  [[page.widget.vector]]
  name = "velocity"
  channels = ["nav.vx", "nav.vy", "nav.vz"]
```

**Where things go.** Positions and sizes are in the vehicle's units. On the built-in rocket that's its own: radius 0.14, tail at z = -0.9, nose tip at z = 1.0, z up the long axis. With `model` a file, they're the file's own units, so a part exported from the same CAD assembly lands where it was drawn. With `model = "none"` the parts are the whole vehicle, in any unit you like (millimetres are fine), and the view fits them.

**Shapes.** `box` (centred), `cylinder` and `cone` (standing on their base, x is the diameter), `fin` (root on the z axis from 0 up to the chord, spanning +x, a swept tip), `plate` (lying across x, facing out along +x, from z = 0 up), `ring`, or a `.stl` or `.obj` file. `arc = 180` draws half a cylinder, cone or ring, centred on +x: a fairing half. `roll` turns the part, and everything it does, about the long axis. `copies` repeats it evenly round that axis, and `channels` gives each copy its own.

**Moving.** `move = "turn"` turns it about `axis` (default x, a fin's span) through `pivot` (default `at`) by the value in degrees. A channel in rad is turned into degrees. `move = "slide"` moves it along `axis` (default x, outward) by the value. `input` and `output` map the value first, held at the ends: servo microseconds to degrees, 0 to 100 % to a distance. With `active` and `output` but no `input`, the part rests at the first output and goes to the second while active. `move = "show"` draws it only while active, `"hide"` only while not. `"fixed"`, the default, doesn't move.

**On and off.** `active` is when the part counts as on: `"> 0.5"`, `">= 1"`, `"< 0"`, `"== 3"`, `"!= 0"`, a bare number, or a state name such as `"DEPLOYED"` (letter case doesn't matter). An active part is drawn thicker, in green or its own `color`, and listed as ON. A part with no sample yet is drawn dim, at rest.

**Arrows.** `[[page.widget.vector]]` draws an arrow from the vehicle: velocity, acceleration, a force. `channels` are its x, y and z. `frame = "world"` (the default) is the frame the attitude is measured from, usually the pad's with z up; `frame = "body"` turns with the vehicle. The largest seen in the window is drawn full length unless `full` sets it. Past a third more than `full`, the arrow stops growing and its label gets a "+". `at` moves its start, in the vehicle's units.

**Without a quaternion.** `angles = [roll, pitch, yaw]` in degrees (or rad) turns the vehicle instead. With neither, it's drawn upright, which suits a servo or deployment test on the bench.

**In the widget window.** Layout, Edit this page, then edit on the widget: Add part offers movable fins, canards, airbrakes, fairing halves, a parachute, a camera, a servo horn, a box or your own model file, each placed on the built-in rocket. Set its channel, then adjust where it sits and which way it moves while the data plays. A part that can't work says why there, as it would on loading.

**From an import.** When a log has an attitude and columns named for these systems (`servo1` to `servo8`, `fin`, `canard`, `airbrake`, `fairing`, `chute`, `parachute`, `drogue`, `camera`), the import puts them on its attitude view, with the rest of the rocket as parts too, and velocity as an arrow when there are three speeds named for x, y and z. A flight state with a phase named for a parachute shows the parachute in it. Whole words only: `final_alt` isn't a fin. Servo columns in microseconds (or reading between 800 and 2200) are mapped 1000 to 2000 to -20 to 20 degrees; others are taken as degrees. Check that, and which way each part moves, against your rocket. `examples/active-rocket` is a made-up flight that uses all of this.

What it doesn't do: no shaded solids, no collisions between parts, no forces worked out for you (give the arrow channels you've measured or estimated), and the view doesn't know your control law, only the channels. A turn is about one axis; a part that moves two ways needs two parts.

## How it looks: the `[ui]` table and the view window

More, View settings in the tab row (or V) opens a window with every setting below. They apply at once and Layout, Save layout writes them out.

```toml
[ui]
top_bar = true              # mission name, connection, phase
health_bar = true           # link, recorder and memory counters
tabs = true                 # page tabs. Hidden: PageUp/PageDown change page, V opens the view settings
banners = true              # notes above a page
titles = true               # widget titles
hints = true                # "drag to turn" and the like
channel_panel = "auto"      # auto, always, never: the side panels of the Plots page
analysis_panel = "auto"
scale = 1.0                 # whole interface, 0.6 to 2.5. Ctrl + and Ctrl - also work
text_scale = 1.0            # dashboard text, 0.7 to 2.0
font = "/path/to/font.ttf"  # proportional text. .ttf or .otf
mono_font = "/path/to/mono.ttf"   # numbers
language = "en"             # en or ko
rounding = 6.0              # widget corners, points
gap = 8.0                   # space between widgets
min_column_width = 170.0    # see "Window size" below
max_column_width = 900.0
scroll = false              # true: a page too big for the window scrolls instead of leaving widgets out
series = ["#64aaff", "#f09646"]   # plot line colours
units = ""                  # "", "metric" or "imperial": see below

[ui.colors]                 # any of: text dim good warn bad panel grid track land background
panel = "#101418"
good = "#3ddc84"
```

`units` shows every channel in one system. `"metric"` reads ft as m, ft/s as m/s, degF as degC, psi and atm as kPa, lbf as N and lb as kg. `"imperial"` goes the other way. Both read mV as V and mA as A. `""` shows each channel in the unit it was recorded in. A widget's own `unit` always wins. Limits are converted with the value, so a 500 ft alarm still trips at 500 ft. Only the display changes: the recording, derived channels and limits in the mission file stay in their own units. Settings, Units sets it too. An imported layout sets it when the files mix metric and imperial, or have millivolts.

`downrange-ui --kiosk` starts full screen with the bars, banners and hints off. F11 toggles full screen.

Every number is pulled into its range when the file loads, and an unknown key, colour name or language is an error with the reason. A font file is parsed before it is used; one that does not parse is refused with a note and the built-in font stays.

Changing `warn` and `bad` changes what amber and red mean on your console. Nothing stops you from making them the same colour. Don't.

### Language

English and Korean. Translated: the dashboard pages, the tab row, the view and widget windows. Not translated: the health counters, the analysis panel, messages from the daemon, channel names. The Korean was written with this release and has not been reviewed by a second reader.

Korean text needs a font with Hangul. The built-in fonts have none, so the workstation falls back to a system font. If you see boxes, set `font` to a font file that has the glyphs.

## Window size

- The window cannot be made smaller than 640 x 420 points or larger than 7680 x 4320. `--size` and `[[window]] size` are pulled into the same range.
- A page drops columns until each is at least `min_column_width` wide. Six columns at 1600 points become three at 640. A dense page with 12 columns needs a smaller `min_column_width` (the stand console uses 100), or it will show 8 on a 1600-point window. Widgets that were side by side stack.
- A page never scrolls and never shrinks a widget below the height it can be read at. Each kind has one: 52 points for a value, 100 for a plot, 120 for a map, 140 for a schematic, more with a bigger `text_scale`. When the window can't give every widget its height, widgets are left out until the rest fit: `priority = 3` first, then 2, never the last one. Within a priority, a widget that is already too short goes before one that isn't, and later widgets before earlier ones. The widgets left grow into the room. A line under the page names what was left out, and clicking a name opens that widget in its own window. Widening the window brings them back.
- Defaults: priority 1 for value, gauge, light, stat, bar, clock, horizon, alarms and status; 3 for text and log; 2 for the rest.
- In edit mode the page says which widgets would be left out at the current window size and outlines them, and "add widget" is off until something is removed or made smaller.
- `scroll = true` under `[ui]` (Settings, "Let pages scroll") turns this off: nothing is left out and a page taller than the window scrolls, with no row shorter than three quarters of `row_height`.
- The built-in templates fit whole in a 1440 x 900 window and keep every priority 1 widget at 1024 x 640. A test checks this.
- Columns stop growing at `max_column_width`, and the page is centred, so a very wide monitor does not stretch every widget.
- Small widgets drop their padding, title, axes and legend before their content.
- On the Plots page the analysis panel hides below 1250 points and the channel list below 820, unless set to "always". The top bar wraps and the health bar scrolls sideways.

![The same console at the smallest window size](img/console-small.png)

## Compared with Grafana

Grafana is the dashboard tool most people know, so it was the reference. It is a web application in front of databases. Downrange is one desktop program in front of one live stream. They overlap less than it looks.

Taken from it:

- View mode and edit mode in the same window, with panels moved and resized in place.
- A grid that reflows to the window.
- One time range for the whole dashboard, and a time cursor shared between panels.
- Annotations on time plots (here: limit changes and monitor events, automatically).
- Thresholds drawn on the panel (here: from the limits in the mission file, so they cannot disagree with the alarms).
- Stat, bar gauge and state timeline panels.
- Kiosk mode.
- Dashboards as text files you keep in version control.

Not taken, and missing here:

- Template variables, repeated panels and per-panel queries. A Downrange widget names channels directly.
- Transformations and a query language. The nearest thing is a derived channel in the mission file.
- Alert routing: notifications, contact points, silences. Downrange shows limit state and logs changes. It notifies nobody.
- A plug-in ecosystem for panels and data sources, users, teams, sharing links, a web browser client.
- Histograms, heat maps, pie charts, logs, traces.

Different on purpose:

- Nothing is queried. Widgets read memory the daemon streams, every frame, with no refresh interval to set. No database or web server has to be installed or kept running.
- It works with no network.
- Maps, 3-D trajectory, attitude with your own model, and the globe are built in.
- Limits are evaluated in the daemon from each sample and replay to the same result. They are not a rule evaluated on a schedule against a database.

No performance comparison with Grafana has been made, and none is claimed.

## Not done

Cameras show live frames only: no video recording or replay. Maps don't pan or zoom, and draw no terrain heights. Schematics are read-only and typed by hand. No hidden-line or shaded 3-D. No undo in edit mode. The Plots page does not pop out. No per-widget colours. No time alignment between vehicles. No template variables. Two languages.
