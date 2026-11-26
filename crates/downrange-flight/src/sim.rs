//! Ground-truth simulator: a rocket that flies straight up and comes down under a parachute.
//!
//! Truth is integrated at 1 kHz with RK4. Sensors sample the truth and add noise.
//! Faults are added to the sensor output, never to the truth.

use crate::atmo::{density, gravity};
use crate::rng::Rng;

#[derive(Debug, Clone, Copy)]
pub struct Vehicle {
    pub dry_mass_kg: f64,
    pub prop_mass_kg: f64,
    /// Plateau thrust. Ramps up over 50 ms and tails off over the last 150 ms.
    pub thrust_n: f64,
    pub burn_s: f64,
    /// Drag coefficient times reference area, ascent configuration.
    pub cd_a_m2: f64,
    /// Drag coefficient times area with the parachute open.
    pub chute_cd_a_m2: f64,
    /// Launch site altitude above mean sea level.
    pub site_alt_m: f64,
}

impl Default for Vehicle {
    fn default() -> Self {
        Vehicle {
            dry_mass_kg: 2.2,
            prop_mass_kg: 0.3,
            thrust_n: 150.0,
            burn_s: 2.0,
            cd_a_m2: 0.0025,
            chute_cd_a_m2: 0.6,
            site_alt_m: 0.0,
        }
    }
}

impl Vehicle {
    /// Ballistic coefficient in coast: mass / (Cd * A), kg/m^2.
    pub fn beta_coast(&self) -> f64 {
        self.dry_mass_kg / self.cd_a_m2
    }

    fn thrust(&self, t_since_ignition: f64) -> f64 {
        let t = t_since_ignition;
        if t < 0.0 || t >= self.burn_s {
            0.0
        } else if t < 0.05 {
            self.thrust_n * t / 0.05
        } else if t > self.burn_s - 0.15 {
            self.thrust_n * (self.burn_s - t) / 0.15
        } else {
            self.thrust_n
        }
    }

    fn mass(&self, t_since_ignition: f64) -> f64 {
        let frac = (t_since_ignition / self.burn_s).clamp(0.0, 1.0);
        self.dry_mass_kg + self.prop_mass_kg * (1.0 - frac)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TruthPhase {
    Pad,
    Boost,
    Coast,
    Descent,
    Landed,
}

#[derive(Debug, Clone, Copy)]
pub struct Truth {
    /// Seconds since simulation start.
    pub t: f64,
    /// Altitude above the launch site, m.
    pub h: f64,
    /// Vertical velocity, m/s, up positive.
    pub v: f64,
    /// Specific force along the up axis, m/s^2. This is what an ideal
    /// accelerometer reads: +g at rest on the pad, about 0 in free fall.
    pub specific_force: f64,
    pub phase: TruthPhase,
}

pub const TRUTH_DT: f64 = 0.001;

pub struct Sim {
    pub vehicle: Vehicle,
    pub pad_s: f64,
    step: u64,
    h: f64,
    v: f64,
    chute: bool,
    lifted: bool,
    landed: bool,
    pub apogee_h: f64,
    pub apogee_t: f64,
}

impl Sim {
    pub fn new(vehicle: Vehicle, pad_s: f64) -> Self {
        Sim {
            vehicle,
            pad_s,
            step: 0,
            h: 0.0,
            v: 0.0,
            chute: false,
            lifted: false,
            landed: false,
            apogee_h: 0.0,
            apogee_t: 0.0,
        }
    }

    pub fn landed(&self) -> bool {
        self.landed
    }

    fn accel(&self, t: f64, h: f64, v: f64) -> (f64, f64) {
        let ti = t - self.pad_s;
        let m = self.vehicle.mass(ti);
        let cda = if self.chute { self.vehicle.chute_cd_a_m2 } else { self.vehicle.cd_a_m2 };
        let drag = 0.5 * density(h + self.vehicle.site_alt_m) * cda * v * v.abs();
        let f = (self.vehicle.thrust(ti) - drag) / m;
        (f, f - gravity(h + self.vehicle.site_alt_m))
    }

    /// Advance truth by 1 ms and return the new state.
    pub fn step(&mut self) -> Truth {
        let t = self.step as f64 * TRUTH_DT;
        let dt = TRUTH_DT;
        let g = gravity(self.h + self.vehicle.site_alt_m);
        if !self.lifted {
            let (f, a) = self.accel(t, 0.0, 0.0);
            if a > 0.0 {
                self.lifted = true;
            } else {
                self.step += 1;
                let _ = f;
                return Truth {
                    t: t + dt,
                    h: 0.0,
                    v: 0.0,
                    specific_force: g,
                    phase: TruthPhase::Pad,
                };
            }
        }
        if self.landed {
            self.step += 1;
            return Truth {
                t: t + dt,
                h: 0.0,
                v: 0.0,
                specific_force: g,
                phase: TruthPhase::Landed,
            };
        }
        // RK4 on (h, v).
        let (h0, v0) = (self.h, self.v);
        let k1 = self.accel(t, h0, v0).1;
        let k2 = self.accel(t + dt / 2.0, h0 + v0 * dt / 2.0, v0 + k1 * dt / 2.0).1;
        let k3 = self.accel(t + dt / 2.0, h0 + (v0 + k1 * dt / 2.0) * dt / 2.0, v0 + k2 * dt / 2.0).1;
        let k4 = self.accel(t + dt, h0 + (v0 + k2 * dt / 2.0) * dt, v0 + k3 * dt).1;
        self.h = h0 + dt * (v0 + dt * (k1 + k2 + k3) / 6.0);
        self.v = v0 + dt * (k1 + 2.0 * k2 + 2.0 * k3 + k4) / 6.0;
        self.step += 1;
        let t1 = t + dt;
        if self.h > self.apogee_h {
            self.apogee_h = self.h;
            self.apogee_t = t1;
        }
        if !self.chute && self.v < 0.0 {
            self.chute = true;
        }
        if self.h <= 0.0 && self.v < 0.0 {
            self.landed = true;
            self.h = 0.0;
            self.v = 0.0;
            return Truth {
                t: t1,
                h: 0.0,
                v: 0.0,
                specific_force: gravity(self.vehicle.site_alt_m),
                phase: TruthPhase::Landed,
            };
        }
        let (f, _) = self.accel(t1, self.h, self.v);
        let burning = t1 - self.pad_s < self.vehicle.burn_s;
        let phase = if burning {
            TruthPhase::Boost
        } else if self.chute {
            TruthPhase::Descent
        } else {
            TruthPhase::Coast
        };
        Truth {
            t: t1,
            h: self.h,
            v: self.v,
            specific_force: f,
            phase,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Sensors {
    pub accel_hz: u32,
    pub baro_hz: u32,
    /// 1-sigma white noise per accelerometer sample, m/s^2.
    pub accel_sigma: f64,
    /// 1-sigma white noise per barometric altitude sample, m.
    pub baro_sigma: f64,
}

impl Default for Sensors {
    fn default() -> Self {
        Sensors {
            accel_hz: 100,
            baro_hz: 50,
            accel_sigma: 0.15,
            baro_sigma: 0.8,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FaultKind {
    /// Constant offset added to the accelerometer, m/s^2.
    AccelBias(f64),
    /// Accelerometer output multiplied by this factor.
    AccelScale(f64),
    /// Constant offset added to barometric altitude, m.
    BaroBias(f64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fault {
    pub kind: FaultKind,
    /// Simulation time at which the fault starts. It stays on.
    pub start_s: f64,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Sample {
    pub accel: Option<f64>,
    pub baro: Option<f64>,
}

/// Samples truth at the sensor rates. Call once per truth step.
pub struct SensorSuite {
    pub cfg: Sensors,
    pub fault: Option<Fault>,
    rng: Rng,
    tick: u64,
    accel_every: u64,
    baro_every: u64,
}

impl SensorSuite {
    pub fn new(cfg: Sensors, fault: Option<Fault>, seed: u64) -> Self {
        let per_s = (1.0 / TRUTH_DT).round() as u64;
        assert!(cfg.accel_hz > 0 && cfg.baro_hz > 0);
        assert!(
            per_s.is_multiple_of(cfg.accel_hz as u64) && per_s.is_multiple_of(cfg.baro_hz as u64),
            "sensor rates must divide 1000 Hz"
        );
        SensorSuite {
            cfg,
            fault,
            rng: Rng::new(seed),
            tick: 0,
            accel_every: per_s / cfg.accel_hz as u64,
            baro_every: per_s / cfg.baro_hz as u64,
        }
    }

    pub fn sample(&mut self, truth: &Truth) -> Sample {
        self.tick += 1;
        let active = self.fault.filter(|f| truth.t >= f.start_s).map(|f| f.kind);
        let mut out = Sample::default();
        if self.tick.is_multiple_of(self.accel_every) {
            let mut a = truth.specific_force + self.cfg.accel_sigma * self.rng.normal();
            match active {
                Some(FaultKind::AccelBias(b)) => a += b,
                Some(FaultKind::AccelScale(k)) => a *= k,
                _ => {}
            }
            out.accel = Some(a);
        }
        if self.tick.is_multiple_of(self.baro_every) {
            let mut z = truth.h + self.cfg.baro_sigma * self.rng.normal();
            if let Some(FaultKind::BaroBias(b)) = active {
                z += b;
            }
            out.baro = Some(z);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atmo::G0;

    fn fly(v: Vehicle) -> (Sim, Vec<Truth>) {
        let mut sim = Sim::new(v, 2.0);
        let mut log = Vec::new();
        while !sim.landed() && log.len() < 600_000 {
            log.push(sim.step());
        }
        (sim, log)
    }

    #[test]
    fn nominal_flight_is_physically_sane() {
        let (sim, log) = fly(Vehicle::default());
        assert!(sim.landed());
        assert!(sim.apogee_h > 300.0 && sim.apogee_h < 900.0, "apogee {}", sim.apogee_h);
        let vmax = log.iter().map(|s| s.v).fold(0.0, f64::max);
        assert!(vmax > 60.0 && vmax < 200.0, "vmax {vmax}");
        // On the pad the accelerometer reads +1 g.
        assert!((log[100].specific_force - G0).abs() < 1e-9);
        // Descent rate under the parachute settles near the analytic terminal velocity.
        let v = Vehicle::default();
        let vt = (2.0 * v.dry_mass_kg * G0 / (density(100.0) * v.chute_cd_a_m2)).sqrt();
        let late = log.iter().rev().find(|s| s.h > 100.0).unwrap();
        assert!((late.v.abs() - vt).abs() / vt < 0.03, "descent {} vs terminal {vt}", late.v);
    }

    #[test]
    fn vacuum_coast_conserves_energy() {
        // With no drag, apogee must match the energy balance from burnout to within integration error.
        let v = Vehicle {
            cd_a_m2: 0.0,
            chute_cd_a_m2: 0.0,
            ..Default::default()
        };
        let mut sim = Sim::new(v, 0.5);
        let mut burnout = None;
        let mut prev = TruthPhase::Pad;
        for _ in 0..200_000 {
            let s = sim.step();
            if prev == TruthPhase::Boost && s.phase != TruthPhase::Boost {
                burnout = Some(s);
            }
            prev = s.phase;
            if s.v < 0.0 && burnout.is_some() {
                break;
            }
        }
        let b = burnout.unwrap();
        // Constant-g approximation error over ~600 m is ~1e-4 relative; allow 0.1%.
        let expect = b.h + b.v * b.v / (2.0 * gravity(b.h + (sim.apogee_h - b.h) / 2.0));
        assert!(
            (sim.apogee_h - expect).abs() / expect < 1e-3,
            "apogee {} vs energy {expect}",
            sim.apogee_h
        );
    }

    #[test]
    fn sensor_rates_and_fault_timing() {
        let mut sim = Sim::new(Vehicle::default(), 1.0);
        let fault = Fault {
            kind: FaultKind::BaroBias(50.0),
            start_s: 0.5,
        };
        let mut s = SensorSuite::new(
            Sensors {
                baro_sigma: 0.0,
                accel_sigma: 0.0,
                ..Default::default()
            },
            Some(fault),
            1,
        );
        let (mut na, mut nb) = (0, 0);
        for _ in 0..1000 {
            let tr = sim.step();
            let m = s.sample(&tr);
            if m.accel.is_some() {
                na += 1;
            }
            if let Some(z) = m.baro {
                nb += 1;
                let want = if tr.t >= 0.5 { 50.0 } else { 0.0 };
                assert_eq!(z, want, "t={}", tr.t);
            }
        }
        assert_eq!((na, nb), (100, 50));
    }
}
