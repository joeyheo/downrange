//! VTP v0: the Downrange test protocol. One frame per UDP datagram.
//!
//! ```text
//! offset  size  field
//!      0     2  magic          0x56 0x54 ("VT")
//!      2     1  version        0
//!      3     1  packet_id      selects the payload layout in the mission schema
//!      4     4  seq            u32 LE, per link, increments by 1 per frame, wraps
//!      8     8  t_vehicle_us   u64 LE, vehicle clock in microseconds
//!     16     2  payload_len    u16 LE, N
//!     18     N  payload        fields packed little-endian, no padding
//!   18+N     4  crc32          IEEE CRC-32 over bytes [0, 18+N), LE
//! ```
//!
//! VTP exists so the pipeline can be tested end to end. It is not a proposal
//! for a flight protocol. Real links (MAVLink, CCSDS, custom) plug in beside it.

use crate::crc::crc32;

pub const MAGIC: [u8; 2] = *b"VT";
pub const VERSION: u8 = 0;
pub const HEADER_LEN: usize = 18;
pub const TRAILER_LEN: usize = 4;
/// Largest frame the daemon accepts. Fits one Ethernet MTU without IP fragmentation.
pub const MAX_FRAME: usize = 1472;
pub const MAX_PAYLOAD: usize = MAX_FRAME - HEADER_LEN - TRAILER_LEN;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub packet_id: u8,
    pub seq: u32,
    pub t_vehicle_us: u64,
    pub payload_len: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireError {
    TooShort { len: usize },
    BadMagic,
    BadVersion(u8),
    LengthMismatch { declared: usize, actual: usize },
    BadCrc { expected: u32, actual: u32 },
}

impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WireError::TooShort { len } => write!(f, "frame too short ({len} bytes)"),
            WireError::BadMagic => write!(f, "bad magic"),
            WireError::BadVersion(v) => write!(f, "unsupported version {v}"),
            WireError::LengthMismatch { declared, actual } => {
                write!(f, "length mismatch (header says {declared}, frame carries {actual})")
            }
            WireError::BadCrc { expected, actual } => {
                write!(f, "crc mismatch (frame {expected:#010x}, computed {actual:#010x})")
            }
        }
    }
}

impl std::error::Error for WireError {}

/// Append one encoded frame to `out`. Panics if the payload exceeds `MAX_PAYLOAD`
/// (a programming error in the sender, not a runtime condition).
pub fn encode(packet_id: u8, seq: u32, t_vehicle_us: u64, payload: &[u8], out: &mut Vec<u8>) {
    assert!(payload.len() <= MAX_PAYLOAD, "payload too large for one VTP frame");
    let start = out.len();
    out.extend_from_slice(&MAGIC);
    out.push(VERSION);
    out.push(packet_id);
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(&t_vehicle_us.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    out.extend_from_slice(payload);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_le_bytes());
}

/// Validate a frame and return its header and payload. Never panics on any input.
pub fn parse(frame: &[u8]) -> Result<(Header, &[u8]), WireError> {
    if frame.len() < HEADER_LEN + TRAILER_LEN {
        return Err(WireError::TooShort { len: frame.len() });
    }
    if frame[0..2] != MAGIC {
        return Err(WireError::BadMagic);
    }
    if frame[2] != VERSION {
        return Err(WireError::BadVersion(frame[2]));
    }
    let payload_len = u16::from_le_bytes([frame[16], frame[17]]) as usize;
    let actual = frame.len() - HEADER_LEN - TRAILER_LEN;
    if payload_len != actual {
        return Err(WireError::LengthMismatch {
            declared: payload_len,
            actual,
        });
    }
    let body_end = HEADER_LEN + payload_len;
    let expected = u32::from_le_bytes(frame[body_end..body_end + 4].try_into().unwrap());
    let computed = crc32(&frame[..body_end]);
    if expected != computed {
        return Err(WireError::BadCrc { expected, actual: computed });
    }
    let header = Header {
        packet_id: frame[3],
        seq: u32::from_le_bytes(frame[4..8].try_into().unwrap()),
        t_vehicle_us: u64::from_le_bytes(frame[8..16].try_into().unwrap()),
        payload_len: payload_len as u16,
    };
    Ok((header, &frame[HEADER_LEN..body_end]))
}

/// Tracks the per-link sequence counter. Gaps are evidence of loss upstream of
/// the daemon (radio, network, kernel buffer). The daemon cannot recover them.
#[derive(Debug, Default, Clone)]
pub struct SeqTracker {
    next: Option<u32>,
    /// Sequence numbers skipped over and not yet seen, oldest first. Bounded by `MISSING_KEPT`.
    missing: std::collections::VecDeque<u32>,
    /// Frames skipped over (sum of forward gaps).
    pub gap_frames: u64,
    /// Number of distinct gap events.
    pub gap_events: u64,
    /// Frames that arrived with a sequence number behind the expected one
    /// (reordered or duplicated).
    pub late_frames: u64,
    /// Late frames that filled a gap: they were reordered, not lost.
    pub recovered_frames: u64,
    /// Late frames whose sequence number was not missing: a second copy of a frame already seen,
    /// or a frame older than the tracker remembers.
    pub duplicate_frames: u64,
}

/// How many missing sequence numbers are remembered so a late arrival can be told from a duplicate.
/// A gap older than this stays counted as lost even if its frames turn up later.
pub const MISSING_KEPT: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeqStatus {
    InOrder,
    /// `n` frames are missing before this one.
    Gap(u32),
    Late,
}

impl SeqTracker {
    pub fn observe(&mut self, seq: u32) -> SeqStatus {
        let Some(next) = self.next else {
            self.next = Some(seq.wrapping_add(1));
            return SeqStatus::InOrder;
        };
        let ahead = seq.wrapping_sub(next);
        if ahead == 0 {
            self.next = Some(seq.wrapping_add(1));
            SeqStatus::InOrder
        } else if ahead < 0x8000_0000 {
            self.gap_frames += ahead as u64;
            self.gap_events += 1;
            // Remember what is missing. For a huge gap only the newest numbers can be remembered.
            let keep = (ahead as usize).min(MISSING_KEPT);
            for k in (ahead - keep as u32)..ahead {
                if self.missing.len() == MISSING_KEPT {
                    self.missing.pop_front();
                }
                self.missing.push_back(next.wrapping_add(k));
            }
            self.next = Some(seq.wrapping_add(1));
            SeqStatus::Gap(ahead)
        } else {
            self.late_frames += 1;
            match self.missing.iter().position(|m| *m == seq) {
                Some(i) => {
                    self.missing.remove(i);
                    self.recovered_frames += 1;
                }
                None => self.duplicate_frames += 1,
            }
            SeqStatus::Late
        }
    }

    /// Forget the expected sequence number, keep the counters. Used when the sender restarts.
    pub fn restart(&mut self) {
        self.next = None;
        self.missing.clear();
    }

    /// Sequence numbers that never arrived in a valid frame: gaps minus the frames that filled one
    /// later. A duplicate does not hide a loss. Frames that arrived but failed their CRC are in
    /// here too, because their sequence number could not be trusted.
    pub fn lost_estimate(&self) -> u64 {
        self.gap_frames - self.recovered_frames
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(payload: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        encode(7, 42, 1_234_567, payload, &mut v);
        v
    }

    #[test]
    fn round_trip() {
        let f = frame(&[1, 2, 3, 4, 5]);
        let (h, p) = parse(&f).unwrap();
        assert_eq!(
            h,
            Header {
                packet_id: 7,
                seq: 42,
                t_vehicle_us: 1_234_567,
                payload_len: 5
            }
        );
        assert_eq!(p, &[1, 2, 3, 4, 5]);
    }

    #[test]
    fn empty_payload_is_valid() {
        let f = frame(&[]);
        assert_eq!(f.len(), HEADER_LEN + TRAILER_LEN);
        assert!(parse(&f).is_ok());
    }

    #[test]
    fn every_single_bit_flip_is_rejected() {
        let f = frame(&[0xDE, 0xAD, 0xBE, 0xEF, 0x00, 0x11, 0x22]);
        for byte in 0..f.len() {
            for bit in 0..8 {
                let mut g = f.clone();
                g[byte] ^= 1 << bit;
                assert!(parse(&g).is_err(), "flip at byte {byte} bit {bit} was accepted");
            }
        }
    }

    #[test]
    fn every_truncation_is_rejected() {
        let f = frame(&[9; 40]);
        for n in 0..f.len() {
            assert!(parse(&f[..n]).is_err(), "truncation to {n} bytes was accepted");
        }
    }

    #[test]
    fn trailing_garbage_is_rejected() {
        let mut f = frame(&[1, 2, 3]);
        f.push(0);
        assert!(matches!(parse(&f), Err(WireError::LengthMismatch { .. })));
    }

    #[test]
    fn arbitrary_bytes_never_panic() {
        // Cheap deterministic fuzz: 200k pseudo-random buffers through the parser.
        let mut s = 0x9E37_79B9_7F4A_7C15u64;
        let mut buf = [0u8; 96];
        for _ in 0..200_000 {
            for b in buf.iter_mut() {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                *b = s as u8;
            }
            let len = (s >> 32) as usize % buf.len();
            // Half the time, make the magic and version valid to reach deeper checks.
            if s & 1 == 0 && len >= 3 {
                buf[0] = MAGIC[0];
                buf[1] = MAGIC[1];
                buf[2] = VERSION;
            }
            let _ = parse(&buf[..len]);
        }
    }

    #[test]
    fn seq_tracking() {
        let mut t = SeqTracker::default();
        assert_eq!(t.observe(10), SeqStatus::InOrder);
        assert_eq!(t.observe(11), SeqStatus::InOrder);
        assert_eq!(t.observe(14), SeqStatus::Gap(2));
        assert_eq!(t.observe(12), SeqStatus::Late);
        assert_eq!(t.observe(15), SeqStatus::InOrder);
        assert_eq!(t.gap_frames, 2);
        assert_eq!(t.late_frames, 1);
        assert_eq!(t.lost_estimate(), 1);
        assert_eq!((t.recovered_frames, t.duplicate_frames), (1, 0));
        // A second copy of a frame already seen is a duplicate. It must not hide the loss of 13.
        assert_eq!(t.observe(12), SeqStatus::Late);
        assert_eq!(t.observe(15), SeqStatus::Late);
        assert_eq!((t.recovered_frames, t.duplicate_frames), (1, 2));
        assert_eq!(t.lost_estimate(), 1);
        // 13 finally arrives.
        assert_eq!(t.observe(13), SeqStatus::Late);
        assert_eq!(t.lost_estimate(), 0);
    }

    #[test]
    fn seq_wraps() {
        let mut t = SeqTracker::default();
        assert_eq!(t.observe(u32::MAX), SeqStatus::InOrder);
        assert_eq!(t.observe(0), SeqStatus::InOrder);
        assert_eq!(t.observe(1), SeqStatus::InOrder);
        assert_eq!(t.gap_frames, 0);
    }
}
