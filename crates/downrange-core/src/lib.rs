//! Downrange core: everything the daemon and the UI must agree on.
//!
//! No threads, no sockets, no clocks in this crate. Every function here is
//! deterministic, which is what makes replay reproducible and tests cheap.

pub mod analysis;
pub mod asrun;
pub mod calib;
pub mod clock;
pub mod crc;
pub mod decimate;
pub mod expr;
pub mod hist;
pub mod ipc;
pub mod limits;
pub mod nmea;
pub mod schema;
pub mod store;
pub mod system;
pub mod units;
pub mod version;
pub mod wire;

/// Index into the mission's channel table. Assigned in schema order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ChannelId(pub u16);

/// Per-sample quality bits. 0 means good.
pub mod quality {
    /// Decoded value is NaN or infinite.
    pub const NON_FINITE: u8 = 1 << 0;
    /// At least one packet was missing immediately before this sample.
    pub const AFTER_GAP: u8 = 1 << 1;
    /// First samples after a vehicle clock reset. Their position on the time axis
    /// was aligned with the host clock and is only as good as that alignment.
    pub const EPOCH_START: u8 = 1 << 2;
}

/// FNV-1a 64-bit running digest of every decoded sample.
/// Live decode and replay decode of the same recording must produce the same value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Digest(pub u64);

impl Default for Digest {
    fn default() -> Self {
        Digest(0xcbf2_9ce4_8422_2325)
    }
}

impl Digest {
    #[inline]
    fn eat(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 ^= *b as u64;
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    #[inline]
    pub fn sample(&mut self, ch: ChannelId, t_us: i64, v: f64, q: u8) {
        self.eat(&ch.0.to_le_bytes());
        self.eat(&t_us.to_le_bytes());
        self.eat(&v.to_bits().to_le_bytes());
        self.eat(&[q]);
    }
}
