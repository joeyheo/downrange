//! Apogee prediction for the coast phase.
//!
//! Model: point mass, vertical, quadratic drag, ISA density, no thrust.
//!   dh/dt = v
//!   dv/dt = -g(h) - rho(h) v |v| / (2 beta),   beta = m / (Cd A)
//!
//! Uncertainty: unscented transform over [h, v, beta]. Seven model evaluations.
//! The result is a mean and a standard deviation. Whether a 2-sigma interval
//! really covers 95% of outcomes is an empirical question. See `pipeline::monte_carlo`.

use crate::atmo::{density, gravity};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Validity {
    Valid,
    /// The model does not apply. No number should be shown.
    NotApplicable(&'static str),
    /// A number exists but an active monitor event questions its inputs.
    Suspect(&'static str),
}

#[derive(Debug, Clone, Copy)]
pub struct ApogeePrediction {
    /// Time the prediction was made (same clock as the estimator).
    pub t_made: f64,
    /// Predicted apogee above the pad, m.
    pub apogee_m: f64,
    pub apogee_sigma_m: f64,
    /// Predicted time from `t_made` to apogee, s.
    pub time_to_apogee_s: f64,
    pub time_to_apogee_sigma_s: f64,
    pub validity: Validity,
    /// Trajectory integrations used.
    pub evaluations: u32,
}

pub const MODEL_ID: &str = "ballistic-1d-isa/0.1";

/// Integrate one coast trajectory to apogee. Returns (apogee altitude, time to apogee).
/// RK4 with fixed `dt`, last step interpolated to v = 0.
pub fn coast_to_apogee(h0: f64, v0: f64, beta: f64, site_alt_m: f64, dt: f64) -> (f64, f64) {
    if v0 <= 0.0 {
        return (h0, 0.0);
    }
    let acc = |h: f64, v: f64| -gravity(h + site_alt_m) - density(h + site_alt_m) * v * v.abs() / (2.0 * beta);
    let (mut h, mut v, mut t) = (h0, v0, 0.0);
    // 120 s of coast covers anything this model is valid for.
    for _ in 0..(120.0 / dt) as usize {
        let k1v = acc(h, v);
        let k2v = acc(h + v * dt / 2.0, v + k1v * dt / 2.0);
        let k3v = acc(h + (v + k1v * dt / 2.0) * dt / 2.0, v + k2v * dt / 2.0);
        let k4v = acc(h + (v + k2v * dt / 2.0) * dt, v + k3v * dt);
        let hn = h + dt * (v + dt * (k1v + k2v + k3v) / 6.0);
        let vn = v + dt * (k1v + 2.0 * k2v + 2.0 * k3v + k4v) / 6.0;
        if vn <= 0.0 {
            // v crosses zero inside this step. Near apogee dv/dt is close to -g, so linear in time is accurate.
            let frac = v / (v - vn);
            let tau = frac * dt;
            return (h + v * tau + 0.5 * k1v * tau * tau, t + tau);
        }
        h = hn;
        v = vn;
        t += dt;
    }
    (h, t)
}

/// Unscented-transform apogee prediction from a state estimate and its covariance.
///
/// `beta_sigma` is the 1-sigma uncertainty of the ballistic coefficient. It is a
/// prior supplied by the user, not something the vertical filter estimates.
pub fn predict_apogee(t_made: f64, x: [f64; 2], p: [[f64; 2]; 2], beta: f64, beta_sigma: f64, site_alt_m: f64, dt: f64) -> ApogeePrediction {
    let na = |why| ApogeePrediction {
        t_made,
        apogee_m: f64::NAN,
        apogee_sigma_m: f64::NAN,
        time_to_apogee_s: f64::NAN,
        time_to_apogee_sigma_s: f64::NAN,
        validity: Validity::NotApplicable(why),
        evaluations: 0,
    };
    if !(beta > 0.0 && beta_sigma >= 0.0 && beta_sigma < beta / 2.0) {
        return na("ballistic coefficient prior is not usable");
    }
    // Cholesky of the 2x2 state covariance.
    let l00 = p[0][0].sqrt();
    let l10 = p[1][0] / l00;
    let l11sq = p[1][1] - l10 * l10;
    if !(l00.is_finite() && l00 > 0.0 && l11sq > 0.0) {
        return na("state covariance is not positive definite");
    }
    let l11 = l11sq.sqrt();
    const N: f64 = 3.0;
    const KAPPA: f64 = 0.0; // n + kappa = 3, the usual choice for Gaussian priors
    let scale = (N + KAPPA).sqrt();
    let w0 = KAPPA / (N + KAPPA);
    let wi = 1.0 / (2.0 * (N + KAPPA));
    let cols = [[l00, l10, 0.0], [0.0, l11, 0.0], [0.0, 0.0, beta_sigma]];
    let mut pts = Vec::with_capacity(7);
    pts.push(([x[0], x[1], beta], w0));
    for c in cols {
        for sign in [1.0, -1.0] {
            pts.push(([x[0] + sign * scale * c[0], x[1] + sign * scale * c[1], beta + sign * scale * c[2]], wi));
        }
    }
    let ys: Vec<((f64, f64), f64)> = pts.iter().map(|(s, w)| (coast_to_apogee(s[0], s[1], s[2], site_alt_m, dt), *w)).collect();
    let mean_h: f64 = ys.iter().map(|(y, w)| y.0 * w).sum();
    let mean_t: f64 = ys.iter().map(|(y, w)| y.1 * w).sum();
    let var_h: f64 = ys.iter().map(|(y, w)| w * (y.0 - mean_h).powi(2)).sum();
    let var_t: f64 = ys.iter().map(|(y, w)| w * (y.1 - mean_t).powi(2)).sum();
    ApogeePrediction {
        t_made,
        apogee_m: mean_h,
        apogee_sigma_m: var_h.sqrt(),
        time_to_apogee_s: mean_t,
        time_to_apogee_sigma_s: var_t.sqrt(),
        validity: Validity::Valid,
        evaluations: pts.len() as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atmo::G0;

    #[test]
    fn vacuum_matches_closed_form() {
        // No drag (huge beta), low altitude: apogee = h0 + v^2 / 2g, t = v / g.
        let (h, t) = coast_to_apogee(100.0, 50.0, 1e12, 0.0, 0.01);
        let g = gravity(160.0);
        assert!((h - (100.0 + 2500.0 / (2.0 * g))).abs() < 0.02, "h {h}");
        assert!((t - 50.0 / g).abs() < 1e-3, "t {t}");
        let _ = G0;
    }

    #[test]
    fn constant_density_drag_matches_closed_form() {
        // With constant g and rho: h = (beta / rho) ln(1 + rho v0^2 / (2 beta g)).
        // ISA density varies ~1.2% over the 130 m climbed here, so allow 0.5%.
        let (beta, v0) = (800.0, 60.0);
        let rho = density(60.0);
        let g = gravity(60.0);
        let expect = (beta / rho) * (1.0 + rho * v0 * v0 / (2.0 * beta * g)).ln();
        let (h, _) = coast_to_apogee(0.0, v0, beta, 0.0, 0.005);
        assert!((h - expect).abs() / expect < 5e-3, "h {h} expect {expect}");
    }

    #[test]
    fn step_size_convergence() {
        let coarse = coast_to_apogee(120.0, 110.0, 880.0, 0.0, 0.05).0;
        let fine = coast_to_apogee(120.0, 110.0, 880.0, 0.0, 0.001).0;
        assert!((coarse - fine).abs() < 0.05, "coarse {coarse} fine {fine}");
    }

    #[test]
    fn unscented_sigma_tracks_linearized_sensitivity() {
        // With only velocity uncertain and no drag, d(apogee)/dv = v/g, so sigma_h = (v/g) sigma_v.
        let p = [[1e-9, 0.0], [0.0, 0.25]];
        let pr = predict_apogee(0.0, [0.0, 80.0], p, 1e12, 0.0, 0.0, 0.01);
        let expect = 80.0 / gravity(160.0) * 0.5;
        assert_eq!(pr.validity, Validity::Valid);
        assert!(
            (pr.apogee_sigma_m - expect).abs() / expect < 0.02,
            "sigma {} expect {expect}",
            pr.apogee_sigma_m
        );
        assert_eq!(pr.evaluations, 7);
    }

    #[test]
    fn refuses_bad_inputs() {
        let good = [[1.0, 0.0], [0.0, 1.0]];
        assert!(matches!(
            predict_apogee(0.0, [0.0, 50.0], good, -1.0, 0.0, 0.0, 0.01).validity,
            Validity::NotApplicable(_)
        ));
        let bad = [[1.0, 2.0], [2.0, 1.0]];
        assert!(matches!(
            predict_apogee(0.0, [0.0, 50.0], bad, 800.0, 10.0, 0.0, 0.01).validity,
            Validity::NotApplicable(_)
        ));
    }
}
