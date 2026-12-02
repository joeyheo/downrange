//! The instantaneous impact point (IIP): where the vehicle would come down from where it is
//! now, moving as it is now, under a stated model. Worked out from position fixes only, so it
//! is a calculation on measured data and says which model it used.
//!
//! Two models:
//! - Vacuum: no thrust and no air from this moment on, flat ground, constant gravity. This is
//!   the range-safety convention. It overshoots a real rocket, which loses speed to drag.
//! - Steady descent: when the vehicle has been coming down at a near-constant rate (under a
//!   parachute), it keeps that rate and its present drift over the ground to the ground.
//!
//! On the ground, or without two fixes far enough apart in time to give a velocity, there is
//! no impact point, and the caller says so rather than drawing one.

/// One fix: vehicle time, latitude, longitude, altitude in metres.
pub type Fix = (i64, f64, f64, f64);

const G: f64 = 9.80665;
const M_PER_DEG: f64 = 111_195.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    Vacuum,
    SteadyDescent,
}

impl Model {
    pub fn describe(self) -> &'static str {
        match self {
            Model::Vacuum => "vacuum: no thrust, no air from now on",
            Model::SteadyDescent => "steady descent: present sink rate and drift held",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Impact {
    /// Time of the fix it was worked out from.
    pub t_us: i64,
    /// Where: [latitude, longitude].
    pub at: [f64; 2],
    pub model: Model,
    /// Seconds from the fix to the ground under the model.
    pub to_ground_s: f64,
    /// Height above the ground reference, metres.
    pub height_m: f64,
    /// Velocity east, north, up, m/s, from the fixes.
    pub v: [f64; 3],
    /// How far apart in time the two fixes behind the velocity were, seconds.
    pub baseline_s: f64,
}

/// Why there is no impact point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    NoFixes,
    OneFix,
    OnGround,
}

impl Why {
    pub fn describe(self) -> &'static str {
        match self {
            Why::NoFixes => "no impact point: no position fixes yet",
            Why::OneFix => "no impact point: needs two fixes at least 0.5 s apart for a velocity",
            Why::OnGround => "no impact point: on the ground",
        }
    }
}

/// Velocity east, north, up in m/s at fix `k`, from the newest earlier fix at least
/// `baseline_s` before it, and the baseline actually used.
pub fn velocity(fixes: &[Fix], k: usize, baseline_s: f64) -> Option<([f64; 3], f64)> {
    let b = fixes[k];
    let j = (0..k).rev().find(|&j| (b.0 - fixes[j].0) as f64 / 1e6 >= baseline_s)?;
    let a = fixes[j];
    let dt = (b.0 - a.0) as f64 / 1e6;
    // A baseline far longer than asked for spans a gap in the data: not a velocity.
    if dt > baseline_s * 4.0 + 2.0 {
        return None;
    }
    let east = (b.2 - a.2) * M_PER_DEG * a.1.to_radians().cos();
    let north = (b.1 - a.1) * M_PER_DEG;
    Some(([east / dt, north / dt, (b.3 - a.3) / dt], dt))
}

/// The impact point from fix `k`, with `ground_m` the altitude of the ground.
pub fn impact_at(fixes: &[Fix], k: usize, ground_m: f64) -> Result<Impact, Why> {
    let f = *fixes.get(k).ok_or(Why::NoFixes)?;
    let (v, baseline_s) = velocity(fixes, k, 0.5).ok_or(Why::OneFix)?;
    let h = f.3 - ground_m;
    let speed = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if (h < 15.0 && speed < 3.0) || h <= 0.0 {
        return Err(Why::OnGround);
    }
    // Coming down at a near-constant rate for the last few seconds: a parachute.
    let steady = v[2] < -1.0
        && v[2] > -60.0
        && (0..k)
            .rev()
            .find(|&j| (f.0 - fixes[j].0) as f64 / 1e6 >= 3.0)
            .and_then(|j| velocity(fixes, j, 0.5))
            .is_some_and(|(earlier, _)| earlier[2] < -1.0 && (earlier[2] - v[2]).abs() < 2.5);
    let (model, t) = if steady {
        (Model::SteadyDescent, h / -v[2])
    } else {
        (Model::Vacuum, (v[2] + (v[2] * v[2] + 2.0 * G * h).sqrt()) / G)
    };
    let (de, dn) = (v[0] * t, v[1] * t);
    let at = [f.1 + dn / M_PER_DEG, f.2 + de / (M_PER_DEG * f.1.to_radians().cos().max(0.05))];
    Ok(Impact {
        t_us: f.0,
        at,
        model,
        to_ground_s: t,
        height_m: h,
        v,
        baseline_s,
    })
}

/// The impact point at every fix that has one, oldest first: how the prediction moved.
pub fn trail(fixes: &[Fix], ground_m: f64) -> Vec<Impact> {
    (0..fixes.len()).filter_map(|k| impact_at(fixes, k, ground_m).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fix(t: f64, east: f64, north: f64, up: f64) -> Fix {
        let lat0 = 32.94;
        (
            (t * 1e6) as i64,
            lat0 + north / M_PER_DEG,
            -106.91 + east / (M_PER_DEG * lat0.to_radians().cos()),
            1400.0 + up,
        )
    }

    #[test]
    fn a_ballistic_arc_lands_where_the_vacuum_model_says() {
        // Thrown at 100 m/s east, 100 m/s up from 1,000 m above the ground, no air.
        let (vx, vz, h0) = (100.0, 100.0, 1000.0);
        let fixes: Vec<Fix> = (0..=10)
            .map(|k| {
                let t = k as f64 * 0.5;
                fix(t, vx * t, 0.0, h0 + vz * t - 0.5 * G * t * t)
            })
            .collect();
        let imp = impact_at(&fixes, 10, 1400.0).unwrap();
        assert_eq!(imp.model, Model::Vacuum);
        // From the start, the true landing is vx * t where h0 + vz t - g t^2 / 2 = 0.
        let t_land = (vz + (vz * vz + 2.0 * G * h0).sqrt()) / G;
        let east = (imp.at[1] + 106.91) * M_PER_DEG * 32.94f64.to_radians().cos();
        // A finite difference over 0.5 s on a curve: within a few metres of truth.
        assert!((east - vx * t_land).abs() < 40.0, "{east} vs {}", vx * t_land);
        // The trail stays put for a vacuum arc: every fix points at the same place.
        let tr = trail(&fixes, 1400.0);
        let spread = tr.iter().map(|i| i.at[1]).fold(f64::NEG_INFINITY, f64::max) - tr.iter().map(|i| i.at[1]).fold(f64::INFINITY, f64::min);
        assert!(spread * M_PER_DEG * 0.84 < 60.0, "{spread}");
    }

    #[test]
    fn under_a_parachute_it_drifts_at_the_sink_rate() {
        // Sinking at 6 m/s, drifting 3 m/s north, 600 m up.
        let fixes: Vec<Fix> = (0..=10).map(|k| fix(k as f64, 0.0, 3.0 * k as f64, 600.0 - 6.0 * k as f64)).collect();
        let imp = impact_at(&fixes, 10, 1400.0).unwrap();
        assert_eq!(imp.model, Model::SteadyDescent);
        assert!((imp.to_ground_s - 540.0 / 6.0).abs() < 0.5);
        let north = (imp.at[0] - 32.94) * M_PER_DEG;
        assert!((north - (30.0 + 3.0 * 90.0)).abs() < 2.0, "{north}");
    }

    #[test]
    fn no_impact_point_without_what_it_needs() {
        let pad: Vec<Fix> = (0..5).map(|k| fix(k as f64, 0.0, 0.0, 0.2)).collect();
        assert_eq!(impact_at(&pad, 4, 1400.0), Err(Why::OnGround));
        assert_eq!(impact_at(&pad[..1], 0, 1400.0), Err(Why::OneFix));
        assert_eq!(impact_at(&[], 0, 1400.0), Err(Why::NoFixes));
        // Two fixes a minute apart around a gap are not a velocity.
        let gap = vec![fix(0.0, 0.0, 0.0, 500.0), fix(60.0, 0.0, 0.0, 400.0)];
        assert_eq!(impact_at(&gap, 1, 1400.0), Err(Why::OneFix));
    }
}
