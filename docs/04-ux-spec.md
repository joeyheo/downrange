# UX specification

Status: only part of the Live workspace exists (see screenshot in the README). Everything else here is a specification to build against.

## Principles

1. **One fact, one place.** Every number has a single home panel. No duplicates that can disagree.
2. **State is colour, never decoration.** Colour means something or it is not used.
3. **Nothing moves unless data moved.** No animation except an unacknowledged critical alarm, which blinks at 1 Hz.
4. **Every number can explain itself.** Hover shows source channel, vehicle time, age, quality bits, and for derived values the estimator or model id.
5. **The UI is a reader.** It cannot change daemon state in protocol 1. A UI crash costs the operator a restart and nothing else.

## Visual language

| Token | Value | Use |
|---|---|---|
| Background | `#1b1b1b` panels, `#0e0e0e` plot area | |
| Text | `#d6d6d6` primary, `#787c82` secondary | Labels are secondary. Values are primary. |
| Measured | trace palette (6 colours, in code as `TRACE`) | Solid line, 1.3 px |
| Estimated | same hue as its measurement, 60% brightness | Solid line, 1 px, with 1-sigma band at 15% alpha |
| Predicted | `#64aaff` | Dashed line, 2-sigma band at 12% alpha, age label at the head |
| Monitored | `#e6aa3c` watch, `#eb5a50` critical | Shaded time span behind plots; bar on the timeline |
| Stale | `#787c82` | Value older than 2 s of vehicle time behind the newest sample |
| Good state | `#78be82` | Only for explicit states: RECORDING, LIVE |
| Numbers | Monospace, right-aligned, fixed decimals per channel | Digits never shift horizontally |
| Density | 22 px row height, 13 px text | About 35 channel rows on a 900 px display |

Measured, Estimated and Predicted values never share a line style. A reader can tell which is which without a legend.

## Application state

```
AppState
  link: Link                     // connection + local copy of channel store (exists)
  workspace: Live | Investigate | Replay | Configure | Report
  time: TimeCursor               // one shared cursor for every time-based panel
    mode: Follow{window_s} | Fixed{t0, t1}
    hover_t: Option<f64>         // crosshair shared across plots and timeline
  layout: per-workspace tile tree (egui_tiles), serialised to TOML
  selection: Vec<ChannelId>      // drives plots; persists per mission name
  alarms: Vec<AlarmView>         // from Monitored events; ack state is UI-local until a later protocol version
```

Rules: panels never own data. Each frame a panel gets `&Model` (locked once per frame for the whole UI) and `&mut AppState`. Per-frame work is bounded by pixels, not by samples: every plot goes through `decimate::minmax`.

Persistence: `~/.config/downrange/<mission>.toml` holds layout, selection, window size, last workspace. Written on change, debounced 1 s. A corrupt file is renamed to `.bad` and defaults are used. The operator is told.

## Workspaces

### Live (partly built)

Purpose: fly the mission. Answers "where is it, where is it going, is anything wrong, are we recording".

```
+--------------------------------------------------------------------------------+
| Downrange  mission  LIVE  telemetry state  T+ time   phase: COAST   [1 alarm]      |
+----------------------+-------------------------------------+-------------------+
| Channels             | Plots (stacked, shared time axis)   | State             |
| filter               |                                     |  alt  est +/- s   |
| [x] name  value unit |                                     |  vel  est +/- s   |
|  ...                 |                                     | Prediction        |
|                      |                                     |  apogee +/- 2s    |
|                      |                                     |  in N s (age)     |
|                      +-------------------------------------+ Alarms            |
|                      | Trajectory (alt vs downrange / map) |  newest first     |
+----------------------+-------------------------------------+-------------------+
| Health: received decoded lost crc | recorder | queues | latency                 |
+--------------------------------------------------------------------------------+
```

| Panel | Data | Built |
|---|---|---|
| Top bar | `Hello`, `Health.rx_age_ms`, `t_vehicle_us`, phase event stream | Yes, except phase and alarm count |
| Channels | channel table, latest sample per ring | Yes |
| Plots | rings via `minmax` | Yes |
| State | `Estimated` stream | No |
| Prediction | `Predicted` stream | No |
| Alarms | `Monitored` stream | No |
| Trajectory | `gps.*` channels, `Predicted` | No |
| Health | `Health` | Yes |

Interactions: tick a channel to plot it (max 6 stacked). `Space` pauses the view and unlocks pan and zoom; data keeps arriving. `1`..`5` choose 10 s, 30 s, 1 min, 5 min, 1 h. Click an alarm to open it in Investigate with the time cursor set to its onset.

Error states, all visible in the top bar and never as a modal: daemon unreachable (red, with reason, last values kept and labelled), no telemetry for more than 1 s (red with a running clock), recorder failed (red in health), not recording (amber), samples missed by this client (amber count).

Performance budget: 60 fps with 6 plots at 1 h window on an integrated GPU. Frame cost must not depend on session length.

### Investigate

Purpose: understand one event. Opens with the time cursor fixed to `[onset - 5 s, last + 5 s]`.

Layout: event timeline on top (one lane per detector, bars for events, phase transitions as ticks). Below it, three linked rows per event: measured vs estimated, residual with its sigma band, detector statistic with its threshold line. Right side: the evidence card.

Evidence card fields, straight from `Monitored`: detector id, claim level ("anomaly, cause not isolated"), onset, detection time, statistic vs threshold, sample count, mean residual in physical units and in sigmas, channels involved, estimator id, candidate explanations each with its check. A "copy as text" button. No free-text interpretation.

Keys: `[` and `]` step to previous and next event. `E` exports the event window as CSV plus the card as JSON.

### Replay

Purpose: watch a recording as if it were live, and prove the analysis is reproducible.

`downranged replay` already serves a recording through the live decode path, and the UI shows `REPLAY` in amber. To add: a transport bar (play, pause, speed 0.1x to 100x, scrub), which needs a new protocol version because the client must send commands. That is the first client-to-daemon message and it is limited to replay sessions.

Reproducibility check panel: recording digest, digest of this replay, mission hash, estimator and detector versions, and a per-event diff "recorded live vs recomputed now". Any difference is listed with its cause when known (different code version, different mission file).

### Configure

Purpose: get from a packet layout to live data without writing code.

Panels: mission editor (TOML text with inline validation from `Mission::from_toml` errors), packet table (id, name, size in bytes, rate seen on the link), field table (offset, type, scale, unit, live raw bytes next to the decoded value), link settings (UDP address, receive buffer granted vs requested), dashboard generator.

The "live raw bytes next to decoded value" view is the debugging tool that replaces a day of printf. Unknown packet ids seen on the link are listed with counts and a hex dump of the latest one.

Dashboard generation rules v1: one plot group per packet; fields with the same unit share a plot; `lat`/`lon` pairs go to the map; fields named `phase`/`state`/`mode` or with `u8` type and fewer than 16 distinct values become state strips.

### Report

Purpose: a flight report an engineer would sign.

Input: one recording. Output: one self-contained HTML file. Sections: recording facts (frames, loss counters, digest, mission hash), phase timeline with evidence strings, apogee and key maxima with uncertainty, prediction error vs time-to-apogee, every monitor event with its evidence card and plots, software versions. Every figure is generated from the recording by a named function and version. The report states what it cannot know (no truth for landing point, for example).

## Keyboard map

| Key | Action |
|---|---|
| `Ctrl+K` | Command palette (every action, fuzzy search) |
| `Ctrl+1..5` | Switch workspace |
| `Space` | Pause or resume following |
| `1..5` | Time window presets |
| `/` | Focus channel filter |
| `[` `]` | Previous or next event |
| `A` | Acknowledge selected alarm |
| `Esc` | Clear hover, leave text field |

## Known UI risks

- egui has no native menus and limited IME and screen-reader depth compared with Qt. AccessKit is on by default in eframe on native platforms. This has not been tested with a screen reader.
- Multi-monitor detached panels need egui viewports. Not prototyped.
- Text rendering at fractional scaling has not been checked on Windows.
