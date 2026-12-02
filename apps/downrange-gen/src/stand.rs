//! A simulated engine test stand, for the schematic (P&ID) view: tanks, valves, pressures, a
//! chamber. It runs one hot-fire sequence every 60 s of vehicle time:
//!
//!    0 s  safe      everything closed
//!   10 s  press     pressurant valve opens, tank pressures rise
//!   20 s  chill     LOX main valve cracks open, line temperature falls
//!   25 s  fire      igniter, both main valves open, chamber pressure and thrust
//!   40 s  shutdown  main valves close
//!   42 s  purge     purge valve open, then vent
//!   55 s  safe
//!
//! The numbers are shaped to look like a small pressure-fed engine. They come from no engine
//! model and should not be used for anything but exercising displays.
//!
//! Every hot-fire after the first has one thing go wrong, in turn, so a new user sees the
//! limits in `missions/demo-stand.toml` trip and come back. A training run, not a fault model:
//!
//!   1st, 5th, ...  nominal. The LOX level ends below its warn line, as it does every run.
//!   2nd, 6th, ...  hard start: chamber pressure overshoots for under a second at ignition,
//!                  past warn and alarm, then settles.
//!   3rd, 7th, ...  hot nozzle: the nozzle runs about 100 degC hotter and ends past warn.
//!   4th, 8th, ...  regulator creep: tank pressures settle high, past warn, until the vent.
//!
//! Packets match `missions/demo-stand.toml`:
//!   1 prop   20 Hz  tank pressures and levels, chamber pressure, thrust, valve and state bits
//!   2 temps   5 Hz  nozzle and LOX line temperatures

use crate::Packet;
use downrange_flight::rng::Rng;

pub const DEMO_STAND_MISSION_TOML: &str = include_str!("../../../missions/demo-stand.toml");

pub struct TestStand {
    noise: Rng,
    /// Vehicle time in units of 0.05 s.
    tick: u64,
    tank_kpa: f64,
    lox_pct: f64,
    fuel_pct: f64,
    chamber_kpa: f64,
    nozzle_c: f64,
    line_c: f64,
    queue: std::collections::VecDeque<Packet>,
}

/// What goes wrong in a hot-fire, by its number from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Training {
    Nominal,
    HardStart,
    HotNozzle,
    RegulatorCreep,
}

pub fn training(cycle: u64) -> Training {
    match cycle % 4 {
        0 => Training::Nominal,
        1 => Training::HardStart,
        2 => Training::HotNozzle,
        _ => Training::RegulatorCreep,
    }
}

/// Sequence step at `t` seconds into the 60 s cycle: (state number, press, lox mv, fuel mv, purge, vent, igniter).
pub fn step(t: f64) -> (u8, bool, bool, bool, bool, bool, bool) {
    match t {
        t if t < 10.0 => (0, false, false, false, false, false, false),
        t if t < 20.0 => (1, true, false, false, false, false, false),
        t if t < 25.0 => (2, true, true, false, false, false, false),
        t if t < 40.0 => (3, true, true, true, false, false, t < 26.0),
        t if t < 42.0 => (4, false, false, false, false, false, false),
        t if t < 50.0 => (5, false, false, false, true, false, false),
        t if t < 55.0 => (5, false, false, false, false, true, false),
        _ => (0, false, false, false, false, false, false),
    }
}

impl TestStand {
    pub fn new(seed: u64) -> Self {
        TestStand {
            noise: Rng::new(seed ^ 0x57A2D),
            tick: 0,
            tank_kpa: 101.0,
            lox_pct: 100.0,
            fuel_pct: 100.0,
            chamber_kpa: 101.0,
            nozzle_c: 20.0,
            line_c: 20.0,
            queue: std::collections::VecDeque::new(),
        }
    }

    pub fn next_packet(&mut self) -> Packet {
        loop {
            if let Some(p) = self.queue.pop_front() {
                return p;
            }
            self.tick += 1;
            let dt = 0.05;
            let t = (self.tick as f64 * dt) % 60.0;
            let t_us = self.tick * 50_000;
            let what = training((self.tick as f64 * dt / 60.0).floor() as u64);
            let (state, press, lox_mv, fuel_mv, purge, vent, igniter) = step(t);
            if t < dt {
                // New cycle: the tanks were refilled.
                self.lox_pct = 100.0;
                self.fuel_pct = 100.0;
            }
            // First-order approaches to where each quantity is heading.
            let toward = |x: &mut f64, target: f64, tau: f64| *x += (target - *x) * (dt / tau).min(1.0);
            let tank_target = if press {
                if what == Training::RegulatorCreep {
                    2780.0
                } else {
                    2400.0
                }
            } else if vent {
                101.0
            } else {
                self.tank_kpa
            };
            toward(&mut self.tank_kpa, tank_target, if vent { 1.2 } else { 2.5 });
            let firing = lox_mv && fuel_mv;
            // A hard start overshoots for the first 0.8 s of the burn.
            let chamber_target = match (firing, what) {
                (true, Training::HardStart) if t < 25.8 => 1950.0,
                (true, _) => 1500.0,
                (false, _) => 101.0,
            };
            toward(&mut self.chamber_kpa, chamber_target, 0.25);
            if firing {
                self.lox_pct = (self.lox_pct - 5.2 * dt).max(0.0);
                self.fuel_pct = (self.fuel_pct - 4.6 * dt).max(0.0);
            } else if lox_mv {
                self.lox_pct = (self.lox_pct - 0.8 * dt).max(0.0);
            }
            let hot = if what == Training::HotNozzle { 880.0 } else { 780.0 };
            toward(&mut self.nozzle_c, if firing { hot } else { 20.0 }, if firing { 4.0 } else { 9.0 });
            toward(&mut self.line_c, if lox_mv { -178.0 } else { 20.0 }, if lox_mv { 2.0 } else { 25.0 });
            let thrust = ((self.chamber_kpa - 101.0).max(0.0) * 1.62) * (1.0 + 0.004 * self.noise.normal());

            let flags = (press as u8) | (lox_mv as u8) << 1 | (fuel_mv as u8) << 2 | (purge as u8) << 3 | (vent as u8) << 4 | (igniter as u8) << 5;
            let mut p = Vec::with_capacity(26);
            for v in [
                self.tank_kpa + 3.0 * self.noise.normal(),
                self.tank_kpa * 0.97 + 3.0 * self.noise.normal(),
                self.lox_pct,
                self.fuel_pct,
                self.chamber_kpa + 4.0 * self.noise.normal(),
                thrust,
            ] {
                p.extend_from_slice(&(v as f32).to_le_bytes());
            }
            p.push(flags);
            p.push(state);
            self.queue.push_back(Packet {
                t_us,
                packet_id: 1,
                payload: p,
            });
            if self.tick.is_multiple_of(4) {
                let mut p = Vec::with_capacity(4);
                p.extend_from_slice(&(((self.nozzle_c + 1.5 * self.noise.normal()) * 10.0).round() as i16).to_le_bytes());
                p.extend_from_slice(&(((self.line_c + 0.5 * self.noise.normal()) * 10.0).round() as i16).to_le_bytes());
                self.queue.push_back(Packet {
                    t_us,
                    packet_id: 2,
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
    fn packets_match_the_mission_and_the_sequence_fires_and_safes() {
        let m = Mission::from_toml(DEMO_STAND_MISSION_TOML).unwrap();
        assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        let mut s = TestStand::new(1);
        let (mut peak_chamber, mut min_lox, mut states) = (0.0f32, 100.0f32, std::collections::BTreeSet::new());
        for _ in 0..(60 * 24) {
            let p = s.next_packet();
            assert_eq!(Some(p.payload.len()), m.payload_len(p.packet_id), "packet {}", p.packet_id);
            if p.packet_id == 1 {
                let f = |i: usize| f32::from_le_bytes(p.payload[i * 4..i * 4 + 4].try_into().unwrap());
                peak_chamber = peak_chamber.max(f(4));
                min_lox = min_lox.min(f(2));
                states.insert(p.payload[25]);
            }
        }
        assert!(peak_chamber > 1300.0, "the engine fired: {peak_chamber}");
        assert!(min_lox < 40.0 && min_lox > 0.0, "propellant was used, not all of it: {min_lox}");
        assert_eq!(states.into_iter().collect::<Vec<_>>(), vec![0, 1, 2, 3, 4, 5]);
        // Same seed, same bytes.
        let (mut a, mut b) = (TestStand::new(9), TestStand::new(9));
        for _ in 0..500 {
            assert_eq!(a.next_packet().payload, b.next_packet().payload);
        }
    }

    #[test]
    fn each_training_run_trips_the_limit_it_is_meant_to() {
        let m = Mission::from_toml(DEMO_STAND_MISSION_TOML).unwrap();
        let limit = |name: &str| m.channels.iter().find(|c| c.name == name).and_then(|c| c.limit).unwrap();
        let (chamber, nozzle, tank) = (limit("prop.chamber_p"), limit("temps.nozzle"), limit("prop.lox_tank_p"));
        let mut s = TestStand::new(3);
        // Peaks per hot-fire: chamber pressure, nozzle temperature, LOX tank pressure.
        let mut peaks = [[0.0f64; 3]; 4];
        while s.tick < 4 * 1200 {
            let p = s.next_packet();
            let cycle = (s.tick / 1200).min(3) as usize;
            if p.packet_id == 1 {
                let f = |i: usize| f32::from_le_bytes(p.payload[i * 4..i * 4 + 4].try_into().unwrap()) as f64;
                peaks[cycle][0] = peaks[cycle][0].max(f(4));
                peaks[cycle][2] = peaks[cycle][2].max(f(0));
            } else {
                peaks[cycle][1] = peaks[cycle][1].max(i16::from_le_bytes([p.payload[0], p.payload[1]]) as f64 * 0.1);
            }
        }
        let (c_warn, c_alarm) = (chamber.warn_high.unwrap(), chamber.alarm_high.unwrap());
        let (n_warn, n_alarm) = (nozzle.warn_high.unwrap(), nozzle.alarm_high.unwrap());
        let (t_warn, t_alarm) = (tank.warn_high.unwrap(), tank.alarm_high.unwrap());
        // Nominal: nothing over its line.
        assert!(peaks[0][0] < c_warn && peaks[0][1] < n_warn && peaks[0][2] < t_warn, "{:?}", peaks[0]);
        // Hard start: chamber past alarm. Hot nozzle: past warn, short of alarm. Creep: tank the same.
        assert!(peaks[1][0] > c_alarm, "{:?}", peaks[1]);
        assert!(peaks[2][1] > n_warn && peaks[2][1] < n_alarm, "{:?}", peaks[2]);
        assert!(peaks[3][2] > t_warn && peaks[3][2] < t_alarm, "{:?}", peaks[3]);
    }
}
