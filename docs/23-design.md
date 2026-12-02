# How the console looks, and why

Downrange is read by people running a test, a launch or a race, often tired, often from a step back, sometimes outdoors. Its look follows the guidance written for those jobs, not the look of web dashboards. This page says what that guidance is and what the console does with it. Follow it when you add a widget.

## Where the rules come from

- **Process control: ISA-101 and the ASM Consortium.** ANSI/ISA-101.01-2015 is the standard for operator displays in process plants, built on the Abnormal Situation Management Consortium's "High Performance HMI" work (Hollifield, Oliver, Nimmo and Habibi, *The High Performance HMI Handbook*). Its best-known rule: grey surfaces, normal states drawn without colour, and colour kept for what is abnormal, so an alarm is the one saturated thing on the screen. It also asks for values shown against what is good (a bar between limits, not a bare number), and a hierarchy of displays from overview to detail. Its authors are clear that this is more than turning the screen grey: colour is "used consistently, effectively, and sparingly".
- **Space operations: Astro UXDS.** The design system the US Space Force commissioned from Rocket Communications for satellite operations. It fixes six status colours (critical, serious, caution, normal, standby, off), says a status is always colour and shape together so it survives colour blindness, rolls a group up to its worst status, reserves red for what needs action now, and asks for sentence case in its components. Its research found that "inconsistent and unconstrained use of colors" left operators confused and dismissive of colour altogether.
- **Cockpits: B612.** Airbus started a study with ENAC and the University of Toulouse in 2010 on a typeface for cockpit screens, for legibility in poor light, at an angle and under high workload. Intactile DESIGN drew it; Airbus published it as open source in 2017. It is hinted at every size for screens.
- **Mission control software: NASA Open MCT.** Ames' framework, used at JPL as VISTA and on several missions. The lesson taken from it is composition: operators build their own views from plots, tables and imagery, and every view of the same data agrees.
- **Motorsport analysis: MoTeC i2 and AiM Race Studio.** The convention of that world is the time/distance chart: channels stacked against distance round the lap, laps overlaid, a lap list with the best in purple, and a cursor that moves the map and every chart together.
- **Launch companies.** SpaceX's software team describe a "quiet-dark" approach for Dragon's crew displays: with the vehicle nominal, the interface is minimal but still shows overall system status, and off-nominal information is put first. Blue Origin's flight controllers work from Mission Control at the launch site, its operators help build their own mission procedures and displays, and its flight director gives the go for launch only after every vehicle system, procedure and the launch crew are reported ready. Rocket Lab's test and launch sites run PLC-based ground systems whose operator HMIs are written by its own ground systems engineers, the world ISA-101 was written for. Little more is public about any of their screens.
- **Ground systems: COSMOS, SCOS-2000, NASA MCC.** COSMOS's Limits Monitor keeps every item that went out of limits listed until someone dismisses it, and lets known issues be ignored. ESA's mission control systems build everything from a few display types: alphanumeric, graph, mimic (schematic) and matrix. NASA's flight control rooms keep a front wall of shared screens and give each controller a console of two to four monitors.
- **Data visualisation on numbers.** Digits of one width (tabular figures) so that the length of a number shows its size and columns line up; the EU's data visualisation guide and most dashboard type guides say the same.

## What the console does

### Colour

- Surfaces are grey. Dark is a charcoal (27, 30, 35) with panels a step lighter (37, 41, 47) and hairline edges, not black. Light is a mid grey (214, 218, 222) with lighter panels. Both are in `dash::pal()`.
- **Red and amber mean a limit**, and nothing else. Red is alarm, amber is warning. They fill the band across the top, colour the value, the tick on the playback bar and the line in the run log.
- **Normal is quiet.** A channel in limits is drawn in the text colour. The in-limits part of a gauge is grey, not green. "All 9 limited channels in range" is plain text. Green appears only where something is lit on purpose: a lamp, the dot beside LIVE, the ground a satellite can see.
- **Data colours never use red, amber or green**, so a trace can't be read as an alarm. Series go blue, violet, pink, teal, white, periwinkle (darker versions on the light theme).
- **A channel painted along a path** (speed round a lap) uses a ramp that rises in lightness, violet to blue to near white, for the same reason. A fast corner is not an alarm.
- **One accent** marks what is selected or being interacted with: the open tab, a chosen speed, the playback handle. It is an outline and a faint tint, not a block of colour.

### Type

- **B612** for everything: labels, values and messages. Its ten digits are the same width, so figures line up in columns and a changing value doesn't jitter, while "." and ":" stay narrow. That is why the console doesn't use a monospaced face for numbers: in one, `02:53:47` reads as `02: 53: 47`.
- **B612 Bold** for widget titles, and for any readout at 18 points or more, which is meant to be read from across a room.
- **Titles are in sentence case**, as written in the layout. Capitals slow reading and say nothing more.
- Lists that need columns (the limits panel, alarm history, run log) are laid out by measured column widths, never by padding with spaces.
- The website keeps Inter and IBM Plex Mono: it's read, not operated.

### Layout and hierarchy

- Each page should have one main view: the map on a recovery page, the lap chart on a laps page, the globe on an orbit page. Give it the biggest cell.
- Show a value against its limits where there is room (the bar beside a table row, the bands on a plot), not a number alone.
- A status is never colour alone: it comes with a word (WARN, ALARM, CLOSED) or a shape.
- Words on a map or globe sit on a dark backing so they read over any ground.

### Levels: overview, page, detail

ISA-101 asks for displays at four levels: an overview of the whole span of control, the screens an operator works from, detail on equipment, and diagnostics for one sensor. Most consoles only ever build the middle two. Downrange covers them like this:

- **Overview.** Every page tab carries a dot in the colour of the worst limit state on that page, and the `status` widget gives a tile per page, quiet while in limits, out-of-limits pages first. Astro UXDS calls this rolling status up: a group takes its worst member's status.
- **Pages.** What a layout lays out.
- **Detail.** A click on any value or table row opens that channel: reading, limits, the last ten minutes and its limit changes, as Open MCT's "view historical data" does.

### Alarms

An alarm is listed until someone acknowledges it, even back in limits, and has to be acknowledged again if it gets worse (ISA-18.2's states: unacknowledged, acknowledged, back in limits unacknowledged, cleared). It can be shelved for 15 minutes; shelving and acknowledging are recorded. Quiet-dark applies here too: with nothing out of limits there is no band at all.

### Stale data, polls, the wall and the record

- A value that has stopped updating must not read as live. A widget whose channels have all gone quiet gets a dashed edge and its age; a table row is greyed. Open MCT styles stale telemetry the same way through its condition sets.
- The go/no-go poll is the flight director's round of the room. The console shows each station what it sees on that page, but only the station answers.
- Wall display follows ISA-101's level 1 on a wall: the overview the room reads at a distance, larger and without controls.
- Snapshots go into the as-run record with the page they show, as Open MCT's notebook keeps pictures of views with its notes.

### Controls

- Buttons and menus are outlines on the panel colour and lighten when pointed at. They shouldn't compete with the data.
- Things used less sit further right and in menus: Layout (edit, pop out, save) and More (view settings, clocks, feedback).
- The playback bar is the one way to move through time, on every page.

## Adding a widget

- Draw with `pal()`, `series_color()`, `prop()`, `mono()` and `bold()`. Don't write colour values or font sizes in widget code that bypass them.
- If you need a new colour, first ask whether it means something. If it does, it is probably a status, and there are already two.
- Check it on the dark and light themes, and with the outdoors preset (large text, thick lines).

## Sources

- ANSI/ISA-101.01-2015, *Human Machine Interfaces for Process Automation Systems*. Overview: Bill Hollifield, "The High Performance HMI", ISA Interchange, blog.isa.org/the-high-performance-hmi.
- ASM Consortium, *Effective Operator Display Design*, 2nd ed. Summary: "Creating an ASM-compliant HMI goes deeper than screen color selection", Control Engineering.
- Astro Space UX Design System, Status System and Design Compliance, astrouxds.com.
- B612, github.com/polarsys/b612, and its Google Fonts page.
- NASA Open MCT, nasa.github.io/openmct.
- AiM Race Studio 3 Analysis manual (time-distance layout); MoTeC i2, motec.com.au/i2.
- Publications Office of the EU, Data Visualisation Guide, "Fonts for numbers", data.europa.eu/apps/data-visualisation-guide.
- SpaceX software team, Reddit AMA, May 2021 (r/spacex), on "quiet-dark" crew displays.
- Blue Origin, New Shepard first human flight briefing transcript, July 2021, and its ground control software job descriptions.
- Rocket Lab, ground systems instrumentation and controls job descriptions.
- OpenC3 COSMOS documentation, Limits Monitor; ESA EGOS User Desktop (GSAW 2014); NASA MCC-21 coverage (collectSPACE, NASA).
- ANSI/ISA-18.2, *Management of Alarm Systems for the Process Industries*.
