# Downrange Phase VII brief: the whole console in a browser

Written 2026-11-24. This is the prompt for the next phase. Phase VI left a hosted page that
imports a CSV, builds dashboards and replays it, all in the tab. This phase closes the gap
between that page and the desktop workstation.

## Goal

A person with only a browser can do what a person with the desktop workstation can do, on a
page served from a free static host, with their data staying on their machine.

"Everything" is defined here so it can be finished: every row of the table in
`docs/17-web-version.md` reads "Yes" in the hosted column, or has a written reason it can't.

## Constraints that do not move

- No server holds or relays a visitor's telemetry. The hosted site stays static files.
- No login, account, licence server or cloud dependency.
- No commanding. The page cannot send anything toward a vehicle.
- No claim without a test or a measurement. A feature seen only in a screenshot is called that.
- The engine module keeps zero imports unless a requirement below names the import and why.
- Work on a branch. No merge to `main`, version bump or release without Joey saying so.

## Requirements

### R1. One decode path
- R1.1 Move `DecodeCore`, the counters it needs and derived-channel evaluation out of
  `downranged` into `downrange-core`, with no behaviour change. The daemon's digests on the existing
  recordings must not change; a test compares them before and after.
- R1.2 The in-tab engine uses that code. Delete its own frame loop.
- R1.3 Derived channels, sequence tracking and clock handling work in the tab and match the
  daemon sample for sample on the four demo scenarios.

### R2. Analysis and model checks in the tab
- R2.1 Move the system monitor (`residual`, `cusum`, `frozen`, `missing`) and requirement
  evaluation to code both builds share.
- R2.2 The tab accepts a system definition file next to the mission file.
- R2.3 The loop demo runs in the tab and raises the same events at the same times as
  `downranged verify --events` on the same data.
- R2.4 External plug-ins stay desktop-only. Say so in the page.

### R3. Recordings
- R3.1 Open a `.mcap` recording by dropping it on the page. Use the embedded mission and
  system definition. Refuse an unsupported recording format with its number.
- R3.2 Save what is loaded as a `.mcap` the desktop can open. Byte-identical frames.
- R3.3 Decide a memory ceiling, measure it, and refuse larger files with the number.

### R4. Live data in the tab
- R4.1 Web Serial: pick a port and baud rate, read lines, pack them with the same code as
  `downrange-feed`. Chromium only; other browsers get a sentence, not a broken button.
- R4.2 A local daemon: connect to `downranged --web` on `127.0.0.1` from the hosted page. Work
  out what the browser allows (mixed content, private-network access) before designing it,
  and write the answer in an ADR.
- R4.3 Staleness works on live data as on the desktop: 2 s, shown per value.
- R4.4 Record live data in the tab and download it. State plainly that a closed tab loses it.

### R5. The missing widgets
In this order, each drawn from the same layout keys as the desktop:
1. timeline, 2. system diagram (view only), 3. schematic, 4. map with the built-in coastline,
5. trajectory, 6. attitude, 7. globe, 8. camera (MJPEG from a loopback address only).
For each: a test that a layout using it renders without a script error, and a side-by-side
screenshot with the desktop on the same data, labelled as a screenshot.

### R6. Editing
- R6.1 Edit mode in the page: add, move, resize, delete and configure widgets. Save downloads
  the layout file.
- R6.2 The page keeps a draft in browser storage so a reload doesn't lose it. Storage can be
  off or full; the page must still work.
- R6.3 Unit conversion on display, and the Korean strings the desktop has.

### R7. Hosting and delivery
- R7.1 The site deploys from CI on a manual trigger to one free host. Record which and why.
- R7.2 Works offline after first load (service worker), since the product is offline-first.
- R7.3 A version line in the page footer: app version and commit.
- R7.4 Sizes measured and written down: module, first load, time to first dashboard for the
  sample on a mid-range laptop.

### R8. Evidence
- R8.1 The Playwright runs become a CI job.
- R8.2 A differential test: the same recording through the daemon and through the tab engine
  gives the same channel values, alarms and events.
- R8.3 Performance: frames per second of the page with 2,000 channels at 10 Hz and with 20
  channels at 1 kHz. Report the number; do not compare it with anyone else's product.
- R8.4 One person other than the author imports a real file on the hosted page. Their
  problems go in the changelog.

## Order

R1, then R3, then R2, then R5.1 to R5.3, then R4, then R6, then the rest of R5, then R7 and R8
as they become possible. R1 first because everything else stands on it.

## Known unknowns

- Whether a hosted HTTPS page may connect to a daemon on `127.0.0.1` in current browsers.
- Whether the `mcap` crate builds for WebAssembly with the features the recorder uses.
- How large a recording a tab can hold before the browser kills it.

## Out of scope

Accounts, shared dashboards, a relay server, mobile apps, commanding.
