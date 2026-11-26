//! Bounded per-channel storage. Fixed capacity, allocated once, oldest samples overwritten.
//!
//! Columnar: time, value and quality live in separate arrays, so a plot that
//! scans values touches 8 bytes per sample instead of a whole struct.
//!
//! Every sample has a global index (`head` counts all samples ever appended).
//! Readers keep a cursor. If a reader falls further behind than the capacity,
//! the samples it missed are gone from memory and the reader is told how many.

use crate::ChannelId;

pub struct ChannelRing {
    t: Vec<i64>,
    v: Vec<f64>,
    q: Vec<u8>,
    cap: usize,
    head: u64,
}

/// A contiguous run of samples, borrowed from the ring. At most two per query
/// because the ring wraps.
#[derive(Debug, Clone, Copy)]
pub struct Chunk<'a> {
    pub t: &'a [i64],
    pub v: &'a [f64],
    pub q: &'a [u8],
}

impl ChannelRing {
    /// A ring that will hold up to `capacity` samples. Allocates nothing until the
    /// first sample arrives. A channel that never reports costs no sample memory.
    pub fn new(capacity: usize) -> Self {
        assert!(capacity > 0);
        ChannelRing {
            t: Vec::new(),
            v: Vec::new(),
            q: Vec::new(),
            cap: capacity,
            head: 0,
        }
    }

    pub fn capacity(&self) -> usize {
        self.cap
    }

    /// Bytes of sample storage reserved for this channel: zero until its first sample, its full
    /// capacity afterwards. How much of that is resident is up to the operating system.
    pub fn allocated_bytes(&self) -> usize {
        self.t.capacity() * 8 + self.v.capacity() * 8 + self.q.capacity()
    }

    /// Total samples ever appended. Also the index the next sample will get.
    pub fn head(&self) -> u64 {
        self.head
    }

    pub fn len(&self) -> usize {
        self.head.min(self.capacity() as u64) as usize
    }

    pub fn is_empty(&self) -> bool {
        self.head == 0
    }

    /// Index of the oldest sample still in memory.
    pub fn first(&self) -> u64 {
        self.head - self.len() as u64
    }

    #[inline]
    pub fn push(&mut self, t_us: i64, v: f64, q: u8) {
        let len = self.t.len();
        if len < self.cap {
            // Still filling: append. The first sample reserves the whole capacity in one step, without
            // zeroing it, so the operating system hands out pages only as samples land on them and no
            // sample ever waits for a reallocation. (Growing by doubling was measured: when 500 channels
            // doubled together the worst socket-to-stored latency went from 4 ms to about 50 ms.)
            if len == self.t.capacity() {
                let add = self.cap - len;
                self.t.reserve_exact(add);
                self.v.reserve_exact(add);
                self.q.reserve_exact(add);
            }
            self.t.push(t_us);
            self.v.push(v);
            self.q.push(q);
        } else {
            let i = (self.head % self.cap as u64) as usize;
            self.t[i] = t_us;
            self.v[i] = v;
            self.q[i] = q;
        }
        self.head += 1;
    }

    pub fn get(&self, index: u64) -> Option<(i64, f64, u8)> {
        if index < self.first() || index >= self.head {
            return None;
        }
        let i = (index % self.capacity() as u64) as usize;
        Some((self.t[i], self.v[i], self.q[i]))
    }

    pub fn latest(&self) -> Option<(i64, f64, u8)> {
        self.head.checked_sub(1).and_then(|i| self.get(i))
    }

    pub fn latest_time(&self) -> Option<i64> {
        self.latest().map(|s| s.0)
    }

    /// Borrow samples with index in `[from, to)`, clamped to what is in memory.
    /// Returns the clamped start index and up to two chunks in index order.
    pub fn range(&self, from: u64, to: u64) -> (u64, [Chunk<'_>; 2]) {
        let from = from.max(self.first());
        let to = to.min(self.head);
        let empty = Chunk { t: &[], v: &[], q: &[] };
        if from >= to {
            return (from.min(self.head), [empty, empty]);
        }
        let cap = self.capacity() as u64;
        let a = (from % cap) as usize;
        let n = (to - from) as usize;
        let first_n = n.min(self.t.len() - a);
        let c1 = Chunk {
            t: &self.t[a..a + first_n],
            v: &self.v[a..a + first_n],
            q: &self.q[a..a + first_n],
        };
        let rest = n - first_n;
        let c2 = Chunk {
            t: &self.t[..rest],
            v: &self.v[..rest],
            q: &self.q[..rest],
        };
        (from, [c1, c2])
    }

    /// First index whose time is >= `t_us`. Requires times to be non-decreasing,
    /// which the decoder enforces by not storing late samples.
    pub fn lower_bound(&self, t_us: i64) -> u64 {
        let (mut lo, mut hi) = (self.first(), self.head);
        let cap = self.capacity() as u64;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.t[(mid % cap) as usize] < t_us {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }
}

pub struct ChannelStore {
    rings: Vec<ChannelRing>,
}

impl ChannelStore {
    pub fn new(channels: usize, capacity: usize) -> Self {
        ChannelStore {
            rings: (0..channels).map(|_| ChannelRing::new(capacity)).collect(),
        }
    }

    /// One ring per entry, each with its own capacity.
    pub fn with_capacities(capacities: &[usize]) -> Self {
        ChannelStore {
            rings: capacities.iter().map(|c| ChannelRing::new(*c)).collect(),
        }
    }

    /// Bytes of sample storage currently allocated across all channels.
    pub fn allocated_bytes(&self) -> usize {
        self.rings.iter().map(|r| r.allocated_bytes()).sum()
    }

    /// Samples overwritten so far across all channels because their buffer was full.
    pub fn evicted(&self) -> u64 {
        self.rings.iter().map(|r| r.first()).sum()
    }

    pub fn channels(&self) -> usize {
        self.rings.len()
    }

    pub fn ring(&self, ch: ChannelId) -> &ChannelRing {
        &self.rings[ch.0 as usize]
    }

    pub fn ring_mut(&mut self, ch: ChannelId) -> &mut ChannelRing {
        &mut self.rings[ch.0 as usize]
    }

    pub fn rings(&self) -> impl Iterator<Item = (ChannelId, &ChannelRing)> {
        self.rings.iter().enumerate().map(|(i, r)| (ChannelId(i as u16), r))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overwrites_oldest_and_keeps_indices() {
        let mut r = ChannelRing::new(4);
        for i in 0..10 {
            r.push(i * 10, i as f64, 0);
        }
        assert_eq!(r.len(), 4);
        assert_eq!(r.first(), 6);
        assert_eq!(r.head(), 10);
        assert_eq!(r.get(5), None);
        assert_eq!(r.get(6), Some((60, 6.0, 0)));
        assert_eq!(r.latest(), Some((90, 9.0, 0)));
        assert_eq!(r.get(10), None);
    }

    #[test]
    fn allocation_is_lazy_and_bounded_by_capacity() {
        let mut r = ChannelRing::new(1000);
        assert_eq!(r.allocated_bytes(), 0, "an idle channel must cost no sample memory");
        r.push(1, 1.0, 0);
        assert_eq!(r.allocated_bytes(), 1000 * 17, "the first sample reserves the channel's capacity, once");
        for i in 2..5000 {
            r.push(i, i as f64, 0);
        }
        assert_eq!(r.allocated_bytes(), 1000 * 17, "a full ring holds exactly its capacity");
        assert_eq!(r.len(), 1000);
        assert_eq!(r.first(), 3999);
        assert_eq!(r.get(4998), Some((4999, 4999.0, 0)));
        // Contents are right while filling and across the switch from filling to wrapping.
        let mut r = ChannelRing::new(700);
        for i in 0..2000u64 {
            r.push(i as i64, i as f64, 0);
            let first = r.first();
            assert_eq!(r.get(first).unwrap().0, first as i64);
            assert_eq!(r.latest().unwrap().0, i as i64);
            let (start, ch) = r.range(0, u64::MAX);
            assert_eq!(start, first);
            assert_eq!(ch[0].t.len() + ch[1].t.len(), r.len());
        }
    }

    #[test]
    fn range_spans_the_wrap() {
        let mut r = ChannelRing::new(4);
        for i in 0..6 {
            r.push(i, i as f64, 0);
        }
        let (start, chunks) = r.range(0, 100);
        assert_eq!(start, 2);
        let all: Vec<f64> = chunks.iter().flat_map(|c| c.v.iter().copied()).collect();
        assert_eq!(all, vec![2.0, 3.0, 4.0, 5.0]);
        let (start, chunks) = r.range(3, 5);
        assert_eq!(start, 3);
        let all: Vec<i64> = chunks.iter().flat_map(|c| c.t.iter().copied()).collect();
        assert_eq!(all, vec![3, 4]);
        let (_, chunks) = r.range(6, 6);
        assert!(chunks[0].t.is_empty() && chunks[1].t.is_empty());
    }

    #[test]
    fn lower_bound_matches_linear_scan() {
        let mut r = ChannelRing::new(8);
        for i in 0..21 {
            r.push(i * 3, 0.0, 0);
        }
        for t in -2..70 {
            let expect = (r.first()..r.head()).find(|i| r.get(*i).unwrap().0 >= t).unwrap_or(r.head());
            assert_eq!(r.lower_bound(t), expect, "t={t}");
        }
    }
}
