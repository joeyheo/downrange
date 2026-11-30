//! Demo telemetry source: a simulated rocket flight encoded as VTP frames.
//! Deterministic for a given seed. Flights repeat with increasing vehicle time.

use downrange_core::wire;
use downrange_flight::atmo::density;
use downrange_flight::rng::Rng;
use downrange_flight::sim::{Fault, SensorSuite, Sensors, Sim, TruthPhase, Vehicle, TRUTH_DT};

/// The mission schema that matches the frames this generator emits.
pub mod baja;
pub mod balloon;
pub mod cansat;
pub mod drone;
pub mod fsae;
pub mod fsae_ev;
pub mod looprig;
pub mod orbit;
pub mod pass;
pub mod realflight;
pub mod solar;
pub mod stand;
pub mod track;
pub mod tvac;

/// Every scenario `downrange-gen --scenario` knows, and how much faster than real time a
/// workspace built on it plays by default. Long tests and passes are sped up so there is
/// something to watch; flights and firings run in real time.
pub const SCENARIOS: &[(&str, f64)] = &[
    ("rocket", 1.0),
    ("flight", 1.0),
    ("orbit", 60.0),
    ("stand", 1.0),
    ("loop", 1.0),
    ("pass", 10.0),
    ("tvac", 10.0),
    ("balloon", 10.0),
    ("drone", 1.0),
    ("fsae", 1.0),
    ("fsae-ev", 1.0),
    ("baja", 4.0),
    ("solar", 60.0),
    ("cansat", 1.0),
];

/// One running scenario, by name. `downrange-gen --scenario` and the console in a browser tab
/// both pick their simulator through this.
pub enum Scenario {
    Rocket(Box<DemoRocket>),
    Flight(Box<realflight::RealFlight>),
    Orbit(Box<orbit::OrbitSat>),
    Stand(Box<stand::TestStand>),
    Loop(Box<looprig::LoopRig>),
    Pass(Box<pass::Pass>),
    Tvac(Box<tvac::Tvac>),
    Balloon(Box<balloon::Balloon>),
    Drone(Box<drone::Drone>),
    Fsae(Box<fsae::Fsae>),
    FsaeEv(Box<fsae_ev::FsaeEv>),
    Baja(Box<baja::Baja>),
    Solar(Box<solar::Solar>),
    Cansat(Box<cansat::Cansat>),
}

impl Scenario {
    /// None for a name not in `SCENARIOS`.
    pub fn new(name: &str, seed: u64) -> Option<Scenario> {
        Some(match name {
            "rocket" => Scenario::Rocket(Box::new(DemoRocket::new(seed, None))),
            "flight" => Scenario::Flight(Box::default()),
            "orbit" => Scenario::Orbit(Box::new(orbit::OrbitSat::new(seed))),
            "stand" => Scenario::Stand(Box::new(stand::TestStand::new(seed))),
            "loop" => Scenario::Loop(Box::new(looprig::LoopRig::new(seed, None))),
            "pass" => Scenario::Pass(Box::new(pass::Pass::new(seed))),
            "tvac" => Scenario::Tvac(Box::new(tvac::Tvac::new(seed))),
            "balloon" => Scenario::Balloon(Box::new(balloon::Balloon::new(seed))),
            "drone" => Scenario::Drone(Box::new(drone::Drone::new(seed))),
            "fsae" => Scenario::Fsae(Box::new(fsae::Fsae::new(seed))),
            "fsae-ev" => Scenario::FsaeEv(Box::new(fsae_ev::FsaeEv::new(seed))),
            "baja" => Scenario::Baja(Box::new(baja::Baja::new(seed))),
            "solar" => Scenario::Solar(Box::new(solar::Solar::new(seed))),
            "cansat" => Scenario::Cansat(Box::new(cansat::Cansat::new(seed))),
            _ => return None,
        })
    }

    /// How much faster than real time a workspace on this scenario plays by default.
    pub fn default_speed(name: &str) -> f64 {
        SCENARIOS.iter().find(|s| s.0 == name).map_or(1.0, |s| s.1)
    }

    pub fn next_packet(&mut self) -> Packet {
        match self {
            Scenario::Rocket(s) => s.next_packet(),
            Scenario::Flight(s) => s.next_packet(),
            Scenario::Orbit(s) => s.next_packet(),
            Scenario::Stand(s) => s.next_packet(),
            Scenario::Loop(s) => s.next_packet(),
            Scenario::Pass(s) => s.next_packet(),
            Scenario::Tvac(s) => s.next_packet(),
            Scenario::Balloon(s) => s.next_packet(),
            Scenario::Drone(s) => s.next_packet(),
            Scenario::Fsae(s) => s.next_packet(),
            Scenario::FsaeEv(s) => s.next_packet(),
            Scenario::Baja(s) => s.next_packet(),
            Scenario::Solar(s) => s.next_packet(),
            Scenario::Cansat(s) => s.next_packet(),
        }
    }

    /// The mission file a scenario's packets match, for the ones added with the competition
    /// templates. The older scenarios name theirs in `downrange-gen --print-mission`.
    pub fn mission(name: &str) -> Option<&'static str> {
        Some(match name {
            "fsae" => fsae::DEMO_FSAE_MISSION_TOML,
            "fsae-ev" => fsae_ev::DEMO_FSAE_EV_MISSION_TOML,
            "baja" => baja::DEMO_BAJA_MISSION_TOML,
            "solar" => solar::DEMO_SOLAR_MISSION_TOML,
            "cansat" => cansat::DEMO_CANSAT_MISSION_TOML,
            _ => return None,
        })
    }
}

pub const DEMO_MISSION_TOML: &str = include_str!("../../../missions/demo-rocket.toml");

pub struct Packet {
    pub t_us: u64,
    pub packet_id: u8,
    pub payload: Vec<u8>,
}

pub struct DemoRocket {
    seed: u64,
    fault: Option<Fault>,
    sim: Sim,
    sensors: SensorSuite,
    noise: Rng,
    /// Vehicle time at the start of the current flight, microseconds.
    epoch_us: u64,
    tick: u64,
    landed_ticks: u64,
    east_m: f64,
    pub flights_started: u64,
    queue: std::collections::VecDeque<Packet>,
}

const PAD_S: f64 = 5.0;
const AFTER_LANDING_S: f64 = 5.0;
const SITE_LAT: f64 = 42.2930;
const SITE_LON: f64 = -71.2640;

impl DemoRocket {
    pub fn new(seed: u64, fault: Option<Fault>) -> Self {
        DemoRocket {
            seed,
            fault,
            sim: Sim::new(Vehicle::default(), PAD_S),
            sensors: SensorSuite::new(Sensors::default(), fault, seed),
            noise: Rng::new(seed ^ 0x5EED),
            epoch_us: 0,
            tick: 0,
            landed_ticks: 0,
            east_m: 0.0,
            flights_started: 1,
            queue: Default::default(),
        }
    }

    fn restart(&mut self) {
        self.epoch_us += (self.tick as f64 * TRUTH_DT * 1e6) as u64;
        self.seed += 1;
        self.flights_started += 1;
        self.sim = Sim::new(Vehicle::default(), PAD_S);
        self.sensors = SensorSuite::new(Sensors::default(), self.fault, self.seed);
        self.tick = 0;
        self.landed_ticks = 0;
        self.east_m = 0.0;
    }

    /// Next packet in vehicle-time order.
    pub fn next_packet(&mut self) -> Packet {
        loop {
            if let Some(p) = self.queue.pop_front() {
                return p;
            }
            if self.landed_ticks as f64 * TRUTH_DT >= AFTER_LANDING_S {
                self.restart();
            }
            let truth = self.sim.step();
            self.tick += 1;
            if truth.phase == TruthPhase::Landed {
                self.landed_ticks += 1;
            }
            if truth.phase == TruthPhase::Descent {
                self.east_m += 3.0 * TRUTH_DT; // 3 m/s wind drift under the parachute
            }
            let s = self.sensors.sample(&truth);
            let t_us = self.epoch_us + (self.tick as f64 * TRUTH_DT * 1e6).round() as u64;
            let i16s = |v: f64, scale: f64| ((v / scale).round().clamp(i16::MIN as f64, i16::MAX as f64) as i16).to_le_bytes();
            if let Some(az) = s.accel {
                let mut p = Vec::with_capacity(12);
                for v in [0.05 * self.noise.normal(), 0.05 * self.noise.normal(), az] {
                    p.extend_from_slice(&i16s(v, 0.01));
                }
                for _ in 0..3 {
                    p.extend_from_slice(&i16s(0.004 * self.noise.normal(), 0.001));
                }
                self.queue.push_back(Packet {
                    t_us,
                    packet_id: 1,
                    payload: p,
                });
            }
            if let Some(alt) = s.baro {
                let temp_k = 288.15 - 0.0065 * truth.h;
                let pressure = density(truth.h) * 287.052_87 * temp_k;
                let mut p = Vec::with_capacity(10);
                p.extend_from_slice(&(alt as f32).to_le_bytes());
                p.extend_from_slice(&(pressure.round() as u32).to_le_bytes());
                p.extend_from_slice(&i16s(temp_k - 273.15, 0.01));
                self.queue.push_back(Packet {
                    t_us,
                    packet_id: 2,
                    payload: p,
                });
            }
            if self.tick.is_multiple_of(100) {
                let lat = SITE_LAT + 0.3 * self.noise.normal() / 111_320.0;
                let lon = SITE_LON + (self.east_m + 0.3 * self.noise.normal()) / (111_320.0 * SITE_LAT.to_radians().cos());
                let mut p = Vec::with_capacity(16);
                p.extend_from_slice(&((lat * 1e7).round() as i32).to_le_bytes());
                p.extend_from_slice(&((lon * 1e7).round() as i32).to_le_bytes());
                p.extend_from_slice(&(((truth.h + 1.5 * self.noise.normal()) * 1000.0).round() as i32).to_le_bytes());
                p.extend_from_slice(&i16s(truth.v + 0.2 * self.noise.normal(), 0.01));
                p.push(11);
                p.push(3);
                self.queue.push_back(Packet {
                    t_us,
                    packet_id: 3,
                    payload: p,
                });

                let t_s = self.tick as f64 * TRUTH_DT;
                let battery = 8.2 - 0.0005 * t_s + 0.005 * self.noise.normal();
                let rssi = -55.0 - 20.0 * (1.0 + truth.h / 100.0).log10() + self.noise.normal();
                let mut p = Vec::with_capacity(5);
                p.extend_from_slice(&((battery * 1000.0).round() as u16).to_le_bytes());
                p.push(truth.phase as u8);
                p.push(rssi.round().clamp(-128.0, 127.0) as i8 as u8);
                p.push((22.0 + 3.0 * self.noise.normal()).clamp(0.0, 100.0) as u8);
                self.queue.push_back(Packet {
                    t_us,
                    packet_id: 4,
                    payload: p,
                });
            }
        }
    }
}

/// Link impairments applied between the generator and the socket.
#[derive(Debug, Clone, Copy, Default)]
pub struct Impair {
    /// Probability a frame is never sent. Its sequence number is still consumed.
    pub loss: f64,
    /// Probability one random bit of a frame is flipped.
    pub corrupt: f64,
    /// Probability a frame is swapped with the one after it.
    pub reorder: f64,
    /// Probability a frame is sent twice.
    pub duplicate: f64,
}

/// Turns packets into wire frames, applying impairments. Deterministic for a given seed.
pub struct Framer {
    pub impair: Impair,
    rng: Rng,
    seq: u32,
    held: Option<Vec<u8>>,
    pub sent: u64,
    pub dropped: u64,
    pub corrupted: u64,
    pub reordered: u64,
    pub duplicated: u64,
}

impl Framer {
    pub fn new(impair: Impair, seed: u64) -> Self {
        Framer {
            impair,
            rng: Rng::new(seed ^ 0xF00D),
            seq: 0,
            held: None,
            sent: 0,
            dropped: 0,
            corrupted: 0,
            reordered: 0,
            duplicated: 0,
        }
    }

    /// Encode one packet and hand zero or more datagrams to `send`.
    pub fn push(&mut self, p: &Packet, mut send: impl FnMut(&[u8])) {
        let mut frame = Vec::with_capacity(wire::HEADER_LEN + p.payload.len() + wire::TRAILER_LEN);
        wire::encode(p.packet_id, self.seq, p.t_us, &p.payload, &mut frame);
        self.seq = self.seq.wrapping_add(1);
        if self.rng.uniform() < self.impair.loss {
            self.dropped += 1;
            return;
        }
        if self.rng.uniform() < self.impair.corrupt {
            let bit = (self.rng.next_u64() % (frame.len() as u64 * 8)) as usize;
            frame[bit / 8] ^= 1 << (bit % 8);
            self.corrupted += 1;
        }
        let dup = self.rng.uniform() < self.impair.duplicate;
        if let Some(prev) = self.held.take() {
            send(&frame);
            send(&prev);
            self.sent += 2;
        } else if self.rng.uniform() < self.impair.reorder {
            self.held = Some(frame.clone());
            self.reordered += 1;
        } else {
            send(&frame);
            self.sent += 1;
        }
        if dup {
            send(&frame);
            self.sent += 1;
            self.duplicated += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use downrange_core::schema::Mission;

    #[test]
    fn every_generated_frame_decodes_under_the_demo_mission() {
        let mission = Mission::from_toml(DEMO_MISSION_TOML).unwrap();
        let mut rocket = DemoRocket::new(1, None);
        let mut framer = Framer::new(Impair::default(), 1);
        let mut per_id = [0u32; 5];
        let mut last_t = 0;
        for _ in 0..20_000 {
            let p = rocket.next_packet();
            assert!(p.t_us >= last_t, "vehicle time went backwards");
            last_t = p.t_us;
            framer.push(&p, |bytes| {
                let (h, payload) = wire::parse(bytes).unwrap();
                mission.decode(&h, payload, |_, v| assert!(v.is_finite())).unwrap();
                per_id[h.packet_id as usize] += 1;
            });
        }
        // 100 : 50 : 10 : 10 packet rates.
        assert!(
            per_id[1] > 11_000 && per_id[2] > 5_500 && per_id[3] > 1_100 && per_id[4] > 1_100,
            "{per_id:?}"
        );
    }

    #[test]
    fn same_seed_same_bytes() {
        let run = || {
            let mut r = DemoRocket::new(9, None);
            let mut f = Framer::new(
                Impair {
                    loss: 0.05,
                    corrupt: 0.05,
                    reorder: 0.05,
                    duplicate: 0.05,
                },
                9,
            );
            let mut out = Vec::new();
            for _ in 0..3000 {
                f.push(&r.next_packet(), |b| out.extend_from_slice(b));
            }
            out
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn vehicle_time_keeps_increasing_across_flights() {
        let mut r = DemoRocket::new(1, None);
        let mut last = 0;
        while r.flights_started < 3 {
            let p = r.next_packet();
            assert!(p.t_us >= last);
            last = p.t_us;
        }
        assert!(last > 100_000_000, "two flights should take more than 100 s of vehicle time");
    }
}
