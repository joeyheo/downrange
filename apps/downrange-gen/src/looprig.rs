//! A simulated laboratory circulation loop: a tank, an electrically driven pump, a throttle
//! valve, a flow meter and a differential pressure sensor. Water, low pressure, nothing hazardous.
//! It exists so model-based monitoring has something with known physics to watch.
//!
//! The model (the same one `systems/demo-loop.system.toml` checks against):
//!
//!   flow          Q  = k_q * n              pump affinity law: flow follows speed
//!   pressure      dp = r * Q^2              turbulent loss around the loop
//!   motor current I  = i0 + k_i * n^3       shaft power follows speed cubed
//!
//! with n the pump speed in rpm, k_q = 0.01 L/min per rpm, r = 0.2 kPa per (L/min)^2,
//! i0 = 0.4 A, k_i = 1.1e-10 A per rpm^3. Speed follows its setpoint with a 1.5 s lag and flow
//! follows speed with a further 0.8 s lag, so the static model is only valid once speed is steady.
//!
//! Speed setpoint over a 120 s cycle: 0 rpm, 1200 from 10 s, 2400 from 40 s, 1800 from 70 s,
//! 0 from 100 s.
//!
//! Faults, all starting at a chosen time:
//!   flow-bias=<L/min>      the flow meter reads high by this much
//!   flow-drift=<L/min/s>   the flow meter's error grows at this rate
//!   flow-frozen            the flow meter repeats its last value
//!   flow-missing           the flow meter stops sending
//!   dp-bias=<kPa>          the pressure sensor reads high
//!   pump-degrade=<factor>  the pump really delivers this fraction of its flow (a physical change)
//!
//! Packets match `missions/demo-loop.toml`:
//!   1 loop  50 Hz  pump_speed, dp, motor_current, tank_level, fluid_temp (f32), state (u8)
//!   2 flow  50 Hz  q (f32)

use crate::Packet;
use downrange_flight::rng::Rng;

pub const DEMO_LOOP_MISSION_TOML: &str = include_str!("../../../missions/demo-loop.toml");
pub const DEMO_LOOP_SYSTEM_TOML: &str = include_str!("../../../systems/demo-loop.system.toml");

pub const K_Q: f64 = 0.01;
pub const R_LOOP: f64 = 0.2;
pub const I0: f64 = 0.4;
pub const K_I: f64 = 1.1e-10;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LoopFaultKind {
    FlowBias(f64),
    FlowDrift(f64),
    FlowFrozen,
    FlowMissing,
    DpBias(f64),
    PumpDegrade(f64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoopFault {
    pub kind: LoopFaultKind,
    pub start_s: f64,
}

impl LoopFault {
    /// "flow-bias=2.0@60", "flow-frozen@45".
    pub fn parse(text: &str) -> Result<LoopFault, String> {
        let usage = "a loop fault looks like flow-bias=2.0@60 or flow-frozen@45";
        let (what, at) = text.split_once('@').ok_or(usage)?;
        let start_s: f64 = at.parse().map_err(|_| usage)?;
        let (name, value) = match what.split_once('=') {
            Some((n, v)) => (n, Some(v.parse::<f64>().map_err(|_| usage)?)),
            None => (what, None),
        };
        let need = |v: Option<f64>| v.filter(|x| x.is_finite()).ok_or(format!("{name} needs a number: {usage}"));
        let kind = match name {
            "flow-bias" => LoopFaultKind::FlowBias(need(value)?),
            "flow-drift" => LoopFaultKind::FlowDrift(need(value)?),
            "flow-frozen" => LoopFaultKind::FlowFrozen,
            "flow-missing" => LoopFaultKind::FlowMissing,
            "dp-bias" => LoopFaultKind::DpBias(need(value)?),
            "pump-degrade" => LoopFaultKind::PumpDegrade(need(value)?),
            _ => return Err(format!("unknown loop fault '{name}'. {usage}")),
        };
        if !start_s.is_finite() || start_s < 0.0 {
            return Err(usage.into());
        }
        Ok(LoopFault { kind, start_s })
    }
}

pub struct LoopRig {
    noise: Rng,
    fault: Option<LoopFault>,
    /// Vehicle time in units of 0.02 s.
    tick: u64,
    speed: f64,
    flow: f64,
    temp: f64,
    last_flow_reading: f64,
    queue: std::collections::VecDeque<Packet>,
}

/// Speed setpoint in rpm at `t` seconds into the 120 s cycle.
pub fn setpoint(t: f64) -> f64 {
    match t % 120.0 {
        t if t < 10.0 => 0.0,
        t if t < 40.0 => 1200.0,
        t if t < 70.0 => 2400.0,
        t if t < 100.0 => 1800.0,
        _ => 0.0,
    }
}

impl LoopRig {
    pub fn new(seed: u64, fault: Option<LoopFault>) -> Self {
        LoopRig {
            noise: Rng::new(seed ^ 0x100F),
            fault,
            tick: 0,
            speed: 0.0,
            flow: 0.0,
            temp: 21.0,
            last_flow_reading: 0.0,
            queue: std::collections::VecDeque::new(),
        }
    }

    pub fn next_packet(&mut self) -> Packet {
        loop {
            if let Some(p) = self.queue.pop_front() {
                return p;
            }
            self.tick += 1;
            let dt = 0.02;
            let t = self.tick as f64 * dt;
            let t_us = self.tick * 20_000;
            let active = self.fault.filter(|f| t >= f.start_s);
            let since = active.map_or(0.0, |f| t - f.start_s);

            self.speed += (setpoint(t) - self.speed) * (dt / 1.5);
            let gain = match active.map(|f| f.kind) {
                Some(LoopFaultKind::PumpDegrade(k)) => k,
                _ => 1.0,
            };
            self.flow += (K_Q * gain * self.speed - self.flow) * (dt / 0.8);
            // True physics: the loss around the loop follows the flow that is really there.
            let dp = R_LOOP * self.flow * self.flow;
            let current = I0 + K_I * self.speed.powi(3);
            let hydraulic_w = dp * self.flow / 60.0;
            self.temp += (0.002 * hydraulic_w - 0.004 * (self.temp - 21.0)) * dt;

            let mut dp_read = dp + 0.4 * self.noise.normal();
            if let Some(LoopFaultKind::DpBias(b)) = active.map(|f| f.kind) {
                dp_read += b;
            }
            let mut p = Vec::with_capacity(21);
            for v in [
                self.speed + 2.0 * self.noise.normal(),
                dp_read,
                current + 0.01 * self.noise.normal(),
                60.0 + 0.05 * self.noise.normal(),
                self.temp + 0.02 * self.noise.normal(),
            ] {
                p.extend_from_slice(&(v as f32).to_le_bytes());
            }
            p.push((setpoint(t) > 0.0) as u8);
            self.queue.push_back(Packet {
                t_us,
                packet_id: 1,
                payload: p,
            });

            let mut reading = self.flow + 0.15 * self.noise.normal();
            let mut send = true;
            match active.map(|f| f.kind) {
                Some(LoopFaultKind::FlowBias(b)) => reading += b,
                Some(LoopFaultKind::FlowDrift(rate)) => reading += rate * since,
                Some(LoopFaultKind::FlowFrozen) => reading = self.last_flow_reading,
                Some(LoopFaultKind::FlowMissing) => send = false,
                _ => {}
            }
            self.last_flow_reading = reading;
            if send {
                self.queue.push_back(Packet {
                    t_us,
                    packet_id: 2,
                    payload: (reading as f32).to_le_bytes().to_vec(),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use downrange_core::schema::Mission;

    fn run(fault: Option<LoopFault>, seconds: f64) -> Vec<(f64, f64, f64)> {
        // (t, speed, flow) from the decoded packets.
        let mut rig = LoopRig::new(4, fault);
        let (mut out, mut speed) = (Vec::new(), 0.0);
        loop {
            let p = rig.next_packet();
            let t = p.t_us as f64 * 1e-6;
            if t > seconds {
                return out;
            }
            let f = |i: usize| f32::from_le_bytes(p.payload[i * 4..i * 4 + 4].try_into().unwrap()) as f64;
            if p.packet_id == 1 {
                speed = f(0);
            } else {
                out.push((t, speed, f(0)));
            }
        }
    }

    #[test]
    fn packets_match_the_mission_and_the_loop_follows_its_model_when_steady() {
        let m = Mission::from_toml(DEMO_LOOP_MISSION_TOML).unwrap();
        assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        let mut rig = LoopRig::new(1, None);
        for _ in 0..500 {
            let p = rig.next_packet();
            assert_eq!(Some(p.payload.len()), m.payload_len(p.packet_id));
        }
        // 35 s: ten seconds stopped, then 25 s at 1200 rpm. Flow should be k_q * n = 12 L/min.
        let last = *run(None, 35.0).last().unwrap();
        assert!((last.1 - 1200.0).abs() < 10.0 && (last.2 - 12.0).abs() < 0.6, "{last:?}");
    }

    #[test]
    fn each_fault_does_what_it_says() {
        let at = |kind| Some(LoopFault { kind, start_s: 30.0 });
        let clean = run(None, 38.0).last().unwrap().2;
        assert!((run(at(LoopFaultKind::FlowBias(2.0)), 38.0).last().unwrap().2 - clean - 2.0).abs() < 0.7);
        assert!((run(at(LoopFaultKind::FlowDrift(0.5)), 38.0).last().unwrap().2 - clean - 4.0).abs() < 0.7);
        assert!((run(at(LoopFaultKind::PumpDegrade(0.5)), 38.0).last().unwrap().2 - clean * 0.5).abs() < 0.7);
        let frozen = run(at(LoopFaultKind::FlowFrozen), 38.0);
        let tail: Vec<f64> = frozen.iter().filter(|s| s.0 > 30.5).map(|s| s.2).collect();
        assert!(
            tail.len() > 300 && tail.windows(2).all(|w| w[0] == w[1]),
            "a frozen sensor repeats itself exactly"
        );
        let missing = run(at(LoopFaultKind::FlowMissing), 38.0);
        assert!(missing.last().unwrap().0 < 30.05, "no flow packets after the fault starts");
        for bad in ["", "flow-bias", "flow-bias=x@1", "flow-bias=1", "warp=1@2", "flow-frozen@-1"] {
            assert!(LoopFault::parse(bad).is_err(), "{bad}");
        }
        assert_eq!(
            LoopFault::parse("pump-degrade=0.8@45").unwrap(),
            LoopFault {
                kind: LoopFaultKind::PumpDegrade(0.8),
                start_s: 45.0
            }
        );
    }
}
