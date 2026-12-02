//! A Formula SAE Electric car in endurance: 132 lithium-ion cells in series (554 V full, inside
//! the rules' 600 V), one motor through a 3.5:1 reduction, power held to the 80 kW the energy
//! meter allows. Same made-up lap as the combustion car.
//!
//! Each run: low voltage on in the pits, precharge, tractive system active, ready to drive,
//! five laps, a driver change with the tractive system off (the shutdown circuit opens), the
//! same again, then off. Braking above 5 km/h regenerates, as the rules allow. Cell voltages
//! sag under current; cell temperatures climb with the energy taken. A new run every 15
//! minutes of vehicle time, in real time.
//!
//! Packets match `missions/demo-fsae-ev.toml`:
//!   1 inverter 20 Hz  motor rpm, torque, DC voltage and current, power, inverter and motor temps
//!   2 ams       2 Hz  pack voltage and current, state of charge, min and max cell voltage, max and mean cell temps
//!   3 car      20 Hz  speed, lateral and longitudinal g, steering, brake pressure, the two pedal sensors
//!   4 safety    5 Hz  vehicle state, shutdown circuit, IMD, AMS and BSPD status, insulation resistance
//!   5 lap       2 Hz  lap, lap time, last and best lap, distance
//!   6 gps      10 Hz  latitude, longitude, heading

use crate::fsae::{fsae_grip, fsae_origin, fsae_track};
use crate::track::{to_latlon, Driver, Track};
use crate::Packet;
use downrange_flight::rng::Rng;
use std::f64::consts::PI;

pub const DEMO_FSAE_EV_MISSION_TOML: &str = include_str!("../../../missions/demo-fsae-ev.toml");

pub const PERIOD_S: f64 = 900.0;
const MASS: f64 = 300.0;
const WHEEL_R: f64 = 0.26;
const RATIO: f64 = 3.5;
const MAX_TORQUE: f64 = 230.0;
const MAX_POWER: f64 = 80_000.0;
const CELLS: f64 = 132.0;
/// Pack capacity: 132 cells of 14 Ah, about 6.6 kWh.
const AH: f64 = 14.0;
/// Each cell's share of the pack's resistance, ohm.
const R_CELL: f64 = 0.0006;
const LAPS_PER_STINT: u32 = 5;

/// Vehicle states, as in the mission file.
pub const GLV_ON: u8 = 0;
pub const PRECHARGE: u8 = 1;
pub const TS_ACTIVE: u8 = 2;
pub const READY_TO_DRIVE: u8 = 3;
pub const DRIVER_CHANGE: u8 = 4;
pub const TS_OFF: u8 = 5;

fn ocv(soc: f64) -> f64 {
    // A lithium-ion cell from 3.0 V empty to 4.2 V full, steeper at the ends.
    let s = soc.clamp(0.0, 1.0);
    3.0 + 1.2 * (0.12 + 0.76 * s + 0.12 * (1.0 - (1.0 - s).powi(6)))
}

pub struct FsaeEv {
    noise: Rng,
    track: Track,
    profile: Vec<f64>,
    driver: Driver,
    tick: u64,
    cycle_start: f64,
    pub state: u8,
    since: f64,
    stint: u32,
    pub soc: f64,
    pub cell_t: f64,
    inv_t: f64,
    motor_t: f64,
    lap_start: f64,
    pub last_lap: f64,
    pub best_lap: f64,
    distance: f64,
    pub peak_power: f64,
    pub min_cell: f64,
    pub peak_inv: f64,
    pub peak_motor: f64,
    queue: std::collections::VecDeque<Packet>,
}

impl FsaeEv {
    pub fn new(seed: u64) -> Self {
        let track = fsae_track();
        let profile = track.profile(
            fsae_grip,
            |v| {
                let wheel_torque = MAX_TORQUE * RATIO * 0.95;
                let drive = (wheel_torque / WHEEL_R).min(MAX_POWER * 0.93 / v.max(2.0)).min(1.35 * 9.81 * MASS);
                (drive - 0.5 * 1.2 * 1.3 * v * v - 0.015 * MASS * 9.81) / MASS
            },
            1.5 * 9.81,
            31.0,
        );
        FsaeEv {
            noise: Rng::new(seed ^ 0xE7EF),
            track,
            profile,
            driver: Driver::new(),
            tick: 0,
            cycle_start: 0.0,
            state: GLV_ON,
            since: 0.0,
            stint: 0,
            soc: 0.94,
            cell_t: 27.0,
            inv_t: 30.0,
            motor_t: 30.0,
            lap_start: 0.0,
            last_lap: 0.0,
            best_lap: 0.0,
            distance: 0.0,
            peak_power: 0.0,
            min_cell: 9.0,
            peak_inv: 0.0,
            peak_motor: 0.0,
            queue: Default::default(),
        }
    }

    pub fn next_packet(&mut self) -> Packet {
        loop {
            if let Some(p) = self.queue.pop_front() {
                return p;
            }
            self.tick += 1;
            let dt = 0.05;
            let vt = self.tick as f64 * dt;
            let start = (vt / PERIOD_S).floor() * PERIOD_S;
            if start != self.cycle_start {
                let mut fresh = FsaeEv::new(0);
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
            GLV_ON if self.since > 40.0 => Some(PRECHARGE),
            PRECHARGE if self.since > 3.0 => Some(TS_ACTIVE),
            TS_ACTIVE if self.since > 8.0 => Some(READY_TO_DRIVE),
            READY_TO_DRIVE if laps_in_stint >= LAPS_PER_STINT && self.driver.v < 0.2 => {
                self.stint += 1;
                Some(if self.stint < 2 { DRIVER_CHANGE } else { TS_OFF })
            }
            // The rules' driver change: three minutes, tractive system off.
            DRIVER_CHANGE if self.since > 180.0 => Some(PRECHARGE),
            _ => None,
        };
        if let Some(s) = next {
            self.state = s;
            self.since = 0.0;
            if s == READY_TO_DRIVE {
                self.lap_start = vt;
            }
        }
        let driving = self.state == READY_TO_DRIVE;
        let stopping = driving && laps_in_stint >= LAPS_PER_STINT;
        let m = self
            .driver
            .step(&self.track, &self.profile, if driving { 0.95 } else { 0.0 }, !driving || stopping, dt);
        if m.lap_done && driving {
            let lap = vt - self.lap_start;
            // The first lap of a stint starts from rest: not a flying lap.
            if laps_in_stint > 0 {
                self.last_lap = lap;
                if self.best_lap == 0.0 || lap < self.best_lap {
                    self.best_lap = lap;
                }
            }
            self.lap_start = vt;
            self.driver.pace = 1.0 + 0.01 * self.noise.normal();
        }
        self.distance += m.v * dt;
        // Powertrain: force at the wheels to make the acceleration, then torque, then power.
        let force = MASS * m.a_long + 0.5 * 1.2 * 1.3 * m.v * m.v + 0.015 * MASS * 9.81 * (m.v > 0.1) as u8 as f64;
        let mut torque = force * WHEEL_R / RATIO;
        let regen_ok = m.v * 3.6 > 5.0;
        torque = if torque > 0.0 {
            torque.min(MAX_TORQUE)
        } else if regen_ok {
            // Regen takes part of the braking, the brakes do the rest. Near full the BMS lowers
            // the charge current it allows: none above 88%, all of it below 80%.
            let allowed = ((0.88 - self.soc) / 0.08).clamp(0.0, 1.0);
            (torque * 0.35).max(-90.0) * allowed
        } else {
            0.0
        };
        if !driving {
            torque = 0.0;
        }
        let rpm = m.v / WHEEL_R * RATIO * 30.0 / PI;
        let mech = torque * rpm * PI / 30.0;
        let eff = 0.91;
        let mut power = if mech >= 0.0 { mech / eff } else { mech * eff };
        // Teams hold a margin under the 80 kW the energy meter allows: 76 kW here.
        power = power.min(MAX_POWER * 0.95);
        let ts_on = matches!(self.state, TS_ACTIVE | READY_TO_DRIVE);
        let ocv_pack = ocv(self.soc) * CELLS;
        let mut current = if ts_on { power / ocv_pack.max(1.0) + 0.8 } else { 0.0 };
        current += 0.3 * self.noise.normal() * ts_on as u8 as f64;
        let cell_v = ocv(self.soc) - current * R_CELL * 3.0;
        let pack_v = cell_v * CELLS;
        let dc_v = if ts_on {
            pack_v
        } else if self.state == PRECHARGE {
            pack_v * (1.0 - (-self.since / 0.6).exp())
        } else {
            0.0
        };
        self.soc -= current * dt / 3600.0 / AH;
        // Heat: I^2 R in the cells over the pack's heat capacity, and a little cooling.
        self.cell_t += (current * current * R_CELL * CELLS * 3.0 / 42_000.0 - (self.cell_t - 26.0) / 2500.0) * dt;
        // Liquid-cooled: about 50 C for the inverter and 80 C for the motor at an endurance pace.
        self.inv_t += ((power.abs() / 1000.0) * 0.008 - (self.inv_t - 30.0) / 90.0) * dt;
        self.motor_t += ((power.abs() / 1000.0) * 0.012 - (self.motor_t - 30.0) / 160.0) * dt;
        self.peak_inv = self.peak_inv.max(self.inv_t);
        self.peak_motor = self.peak_motor.max(self.motor_t);
        self.peak_power = self.peak_power.max(power / 1000.0);
        let spread = 0.012 + 0.00004 * current.abs();
        let (vmin, vmax) = (cell_v - spread, cell_v + 0.006);
        if ts_on {
            self.min_cell = self.min_cell.min(vmin);
        }
        let pedal = if driving && force > 0.0 {
            (force / 3200.0 * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        let apps1 = pedal + 0.4 * self.noise.normal().abs();
        let apps2 = pedal + 0.8 + 0.4 * self.noise.normal().abs();
        let brake = if m.a_long < -1.0 && driving {
            8.0 + 35.0 * (-m.a_long / 9.81)
        } else {
            0.0
        };
        let sdc = ts_on || self.state == PRECHARGE;
        let t_us = (vt * 1e6) as u64;
        let f = |vals: &[f64]| {
            let mut p = Vec::with_capacity(vals.len() * 4);
            for v in vals {
                p.extend_from_slice(&(*v as f32).to_le_bytes());
            }
            p
        };
        self.queue.push_back(Packet {
            t_us,
            packet_id: 1,
            payload: f(&[rpm, torque, dc_v, current, power / 1000.0, self.inv_t, self.motor_t]),
        });
        let steer = (1.55 * m.curv).atan().to_degrees() * 5.2;
        self.queue.push_back(Packet {
            t_us,
            packet_id: 3,
            payload: f(&[m.v * 3.6, m.a_lat / 9.81, m.a_long / 9.81, steer, brake, apps1, apps2]),
        });
        if self.tick.is_multiple_of(2) {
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
        if self.tick.is_multiple_of(4) {
            let mut p = vec![self.state, sdc as u8, 1, 1, 1];
            p.extend(f(&[1800.0 + 40.0 * self.noise.normal()]));
            self.queue.push_back(Packet {
                t_us,
                packet_id: 4,
                payload: p,
            });
        }
        if self.tick.is_multiple_of(10) {
            self.queue.push_back(Packet {
                t_us,
                packet_id: 2,
                payload: f(&[pack_v, current, self.soc * 100.0, vmin, vmax, self.cell_t + 3.5, self.cell_t]),
            });
            let lap_time = if driving { vt - self.lap_start } else { 0.0 };
            let mut p = (self.driver.laps.min(u16::MAX as u32) as u16).to_le_bytes().to_vec();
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
    fn an_endurance_run_stays_inside_the_rules_and_changes_drivers() {
        let m = Mission::from_toml(DEMO_FSAE_EV_MISSION_TOML).unwrap();
        assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        let mut car = FsaeEv::new(5);
        let mut states = Vec::new();
        let (mut max_v, mut sdc_open_while_driving, mut regen) = (0.0f32, false, false);
        while (car.tick as f64) * 0.05 < PERIOD_S - 1.0 {
            let p = car.next_packet();
            assert_eq!(Some(p.payload.len()), m.payload_len(p.packet_id), "packet {}", p.packet_id);
            let f = |i: usize| f32::from_le_bytes(p.payload[i..i + 4].try_into().unwrap());
            match p.packet_id {
                1 => regen |= f(16) < -2.0,
                2 => max_v = max_v.max(f(0)),
                4 => {
                    if states.last() != Some(&p.payload[0]) {
                        states.push(p.payload[0]);
                    }
                    sdc_open_while_driving |= p.payload[0] == READY_TO_DRIVE && p.payload[1] == 0;
                }
                _ => {}
            }
        }
        assert_eq!(
            states,
            vec![
                GLV_ON,
                PRECHARGE,
                TS_ACTIVE,
                READY_TO_DRIVE,
                DRIVER_CHANGE,
                PRECHARGE,
                TS_ACTIVE,
                READY_TO_DRIVE,
                TS_OFF
            ]
        );
        assert!(!sdc_open_while_driving);
        assert!(regen, "braking regenerates");
        assert!(car.peak_power <= 80.0 && car.peak_power > 60.0, "peak power {} kW", car.peak_power);
        assert!(max_v < 600.0 && max_v > 500.0, "pack voltage {max_v} V");
        assert!(car.cell_t < 60.0 && car.cell_t > 32.0, "cell temperature {} C", car.cell_t);
        assert!(car.soc > 0.3 && car.soc < 0.85, "state of charge {}", car.soc);
        assert!(car.min_cell > 3.0, "lowest cell {} V", car.min_cell);
        // Warm, and under the mission file's warning limits (70 and 110 C).
        assert!(car.peak_inv > 40.0 && car.peak_inv < 70.0, "inverter {} C", car.peak_inv);
        assert!(car.peak_motor > 55.0 && car.peak_motor < 110.0, "motor {} C", car.peak_motor);
        // Blue Max, 666 m: about half a minute a lap.
        assert!((28.0..45.0).contains(&car.best_lap), "best lap {} s", car.best_lap);
    }
}
