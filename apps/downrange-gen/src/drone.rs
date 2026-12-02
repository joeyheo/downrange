//! A survey drone mapping a field: a quadcopter on a six-cell battery takes off, flies a
//! lawnmower pattern at 60 m for a camera, comes home and lands.
//!
//! The flight follows its waypoints at 8 m/s with a steady wind from the west, so it pitches
//! more into the wind and crabs on the crosswind legs. Roll and pitch come from the
//! acceleration it needs; the battery sags under load and recovers at rest.
//! A new flight starts every ten minutes of vehicle time, in real time.
//!
//! Packets match `missions/demo-drone.toml`:
//!   1 att    10 Hz  roll, pitch, heading
//!   2 pos     5 Hz  latitude, longitude, height, ground speed, climb rate, satellites
//!   3 status  2 Hz  battery voltage, current, used, remaining, RC signal, mode

use crate::Packet;
use downrange_flight::rng::Rng;

pub const DEMO_DRONE_MISSION_TOML: &str = include_str!("../../../missions/demo-drone.toml");

/// Home: the edge of a field west of Davis, California, 40 m south-west of the green field the
/// survey covers in the USGS imagery the template uses.
pub const HOME_LAT: f64 = 38.5336;
pub const HOME_LON: f64 = -121.7995;
const CRUISE: f64 = 8.0;
const HEIGHT: f64 = 60.0;
/// Wind from the west, m/s toward the east.
const WIND_E: f64 = 4.0;
/// Seconds on the ground before arming, and the length of one whole cycle.
pub const PRE_S: f64 = 60.0;
pub const PERIOD_S: f64 = 600.0;

/// The survey pattern, metres east and north of home: six legs 40 m apart.
fn waypoints() -> Vec<(f64, f64)> {
    let mut w = Vec::new();
    for k in 0..6 {
        let n = 40.0 + k as f64 * 40.0;
        if k % 2 == 0 {
            w.push((40.0, n));
            w.push((340.0, n));
        } else {
            w.push((340.0, n));
            w.push((40.0, n));
        }
    }
    w
}

pub struct Drone {
    noise: Rng,
    tick: u64,
    cycle_start: f64,
    mode: u8,
    e: f64,
    n: f64,
    h: f64,
    ve: f64,
    vn: f64,
    vz: f64,
    heading: f64,
    wp: usize,
    used_mah: f64,
    landed_at: f64,
    queue: std::collections::VecDeque<Packet>,
}

/// Modes: 0 DISARMED, 1 ARMED, 2 TAKEOFF, 3 MISSION, 4 RTL, 5 LAND.
impl Drone {
    pub fn new(seed: u64) -> Self {
        Drone {
            noise: Rng::new(seed ^ 0xD20E),
            tick: 0,
            cycle_start: 0.0,
            mode: 0,
            e: 0.0,
            n: 0.0,
            h: 0.0,
            ve: 0.0,
            vn: 0.0,
            vz: 0.0,
            heading: 90.0,
            wp: 0,
            used_mah: 0.0,
            landed_at: f64::MAX,
            queue: Default::default(),
        }
    }

    pub fn next_packet(&mut self) -> Packet {
        loop {
            if let Some(p) = self.queue.pop_front() {
                return p;
            }
            self.tick += 1;
            let dt = 0.1;
            let vt = self.tick as f64 * dt;
            let start = (vt / PERIOD_S).floor() * PERIOD_S;
            if start != self.cycle_start {
                *self = Drone {
                    noise: std::mem::replace(&mut self.noise, Rng::new(0)),
                    tick: self.tick,
                    cycle_start: start,
                    ..Drone::new(0)
                };
            }
            let t = vt - self.cycle_start;
            let wps = waypoints();
            // What the autopilot wants: a velocity toward the target, and a climb rate.
            let (mut want_e, mut want_n, mut want_z) = (0.0, 0.0, 0.0);
            match self.mode {
                0 if t >= PRE_S && self.landed_at == f64::MAX => self.mode = 1,
                1 if t >= PRE_S + 5.0 => self.mode = 2,
                2 => {
                    want_z = if self.h < HEIGHT - 1.0 { 3.0 } else { 0.0 };
                    if self.h >= HEIGHT - 1.0 {
                        self.mode = 3;
                    }
                }
                3 | 4 => {
                    let target = if self.mode == 3 { wps[self.wp] } else { (0.0, 0.0) };
                    let (de, dn) = (target.0 - self.e, target.1 - self.n);
                    let d = (de * de + dn * dn).sqrt();
                    let speed = CRUISE.min(d * 0.6).max(0.5);
                    if d > 0.5 {
                        want_e = de / d * speed;
                        want_n = dn / d * speed;
                    }
                    if d < 3.0 {
                        if self.mode == 3 {
                            self.wp += 1;
                            if self.wp >= wps.len() {
                                self.mode = 4;
                            }
                        } else {
                            self.mode = 5;
                        }
                    }
                }
                5 => {
                    want_z = if self.h > 8.0 { -1.5 } else { -0.6 };
                    if self.h <= 0.05 {
                        self.h = 0.0;
                        self.mode = 0;
                        self.landed_at = t;
                    }
                }
                _ => {}
            }
            // Accelerate toward it, at most 2.5 m/s^2.
            let (ae, an) = (((want_e - self.ve) * 1.2).clamp(-2.5, 2.5), ((want_n - self.vn) * 1.2).clamp(-2.5, 2.5));
            self.ve += ae * dt;
            self.vn += an * dt;
            self.vz += ((want_z - self.vz) * 2.0) * dt;
            self.e += self.ve * dt;
            self.n += self.vn * dt;
            self.h = (self.h + self.vz * dt).max(0.0);
            let flying = matches!(self.mode, 2..=5) && self.h > 0.0 || self.mode == 2;
            if !flying {
                self.ve = 0.0;
                self.vn = 0.0;
                self.vz = self.vz.max(0.0) * 0.0;
            }
            // Heading: the camera faces along the leg; the nose turns at most 45 deg/s.
            let gs = self.ve.hypot(self.vn);
            if gs > 1.0 {
                let want = self.ve.atan2(self.vn).to_degrees();
                let diff = (want - self.heading + 540.0).rem_euclid(360.0) - 180.0;
                self.heading = (self.heading + diff.clamp(-45.0 * dt, 45.0 * dt)).rem_euclid(360.0);
            }
            // Tilt: what it takes to hold the air-relative velocity and make the turn.
            let (air_e, air_n) = (self.ve - WIND_E, self.vn);
            let drag_e = 0.022 * air_e * air_e.abs();
            let drag_n = 0.022 * air_n * air_n.abs();
            let (fe, f_n) = if flying { (ae + drag_e, an + drag_n) } else { (0.0, 0.0) };
            let hr = self.heading.to_radians();
            // Into the body frame: forward along the heading, right across it.
            let fwd = fe * hr.sin() + f_n * hr.cos();
            let right = fe * hr.cos() - f_n * hr.sin();
            let pitch = -(fwd / 9.81).atan().to_degrees() + if flying { 0.4 * self.noise.normal() } else { 0.0 };
            let roll = (right / 9.81).atan().to_degrees() + if flying { 0.4 * self.noise.normal() } else { 0.0 };
            // Power: hover current, more for speed and climb. A 6S pack, 10 Ah.
            let amps = match self.mode {
                0 => 0.6,
                1 => 2.0,
                _ => 19.0 + 0.08 * (air_e * air_e + air_n * air_n) + 6.0 * self.vz.max(0.0),
            } + 0.3 * self.noise.normal();
            self.used_mah += amps * dt / 3.6;
            let remaining = (100.0 * (1.0 - self.used_mah / 10_000.0)).clamp(0.0, 100.0);
            let volts = 25.2 - 3.2 * (1.0 - remaining / 100.0) - 0.012 * amps;
            let t_us = (vt * 1e6) as u64;

            let mut p = Vec::with_capacity(12);
            for v in [roll, pitch, self.heading] {
                p.extend_from_slice(&(v as f32).to_le_bytes());
            }
            self.queue.push_back(Packet {
                t_us,
                packet_id: 1,
                payload: p,
            });
            if self.tick.is_multiple_of(2) {
                let lat = HOME_LAT + (self.n / 6_371_000.0).to_degrees();
                let lon = HOME_LON + (self.e / (6_371_000.0 * HOME_LAT.to_radians().cos())).to_degrees();
                let mut p = Vec::with_capacity(29);
                p.extend_from_slice(&lat.to_le_bytes());
                p.extend_from_slice(&lon.to_le_bytes());
                for v in [self.h + 0.15 * self.noise.normal(), gs, self.vz] {
                    p.extend_from_slice(&(v as f32).to_le_bytes());
                }
                p.push(14 + (self.noise.uniform() * 4.0) as u8);
                self.queue.push_back(Packet {
                    t_us,
                    packet_id: 2,
                    payload: p,
                });
            }
            if self.tick.is_multiple_of(5) {
                let dist = self.e.hypot(self.n);
                let rssi = -42.0 - 20.0 * (dist.max(5.0) / 5.0).log10() + 1.0 * self.noise.normal();
                let mut p = Vec::with_capacity(21);
                for v in [volts, amps.max(0.0), self.used_mah, remaining, rssi] {
                    p.extend_from_slice(&(v as f32).to_le_bytes());
                }
                p.push(self.mode);
                self.queue.push_back(Packet {
                    t_us,
                    packet_id: 3,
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
    fn a_cycle_takes_off_flies_the_pattern_and_lands_home() {
        let m = Mission::from_toml(DEMO_DRONE_MISSION_TOML).unwrap();
        assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        let mut d = Drone::new(4);
        let (mut modes, mut top, mut max_roll) = (std::collections::BTreeSet::new(), 0.0f32, 0.0f32);
        let mut landed = None;
        for _ in 0..30_000 {
            let p = d.next_packet();
            assert_eq!(Some(p.payload.len()), m.payload_len(p.packet_id), "packet {}", p.packet_id);
            let f = |i: usize| f32::from_le_bytes(p.payload[i..i + 4].try_into().unwrap());
            match p.packet_id {
                1 => max_roll = max_roll.max(f(0).abs()).max(f(4).abs()),
                2 => top = top.max(f(16)),
                _ => {
                    modes.insert(p.payload[20]);
                }
            }
            if d.landed_at < f64::MAX && landed.is_none() {
                landed = Some((d.landed_at, d.e.hypot(d.n), d.used_mah));
            }
        }
        assert_eq!(modes.into_iter().collect::<Vec<_>>(), vec![0, 1, 2, 3, 4, 5]);
        assert!((top - 60.0).abs() < 2.0, "survey height {top}");
        assert!(
            max_roll > 5.0 && max_roll < 30.0,
            "banks in the turns, inside the warning band: {max_roll}"
        );
        let (at, from_home, used) = landed.expect("it landed");
        assert!(at > 300.0 && at < 600.0, "landed at {at} s");
        assert!(from_home < 3.0, "landed {from_home} m from home");
        assert!(used > 1000.0 && used < 5000.0, "used {used} mAh");
    }
}
