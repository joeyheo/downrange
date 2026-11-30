# Competition examples

Two ways a student team's data usually arrives, worked through with files you can run. Both
use made-up data. The templates they go with (`downrange new --template fsae`, `fsae-ev`,
`baja`, `solar`, `cansat`) run their own simulators; these files show the path your real data
takes instead.

Paths below are from the repository's top folder, after `cargo build --release`.

## A CanSat's telemetry, as its XBee prints it

`cansat-flight.csv` is one simulated flight in the CanSat Competition 2026 mission guide's
format: a header line, then one line a second with the guide's 25 fields in its order, MODE and
STATE as text, MISSION_TIME and GPS_TIME as hh:mm:ss. 255 lines from power-on to landed. Five
packets are missing, as they would be over a radio, and one of them is the only APOGEE packet.

Play it into the CanSat template's console at one line a second, as the radio would:

```sh
target/release/downrange new --template cansat --in /tmp/try     # makes /tmp/try/cansat
# Delete the simulator line in /tmp/try/cansat/workspace.toml, then:
target/release/downrange open /tmp/try/cansat
# In a second terminal:
while IFS= read -r line; do printf '%s\n' "$line"; sleep 1; done < examples/competitions/cansat-flight.csv |
  target/release/downrange-feed --mission /tmp/try/cansat/mission.toml
```

`downrange-feed` reads the header and matches TEAM_ID, ALTITUDE and the rest to the mission's
fields. CMD_ECHO is text, so it's reported as "no field for" and skipped. With your own CanSat,
the commented-out `[input]` lines in the template's `workspace.toml` read the XBee's serial port
directly. Downrange doesn't send the guide's commands; `mission.toml` says how to send them
alongside it.

Checked here: all 255 lines read with no unreadable values, and the recording held 255 packets
with the same states. Not tried with a real XBee.

## A car's CAN bus, from its DBC file

`fsae-ecu.dbc` describes a made-up ECU broadcast: engine speed, throttle, manifold pressure,
lambda and gear at 50 Hz; coolant, oil, fuel pressure and battery at 10 Hz; four wheel speeds
from a logger at 50 Hz. Use your own ECU's DBC file instead: most ECUs and inverters publish
one.

`fsae-can.log` is 10 seconds of those frames in `candump -L` format: a standing start to
about 96 km/h, a lift and a brake.

```sh
target/release/downranged dbc examples/competitions/fsae-ecu.dbc --out /tmp/fsae-can
target/release/downranged run --mission /tmp/fsae-can/mission.toml &
target/release/downrange-ui --layout /tmp/fsae-can/layout.toml &
target/release/downrange-feed --candump examples/competitions/fsae-can.log --realtime \
  --mission /tmp/fsae-can/mission.toml
```

On Linux with a CAN interface, `candump -L can0 | downrange-feed --candump - --mission ...`
is live. Signal names come across in lower case (`engine_1.rpm`, `wheels.speedfl`). To use
the Formula SAE template's pages, rename the fields in the generated mission to the
template's names, or point the template's widgets at these.

Checked here: all 1,100 frames decoded with the values they were written with. Not tried on a
CAN bus.
