//! Daemon -> client stream. One TCP connection, daemon writes, client reads.
//! There is no client -> daemon message in protocol 1: a client cannot change
//! daemon state, by construction.
//!
//! ```text
//! message := len:u32 LE | kind:u8 | body        (len counts kind + body)
//! kind 1  HELLO     body = JSON `Hello`, sent once after connect
//! kind 2  DATA      body = health (N x u64 LE) | n_blocks:u16 | block*     measured samples
//! kind 3  ESTIMATED body = n_blocks:u16 | block*                           estimated series
//! kind 4  ANALYSIS  body = JSON `AnalysisUpdate`                           predictions, events, transitions
//! block   := channel:u16 | first_index:u64 | skipped:u64 | n:u32
//!            | n x t_us:i64 | n x value:f64 | n x quality:u8
//! ```
//! Measured samples and estimated series travel in different message kinds with
//! different id spaces. A client cannot confuse one for the other by accident.
//! `skipped` is the number of samples that left the daemon's ring before this
//! client read them. A client that sees skipped > 0 knows its view has a hole.

use crate::analysis::{AnalysisInfo, AnalysisUpdate, SeriesInfo};
use crate::schema::ChannelInfo;
use serde::{Deserialize, Serialize};

pub const PROTOCOL: u32 = 4;
pub const KIND_HELLO: u8 = 1;
pub const KIND_DATA: u8 = 2;
pub const KIND_ESTIMATED: u8 = 3;
pub const KIND_ANALYSIS: u8 = 4;
/// Limit state: channels that are not ok, and level changes the client has not seen. JSON.
pub const KIND_ALARMS: u8 = 5;
/// Upper bound on one message. A client rejects anything larger.
pub const MAX_MESSAGE: usize = 64 << 20;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Hello {
    pub protocol: u32,
    pub mission: String,
    pub channels: Vec<ChannelInfo>,
    pub health_fields: Vec<String>,
    /// "live" or "replay"
    pub source: String,
    /// Estimated series the daemon produces. Empty when no analysis module is configured.
    #[serde(default)]
    pub estimated: Vec<SeriesInfo>,
    #[serde(default)]
    pub analysis: Option<AnalysisInfo>,
    /// Version of the daemon binary, for display and bug reports.
    #[serde(default)]
    pub daemon_version: String,
}

macro_rules! health {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {
        /// Daemon health counters. All u64. Sent with every DATA message and logged at 1 Hz.
        #[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
        pub struct Health { $($(#[$doc])* pub $name: u64),* }

        impl Health {
            pub const FIELDS: &'static [&'static str] = &[$(stringify!($name)),*];
            pub fn to_array(&self) -> Vec<u64> { vec![$(self.$name),*] }
            pub fn from_slice(v: &[u64]) -> Health {
                let mut h = Health::default();
                let mut it = v.iter().copied();
                $( if let Some(x) = it.next() { h.$name = x; } )*
                h
            }
        }
    };
}

health! {
    /// Milliseconds since the daemon started.
    uptime_ms,
    /// Datagrams received from the socket.
    rx_frames,
    rx_bytes,
    /// Datagrams larger than MAX_FRAME. Not recorded, not decoded.
    rx_oversize,
    /// Milliseconds since the last datagram. u64::MAX before the first one.
    rx_age_ms,
    /// Socket receive errors other than timeouts.
    rx_errors,
    /// Frames rejected for magic, version or length.
    wire_errors,
    /// Frames rejected for CRC.
    crc_errors,
    /// Frames with an unknown packet id or a payload length the schema does not expect.
    decode_errors,
    /// Sequence numbers that never arrived in a valid frame. Lost before the daemon, or received
    /// but rejected for CRC (those are also in crc_errors).
    seq_lost,
    /// Frames that arrived behind the expected sequence number: reordered or duplicated.
    seq_late,
    /// Late frames that were a second copy of a frame already received.
    seq_dup,
    /// Frames decoded into samples.
    decoded_frames,
    /// Samples appended to the channel store.
    samples,
    /// Samples not stored because their vehicle time was older than the newest stored sample.
    late_samples,
    /// Frames dropped because the decoder queue was full. Still recorded.
    dec_dropped,
    dec_queue,
    /// 0 off, 1 recording, 2 failed.
    rec_state,
    /// Frames written to the recording.
    rec_frames,
    rec_bytes,
    /// Frames dropped because the recorder queue was full. These are lost from the recording.
    rec_dropped,
    /// Write or sync errors.
    rec_errors,
    rec_queue,
    /// Duration of the last flush + fsync, microseconds.
    rec_sync_us,
    queue_capacity,
    /// Socket read to samples stored, nanoseconds, since start.
    lat_p50_ns,
    lat_p95_ns,
    lat_p99_ns,
    lat_max_ns,
    /// Connected clients.
    clients,
    /// Newest sample time on the aligned mission time axis, microseconds.
    t_vehicle_us,
    /// Vehicle clock resets seen. Each one starts a new clock epoch.
    clock_epochs,
    /// Wraps of a narrow vehicle time counter that were unwrapped.
    clock_wraps,
    /// Vehicle clock rate against the host clock in the current epoch, parts per billion, as i64 bits.
    clock_drift_ppb,
    /// Bytes of channel storage currently allocated.
    store_bytes,
    /// Bytes the channel store will use when every buffer is full.
    store_bytes_max,
    /// Samples overwritten in memory because their channel buffer was full. This is retention, not loss:
    /// they were decoded, served to clients and, if recording is on, are in the recording.
    store_evicted,
    /// 0 off, 1 running, 2 failed.
    ana_state,
    /// Samples handed to the analysis module.
    ana_samples,
    /// Samples the analysis module did not get because its queue was full. Decode and recording are unaffected.
    ana_dropped,
    ana_queue,
    ana_events,
    ana_predictions,
    /// Channels currently at warning level and at alarm level.
    alarms_warn,
    alarms_alarm,
    /// Level changes since start.
    alarm_changes,
    /// Socket read to analysis results published, nanoseconds, since start. Live only.
    ana_lat_p50_ns,
    ana_lat_p95_ns,
    ana_lat_p99_ns,
    ana_lat_max_ns,
    /// Time inside one analysis-module call, nanoseconds, since start. Calls that run a prediction are the tail.
    ana_exec_p50_ns,
    ana_exec_p95_ns,
    ana_exec_p99_ns,
    ana_exec_max_ns,
    /// Recording segment files opened so far. More than 1 means recording failed and resumed.
    rec_segments,
    /// Where time comes from: TIME_HOST, TIME_GPS or TIME_GPS_WAITING.
    time_source,
    /// This computer's clock minus GPS UTC, microseconds, as i64 bits. Positive: this computer is ahead.
    /// Only meaningful while time_source is TIME_GPS.
    time_offset_us,
    /// Milliseconds since the GPS last gave a usable time. u64::MAX before the first one.
    time_age_ms,
    /// GPS lines that were unreadable or failed their checksum.
    time_bad,
    /// Camera frames written to the recording, all cameras together.
    cam_frames,
    /// Camera frames that didn't reach the recording: the queue to it was full, or it had failed.
    cam_dropped,
}

/// Every time is this computer's clock. No GPS time source is configured.
pub const TIME_HOST: u64 = 0;
/// A GPS time source is giving time, and time_offset_us says how far this computer is from it.
pub const TIME_GPS: u64 = 1;
/// A GPS time source is configured but has no fix, or has gone quiet.
pub const TIME_GPS_WAITING: u64 = 2;

pub const REC_OFF: u64 = 0;
pub const REC_ON: u64 = 1;
pub const REC_FAILED: u64 = 2;
pub const ANA_OFF: u64 = 0;
pub const ANA_ON: u64 = 1;
pub const ANA_FAILED: u64 = 2;

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub channel: u16,
    pub first_index: u64,
    pub skipped: u64,
    pub t_us: Vec<i64>,
    pub values: Vec<f64>,
    pub quality: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
// Health is a few dozen u64 counters. Boxing it would add an allocation to every DATA message for no benefit.
#[allow(clippy::large_enum_variant)]
pub enum Message {
    Hello(Box<Hello>),
    Data { health: Health, blocks: Vec<Block> },
    Estimated { blocks: Vec<Block> },
    Analysis(AnalysisUpdate),
    Alarms(AlarmUpdate),
}

#[derive(Debug, Clone, PartialEq)]
pub struct IpcError(pub String);

impl std::fmt::Display for IpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ipc: {}", self.0)
    }
}

impl std::error::Error for IpcError {}

/// Incremental writer for a DATA message, so the daemon can copy straight
/// from the ring into the socket buffer without building `Block` values.
pub struct DataWriter<'a> {
    buf: &'a mut Vec<u8>,
    start: usize,
    count_at: usize,
    blocks: u16,
}

impl<'a> DataWriter<'a> {
    pub fn begin(buf: &'a mut Vec<u8>, health: &Health) -> Self {
        Self::start(buf, KIND_DATA, Some(health))
    }

    /// Begin an ESTIMATED message. Same block layout, no health, separate id space.
    pub fn begin_estimated(buf: &'a mut Vec<u8>) -> Self {
        Self::start(buf, KIND_ESTIMATED, None)
    }

    fn start(buf: &'a mut Vec<u8>, kind: u8, health: Option<&Health>) -> Self {
        let start = buf.len();
        buf.extend_from_slice(&[0; 4]);
        buf.push(kind);
        for x in health.map(|h| h.to_array()).unwrap_or_default() {
            buf.extend_from_slice(&x.to_le_bytes());
        }
        let count_at = buf.len();
        buf.extend_from_slice(&[0; 2]);
        DataWriter {
            buf,
            start,
            count_at,
            blocks: 0,
        }
    }

    pub fn block(&mut self, channel: u16, first_index: u64, skipped: u64, chunks: &[crate::store::Chunk<'_>]) {
        let n: usize = chunks.iter().map(|c| c.t.len()).sum();
        self.buf.extend_from_slice(&channel.to_le_bytes());
        self.buf.extend_from_slice(&first_index.to_le_bytes());
        self.buf.extend_from_slice(&skipped.to_le_bytes());
        self.buf.extend_from_slice(&(n as u32).to_le_bytes());
        for c in chunks {
            for t in c.t {
                self.buf.extend_from_slice(&t.to_le_bytes());
            }
        }
        for c in chunks {
            for v in c.v {
                self.buf.extend_from_slice(&v.to_le_bytes());
            }
        }
        for c in chunks {
            self.buf.extend_from_slice(c.q);
        }
        self.blocks += 1;
    }

    pub fn blocks(&self) -> u16 {
        self.blocks
    }

    pub fn finish(self) {
        let len = (self.buf.len() - self.start - 4) as u32;
        self.buf[self.start..self.start + 4].copy_from_slice(&len.to_le_bytes());
        self.buf[self.count_at..self.count_at + 2].copy_from_slice(&self.blocks.to_le_bytes());
    }
}

pub fn encode_analysis(update: &AnalysisUpdate, buf: &mut Vec<u8>) {
    let body = serde_json::to_vec(update).expect("AnalysisUpdate serializes");
    buf.extend_from_slice(&((body.len() + 1) as u32).to_le_bytes());
    buf.push(KIND_ANALYSIS);
    buf.extend_from_slice(&body);
}

/// Limit state as sent to a client. `active` is always the complete current list.
/// `changes` holds only the level changes this client has not been sent yet.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AlarmUpdate {
    /// Sequence number of the newest change included.
    pub seq: u64,
    pub active: Vec<crate::limits::ActiveAlarm>,
    pub changes: Vec<crate::limits::AlarmRec>,
}

pub fn encode_alarms(update: &AlarmUpdate, buf: &mut Vec<u8>) {
    let body = serde_json::to_vec(update).expect("AlarmUpdate serializes");
    buf.extend_from_slice(&((body.len() + 1) as u32).to_le_bytes());
    buf.push(KIND_ALARMS);
    buf.extend_from_slice(&body);
}

pub fn encode_hello(hello: &Hello, buf: &mut Vec<u8>) {
    let body = serde_json::to_vec(hello).expect("Hello serializes");
    buf.extend_from_slice(&((body.len() + 1) as u32).to_le_bytes());
    buf.push(KIND_HELLO);
    buf.extend_from_slice(&body);
}

struct Rd<'a>(&'a [u8]);

impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], IpcError> {
        if self.0.len() < n {
            return Err(IpcError("message truncated".into()));
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u16(&mut self) -> Result<u16, IpcError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, IpcError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64, IpcError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
}

fn read_blocks(r: &mut Rd<'_>) -> Result<Vec<Block>, IpcError> {
    let n_blocks = r.u16()?;
    let mut blocks = Vec::with_capacity(n_blocks as usize);
    for _ in 0..n_blocks {
        let channel = r.u16()?;
        let first_index = r.u64()?;
        let skipped = r.u64()?;
        let n = r.u32()? as usize;
        if n.checked_mul(17).is_none_or(|b| b > r.0.len()) {
            return Err(IpcError("block larger than message".into()));
        }
        let t_us = r.take(n * 8)?.as_chunks::<8>().0.iter().map(|c| i64::from_le_bytes(*c)).collect();
        let values = r.take(n * 8)?.as_chunks::<8>().0.iter().map(|c| f64::from_le_bytes(*c)).collect();
        let quality = r.take(n)?.to_vec();
        blocks.push(Block {
            channel,
            first_index,
            skipped,
            t_us,
            values,
            quality,
        });
    }
    if !r.0.is_empty() {
        return Err(IpcError("trailing bytes after last block".into()));
    }
    Ok(blocks)
}

/// Decode one message body (`kind` byte + body, without the length prefix).
/// `health_len` is the number of health fields the daemon announced in HELLO.
pub fn decode(msg: &[u8], health_len: usize) -> Result<Message, IpcError> {
    let mut r = Rd(msg);
    let kind = r.take(1)?[0];
    match kind {
        KIND_HELLO => {
            let hello: Hello = serde_json::from_slice(r.0).map_err(|e| IpcError(format!("bad hello: {e}")))?;
            if hello.protocol != PROTOCOL {
                let side = if hello.protocol > PROTOCOL { "this client" } else { "the daemon" };
                return Err(IpcError(format!(
                    "stream protocol mismatch: the daemon ({}) speaks protocol {}, this client ({}) speaks {PROTOCOL}. Upgrade {side} so both come from the same Downrange release",
                    if hello.daemon_version.is_empty() { "version unknown" } else { hello.daemon_version.as_str() },
                    hello.protocol,
                    crate::version::APP
                )));
            }
            Ok(Message::Hello(Box::new(hello)))
        }
        KIND_DATA => {
            let mut hv = Vec::with_capacity(health_len);
            for _ in 0..health_len {
                hv.push(r.u64()?);
            }
            let blocks = read_blocks(&mut r)?;
            Ok(Message::Data {
                health: Health::from_slice(&hv),
                blocks,
            })
        }
        KIND_ESTIMATED => Ok(Message::Estimated {
            blocks: read_blocks(&mut r)?,
        }),
        KIND_ANALYSIS => serde_json::from_slice(r.0)
            .map(Message::Analysis)
            .map_err(|e| IpcError(format!("bad analysis update: {e}"))),
        KIND_ALARMS => serde_json::from_slice(r.0)
            .map(Message::Alarms)
            .map_err(|e| IpcError(format!("bad alarm update: {e}"))),
        k => Err(IpcError(format!("unknown message kind {k}"))),
    }
}

/// Blocking read of one message from a stream. Returns the body including the kind byte.
pub fn read_message(r: &mut impl std::io::Read, scratch: &mut Vec<u8>) -> std::io::Result<()> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len == 0 || len > MAX_MESSAGE {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("bad message length {len}")));
    }
    scratch.resize(len, 0);
    r.read_exact(scratch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::ChannelRing;

    #[test]
    fn data_round_trip_across_ring_wrap() {
        let mut ring = ChannelRing::new(4);
        for i in 0..6 {
            ring.push(i * 100, i as f64 * 0.5, (i % 2) as u8);
        }
        let health = Health {
            rx_frames: 6,
            crc_errors: 1,
            lat_max_ns: 12345,
            ..Default::default()
        };
        let mut buf = Vec::new();
        let mut w = DataWriter::begin(&mut buf, &health);
        let (first, chunks) = ring.range(0, u64::MAX);
        w.block(3, first, 2, &chunks);
        w.finish();

        let mut cursor = std::io::Cursor::new(&buf);
        let mut scratch = Vec::new();
        read_message(&mut cursor, &mut scratch).unwrap();
        let Message::Data { health: h2, blocks } = decode(&scratch, Health::FIELDS.len()).unwrap() else {
            panic!("expected data")
        };
        assert_eq!(h2, health);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].channel, 3);
        assert_eq!(blocks[0].first_index, 2);
        assert_eq!(blocks[0].skipped, 2);
        assert_eq!(blocks[0].t_us, vec![200, 300, 400, 500]);
        assert_eq!(blocks[0].values, vec![1.0, 1.5, 2.0, 2.5]);
        assert_eq!(blocks[0].quality, vec![0, 1, 0, 1]);
    }

    #[test]
    fn hello_round_trip_and_version_check() {
        let mut hello = Hello {
            protocol: PROTOCOL,
            mission: "m".into(),
            channels: vec![ChannelInfo::plain(0, "a.b", "m")],
            health_fields: Health::FIELDS.iter().map(|s| s.to_string()).collect(),
            source: "live".into(),
            estimated: vec![],
            analysis: None,
            daemon_version: String::new(),
        };
        let mut buf = Vec::new();
        encode_hello(&hello, &mut buf);
        assert_eq!(decode(&buf[4..], 0).unwrap(), Message::Hello(Box::new(hello.clone())));
        // A newer daemon: the client is the side to upgrade, and the message says so.
        hello.protocol = 99;
        hello.daemon_version = "9.9.9".into();
        buf.clear();
        encode_hello(&hello, &mut buf);
        let e = decode(&buf[4..], 0).unwrap_err().to_string();
        assert!(
            e.contains("protocol 99") && e.contains("9.9.9") && e.contains("Upgrade this client"),
            "{e}"
        );
        // An older daemon that does not send its version.
        hello.protocol = PROTOCOL - 1;
        hello.daemon_version = String::new();
        buf.clear();
        encode_hello(&hello, &mut buf);
        let e = decode(&buf[4..], 0).unwrap_err().to_string();
        assert!(e.contains("Upgrade the daemon") && e.contains("version unknown"), "{e}");
    }

    #[test]
    fn truncated_and_hostile_messages_are_errors_not_panics() {
        let health = Health::default();
        let mut buf = Vec::new();
        let ring = {
            let mut r = ChannelRing::new(8);
            for i in 0..8 {
                r.push(i, i as f64, 0);
            }
            r
        };
        let mut w = DataWriter::begin(&mut buf, &health);
        let (first, chunks) = ring.range(0, u64::MAX);
        w.block(0, first, 0, &chunks);
        w.finish();
        let body = &buf[4..];
        for n in 0..body.len() {
            assert!(decode(&body[..n], Health::FIELDS.len()).is_err(), "truncation to {n} accepted");
        }
        // A block that claims 4 billion samples must not allocate or panic.
        let mut evil = body.to_vec();
        let n_at = 1 + Health::FIELDS.len() * 8 + 2 + 2 + 8 + 8;
        evil[n_at..n_at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode(&evil, Health::FIELDS.len()).is_err());
        assert!(decode(&[77], 0).is_err());
        assert!(decode(&[], 0).is_err());
    }

    #[test]
    fn estimated_and_analysis_messages_round_trip() {
        use crate::analysis::*;
        let mut ring = ChannelRing::new(8);
        for i in 0..5 {
            ring.push(i * 10, i as f64, 0);
        }
        let mut buf = Vec::new();
        let mut w = DataWriter::begin_estimated(&mut buf);
        let (first, chunks) = ring.range(0, u64::MAX);
        w.block(1, first, 0, &chunks);
        w.finish();
        let Message::Estimated { blocks } = decode(&buf[4..], Health::FIELDS.len()).unwrap() else {
            panic!("expected estimated")
        };
        assert_eq!(blocks[0].values, vec![0.0, 1.0, 2.0, 3.0, 4.0]);
        // An estimated message is never decoded as measured data, whatever the health length.
        assert!(!matches!(decode(&buf[4..], 0).unwrap(), Message::Data { .. }));

        let update = AnalysisUpdate {
            predictions: vec![PredictionRec {
                seq: 3,
                t_made_us: 9_000_000,
                quantity: "apogee_altitude".into(),
                unit: "m".into(),
                value: 470.2,
                sigma: 2.5,
                eta_s: 6.2,
                eta_sigma_s: 0.1,
                validity: Validity::Suspect,
                reason: "open event".into(),
                model: "m/1".into(),
                estimator: "e/1".into(),
                method: "unscented(7)".into(),
                stale_after_us: 9_500_000,
            }],
            events: vec![],
            transitions: vec![TransitionRec {
                seq: 0,
                t_us: 1,
                from: "pad".into(),
                to: "boost".into(),
                evidence: "x".into(),
            }],
        };
        buf.clear();
        encode_analysis(&update, &mut buf);
        assert_eq!(decode(&buf[4..], 0).unwrap(), Message::Analysis(update));
        assert!(decode(&[KIND_ANALYSIS, b'{'], 0).is_err());

        let alarms = AlarmUpdate {
            seq: 2,
            active: vec![crate::limits::ActiveAlarm {
                channel: 3,
                level: crate::limits::ALARM,
                since_t_us: 5_000_000,
                value: 81.5,
            }],
            changes: vec![crate::limits::AlarmRec {
                seq: 2,
                channel: 3,
                t_us: 5_000_000,
                from: crate::limits::WARN,
                to: crate::limits::ALARM,
                value: 81.5,
                limit: Some(75.0),
            }],
        };
        buf.clear();
        encode_alarms(&alarms, &mut buf);
        assert_eq!(decode(&buf[4..], 0).unwrap(), Message::Alarms(alarms));
        assert!(decode(&[KIND_ALARMS, b'['], 0).is_err());
    }

    #[test]
    fn health_array_matches_field_list() {
        let h = Health {
            uptime_ms: 1,
            t_vehicle_us: 9,
            ..Default::default()
        };
        let a = h.to_array();
        assert_eq!(a.len(), Health::FIELDS.len());
        assert_eq!(Health::from_slice(&a), h);
        assert_eq!(Health::FIELDS[0], "uptime_ms");
    }
}
