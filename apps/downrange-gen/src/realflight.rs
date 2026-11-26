//! A real sounding-rocket flight played back as live telemetry: Prometheus, by the Western
//! Engineering Rocketry Team, at Spaceport America Cup 2022. The numbers come from the
//! rocket's TeleMega flight computer (`data/prometheus-2022-telemega.csv`, see its header for
//! the source and permission).
//!
//! Three things are added, and the mission file says so for each channel:
//!   - 30 s on the pad before launch, holding the first logged values, so a countdown has
//!     something to count down over. The logger's state machine starts at boost.
//!   - Vertical speed, worked out here from the logged height (centred difference over 0.5 s).
//!   - Attitude. The logger's gyro channels are stuck near 64 deg/s for the whole flight, so
//!     the attitude is simulated: pointing along the flight path on the way up, from the 80
//!     degree rail at heading 75 used in RocketPy's model of this flight, swinging under the
//!     drogue and the main, lying down after landing.
//!
//! The flight repeats: pad, flight, 25 s on the ground, and again, with vehicle time going on.
//!
//! Packets match `missions/flight-prometheus.toml`:
//!   1 flight 20 Hz  state, height, vertical speed, acceleration, pressure, temperature
//!   2 att    20 Hz  attitude quaternion (simulated)
//!   3 gps    as the logger got fixes, about 1 Hz
//!   4 power   5 Hz  battery, drogue and main igniter voltages

use crate::Packet;

pub const PROMETHEUS_CSV: &str = include_str!("../data/prometheus-2022-telemega.csv");
pub const FLIGHT_MISSION_TOML: &str = include_str!("../../../missions/flight-prometheus.toml");

/// Seconds on the pad before the logged launch, and on the ground after landing.
pub const PAD_S: f64 = 30.0;
pub const AFTER_S: f64 = 25.0;
/// Launch rail used in RocketPy's model of this flight.
const RAIL_ELEVATION_DEG: f64 = 80.0;
const RAIL_HEADING_DEG: f64 = 75.0;
/// AltOS state number for the pad.
const PAD: u8 = 2;
const LANDED: u8 = 8;

#[derive(Debug, Clone, Copy)]
struct Row {
    t: f64,
    state: u8,
    height: f64,
    accel: f64,
    pressure: f64,
    temp: f64,
    drogue_v: f64,
    main_v: f64,
    batt_v: f64,
    vz: f64,
}

#[derive(Debug, Clone, Copy)]
struct Fix {
    t: f64,
    lat: f64,
    lon: f64,
    alt: f64,
    sats: u8,
}

/// The logged flight, parsed once.
pub struct Log {
    rows: Vec<Row>,
    fixes: Vec<Fix>,
    /// Seconds from launch to the highest point.
    pub apogee_t: f64,
    /// Bearing of the drift on the way up, degrees from north.
    ascent_bearing: f64,
    /// Mean horizontal speed on the way up, m/s.
    ascent_vh: f64,
}

impl Log {
    pub fn parse() -> Log {
        let mut rows = Vec::new();
        let mut fixes = Vec::new();
        for line in PROMETHEUS_CSV.lines().filter(|l| !l.starts_with('#') && !l.starts_with("t,")) {
            let f: Vec<&str> = line.split(',').collect();
            let num = |k: usize| f.get(k).and_then(|x| x.parse::<f64>().ok());
            let Some(t) = num(0) else { continue };
            if let (Some(state), Some(height)) = (num(1), num(2)) {
                rows.push(Row {
                    t,
                    state: state as u8,
                    height,
                    accel: num(3).unwrap_or(0.0),
                    pressure: num(4).unwrap_or(f64::NAN),
                    temp: num(5).unwrap_or(f64::NAN),
                    drogue_v: num(6).unwrap_or(f64::NAN),
                    main_v: num(7).unwrap_or(f64::NAN),
                    batt_v: num(8).unwrap_or(f64::NAN),
                    vz: 0.0,
                });
            }
            if let (Some(lat), Some(lon)) = (num(9), num(10)) {
                fixes.push(Fix {
                    t,
                    lat,
                    lon,
                    alt: num(11).unwrap_or(f64::NAN),
                    sats: num(12).unwrap_or(0.0) as u8,
                });
            }
        }
        // Vertical speed from height: centred difference over 0.5 s.
        let heights: Vec<(f64, f64)> = rows.iter().map(|r| (r.t, r.height)).collect();
        for (i, r) in rows.iter_mut().enumerate() {
            let a = heights[i.saturating_sub(5)];
            let b = heights[(i + 5).min(heights.len() - 1)];
            r.vz = if b.0 > a.0 { (b.1 - a.1) / (b.0 - a.0) } else { 0.0 };
        }
        let apogee = rows.iter().max_by(|a, b| a.height.total_cmp(&b.height)).copied();
        let apogee_t = apogee.map_or(30.0, |r| r.t);
        let at_t = |t: f64| fixes.iter().rev().find(|f| f.t <= t).or(fixes.first()).copied();
        let (ascent_bearing, ascent_vh) = match (fixes.first().copied(), at_t(apogee_t)) {
            (Some(a), Some(b)) => {
                let (e, n) = en_m(a.lat, a.lon, b.lat, b.lon);
                let d = (e * e + n * n).sqrt();
                if d > 30.0 {
                    (e.atan2(n).to_degrees().rem_euclid(360.0), d / apogee_t.max(1.0))
                } else {
                    (RAIL_HEADING_DEG, 0.0)
                }
            }
            _ => (RAIL_HEADING_DEG, 0.0),
        };
        Log {
            rows,
            fixes,
            apogee_t,
            ascent_bearing,
            ascent_vh,
        }
    }

    /// Seconds from the first logged sample to the last.
    pub fn span(&self) -> (f64, f64) {
        (self.rows.first().map_or(0.0, |r| r.t), self.rows.last().map_or(0.0, |r| r.t))
    }

    /// One whole cycle, pad to the end of the time on the ground.
    pub fn period_s(&self) -> f64 {
        let (a, b) = self.span();
        PAD_S + (b - a.min(0.0)) + AFTER_S
    }

    /// The logged row at or just before `t` seconds from launch.
    fn row_at(&self, t: f64) -> Row {
        let i = self.rows.partition_point(|r| r.t <= t);
        self.rows[i.saturating_sub(1).min(self.rows.len() - 1)]
    }
}

/// East and north metres from (lat0, lon0) to (lat, lon), flat earth.
fn en_m(lat0: f64, lon0: f64, lat: f64, lon: f64) -> (f64, f64) {
    let r = 6_371_000.0;
    ((lon - lon0).to_radians() * r * lat0.to_radians().cos(), (lat - lat0).to_radians() * r)
}

fn qmul(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [
        a[0] * b[0] - a[1] * b[1] - a[2] * b[2] - a[3] * b[3],
        a[0] * b[1] + a[1] * b[0] + a[2] * b[3] - a[3] * b[2],
        a[0] * b[2] - a[1] * b[3] + a[2] * b[0] + a[3] * b[1],
        a[0] * b[3] + a[1] * b[2] - a[2] * b[1] + a[3] * b[0],
    ]
}

/// Body to east-north-up, for a rocket whose long axis (body z) points at `elev` degrees above
/// the horizon toward `heading` degrees from north, rolled `roll` degrees about that axis.
pub fn pointing_quat(elev: f64, heading: f64, roll: f64) -> [f64; 4] {
    let axis = |deg: f64, k: usize| {
        let h = deg.to_radians() / 2.0;
        let mut q = [h.cos(), 0.0, 0.0, 0.0];
        q[k] = h.sin();
        q
    };
    qmul(qmul(axis(-heading, 3), axis(-(90.0 - elev), 1)), axis(roll, 3))
}

/// Simulated pointing at `t` seconds from launch: (elevation, heading, roll) in degrees.
fn pose(log: &Log, t: f64, row: &Row) -> (f64, f64, f64) {
    let wave = |f: f64, ph: f64| (std::f64::consts::TAU * f * t + ph).sin();
    if t < 0.0 || row.state == PAD {
        return (RAIL_ELEVATION_DEG, RAIL_HEADING_DEG, 0.0);
    }
    let up = |t: f64| {
        let vz = log.row_at(t).vz.max(0.0);
        let elev = vz.atan2(log.ascent_vh).to_degrees().min(RAIL_ELEVATION_DEG);
        // Turn from the rail's heading to the drift's over the first seconds.
        let k = (t / 6.0).clamp(0.0, 1.0);
        let d = (log.ascent_bearing - RAIL_HEADING_DEG + 540.0).rem_euclid(360.0) - 180.0;
        (elev, RAIL_HEADING_DEG + d * k, 40.0 * t)
    };
    let drogue = |t: f64| (-55.0 + 15.0 * wave(0.35, 0.0), log.ascent_bearing + 25.0 * t, 40.0 * log.apogee_t);
    let main = |t: f64| (-82.0 + 6.0 * wave(0.5, 1.0), log.ascent_bearing + 10.0 * t, 40.0 * log.apogee_t);
    let blend = |a: (f64, f64, f64), b: (f64, f64, f64), k: f64| {
        let k = k.clamp(0.0, 1.0);
        (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k, a.2 + (b.2 - a.2) * k)
    };
    let first = |state: u8| log.rows.iter().find(|r| r.state >= state).map_or(f64::MAX, |r| r.t);
    let (t_drogue, t_main, t_landed) = (first(6), first(7), first(LANDED));
    if t < t_drogue {
        up(t)
    } else if t < t_main {
        blend(up(t_drogue), drogue(t), (t - t_drogue) / 3.0)
    } else if t < t_landed {
        blend(drogue(t_main), main(t), (t - t_main) / 3.0)
    } else {
        blend(main(t_landed), (2.0, log.ascent_bearing + 10.0 * t_landed, 90.0), (t - t_landed) / 2.0)
    }
}

pub struct RealFlight {
    log: Log,
    /// Vehicle time in units of 0.05 s.
    tick: u64,
    /// Index of the next GPS fix to send in this cycle.
    next_fix: usize,
    cycle: u64,
    queue: std::collections::VecDeque<Packet>,
}

impl Default for RealFlight {
    fn default() -> Self {
        Self::new()
    }
}

impl RealFlight {
    pub fn new() -> Self {
        RealFlight {
            log: Log::parse(),
            tick: 0,
            next_fix: 0,
            cycle: 0,
            queue: Default::default(),
        }
    }

    pub fn log(&self) -> &Log {
        &self.log
    }

    pub fn next_packet(&mut self) -> Packet {
        loop {
            if let Some(p) = self.queue.pop_front() {
                return p;
            }
            let dt = 0.05;
            let period = self.log.period_s();
            let vt = self.tick as f64 * dt;
            let t_us = self.tick * 50_000;
            self.tick += 1;
            let cycle = (vt / period).floor() as u64;
            if cycle != self.cycle {
                self.cycle = cycle;
                self.next_fix = 0;
            }
            // Seconds from the logged launch.
            let t = vt - cycle as f64 * period - PAD_S;
            let (first_t, last_t) = self.log.span();
            let mut row = self.log.row_at(t.clamp(first_t, last_t));
            if t < first_t {
                row.state = PAD;
                row.height = 0.0;
                row.vz = 0.0;
                row.accel = 0.0;
            } else if t > last_t {
                row.state = LANDED;
                row.vz = 0.0;
                row.accel = 0.0;
            }
            let mut p = Vec::with_capacity(21);
            p.push(row.state);
            for v in [row.height, row.vz, row.accel, row.pressure, row.temp] {
                p.extend_from_slice(&(v as f32).to_le_bytes());
            }
            self.queue.push_back(Packet {
                t_us,
                packet_id: 1,
                payload: p,
            });

            let (elev, heading, roll) = pose(&self.log, t, &row);
            let q = pointing_quat(elev, heading, roll);
            let mut p = Vec::with_capacity(16);
            for v in q {
                p.extend_from_slice(&(v as f32).to_le_bytes());
            }
            self.queue.push_back(Packet {
                t_us,
                packet_id: 2,
                payload: p,
            });

            // GPS: each logged fix at its own time. On the pad and on the ground, the first and
            // last fix again once a second.
            let fix = if t < first_t || t > last_t {
                self.tick
                    .is_multiple_of(20)
                    .then(|| if t < first_t { self.log.fixes.first() } else { self.log.fixes.last() })
                    .flatten()
                    .copied()
            } else {
                let f = self.log.fixes.get(self.next_fix).filter(|f| f.t <= t).copied();
                if f.is_some() {
                    self.next_fix += 1;
                    // Skip fixes that fell inside the same 0.05 s step.
                    while self.log.fixes.get(self.next_fix).is_some_and(|g| g.t <= t) {
                        self.next_fix += 1;
                    }
                }
                f
            };
            if let Some(f) = fix {
                let mut p = Vec::with_capacity(21);
                p.extend_from_slice(&f.lat.to_le_bytes());
                p.extend_from_slice(&f.lon.to_le_bytes());
                p.extend_from_slice(&(f.alt as f32).to_le_bytes());
                p.push(f.sats);
                self.queue.push_back(Packet {
                    t_us,
                    packet_id: 3,
                    payload: p,
                });
            }
            if self.tick.is_multiple_of(4) {
                let mut p = Vec::with_capacity(12);
                for v in [row.batt_v, row.drogue_v, row.main_v] {
                    p.extend_from_slice(&(v as f32).to_le_bytes());
                }
                self.queue.push_back(Packet {
                    t_us,
                    packet_id: 4,
                    payload: p,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use downrange_core::schema::Mission;

    #[test]
    fn the_log_is_the_flight_that_was_flown() {
        let log = Log::parse();
        let apogee = log.rows.iter().map(|r| r.height).fold(f64::MIN, f64::max);
        assert!((apogee - 3898.37).abs() < 0.5, "recorded apogee is 3898.37 m, got {apogee}");
        assert!((log.apogee_t - 28.8).abs() < 0.2);
        assert!(log.fixes.len() > 200, "about one fix a second for 238 s");
        let (a, b) = log.span();
        assert!(a < 0.0 && b > 237.0);
        // Drift on the way up was to the north and a little west.
        assert!(log.ascent_bearing > 270.0 || log.ascent_bearing < 60.0, "bearing {}", log.ascent_bearing);
    }

    #[test]
    fn packets_match_the_mission_and_a_cycle_runs_pad_to_landed() {
        let m = Mission::from_toml(FLIGHT_MISSION_TOML).expect("mission parses");
        assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        let mut g = RealFlight::new();
        let period = g.log().period_s();
        let mut states = std::collections::BTreeSet::new();
        let mut max_h = 0.0f32;
        let mut gps = 0;
        loop {
            let p = g.next_packet();
            if p.t_us as f64 * 1e-6 > period {
                break;
            }
            assert_eq!(Some(p.payload.len()), m.payload_len(p.packet_id), "packet {}", p.packet_id);
            if p.packet_id == 1 {
                states.insert(p.payload[0]);
                max_h = max_h.max(f32::from_le_bytes(p.payload[1..5].try_into().unwrap()));
            }
            if p.packet_id == 3 {
                gps += 1;
            }
        }
        assert_eq!(states.into_iter().collect::<Vec<_>>(), vec![2, 3, 5, 6, 7, 8]);
        assert!((max_h - 3898.37).abs() < 1.0);
        assert!(gps > 230, "{gps} fixes");
    }

    #[test]
    fn the_rocket_on_the_rail_points_up_and_toward_its_heading() {
        let q = pointing_quat(80.0, 75.0, 0.0);
        // Rotate body z: v' = q v q*.
        let v = qmul(qmul(q, [0.0, 0.0, 0.0, 1.0]), [q[0], -q[1], -q[2], -q[3]]);
        let (e, n, u) = (v[1], v[2], v[3]);
        assert!((u - 80f64.to_radians().sin()).abs() < 1e-9);
        assert!((e.atan2(n).to_degrees() - 75.0).abs() < 1e-6);
    }
}
