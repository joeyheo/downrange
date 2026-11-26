//! Flight phase detection for a single-stage rocket with one recovery event.
//!
//! This state machine is rocket-specific on purpose. The platform does not
//! assume every vehicle has these phases. A satellite or a UAV brings its own.

use crate::atmo::G0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Pad,
    Boost,
    Coast,
    Descent,
    Landed,
}

impl Phase {
    pub fn name(self) -> &'static str {
        match self {
            Phase::Pad => "pad",
            Phase::Boost => "boost",
            Phase::Coast => "coast",
            Phase::Descent => "descent",
            Phase::Landed => "landed",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Transition {
    pub t: f64,
    pub from: Phase,
    pub to: Phase,
    /// The rule that fired, with the numbers that satisfied it.
    pub evidence: String,
}

#[derive(Debug, Clone, Copy)]
pub struct PhaseConfig {
    /// Liftoff: specific force above this for `persist` consecutive accelerometer samples.
    pub liftoff_f: f64,
    /// Burnout: specific force below this for `persist` samples.
    pub burnout_f: f64,
    /// Apogee: estimated vertical velocity below this for `persist` samples.
    pub apogee_v: f64,
    /// Landed: |v| below this and |f - g| below `landed_f_tol` for `landed_persist` samples.
    pub landed_v: f64,
    pub landed_f_tol: f64,
    pub persist: u32,
    pub landed_persist: u32,
}

impl Default for PhaseConfig {
    fn default() -> Self {
        PhaseConfig {
            liftoff_f: 2.0 * G0,
            burnout_f: 2.0,
            apogee_v: -1.0,
            landed_v: 1.5,
            landed_f_tol: 2.0,
            persist: 3,
            landed_persist: 100,
        }
    }
}

pub struct PhaseFsm {
    pub cfg: PhaseConfig,
    pub phase: Phase,
    count: u32,
}

impl PhaseFsm {
    pub fn new(cfg: PhaseConfig) -> Self {
        PhaseFsm {
            cfg,
            phase: Phase::Pad,
            count: 0,
        }
    }

    /// Feed one accelerometer sample and the current velocity estimate.
    pub fn step(&mut self, t: f64, specific_force: f64, v_est: f64) -> Option<Transition> {
        let c = &self.cfg;
        let (cond, need, to, why) = match self.phase {
            Phase::Pad => (
                specific_force > c.liftoff_f,
                c.persist,
                Phase::Boost,
                format!("specific force {specific_force:.1} > {:.1} m/s^2", c.liftoff_f),
            ),
            Phase::Boost => (
                specific_force < c.burnout_f,
                c.persist,
                Phase::Coast,
                format!("specific force {specific_force:.1} < {:.1} m/s^2", c.burnout_f),
            ),
            Phase::Coast => (
                v_est < c.apogee_v,
                c.persist,
                Phase::Descent,
                format!("estimated velocity {v_est:.1} < {:.1} m/s", c.apogee_v),
            ),
            Phase::Descent => (
                v_est.abs() < c.landed_v && (specific_force - G0).abs() < c.landed_f_tol,
                c.landed_persist,
                Phase::Landed,
                format!(
                    "|v| {:.2} < {:.1} m/s and |f - g| {:.2} < {:.1} m/s^2",
                    v_est.abs(),
                    c.landed_v,
                    (specific_force - G0).abs(),
                    c.landed_f_tol
                ),
            ),
            Phase::Landed => return None,
        };
        if !cond {
            self.count = 0;
            return None;
        }
        self.count += 1;
        if self.count < need {
            return None;
        }
        let tr = Transition {
            t,
            from: self.phase,
            to,
            evidence: format!("{why}, held for {need} samples"),
        };
        self.phase = to;
        self.count = 0;
        Some(tr)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_spike_does_not_trigger_liftoff() {
        let mut f = PhaseFsm::new(PhaseConfig::default());
        assert!(f.step(0.0, 50.0, 0.0).is_none());
        assert!(f.step(0.01, 9.8, 0.0).is_none());
        assert!(f.step(0.02, 50.0, 0.0).is_none());
        assert!(f.step(0.03, 50.0, 0.0).is_none());
        assert_eq!(f.phase, Phase::Pad);
        let tr = f.step(0.04, 50.0, 0.0).unwrap();
        assert_eq!((tr.from, tr.to), (Phase::Pad, Phase::Boost));
        assert!(tr.evidence.contains("held for 3 samples"));
    }

    #[test]
    fn walks_all_phases_in_order() {
        let mut f = PhaseFsm::new(PhaseConfig {
            landed_persist: 2,
            ..Default::default()
        });
        let mut seen = vec![];
        let script: &[(f64, f64)] = &[
            (60.0, 0.0),
            (60.0, 1.0),
            (60.0, 2.0), // liftoff
            (-3.0, 80.0),
            (-3.0, 79.0),
            (-3.0, 78.0), // burnout
            (-0.1, -2.0),
            (-0.1, -3.0),
            (-0.1, -4.0), // apogee
            (9.8, 0.1),
            (9.8, 0.0), // landed
        ];
        for (i, (sf, v)) in script.iter().enumerate() {
            if let Some(tr) = f.step(i as f64 * 0.01, *sf, *v) {
                seen.push(tr.to);
            }
        }
        assert_eq!(seen, vec![Phase::Boost, Phase::Coast, Phase::Descent, Phase::Landed]);
    }
}
