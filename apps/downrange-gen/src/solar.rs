//! A solar car's race day: a single-seat car with a 4 m^2 array, a 5 kWh battery and a hub
//! motor, from 6:30 to 18:30 on a made-up route west across Kansas.
//!
//! Morning charging with the array turned to the sun, driving from 8:00 with a stop at a
//! checkpoint at midday, driving to 17:00, evening charging. The strategy is the simple one
//! teams start from: plan the battery down to 20% by 17:00 and speed up or slow down as the
//! charge runs ahead of or behind that plan. Sun follows the time of day, with passing clouds.
//! A new day every 12 hours of vehicle time; the template plays it 60 times fast.
//!
//! Packets match `missions/demo-solar.toml`:
//!   1 motor  1 Hz    speed, motor rpm, bus voltage and current, motor power, heatsink and motor temps
//!   2 array  1 Hz    three MPPTs' power, array power, irradiance
//!   3 bms    1 Hz    pack voltage and current, state of charge, min and max cell voltage, max cell temp
//!   4 race   0.2 Hz  state, distance, target speed, planned charge, net power
//!   5 gps    0.5 Hz  latitude, longitude

use crate::Packet;
use downrange_flight::rng::Rng;
use std::f64::consts::PI;

pub const DEMO_SOLAR_MISSION_TOML: &str = include_str!("../../../missions/demo-solar.toml");

/// The day starts at 6:30 local time. Central Daylight Time is UTC-5.
pub const DAY_START_H: f64 = 6.5;
pub const PERIOD_S: f64 = 12.0 * 3600.0;
/// Start of the route, west of Topeka, Kansas.
pub const START_LAT: f64 = 39.0500;
pub const START_LON: f64 = -95.8000;
const MASS: f64 = 260.0;
const CRR: f64 = 0.0045;
const CDA: f64 = 0.11;
const ETA: f64 = 0.95;
const AUX_W: f64 = 25.0;
const AREA: f64 = 4.0;
const CELL_EFF: f64 = 0.23;
const SERIES: f64 = 36.0;
const PACK_WH: f64 = 5000.0;
const WHEEL_R: f64 = 0.27;

pub const MORNING_CHARGE: u8 = 0;
pub const DRIVING: u8 = 1;
pub const CHECKPOINT: u8 = 2;
pub const EVENING_CHARGE: u8 = 3;

fn ocv(soc: f64) -> f64 {
    3.0 + 1.15 * (0.1 + 0.8 * soc.clamp(0.0, 1.0) + 0.1 * (1.0 - (1.0 - soc.clamp(0.0, 1.0)).powi(5)))
}

pub struct Solar {
    noise: Rng,
    tick: u64,
    cycle_start: f64,
    pub state: u8,
    pub soc: f64,
    v: f64,
    pub distance_m: f64,
    heading: f64,
    lat: f64,
    lon: f64,
    cloud: f64,
    cloud_target: f64,
    heatsink: f64,
    motor_t: f64,
    pub peak_array: f64,
    pub min_soc_driving: f64,
    queue: std::collections::VecDeque<Packet>,
}

impl Solar {
    pub fn new(seed: u64) -> Self {
        Solar {
            noise: Rng::new(seed ^ 0x501A),
            tick: 0,
            cycle_start: 0.0,
            state: MORNING_CHARGE,
            soc: 0.82,
            v: 0.0,
            distance_m: 0.0,
            heading: 270.0,
            lat: START_LAT,
            lon: START_LON,
            cloud: 1.0,
            cloud_target: 1.0,
            heatsink: 28.0,
            motor_t: 28.0,
            peak_array: 0.0,
            min_soc_driving: 1.0,
            queue: Default::default(),
        }
    }

    pub fn next_packet(&mut self) -> Packet {
        loop {
            if let Some(p) = self.queue.pop_front() {
                return p;
            }
            self.tick += 1;
            let dt = 1.0;
            let vt = self.tick as f64 * dt;
            let start = (vt / PERIOD_S).floor() * PERIOD_S;
            if start != self.cycle_start {
                let mut fresh = Solar::new(0);
                fresh.noise = std::mem::replace(&mut self.noise, Rng::new(0));
                fresh.tick = self.tick;
                fresh.cycle_start = start;
                *self = fresh;
            }
            self.step(vt, vt - self.cycle_start, dt);
        }
    }

    fn step(&mut self, vt: f64, t: f64, dt: f64) {
        let hour = DAY_START_H + t / 3600.0;
        self.state = if hour < 8.0 {
            MORNING_CHARGE
        } else if (12.5..13.25).contains(&hour) {
            CHECKPOINT
        } else if hour < 17.0 {
            DRIVING
        } else {
            EVENING_CHARGE
        };
        // Sun: rises about 6:30, highest at 13:15 local, gone by 20:00. Clouds come and go.
        let elev = (PI * (hour - 6.4) / 13.6).sin().max(0.0);
        if self.noise.uniform() < dt / 900.0 {
            self.cloud_target = if self.noise.uniform() < 0.35 {
                0.25 + 0.4 * self.noise.uniform()
            } else {
                1.0
            };
        }
        self.cloud += (self.cloud_target - self.cloud) * dt / 120.0;
        let irradiance = 1000.0 * elev.powf(1.25) * self.cloud;
        // Stopped, the array is tilted to face the sun; driving, it lies flat.
        let charging = matches!(self.state, MORNING_CHARGE | CHECKPOINT | EVENING_CHARGE);
        let tilt_gain = if charging { 1.0 + 0.45 * (1.0 - elev) } else { 1.0 };
        let array = irradiance * AREA * CELL_EFF * 0.98 * tilt_gain;
        self.peak_array = self.peak_array.max(array);
        // Strategy: plan the charge down to 20% at 17:00 and drive to follow it.
        let plan = if hour < 8.0 {
            self.soc
        } else {
            let k = ((hour - 8.0) / 9.0).clamp(0.0, 1.0);
            0.92 + (0.20 - 0.92) * k
        };
        let target_kmh = if self.state == DRIVING {
            (68.0 + 160.0 * (self.soc - plan)).clamp(40.0, 88.0)
        } else {
            0.0
        };
        let target = target_kmh / 3.6;
        self.v += (target - self.v).clamp(-1.2 * dt, 0.5 * dt);
        if self.v < 0.05 {
            self.v = 0.0;
        }
        // Gentle hills, from the distance along the route.
        let grade = 0.012 * (self.distance_m / 4200.0).sin() + 0.006 * (self.distance_m / 950.0).sin();
        let force = CRR * MASS * 9.81 + 0.5 * 1.18 * CDA * self.v * self.v + MASS * 9.81 * grade;
        let motor = if self.v > 0.0 { (force * self.v / ETA).max(-300.0) } else { 0.0 };
        let net = array - motor - AUX_W;
        let pack_v = ocv(self.soc) * SERIES;
        let current = -net / pack_v; // positive is discharge
        self.soc = (self.soc + net * dt / 3600.0 / PACK_WH).clamp(0.0, 1.0);
        if self.state == DRIVING {
            self.min_soc_driving = self.min_soc_driving.min(self.soc);
        }
        self.distance_m += self.v * dt;
        // The route wanders a little either side of due west.
        self.heading = 270.0 + 12.0 * (self.distance_m / 30_000.0).sin();
        let h = self.heading.to_radians();
        self.lat += (self.v * dt * h.cos() / 6_371_000.0).to_degrees();
        self.lon += (self.v * dt * h.sin() / (6_371_000.0 * self.lat.to_radians().cos())).to_degrees();
        let ambient = 24.0 + 9.0 * elev;
        self.heatsink += ((motor.abs() / 900.0) * 8.0 + ambient - self.heatsink) * dt / 300.0;
        self.motor_t += ((motor.abs() / 900.0) * 30.0 + ambient - self.motor_t) * dt / 600.0;
        let cell_v = pack_v / SERIES - current * 0.0008;
        let rpm = self.v / WHEEL_R * 30.0 / PI;
        let t_us = (vt * 1e6) as u64;
        let f = |vals: &[f64]| {
            let mut p = Vec::with_capacity(vals.len() * 4);
            for v in vals {
                p.extend_from_slice(&(*v as f32).to_le_bytes());
            }
            p
        };
        let bus_i = motor / pack_v;
        self.queue.push_back(Packet {
            t_us,
            packet_id: 1,
            payload: f(&[self.v * 3.6, rpm, pack_v, bus_i, motor, self.heatsink, self.motor_t]),
        });
        let split = [0.36, 0.34, 0.30];
        let mut mp = [0.0; 3];
        for (k, s) in split.iter().enumerate() {
            mp[k] = (array * s * (1.0 + 0.01 * self.noise.normal())).max(0.0);
        }
        self.queue.push_back(Packet {
            t_us,
            packet_id: 2,
            payload: f(&[mp[0], mp[1], mp[2], mp[0] + mp[1] + mp[2], irradiance]),
        });
        self.queue.push_back(Packet {
            t_us,
            packet_id: 3,
            payload: f(&[
                pack_v,
                current,
                self.soc * 100.0,
                cell_v - 0.012,
                cell_v + 0.008,
                ambient + 4.0 + current.abs() * 0.15,
            ]),
        });
        if self.tick.is_multiple_of(5) {
            let mut p = vec![self.state];
            p.extend(f(&[self.distance_m / 1000.0, target_kmh, plan * 100.0, net]));
            self.queue.push_back(Packet {
                t_us,
                packet_id: 4,
                payload: p,
            });
        }
        if self.tick.is_multiple_of(2) {
            let mut p = Vec::with_capacity(16);
            p.extend_from_slice(&self.lat.to_le_bytes());
            p.extend_from_slice(&self.lon.to_le_bytes());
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
    fn a_race_day_follows_the_plan_and_ends_with_charge_to_spare() {
        let m = Mission::from_toml(DEMO_SOLAR_MISSION_TOML).unwrap();
        assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        let mut car = Solar::new(2);
        let mut states = Vec::new();
        let mut soc_at_five = None;
        while (car.tick as f64) < PERIOD_S - 2.0 {
            let p = car.next_packet();
            assert_eq!(Some(p.payload.len()), m.payload_len(p.packet_id), "packet {}", p.packet_id);
            if p.packet_id == 4 && states.last() != Some(&p.payload[0]) {
                states.push(p.payload[0]);
                if p.payload[0] == EVENING_CHARGE {
                    soc_at_five = Some(car.soc);
                }
            }
        }
        assert_eq!(states, vec![MORNING_CHARGE, DRIVING, CHECKPOINT, DRIVING, EVENING_CHARGE]);
        let km = car.distance_m / 1000.0;
        assert!((350.0..650.0).contains(&km), "drove {km} km");
        let soc = soc_at_five.unwrap();
        assert!((0.08..0.40).contains(&soc), "charge at 17:00 {soc}");
        assert!(car.min_soc_driving > 0.05);
        assert!((600.0..1300.0).contains(&car.peak_array), "array peak {} W", car.peak_array);
        assert!(car.soc > soc, "evening charging adds charge");
    }
}
