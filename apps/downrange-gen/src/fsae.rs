//! A Formula SAE car on track: a 600 cc four-cylinder through a 20 mm restrictor, about 290 kg
//! with the driver, on a made-up autocross-style lap of about a kilometre.
//!
//! Each run: the engine idles in the pits, an out lap, six flying laps, an in lap, and the car
//! parked with the engine off. The gearbox shifts up near 12,500 rpm and down to stay in the
//! power band. Dampers move with roll, pitch and downforce. Coolant and oil warm up over the
//! run. A new run starts every ten minutes of vehicle time, in real time.
//!
//! Packets match `missions/demo-fsae.toml`:
//!   1 engine  20 Hz  rpm, throttle, manifold pressure, lambda, gear
//!   2 chassis 50 Hz  speed, lateral and longitudinal g, yaw rate, steering, brake pressures
//!   3 wheels  20 Hz  four wheel speeds, four damper positions
//!   4 temps    2 Hz  coolant, oil temperature and pressure, fuel pressure, battery, fuel used
//!   5 lap      2 Hz  session state, lap, lap time, last and best lap, distance
//!   6 gps     10 Hz  latitude, longitude, heading

use crate::track::{to_latlon, Driver, Track};
use crate::Packet;
use downrange_flight::rng::Rng;
use std::f64::consts::PI;

pub const DEMO_FSAE_MISSION_TOML: &str = include_str!("../../../missions/demo-fsae.toml");

/// The course: Blue Max Kart Club in Davis, California, a real circuit where the UC Davis
/// Formula SAE team tests. Its centreline was traced from USGS imagery; see the file's header.
const BLUE_MAX: &str = include_str!("courses/blue-max.csv");

pub const PERIOD_S: f64 = 600.0;
const PITS_S: f64 = 60.0;
const MASS: f64 = 290.0;
const WHEEL_R: f64 = 0.26;
const PRIMARY: f64 = 2.111;
const FINAL: f64 = 2.9;
const GEARS: [f64; 6] = [2.666, 1.937, 1.611, 1.409, 1.260, 1.166];
const WHEELBASE: f64 = 1.55;
const TRACK_W: f64 = 1.2;

/// The lap both Formula SAE templates drive, and the point its metres are measured from.
/// Blue Max's tightest hairpins are under 3 m at the centreline; a Formula SAE car takes them
/// using the track's width, so no corner counts as tighter than 4.5 m (the rules' smallest
/// hairpin is 9 m across the outside).
pub fn fsae_course() -> &'static (Track, (f64, f64)) {
    static COURSE: std::sync::OnceLock<(Track, (f64, f64))> = std::sync::OnceLock::new();
    COURSE.get_or_init(|| Track::traced(BLUE_MAX, 5, 4.5))
}

/// The course's points, in metres east and north of [`fsae_origin`].
pub fn fsae_track() -> Track {
    fsae_course().0.clone()
}

/// The middle of the course, (lat, lon).
pub fn fsae_origin() -> (f64, f64) {
    fsae_course().1
}

/// Sideways grip with downforce, m/s^2.
pub fn fsae_grip(v: f64) -> f64 {
    (1.45 + 0.0006 * v * v) * 9.81
}

fn engine_rpm(v: f64, gear: usize) -> f64 {
    v / WHEEL_R * FINAL * PRIMARY * GEARS[gear] * 30.0 / PI
}

/// Engine power at the crank, W: a restricted 600, flat near the top.
fn power_at(rpm: f64) -> f64 {
    let x = (rpm / 11_500.0).clamp(0.0, 1.2);
    56_000.0 * (1.6 * x - 0.6 * x * x).clamp(0.0, 1.0)
}

/// Session states, as in the mission file.
pub const PITS: u8 = 0;
pub const OUT_LAP: u8 = 1;
pub const RACING: u8 = 2;
pub const IN_LAP: u8 = 3;
pub const PARKED: u8 = 4;

pub struct Fsae {
    noise: Rng,
    track: Track,
    profile: Vec<f64>,
    driver: Driver,
    tick: u64,
    cycle_start: f64,
    pub state: u8,
    gear: usize,
    rpm: f64,
    coolant: f64,
    oil: f64,
    fuel_l: f64,
    lap_start: f64,
    pub last_lap: f64,
    pub best_lap: f64,
    distance: f64,
    queue: std::collections::VecDeque<Packet>,
}

impl Fsae {
    pub fn new(seed: u64) -> Self {
        let track = fsae_track();
        let profile = track.profile(
            fsae_grip,
            |v| {
                // The best gear's power over drag and rolling, limited by rear-tyre grip.
                let p = (0..6).map(|g| power_at(engine_rpm(v, g))).fold(0.0, f64::max) * 0.88;
                let drive = (p / v.max(2.0)).min(1.3 * 9.81 * MASS);
                (drive - 0.5 * 1.2 * 1.3 * v * v - 0.015 * MASS * 9.81) / MASS
            },
            1.5 * 9.81,
            33.0,
        );
        Fsae {
            noise: Rng::new(seed ^ 0xF5AE),
            track,
            profile,
            driver: Driver::new(),
            tick: 0,
            cycle_start: 0.0,
            state: PITS,
            gear: 0,
            rpm: 0.0,
            coolant: 42.0,
            oil: 40.0,
            fuel_l: 0.0,
            lap_start: 0.0,
            last_lap: 0.0,
            best_lap: 0.0,
            distance: 0.0,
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
                let mut fresh = Fsae::new(0);
                fresh.noise = std::mem::replace(&mut self.noise, Rng::new(0));
                fresh.tick = self.tick;
                fresh.cycle_start = start;
                *self = fresh;
            }
            let t = vt - self.cycle_start;
            self.step(t, vt, dt);
        }
    }

    fn step(&mut self, t: f64, vt: f64, dt: f64) {
        // The session: out of the pits, six flying laps, back in, parked.
        let laps = self.driver.laps;
        self.state = match self.state {
            PITS if t >= PITS_S => OUT_LAP,
            OUT_LAP if laps >= 1 => RACING,
            RACING if laps >= 7 => IN_LAP,
            IN_LAP if laps >= 8 && self.driver.s > 25.0 => PARKED,
            s => s,
        };
        let (want, stop) = match self.state {
            PITS | PARKED => (0.0, true),
            OUT_LAP => (0.72, false),
            IN_LAP => (0.6, false),
            _ => (0.97, false),
        };
        let m = self.driver.step(&self.track, &self.profile, want, stop, dt);
        if m.lap_done {
            let lap = vt - self.lap_start;
            if self.state == RACING || (self.state == OUT_LAP && laps >= 1) {
                self.last_lap = lap;
                if self.best_lap == 0.0 || lap < self.best_lap {
                    self.best_lap = lap;
                }
            }
            self.lap_start = vt;
            // Each lap is a little different.
            self.driver.pace = 1.0 + 0.012 * self.noise.normal();
        }
        if self.state == OUT_LAP && self.lap_start == 0.0 {
            self.lap_start = vt;
        }
        self.distance += m.v * dt;
        let engine_on = self.state != PARKED;
        // Gears: up at 12,500, down when below 8,000, neutral when stopped.
        if m.v < 0.5 {
            self.gear = 0;
        } else {
            let g = self.gear.max(1);
            let r = engine_rpm(m.v, g - 1);
            self.gear = if r > 12_500.0 && g < 6 {
                g + 1
            } else if r < 8_000.0 && g > 1 {
                g - 1
            } else {
                g
            };
        }
        let want_rpm = if !engine_on {
            0.0
        } else if self.gear == 0 {
            if self.state == PITS {
                1_900.0 + 60.0 * self.noise.normal()
            } else {
                3_500.0
            }
        } else {
            engine_rpm(m.v, self.gear - 1).max(3_500.0)
        };
        self.rpm += (want_rpm - self.rpm) * (dt * 18.0).min(1.0);
        let accelerating = m.a_long > -0.5 && m.v > 0.5;
        let throttle = if !engine_on {
            0.0
        } else if m.a_long > 0.4 {
            100.0
        } else if accelerating {
            (25.0 + 8.0 * m.a_long).clamp(8.0, 60.0)
        } else if self.state == PITS {
            3.0
        } else {
            0.0
        };
        let braking_g = (-m.a_long / 9.81).max(0.0);
        let brake_f = if braking_g > 0.05 { 6.0 + 38.0 * braking_g } else { 0.0 } + 0.3 * self.noise.normal().abs();
        let brake_r = brake_f * 0.62;
        let map = if engine_on { 30.0 + 0.68 * throttle } else { 98.5 };
        let lambda = if !engine_on {
            0.0
        } else if throttle > 90.0 {
            0.87 + 0.01 * self.noise.normal()
        } else if throttle < 1.0 && m.v > 1.0 {
            1.6
        } else {
            0.99 + 0.02 * self.noise.normal()
        };
        // Warm-up: coolant to about 92, oil to about 108, quicker under load.
        let load = throttle / 100.0;
        let target_c = if engine_on { 88.0 + 8.0 * load } else { 70.0 };
        self.coolant += (target_c - self.coolant) * dt / if engine_on { 140.0 } else { 400.0 };
        let target_o = if engine_on { 102.0 + 12.0 * load } else { 70.0 };
        self.oil += (target_o - self.oil) * dt / 220.0;
        // The pump turns with the crank: pressure follows rpm, and falls away as the engine
        // spins down after it is switched off rather than all at once.
        let oil_p = (1.2 + 4.4 * (self.rpm / 10_000.0).min(1.0) - 0.008 * (self.oil - 80.0)) * (self.rpm / 1_500.0).clamp(0.0, 1.0);
        self.fuel_l += if engine_on {
            (0.06 + 0.75 * load) * self.rpm / 12_000.0 * dt / 60.0 * 0.9
        } else {
            0.0
        };

        let lat_g = m.a_lat / 9.81 + 0.03 * self.noise.normal();
        let long_g = m.a_long / 9.81 + 0.02 * self.noise.normal();
        let yaw = (m.v * m.curv).to_degrees();
        let steer = (WHEELBASE * m.curv).atan().to_degrees() * 5.2 + 0.6 * self.noise.normal();
        let kmh = m.v * 3.6;
        // Wheels: the outside of a corner turns faster.
        let d_side = m.curv * TRACK_W / 2.0;
        let lock = if braking_g > 1.3 { 0.05 } else { 0.0 };
        let wheel = |side: f64, front: bool| kmh * (1.0 - side * d_side) * if front { 1.0 - lock } else { 1.0 };
        // Dampers, mm of travel: static ride height, roll, pitch, downforce, road.
        let down = 0.0014 * m.v * m.v;
        let damper = |left: bool, front: bool, n: &mut Rng| {
            let roll = 5.5 * lat_g * if left { -1.0 } else { 1.0 };
            let pitch = 4.0 * long_g * if front { -1.0 } else { 1.0 };
            (22.0 + roll + pitch + down + 0.6 * n.normal()).clamp(0.0, 50.0)
        };
        let (dfl, dfr, drl, drr) = (
            damper(true, true, &mut self.noise),
            damper(false, true, &mut self.noise),
            damper(true, false, &mut self.noise),
            damper(false, false, &mut self.noise),
        );
        let t_us = (vt * 1e6) as u64;
        let f = |vals: &[f64]| {
            let mut p = Vec::with_capacity(vals.len() * 4);
            for v in vals {
                p.extend_from_slice(&(*v as f32).to_le_bytes());
            }
            p
        };

        // 50 Hz chassis, every tick.
        self.queue.push_back(Packet {
            t_us,
            packet_id: 2,
            payload: f(&[kmh, lat_g, long_g, yaw, steer, brake_f, brake_r]),
        });
        if self.tick.is_multiple_of(5) {
            let mut p = (self.rpm.max(0.0).round() as u16).to_le_bytes().to_vec();
            p.extend(f(&[throttle, map, lambda]));
            p.push(self.gear as u8);
            self.queue.push_back(Packet {
                t_us,
                packet_id: 1,
                payload: p,
            });
            self.queue.push_back(Packet {
                t_us,
                packet_id: 3,
                payload: f(&[
                    wheel(-1.0, true),
                    wheel(1.0, true),
                    wheel(-1.0, false),
                    wheel(1.0, false),
                    dfl,
                    dfr,
                    drl,
                    drr,
                ]),
            });
        }
        if self.tick.is_multiple_of(10) {
            let n = self.track.len();
            let (e, nn) = self.track.pts[(m.s as usize) % n];
            let (lat0, lon0) = fsae_origin();
            let (lat, lon) = to_latlon(lat0, lon0, e, nn);
            let mut p = Vec::with_capacity(20);
            p.extend_from_slice(&lat.to_le_bytes());
            p.extend_from_slice(&lon.to_le_bytes());
            p.extend_from_slice(&(self.track.heading(m.s as usize) as f32).to_le_bytes());
            self.queue.push_back(Packet {
                t_us,
                packet_id: 6,
                payload: p,
            });
        }
        if self.tick.is_multiple_of(25) {
            let battery = if engine_on { 13.9 } else { 12.6 } + 0.05 * self.noise.normal();
            let fuel_p = if engine_on { 3.0 + 0.04 * self.noise.normal() } else { 0.0 };
            self.queue.push_back(Packet {
                t_us,
                packet_id: 4,
                payload: f(&[self.coolant, self.oil, oil_p.max(0.0), fuel_p, battery, self.fuel_l]),
            });
            let lap_time = if matches!(self.state, PITS | PARKED) { 0.0 } else { vt - self.lap_start };
            let mut p = vec![self.state];
            p.extend_from_slice(&(self.driver.laps.min(u16::MAX as u32) as u16).to_le_bytes());
            p.extend(f(&[lap_time, self.last_lap, self.best_lap, self.distance / 1000.0]));
            self.queue.push_back(Packet {
                t_us,
                packet_id: 5,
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
    fn a_run_laps_the_course_at_formula_sae_speeds() {
        let m = Mission::from_toml(DEMO_FSAE_MISSION_TOML).unwrap();
        assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        let mut car = Fsae::new(3);
        // Blue Max's centreline, as traced: 666 m.
        let len = car.lap_length_m();
        assert!((640..700).contains(&len), "lap {len} m");
        let (mut top_kmh, mut top_rpm, mut max_lat, mut states) = (0.0f32, 0u16, 0.0f32, std::collections::BTreeSet::new());
        let mut gears = std::collections::BTreeSet::new();
        // One whole run.
        while (car.tick as f64) * 0.02 < PERIOD_S - 1.0 {
            let p = car.next_packet();
            assert_eq!(Some(p.payload.len()), m.payload_len(p.packet_id), "packet {}", p.packet_id);
            let f = |i: usize| f32::from_le_bytes(p.payload[i..i + 4].try_into().unwrap());
            match p.packet_id {
                1 => {
                    top_rpm = top_rpm.max(u16::from_le_bytes([p.payload[0], p.payload[1]]));
                    gears.insert(p.payload[14]);
                }
                2 => {
                    top_kmh = top_kmh.max(f(0));
                    max_lat = max_lat.max(f(4).abs());
                }
                5 => {
                    states.insert(p.payload[0]);
                }
                _ => {}
            }
        }
        assert_eq!(states.into_iter().collect::<Vec<_>>(), vec![PITS, OUT_LAP, RACING, IN_LAP, PARKED]);
        assert!((85.0..125.0).contains(&top_kmh), "top speed {top_kmh} km/h");
        assert!((10_000..13_600).contains(&top_rpm), "top rpm {top_rpm}");
        assert!(max_lat > 1.2 && max_lat < 2.3, "peak lateral {max_lat} g");
        assert!(gears.contains(&2) && gears.contains(&3), "gears used {gears:?}");
        // Two thirds of a kilometre of kart track with eleven turns: about half a minute.
        assert!((28.0..42.0).contains(&car.best_lap), "best lap {} s", car.best_lap);
        assert!(car.last_lap >= car.best_lap);
    }
}
