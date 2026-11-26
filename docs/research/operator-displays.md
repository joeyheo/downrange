# What operators and decision makers need on a screen

Written 2026-11-24. This is the reasoning behind the four built-in templates. It is short on
purpose, and it says what was read and what wasn't.

## What was read

| Source | How it was read | What it is |
|---|---|---|
| NASA-STD-3001 Volume 2, section 10 and its display-standard appendix, as published on nasa.gov | The public web text, in part | NASA's human-systems requirements for crew interfaces and displays |
| "The High-Performance HMI" and "Level 1 Overview Displays", ISA Interchange | The articles | Practitioner summaries of the display hierarchy used with ISA-101 |
| NASA, "Problem Solvers Prepare for Artemis Launches" | The article | How a launch team watches launch commit criteria |
| NASA NPD 8610.24C, launch readiness and the final commit-to-launch poll | Search excerpts only | Who is polled before a launch and when |
| Wikipedia, "Flight controller" and "Launch status check" | Search excerpts only | The go/no-go poll as practised |

Not read: ISA-101 itself (it is sold, not published), ISA-18.2, MIL-STD-1472, NUREG-0700,
ECSS operations standards, any vendor's console documentation. Nothing here is a claim that
Downrange follows any of them.

## What they say, in our words

**Show what the task needs and stop.** NASA's display standard limits a display to the
information needed for the task or for the awareness a decision needs, and asks that the task
at hand not require hunting across displays. A page full of every channel fails this.

**A hierarchy, not a pile.** The high-performance HMI writing describes four levels. Level 1
is one overview of everything an operator is responsible for, showing the most important
values and key indicators, and is where a wall screen earns its place. Level 2 is the working
display for one unit. Level 3 is detail in P&ID style. Level 4 is diagnostics. It also warns
that screens drawn straight from P&IDs give no hierarchy at all.

**Quiet when normal, loud when not.** A NASA display-development report describes keeping
distraction low in the normal state and making the abnormal state stand out. Colour is for
state, not decoration.

**Decisions are polls of criteria.** Before a launch each console position reports go or
no-go, and the director decides from those reports. The Artemis ground team describes about
490 launch commit criteria over roughly 12,000 measurements. The decider does not read 12,000
numbers. They read which criteria are met.

## Two readers

**The operator** owns a system. They need: what state it is in, the few numbers that define
that state, the trend of each (a number alone hides a drift), where the thing is or how it is
plumbed, and what is out of limits. They work at Level 2 and drop to Level 3.

**The decision maker** owns a call. They need: phase or sequence state, one lamp per
criterion that says met or not, the alarm list, and enough of the picture to follow what the
operators are saying. They work at Level 1.

## What the templates take from this

Every template has three pages, and page 1 is built the same way in each:

| Band on page 1 | For whom | Why |
|---|---|---|
| State and five headline values, each over its recent history | Both | State first. A value with its trend, so a drift shows |
| A timeline of phase or sequence state (rocket, stand) | Decision maker | Where we are in the count or the burn |
| The spatial view: 3-D trajectory, globe and attitude, P&ID, or system diagram | Operator | The mental model of the vehicle or the plant |
| Two plots of the quantities that define health | Operator | Trend, with limit bands |
| One lamp per channel that has limits | Decision maker | The go/no-go strip: green, amber, red, grey for no data |
| The alarm list | Both | What is wrong now, and what changed |

Pages 2 and 3 are Level 2 and 3: plots by subsystem, then every channel in tables.

Choices that follow from the reading:

- Page 1 fits one screen. A test fails if it grows past twelve rows.
- Lamps are only made for channels with limits, so a green lamp always means a criterion
  that was checked.
- The test stand's spatial view is its P&ID and the pump loop's is its system diagram. A
  stand has no meaningful 3-D pose, and inventing one would be decoration.
- The rocket has a 3-D trajectory but no 3-D attitude: its telemetry carries no quaternion.

## What this is not

It is desk research from five sources, most read in part. Nobody who sits a console has
looked at these templates. The right next step is one operator and one test director using
them on a real run and saying what they looked for and couldn't find.

## Second pass, 2026-11-25: density and colour

Joey asked for the pages to waste less space. Read for this pass:

| Source | How it was read | What it is |
|---|---|---|
| "The High Performance HMI", automation.com | The article | Hollifield on showing a value against "what's good" |
| Inductive Automation, "High Performance HMI Techniques" | The documentation page, several versions | A vendor's summary: grey scale, colour for problems, analog indicators, sparklines |
| IPD, "Best practices for high performance HMI design" | Search excerpt | A white paper on analog indicators and trends |
| Control Global, "The Ultimate HMI" | Search excerpt | Trends should show normal and abnormal ranges |
| Stephen Few, "Why Most Dashboards Fail", and reviews of *Information Dashboard Design* | The paper in part; the book only through reviews and lecture slides | Single screen, data-ink, bullet graphs in place of dials, thirteen common mistakes |

Not read: Few's book itself, Tufte's books, the ASM Consortium guidelines, ISA-101.

What they agree on, in our words:

- **A number alone makes the reader do the work.** They have to remember what good looks
  like. Draw the value against its normal range and limits and one glance does it.
- **Colour is for problems.** If everything healthy is green, green carries no information
  and amber has to fight it. A healthy page should be nearly grey.
- **One screen.** Scrolling or paging to see the whole state defeats the purpose.
- **Ink should be data.** Borders, heavy grids, legends in boxes and decoration are cost.
- **Not more digits than anyone can act on.** Few lists excessive precision as a mistake.
- **Dials waste space.** Few's replacement is a short bar with bands and a marker.

What changed in Downrange because of it:

| Principle | Change |
|---|---|
| Value against what's good | Table rows for channels with limits draw a small range bar: track, amber and red bands, a marker at the value |
| Colour is for problems | A value inside its limits is plain text by default. Amber and red are the only colours on a healthy page. Lamps stay green when good, because that is a lamp's job. A setting turns this off |
| Not more digits than needed | Tables show four significant figures unless the widget says otherwise |
| Ink should be data | Narrow plots name their lines in one line of text, no legend box |
| One screen, no dead space | Tables, values and schematics scale to their box; a test checks every cell of a template's first page is used |
| Dials waste space | The templates use no gauges. The gauge widget is still there for people who want one |
| Quiet page still says something | With nothing out of limits, the alarm list shows which channels are nearest to one |

Not done, and why:

- **Grey background.** The writing recommends light grey for lit control rooms. Downrange's
  default stays dark because its first users work outdoors and at night; the "outdoors"
  preset is the light one. Whether dark is right indoors has not been tested with anyone.
- **Lighter plot grids.** The grid lines are heavier than the data deserves. Not changed yet.
- **Shape as well as colour for alarms.** Colour-blind readers get the word (WARN, ALARM) but
  not a distinct shape.
- **Limit bands on every trend.** Single-channel plots draw limit lines. Multi-channel ones
  don't.
