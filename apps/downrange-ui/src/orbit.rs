//! What a run of position fixes says about an orbit: the state now, the orbit's size and
//! period, where the ground track goes next, and how much ground can see the spacecraft.
//!
//! The prediction is two-body only: no drag, no J2, no third bodies. It is worked out in the
//! Earth-fixed frame of the fixes, so it needs no UTC epoch: the inertial frame is the
//! Earth-fixed frame as it was at the newest fix. Over one orbit in low Earth orbit the J2
//! drift of the node is a few tenths of a degree, so the predicted track ends a few tens of
//! kilometres from where the real one will be. The words on screen say so.

use crate::geo::{self, V3};
use crate::impact::Fix;

/// Earth's gravitational parameter, km^3/s^2.
pub const MU: f64 = 398_600.441_8;
/// Earth's rotation rate, rad/s.
pub const OMEGA_E: f64 = 7.292_115_9e-5;
/// Below this perigee height the track is not an orbit: it comes down within the revolution.
pub const MIN_PERIGEE_KM: f64 = 100.0;

/// Position and velocity at the newest fix, Earth-fixed, km and km/s.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct State {
    pub t_us: i64,
    pub r: V3,
    pub v: V3,
}

/// The size and shape of the orbit through a state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Elements {
    pub a_km: f64,
    pub e: f64,
    pub incl_deg: f64,
    pub period_s: f64,
    pub perigee_km: f64,
    pub apogee_km: f64,
    /// Speed in the inertial frame, km/s. The speed an orbit table quotes.
    pub speed_kms: f64,
}

/// Why there is no orbit to show.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Why {
    /// Fewer than three fixes spread over at least 2 s.
    TooFewFixes,
    /// The energy says escape, or the fixes jump about.
    NotBound,
    /// Perigee below `MIN_PERIGEE_KM`: a ballistic flight, not an orbit.
    Suborbital(f64),
}

impl Why {
    pub fn words(self) -> String {
        match self {
            Why::TooFewFixes => "no orbit yet: needs three fixes over at least 2 s".into(),
            Why::NotBound => "no orbit: the fixes do not describe a closed orbit".into(),
            Why::Suborbital(p) => format!("not in orbit: perigee {p:.0} km, below {MIN_PERIGEE_KM:.0} km"),
        }
    }
}

fn ecef(f: &Fix) -> V3 {
    geo::lla_to_ecef_km(f.1, f.2, f.3 / 1000.0)
}

/// The state at the newest fix. Velocity is the slope at the newest fix of the parabola
/// through it and two earlier fixes about 10 s and 20 s back (or as far back as there are),
/// so it belongs to the newest fix and not to the middle of a chord.
pub fn state(fixes: &[Fix]) -> Result<State, Why> {
    let last = fixes.last().ok_or(Why::TooFewFixes)?;
    let pick = |back_us: i64| fixes.iter().rev().find(|f| last.0 - f.0 >= back_us);
    let b = pick(10_000_000).or_else(|| pick(1_000_000)).ok_or(Why::TooFewFixes)?;
    let span = last.0 - b.0;
    let a = fixes
        .iter()
        .rev()
        .find(|f| b.0 - f.0 >= span)
        .or_else(|| fixes.iter().rev().find(|f| f.0 < b.0 && b.0 - f.0 >= span / 2))
        .ok_or(Why::TooFewFixes)?;
    if last.0 - a.0 < 2_000_000 {
        return Err(Why::TooFewFixes);
    }
    // Lagrange derivative at t2 of the parabola through (t0, p0), (t1, p1), (t2, p2).
    let (t0, t1, t2) = ((a.0 - last.0) as f64 * 1e-6, (b.0 - last.0) as f64 * 1e-6, 0.0);
    let (p0, p1, p2) = (ecef(a), ecef(b), ecef(last));
    let c0 = (t2 - t1) / ((t0 - t1) * (t0 - t2));
    let c1 = (t2 - t0) / ((t1 - t0) * (t1 - t2));
    let c2 = (2.0 * t2 - t0 - t1) / ((t2 - t0) * (t2 - t1));
    let v = [
        c0 * p0[0] + c1 * p1[0] + c2 * p2[0],
        c0 * p0[1] + c1 * p1[1] + c2 * p2[1],
        c0 * p0[2] + c1 * p1[2] + c2 * p2[2],
    ];
    if !v.iter().all(|x| x.is_finite()) {
        return Err(Why::NotBound);
    }
    Ok(State { t_us: last.0, r: p2, v })
}

/// Earth-fixed velocity to inertial, in the inertial frame that matches the Earth-fixed one now.
fn inertial_v(r: V3, v: V3) -> V3 {
    [v[0] - OMEGA_E * r[1], v[1] + OMEGA_E * r[0], v[2]]
}

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// The orbit through a state, or why it is not one.
pub fn elements(s: &State) -> Result<Elements, Why> {
    let r = s.r;
    let v = inertial_v(r, s.v);
    let (rn, vn) = (geo::norm(r), geo::norm(v));
    let energy = vn * vn / 2.0 - MU / rn;
    if !energy.is_finite() || energy >= 0.0 || rn < 1.0 {
        return Err(Why::NotBound);
    }
    let a = -MU / (2.0 * energy);
    let h = cross(r, v);
    let hn = geo::norm(h);
    let e = (1.0 - hn * hn / (MU * a)).max(0.0).sqrt();
    let perigee = a * (1.0 - e) - geo::EARTH_RADIUS_KM;
    if perigee < MIN_PERIGEE_KM {
        return Err(Why::Suborbital(perigee));
    }
    Ok(Elements {
        a_km: a,
        e,
        incl_deg: (h[2] / hn).clamp(-1.0, 1.0).acos().to_degrees(),
        period_s: 2.0 * std::f64::consts::PI * (a * a * a / MU).sqrt(),
        perigee_km: perigee,
        apogee_km: a * (1.0 + e) - geo::EARTH_RADIUS_KM,
        speed_kms: vn,
    })
}

/// Latitude, longitude in degrees and height in km of an Earth-fixed point, on the sphere the
/// rest of the console uses.
pub fn lla(p: V3) -> [f64; 3] {
    let rn = geo::norm(p);
    [(p[2] / rn).asin().to_degrees(), p[1].atan2(p[0]).to_degrees(), rn - geo::EARTH_RADIUS_KM]
}

/// Where the spacecraft will be over the next `dur_s` seconds, every `step_s`: seconds ahead,
/// and the Earth-fixed position in km. Two-body, fourth-order Runge-Kutta.
pub fn predict(s: &State, dur_s: f64, step_s: f64) -> Vec<(f64, V3)> {
    let acc = |r: V3| {
        let rn = geo::norm(r);
        geo::scale(r, -MU / (rn * rn * rn))
    };
    let (mut r, mut v) = (s.r, inertial_v(s.r, s.v));
    // Sub-steps of at most 10 s keep the error under a metre per orbit at 500 km.
    let sub = (step_s / 10.0).ceil().max(1.0) as usize;
    let h = step_s / sub as f64;
    let n = (dur_s / step_s).ceil().max(0.0) as usize;
    let mut out = Vec::with_capacity(n + 1);
    out.push((0.0, r));
    for k in 1..=n {
        for _ in 0..sub {
            let k1v = acc(r);
            let k1r = v;
            let k2v = acc(geo::add(r, geo::scale(k1r, h / 2.0)));
            let k2r = geo::add(v, geo::scale(k1v, h / 2.0));
            let k3v = acc(geo::add(r, geo::scale(k2r, h / 2.0)));
            let k3r = geo::add(v, geo::scale(k2v, h / 2.0));
            let k4v = acc(geo::add(r, geo::scale(k3r, h)));
            let k4r = geo::add(v, geo::scale(k3v, h));
            r = geo::add(
                r,
                geo::scale(
                    geo::add(geo::add(k1r, geo::scale(k2r, 2.0)), geo::add(geo::scale(k3r, 2.0), k4r)),
                    h / 6.0,
                ),
            );
            v = geo::add(
                v,
                geo::scale(
                    geo::add(geo::add(k1v, geo::scale(k2v, 2.0)), geo::add(geo::scale(k3v, 2.0), k4v)),
                    h / 6.0,
                ),
            );
        }
        let t = k as f64 * step_s;
        // The Earth has turned by OMEGA_E t since the newest fix.
        let (sn, cs) = (OMEGA_E * t).sin_cos();
        out.push((t, [r[0] * cs + r[1] * sn, -r[0] * sn + r[1] * cs, r[2]]));
    }
    out
}

/// Angle at the Earth's centre, in degrees, between the point under the spacecraft and the
/// edge of the ground that sees it at least `min_el_deg` above the horizon.
pub fn footprint_deg(height_km: f64, min_el_deg: f64) -> Option<f64> {
    if !height_km.is_finite() || height_km <= 0.0 {
        return None;
    }
    let el = min_el_deg.clamp(0.0, 89.9).to_radians();
    let ratio = geo::EARTH_RADIUS_KM / (geo::EARTH_RADIUS_KM + height_km);
    Some(((ratio * el.cos()).acos() - el).to_degrees())
}

/// Points on the ground `radius_deg` (angle at the Earth's centre) from a point, as latitude
/// and longitude in degrees, starting due north and going clockwise.
pub fn small_circle(lat: f64, lon: f64, radius_deg: f64, n: usize) -> Vec<[f64; 2]> {
    let (la, lo, d) = (lat.to_radians(), lon.to_radians(), radius_deg.to_radians());
    (0..=n)
        .map(|k| {
            let b = k as f64 / n as f64 * std::f64::consts::TAU;
            let lat2 = (la.sin() * d.cos() + la.cos() * d.sin() * b.cos()).clamp(-1.0, 1.0).asin();
            let lon2 = lo + (b.sin() * d.sin() * la.cos()).atan2(d.cos() - la.sin() * lat2.sin());
            let lon2 = (lon2.to_degrees() + 540.0).rem_euclid(360.0) - 180.0;
            [lat2.to_degrees(), lon2]
        })
        .collect()
}

/// The newest pass in a run of pointing samples (time, azimuth, elevation in degrees): when it
/// rose, its highest point, and when it set if it has.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pass {
    /// Time and azimuth of the first sample above the horizon.
    pub aos: Option<(i64, f64)>,
    /// Time, azimuth and elevation of the highest sample so far.
    pub top: Option<(i64, f64, f64)>,
    /// Time and azimuth of the last sample above the horizon, once a later one is below it.
    pub los: Option<(i64, f64)>,
}

pub fn newest_pass(samples: &[(i64, f64, f64)]) -> Pass {
    // Above the horizon, not on it: an antenna parked at 0 degrees is waiting, not tracking.
    let up = |s: &(i64, f64, f64)| s.1.is_finite() && s.2.is_finite() && s.2 > 0.0;
    let Some(end) = samples.iter().rposition(up) else {
        return Pass::default();
    };
    let start = samples[..end].iter().rposition(|s| !up(s)).map_or(0, |k| k + 1);
    let run = &samples[start..=end];
    let top = run.iter().fold(None::<(i64, f64, f64)>, |b, s| match b {
        Some(b) if b.2 >= s.2 => Some(b),
        _ => Some(*s),
    });
    // Rising at the start of the data: the pass may have begun before it, so no AOS.
    let aos = (start > 0).then(|| (run[0].0, run[0].1));
    let los = (end + 1 < samples.len()).then(|| (run[run.len() - 1].0, run[run.len() - 1].1));
    Pass { aos, top, los }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A circular inclined two-body orbit seen from the turning Earth, as fixes every second.
    fn truth(t: f64) -> V3 {
        let a = geo::EARTH_RADIUS_KM + 500.0;
        let n = (MU / (a * a * a)).sqrt();
        let inc = 51.64f64.to_radians();
        let u = n * t;
        let eci = [a * u.cos(), a * u.sin() * inc.cos(), a * u.sin() * inc.sin()];
        let th = OMEGA_E * t;
        [eci[0] * th.cos() + eci[1] * th.sin(), -eci[0] * th.sin() + eci[1] * th.cos(), eci[2]]
    }

    fn fixes(from: f64, to: f64) -> Vec<Fix> {
        (from as i64..=to as i64)
            .map(|s| {
                let p = lla(truth(s as f64));
                // Rounded to 1e-7 degrees, as the telemetry carries them.
                let r7 = |x: f64| (x * 1e7).round() / 1e7;
                (s * 1_000_000, r7(p[0]), r7(p[1]), p[2] * 1000.0)
            })
            .collect()
    }

    #[test]
    fn the_orbit_comes_out_of_the_fixes() {
        let f = fixes(0.0, 120.0);
        let s = state(&f).unwrap();
        let el = elements(&s).unwrap();
        assert!((el.period_s / 60.0 - 94.62).abs() < 0.05, "{}", el.period_s / 60.0);
        assert!((el.incl_deg - 51.64).abs() < 0.05, "{}", el.incl_deg);
        assert!(el.e < 0.001, "{}", el.e);
        assert!((el.speed_kms - 7.613).abs() < 0.005, "{}", el.speed_kms);
        assert!((el.perigee_km - 500.0).abs() < 3.0 && (el.apogee_km - 500.0).abs() < 3.0);
    }

    #[test]
    fn the_prediction_follows_the_orbit_for_a_revolution() {
        let f = fixes(0.0, 120.0);
        let s = state(&f).unwrap();
        let ahead = predict(&s, 5700.0, 60.0);
        let worst = ahead.iter().map(|(dt, p)| geo::norm(geo::sub(*p, truth(120.0 + dt)))).fold(0.0, f64::max);
        assert!(worst < 5.0, "{worst} km");
        assert_eq!(ahead.len(), 96);
    }

    #[test]
    fn a_rocket_is_not_an_orbit_and_few_fixes_are_not_enough() {
        // Straight up at 1 km/s from 50 km.
        let f: Vec<Fix> = (0..30).map(|s| (s * 1_000_000, 30.0, -100.0, 50_000.0 + s as f64 * 1000.0)).collect();
        assert!(matches!(elements(&state(&f).unwrap()), Err(Why::Suborbital(_))));
        assert_eq!(state(&f[..1]), Err(Why::TooFewFixes));
        assert_eq!(state(&f[..2]), Err(Why::TooFewFixes));
    }

    #[test]
    fn the_footprint_matches_the_textbook() {
        // 500 km, 0 degrees: acos(6378/6878) = 22.0 degrees. 5 degrees: 17.6.
        assert!((footprint_deg(500.0, 0.0).unwrap() - 22.03).abs() < 0.05);
        assert!((footprint_deg(500.0, 5.0).unwrap() - 17.6).abs() < 0.1);
        let ring = small_circle(10.0, 20.0, 5.0, 36);
        for p in &ring {
            let (a, b) = (geo::lla_to_ecef_km(10.0, 20.0, 0.0), geo::lla_to_ecef_km(p[0], p[1], 0.0));
            let ang = (geo::dot(a, b) / (geo::norm(a) * geo::norm(b))).clamp(-1.0, 1.0).acos().to_degrees();
            assert!((ang - 5.0).abs() < 1e-6, "{ang}");
        }
    }

    #[test]
    fn a_pass_is_cut_from_the_pointing() {
        let el = [-3.0, -1.0, 0.5, 10.0, 40.0, 38.0, 5.0, -0.5, -4.0];
        let s: Vec<(i64, f64, f64)> = el.iter().enumerate().map(|(k, e)| (k as i64, 100.0 + k as f64, *e)).collect();
        let p = newest_pass(&s);
        assert_eq!(p.aos, Some((2, 102.0)));
        assert_eq!(p.top, Some((4, 104.0, 40.0)));
        assert_eq!(p.los, Some((6, 106.0)));
        // Still up: no LOS yet. Up from the first sample: no AOS either.
        let p = newest_pass(&s[..6]);
        assert_eq!((p.los, p.top.map(|t| t.0)), (None, Some(4)));
        assert_eq!(newest_pass(&s[3..6]).aos, None);
        assert_eq!(newest_pass(&s[..2]), Pass::default());
    }
}
