//! A Baja SAE car in endurance: the Kohler CH440 every team runs, governed at 3,800 rpm, a CVT
//! between 3.9:1 and 0.9:1, an 8:1 gearbox, 23-inch tyres, on a made-up dirt loop of about a
//! kilometre and a half with bumps in it.
//!
//! The CVT holds the engine near 3,400 rpm while the car gathers speed and lets it reach the
//! governor at top speed. Below engagement the engine idles and the car stops. The belt warms
//! with load and slip. Each run: the pits, five laps, a refuelling stop with the engine off,
//! five more laps. A new run every 30 minutes of vehicle time; the template plays it 4 times fast.
//!
//! Packets match `missions/demo-baja.toml`:
//!   1 drive 20 Hz  engine rpm, CVT secondary rpm, CVT ratio, speed, throttle
//!   2 susp  50 Hz  four suspension travels, vertical g, lateral g
//!   3 temps  1 Hz  CVT belt, cylinder head, fuel left, battery
//!   4 lap    1 Hz  state, lap, lap time, last and best lap, distance
//!   5 gps    5 Hz  latitude, longitude, heading

use crate::track::{to_latlon, Driver, Track};
use crate::Packet;
use downrange_flight::rng::Rng;
use std::f64::consts::PI;

pub const DEMO_BAJA_MISSION_TOML: &str = include_str!("../../../missions/demo-baja.toml");

/// The course: a lap of the motocross lanes at Budds Creek Motocross Park, Mechanicsville,
/// Maryland, where Baja SAE Maryland is held. Traced from USGS imagery; see the file's header.
const BUDDS_CREEK: &str = include_str!("courses/budds-creek.csv");

/// The lap and the point its metres are measured from, (lat, lon). A Baja car turns tighter
/// than a Formula SAE car; no corner counts as under 3 m.
pub fn baja_course() -> &'static (Track, (f64, f64)) {
    static COURSE: std::sync::OnceLock<(Track, (f64, f64))> = std::sync::OnceLock::new();
    COURSE.get_or_init(|| Track::traced(BUDDS_CREEK, 5, 3.0))
}
pub const PERIOD_S: f64 = 1800.0;
const MASS: f64 = 270.0;
const WHEEL_R: f64 = 0.292;
const GEARBOX: f64 = 8.0;
const CVT_LOW: f64 = 3.9;
const CVT_HIGH: f64 = 0.9;
const GOVERNED: f64 = 3800.0;
const IDLE: f64 = 1800.0;
const ENGAGE: f64 = 2200.0;
const LAPS_PER_STINT: u32 = 5;

pub const PITS: u8 = 0;
pub const RACING: u8 = 1;
pub const REFUEL: u8 = 2;
pub const FINISHED: u8 = 3;

pub struct Baja {
    noise: Rng,
    track: Track,
    profile: Vec<f64>,
    /// Height of the ground under the course, mm, one value a metre: the bumps.
    bumps: Vec<f64>,
    driver: Driver,
    tick: u64,
    cycle_start: f64,
    pub state: u8,
    since: f64,
    stint: u32,
    engine: f64,
    pub belt: f64,
    head: f64,
    pub fuel: f64,
    susp_v: [f64; 4],
    susp_x: [f64; 4],
    lap_start: f64,
    pub last_lap: f64,
    pub best_lap: f64,
    distance: f64,
    pub top_rpm: f64,
    pub peak_belt: f64,
    queue: std::collections::VecDeque<Packet>,
}

impl Baja {
    pub fn new(seed: u64) -> Self {
        let track = baja_course().0.clone();
        let profile = track.profile(
            // Dirt: much less grip than a paved track.
            |_| 0.62 * 9.81,
            |v| {
                // Roughly 7 kW at the wheels, with the CVT holding the engine near its power peak.
                let drive = (7000.0 / v.max(1.5)).min(0.55 * 9.81 * MASS);
                (drive - 0.5 * 1.2 * 0.9 * v * v - 0.06 * MASS * 9.81) / MASS
            },
            0.7 * 9.81,
            GOVERNED / CVT_HIGH / GEARBOX * 2.0 * PI * WHEEL_R / 60.0,
        );
        let mut r = Rng::new(0xB0B5);
        let n = track.len();
        let mut bumps = vec![0.0; n];
        // A few whoops sections and rough patches, the rest smooth-ish.
        for (i, b) in bumps.iter_mut().enumerate() {
            let s = i as f64;
            let whoops = if (s / n as f64 * 7.0).fract() < 0.18 {
                70.0 * (s * 2.0 * PI / 6.0).sin()
            } else {
                0.0
            };
            *b = whoops + 12.0 * r.normal();
        }
        Baja {
            noise: Rng::new(seed ^ 0xBA7A),
            track,
            profile,
            bumps,
            driver: Driver::new(),
            tick: 0,
            cycle_start: 0.0,
            state: PITS,
            since: 0.0,
            stint: 0,
            engine: 0.0,
            belt: 32.0,
            head: 40.0,
            fuel: 100.0,
            susp_v: [0.0; 4],
            susp_x: [0.0; 4],
            lap_start: 0.0,
            last_lap: 0.0,
            best_lap: 0.0,
            distance: 0.0,
            top_rpm: 0.0,
            peak_belt: 0.0,
            queue: Default::default(),
        }
    }

    pub fn lap_length_m(&self) -> usize {
        self.track.len()
    }

    pub fn next_packet(&mut self) -> Packet {
        loop {
            if let Some(p) = self.queue.pop_front() {
                return p;
            }
            self.tick += 1;
            let dt = 0.02;
            let vt = self.tick as f64 * dt;
            let start = (vt / PERIOD_S).floor() * PERIOD_S;
            if start != self.cycle_start {
                let mut fresh = Baja::new(0);
                fresh.noise = std::mem::replace(&mut self.noise, Rng::new(0));
                fresh.tick = self.tick;
                fresh.cycle_start = start;
                *self = fresh;
            }
            self.step(vt, dt);
        }
    }

    fn step(&mut self, vt: f64, dt: f64) {
        self.since += dt;
        let laps_in_stint = self.driver.laps.saturating_sub(self.stint * LAPS_PER_STINT);
        let next = match self.state {
            PITS if self.since > 60.0 => Some(RACING),
            RACING if laps_in_stint >= LAPS_PER_STINT && self.driver.v < 0.2 => {
                self.stint += 1;
                Some(if self.stint < 2 { REFUEL } else { FINISHED })
            }
            REFUEL if self.since > 120.0 => Some(RACING),
            _ => None,
        };
        if let Some(s) = next {
            if s == REFUEL {
                // The tank is topped up during the stop.
                self.fuel = 100.0;
            }
            if s == RACING {
                self.lap_start = vt;
            }
            self.state = s;
            self.since = 0.0;
        }
        let racing = self.state == RACING;
        let stopping = racing && laps_in_stint >= LAPS_PER_STINT;
        let m = self
            .driver
            .step(&self.track, &self.profile, if racing { 0.93 } else { 0.0 }, !racing || stopping, dt);
        if m.lap_done && racing {
            let lap = vt - self.lap_start;
            if laps_in_stint > 0 {
                self.last_lap = lap;
                if self.best_lap == 0.0 || lap < self.best_lap {
                    self.best_lap = lap;
                }
            }
            self.lap_start = vt;
            self.driver.pace = 1.0 + 0.02 * self.noise.normal();
        }
        self.distance += m.v * dt;
        let engine_on = matches!(self.state, PITS | RACING);
        let wheel_rpm = m.v / WHEEL_R * 30.0 / PI;
        let secondary = wheel_rpm * GEARBOX;
        let throttle = if !engine_on {
            0.0
        } else if racing && m.a_long > 0.15 {
            100.0
        } else if racing && m.a_long > -0.3 && m.v > 1.0 {
            55.0
        } else {
            0.0
        };
        // The CVT: the engine sits near its shift-out speed under load, the ratio follows.
        let want = if !engine_on {
            0.0
        } else if throttle > 0.0 {
            let shift = 3350.0 + 450.0 * (m.v / 16.0).min(1.0);
            shift.max(secondary * CVT_HIGH).min(GOVERNED + 30.0 * self.noise.normal().abs())
        } else {
            (secondary * CVT_LOW).clamp(IDLE, GOVERNED)
        };
        self.engine += (want - self.engine) * (dt * 6.0).min(1.0);
        self.top_rpm = self.top_rpm.max(self.engine);
        let engaged = self.engine > ENGAGE && secondary > 1.0;
        let ratio = if engaged {
            (self.engine / secondary).clamp(CVT_HIGH, CVT_LOW)
        } else {
            CVT_LOW
        };
        // Belt heat: load and slip in, airflow out.
        let slip = if engaged {
            ((self.engine / secondary - ratio).abs() / ratio).min(1.0)
        } else {
            0.0
        };
        let heat = throttle / 100.0 * (0.25 + 0.5 * slip) + if ratio > 3.0 && throttle > 0.0 { 0.1 } else { 0.0 };
        self.belt += (heat * 2.0 - (self.belt - 30.0) * (0.004 + 0.0004 * m.v)) * dt;
        self.peak_belt = self.peak_belt.max(self.belt);
        let head_target = if engine_on { 120.0 + 75.0 * throttle / 100.0 } else { 40.0 };
        self.head += (head_target - self.head) * dt / 90.0;
        if engine_on {
            // A full tank runs about 50 minutes flat out.
            self.fuel -= (0.25 + throttle / 100.0) * dt / 30.0;
        }
        // Suspension: each corner a spring and damper over the bumps, plus roll and pitch.
        let n = self.track.len();
        let lat_g = m.a_lat / 9.81;
        let long_g = m.a_long / 9.81;
        let mut vert = 0.0;
        for c in 0..4 {
            let front = c < 2;
            let left = c % 2 == 0;
            let at = (m.s as usize + if front { 1 } else { 0 }) % n;
            let road = self.bumps[at] * (m.v / 10.0).min(1.0);
            let static_mm = 115.0;
            let roll = 22.0 * lat_g * if left { -1.0 } else { 1.0 };
            let pitch = 15.0 * long_g * if front { -1.0 } else { 1.0 };
            let target = static_mm + roll + pitch + road;
            let (k, c_d) = (60.0, 9.0);
            let a = k * (target - self.susp_x[c]) - c_d * self.susp_v[c];
            self.susp_v[c] += a * dt;
            self.susp_x[c] = (self.susp_x[c] + self.susp_v[c] * dt).clamp(0.0, 250.0);
            vert += a / 4.0;
        }
        let vert_g = 1.0 + vert / 9810.0 * 0.6 + 0.04 * self.noise.normal();
        let t_us = (vt * 1e6) as u64;
        let f = |vals: &[f64]| {
            let mut p = Vec::with_capacity(vals.len() * 4);
            for v in vals {
                p.extend_from_slice(&(*v as f32).to_le_bytes());
            }
            p
        };
        let x = self.susp_x;
        self.queue.push_back(Packet {
            t_us,
            packet_id: 2,
            payload: f(&[x[0], x[1], x[2], x[3], vert_g, lat_g]),
        });
        if self.tick.is_multiple_of(5) {
            self.queue.push_back(Packet {
                t_us,
                packet_id: 1,
                payload: f(&[self.engine, secondary, if engaged { ratio } else { 0.0 }, m.v * 3.6, throttle]),
            });
        }
        if self.tick.is_multiple_of(10) {
            let (e, nn) = self.track.pts[(m.s as usize) % n];
            let (lat0, lon0) = baja_course().1;
            let (lat, lon) = to_latlon(lat0, lon0, e, nn);
            let mut p = Vec::with_capacity(20);
            p.extend_from_slice(&lat.to_le_bytes());
            p.extend_from_slice(&lon.to_le_bytes());
            p.extend_from_slice(&(self.track.heading(m.s as usize) as f32).to_le_bytes());
            self.queue.push_back(Packet {
                t_us,
                packet_id: 5,
                payload: p,
            });
        }
        if self.tick.is_multiple_of(50) {
            let battery = if engine_on { 12.9 } else { 12.5 } + 0.04 * self.noise.normal();
            self.queue.push_back(Packet {
                t_us,
                packet_id: 3,
                payload: f(&[self.belt, self.head, self.fuel.max(0.0), battery]),
            });
            let lap_time = if racing { vt - self.lap_start } else { 0.0 };
            let mut p = vec![self.state];
            p.extend_from_slice(&(self.driver.laps.min(u16::MAX as u32) as u16).to_le_bytes());
            p.extend(f(&[lap_time, self.last_lap, self.best_lap, self.distance / 1000.0]));
            self.queue.push_back(Packet {
                t_us,
                packet_id: 4,
                payload: p,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use downrange_core::schema::Mission;

    #[test]
    fn an_endurance_run_holds_the_governor_and_refuels() {
        let m = Mission::from_toml(DEMO_BAJA_MISSION_TOML).unwrap();
        assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        let mut car = Baja::new(7);
        let len = car.lap_length_m();
        // The lap of the Budds Creek motocross lanes, as traced: 1,291 m.
        assert!((1250..1340).contains(&len), "loop {len} m");
        let (mut top_kmh, mut ratios, mut states, mut max_travel, mut min_travel) = (0.0f32, (9.0f32, 0.0f32), Vec::new(), 0.0f32, 999.0f32);
        while (car.tick as f64) * 0.02 < PERIOD_S - 1.0 {
            let p = car.next_packet();
            assert_eq!(Some(p.payload.len()), m.payload_len(p.packet_id), "packet {}", p.packet_id);
            let f = |i: usize| f32::from_le_bytes(p.payload[i..i + 4].try_into().unwrap());
            match p.packet_id {
                1 => {
                    top_kmh = top_kmh.max(f(12));
                    if f(8) > 0.0 {
                        ratios = (ratios.0.min(f(8)), ratios.1.max(f(8)));
                    }
                }
                2 => {
                    for c in 0..4 {
                        max_travel = max_travel.max(f(c * 4));
                        min_travel = min_travel.min(f(c * 4));
                    }
                }
                4 if states.last() != Some(&p.payload[0]) => states.push(p.payload[0]),
                _ => {}
            }
        }
        assert_eq!(states, vec![PITS, RACING, REFUEL, RACING, FINISHED]);
        assert!(car.top_rpm <= GOVERNED + 150.0 && car.top_rpm > 3500.0, "top rpm {}", car.top_rpm);
        assert!((40.0..62.0).contains(&top_kmh), "top speed {top_kmh} km/h");
        assert!(ratios.0 < 1.2 && ratios.1 > 2.5, "CVT ratio range {ratios:?}");
        assert!(max_travel > 160.0 && min_travel < 80.0, "suspension {min_travel} to {max_travel} mm");
        assert!(car.peak_belt > 50.0 && car.peak_belt < 110.0, "belt {} C", car.peak_belt);
        assert!(car.fuel > 20.0, "fuel left {}", car.fuel);
        assert!((90.0..260.0).contains(&car.best_lap), "best lap {} s", car.best_lap);
    }
}
