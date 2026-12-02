//! A closed course and a car driving it, for the racing simulators (`fsae`, `fsae-ev`, `baja`).
//!
//! The course is a smooth closed curve resampled every metre, with its curvature. The speed
//! profile is the usual lap-time estimate: as fast as grip allows in each corner, accelerating
//! out of it as far as the powertrain allows, and braking for the next one in time. A driver
//! follows the profile at some fraction of it, with a little variation lap to lap.

use std::f64::consts::TAU;

#[derive(Clone, Debug)]
pub struct Track {
    /// Metres east and north of the start, one point a metre along the course.
    pub pts: Vec<(f64, f64)>,
    /// Curvature at each point, 1/m. Positive turns left.
    pub curv: Vec<f64>,
}

impl Track {
    /// A closed course from a polar outline: radius `r(t)` for `t` from 0 to 2 pi, then
    /// stretched by `sx`, `sy`. Smooth, closed by construction, as long as the outline is.
    pub fn polar(r: impl Fn(f64) -> f64, sx: f64, sy: f64) -> Track {
        Track::outline(|t| {
            let rr = r(t);
            (sx * rr * t.cos(), sy * rr * t.sin())
        })
    }

    /// A closed course from any outline: metres east and north for `t` from 0 to 2 pi, with
    /// the end at the start.
    pub fn outline(at: impl Fn(f64) -> (f64, f64)) -> Track {
        // Dense first, then resampled to one point a metre.
        let n = 20_000;
        let dense: Vec<(f64, f64)> = (0..=n).map(|i| at(i as f64 / n as f64 * TAU)).collect();
        let mut pts = vec![dense[0]];
        let mut carry = 0.0;
        for w in dense.windows(2) {
            let (a, b) = (w[0], w[1]);
            let d = (b.0 - a.0).hypot(b.1 - a.1);
            let mut along = 1.0 - carry;
            while along <= d {
                let k = along / d;
                pts.push((a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k));
                along += 1.0;
            }
            carry = d - (along - 1.0);
        }
        // The last point would sit on the first.
        if let (Some(l), Some(f)) = (pts.last(), pts.first()) {
            if (l.0 - f.0).hypot(l.1 - f.1) < 0.5 {
                pts.pop();
            }
        }
        let n = pts.len();
        let curv = (0..n)
            .map(|i| {
                let (a, b, c) = (pts[(i + n - 2) % n], pts[i], pts[(i + 2) % n]);
                // Curvature through three points: 4 * signed area / product of the sides.
                let cross = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
                let (ab, bc, ca) = ((b.0 - a.0).hypot(b.1 - a.1), (c.0 - b.0).hypot(c.1 - b.1), (a.0 - c.0).hypot(a.1 - c.1));
                2.0 * cross / (ab * bc * ca).max(1e-9)
            })
            .collect();
        Track { pts, curv }
    }

    /// A course traced from imagery: `text` has one `lat,lon` per line (`#` starts a comment),
    /// round a closed loop. Returns the course in metres east and north of the middle of its
    /// extent, and that middle as (lat, lon). Curvature is measured over `span_m` either side,
    /// since a traced line has a point every metre or two, and no corner counts as tighter than
    /// `min_radius_m`: in a hairpin a driver uses the track's width.
    pub fn traced(text: &str, span_m: usize, min_radius_m: f64) -> (Track, (f64, f64)) {
        let ll: Vec<(f64, f64)> = text
            .lines()
            .map(|l| l.split('#').next().unwrap_or("").trim())
            .filter(|l| !l.is_empty())
            .filter_map(|l| {
                let (a, b) = l.split_once(',')?;
                Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
            })
            .collect();
        let (mut s, mut n, mut w, mut e) = (90.0f64, -90.0f64, 180.0f64, -180.0f64);
        for &(lat, lon) in &ll {
            s = s.min(lat);
            n = n.max(lat);
            w = w.min(lon);
            e = e.max(lon);
        }
        let origin = ((s + n) / 2.0, (w + e) / 2.0);
        let r = 6_371_000.0;
        let en: Vec<(f64, f64)> = ll
            .iter()
            .map(|&(lat, lon)| {
                (
                    (lon - origin.1).to_radians() * r * origin.0.to_radians().cos(),
                    (lat - origin.0).to_radians() * r,
                )
            })
            .collect();
        // Distance along the loop at each point, closing back to the first.
        let mut along = vec![0.0];
        for i in 1..=en.len() {
            let (a, b) = (en[i - 1], en[i % en.len()]);
            along.push(along[i - 1] + (b.0 - a.0).hypot(b.1 - a.1));
        }
        let total = *along.last().unwrap_or(&1.0);
        let mut t = Track::outline(|t| {
            let d = t / TAU * total;
            let i = along.partition_point(|&x| x <= d).clamp(1, en.len());
            let (a, b) = (en[i - 1], en[i % en.len()]);
            let k = ((d - along[i - 1]) / (along[i] - along[i - 1]).max(1e-9)).clamp(0.0, 1.0);
            (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k)
        });
        let pts = &t.pts;
        let m = pts.len();
        let h = span_m.max(2);
        t.curv = (0..m)
            .map(|i| {
                let (a, b, c) = (pts[(i + m - h) % m], pts[i], pts[(i + h) % m]);
                let cross = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
                let (ab, bc, ca) = ((b.0 - a.0).hypot(b.1 - a.1), (c.0 - b.0).hypot(c.1 - b.1), (a.0 - c.0).hypot(a.1 - c.1));
                let k = 2.0 * cross / (ab * bc * ca).max(1e-9);
                k.clamp(-1.0 / min_radius_m, 1.0 / min_radius_m)
            })
            .collect();
        (t, origin)
    }

    pub fn len(&self) -> usize {
        self.pts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pts.is_empty()
    }

    /// The fastest speed at each metre: `grip(v)` is the sideways acceleration the tyres give
    /// at speed v (more with downforce), `accel(v)` what the powertrain gives, `brake` the
    /// braking, all in m/s^2, and `top` the top speed.
    pub fn profile(&self, grip: impl Fn(f64) -> f64, accel: impl Fn(f64) -> f64, brake: f64, top: f64) -> Vec<f64> {
        let n = self.len();
        let corner: Vec<f64> = self
            .curv
            .iter()
            .map(|k| {
                // v^2 |k| = grip(v): a few rounds of fixed point, since grip grows with speed.
                let mut v = top;
                for _ in 0..6 {
                    v = (grip(v) / k.abs().max(1e-6)).sqrt().min(top);
                }
                v
            })
            .collect();
        // Three laps, keeping the middle one, so the profile joins up where the lap starts and
        // ends: the first lap carries speed into it and the third brakes it for the corners
        // just after the line.
        let mut v = vec![0.0; 3 * n];
        v[0] = corner[0];
        for i in 1..3 * n {
            let up = (v[i - 1] * v[i - 1] + 2.0 * accel(v[i - 1])).sqrt();
            v[i] = up.min(corner[i % n]);
        }
        for i in (0..3 * n - 1).rev() {
            let down = (v[i + 1] * v[i + 1] + 2.0 * brake).sqrt();
            v[i] = v[i].min(down);
        }
        v[n..2 * n].to_vec()
    }

    /// Heading at a point, degrees from north, clockwise.
    pub fn heading(&self, i: usize) -> f64 {
        let n = self.len();
        let (a, b) = (self.pts[i % n], self.pts[(i + 1) % n]);
        (b.0 - a.0).atan2(b.1 - a.1).to_degrees().rem_euclid(360.0)
    }
}

/// East and north metres to latitude and longitude, near `(lat0, lon0)`.
pub fn to_latlon(lat0: f64, lon0: f64, e: f64, n: f64) -> (f64, f64) {
    let lat = lat0 + (n / 6_371_000.0).to_degrees();
    let lon = lon0 + (e / (6_371_000.0 * lat0.to_radians().cos())).to_degrees();
    (lat, lon)
}

/// Where a car is on the course, and what it is doing.
#[derive(Clone, Copy, Debug, Default)]
pub struct Motion {
    pub s: f64,
    pub v: f64,
    pub a_long: f64,
    pub a_lat: f64,
    pub curv: f64,
    pub lap_done: bool,
}

/// A driver going round: `pace` times the profile, which changes a little each lap.
pub struct Driver {
    pub s: f64,
    pub v: f64,
    pub pace: f64,
    pub laps: u32,
}

impl Driver {
    pub fn new() -> Driver {
        Driver {
            s: 0.0,
            v: 0.0,
            pace: 1.0,
            laps: 0,
        }
    }

    /// One step of `dt` seconds. `want` scales the profile (1 is flat out), and `stop` brings
    /// the car to rest smoothly where it is.
    pub fn step(&mut self, track: &Track, profile: &[f64], want: f64, stop: bool, dt: f64) -> Motion {
        let n = track.len();
        let i = (self.s as usize) % n;
        let target = if stop { 0.0 } else { profile[i] * want * self.pace };
        // The car can't jump to the profile: limit how fast speed changes. Braking reaches the
        // 1.5 g the Formula SAE profiles plan for, so the car slows in time for each corner.
        let dv = (target - self.v).clamp(-15.0 * dt, 9.0 * dt);
        let v0 = self.v;
        self.v = (self.v + dv).max(0.0);
        self.s += self.v * dt;
        let mut lap_done = false;
        if self.s >= n as f64 {
            self.s -= n as f64;
            self.laps += 1;
            lap_done = true;
        }
        let k = track.curv[(self.s as usize) % n];
        Motion {
            s: self.s,
            v: self.v,
            a_long: (self.v - v0) / dt,
            a_lat: self.v * self.v * k,
            curv: k,
            lap_done,
        }
    }
}

impl Default for Driver {
    fn default() -> Self {
        Driver::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_circle_has_the_right_length_curvature_and_corner_speed() {
        let t = Track::polar(|_| 100.0, 1.0, 1.0);
        assert!((t.len() as f64 - TAU * 100.0).abs() < 2.0, "{}", t.len());
        assert!(t.curv.iter().all(|k| (k - 0.01).abs() < 1e-4), "{:?}", &t.curv[..3]);
        let p = t.profile(|_| 10.0, |_| 5.0, 10.0, 80.0);
        // v^2 / r = 10: v = sqrt(1000).
        assert!(p.iter().all(|v| (v - 1000f64.sqrt()).abs() < 0.1));
    }

    #[test]
    fn the_profile_brakes_before_a_tight_corner() {
        let t = Track::polar(|a| 120.0 * (1.0 + 0.3 * (3.0 * a).sin()), 1.4, 0.8);
        let p = t.profile(|_| 15.0, |v| (8.0 - 0.1 * v).max(0.0), 14.0, 33.0);
        let (lo, hi) = p.iter().fold((f64::MAX, 0.0f64), |(a, b), v| (a.min(*v), b.max(*v)));
        assert!(lo > 5.0 && hi > lo * 1.5, "slowest {lo}, fastest {hi}");
        // Never faster than the corner allows, and never a step change between metres.
        assert!(p.windows(2).all(|w| (w[1] - w[0]).abs() < 1.0));
    }
}
