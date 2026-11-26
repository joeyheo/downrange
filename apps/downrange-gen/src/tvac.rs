//! A thermal vacuum test of a small satellite: pump the chamber down, then take the unit hot,
//! hold it there, take it cold, hold it there, bring it back and let the air in.
//!
//! Pressure follows a roughing pump to about 5 Pa, then a turbo pump to about 1e-4 Pa, with a
//! burst of outgassing when the unit first gets hot. The shroud is driven to each plateau and
//! the unit's thermocouples lag behind it, the ones deep inside more than the ones outside.
//! Real cycles take hours per plateau. This one is shortened to 38 minutes of vehicle time
//! for one whole cycle, and the template plays it 10 times faster than real time.
//!
//! Packets match `missions/demo-tvac.toml`:
//!   1 chamber 1 Hz  pressure, shroud and platen temperature, pump state, phase
//!   2 dut     1 Hz  four thermocouples on the unit, its heater power and supply current

use crate::Packet;
use downrange_flight::rng::Rng;

pub const DEMO_TVAC_MISSION_TOML: &str = include_str!("../../../missions/demo-tvac.toml");

/// (phase number, start s, shroud target degC). Phases: 0 ambient, 1 pump down, 2 ramp hot,
/// 3 hot dwell, 4 ramp cold, 5 cold dwell, 6 return, 7 vent.
pub const PROFILE: [(u8, f64, f64); 8] = [
    (0, 0.0, 22.0),
    (1, 60.0, 22.0),
    (2, 600.0, 70.0),
    (3, 1020.0, 70.0),
    (4, 1320.0, -35.0),
    (5, 1740.0, -35.0),
    (6, 2040.0, 22.0),
    (7, 2220.0, 22.0),
];
pub const PERIOD_S: f64 = 2280.0;

fn phase_at(t: f64) -> (u8, f64, f64) {
    let k = PROFILE.iter().rposition(|p| p.1 <= t).unwrap_or(0);
    PROFILE[k]
}

pub struct Tvac {
    noise: Rng,
    tick: u64,
    p_pa: f64,
    shroud: f64,
    platen: f64,
    tc: [f64; 4],
    outgas: f64,
    queue: std::collections::VecDeque<Packet>,
}

impl Tvac {
    pub fn new(seed: u64) -> Self {
        Tvac {
            noise: Rng::new(seed ^ 0x7FAC),
            tick: 0,
            p_pa: 101_325.0,
            shroud: 22.0,
            platen: 22.0,
            tc: [22.0; 4],
            outgas: 0.0,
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
            let t = (self.tick as f64) % PERIOD_S;
            let t_us = self.tick * 1_000_000;
            let (phase, _, target) = phase_at(t);
            // Pumps: roughing from 60 s, turbo once below 10 Pa, off when venting.
            let (rough, turbo) = match phase {
                0 | 7 => (false, false),
                _ => (true, self.p_pa < 10.0),
            };
            let floor = if turbo {
                8e-5
            } else if rough {
                4.0
            } else {
                101_325.0
            };
            let tau = if turbo {
                25.0
            } else if rough {
                30.0
            } else {
                6.0
            };
            // Gas comes off the unit when it first warms up, then less and less.
            if phase == 2 {
                self.outgas = (self.outgas + 4e-5 * dt).min(2e-3);
            } else {
                self.outgas *= 0.985;
            }
            let ln = self.p_pa.ln() + ((floor + self.outgas).ln() - self.p_pa.ln()) * (dt / tau);
            self.p_pa = ln.exp().clamp(1e-6, 101_325.0);
            if phase == 7 {
                self.p_pa = (self.p_pa * 1.8).min(101_325.0);
            }
            // The shroud moves toward the plateau at most 0.5 degC/s; the rest lag behind it.
            // In vacuum they follow the shroud by radiation, slowly; at ambient, by air, quickly.
            self.shroud += (target - self.shroud).clamp(-0.5 * dt, 0.5 * dt);
            let couple = if self.p_pa > 100.0 { 50.0 } else { 90.0 };
            self.platen += (self.shroud - self.platen) * dt / couple;
            let lags = [couple * 0.6, couple * 0.9, couple * 1.4, couple * 2.0];
            let heater = if phase == 5 && self.tc[3] < -18.0 { 3.5 } else { 0.0 };
            let own = [1.5, 2.5, 4.0, 6.0];
            for (k, tc) in self.tc.iter_mut().enumerate() {
                let toward = self.platen + own[k] + heater * (k as f64 + 1.0);
                *tc += (toward - *tc) * dt / lags[k];
            }
            let mut p = Vec::with_capacity(15);
            let noisy_p = self.p_pa * (1.0 + 0.02 * self.noise.normal());
            for v in [noisy_p, self.shroud + 0.1 * self.noise.normal(), self.platen + 0.1 * self.noise.normal()] {
                p.extend_from_slice(&(v as f32).to_le_bytes());
            }
            p.push(rough as u8 | (turbo as u8) << 1);
            p.push(phase);
            self.queue.push_back(Packet {
                t_us,
                packet_id: 1,
                payload: p,
            });

            let mut p = Vec::with_capacity(24);
            let current = 0.31 + 0.02 * (self.tc[0] / 60.0) + 0.002 * self.noise.normal();
            for v in [self.tc[0], self.tc[1], self.tc[2], self.tc[3]] {
                p.extend_from_slice(&((v + 0.15 * self.noise.normal()) as f32).to_le_bytes());
            }
            p.extend_from_slice(&(heater as f32).to_le_bytes());
            p.extend_from_slice(&(current as f32).to_le_bytes());
            self.queue.push_back(Packet {
                t_us,
                packet_id: 2,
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
    fn a_cycle_pumps_down_reaches_both_plateaus_and_vents() {
        let m = Mission::from_toml(DEMO_TVAC_MISSION_TOML).unwrap();
        assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        let mut s = Tvac::new(3);
        let (mut p_min, mut hot, mut cold, mut p_end) = (f32::MAX, f32::MIN, f32::MAX, 0.0f32);
        for _ in 0..(PERIOD_S as usize * 2 - 2) {
            let p = s.next_packet();
            assert_eq!(Some(p.payload.len()), m.payload_len(p.packet_id), "packet {}", p.packet_id);
            let f = |i: usize| f32::from_le_bytes(p.payload[i * 4..i * 4 + 4].try_into().unwrap());
            if p.packet_id == 1 {
                p_min = p_min.min(f(0));
                p_end = f(0);
            } else {
                hot = hot.max(f(3));
                cold = cold.min(f(3));
            }
        }
        assert!(p_min < 1e-3, "high vacuum: {p_min}");
        assert!(p_end > 9e4, "vented at the end: {p_end}");
        assert!(hot > 60.0, "the inside got hot: {hot}");
        assert!(cold < -15.0, "and cold: {cold}");
    }
}
