//! Vehicle clock tracking: counter wrap, clock reset, drift.
//!
//! The vehicle timestamp in each frame is whatever the flight computer counted.
//! It can wrap (a 32-bit microsecond counter wraps every 71.6 minutes) and it
//! restarts from zero when the flight computer reboots. The store needs one
//! time axis that only moves forward. This module maps raw vehicle time onto
//! that axis and says how.
//!
//! * **Wrap**: only if the mission declares the counter width. Unwrapped exactly.
//! * **Reset**: a backward jump larger than the threshold, confirmed by 3 frames
//!   in a row. A new clock epoch starts. The new epoch is placed on the axis using
//!   the host clock: aligned time continues by the host time that elapsed across
//!   the reset. That alignment is an estimate. Samples at an epoch start are flagged.
//! * **Late frame**: a backward jump that is not confirmed. Left alone.
//!
//! The raw vehicle timestamp is never modified in the recording.
//!
//! All inputs are (raw vehicle time, receive time). No clock is read here, so a
//! replayed recording produces the same epochs as the live run.

/// Frames far behind the newest time that must agree before a reset is declared.
pub const RESET_CONFIRM_FRAMES: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockVerdict {
    /// Time on the aligned axis, microseconds.
    Aligned(i64),
    /// Far behind the newest time. Might be the start of a reset, might be a stray old frame.
    /// The caller should hold the frame and offer the next one.
    Held,
    /// A reset is confirmed. The held frames and this one belong to the new epoch.
    /// Re-align each held frame with [`ClockTracker::align`].
    Reset { aligned: i64, epoch: u32 },
    /// The held frames turned out to be stray. Re-align them with [`ClockTracker::align`];
    /// they will be older than the newest sample.
    Released { aligned: i64 },
}

#[derive(Debug, Clone)]
pub struct ClockTracker {
    modulus: Option<u64>,
    reset_us: i64,
    /// Added to the raw counter to undo wraps.
    wrap_base: u64,
    last_raw: Option<u64>,
    /// Added to the unwrapped counter to place it on the aligned axis.
    offset: i64,
    newest: Option<(i64, u64)>,
    epoch_start: Option<(i64, u64)>,
    pending: u8,
    pending_first: Option<(u64, u64)>,
    pending_last_raw: u64,
    pub epoch: u32,
    pub wraps: u32,
}

impl ClockTracker {
    /// `wrap_us`: the vehicle counter's wrap period in microseconds, if it wraps.
    /// 2^32 for a 32-bit microsecond counter, 2^32 * 1000 for a 32-bit millisecond counter.
    pub fn new(wrap_us: Option<u64>, reset_us: i64) -> Self {
        ClockTracker {
            modulus: wrap_us.filter(|m| *m > 0),
            reset_us: reset_us.max(1),
            wrap_base: 0,
            last_raw: None,
            offset: 0,
            newest: None,
            epoch_start: None,
            pending: 0,
            pending_first: None,
            pending_last_raw: 0,
            epoch: 0,
            wraps: 0,
        }
    }

    fn unwrap_raw(&self, raw: u64) -> (u64, bool) {
        let Some(m) = self.modulus else { return (raw, false) };
        let raw = raw % m;
        let Some(last) = self.last_raw else {
            return (self.wrap_base + raw, false);
        };
        // A wrap looks like: the counter was near the top, now it is near the bottom.
        let edge = (self.reset_us as u64).max(10_000_000).min(m / 4);
        if last > m - edge && raw < edge {
            return (self.wrap_base + m + raw, true);
        }
        // A late frame from just before a wrap that already happened.
        if self.wrap_base >= m && last < edge && raw > m - edge {
            return (self.wrap_base - m + raw, false);
        }
        (self.wrap_base + raw, false)
    }

    /// Aligned time for a raw timestamp under the current epoch, without changing any state.
    pub fn align(&self, raw_us: u64) -> i64 {
        let (u, _) = self.unwrap_raw(raw_us);
        (u.min(i64::MAX as u64) as i64).saturating_add(self.offset)
    }

    pub fn observe(&mut self, raw_us: u64, rx_ns: u64) -> ClockVerdict {
        let (u, wrapped) = self.unwrap_raw(raw_us);
        let aligned = (u.min(i64::MAX as u64) as i64).saturating_add(self.offset);
        let Some((newest, _)) = self.newest else {
            self.accept(raw_us, u, wrapped, aligned, rx_ns);
            self.epoch_start = Some((aligned, rx_ns));
            return ClockVerdict::Aligned(aligned);
        };
        if newest - aligned <= self.reset_us {
            let had_pending = self.pending > 0;
            self.pending = 0;
            self.pending_first = None;
            self.accept(raw_us, u, wrapped, aligned, rx_ns);
            return if had_pending {
                ClockVerdict::Released { aligned }
            } else {
                ClockVerdict::Aligned(aligned)
            };
        }
        // Far behind. Count it toward a reset if it continues the previous candidate.
        let continues = self.pending > 0
            && raw_us + (self.reset_us as u64) >= self.pending_last_raw
            && raw_us <= self.pending_last_raw + 10 * self.reset_us as u64;
        if continues {
            self.pending += 1;
        } else {
            self.pending = 1;
            self.pending_first = Some((raw_us, rx_ns));
        }
        self.pending_last_raw = raw_us;
        if self.pending < RESET_CONFIRM_FRAMES {
            return ClockVerdict::Held;
        }
        // Confirmed. Place the first frame of the new epoch after the newest old sample,
        // separated by the host time that passed between them.
        let (first_raw, first_rx) = self.pending_first.take().unwrap_or((raw_us, rx_ns));
        let (newest_t, newest_rx) = self.newest.unwrap_or((0, first_rx));
        let host_gap_us = (first_rx.saturating_sub(newest_rx) / 1000) as i64;
        let target = newest_t.saturating_add(host_gap_us.max(1));
        self.wrap_base = 0;
        self.last_raw = None;
        let first_u = self.modulus.map_or(first_raw, |m| first_raw % m);
        self.offset = target - first_u.min(i64::MAX as u64) as i64;
        self.epoch += 1;
        self.pending = 0;
        let (u, _) = self.unwrap_raw(raw_us);
        let aligned = (u.min(i64::MAX as u64) as i64).saturating_add(self.offset);
        self.epoch_start = Some((target, first_rx));
        self.newest = None;
        self.accept(raw_us, u, false, aligned, rx_ns);
        ClockVerdict::Reset { aligned, epoch: self.epoch }
    }

    fn accept(&mut self, raw: u64, u: u64, wrapped: bool, aligned: i64, rx_ns: u64) {
        if wrapped {
            if let Some(m) = self.modulus {
                self.wrap_base += m;
                self.wraps += 1;
            }
        }
        if self.newest.is_none_or(|(n, _)| aligned >= n) {
            self.newest = Some((aligned, rx_ns));
            self.last_raw = Some(self.modulus.map_or(raw, |m| raw % m));
            let _ = u;
        }
    }

    /// Vehicle clock rate relative to the host clock over the current epoch, in parts per billion.
    /// Positive means the vehicle clock runs fast. None until 5 s of the epoch have been seen.
    pub fn drift_ppb(&self) -> Option<i64> {
        let (t0, rx0) = self.epoch_start?;
        let (t1, rx1) = self.newest?;
        let host_ns = rx1.checked_sub(rx0)? as i128;
        if host_ns < 5_000_000_000 {
            return None;
        }
        let vehicle_ns = (t1 - t0) as i128 * 1000;
        Some(((vehicle_ns - host_ns) * 1_000_000_000 / host_ns) as i64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ClockVerdict::*;

    const MS: u64 = 1_000;
    const S: u64 = 1_000_000;

    fn tracker() -> ClockTracker {
        ClockTracker::new(None, 1_000_000)
    }

    #[test]
    fn steady_time_passes_through_unchanged() {
        let mut c = tracker();
        for i in 0..1000u64 {
            assert_eq!(c.observe(i * 10 * MS, i * 10_000_000), Aligned((i * 10 * MS) as i64));
        }
        assert_eq!((c.epoch, c.wraps), (0, 0));
    }

    #[test]
    fn a_reboot_starts_a_new_epoch_and_time_keeps_moving_forward() {
        let mut c = tracker();
        // 100 s of flight, last frame received at host t = 100 s.
        for i in 0..=1000u64 {
            c.observe(i * 100 * MS, i * 100_000_000);
        }
        // The flight computer reboots. 2.5 s later (host time) it sends t = 0, 10 ms, 20 ms...
        let host = |k: u64| 102_500_000_000 + k * 10_000_000;
        assert_eq!(c.observe(0, host(0)), Held);
        assert_eq!(c.observe(10 * MS, host(1)), Held);
        let Reset { aligned, epoch } = c.observe(20 * MS, host(2)) else {
            panic!("expected reset")
        };
        assert_eq!(epoch, 1);
        // First frame of the new epoch lands 2.5 s after the last old sample: 102.5 s.
        assert_eq!(c.align(0), 102_500_000);
        assert_eq!(c.align(10 * MS), 102_510_000);
        assert_eq!(aligned, 102_520_000);
        // And normal service resumes.
        assert_eq!(c.observe(30 * MS, host(3)), Aligned(102_530_000));
        assert_eq!(c.epoch, 1);
    }

    #[test]
    fn a_single_stray_old_frame_is_not_a_reset() {
        let mut c = tracker();
        for i in 0..500u64 {
            c.observe(i * 10 * MS, i * 10_000_000);
        }
        assert_eq!(c.observe(3 * MS, 5_000_000_000), Held);
        // The next frame is normal, so the held one was a straggler.
        assert_eq!(c.observe(5_000 * MS, 5_010_000_000), Released { aligned: 5_000_000 });
        assert_eq!(c.align(3 * MS), 3_000);
        assert_eq!(c.epoch, 0);
        // Two strays, far apart in vehicle time, never add up to a reset.
        assert_eq!(c.observe(7 * MS, 5_020_000_000), Held);
        assert_eq!(c.observe(4_000_000 * MS, 5_030_000_000), Released { aligned: 4_000_000_000 });
        assert_eq!(c.epoch, 0);
    }

    #[test]
    fn small_reordering_is_left_alone() {
        let mut c = tracker();
        c.observe(10 * S, 0);
        // 400 ms older than the newest: inside the 1 s threshold.
        assert_eq!(c.observe(10 * S - 400 * MS, 1_000_000), Aligned(9_600_000));
        assert_eq!(c.observe(10 * S + 10 * MS, 2_000_000), Aligned(10_010_000));
        assert_eq!(c.epoch, 0);
    }

    #[test]
    fn a_32_bit_counter_wrap_is_unwrapped_exactly() {
        let mut c = ClockTracker::new(Some(1 << 32), 1_000_000);
        let m = 1u64 << 32;
        let start = m - 50 * MS;
        let mut expect = start as i64;
        for i in 0..20u64 {
            let raw = (start + i * 10 * MS) % m;
            assert_eq!(c.observe(raw, i * 10_000_000), Aligned(expect), "frame {i}");
            expect += 10_000;
        }
        assert_eq!((c.wraps, c.epoch), (1, 0));
        // A frame from just before the wrap, arriving late, still maps before it.
        assert_eq!(c.align(m - 5 * MS), (m - 5 * MS) as i64);
        // Second wrap.
        let mut c2 = c.clone();
        for i in 0..430_000u64 {
            c2.observe((start + 200 * MS + i * 10_000 * MS) % m, 200_000_000 + i * 10_000_000_000);
        }
        assert_eq!(c2.epoch, 0);
        assert!(c2.wraps >= 2);
    }

    #[test]
    fn a_reset_of_a_wrapping_counter_is_a_reset_not_a_wrap() {
        let mut c = ClockTracker::new(Some(1 << 32), 1_000_000);
        // Counter is mid-range (1,000 s), nowhere near the top, then drops to zero.
        for i in 0..100u64 {
            c.observe(1000 * S + i * 10 * MS, i * 10_000_000);
        }
        assert_eq!(c.observe(0, 3_000_000_000), Held);
        assert_eq!(c.observe(10 * MS, 3_010_000_000), Held);
        assert!(matches!(c.observe(20 * MS, 3_020_000_000), Reset { epoch: 1, .. }));
        assert_eq!(c.wraps, 0);
    }

    #[test]
    fn drift_is_measured_and_never_mistaken_for_a_reset() {
        // Vehicle clock runs 200 ppm fast for 60 s.
        let mut c = tracker();
        for i in 0..6000u64 {
            let host_ns = i * 10_000_000;
            let vehicle_us = (host_ns as f64 / 1000.0 * 1.000_2) as u64;
            assert!(matches!(c.observe(vehicle_us, host_ns), Aligned(_)));
        }
        let ppb = c.drift_ppb().unwrap();
        assert!((ppb - 200_000).abs() < 2_000, "drift {ppb} ppb");
        assert_eq!(c.epoch, 0);
        // Slow clock.
        let mut c = tracker();
        for i in 0..6000u64 {
            let host_ns = i * 10_000_000;
            c.observe((host_ns as f64 / 1000.0 * 0.999_5) as u64, host_ns);
        }
        assert!((c.drift_ppb().unwrap() + 500_000).abs() < 2_000);
        assert!(tracker().drift_ppb().is_none());
    }

    #[test]
    fn a_millisecond_counter_wraps_at_a_period_that_is_not_a_power_of_two_in_microseconds() {
        // uint32 milliseconds: wraps every 2^32 ms = 4,294,967,296,000 us (49.7 days).
        let m = (1u64 << 32) * 1000;
        let mut c = ClockTracker::new(Some(m), 1_000_000);
        let start = m - 100 * MS;
        let mut expect = start as i64;
        for i in 0..30u64 {
            assert_eq!(c.observe((start + i * 20 * MS) % m, i * 20_000_000), Aligned(expect), "frame {i}");
            expect += 20_000;
        }
        assert_eq!((c.wraps, c.epoch), (1, 0));
    }

    #[test]
    fn two_resets_in_a_row() {
        let mut c = tracker();
        let mut host = 0u64;
        let mut last_aligned = -1i64;
        for epoch in 0..3u32 {
            for i in 0..300u64 {
                host += 10_000_000;
                match c.observe(i * 10 * MS, host) {
                    Aligned(a) | Reset { aligned: a, .. } => {
                        assert!(a > last_aligned, "time went backwards at epoch {epoch} frame {i}");
                        last_aligned = a;
                    }
                    Held => assert!(epoch > 0 && i < 2),
                    Released { .. } => panic!("unexpected release"),
                }
            }
            host += 3_000_000_000;
        }
        assert_eq!(c.epoch, 2);
    }
}
