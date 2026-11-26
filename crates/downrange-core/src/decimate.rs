//! Min/max decimation for line plots.
//!
//! A plot that is W pixels wide cannot show more than W columns. For each
//! column we keep the first, minimum, maximum and last sample, in time order.
//! Every extreme value in the data stays visible at any zoom level. This is
//! the property plain subsampling (every Nth point) does not have.
//!
//! Output size is at most 4 points per column regardless of input size.

use crate::store::ChannelRing;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Decimated {
    /// Polyline segments as [time_seconds, value]. A new segment starts after a
    /// time gap or a non-finite value, so missing data is drawn as a break
    /// instead of a straight line across the hole.
    pub segments: Vec<Vec<[f64; 2]>>,
    /// Samples examined.
    pub samples_in: usize,
    /// Non-finite samples skipped.
    pub non_finite: usize,
    /// Gaps detected (each one starts a new segment).
    pub gaps: usize,
}

impl Decimated {
    pub fn points_out(&self) -> usize {
        self.segments.iter().map(|s| s.len()).sum()
    }
}

struct Col {
    idx: i64,
    first: (i64, f64),
    min: (i64, f64),
    max: (i64, f64),
    last: (i64, f64),
}

fn flush(col: &mut Option<Col>, seg: &mut Vec<[f64; 2]>) {
    if let Some(c) = col.take() {
        let mut pts = [c.first, c.min, c.max, c.last];
        // Emit in time order. Stable sort keeps first..last for equal times.
        pts.sort_by_key(|p| p.0);
        let mut prev: Option<(i64, f64)> = None;
        for p in pts {
            if prev != Some(p) {
                seg.push([p.0 as f64 * 1e-6, p.1]);
                prev = Some(p);
            }
        }
    }
}

/// Decimate the samples of `ring` with time in `[t0_us, t1_us]` into `columns` pixel columns.
///
/// `gap_us`: a spacing between consecutive samples larger than this breaks the line.
/// Pass `i64::MAX` to disable gap detection.
pub fn minmax(ring: &ChannelRing, t0_us: i64, t1_us: i64, columns: usize, gap_us: i64) -> Decimated {
    let mut out = Decimated::default();
    if columns == 0 || t1_us <= t0_us {
        return out;
    }
    let from = ring.lower_bound(t0_us);
    let to = ring.lower_bound(t1_us.saturating_add(1));
    let (_, chunks) = ring.range(from, to);
    let span = (t1_us - t0_us) as i128;
    let mut seg: Vec<[f64; 2]> = Vec::new();
    let mut col: Option<Col> = None;
    let mut prev_t: Option<i64> = None;
    for ch in chunks {
        for (&t, &v) in ch.t.iter().zip(ch.v.iter()) {
            out.samples_in += 1;
            let broken = prev_t.is_some_and(|p| t - p > gap_us);
            prev_t = Some(t);
            if broken || !v.is_finite() {
                flush(&mut col, &mut seg);
                if !seg.is_empty() {
                    out.segments.push(std::mem::take(&mut seg));
                }
                if broken {
                    out.gaps += 1;
                }
                if !v.is_finite() {
                    out.non_finite += 1;
                    continue;
                }
            }
            let idx = (((t - t0_us) as i128 * columns as i128) / span).min(columns as i128 - 1) as i64;
            match &mut col {
                Some(c) if c.idx == idx => {
                    if v < c.min.1 {
                        c.min = (t, v);
                    }
                    if v > c.max.1 {
                        c.max = (t, v);
                    }
                    c.last = (t, v);
                }
                _ => {
                    flush(&mut col, &mut seg);
                    col = Some(Col {
                        idx,
                        first: (t, v),
                        min: (t, v),
                        max: (t, v),
                        last: (t, v),
                    });
                }
            }
        }
    }
    flush(&mut col, &mut seg);
    if !seg.is_empty() {
        out.segments.push(seg);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(n: usize, f: impl Fn(usize) -> f64) -> ChannelRing {
        let mut r = ChannelRing::new(n.max(1));
        for i in 0..n {
            r.push(i as i64 * 1000, f(i), 0);
        }
        r
    }

    #[test]
    fn a_single_sample_spike_survives_any_zoom() {
        // 1,000,000 samples of zero with one spike. 100 pixel columns.
        let n = 1_000_000;
        let r = ring(n, |i| if i == 613_377 { 42.0 } else { 0.0 });
        let d = minmax(&r, 0, n as i64 * 1000, 100, i64::MAX);
        assert_eq!(d.samples_in, n);
        assert!(d.points_out() <= 400);
        let peak = d.segments.iter().flatten().map(|p| p[1]).fold(f64::MIN, f64::max);
        assert_eq!(peak, 42.0);
    }

    #[test]
    fn global_min_and_max_are_exact() {
        let r = ring(50_000, |i| ((i as f64) * 0.37).sin() * (i as f64).sqrt());
        let (_, ch) = r.range(0, u64::MAX);
        let truth_min = ch[0].v.iter().copied().fold(f64::MAX, f64::min);
        let truth_max = ch[0].v.iter().copied().fold(f64::MIN, f64::max);
        for cols in [1, 7, 200, 1920] {
            let d = minmax(&r, 0, 50_000_000, cols, i64::MAX);
            let lo = d.segments.iter().flatten().map(|p| p[1]).fold(f64::MAX, f64::min);
            let hi = d.segments.iter().flatten().map(|p| p[1]).fold(f64::MIN, f64::max);
            assert_eq!((lo, hi), (truth_min, truth_max), "cols={cols}");
        }
    }

    #[test]
    fn output_is_time_ordered() {
        let r = ring(10_000, |i| (i % 17) as f64);
        let d = minmax(&r, 0, 10_000_000, 64, i64::MAX);
        for s in &d.segments {
            assert!(s.windows(2).all(|w| w[0][0] <= w[1][0]));
        }
    }

    #[test]
    fn gaps_and_nans_break_the_line() {
        let mut r = ChannelRing::new(64);
        for i in 0..10 {
            r.push(i * 1000, 1.0, 0);
        }
        for i in 0..10 {
            r.push(500_000 + i * 1000, 2.0, 0); // half-second hole
        }
        r.push(510_000, f64::NAN, 0);
        r.push(511_000, 3.0, 0);
        let d = minmax(&r, 0, 600_000, 600, 5_000);
        assert_eq!(d.gaps, 1);
        assert_eq!(d.non_finite, 1);
        assert_eq!(d.segments.len(), 3);
    }

    #[test]
    fn small_inputs_pass_through_unchanged() {
        let r = ring(5, |i| i as f64);
        let d = minmax(&r, 0, 5000, 1000, i64::MAX);
        assert_eq!(d.segments.len(), 1);
        assert_eq!(d.segments[0].len(), 5);
    }

    #[test]
    fn empty_and_degenerate_queries() {
        let r = ring(100, |i| i as f64);
        assert_eq!(minmax(&r, 10, 10, 100, i64::MAX).points_out(), 0);
        assert_eq!(minmax(&r, 0, 1000, 0, i64::MAX).points_out(), 0);
        assert_eq!(minmax(&r, 10_000_000, 20_000_000, 100, i64::MAX).points_out(), 0);
    }
}
