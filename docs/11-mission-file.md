# The mission file

One TOML file describes a vehicle's telemetry. The daemon reads it at startup. Nothing about your vehicle is compiled in.

Two working examples: `missions/demo-rocket.toml` and `missions/demo-orbit.toml`. A third, for a vehicle that sends bare structs with no Downrange header, is `examples/custom-udp/legacy-vehicle.toml`.

This page covers schema 2. Schema 1 files still load. The daemon refuses a file with a higher `downrange_schema` than it knows, and says which version it supports.

## Top level

```toml
downrange_schema = 2

[mission]
name = "my-vehicle"

[link]
udp = "127.0.0.1:48620"     # where telemetry arrives
framing = "vtp"             # or "raw": see examples/custom-udp, or "ccsds": see below

[server]
tcp = "127.0.0.1:48621"     # where the workstation connects

[store]
capacity = 262144           # samples kept per channel
retention_s = 600           # optional: size each channel for this many seconds at its rate
memory_budget_mb = 128
```

Both addresses must be loopback. The daemon refuses to bind anything else.

## Packets and fields

```toml
[[packet]]
id = 3
name = "eps"
rate_hz = 1
  [[packet.field]]
  name = "vbat"
  type = "u16"
  scale = 0.001
  unit = "V"
```

Each field becomes a channel named `<packet>.<field>`, here `eps.vbat`. Types: `u8 i8 u16 i16 u32 i32 u64 i64 f32 f64`. Fields are laid out in order with no padding unless you say otherwise with `at`.

### Field keys

| Key | Meaning |
|---|---|
| `scale`, `offset` | `value = raw * scale + offset`. Defaults 1 and 0. |
| `poly` | Polynomial, lowest power first: `[c0, c1, c2]` gives `c0 + c1*raw + c2*raw^2`. Replaces scale and offset. |
| `table` | Lookup table `[[raw, value], ...]`, raw ascending. Linear between points, held flat past the ends. Replaces scale and offset. |
| `endian` | `"little"` (default) or `"big"`, per field. |
| `bits` | `[lowest bit, count]`. Takes part of an unsigned integer. |
| `signed` | With `bits`: the bits are a two's-complement signed number. |
| `at` | Byte offset in the payload. Lets several `bits` fields read the same status word. |
| `states` | Names for values: `{ "0" = "SAFE", "1" = "ARMED" }`. Shown in place of the number. |
| `limit` | Warning and alarm bands. See below. |
| `unit` | Free text. Display conversion in dashboards understands the units listed in `12-dashboards.md`. The console prints the common ones properly: `degC` as °C, `m/s^2` as m/s², `kohm` as kΩ. |
| `label` | What the console calls the channel: `label = "Manifold pressure"` for `engine.map`. Without one, the field name is tidied: `oil_temp` reads "Oil temp", `gps_sats` "GPS sats". |
| `decimals` | Decimal places the console shows, 0 to 9. Without it, an integer field shows what its type and scale can resolve (a `u16` with `scale = 0.01` shows 2, with no scale 0), and a float shows three significant figures, or whole numbers from 100 up. |
| `frame` | Free-text coordinate frame label. Not interpreted. |
| `time` | Raw framing only: marks the field as the packet's vehicle timestamp (`"us"`, `"ms"`, `"s"`, `"ns"`). |
| `sensor` | The sensor behind the field and its calibration record. See below. |

### Calibration records

A field can say which sensor it comes from and when that sensor was calibrated. The coefficients stay where they are, in `scale` and `offset`, `poly` or `table`. The record says where they came from.

```toml
  [[packet.field]]
  name = "pc"
  type = "u16"
  poly = [-12.5, 0.0312]
  unit = "bar"
    [packet.field.sensor]
    model = "Kulite ETM-375"
    serial = "8841-12"
    calibrated = "2026-03-02"
    interval_days = 365                  # or: due = "2027-03-02"
    by = "Stand team, dead-weight tester"
    certificate = "CAL-2026-014"
    note = "re-zeroed after the March rebuild"
```

Every key is optional. Dates are `YYYY-MM-DD`. A date that doesn't exist, `due` and `interval_days` together, or a due date before the calibration stops the mission file loading, with the field named.

What it does:

- `downranged run` warns at start for each sensor that is past due or due within 30 days.
- The console marks a past-due channel CAL in the channel list, and its tooltip shows the whole record.
- The mission file is saved in every recording, so the record goes with the data. `downranged replay` and `downranged report` judge it as of the day the run was recorded, so a calibration that lapsed later doesn't mark good data.
- `downranged calibration <mission.toml | file.mcap>` lists every sensor, its conversion and its status, and exits with an error if any was past due. `--on YYYY-MM-DD` asks about another day, `--json` gives it to a program.

A thermistor through a lookup table, and a status byte split into two channels:

```toml
  [[packet.field]]
  name = "tank_temp"
  type = "u16"
  unit = "degC"
  table = [[310, 125.0], [1240, 60.0], [2480, 25.0], [3500, -10.0]]

  [[packet.field]]
  name = "eclipse"
  type = "u8"
  bits = [0, 1]
  states = { "0" = "SUN", "1" = "ECLIPSE" }

  [[packet.field]]
  name = "mode"
  type = "u8"
  at = 7                    # same byte as "eclipse"
  bits = [1, 2]
  states = { "0" = "SAFE", "1" = "NOMINAL", "2" = "SCIENCE" }
```

## CCSDS space packets

With `framing = "ccsds"`, each UDP datagram is one CCSDS space packet (CCSDS 133.0-B): a 6-byte primary header, then the data field. Each packet names its APID, and field offsets count from the start of the data field.

```toml
[link]
framing = "ccsds"

[[packet]]
id = 1
name = "hk"
apid = 100
  [[packet.field]]
  name = "t"
  type = "u32"
  endian = "big"
  time = "s"          # optional: a timestamp in the data field; without one, the receive time
  [[packet.field]]
  name = "vbat"
  type = "u16"
  endian = "big"
  scale = 0.001
  unit = "V"
```

Most spacecraft put a time code in the secondary header. Give it as the packet's vehicle time:

```toml
[[packet]]
id = 1
name = "hk"
apid = 100
  [packet.timecode]
  format = "cuc"      # seconds and a binary fraction: coarse 1-4 octets, fine 0-3
  at = 0              # where it starts in the data field
  coarse = 4
  fine = 2
  # or: format = "cds", day_octets = 2 or 3, submillis_octets = 0, 2 (us) or 4 (ps)
```

The P-field isn't in the packet, as is usual in secondary headers, so the shape is given here. Vehicle time is then the count from the code's epoch, 1958-01-01 for CCSDS codes. Downrange doesn't convert TAI to UTC. The time code works with raw and CAN framing too. Put the data fields after it with `at`.

Downrange checks the version is 0 and the length field matches the datagram, and counts a packet with an APID the mission doesn't list as a decode error. It follows each APID's 14-bit sequence count: a jump forward counts as lost packets and marks the next sample "after a gap", and a step back counts as late. Segmented packets (sequence flags other than "unsegmented") are refused, not reassembled.

When several packets share an APID, as PUS services do, `select` tells them apart by values in the data field. Every condition must hold, and a packet without `select` takes what the others don't:

```toml
[[packet]]
id = 3
name = "hk"
apid = 100
select = [{ at = 1, type = "u8", value = 3 }, { at = 2, type = "u8", value = 25 }]   # service 3, subservice 25
```

A condition reads its value the way a field does, with `bits` and `endian` if needed. The same works for CAN identifiers.

`downranged xtce <file.xml> --out <dir>` writes this mission file and a layout from an XTCE database. It takes each telemetry container that a parameter named like APID restricts to a value. It brings across integer, enumerated, boolean and float encodings, aggregates, polynomial and linear-spline calibration, units, enumeration labels and default alarm ranges. It prints a note for everything it leaves out, with the container or parameter named:
- strings, arrays, and entries included only on a condition
- context alarms and math calibrators
- sign-magnitude and other unusual integer encodings
- restrictions other than equality, and restrictions on a value that isn't an unsigned integer

Containers that share an APID get `select` from their other restrictions, such as a PUS service and subservice. Enumeration labels in a restriction become their numbers. An included container (`ContainerRefEntry`) is placed in line, as long as it has no include condition.

Checked on hand-written databases whose packets decode field by field, PUS selection included, and on the XTCE files in the Yamcs project. Yamcs's BogusSAT-2 imports 7 packets, 5 of them PUS packets on one APID.

## CAN frames

With `framing = "can"`, each UDP datagram is one CAN frame: the identifier as 4 big-endian bytes, with bit 31 set for a 29-bit extended identifier, then the data bytes. Each packet names its `can_id`. A frame whose identifier the mission doesn't list, or whose length differs from the packet's, is a decode error and is still recorded raw.

You won't usually write this by hand:

```sh
downranged dbc vehicle.dbc --out my-car                    # mission.toml and layout.toml
candump -L can0 | downrange-feed --candump - --mission my-car/mission.toml        # live, Linux
downrange-feed --candump drive.log --mission my-car/mission.toml --realtime        # a log, at its pace
```

`downranged dbc` makes one packet per `BO_` message and one field per `SG_` signal. Intel and Motorola signals of any start bit and length are placed as `bits` fields of the smallest 1, 2, 4 or 8-byte word that holds them, signed where the DBC says `-`. Scale, offset, unit and `VAL_` labels come across. A multiplexed message becomes one packet per multiplexor value, named `<message>_m<value>`. Each holds the signals every frame has plus that value's own, and is picked by `select` on the multiplexor's bits. Nested multiplexing (`m3M`) is left out with a note. A packet's last field covers the frame's last byte, so a frame of the wrong length is caught.

`downrange-feed --candump` reads candump's log format (`(time) can0 123#DEADBEEF`, from `candump -L`) and its default format. CAN FD frames are read too; remote and error frames are skipped.

Checked against a second, bit-by-bit reading of every start bit and length in an 8-byte frame, on a hand-written DBC whose frame decodes signal by signal, and by importing all 111 DBC files in opendbc that have messages. One radar frame from opendbc's ESR.dbc was encoded independently, sent through the feed and the daemon, and exported with the same six values. Not yet run against a CAN bus.

## Limits

```toml
limit = { alarm_low = 6.6, warn_low = 7.0, warn_high = 8.4, alarm_high = 8.6, persist = 3, hysteresis = 0.05 }
```

Any of the four bands may be left out. A channel is at OK, WARN or ALARM.

- `persist`: how many samples in a row must agree before the level changes. Default 1.
- `hysteresis`: how far back inside a band the value must come before the level drops. Default 0.

Limits are checked in the daemon on every stored sample, from the sample alone. No clock is read. Replaying a recording gives the same alarm log in the same order, and `downranged verify <file> --alarms` prints it. The daemon keeps the last 1,024 changes.

A limit says a number crossed a line you drew. It does not say why, and it does nothing about it. Downrange sends no commands.

## Derived channels

```toml
[[derived]]
name = "prop.thrust"
expr = "max(pt.chamber - 101325, 0) * 0.00052"
unit = "N"
limit = { alarm_high = 2000.0 }
```

A derived channel is computed in the daemon from other channels. It is stored, streamed, plotted, limit-checked, exported and replayed like a measured one, and it is marked `derived` everywhere it is shown.

Rules:

- It may read packet fields and derived channels defined above it.
- It is computed each time one of its inputs gets a new sample, using the latest value of the others. Its timestamp is that sample's.
- Nothing is computed until every input has been seen once.
- Expressions have no loops and read no clock. Functions that remember earlier samples are listed below. Replay gives the same values as the live run, to the bit.
- `label`, `decimals`, `states` and `limit` work as on a packet field. A derived channel has no type to take its precision from, so give it `decimals` when it counts things: `decimals = 0` for `samples(...)`.

### Expression language

Operators, loosest first: `or`, `and`, `not`, comparisons (`< <= > >= == !=`), `+ -`, `* /`, unary `-`, `^`.
Comparisons give 1 or 0. Anything non-zero is true.

Functions: `abs sqrt exp ln log10 sin cos tan asin acos atan atan2 hypot min max pow clamp deg rad floor ceil round sign if`.
`if(cond, a, b)` picks `a` when `cond` is non-zero.

Constants: `pi`, `e`, `g0` (9.80665).

Functions that remember earlier samples:

| Function | Value |
|---|---|
| `rate(x)` | Change per second since the previous sample. NaN on the first. |
| `delta(x)` | Change since the previous sample. NaN on the first. |
| `prev(x)` | The previous sample. NaN on the first. |
| `integral(x)` | Time integral by the trapezoid rule, from zero at the first sample. |
| `ema(x, tau)` | Exponential moving average with time constant `tau` seconds. |
| `mean(x, n)` | Mean of the last `n` samples. `n` is a written number from 1 to 1024. |
| `peak(x)`, `valley(x)` | Largest and smallest value so far. |
| `rising(c)` | 1 on the sample where `c` becomes true, else 0. |
| `count(c)` | How many times `c` has become true. |
| `samples(x)` | How many samples of `x` have arrived, this one included. A ground station's received count. |

Time is the vehicle time of the sample, never the computer's clock. A sample that is not a number gives NaN and is not remembered. If vehicle time goes backwards (the vehicle restarted), the memory starts over.

One rule: a derived channel that uses any of these may read **one** channel. A derived channel is recomputed whenever any input arrives, so with two inputs `rate()` would also step on the other channel's samples. Split it:

```toml
[[derived]]
name = "nav.baro_rate"
expr = "ema(rate(baro.alt), 0.3)"        # one input: baro.alt
unit = "m/s"

[[derived]]
name = "nav.rate_disagree"
expr = "nav.baro_rate - gps.vel_up"      # no memory here, so two inputs are fine
unit = "m/s"
```

At most 16 such functions in one expression.

Limits on size: 2,000 characters, nesting depth 48. A bad expression is rejected with a message when the mission loads, not at run time.

Examples:

```toml
expr = "deg(atan2(hypot(imu.ax, imu.ay), imu.az))"          # tilt from vertical
expr = "if(fc.state >= 2 and batt.v > 6.5, 1, 0)"           # a go/no-go flag
expr = "baro.alt - gps.alt"                                 # two sensors that should agree
```

## Analysis

```toml
[analysis]
module = "rocket-vertical"                  # built in
inputs = { accel = "imu.az", baro = "baro.alt" }
params = { beta = 880.0 }
```

or your own program, without recompiling Downrange:

```toml
[analysis]
module = "external"
plugin = "apogee-watch"                     # a name, never a command
inputs = { altitude = "baro.alt" }
params = { drop_m = 5.0 }
```

See `13-plugins.md`.

## What the schema can't do yet

- No array fields, no variable-length packets, no strings.
- CCSDS time codes with an explicit P-field in the packet, and CCS (calendar) codes, aren't read. `downranged xtce` doesn't bring time codes across: add `[packet.timecode]` after importing.
- No bit fields wider than the integer they sit in, and none on float fields. A signed bit field is an unsigned type with `signed = true`.
- Derived channels have rates, integrals and averages, but no general filters, no lookbehind by time, and no way to read two channels inside a function with memory.
- One vehicle per mission file and per daemon. Run two daemons on different ports for two vehicles.
- Units are labels. The daemon does not check that an expression adds metres to metres.
