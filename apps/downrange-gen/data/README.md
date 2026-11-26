# Flight data

`prometheus-2022-telemega.csv` is a real flight: Prometheus, by the Western Engineering
Rocketry Team (Western University, London, Ontario), flown at Spaceport America Cup on
24 June 2022. It is the rocket's TeleMega flight computer log (serial 6583, flight 3), thinned
to 20 samples a second with every GPS fix kept. The header of the file lists the columns.

It comes from RocketPy (github.com/RocketPy-Team/RocketPy, `data/rockets/prometheus`), which
is under the MIT licence, copied here as `ROCKETPY-LICENSE`. RocketPy's notes for this flight
say: "Permission to use flight data given by Giorgio Chassikos, 2024."

`downrange-gen --scenario flight` plays it as live telemetry for the sounding-rocket template.
What it adds to the log (a pad wait, vertical speed, a simulated attitude) is described in
`src/realflight.rs` and `missions/flight-prometheus.toml`.
