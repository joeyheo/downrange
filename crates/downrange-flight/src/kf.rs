//! Vertical-channel Kalman filter. State x = [h, v]: altitude above the pad and vertical velocity.
//!
//! The accelerometer is the process input, not a measurement:
//!   a = f - g(h)          (f is measured specific force along the up axis)
//!   h' = h + v dt + a dt^2 / 2
//!   v' = v + a dt
//! Barometric altitude is the only measurement: z = h + noise.
//!
//! What this filter cannot see, by construction:
//! * A constant barometer bias. It shifts h and nothing contradicts it.
//! * Tilt. If the body axis is off vertical by theta, true vertical
//!   acceleration is f cos(theta) - g. The filter assumes theta = 0.
//! * Whether a persistent innovation comes from the accelerometer or the
//!   barometer. Two sensors can disagree. They cannot say who is wrong.
//!
//! The model is linear, so this is a plain KF. The covariance update uses the
//! Joseph form to stay symmetric and positive under rounding.

use crate::atmo::gravity;

#[derive(Debug, Clone, Copy)]
pub struct KfConfig {
    /// Accelerometer white noise, 1-sigma per sample, m/s^2.
    pub accel_sigma: f64,
    /// Barometer white noise, 1-sigma per sample, m.
    pub baro_sigma: f64,
    /// Extra velocity random walk, m/s per sqrt(s). Covers input sampling error
    /// when thrust changes faster than the accelerometer sample rate.
    pub extra_v_sigma: f64,
    pub site_alt_m: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct Innovation {
    /// z - H x, metres.
    pub nu: f64,
    /// Innovation variance H P H' + R.
    pub s: f64,
}

impl Innovation {
    /// Normalized innovation. Unit variance and zero mean if the filter model matches reality.
    pub fn normalized(&self) -> f64 {
        self.nu / self.s.sqrt()
    }
    /// Normalized innovation squared. Chi-square with 1 degree of freedom when consistent.
    pub fn nis(&self) -> f64 {
        self.nu * self.nu / self.s
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KfHealth {
    Ok,
    /// Covariance stopped being positive or finite. Output must not be used.
    Diverged,
}

#[derive(Debug, Clone)]
pub struct VerticalKf {
    pub x: [f64; 2],
    pub p: [[f64; 2]; 2],
    pub cfg: KfConfig,
    pub health: KfHealth,
    last_a: Option<f64>,
}

impl VerticalKf {
    pub const ID: &'static str = "vertical-kf/0.1";

    /// Start on the pad: h = 0 known to `h_sigma`, v = 0 known to `v_sigma`.
    pub fn new(cfg: KfConfig, h_sigma: f64, v_sigma: f64) -> Self {
        VerticalKf {
            x: [0.0, 0.0],
            p: [[h_sigma * h_sigma, 0.0], [0.0, v_sigma * v_sigma]],
            cfg,
            health: KfHealth::Ok,
            last_a: None,
        }
    }

    /// Propagate by `dt` using one accelerometer sample.
    /// `sigma_scale` inflates accelerometer noise (use > 1 during boost vibration).
    pub fn predict(&mut self, specific_force: f64, dt: f64, sigma_scale: f64) {
        let a_now = specific_force - gravity(self.x[0] + self.cfg.site_alt_m);
        // Trapezoid over the last two samples halves the hold error at thrust transients.
        let a = match self.last_a {
            Some(prev) => 0.5 * (prev + a_now),
            None => a_now,
        };
        self.last_a = Some(a_now);
        let [h, v] = self.x;
        self.x = [h + v * dt + 0.5 * a * dt * dt, v + a * dt];
        // P = F P F' + Q, F = [[1, dt], [0, 1]]
        let p = self.p;
        let p00 = p[0][0] + dt * (p[1][0] + p[0][1]) + dt * dt * p[1][1];
        let p01 = p[0][1] + dt * p[1][1];
        let p11 = p[1][1];
        let sa = self.cfg.accel_sigma * sigma_scale;
        let qa = sa * sa;
        let g = [0.5 * dt * dt, dt];
        let qv = self.cfg.extra_v_sigma * self.cfg.extra_v_sigma * dt;
        self.p = [
            [p00 + g[0] * g[0] * qa, p01 + g[0] * g[1] * qa],
            [p01 + g[0] * g[1] * qa, p11 + g[1] * g[1] * qa + qv],
        ];
        self.check();
    }

    /// Add velocity uncertainty for an interval `dt` during which the acceleration was not observed.
    /// The matching position uncertainty assumes the unknown acceleration was constant over the interval.
    pub fn add_velocity_variance(&mut self, var_v: f64, dt: f64) {
        self.p[1][1] += var_v;
        self.p[0][1] += 0.5 * dt * var_v;
        self.p[1][0] += 0.5 * dt * var_v;
        self.p[0][0] += 0.25 * dt * dt * var_v;
        self.check();
    }

    /// Innovation the next barometer sample would produce, without applying it.
    pub fn innovation(&self, baro_alt: f64) -> Innovation {
        Innovation {
            nu: baro_alt - self.x[0],
            s: self.p[0][0] + self.cfg.baro_sigma * self.cfg.baro_sigma,
        }
    }

    pub fn update_baro(&mut self, baro_alt: f64) -> Innovation {
        let inn = self.innovation(baro_alt);
        let r = self.cfg.baro_sigma * self.cfg.baro_sigma;
        let k = [self.p[0][0] / inn.s, self.p[1][0] / inn.s];
        self.x = [self.x[0] + k[0] * inn.nu, self.x[1] + k[1] * inn.nu];
        // Joseph form: P = (I - K H) P (I - K H)' + K R K', H = [1, 0]
        let a = [[1.0 - k[0], 0.0], [-k[1], 1.0]];
        let p = self.p;
        let ap = [
            [a[0][0] * p[0][0] + a[0][1] * p[1][0], a[0][0] * p[0][1] + a[0][1] * p[1][1]],
            [a[1][0] * p[0][0] + a[1][1] * p[1][0], a[1][0] * p[0][1] + a[1][1] * p[1][1]],
        ];
        let mut n = [
            [ap[0][0] * a[0][0] + ap[0][1] * a[0][1], ap[0][0] * a[1][0] + ap[0][1] * a[1][1]],
            [ap[1][0] * a[0][0] + ap[1][1] * a[0][1], ap[1][0] * a[1][0] + ap[1][1] * a[1][1]],
        ];
        n[0][0] += k[0] * r * k[0];
        n[0][1] += k[0] * r * k[1];
        n[1][0] += k[1] * r * k[0];
        n[1][1] += k[1] * r * k[1];
        let off = 0.5 * (n[0][1] + n[1][0]);
        self.p = [[n[0][0], off], [off, n[1][1]]];
        self.check();
        inn
    }

    fn check(&mut self) {
        let p = &self.p;
        let det = p[0][0] * p[1][1] - p[0][1] * p[1][0];
        let finite = self.x.iter().chain(p.iter().flatten()).all(|v| v.is_finite());
        if !finite || p[0][0] <= 0.0 || p[1][1] <= 0.0 || det <= 0.0 {
            self.health = KfHealth::Diverged;
        }
    }

    /// Normalized estimation error squared against a known truth. Chi-square, 2 dof, when consistent.
    pub fn nees(&self, h_true: f64, v_true: f64) -> f64 {
        let e = [self.x[0] - h_true, self.x[1] - v_true];
        let p = &self.p;
        let det = p[0][0] * p[1][1] - p[0][1] * p[1][0];
        (e[0] * (p[1][1] * e[0] - p[0][1] * e[1]) + e[1] * (-p[1][0] * e[0] + p[0][0] * e[1])) / det
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atmo::G0;
    use crate::rng::Rng;

    fn cfg() -> KfConfig {
        KfConfig {
            accel_sigma: 0.2,
            baro_sigma: 1.0,
            extra_v_sigma: 0.0,
            site_alt_m: 0.0,
        }
    }

    #[test]
    fn noise_free_constant_acceleration_is_exact() {
        let mut kf = VerticalKf::new(cfg(), 0.1, 0.1);
        let a = 3.0;
        for _ in 0..1000 {
            kf.predict(a + gravity(kf.x[0]), 0.01, 1.0);
        }
        // The input cancels gravity at the estimated altitude, so a is exactly 3 m/s^2 for 10 s.
        assert!((kf.x[1] - 30.0).abs() < 1e-9, "v {}", kf.x[1]);
        assert!((kf.x[0] - 150.0).abs() < 1e-9, "h {}", kf.x[0]);
    }

    #[test]
    fn consistent_on_matched_linear_system() {
        // Truth follows exactly the model the filter assumes. NEES must average 2 and NIS 1.
        let c = cfg();
        let (mut nees, mut nis, mut n) = (0.0, 0.0, 0u32);
        for seed in 0..40 {
            let mut rng = Rng::new(seed);
            let mut kf = VerticalKf::new(c, 0.5, 0.5);
            let (mut h, mut v) = (0.5 * rng.normal(), 0.5 * rng.normal());
            let dt = 0.01;
            let mut prev_a = None;
            for k in 0..2000 {
                let a_true = 5.0 * ((k as f64) * 0.01).sin();
                let f_meas = a_true + G0 + c.accel_sigma * rng.normal();
                // The filter averages consecutive inputs, so drive truth the same way.
                let a_used = match prev_a {
                    Some(p) => 0.5 * (p + a_true),
                    None => a_true,
                };
                prev_a = Some(a_true);
                h += v * dt + 0.5 * a_used * dt * dt;
                v += a_used * dt;
                kf.predict(f_meas, dt, 1.0);
                if k % 2 == 1 {
                    nis += kf.update_baro(h + c.baro_sigma * rng.normal()).nis();
                }
                if k > 200 {
                    nees += kf.nees(h, v);
                    n += 1;
                }
            }
            assert_eq!(kf.health, KfHealth::Ok);
        }
        let nees = nees / n as f64;
        let nis = nis / (40.0 * 1000.0);
        // Input averaging correlates process noise between steps, which the filter ignores.
        // That makes it slightly conservative. Bounds are wide enough for that, tight enough to catch a broken Q or R.
        assert!(nees > 1.2 && nees < 2.4, "mean NEES {nees}");
        assert!(nis > 0.8 && nis < 1.15, "mean NIS {nis}");
    }

    #[test]
    fn covariance_stays_symmetric_positive_over_long_runs() {
        let mut kf = VerticalKf::new(cfg(), 1.0, 1.0);
        let mut rng = Rng::new(3);
        for k in 0..500_000 {
            kf.predict(G0 + 0.2 * rng.normal(), 0.01, 1.0);
            if k % 2 == 0 {
                kf.update_baro(rng.normal());
            }
        }
        assert_eq!(kf.health, KfHealth::Ok);
        assert_eq!(kf.p[0][1], kf.p[1][0]);
        assert!(kf.x[0].abs() < 5.0);
    }

    #[test]
    fn non_finite_input_is_flagged_not_propagated_silently() {
        let mut kf = VerticalKf::new(cfg(), 1.0, 1.0);
        kf.predict(f64::NAN, 0.01, 1.0);
        assert_eq!(kf.health, KfHealth::Diverged);
    }
}
