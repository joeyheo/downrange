# Operations time: T-0, the sequence, clocks and procedures

A console in use is mostly about time. When is T-0, what comes next, how long until it, how
long has this step been running, and is the data still arriving. This page is how Downrange
answers those, and the four tables in a layout file that set it up.

## T-0

```toml
[time]
t0 = 25.0                          # planned T-0, seconds of vehicle time
t0_when = "prop.state == FIRE"     # the moment this is first true becomes T-0
period_s = 60.0                    # the run repeats, as a simulator or a cyclic test does
site_zone = "MDT"                  # for the site clock
site_utc_offset_h = -6.0
```

T-0 is planned with `t0`, or with `t0_utc = "2026-06-24T15:17:16Z"` for a countdown to a real
launch time. With `t0_when`, T-0 moves to what really happened: if ignition is 0.3 s late, the
clocks and the plots count from the real ignition. The time is the timestamp of the sample that
showed it, not the moment the screen noticed.

Plots and the timeline then read T-30, T+0, T+120 instead of vehicle seconds.

## The planned sequence

```toml
[[sequence]]
name = "Pressurise"
at = -15.0                          # seconds from T-0
when = "prop.state == PRESS"        # what shows it has started. Without it: on time

[[sequence]]
name = "Built-in hold"
at = -600.0
duration_s = 600.0
hold = true
```

The `timeline` widget draws the whole sequence before it happens, every step with its name and
planned time, and a line at now that moves along it. A step is outlined until it starts and
filled once it has. If it starts off plan, a mark shows where it really started and by how
much: `+0.4 s`. Underneath, the state channel shows what the vehicle actually did.

Conditions are a channel, a comparison and a value: `prop.state == FIRE`, `baro.alt >= 100`,
`tvac.pressure <= 1e-3`. State names only compare with `==` and `!=`. A step can't start before
the one before it. When a run repeats, a condition has to be seen false once in the new run
before it counts, so a state left over from the last run doesn't start the next one.

Conditions are checked against the newest sample each time the screen is drawn, at least four
times a second. A state that lasts less than that can be missed.

## Clocks

The clock strip under the top bar is the same on every page. "clocks" in the tab row adds,
removes, renames and reorders them; Layout, Save layout keeps them.

| Kind | Reads | Where it matters |
|---|---|---|
| `utc` | UTC from this computer, or from GPS (below), with the date and day of the year | The time the whole team, the range and the logs agree on |
| `local` | This computer's own time zone | Shifts and handovers |
| `site` | Local time at the site, from `[time]` | A remote range or test facility |
| `met` | T- before T-0, T+ after | Most calls are made on it |
| `l_time` | Real time left to the planned T-0, holds included | Launch countdowns: keeps running through a hold |
| `t_time` | L-time less the built-in holds still ahead | Launch countdowns: stops during a built-in hold |
| `vehicle` | The vehicle's own clock, as stamped on its telemetry | Matching logs from the vehicle |
| `next` | Countdown to the next step, named | What everyone is waiting for |
| `since` | Time since a named step started | Burn time, time since apogee, time since AOS |
| `dwell` | Time in the current step, against its planned length | Soaks, plateaus, thermal dwells |
| `data_age` | Time since new telemetry reached the screen | A link going quiet |
| `run` | Time since this run started | Long tests |

L-time and T-time are the ones NASA's Launch Services Program uses: T-time is L-time minus the
built-in hold time still to come, so T-time stops during a built-in hold while L-time keeps
going. See NASA LSP's [clock definitions](https://lspcountdown.ndc.nasa.gov/help.html).

UTC, local and site time come from this computer's clock, corrected by GPS when there is a
GPS time source, so they keep going while a replay is paused. The mission clocks count vehicle time, so they stop with it. When a simulator is sped
up, as some templates are, the mission clocks run that much faster than the wall clock.

## Where UTC comes from

Out of the box, UTC is this computer's clock. Set by NTP over the internet it's usually right
to tens of milliseconds. At a site with no internet it drifts, and a second or more a day is common.

A GPS receiver fixes that:

```
downranged run --mission m.toml --record run.mcap --gps-time /dev/ttyACM0 --gps-baud 9600
downranged run --mission m.toml --record run.mcap --gps-time tcp:127.0.0.1:10110
```

The first reads NMEA from a serial device. The second reads raw NMEA lines from a TCP port,
which some receivers and bridges serve. RMC and ZDA sentences give the time, from any talker
(GP, GN, GL and so on). ZDA only counts while RMC or GGA says there's a fix. Lines with a bad
checksum are counted and skipped.

With it:

- The top bar says the time comes from GPS and how far this computer is from it, or that the
  GPS has no fix. More than a second off is shown as a warning.
- The `utc`, `local` and `site` clocks, and a countdown to `t0_utc`, are corrected. Their second
  line ends in GPS.
- The daemon logs `time_source` when the GPS gets a fix, loses it, or the offset moves more than
  10 ms.
- The recording gets a time note when the state changes, when the offset moves more than 1 ms,
  and once a minute. `downranged time run.mcap` lists them, and the report has a Time source row.

Frames are still stamped with this computer's clock. The notes say how far off that clock was,
so a stamp can be corrected afterwards. Nothing is rewritten.

How good it is: a receiver prints the sentence for a second some time after the second starts,
and the serial line adds more. That's tens to a few hundred milliseconds, and it depends on the
receiver and the baud rate. Downrange takes the least delayed of the last 32 sentences, which
removes most of it. Expect tens of milliseconds, not better. It's been checked against a
simulated receiver on a TCP port, not yet a real one.

Some receivers print UTC wrong by the leap-second count (18 s now) for the first minutes after a
cold start, until they've received the UTC parameters. If the offset jumps by about 18 s a few
minutes in, that's why. Let the receiver run before T-0.

### Better than tens of milliseconds

For that, discipline this computer's clock itself and leave Downrange reading it. Downrange
doesn't need to know: its clock is then right.

- **GPS with PPS.** The receiver's pulse-per-second line marks the start of each second to well
  under a microsecond. gpsd and chrony, with chrony's PPS reference clock, bring the computer's
  clock to within microseconds to tens of microseconds.
- **PTP (IEEE 1588).** If the site has a PTP grandmaster, linuxptp's `ptp4l` locks the network
  card's clock to it and `phc2sys` copies that to the system clock. With hardware timestamping
  this is a microsecond or better. Every computer on the network then agrees, which is what you
  want when several consoles and data systems record the same test.

Downrange doesn't speak PTP, doesn't read PPS directly, and doesn't check whether the system
clock is disciplined. `--gps-time` alongside chrony or PTP still works as a cross-check: the
offset it shows should stay near zero.

## Procedures that tick themselves

```toml
[[procedure]]
text = "Fire. Watch chamber pressure"
channel = "prop.chamber_p"         # shown under the step
after = "Fire"                      # ticks itself when that step of the sequence starts

[[procedure]]
text = "Tanks pressurised"
when = "prop.lox_tank_p >= 2300"    # or when this is first true
```

A step that ticked itself says so, with the mission time. A step ticked by hand says when.
If a later step has happened and an earlier hand step was never ticked, the earlier one is
marked. When the run repeats, the list starts over.

### Where the procedure shows

The full list opens beside the page on its own while steps are left and the window is at least
1400 points wide. Below that it would take 320 points from the page, so the next step goes on
one line under the page instead: its number, its text, the value of its channel, and "done" to
tick it. "all steps" opens the full list. Once every step is ticked the panel closes to that line.
The "procedure" button in the tab row overrides this either way for the rest of the session.

This follows how flight control rooms work. ISS flight controllers read procedures in a viewer of
their own (the International Procedure Viewer), separate from their telemetry displays, and NASA's work
on integrated procedure displays puts the step's telemetry next to the step so the controller
doesn't switch windows to check a value. A test with a written sequence (a hot fire, a
thermal-vacuum run, a countdown) needs the current step in view. Watching an endurance run
doesn't, so the procedure there is a checklist for before the run and then gets out of the way.

## Why plots don't move

Operator displays are read at a glance, often by someone who didn't set them up. A scale
that changes between glances, an axis that slides on its own, or a plot that pans when someone
brushes the trackpad all make a reading wrong without anyone noticing. Human factors guidance
for control rooms, such as the NRC's
[NUREG-0700](https://www.nrc.gov/reading-rm/doc-collections/nuregs/staff/sr0700/r3/index),
is built around displays that stay put and say what they show.

So, in operate mode:

- Every axis is labelled: the time axis with "time from T-0", the value axis with the unit.
- A plot's value scale is `min`/`max` from the layout, or it grows to fit the run and never
  shrinks back within a run.
- A plot's time axis is `x_range` from the layout, fixed relative to T-0, or it fills from the
  left and then moves on. It never starts with the data squashed against the right edge.
- Nothing zooms, pans or scrolls, and the page fits the window.
- Hold (Space) freezes the display at the instant it was pressed, and nowhere else.

Analyze mode gives the pointer back for looking at data afterwards.

## Not done

GPS time comes from NMEA only, so tens of milliseconds at best (see above). RMC's two-digit
year is read as 1980 to 2079. No spacecraft clock conversions (SCLK to SCET), one-way light time or Earth-received time.
No countdown to a launch window close. No holds that start or end on a condition. Conditions
are one comparison each, with no `and` or `or`.
