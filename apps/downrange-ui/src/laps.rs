//! Laps from telemetry: where the car crossed the line, how far along the lap each fix is,
//! and the comparisons a lap chart draws (time delta, sector times, a channel against
//! distance).
//!
//! Everything here comes from measured data. A lap starts and ends where the lap counter goes
//! up. When the car also sends its own lap timer, the crossing time is taken from it (the
//! timer reading in the packet that showed the new lap number says how long ago the line
//! was crossed), which is as good as the car's timing. Without it, the crossing is the time
//! of that packet, which is only as good as the packet rate. Positions at a crossing are
//! interpolated between the two fixes either side; distance along a lap is the sum of the
//! straight lines between fixes. Nothing is smoothed.

/// One lap, from one crossing of the line to the next. The lap being driven has no end yet.
#[derive(Debug, Clone, PartialEq)]
pub struct Lap {
    /// The lap counter after this lap ended: the car's own number for it. For the lap being
    /// driven, one more than the counter shows now.
    pub number: u32,
    pub start_us: i64,
    pub end_us: Option<i64>,
    /// Fix times, from `start_us` to the newest fix (or `end_us`).
    pub t: Vec<i64>,
    /// Metres from the line at each fix.
    pub d: Vec<f64>,
    /// [latitude, longitude] at each fix.
    pub pos: Vec<[f64; 2]>,
    /// The longest gap between fixes, seconds. Over [`GAP_S`], distances in that stretch are
    /// a straight line and the lap is not used as a reference.
    pub worst_gap_s: f64,
    /// For the lap being driven: the usual length of a lap, metres, so its share of the lap so
    /// far means the same as on a complete lap. None on complete laps, which use their own.
    pub nominal_m: Option<f64>,
}

/// A gap between fixes longer than this makes a lap's distance and delta untrustworthy.
pub const GAP_S: f64 = 1.5;

impl Lap {
    pub fn complete(&self) -> bool {
        self.end_us.is_some()
    }
    /// Lap time, seconds, once the lap is complete.
    pub fn time_s(&self) -> Option<f64> {
        Some((self.end_us? - self.start_us) as f64 / 1e6)
    }
    pub fn length_m(&self) -> f64 {
        self.d.last().copied().unwrap_or(0.0)
    }
    /// What a share of the lap is a share of: the lap's own length once complete, else the
    /// usual length of a lap.
    pub fn whole_m(&self) -> f64 {
        if self.complete() {
            self.length_m()
        } else {
            self.nominal_m.unwrap_or_else(|| self.length_m())
        }
    }
    /// How much of the lap is behind the car, 0 to 1.
    pub fn progress(&self) -> f64 {
        let w = self.whole_m();
        if w > 0.0 {
            (self.length_m() / w).min(1.0)
        } else {
            0.0
        }
    }
    /// Good enough to compare against: complete, with no long gap in the fixes.
    pub fn usable(&self) -> bool {
        self.complete() && self.worst_gap_s <= GAP_S && self.t.len() >= 8
    }

    /// Distance from the line at vehicle time `t_us`, by linear interpolation between fixes.
    pub fn dist_at(&self, t_us: i64) -> Option<f64> {
        let (k, f) = bracket(&self.t, t_us)?;
        Some(self.d[k] + (self.d[k + 1] - self.d[k]) * f)
    }

    /// Vehicle time at `m` metres from the line.
    pub fn time_at(&self, m: f64) -> Option<i64> {
        if self.d.len() < 2 || !(0.0..=self.length_m()).contains(&m) {
            return None;
        }
        let k = self.d.partition_point(|x| *x <= m).clamp(1, self.d.len() - 1) - 1;
        let span = self.d[k + 1] - self.d[k];
        let f = if span > 0.0 { (m - self.d[k]) / span } else { 0.0 };
        Some(self.t[k] + ((self.t[k + 1] - self.t[k]) as f64 * f) as i64)
    }

    /// Where the car was at vehicle time `t_us`.
    pub fn pos_at(&self, t_us: i64) -> Option<[f64; 2]> {
        let (k, f) = bracket(&self.t, t_us)?;
        let (a, b) = (self.pos[k], self.pos[k + 1]);
        Some([a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f])
    }

    /// Seconds from the line to `frac` of the way round, comparing laps of slightly different
    /// length by the share of the lap rather than metres.
    pub fn elapsed_at_frac(&self, frac: f64) -> Option<f64> {
        let t = self.time_at(frac.clamp(0.0, 1.0) * self.whole_m())?;
        Some((t - self.start_us) as f64 / 1e6)
    }

    /// Share of the lap at vehicle time `t_us`, 0 at the line.
    pub fn frac_at(&self, t_us: i64) -> Option<f64> {
        let len = self.whole_m();
        (len > 0.0).then(|| self.dist_at(t_us).map(|d| d / len)).flatten()
    }
}

/// Index of the pair of samples around `t` and how far between them, 0 to 1.
fn bracket(ts: &[i64], t: i64) -> Option<(usize, f64)> {
    if ts.len() < 2 || t < ts[0] || t > ts[ts.len() - 1] {
        return None;
    }
    let k = ts.partition_point(|x| *x <= t).clamp(1, ts.len() - 1) - 1;
    let span = (ts[k + 1] - ts[k]) as f64;
    Some((k, if span > 0.0 { (t - ts[k]) as f64 / span } else { 0.0 }))
}

/// Distance in metres between two fixes, on a sphere.
pub fn metres(a: [f64; 2], b: [f64; 2]) -> f64 {
    let (la, lb) = (a[0].to_radians(), b[0].to_radians());
    let h = ((lb - la) / 2.0).sin().powi(2) + la.cos() * lb.cos() * ((b[1] - a[1]).to_radians() / 2.0).sin().powi(2);
    2.0 * 6_371_008.8 * h.sqrt().min(1.0).asin()
}

/// The laps in a stretch of telemetry.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Session {
    /// Oldest first. Complete laps, then the lap being driven if there is one.
    pub laps: Vec<Lap>,
    /// Where the line is: the position at the newest crossing.
    pub line: Option<[f64; 2]>,
    /// Which way the car crosses it, degrees from north.
    pub line_heading: Option<f64>,
    /// How the crossings were timed, for the screen: "lap timer" or "lap counter".
    pub timed_by: &'static str,
}

impl Session {
    /// Fastest usable lap.
    pub fn best(&self) -> Option<usize> {
        (0..self.laps.len())
            .filter(|&k| self.laps[k].usable())
            .min_by(|&a, &b| self.laps[a].time_s().partial_cmp(&self.laps[b].time_s()).unwrap())
    }
    /// Newest complete lap.
    pub fn last_complete(&self) -> Option<usize> {
        (0..self.laps.len()).rev().find(|&k| self.laps[k].complete())
    }
    /// The lap a vehicle time falls in.
    pub fn lap_at(&self, t_us: i64) -> Option<usize> {
        self.laps
            .iter()
            .position(|l| t_us >= l.start_us && l.end_us.is_none_or(|e| t_us <= e) && l.t.last().is_some_and(|x| t_us <= *x))
    }
}

/// Find the laps. `fixes`: (time, latitude, longitude), oldest first. `counter`: (time, lap
/// counter). `timer`: (time, seconds into the lap) from the car, if it sends one.
pub fn analyse(fixes: &[(i64, f64, f64)], counter: &[(i64, f64)], timer: &[(i64, f64)]) -> Session {
    let fixes: Vec<(i64, f64, f64)> = fixes
        .iter()
        .copied()
        .filter(|f| f.1.is_finite() && f.2.is_finite() && f.1.abs() <= 90.0 && f.2.abs() <= 180.0 && (f.1, f.2) != (0.0, 0.0))
        .collect();
    let mut crossings: Vec<(i64, u32)> = Vec::new();
    let mut timed = false;
    let mut prev: Option<(i64, f64)> = None;
    for &(t, v) in counter {
        if !v.is_finite() || v < 0.0 {
            continue;
        }
        if let Some((pt, pv)) = prev {
            if v < pv {
                // The counter went back: a new session. Laps do not join across it.
                crossings.push((t, u32::MAX));
            } else if v > pv {
                // The car's timer in the same packet says how long ago the line was. Trust it
                // only if it puts the crossing after the previous counter reading.
                let t_line = timer
                    .binary_search_by_key(&t, |s| s.0)
                    .ok()
                    .map(|k| timer[k].1)
                    .filter(|s| s.is_finite() && *s >= 0.0)
                    .map(|s| t - (s * 1e6) as i64)
                    .filter(|tl| *tl > pt);
                timed |= t_line.is_some();
                crossings.push((t_line.unwrap_or(t), v as u32));
            }
        }
        prev = Some((t, v));
    }
    let interp = |t: i64| -> Option<[f64; 2]> {
        let k = fixes.partition_point(|f| f.0 <= t);
        if k == 0 || k >= fixes.len() {
            return None;
        }
        let (a, b) = (fixes[k - 1], fixes[k]);
        let f = if b.0 > a.0 { (t - a.0) as f64 / (b.0 - a.0) as f64 } else { 0.0 };
        Some([a.1 + (b.1 - a.1) * f, a.2 + (b.2 - a.2) * f])
    };
    let build = |start: i64, end: Option<i64>, number: u32| -> Option<Lap> {
        let p0 = interp(start)?;
        let stop = end.unwrap_or(i64::MAX);
        let mut lap = Lap {
            number,
            start_us: start,
            end_us: end,
            t: vec![start],
            d: vec![0.0],
            pos: vec![p0],
            worst_gap_s: 0.0,
            nominal_m: None,
        };
        let from = fixes.partition_point(|f| f.0 <= start);
        let to = fixes.partition_point(|f| f.0 < stop);
        let push = |t: i64, p: [f64; 2], lap: &mut Lap| {
            let last = *lap.pos.last().unwrap();
            let gap = (t - *lap.t.last().unwrap()) as f64 / 1e6;
            lap.worst_gap_s = lap.worst_gap_s.max(gap);
            lap.d.push(lap.d.last().unwrap() + metres(last, p));
            lap.t.push(t);
            lap.pos.push(p);
        };
        for f in &fixes[from..to] {
            push(f.0, [f.1, f.2], &mut lap);
        }
        if let Some(e) = end {
            push(e, interp(e)?, &mut lap);
        }
        (lap.t.len() >= 2).then_some(lap)
    };
    let mut laps = Vec::new();
    for pair in crossings.windows(2) {
        let ((a, na), (b, nb)) = (pair[0], pair[1]);
        if na == u32::MAX || nb == u32::MAX {
            continue;
        }
        if let Some(l) = build(a, Some(b), nb) {
            laps.push(l);
        }
    }
    if let Some(&(a, n)) = crossings.last() {
        if n != u32::MAX {
            if let Some(l) = build(a, None, n + 1) {
                laps.push(l);
            }
        }
    }
    // The lap being driven is measured against the middle length of the usable laps.
    let mut lens: Vec<f64> = laps.iter().filter(|l| l.usable()).map(|l| l.length_m()).collect();
    lens.sort_by(|a, b| a.total_cmp(b));
    if let (Some(mid), Some(cur)) = (lens.get(lens.len() / 2).copied(), laps.last_mut().filter(|l| !l.complete())) {
        cur.nominal_m = Some(mid);
    }
    let last_line = crossings.iter().rev().find(|c| c.1 != u32::MAX).map(|c| c.0);
    let line = last_line.and_then(interp);
    let line_heading = last_line.and_then(|t| {
        let (a, b) = (interp(t - 300_000)?, interp(t + 300_000)?);
        let (dn, de) = (b[0] - a[0], (b[1] - a[1]) * a[0].to_radians().cos());
        (dn != 0.0 || de != 0.0).then(|| de.atan2(dn).to_degrees().rem_euclid(360.0))
    });
    Session {
        laps,
        line,
        line_heading,
        timed_by: if timed { "lap timer" } else { "lap counter" },
    }
}

/// Time gained or lost on lap `a` against lap `b` at `n` points round the lap: (share of the
/// lap, seconds). Positive: `a` is behind.
pub fn delta(a: &Lap, b: &Lap, n: usize) -> Vec<(f64, f64)> {
    (0..=n)
        .filter_map(|k| {
            let f = k as f64 / n as f64;
            Some((f, a.elapsed_at_frac(f)? - b.elapsed_at_frac(f)?))
        })
        .collect()
}

/// Sector times of a lap, seconds, with the lap split at these shares of its length.
pub fn sectors(lap: &Lap, splits: &[f64]) -> Option<Vec<f64>> {
    let mut edges = vec![0.0];
    edges.extend(splits.iter().copied().filter(|s| *s > 0.0 && *s < 1.0));
    edges.push(1.0);
    let at: Option<Vec<f64>> = edges.iter().map(|f| lap.elapsed_at_frac(*f)).collect();
    let at = at?;
    Some(at.windows(2).map(|w| w[1] - w[0]).collect())
}

/// A channel's samples on a lap against share of the lap: (share, value).
pub fn along(lap: &Lap, samples: &[(i64, f64)]) -> Vec<(f64, f64)> {
    let from = samples.partition_point(|s| s.0 < lap.start_us);
    let stop = lap.end_us.unwrap_or(*lap.t.last().unwrap_or(&lap.start_us));
    samples[from..]
        .iter()
        .take_while(|s| s.0 <= stop)
        .filter(|s| s.1.is_finite())
        .filter_map(|s| Some((lap.frac_at(s.0)?, s.1)))
        .collect()
}

/// The corners of the track, numbered T1, T2 ... in the order they come round the lap: the
/// low points of a channel (speed, usually) on the reference lap, the best or else the last
/// complete one. Each is a share of the lap and where on the ground it is. Every view numbers
/// corners from this one list, so T4 on the map is T4 on the lap chart.
pub fn corners(s: &Session, samples: &[(i64, f64)]) -> Vec<(f64, [f64; 2])> {
    let Some(lap) = s.best().or(s.last_complete()).map(|k| &s.laps[k]) else {
        return Vec::new();
    };
    low_points(&along(lap, samples), 0.15, 0.04)
        .into_iter()
        .filter_map(|(f, _)| Some((f, lap.pos_at(lap.time_at(f * lap.length_m())?)?)))
        .collect()
}

/// Corners: low points of a channel (speed) round a lap, each lower than the highs either
/// side by at least `drop` of the lap's range, and at least `apart` of the lap from the next.
/// (share of the lap, value).
pub fn low_points(trace: &[(f64, f64)], drop: f64, apart: f64) -> Vec<(f64, f64)> {
    if trace.len() < 3 {
        return Vec::new();
    }
    let lo = trace.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let hi = trace.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
    let need = (hi - lo) * drop;
    if need <= 0.0 {
        return Vec::new();
    }
    // Walk the trace, keeping the lowest point since the last high that was `need` above it.
    let mut out: Vec<(f64, f64)> = Vec::new();
    let mut high = trace[0].1;
    let mut low: Option<(f64, f64)> = None;
    for &(f, v) in trace {
        match low {
            None => {
                high = high.max(v);
                if v <= high - need {
                    low = Some((f, v));
                }
            }
            Some(l) => {
                if v < l.1 {
                    low = Some((f, v));
                } else if v >= l.1 + need {
                    if out.last().is_none_or(|p| l.0 - p.0 >= apart) {
                        out.push(l);
                    } else if out.last().is_some_and(|p| l.1 < p.1) {
                        *out.last_mut().unwrap() = l;
                    }
                    low = None;
                    high = v;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A circular lap of radius `r` metres round (42, -84), driven at `v` m/s, fixes at 10 Hz.
    fn circle(r: f64, v: f64, laps: f64) -> Vec<(i64, f64, f64)> {
        let c = [42.0, -84.0];
        let per_deg_lat = 111_195.0;
        let per_deg_lon = per_deg_lat * 42f64.to_radians().cos();
        let period = 2.0 * std::f64::consts::PI * r / v;
        (0..=(laps * period * 10.0) as i64)
            .map(|k| {
                let t = k as f64 / 10.0;
                let a = t / period * 2.0 * std::f64::consts::PI;
                ((t * 1e6) as i64, c[0] + r * a.cos() / per_deg_lat, c[1] + r * a.sin() / per_deg_lon)
            })
            .collect()
    }

    #[test]
    fn laps_are_cut_where_the_counter_goes_up_and_timed_by_the_car() {
        let (r, v) = (100.0, 20.0);
        let period = 2.0 * std::f64::consts::PI * r / v; // 31.4 s
        let fixes = circle(r, v, 3.5);
        // Counter at 2 Hz, so a packet can come up to 0.5 s after the line. The car's own
        // timer in that packet says how long ago it was.
        let mut counter = Vec::new();
        let mut timer = Vec::new();
        for k in 0..((3.5 * period) * 2.0) as i64 {
            let t = k as f64 / 2.0;
            counter.push(((t * 1e6) as i64, (t / period).floor()));
            timer.push(((t * 1e6) as i64, t % period));
        }
        let s = analyse(&fixes, &counter, &timer);
        assert_eq!(s.timed_by, "lap timer");
        // Crossings at 1, 2 and 3 periods: laps 2 and 3 complete, lap 4 being driven.
        assert_eq!(s.laps.iter().map(|l| l.number).collect::<Vec<_>>(), vec![2, 3, 4]);
        let lap = &s.laps[0];
        assert!((lap.time_s().unwrap() - period).abs() < 0.01, "{:?}", lap.time_s());
        // A chord at every fix: a touch under the true 628.3 m.
        assert!((lap.length_m() - 2.0 * std::f64::consts::PI * r).abs() < 2.0, "{}", lap.length_m());
        assert!(lap.usable() && !s.laps[2].complete());
        // Half a lap into lap 4, it is half way round, not all the way round its own length.
        let run = &s.laps[2];
        assert!((run.progress() - 0.5).abs() < 0.02, "{}", run.progress());
        assert!((run.frac_at(*run.t.last().unwrap()).unwrap() - 0.5).abs() < 0.02);
        // Half way round is half a lap later, on the far side of the circle.
        let half = lap.elapsed_at_frac(0.5).unwrap();
        assert!((half - period / 2.0).abs() < 0.05, "{half}");
        // Without the timer the crossings are the packet times: still laps, timed coarser.
        let coarse = analyse(&fixes, &counter, &[]);
        assert_eq!(coarse.timed_by, "lap counter");
        assert!((coarse.laps[0].time_s().unwrap() - period).abs() <= 0.5);
    }

    #[test]
    fn delta_and_sectors_compare_two_laps() {
        let fast = circle(100.0, 20.0, 1.0);
        let slow = circle(100.0, 16.0, 1.0);
        let to_lap = |fx: &[(i64, f64, f64)]| {
            let end = fx.last().unwrap().0;
            let t: Vec<i64> = fx.iter().map(|f| f.0).collect();
            let pos: Vec<[f64; 2]> = fx.iter().map(|f| [f.1, f.2]).collect();
            let mut d = vec![0.0];
            for w in pos.windows(2) {
                d.push(d.last().unwrap() + metres(w[0], w[1]));
            }
            Lap {
                number: 1,
                start_us: 0,
                end_us: Some(end),
                t,
                d,
                pos,
                worst_gap_s: 0.1,
                nominal_m: None,
            }
        };
        let (a, b) = (to_lap(&slow), to_lap(&fast));
        let d = delta(&a, &b, 4);
        // The slow lap loses time steadily: 25% more at every point.
        assert!(d[0].1.abs() < 1e-6);
        let lost = d.last().unwrap().1;
        assert!((lost - (a.time_s().unwrap() - b.time_s().unwrap())).abs() < 0.15, "{lost}");
        assert!(d.windows(2).all(|w| w[1].1 > w[0].1));
        let s = sectors(&b, &[1.0 / 3.0, 2.0 / 3.0]).unwrap();
        assert_eq!(s.len(), 3);
        assert!((s.iter().sum::<f64>() - b.time_s().unwrap()).abs() < 0.1);
    }

    #[test]
    fn bad_fixes_and_resets_do_not_make_laps() {
        let mut fixes = circle(100.0, 20.0, 2.5);
        // A fix at 0, 0 (no GPS lock) in the middle of the first lap is dropped.
        fixes[50].1 = 0.0;
        fixes[50].2 = 0.0;
        let period = 2.0 * std::f64::consts::PI * 100.0 / 20.0;
        let mut counter: Vec<(i64, f64)> = (0..(2.5 * period * 2.0) as i64)
            .map(|k| {
                let t = k as f64 / 2.0;
                ((t * 1e6) as i64, (t / period).floor())
            })
            .collect();
        let s = analyse(&fixes, &counter, &[]);
        assert!(s.laps.iter().all(|l| l.pos.iter().all(|p| p[0] > 41.0)));
        assert_eq!(s.laps.len(), 2);
        // A counter reset (a new run) ends the chain: no lap joins across it.
        let n = counter.len();
        counter[n - 1].1 = 0.0;
        let s = analyse(&fixes, &counter, &[]);
        assert!(
            s.laps.iter().all(|l| l.complete()),
            "{:?}",
            s.laps.iter().map(|l| l.number).collect::<Vec<_>>()
        );
    }

    #[test]
    fn low_points_find_the_corners() {
        // Two corners: dips to 10 and to 14 between straights at 30.
        let trace: Vec<(f64, f64)> = (0..=100)
            .map(|k| {
                let f = k as f64 / 100.0;
                let v = 30.0 - 20.0 * (-((f - 0.3) / 0.04).powi(2)).exp() - 16.0 * (-((f - 0.7) / 0.04).powi(2)).exp();
                (f, v)
            })
            .collect();
        let lows = low_points(&trace, 0.2, 0.05);
        assert_eq!(lows.len(), 2, "{lows:?}");
        assert!((lows[0].0 - 0.3).abs() < 0.02 && (lows[0].1 - 10.0).abs() < 0.1);
        assert!((lows[1].0 - 0.7).abs() < 0.02 && (lows[1].1 - 14.0).abs() < 0.1);
    }

    #[test]
    fn corners_are_numbered_round_the_reference_lap() {
        let (r, v) = (100.0, 20.0);
        let period = 2.0 * std::f64::consts::PI * r / v;
        let fixes = circle(r, v, 2.5);
        let counter: Vec<(i64, f64)> = (0..(2.5 * period * 2.0) as i64)
            .map(|k| ((k as f64 / 2.0 * 1e6) as i64, (k as f64 / 2.0 / period).floor()))
            .collect();
        let s = analyse(&fixes, &counter, &[]);
        // Speed dips a quarter and three quarters of the way round.
        let speed: Vec<(i64, f64)> = fixes
            .iter()
            .map(|f| {
                let ph = (f.0 as f64 / 1e6 / period).fract();
                let dip = |c: f64| 8.0 * (-((ph - c) / 0.03).powi(2)).exp();
                (f.0, 20.0 - dip(0.25) - dip(0.75))
            })
            .collect();
        let c = corners(&s, &speed);
        assert_eq!(c.len(), 2, "{c:?}");
        assert!((c[0].0 - 0.25).abs() < 0.03 && (c[1].0 - 0.75).abs() < 0.03, "{c:?}");
        // A quarter of the way round a circle that starts at angle 0 is at angle 90 degrees.
        assert!((c[0].1[1] - -84.0) > 0.0009, "{c:?}");
    }
}
