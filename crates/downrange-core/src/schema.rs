//! Mission schema: a TOML file that says what the packets look like.
//! The decoder, the channel table, and (later) the dashboards all derive from it.

use crate::expr::Expr;
use crate::limits::LimitSpec;
use crate::wire::{Header, MAX_PAYLOAD};
use crate::ChannelId;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldType {
    U8,
    I8,
    U16,
    I16,
    U32,
    I32,
    U64,
    I64,
    F32,
    F64,
}

impl FieldType {
    pub fn size(self) -> usize {
        match self {
            FieldType::U8 | FieldType::I8 => 1,
            FieldType::U16 | FieldType::I16 => 2,
            FieldType::U32 | FieldType::I32 | FieldType::F32 => 4,
            FieldType::U64 | FieldType::I64 | FieldType::F64 => 8,
        }
    }

    /// Read one little-endian value. `b` must be exactly `self.size()` bytes.
    /// u64/i64 values above 2^53 lose precision in the f64 conversion.
    #[inline]
    fn read(self, b: &[u8]) -> f64 {
        match self {
            FieldType::U8 => b[0] as f64,
            FieldType::I8 => b[0] as i8 as f64,
            FieldType::U16 => u16::from_le_bytes([b[0], b[1]]) as f64,
            FieldType::I16 => i16::from_le_bytes([b[0], b[1]]) as f64,
            FieldType::U32 => u32::from_le_bytes(b.try_into().unwrap()) as f64,
            FieldType::I32 => i32::from_le_bytes(b.try_into().unwrap()) as f64,
            FieldType::U64 => u64::from_le_bytes(b.try_into().unwrap()) as f64,
            FieldType::I64 => i64::from_le_bytes(b.try_into().unwrap()) as f64,
            FieldType::F32 => f32::from_le_bytes(b.try_into().unwrap()) as f64,
            FieldType::F64 => f64::from_le_bytes(b.try_into().unwrap()),
        }
    }
}

fn one() -> f64 {
    1.0
}

/// A packet's vehicle time in microseconds. A field that is negative or not a number reads as 0.
fn read_time(b: &[u8], src: TimeSrc) -> u64 {
    let be = |at: usize, n: u8| b[at..at + n as usize].iter().fold(0u64, |a, &x| (a << 8) | x as u64);
    match src {
        TimeSrc::Field(offset, ty, us_per_count, big_endian) => {
            let mut bytes = b[offset..offset + ty.size()].to_vec();
            if big_endian {
                bytes.reverse();
            }
            let raw = ty.read(&bytes);
            if raw.is_finite() && raw >= 0.0 {
                (raw * us_per_count).min(u64::MAX as f64) as u64
            } else {
                0
            }
        }
        TimeSrc::Cuc { at, coarse, fine } => {
            let secs = be(at, coarse);
            let frac = be(at + coarse as usize, fine);
            // fine / 2^(8 * fine octets) of a second, in microseconds, rounded down.
            let us = if fine == 0 {
                0
            } else {
                ((frac as u128 * 1_000_000) >> (8 * fine as u32)) as u64
            };
            secs.saturating_mul(1_000_000).saturating_add(us)
        }
        TimeSrc::Cds { at, day, sub } => {
            let days = be(at, day);
            let ms = be(at + day as usize, 4);
            let extra = match sub {
                2 => be(at + day as usize + 4, 2),             // microseconds of the millisecond
                4 => be(at + day as usize + 4, 4) / 1_000_000, // picoseconds, to microseconds
                _ => 0,
            };
            days.saturating_mul(86_400_000_000)
                .saturating_add(ms.saturating_mul(1000))
                .saturating_add(extra)
        }
    }
}
fn default_capacity() -> usize {
    1 << 18
}
fn default_reset_s() -> f64 {
    1.0
}
fn default_budget_mb() -> usize {
    DEFAULT_BUDGET_MB
}
/// Ceiling on channel-buffer memory when a mission file says nothing. Chosen so that a mission with
/// any number of channels fits on a 4 GB laptop next to the workstation.
pub const DEFAULT_BUDGET_MB: usize = 512;
fn default_udp() -> String {
    "127.0.0.1:48620".into()
}
fn default_tcp() -> String {
    "127.0.0.1:48621".into()
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FieldDef {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: FieldType,
    #[serde(default)]
    pub unit: String,
    /// value = raw * scale + offset
    #[serde(default = "one")]
    pub scale: f64,
    #[serde(default)]
    pub offset: f64,
    /// Coordinate frame label, e.g. "body" or "enu". Free text in v0.
    #[serde(default)]
    pub frame: Option<String>,
    /// Raw framing only: marks this field as the packet's vehicle timestamp and gives its
    /// unit: "us", "ms", "s" or "ns". The raw integer or float value is used, before scale and offset.
    #[serde(default)]
    pub time: Option<String>,
    /// Byte order of this field: "little" (default) or "big".
    #[serde(default)]
    pub endian: Option<String>,
    /// Take only some bits of an unsigned integer field: [lowest bit, number of bits].
    /// Several fields can read the same bytes this way; see `at`.
    #[serde(default)]
    pub bits: Option<[u8; 2]>,
    /// With `bits`: the bits are a two's-complement signed number, as many CAN signals are.
    #[serde(default)]
    pub signed: bool,
    /// Byte offset of this field in the payload. Default: straight after the previous field.
    /// Lets several bit fields share one status word.
    #[serde(default)]
    pub at: Option<usize>,
    /// Polynomial calibration, lowest power first: value = c0 + c1*raw + c2*raw^2 + ...
    /// Used in place of scale and offset.
    #[serde(default)]
    pub poly: Option<Vec<f64>>,
    /// Lookup-table calibration: [[raw, value], ...] with raw ascending. Linear between points,
    /// held flat beyond the ends. Used in place of scale and offset.
    #[serde(default)]
    pub table: Option<Vec<[f64; 2]>>,
    /// Names for the values of a state or mode field: { "0" = "PAD", "1" = "BOOST" }.
    #[serde(default)]
    pub states: Option<std::collections::BTreeMap<String, String>>,
    /// Warning and alarm bands for the converted value.
    #[serde(default)]
    pub limit: Option<LimitSpec>,
    /// The sensor behind this field and its calibration record. See `calib.rs`.
    #[serde(default)]
    pub sensor: Option<crate::calib::SensorDef>,
    /// What the console calls it: "Oil temperature" for `oil_temp`. Default: the name, tidied.
    #[serde(default)]
    pub label: Option<String>,
    /// Decimal places the console shows. Default: what the type and scale can resolve for an
    /// integer field (a u16 with scale 0.01 shows 2), or a few significant figures for a float.
    #[serde(default)]
    pub decimals: Option<u8>,
}

/// A channel computed from other channels:
///
///   [[derived]]
///   name = "prop.thrust"
///   expr = "(pt.chamber - 101325) * 0.00052"
///   unit = "N"
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DerivedDef {
    /// "<group>.<name>", like a packet field. Must not clash with any other channel.
    pub name: String,
    /// See `expr.rs` for the language. May use packet fields and derived channels defined above it.
    pub expr: String,
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub states: Option<std::collections::BTreeMap<String, String>>,
    #[serde(default)]
    pub limit: Option<LimitSpec>,
    /// As for a packet field.
    #[serde(default)]
    pub label: Option<String>,
    /// As for a packet field. With none, the console shows a few significant figures.
    #[serde(default)]
    pub decimals: Option<u8>,
}

/// A CCSDS time code (CCSDS 301.0-B-4) inside a packet, with its P-field left out, as packet
/// secondary headers carry it:
///
///   [packet.timecode]
///   format = "cuc"        # seconds and a binary fraction: `coarse` (1-4) and `fine` (0-3) octets
///   at = 0                # byte offset in the payload
///   coarse = 4
///   fine = 2
///
///   format = "cds"        # days, milliseconds of the day, then 0, 2 (us) or 4 (ps) octets
///   day_octets = 2
///   submillis_octets = 0
///
/// Vehicle time is the count from the code's epoch (1958-01-01 for CCSDS codes): Downrange
/// doesn't convert TAI to UTC.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TimecodeDef {
    pub format: String,
    #[serde(default)]
    pub at: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coarse: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fine: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day_octets: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submillis_octets: Option<u8>,
}

/// One condition on a payload value: `{ at = 1, type = "u8", value = 3 }`, with optional
/// `bits` and `endian` read the way a field's are.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SelectDef {
    pub at: usize,
    #[serde(rename = "type")]
    pub ty: FieldType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bits: Option<[u8; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endian: Option<String>,
    pub value: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Select {
    at: usize,
    size: usize,
    big: bool,
    lo: u8,
    mask: u64,
    value: u64,
}

impl Select {
    fn holds(&self, data: &[u8]) -> bool {
        let Some(b) = data.get(self.at..self.at + self.size) else { return false };
        let mut le = [0u8; 8];
        if self.big {
            for (i, x) in b.iter().rev().enumerate() {
                le[i] = *x;
            }
        } else {
            le[..self.size].copy_from_slice(b);
        }
        (u64::from_le_bytes(le) >> self.lo) & self.mask == self.value
    }
}

/// Where a packet's vehicle time comes from.
#[derive(Debug, Clone, Copy, PartialEq)]
enum TimeSrc {
    /// A field: offset, type, microseconds a count, big-endian.
    Field(usize, FieldType, f64, bool),
    Cuc {
        at: usize,
        coarse: u8,
        fine: u8,
    },
    Cds {
        at: usize,
        day: u8,
        sub: u8,
    },
}

impl TimeSrc {
    fn end(&self) -> usize {
        match *self {
            TimeSrc::Field(o, t, ..) => o + t.size(),
            TimeSrc::Cuc { at, coarse, fine } => at + (coarse + fine) as usize,
            TimeSrc::Cds { at, day, sub } => at + (day + 4 + sub) as usize,
        }
    }
}

impl TimecodeDef {
    fn compile(&self, packet: &str) -> Result<TimeSrc, String> {
        match self.format.as_str() {
            "cuc" => {
                let (coarse, fine) = (self.coarse.unwrap_or(4), self.fine.unwrap_or(0));
                if !(1..=4).contains(&coarse) || fine > 3 || self.day_octets.is_some() || self.submillis_octets.is_some() {
                    return Err(format!(
                        "packet '{packet}': a cuc timecode has coarse = 1 to 4 and fine = 0 to 3, and nothing else"
                    ));
                }
                Ok(TimeSrc::Cuc { at: self.at, coarse, fine })
            }
            "cds" => {
                let (day, sub) = (self.day_octets.unwrap_or(2), self.submillis_octets.unwrap_or(0));
                if !matches!(day, 2 | 3) || !matches!(sub, 0 | 2 | 4) || self.coarse.is_some() || self.fine.is_some() {
                    return Err(format!(
                        "packet '{packet}': a cds timecode has day_octets = 2 or 3 and submillis_octets = 0, 2 or 4, and nothing else"
                    ));
                }
                Ok(TimeSrc::Cds { at: self.at, day, sub })
            }
            other => Err(format!("packet '{packet}': timecode format '{other}' is not cuc or cds")),
        }
    }
}

/// How a datagram is turned into (packet id, vehicle time, payload).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Framing {
    /// Downrange's own test protocol: header with sequence and time, CRC-32 trailer. See `wire.rs`.
    #[default]
    Vtp,
    /// The datagram is the packet, exactly as an existing system already sends it.
    /// No header is added and none is expected. Loss and corruption cannot be detected.
    Raw,
    /// Each datagram is one CCSDS space packet (CCSDS 133.0-B): a 6-byte primary header, then
    /// the data field. Packets are told apart by APID (`apid` on each packet), field offsets
    /// count from the start of the data field, and the 14-bit sequence count of each APID is
    /// checked for gaps.
    Ccsds,
    /// Each datagram is one CAN frame: the identifier as 4 big-endian bytes (bit 31 set for a
    /// 29-bit extended identifier), then the data bytes. Packets are told apart by `can_id`.
    /// `downrange-feed --candump` makes these from candump output.
    Can,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PacketDef {
    pub id: u8,
    pub name: String,
    /// CCSDS framing: the application process identifier this packet arrives with, 0 to 2047.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub apid: Option<u16>,
    /// CAN framing: the frame identifier, 11-bit or 29-bit. Write extended ones as they are;
    /// `can_extended = true` says a small number is still a 29-bit identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_id: Option<u32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub can_extended: bool,
    /// A CCSDS time code in the packet, read as its vehicle time. Raw, CCSDS and CAN framing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timecode: Option<TimecodeDef>,
    /// CCSDS and CAN framing: values in the payload that pick this packet when several share an
    /// APID or CAN id, such as a PUS service type or a CAN multiplexor. All must hold.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub select: Vec<SelectDef>,
    /// Expected packets per second. Used with `store.retention_s` to size this packet's channel buffers.
    #[serde(default)]
    pub rate_hz: Option<f64>,
    #[serde(rename = "field")]
    pub fields: Vec<FieldDef>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MissionMeta {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LinkCfg {
    #[serde(default = "default_udp")]
    pub udp: String,
    /// Width of the vehicle's time counter in bits, if it is narrower than 64 and wraps
    /// (32 for a u32 microsecond counter, which wraps every 71.6 minutes).
    #[serde(default)]
    pub time_wrap_bits: Option<u8>,
    /// A backward jump in vehicle time larger than this, seen on 3 frames in a row,
    /// is treated as a vehicle clock reset and starts a new clock epoch.
    #[serde(default = "default_reset_s")]
    pub clock_reset_s: f64,
    #[serde(default)]
    pub framing: Framing,
    /// Raw framing only: byte offset of a one-byte packet id inside the datagram.
    /// Leave it out when the link carries a single packet type.
    #[serde(default)]
    pub raw_id_offset: Option<usize>,
}

impl Default for LinkCfg {
    fn default() -> Self {
        LinkCfg {
            udp: default_udp(),
            time_wrap_bits: None,
            clock_reset_s: default_reset_s(),
            framing: Framing::Vtp,
            raw_id_offset: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ServerCfg {
    #[serde(default = "default_tcp")]
    pub tcp: String,
}

impl Default for ServerCfg {
    fn default() -> Self {
        ServerCfg { tcp: default_tcp() }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StoreCfg {
    /// Upper limit on samples kept in memory per channel. Older samples are overwritten.
    #[serde(default = "default_capacity")]
    pub capacity: usize,
    /// Seconds of history to keep for packets that declare `rate_hz`.
    /// Their channels get `rate_hz * retention_s` samples, capped at `capacity`.
    #[serde(default)]
    pub retention_s: Option<f64>,
    /// Ceiling on the memory all channel buffers may use when full. If the configured
    /// capacities exceed it, every capacity is scaled down by the same factor.
    #[serde(default = "default_budget_mb")]
    pub memory_budget_mb: usize,
}

impl Default for StoreCfg {
    fn default() -> Self {
        StoreCfg {
            capacity: default_capacity(),
            retention_s: None,
            memory_budget_mb: default_budget_mb(),
        }
    }
}

/// Binds an analysis module to channels. Core does not know what any module does.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AnalysisCfg {
    /// Name of the analysis module, for example "rocket-vertical".
    pub module: String,
    /// Role name -> channel name, for example accel = "imu.az".
    #[serde(default)]
    pub inputs: std::collections::BTreeMap<String, String>,
    /// Numeric parameters for the module.
    #[serde(default)]
    pub params: std::collections::BTreeMap<String, f64>,
    /// For module = "external": the name of the plug-in. Never a command. The operator maps the
    /// name to a program when starting the daemon, so a mission file cannot run anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin: Option<String>,
}

/// A validated analysis binding.
#[derive(Debug, Clone, PartialEq)]
pub struct AnalysisSpec {
    pub module: String,
    pub plugin: Option<String>,
    pub inputs: std::collections::BTreeMap<String, ChannelId>,
    pub params: std::collections::BTreeMap<String, f64>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MissionFile {
    /// Mission file format version. Files written for this release say `downrange_schema = 1`.
    /// `vectra_schema`, from before the project was renamed, is read the same way.
    #[serde(default, alias = "vectra_schema")]
    pub downrange_schema: Option<u32>,
    pub mission: MissionMeta,
    #[serde(default)]
    pub link: LinkCfg,
    #[serde(default)]
    pub server: ServerCfg,
    #[serde(default)]
    pub store: StoreCfg,
    #[serde(default)]
    pub analysis: Option<AnalysisCfg>,
    #[serde(rename = "packet")]
    pub packets: Vec<PacketDef>,
    #[serde(default, rename = "derived")]
    pub derived: Vec<DerivedDef>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SchemaError {
    Parse(String),
    Invalid(String),
}

impl std::fmt::Display for SchemaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SchemaError::Parse(s) => write!(f, "mission file does not parse: {s}"),
            SchemaError::Invalid(s) => write!(f, "mission file is invalid: {s}"),
        }
    }
}

impl std::error::Error for SchemaError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeError {
    UnknownPacket(u8),
    PayloadLength {
        packet_id: u8,
        expected: usize,
        actual: usize,
    },
    /// CCSDS framing: an APID the mission doesn't list.
    UnknownApid(u16),
    /// CAN framing: an identifier the mission doesn't list (bit 31 set: extended).
    UnknownCanId(u32),
    /// CCSDS or CAN: the identifier is known, but no packet with it has a length and select
    /// conditions that fit (the first such packet named).
    NoSelectMatches(u8),
    /// CCSDS framing: not a space packet (too short, a version other than 0, or a length field
    /// that disagrees with the datagram).
    BadSpacePacket(&'static str),
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DecodeError::UnknownPacket(id) => write!(f, "packet id {id} is not in the mission schema"),
            DecodeError::PayloadLength { packet_id, expected, actual } => {
                write!(f, "packet {packet_id}: schema says {expected} payload bytes, frame has {actual}")
            }
            DecodeError::UnknownApid(a) => write!(f, "APID {a} is not in the mission schema"),
            DecodeError::NoSelectMatches(id) => write!(
                f,
                "no packet sharing packet {id}'s identifier matches this one's length and select values"
            ),
            DecodeError::UnknownCanId(id) => write!(f, "CAN id {:#x} is not in the mission schema", id & 0x1fff_ffff),
            DecodeError::BadSpacePacket(why) => write!(f, "not a CCSDS space packet: {why}"),
        }
    }
}

impl std::error::Error for DecodeError {}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChannelInfo {
    pub id: u16,
    /// "<packet>.<field>"
    pub name: String,
    pub unit: String,
    pub frame: Option<String>,
    /// "measured" for a packet field, "derived" for a channel computed from others.
    #[serde(default = "measured")]
    pub kind: String,
    /// The expression, for a derived channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expr: Option<String>,
    /// Names for integer values, sorted by value.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub states: Vec<(i64, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<LimitSpec>,
    /// The sensor and its calibration, for a field that names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensor: Option<crate::calib::SensorRecord>,
    /// What the console calls it, if the mission file says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Decimal places to show: the mission file's, or what an integer field can resolve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decimals: Option<u8>,
}

/// Decimal places that show every value an integer field can take, `raw * scale + offset`:
/// 0 for whole numbers, 2 for a scale of 0.01, 2 for 0.25. At most 6.
pub fn integer_decimals(scale: f64, offset: f64) -> u8 {
    let whole = |x: f64| {
        let r = x.round();
        (x - r).abs() <= 1e-9 * x.abs().max(1.0)
    };
    (0..=6u8)
        .find(|d| {
            let m = 10f64.powi(*d as i32);
            whole(scale * m) && whole(offset * m)
        })
        .unwrap_or(6)
}

fn measured() -> String {
    "measured".into()
}

impl ChannelInfo {
    /// A plain measured channel with no states or limits. For tests and tools.
    pub fn plain(id: u16, name: &str, unit: &str) -> Self {
        ChannelInfo {
            id,
            name: name.into(),
            unit: unit.into(),
            frame: None,
            kind: measured(),
            expr: None,
            states: Vec::new(),
            limit: None,
            sensor: None,
            label: None,
            decimals: None,
        }
    }

    /// The name of a state value, if this channel has state names and `v` is one of them.
    pub fn state_name(&self, v: f64) -> Option<&str> {
        if self.states.is_empty() || v.fract() != 0.0 {
            return None;
        }
        self.states.iter().find(|(k, _)| *k as f64 == v).map(|(_, n)| n.as_str())
    }
}

/// Raw value to engineering value.
#[derive(Debug, Clone)]
enum Conv {
    Linear {
        scale: f64,
        add: f64,
    },
    /// Coefficients, lowest power first.
    Poly(Vec<f64>),
    /// (raw, value) points, raw ascending.
    Table(Vec<(f64, f64)>),
}

impl Conv {
    #[inline]
    fn apply(&self, raw: f64) -> f64 {
        match self {
            Conv::Linear { scale, add } => raw * scale + add,
            Conv::Poly(c) => c.iter().rev().fold(0.0, |acc, k| acc * raw + k),
            Conv::Table(t) => {
                if raw.is_nan() {
                    return f64::NAN;
                }
                let i = t.partition_point(|p| p.0 <= raw);
                if i == 0 {
                    t[0].1
                } else if i == t.len() {
                    t[i - 1].1
                } else {
                    let (a, b) = (t[i - 1], t[i]);
                    a.1 + (b.1 - a.1) * (raw - a.0) / (b.0 - a.0)
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
struct FieldDec {
    offset: usize,
    ty: FieldType,
    big_endian: bool,
    /// (lowest bit, mask after shifting)
    bits: Option<(u8, u64, bool)>,
    conv: Conv,
    channel: ChannelId,
}

/// A derived channel, compiled.
#[derive(Debug, Clone)]
pub struct Derived {
    pub channel: ChannelId,
    pub expr: Expr,
    /// One channel per expression variable, in the expression's slot order.
    pub inputs: Vec<ChannelId>,
}

fn parse_states(what: &str, m: &Option<std::collections::BTreeMap<String, String>>) -> Result<Vec<(i64, String)>, SchemaError> {
    let mut out = Vec::new();
    for (k, v) in m.iter().flatten() {
        let n: i64 = k
            .trim()
            .parse()
            .map_err(|_| SchemaError::Invalid(format!("{what}: state key \"{k}\" is not an integer")))?;
        if v.len() > 64 {
            return Err(SchemaError::Invalid(format!("{what}: state name for {n} is longer than 64 characters")));
        }
        out.push((n, v.clone()));
    }
    out.sort();
    if out.len() > 256 {
        return Err(SchemaError::Invalid(format!("{what}: more than 256 states")));
    }
    Ok(out)
}

#[derive(Debug, Clone)]
struct Layout {
    payload_len: usize,
    fields: Vec<FieldDec>,
    /// Raw and CCSDS framing: where the vehicle timestamp is, its type, how many microseconds
    /// one count is worth, and whether it is big-endian.
    time: Option<TimeSrc>,
    /// Conditions that pick this packet among others with the same APID or CAN id.
    select: Vec<Select>,
}

/// A validated mission schema, compiled for decoding.
#[derive(Debug, Clone)]
pub struct Mission {
    pub name: String,
    pub udp: String,
    pub tcp: String,
    /// Largest per-channel capacity in use.
    pub capacity: usize,
    /// Samples kept per channel, indexed by channel id.
    pub capacities: Vec<usize>,
    /// True if the memory budget forced the configured capacities down.
    pub capacity_scaled: bool,
    /// Things that are legal but probably not what the author wanted. The daemon logs each one at start.
    pub warnings: Vec<String>,
    pub channels: Vec<ChannelInfo>,
    /// Wrap period of the vehicle time counter in microseconds, if the mission declares one.
    pub time_wrap_us: Option<u64>,
    pub clock_reset_us: i64,
    pub framing: Framing,
    raw_id_offset: Option<usize>,
    raw_single: Option<u8>,
    /// CCSDS framing: APID to packet id.
    apids: Vec<(u16, u8)>,
    /// CAN framing: identifier (bit 31 set if extended) to packet id.
    can_ids: Vec<(u32, u8)>,
    pub analysis: Option<AnalysisSpec>,
    /// Derived channels in evaluation order. Each may read the ones before it.
    pub derived: Vec<Derived>,
    /// Limit bands per channel id, measured and derived.
    pub limits: Vec<Option<LimitSpec>>,
    /// The system definition this mission is run against, if one was given. Not part of the
    /// mission file: attach it with `with_system`.
    pub system: Option<std::sync::Arc<crate::system::Bound>>,
    /// The exact TOML text this mission was built from. Embedded in recordings.
    pub source: String,
    layouts: Vec<Option<Layout>>,
}

/// Bytes one stored sample takes: i64 time + f64 value + u8 quality.
pub const BYTES_PER_SAMPLE: usize = 17;
/// Smallest buffer a channel is ever given.
pub const MIN_CAPACITY: usize = 64;

impl Mission {
    pub fn from_toml(text: &str) -> Result<Mission, SchemaError> {
        let file: MissionFile = toml::from_str(text).map_err(|e| SchemaError::Parse(e.to_string()))?;
        Mission::from_file(file, text.to_string())
    }

    pub fn from_file(file: MissionFile, source: String) -> Result<Mission, SchemaError> {
        let bad = |s: String| Err(SchemaError::Invalid(s));
        let mut warnings: Vec<String> = Vec::new();
        match file.downrange_schema {
            Some(v) => {
                if let Err(e) = crate::version::check("mission schema (downrange_schema)", v, crate::version::MISSION_SCHEMA) {
                    return bad(e);
                }
            }
            None => warnings.push(format!(
                "no downrange_schema key; reading the file as schema {0}. Add `downrange_schema = {0}` as the first line so later versions can recognise it",
                crate::version::MISSION_SCHEMA
            )),
        }
        if file.mission.name.trim().is_empty() {
            return bad("mission.name is empty".into());
        }
        if file.store.capacity < 16 || file.store.capacity > (1 << 28) {
            return bad(format!("store.capacity {} is outside 16..=2^28", file.store.capacity));
        }
        if file.packets.is_empty() {
            return bad("no [[packet]] defined".into());
        }
        if file.store.memory_budget_mb == 0 {
            return bad("store.memory_budget_mb must be at least 1".into());
        }
        if let Some(r) = file.store.retention_s {
            if !(r.is_finite() && r > 0.0) {
                return bad(format!("store.retention_s {r} must be positive"));
            }
        }
        if let Some(b) = file.link.time_wrap_bits {
            if !(16..=63).contains(&b) {
                return bad(format!("link.time_wrap_bits {b} is outside 16..=63"));
            }
        }
        if !(file.link.clock_reset_s.is_finite() && file.link.clock_reset_s >= 0.05) {
            return bad(format!("link.clock_reset_s {} must be at least 0.05", file.link.clock_reset_s));
        }
        let mut layouts: Vec<Option<Layout>> = vec![None; 256];
        let mut channels = Vec::new();
        let mut capacities: Vec<usize> = Vec::new();
        let mut names = std::collections::HashSet::new();
        for p in &file.packets {
            if p.name.trim().is_empty() || p.name.contains('.') {
                return bad(format!("packet id {}: name must be non-empty and contain no '.'", p.id));
            }
            if layouts[p.id as usize].is_some() {
                return bad(format!("packet id {} is defined twice", p.id));
            }
            if p.fields.is_empty() {
                return bad(format!("packet '{}' has no fields", p.name));
            }
            if let Some(r) = p.rate_hz {
                if !(r.is_finite() && r > 0.0) {
                    return bad(format!("packet '{}': rate_hz {r} must be positive", p.name));
                }
            }
            let packet_capacity = match (p.rate_hz, file.store.retention_s) {
                // store.capacity may be below MIN_CAPACITY (it is allowed down to 16). Then it wins:
                // `clamp` panics when its minimum exceeds its maximum. Found by the fuzz smoke test in CI.
                (Some(rate), Some(keep)) => ((rate * keep).ceil() as usize).max(MIN_CAPACITY).min(file.store.capacity),
                _ => file.store.capacity,
            };
            let mut offset = 0usize;
            let mut end = 0usize;
            let mut time_field = None;
            let mut fields = Vec::with_capacity(p.fields.len());
            for f in &p.fields {
                if f.name.trim().is_empty() {
                    return bad(format!("packet '{}' has a field with an empty name", p.name));
                }
                if !f.scale.is_finite() || !f.offset.is_finite() || f.scale == 0.0 {
                    return bad(format!("{}.{}: scale must be finite and non-zero, offset finite", p.name, f.name));
                }
                let name = format!("{}.{}", p.name, f.name);
                let conv = match (&f.poly, &f.table) {
                    (Some(_), Some(_)) => return bad(format!("{name}: give poly or table, not both")),
                    (Some(c), None) => {
                        if c.is_empty() || c.len() > 8 || c.iter().any(|k| !k.is_finite()) {
                            return bad(format!("{name}: poly needs 1 to 8 finite coefficients, lowest power first"));
                        }
                        Conv::Poly(c.clone())
                    }
                    (None, Some(t)) => {
                        if t.len() < 2 || t.len() > 1024 {
                            return bad(format!("{name}: table needs 2 to 1024 [raw, value] points"));
                        }
                        if t.iter().any(|p| !p[0].is_finite() || !p[1].is_finite()) || t.windows(2).any(|w| w[0][0] >= w[1][0]) {
                            return bad(format!("{name}: table points must be finite, with raw values strictly ascending"));
                        }
                        Conv::Table(t.iter().map(|p| (p[0], p[1])).collect())
                    }
                    (None, None) => Conv::Linear {
                        scale: f.scale,
                        add: f.offset,
                    },
                };
                if (f.poly.is_some() || f.table.is_some()) && (f.scale != 1.0 || f.offset != 0.0) {
                    return bad(format!("{name}: poly and table replace scale and offset. Remove scale and offset"));
                }
                let big_endian = match f.endian.as_deref() {
                    None | Some("little") => false,
                    Some("big") => true,
                    Some(other) => return bad(format!("{name}: endian = \"{other}\" is not \"little\" or \"big\"")),
                };
                let bits = match f.bits {
                    None => None,
                    Some([lo, n]) => {
                        let width = (f.ty.size() * 8) as u32;
                        let unsigned = matches!(f.ty, FieldType::U8 | FieldType::U16 | FieldType::U32 | FieldType::U64);
                        if !unsigned || n == 0 || lo as u32 + n as u32 > width {
                            return bad(format!(
                                "{name}: bits = [{lo}, {n}] needs an unsigned integer type and must fit in its {width} bits"
                            ));
                        }
                        Some((lo, if n == 64 { u64::MAX } else { (1u64 << n) - 1 }, f.signed))
                    }
                };
                if f.signed && f.bits.is_none() {
                    return bad(format!(
                        "{name}: signed = true goes with bits; for a whole signed field use an i8, i16, i32 or i64 type"
                    ));
                }
                if let Some(at) = f.at {
                    if at > MAX_PAYLOAD {
                        return bad(format!("{name}: at = {at} is beyond the largest payload"));
                    }
                    offset = at;
                }
                if let Some(l) = &f.limit {
                    l.validate(&name).map_err(SchemaError::Invalid)?;
                }
                let states = parse_states(&name, &f.states)?;
                if !names.insert(name.clone()) {
                    return bad(format!("channel '{name}' is defined twice"));
                }
                if channels.len() >= u16::MAX as usize {
                    return bad("more than 65535 channels".into());
                }
                let id = ChannelId(channels.len() as u16);
                let sensor = match &f.sensor {
                    Some(sd) => {
                        let conversion = match (&f.poly, &f.table) {
                            (Some(p), _) => format!("poly {p:?}, lowest power first"),
                            (None, Some(t)) => format!("table of {} points", t.len()),
                            (None, None) => format!("raw * {} + {}", f.scale, f.offset),
                        };
                        Some(sd.record(&name, conversion).map_err(SchemaError::Invalid)?)
                    }
                    None => None,
                };
                if f.decimals.is_some_and(|d| d > 9) {
                    return bad(format!("channel '{name}': decimals is at most 9"));
                }
                let integer = !matches!(f.ty, FieldType::F32 | FieldType::F64) && f.poly.is_none() && f.table.is_none();
                let decimals = f.decimals.or(integer.then(|| integer_decimals(f.scale, f.offset)));
                channels.push(ChannelInfo {
                    id: id.0,
                    name,
                    unit: f.unit.clone(),
                    frame: f.frame.clone(),
                    kind: measured(),
                    expr: None,
                    states,
                    limit: f.limit,
                    sensor,
                    label: f.label.clone(),
                    decimals,
                });
                capacities.push(packet_capacity);
                fields.push(FieldDec {
                    offset,
                    ty: f.ty,
                    big_endian,
                    bits,
                    conv,
                    channel: id,
                });
                if let Some(unit) = &f.time {
                    let us_per_count = match unit.as_str() {
                        "ns" => 1e-3,
                        "us" => 1.0,
                        "ms" => 1e3,
                        "s" => 1e6,
                        other => return bad(format!("{}.{}: time = \"{other}\" is not one of ns, us, ms, s", p.name, f.name)),
                    };
                    if time_field.is_some() {
                        return bad(format!("packet '{}' marks more than one field as its timestamp", p.name));
                    }
                    time_field = Some(TimeSrc::Field(offset, f.ty, us_per_count, big_endian));
                }
                offset += f.ty.size();
                // With `at`, fields can overlap or go backwards. The payload ends at the furthest byte any field reads.
                end = end.max(offset);
            }
            if end > MAX_PAYLOAD {
                return bad(format!("packet '{}' payload is {end} bytes, max is {MAX_PAYLOAD}", p.name));
            }
            if let Some(tc) = &p.timecode {
                if time_field.is_some() {
                    return bad(format!("packet '{}' has both a timecode and a field marked time; keep one", p.name));
                }
                let src = tc.compile(&p.name).map_err(SchemaError::Invalid)?;
                end = end.max(src.end());
                time_field = Some(src);
            }
            if end > MAX_PAYLOAD {
                return bad(format!("packet '{}' payload is {end} bytes, max is {MAX_PAYLOAD}", p.name));
            }
            let mut select = Vec::new();
            for c in &p.select {
                let unsigned = matches!(c.ty, FieldType::U8 | FieldType::U16 | FieldType::U32 | FieldType::U64);
                let width = (c.ty.size() * 8) as u32;
                let (lo, n) = match c.bits {
                    Some([lo, n]) => (lo, n),
                    None => (0, width as u8),
                };
                if !unsigned || n == 0 || lo as u32 + n as u32 > width {
                    return bad(format!("packet '{}': a select needs an unsigned type and bits that fit in it", p.name));
                }
                let mask = if n == 64 { u64::MAX } else { (1u64 << n) - 1 };
                if c.value > mask {
                    return bad(format!("packet '{}': select value {} doesn't fit in {n} bits", p.name, c.value));
                }
                let big = match c.endian.as_deref() {
                    None | Some("little") => false,
                    Some("big") => true,
                    Some(o) => return bad(format!("packet '{}': select endian '{o}' is not little or big", p.name)),
                };
                end = end.max(c.at + c.ty.size());
                select.push(Select {
                    at: c.at,
                    size: c.ty.size(),
                    big,
                    lo,
                    mask,
                    value: c.value,
                });
            }
            if !select.is_empty() && !matches!(file.link.framing, Framing::Ccsds | Framing::Can) {
                return bad(format!("packet '{}': select only applies with CCSDS or CAN framing", p.name));
            }
            if end > MAX_PAYLOAD {
                return bad(format!("packet '{}' payload is {end} bytes, max is {MAX_PAYLOAD}", p.name));
            }
            layouts[p.id as usize] = Some(Layout {
                payload_len: end,
                fields,
                time: time_field,
                select,
            });
        }
        let mut apids: Vec<(u16, u8)> = Vec::new();
        if file.link.framing == Framing::Ccsds {
            if file.link.raw_id_offset.is_some() {
                return bad("CCSDS framing tells packets apart by APID; remove link.raw_id_offset".into());
            }
            for p in &file.packets {
                let a = p
                    .apid
                    .ok_or(SchemaError::Invalid(format!("packet '{}': CCSDS framing needs an apid", p.name)))?;
                if a > 2047 {
                    return bad(format!("packet '{}': apid {a} is past 2047, the largest an 11-bit APID holds", p.name));
                }
                if p.select.is_empty() {
                    if let Some((_, other)) = apids
                        .iter()
                        .find(|(x, id)| *x == a && file.packets.iter().any(|q| q.id == *id && q.select.is_empty()))
                    {
                        return bad(format!(
                            "packets {other} and {} both have apid {a} and no select to tell them apart",
                            p.id
                        ));
                    }
                }
                apids.push((a, p.id));
            }
        } else if let Some(p) = file.packets.iter().find(|p| p.apid.is_some()) {
            return bad(format!(
                "packet '{}' has an apid, which only applies with link.framing = \"ccsds\"",
                p.name
            ));
        }
        let mut can_ids: Vec<(u32, u8)> = Vec::new();
        if file.link.framing == Framing::Can {
            if file.link.raw_id_offset.is_some() {
                return bad("CAN framing tells packets apart by can_id; remove link.raw_id_offset".into());
            }
            for p in &file.packets {
                let id = p
                    .can_id
                    .ok_or(SchemaError::Invalid(format!("packet '{}': CAN framing needs a can_id", p.name)))?;
                if id > 0x1fff_ffff {
                    return bad(format!("packet '{}': can_id {id:#x} is wider than 29 bits", p.name));
                }
                // The key matches the datagram's first 4 bytes: bit 31 for an extended identifier.
                let key = if p.can_extended || id > 0x7ff { id | 0x8000_0000 } else { id };
                if p.select.is_empty() {
                    if let Some((_, other)) = can_ids
                        .iter()
                        .find(|(k, id)| *k == key && file.packets.iter().any(|q| q.id == *id && q.select.is_empty()))
                    {
                        return bad(format!(
                            "packets {other} and {} both have can_id {id:#x} and no select to tell them apart",
                            p.id
                        ));
                    }
                }
                if layouts[p.id as usize].as_ref().is_some_and(|l| l.payload_len > 64) {
                    return bad(format!("packet '{}': a CAN frame carries at most 64 data bytes", p.name));
                }
                can_ids.push((key, p.id));
            }
        } else if let Some(p) = file.packets.iter().find(|p| p.can_id.is_some() || p.can_extended) {
            return bad(format!(
                "packet '{}' has a can_id, which only applies with link.framing = \"can\"",
                p.name
            ));
        }
        if file.link.framing == Framing::Raw {
            match file.link.raw_id_offset {
                None if file.packets.len() > 1 => {
                    return bad("raw framing with more than one packet needs link.raw_id_offset to tell them apart".into())
                }
                Some(o) if layouts.iter().flatten().any(|l| o >= l.payload_len) => {
                    return bad(format!("link.raw_id_offset {o} is past the end of a packet"))
                }
                _ => {}
            }
        } else if file.link.framing == Framing::Vtp && (file.link.raw_id_offset.is_some() || layouts.iter().flatten().any(|l| l.time.is_some())) {
            return bad("raw_id_offset and field time markers only apply with link.framing = \"raw\" or \"ccsds\"".into());
        }
        let raw_single = (file.packets.len() == 1).then(|| file.packets[0].id);
        // Enforce the memory budget: scale every capacity by the same factor.
        // Derived channels come after every packet field, in the order written.
        let mut derived = Vec::with_capacity(file.derived.len());
        for d in &file.derived {
            let what = format!("derived channel '{}'", d.name);
            if d.name.trim().is_empty() || d.name.len() > 128 || !d.name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.') {
                return bad(format!("{what}: the name must be 1 to 128 letters, digits, '_' or '.'"));
            }
            if !names.insert(d.name.clone()) {
                return bad(format!("channel '{}' is defined twice", d.name));
            }
            if channels.len() >= u16::MAX as usize {
                return bad("more than 65535 channels".into());
            }
            let expr = Expr::parse(&d.expr, |n| channels.iter().any(|c| c.name == n)).map_err(|e| {
                SchemaError::Invalid(format!(
                    "{what}: expr = \"{}\": {e}. A derived channel can use packet fields and the derived channels above it",
                    d.expr
                ))
            })?;
            if expr.vars.is_empty() {
                return bad(format!("{what}: the expression uses no channel, so it would never be computed"));
            }
            // A derived channel is recomputed whenever any of its inputs arrives. With two inputs,
            // rate() or integral() would also step on the other channel's samples and give wrong numbers.
            if expr.stateful() && expr.vars.len() != 1 {
                return bad(format!(
                    "{what}: rate, delta, prev, integral, ema, mean, peak, valley, rising, count and samples remember earlier samples, so the expression may read one channel only (this one reads {}). Put that part in its own derived channel and use it from this one",
                    expr.vars.join(", ")
                ));
            }
            let inputs: Vec<ChannelId> = expr
                .vars
                .iter()
                .map(|v| ChannelId(channels.iter().find(|c| c.name == *v).unwrap().id))
                .collect();
            if let Some(l) = &d.limit {
                l.validate(&d.name).map_err(SchemaError::Invalid)?;
            }
            let id = ChannelId(channels.len() as u16);
            // It is written whenever an input is, so it needs as much room as its busiest input.
            capacities.push(inputs.iter().map(|c| capacities[c.0 as usize]).max().unwrap_or(file.store.capacity));
            if d.decimals.is_some_and(|d| d > 9) {
                return Err(SchemaError::Invalid(format!("derived channel '{}': decimals is at most 9", d.name)));
            }
            channels.push(ChannelInfo {
                id: id.0,
                name: d.name.clone(),
                unit: d.unit.clone(),
                frame: None,
                kind: "derived".into(),
                expr: Some(d.expr.clone()),
                states: parse_states(&d.name, &d.states)?,
                limit: d.limit,
                sensor: None,
                label: d.label.clone(),
                decimals: d.decimals,
            });
            derived.push(Derived { channel: id, expr, inputs });
        }
        let limits: Vec<Option<LimitSpec>> = channels.iter().map(|c| c.limit).collect();

        let budget = file.store.memory_budget_mb.saturating_mul(1 << 20);
        let wanted: usize = capacities.iter().map(|c| c * BYTES_PER_SAMPLE).sum();
        let capacity_scaled = wanted > budget;
        if capacity_scaled {
            let factor = budget as f64 / wanted as f64;
            for c in capacities.iter_mut() {
                *c = ((*c as f64 * factor) as usize).max(MIN_CAPACITY);
            }
            let after: usize = capacities.iter().map(|c| c * BYTES_PER_SAMPLE).sum();
            if after > budget {
                return bad(format!(
                    "store.memory_budget_mb = {} is too small for {} channels: the minimum of {MIN_CAPACITY} samples per channel needs {} MB",
                    file.store.memory_budget_mb,
                    capacities.len(),
                    after.div_ceil(1 << 20)
                ));
            }
            warnings.push(format!(
                "channel buffers were configured for {} MB but store.memory_budget_mb is {}. Every buffer was scaled to {:.1}% of its configured size. Set store.retention_s and packet rate_hz, or raise the budget",
                wanted.div_ceil(1 << 20),
                file.store.memory_budget_mb,
                factor * 100.0
            ));
        }
        // History each packet's channels will hold, for the warnings below.
        {
            let mut ch = 0usize;
            let mut unrated = Vec::new();
            for p in &file.packets {
                let cap = capacities[ch];
                ch += p.fields.len();
                match p.rate_hz {
                    Some(rate) => {
                        let seconds = cap as f64 / rate;
                        let wanted_s = file.store.retention_s.unwrap_or(0.0).min(file.store.capacity as f64 / rate);
                        if seconds < 10.0 && seconds < wanted_s {
                            warnings.push(format!(
                                "packet '{}' at {rate} Hz keeps only {seconds:.1} s of history in memory after budget scaling. Plots cannot look back further. The recording is unaffected",
                                p.name
                            ));
                        }
                    }
                    None => unrated.push(p.name.as_str()),
                }
            }
            if file.store.retention_s.is_some() && !unrated.is_empty() {
                warnings.push(format!(
                    "store.retention_s is set but these packets have no rate_hz, so their channels get the full store.capacity of {} samples: {}",
                    file.store.capacity,
                    unrated.join(", ")
                ));
            }
            if file.store.retention_s.is_none() && capacities.len() > 256 {
                warnings.push(format!(
                    "{} channels and no store.retention_s: every channel gets the same buffer of {} samples whatever its rate. Declare rate_hz per packet and set store.retention_s to size them by time",
                    capacities.len(),
                    capacities[0]
                ));
            }
        }
        if file.store.memory_budget_mb > 4096 {
            warnings.push(format!(
                "store.memory_budget_mb = {} allows channel buffers to grow past 4 GB. Check the machine has that much free memory",
                file.store.memory_budget_mb
            ));
        }
        for (key, addr) in [("link.udp", &file.link.udp), ("server.tcp", &file.server.tcp)] {
            let host = addr
                .rsplit_once(':')
                .map_or(addr.as_str(), |(h, _)| h)
                .trim_matches(|c| c == '[' || c == ']');
            let loopback = host == "localhost" || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
            if !loopback {
                warnings.push(if key == "link.udp" {
                    format!("{key} = \"{addr}\" accepts telemetry from other machines. Datagrams are not authenticated: anything that can reach this port can inject data")
                } else {
                    format!("{key} = \"{addr}\" is not a loopback address. The daemon will refuse to start: the client stream is unauthenticated and is served on loopback only")
                });
            }
        }
        let analysis = match file.analysis {
            None => None,
            Some(a) => {
                if a.module.trim().is_empty() {
                    return bad("analysis.module is empty".into());
                }
                let mut inputs = std::collections::BTreeMap::new();
                for (role, name) in &a.inputs {
                    let Some(ch) = channels.iter().find(|c| &c.name == name) else {
                        return bad(format!("analysis.inputs.{role} = \"{name}\" is not a channel in this mission"));
                    };
                    inputs.insert(role.clone(), ChannelId(ch.id));
                }
                if let Some((k, v)) = a.params.iter().find(|(_, v)| !v.is_finite()) {
                    return bad(format!("analysis.params.{k} = {v} is not finite"));
                }
                let named = a
                    .plugin
                    .as_deref()
                    .is_some_and(|p| !p.is_empty() && p.len() <= 64 && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
                if (a.module == "external") != a.plugin.is_some() || (a.plugin.is_some() && !named) {
                    return bad(
                        "analysis: module = \"external\" needs plugin = \"<name>\" (letters, digits, '-' and '_'), and only that module takes one"
                            .into(),
                    );
                }
                Some(AnalysisSpec {
                    module: a.module,
                    plugin: a.plugin,
                    inputs,
                    params: a.params,
                })
            }
        };
        Ok(Mission {
            name: file.mission.name,
            udp: file.link.udp,
            tcp: file.server.tcp,
            capacity: capacities.iter().copied().max().unwrap_or(file.store.capacity),
            capacities,
            capacity_scaled,
            warnings,
            channels,
            // The counter wraps in its own unit. Under VTP that unit is microseconds.
            // Under raw framing it is whatever the timestamp field counts in.
            time_wrap_us: file.link.time_wrap_bits.map(|b| {
                let per_count = layouts
                    .iter()
                    .flatten()
                    .find_map(|l| match l.time {
                        Some(TimeSrc::Field(_, _, us, _)) => Some(us),
                        _ => None,
                    })
                    .unwrap_or(1.0);
                ((1u64 << b) as f64 * per_count) as u64
            }),
            clock_reset_us: (file.link.clock_reset_s * 1e6) as i64,
            framing: file.link.framing,
            raw_id_offset: file.link.raw_id_offset,
            raw_single,
            apids,
            can_ids,
            analysis,
            derived,
            limits,
            system: None,
            source,
            layouts,
        })
    }

    /// Payload size in bytes for a packet id, if the schema defines it.
    pub fn payload_len(&self, packet_id: u8) -> Option<usize> {
        self.layouts[packet_id as usize].as_ref().map(|l| l.payload_len)
    }

    /// Raw framing: work out which packet a datagram is and what vehicle time it carries.
    /// Returns a header to decode it with. `seq` is 0 and `t_vehicle_us` is None when the
    /// packet declares no timestamp field (the caller then uses the receive time).
    pub fn raw_header(&self, datagram: &[u8]) -> Result<(Header, Option<u64>), DecodeError> {
        let packet_id = match self.raw_id_offset {
            Some(o) => *datagram.get(o).ok_or(DecodeError::PayloadLength {
                packet_id: 0,
                expected: o + 1,
                actual: datagram.len(),
            })?,
            None => self.raw_single.unwrap_or(0),
        };
        let Some(layout) = &self.layouts[packet_id as usize] else {
            return Err(DecodeError::UnknownPacket(packet_id));
        };
        if datagram.len() != layout.payload_len {
            return Err(DecodeError::PayloadLength {
                packet_id,
                expected: layout.payload_len,
                actual: datagram.len(),
            });
        }
        let time = layout.time.map(|t| read_time(datagram, t));
        Ok((
            Header {
                packet_id,
                seq: 0,
                t_vehicle_us: time.unwrap_or(0),
                payload_len: datagram.len() as u16,
            },
            time,
        ))
    }

    /// Among the packets with this APID or CAN id, the one whose length and select conditions
    /// fit the data. Ones with conditions are tried first; one without is the fallback.
    fn pick(&self, ids: impl Iterator<Item = u8> + Clone, data: &[u8]) -> Result<u8, DecodeError> {
        let mut seen = None;
        for with_select in [true, false] {
            for id in ids.clone() {
                let Some(l) = self.layouts[id as usize].as_ref() else { continue };
                if l.select.is_empty() == with_select {
                    continue;
                }
                seen.get_or_insert((id, l.payload_len));
                if l.payload_len == data.len() && l.select.iter().all(|c| c.holds(data)) {
                    return Ok(id);
                }
            }
        }
        Err(match seen {
            // One packet, wrong length: say so the way other framings do.
            Some((packet_id, expected)) if ids.clone().count() == 1 => DecodeError::PayloadLength {
                packet_id,
                expected,
                actual: data.len(),
            },
            Some((packet_id, _)) => DecodeError::NoSelectMatches(packet_id),
            None => DecodeError::UnknownPacket(0),
        })
    }

    /// CCSDS framing: read the primary header, find the packet by APID, and return a header to
    /// decode the data field with, the timestamp if the packet has one, and the APID and
    /// 14-bit sequence count for the caller's gap check. The payload is `&datagram[6..]`.
    pub fn ccsds_header(&self, datagram: &[u8]) -> Result<(Header, Option<u64>, u16, u16), DecodeError> {
        if datagram.len() < 7 {
            return Err(DecodeError::BadSpacePacket("shorter than a 6-byte header and 1 byte of data"));
        }
        let w0 = u16::from_be_bytes([datagram[0], datagram[1]]);
        if w0 >> 13 != 0 {
            return Err(DecodeError::BadSpacePacket("version number is not 0"));
        }
        let apid = w0 & 0x07ff;
        let w1 = u16::from_be_bytes([datagram[2], datagram[3]]);
        if w1 >> 14 != 0b11 {
            return Err(DecodeError::BadSpacePacket(
                "a segment of a larger packet; segmented packets aren't reassembled",
            ));
        }
        let count = w1 & 0x3fff;
        let len = u16::from_be_bytes([datagram[4], datagram[5]]) as usize + 1;
        if len != datagram.len() - 6 {
            return Err(DecodeError::BadSpacePacket("its length field disagrees with the datagram"));
        }
        if !self.apids.iter().any(|(a, _)| *a == apid) {
            return Err(DecodeError::UnknownApid(apid));
        }
        let data = &datagram[6..];
        let packet_id = self.pick(self.apids.iter().filter(|(a, _)| *a == apid).map(|(_, id)| *id), data)?;
        let layout = self.layouts[packet_id as usize].as_ref().ok_or(DecodeError::UnknownPacket(packet_id))?;
        let time = layout.time.map(|t| read_time(data, t));
        Ok((
            Header {
                packet_id,
                seq: 0,
                t_vehicle_us: time.unwrap_or(0),
                payload_len: data.len() as u16,
            },
            time,
            apid,
            count,
        ))
    }

    /// CAN framing: find the packet by identifier. The payload is `&datagram[4..]`, and a frame
    /// shorter or longer than the packet's fields is a payload length error.
    pub fn can_header(&self, datagram: &[u8]) -> Result<(Header, Option<u64>), DecodeError> {
        if datagram.len() < 4 {
            return Err(DecodeError::PayloadLength {
                packet_id: 0,
                expected: 4,
                actual: datagram.len(),
            });
        }
        let raw = u32::from_be_bytes([datagram[0], datagram[1], datagram[2], datagram[3]]);
        // Bit 31 says extended; bits 29 and 30 (SocketCAN's RTR and error flags) are not ours.
        let key = if raw & 0x8000_0000 != 0 {
            (raw & 0x1fff_ffff) | 0x8000_0000
        } else {
            raw & 0x7ff
        };
        if !self.can_ids.iter().any(|(k, _)| *k == key) {
            return Err(DecodeError::UnknownCanId(key));
        }
        let data = &datagram[4..];
        let packet_id = self.pick(self.can_ids.iter().filter(|(k, _)| *k == key).map(|(_, id)| *id), data)?;
        let layout = self.layouts[packet_id as usize].as_ref().ok_or(DecodeError::UnknownPacket(packet_id))?;
        let time = layout.time.map(|t| read_time(data, t));
        Ok((
            Header {
                packet_id,
                seq: 0,
                t_vehicle_us: time.unwrap_or(0),
                payload_len: data.len() as u16,
            },
            time,
        ))
    }

    /// Memory the channel buffers use once every one of them is full.
    pub fn store_bytes_when_full(&self) -> usize {
        self.capacities.iter().map(|c| c * BYTES_PER_SAMPLE).sum()
    }

    /// Bind a system definition to this mission: every channel it names must exist here, and
    /// every unit it states must agree.
    pub fn with_system(mut self, system_toml: &str) -> Result<Mission, crate::system::SystemError> {
        self.system = Some(std::sync::Arc::new(crate::system::Bound::new(system_toml, &self)?));
        Ok(self)
    }

    /// Replace the limits of the named channels. A limit with no bands removes that channel's
    /// limit. This is how limits set in the workstation reach the daemon without the mission
    /// file being rewritten. An unknown channel or a band out of order is an error.
    pub fn with_limits(mut self, limits: &std::collections::BTreeMap<String, LimitSpec>) -> Result<Mission, String> {
        for (name, spec) in limits {
            let id = self
                .channel_by_name(name)
                .ok_or(format!("limits name '{name}', which is not a channel of mission {}", self.name))?
                .0 as usize;
            let none = spec.alarm_low.is_none() && spec.warn_low.is_none() && spec.warn_high.is_none() && spec.alarm_high.is_none();
            if !none {
                spec.validate(name)?;
            }
            let value = (!none).then_some(*spec);
            self.limits[id] = value;
            self.channels[id].limit = value;
        }
        Ok(self)
    }

    pub fn channel_by_name(&self, name: &str) -> Option<ChannelId> {
        self.channels.iter().find(|c| c.name == name).map(|c| ChannelId(c.id))
    }

    /// Decode one validated frame. Calls `sink(channel, engineering_value)` per field.
    /// Does not allocate.
    #[inline]
    pub fn decode(&self, header: &Header, payload: &[u8], mut sink: impl FnMut(ChannelId, f64)) -> Result<(), DecodeError> {
        let Some(layout) = &self.layouts[header.packet_id as usize] else {
            return Err(DecodeError::UnknownPacket(header.packet_id));
        };
        if payload.len() != layout.payload_len {
            return Err(DecodeError::PayloadLength {
                packet_id: header.packet_id,
                expected: layout.payload_len,
                actual: payload.len(),
            });
        }
        for f in &layout.fields {
            let n = f.ty.size();
            let bytes = &payload[f.offset..f.offset + n];
            let mut raw = if f.big_endian {
                let mut le = [0u8; 8];
                for (i, b) in bytes.iter().rev().enumerate() {
                    le[i] = *b;
                }
                f.ty.read(&le[..n])
            } else {
                f.ty.read(bytes)
            };
            if let Some((lo, mask, signed)) = f.bits {
                // Bit fields are unsigned integers of at most 64 bits. Read them exactly, not through f64.
                let mut le = [0u8; 8];
                if f.big_endian {
                    for (i, b) in bytes.iter().rev().enumerate() {
                        le[i] = *b;
                    }
                } else {
                    le[..n].copy_from_slice(bytes);
                }
                let v = (u64::from_le_bytes(le) >> lo) & mask;
                // Sign-extend from the top bit of the field.
                raw = if signed && mask != u64::MAX && v > mask >> 1 {
                    v as f64 - (mask as f64 + 1.0)
                } else if signed {
                    v as i64 as f64
                } else {
                    v as f64
                };
            }
            sink(f.channel, f.conv.apply(raw));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"
[mission]
name = "t"
[[packet]]
id = 1
name = "imu"
  [[packet.field]]
  name = "az"
  type = "i16"
  scale = 0.01
  unit = "m/s^2"
  [[packet.field]]
  name = "temp"
  type = "u8"
  offset = -40.0
  unit = "degC"
[[packet]]
id = 2
name = "baro"
  [[packet.field]]
  name = "alt"
  type = "f32"
  unit = "m"
"#;

    #[test]
    fn integer_fields_show_the_decimals_their_scale_resolves() {
        assert_eq!(integer_decimals(1.0, 0.0), 0);
        assert_eq!(integer_decimals(1.0, -40.0), 0);
        assert_eq!(integer_decimals(0.01, 0.0), 2);
        assert_eq!(integer_decimals(0.25, 0.0), 2);
        assert_eq!(integer_decimals(0.5, 0.0), 1);
        assert_eq!(integer_decimals(1.0, 0.5), 1);
        assert_eq!(integer_decimals(1.0 / 3.0, 0.0), 6);
        let m = Mission::from_toml(GOOD).unwrap();
        // i16 at 0.01, u8 with an offset, and a float, which is left to the console.
        let d: Vec<_> = m.channels.iter().map(|c| c.decimals).collect();
        assert_eq!(d, vec![Some(2), Some(0), None]);
        let labelled = GOOD.replace(
            "  name = \"alt\"\n  type = \"f32\"",
            "  name = \"alt\"\n  type = \"f32\"\n  label = \"Altitude\"\n  decimals = 1",
        );
        let m = Mission::from_toml(&labelled).unwrap();
        assert_eq!(m.channels[2].label.as_deref(), Some("Altitude"));
        assert_eq!(m.channels[2].decimals, Some(1));
        assert!(Mission::from_toml(&labelled.replace("decimals = 1", "decimals = 12")).is_err());
    }

    #[test]
    fn decodes_scaled_fields() {
        let m = Mission::from_toml(GOOD).unwrap();
        assert_eq!(m.channels.len(), 3);
        assert_eq!(m.channels[0].name, "imu.az");
        assert_eq!(m.payload_len(1), Some(3));
        let h = Header {
            packet_id: 1,
            seq: 0,
            t_vehicle_us: 0,
            payload_len: 3,
        };
        let mut got = vec![];
        m.decode(&h, &[0x18, 0xFC, 65], |c, v| got.push((c.0, v))).unwrap(); // -1000, 65
        assert_eq!(got[0].0, 0);
        assert!((got[0].1 - (-10.0)).abs() < 1e-12);
        assert_eq!(got[1], (1, 25.0));
    }

    #[test]
    fn rejects_wrong_length_and_unknown_id() {
        let m = Mission::from_toml(GOOD).unwrap();
        let h = Header {
            packet_id: 1,
            seq: 0,
            t_vehicle_us: 0,
            payload_len: 2,
        };
        assert!(matches!(m.decode(&h, &[0, 0], |_, _| {}), Err(DecodeError::PayloadLength { .. })));
        let h = Header {
            packet_id: 9,
            seq: 0,
            t_vehicle_us: 0,
            payload_len: 0,
        };
        assert_eq!(m.decode(&h, &[], |_, _| {}), Err(DecodeError::UnknownPacket(9)));
    }

    #[test]
    fn buffers_are_sized_from_rate_and_retention() {
        let text = GOOD
            .replace("name = \"imu\"", "name = \"imu\"\nrate_hz = 100.0")
            .replace("[[packet]]\nid = 1", "[store]\ncapacity = 100000\nretention_s = 60.0\n[[packet]]\nid = 1");
        let m = Mission::from_toml(&text).unwrap();
        // imu: 100 Hz x 60 s = 6,000 samples. baro has no rate, so it gets the cap.
        assert_eq!(m.capacities, vec![6000, 6000, 100_000]);
        assert!(!m.capacity_scaled);
        assert_eq!(m.store_bytes_when_full(), (6000 + 6000 + 100_000) * BYTES_PER_SAMPLE);
        // A retention that would exceed the cap is clamped to it.
        let m = Mission::from_toml(&text.replace("retention_s = 60.0", "retention_s = 1e9")).unwrap();
        assert_eq!(m.capacities[0], 100_000);
        // A tiny rate still gets the minimum buffer.
        let m = Mission::from_toml(&text.replace("rate_hz = 100.0", "rate_hz = 0.001")).unwrap();
        assert_eq!(m.capacities[0], MIN_CAPACITY);
    }

    #[test]
    fn memory_budget_scales_every_buffer() {
        let text = GOOD.replace(
            "[[packet]]\nid = 1",
            "[store]\ncapacity = 1000000\nmemory_budget_mb = 1\n[[packet]]\nid = 1",
        );
        let m = Mission::from_toml(&text).unwrap();
        assert!(m.capacity_scaled);
        assert!(m.store_bytes_when_full() <= 1 << 20, "{} bytes", m.store_bytes_when_full());
        assert!(m.capacities.iter().all(|c| *c == m.capacities[0] && *c >= MIN_CAPACITY));
    }

    #[test]
    fn questionable_settings_produce_warnings_that_name_the_setting() {
        let warn = |text: &str| Mission::from_toml(text).unwrap().warnings.join("\n");
        // No version key.
        assert!(warn(GOOD).contains("downrange_schema"));
        let v1 = format!("downrange_schema = 1\n{GOOD}");
        assert_eq!(warn(&v1), "", "a plain mission with a version key is clean");
        let old = format!("vectra_schema = 1\n{GOOD}");
        assert_eq!(warn(&old), "", "the key from before the rename is read the same way");
        // Retention set, but no packet says how fast it arrives.
        let w = warn(&v1.replace("[[packet]]\nid = 1", "[store]\nretention_s = 60\n[[packet]]\nid = 1"));
        assert!(w.contains("retention_s is set") && w.contains("imu") && w.contains("baro"), "{w}");
        // The budget cuts a declared retention down to a couple of seconds.
        let w = warn(
            &v1.replace(
                "[[packet]]\nid = 1",
                "[store]\ncapacity = 1000000\nretention_s = 600\nmemory_budget_mb = 1\n[[packet]]\nid = 1",
            )
            .replace("name = \"imu\"", "name = \"imu\"\nrate_hz = 10000")
            .replace("name = \"baro\"", "name = \"baro\"\nrate_hz = 10000"),
        );
        assert!(w.contains("scaled to") && w.contains("keeps only"), "{w}");
        // Telemetry from other machines is allowed but called out. A non-loopback client stream is called out as fatal.
        let w = warn(&v1.replace(
            "[[packet]]\nid = 1",
            "[link]\nudp = \"0.0.0.0:48620\"\n[server]\ntcp = \"192.168.1.5:48621\"\n[[packet]]\nid = 1",
        ));
        assert!(
            w.contains("link.udp") && w.contains("not authenticated") && w.contains("server.tcp") && w.contains("refuse to start"),
            "{w}"
        );
        // A very large budget is legal, and flagged.
        let w = warn(&v1.replace("[[packet]]\nid = 1", "[store]\nmemory_budget_mb = 8192\n[[packet]]\nid = 1"));
        assert!(w.contains("past 4 GB"), "{w}");
    }

    #[test]
    fn a_capacity_below_the_minimum_buffer_with_retention_set_does_not_panic() {
        let text = format!("downrange_schema = 1\n{GOOD}")
            .replace("[[packet]]\nid = 1", "[store]\ncapacity = 16\nretention_s = 60\n[[packet]]\nid = 1")
            .replace("name = \"imu\"", "name = \"imu\"\nrate_hz = 100");
        let m = Mission::from_toml(&text).unwrap();
        assert!(m.capacities.iter().all(|c| *c == 16), "{:?}", m.capacities);
    }

    const RICH: &str = r#"
downrange_schema = 2
[mission]
name = "rich"
[[packet]]
id = 1
name = "eng"
  [[packet.field]]
  name = "pc_counts"
  type = "u16"
  endian = "big"
  [[packet.field]]
  name = "temp"
  type = "u16"
  poly = [-40.0, 0.5, 0.001]
  unit = "degC"
  limit = { warn_high = 60.0, alarm_high = 75.0, persist = 2 }
  [[packet.field]]
  name = "therm"
  type = "u8"
  table = [[0, -20.0], [100, 25.0], [200, 150.0]]
  [[packet.field]]
  name = "status"
  type = "u8"
  [[packet.field]]
  name = "armed"
  type = "u8"
  at = 5
  bits = [0, 1]
  [[packet.field]]
  name = "mode"
  type = "u8"
  at = 5
  bits = [1, 3]
  states = { "0" = "IDLE", "1" = "FILL", "5" = "FIRE" }
[[derived]]
name = "eng.pc"
expr = "eng.pc_counts * 0.5 - 100"
unit = "kPa"
[[derived]]
name = "eng.thrust"
expr = "max(eng.pc, 0) * 2"
unit = "N"
limit = { alarm_high = 1500.0 }
"#;

    #[test]
    fn conversions_bit_fields_byte_order_and_state_names() {
        let m = Mission::from_toml(RICH).unwrap();
        assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        assert_eq!(m.payload_len(1), Some(6), "two fields share byte 5 through `at`");
        // pc_counts 0x0102 big-endian, temp raw 100, therm raw 150, status 7, byte 5 = 0b1011 (armed, mode 5)
        let payload = [0x01, 0x02, 100, 0, 150, 0b0000_1011];
        let h = Header {
            packet_id: 1,
            seq: 0,
            t_vehicle_us: 0,
            payload_len: 6,
        };
        let mut got = Vec::new();
        m.decode(&h, &payload, |ch, v| got.push((m.channels[ch.0 as usize].name.clone(), v)))
            .unwrap();
        let v = |n: &str| got.iter().find(|(k, _)| k == n).unwrap().1;
        assert_eq!(v("eng.pc_counts"), 258.0);
        assert_eq!(v("eng.temp"), -40.0 + 0.5 * 100.0 + 0.001 * 100.0 * 100.0);
        assert_eq!(v("eng.therm"), 25.0 + (150.0 - 25.0) * 0.5);
        assert_eq!(v("eng.armed"), 1.0);
        assert_eq!(v("eng.mode"), 5.0);
        let mode = &m.channels[m.channel_by_name("eng.mode").unwrap().0 as usize];
        assert_eq!(mode.state_name(5.0), Some("FIRE"));
        assert_eq!(mode.state_name(2.0), None);
        assert_eq!(mode.state_name(1.5), None);
        // The table holds its end values outside its range.
        let mut ends = Vec::new();
        for raw in [0u8, 255] {
            let p = [0, 0, 0, 0, raw, 0];
            m.decode(&h, &p, |ch, v| {
                if m.channels[ch.0 as usize].name == "eng.therm" {
                    ends.push(v)
                }
            })
            .unwrap();
        }
        assert_eq!(ends, vec![-20.0, 150.0]);
    }

    #[test]
    fn derived_channels_are_compiled_in_order_and_carry_limits() {
        let m = Mission::from_toml(RICH).unwrap();
        assert_eq!(m.derived.len(), 2);
        let pc = m.channel_by_name("eng.pc").unwrap();
        let thrust = m.channel_by_name("eng.thrust").unwrap();
        assert_eq!(m.derived[0].channel, pc);
        assert_eq!(m.derived[0].inputs, vec![m.channel_by_name("eng.pc_counts").unwrap()]);
        assert_eq!(m.derived[1].inputs, vec![pc], "a derived channel can read one defined above it");
        let info = &m.channels[thrust.0 as usize];
        assert_eq!((info.kind.as_str(), info.unit.as_str()), ("derived", "N"));
        assert_eq!(info.expr.as_deref(), Some("max(eng.pc, 0) * 2"));
        assert_eq!(m.limits[thrust.0 as usize].unwrap().alarm_high, Some(1500.0));
        assert_eq!(m.limits[m.channel_by_name("eng.temp").unwrap().0 as usize].unwrap().persist, 2);
        assert_eq!(m.limits.len(), m.channels.len());
        assert_eq!(m.capacities.len(), m.channels.len());
        assert_eq!(m.derived[0].expr.eval(&[258.0]), 29.0);
    }

    #[test]
    fn mistakes_in_the_new_keys_are_reported_by_name() {
        let err = |from: &str, to: &str| {
            let t = RICH.replace(from, to);
            assert_ne!(t, RICH, "test edit did not apply: {from}");
            Mission::from_toml(&t).unwrap_err().to_string()
        };
        assert!(err("expr = \"max(eng.pc, 0) * 2\"", "expr = \"eng.nope * 2\"").contains("unknown channel 'eng.nope'"));
        assert!(
            err("expr = \"eng.pc_counts * 0.5 - 100\"", "expr = \"eng.thrust + 1\"").contains("unknown channel 'eng.thrust'"),
            "no forward references"
        );
        assert!(err("expr = \"max(eng.pc, 0) * 2\"", "expr = \"1 + 2\"").contains("uses no channel"));
        assert!(err("name = \"eng.thrust\"", "name = \"eng.temp\"").contains("defined twice"));
        assert!(err("poly = [-40.0, 0.5, 0.001]", "poly = []").contains("1 to 8 finite coefficients"));
        assert!(err("poly = [-40.0, 0.5, 0.001]", "poly = [1.0]\n  scale = 2.0").contains("replace scale and offset"));
        assert!(err("[200, 150.0]]", "[50, 150.0]]").contains("strictly ascending"));
        assert!(err("bits = [1, 3]", "bits = [6, 3]").contains("must fit in its 8 bits"));
        assert!(err("endian = \"big\"", "endian = \"middle\"").contains("not \"little\" or \"big\""));
        assert!(err("\"5\" = \"FIRE\"", "\"five\" = \"FIRE\"").contains("not an integer"));
        assert!(err("limit = { alarm_high = 1500.0 }", "limit = { warn_high = 9.0, alarm_high = 1.0 }").contains("out of order"));
        assert!(err("downrange_schema = 2", "downrange_schema = 3").contains("newer"));
    }

    #[test]
    fn schema_version_is_checked() {
        assert!(Mission::from_toml(&format!("downrange_schema = 1\n{GOOD}")).is_ok());
        let e = Mission::from_toml(&format!("downrange_schema = 7\n{GOOD}")).unwrap_err().to_string();
        assert!(e.contains("version 7 is newer") && e.contains("Upgrade Downrange"), "{e}");
        assert!(Mission::from_toml(&format!("downrange_schema = 0\n{GOOD}")).is_err());
    }

    #[test]
    fn analysis_binding_is_validated() {
        let ok = format!("{GOOD}\n[analysis]\nmodule = \"rocket-vertical\"\n[analysis.inputs]\naccel = \"imu.az\"\nbaro = \"baro.alt\"\n[analysis.params]\nbeta = 880.0\n");
        let m = Mission::from_toml(&ok).unwrap();
        let a = m.analysis.unwrap();
        assert_eq!(a.module, "rocket-vertical");
        assert_eq!(a.inputs["accel"], ChannelId(0));
        assert_eq!(a.inputs["baro"], ChannelId(2));
        assert_eq!(a.params["beta"], 880.0);
        let bad = ok.replace("imu.az", "imu.nope");
        assert!(matches!(Mission::from_toml(&bad), Err(SchemaError::Invalid(_))));
        assert!(Mission::from_toml(GOOD).unwrap().analysis.is_none());
    }

    #[test]
    fn raw_framing_reads_id_and_time_from_the_packet_itself() {
        // An existing system's packet: [id u8][time_ms u32][alt f32]. No Downrange header anywhere.
        let text = r#"
[mission]
name = "legacy"
[link]
framing = "raw"
raw_id_offset = 0
[[packet]]
id = 0xA1
name = "nav"
  [[packet.field]]
  name = "id"
  type = "u8"
  [[packet.field]]
  name = "t"
  type = "u32"
  time = "ms"
  [[packet.field]]
  name = "alt"
  type = "f32"
  unit = "m"
[[packet]]
id = 0xA2
name = "pwr"
  [[packet.field]]
  name = "id"
  type = "u8"
  [[packet.field]]
  name = "volts"
  type = "u16"
  scale = 0.001
"#;
        let m = Mission::from_toml(text).unwrap();
        assert_eq!(m.framing, Framing::Raw);
        let mut nav = vec![0xA1];
        nav.extend_from_slice(&2500u32.to_le_bytes());
        nav.extend_from_slice(&123.5f32.to_le_bytes());
        let (h, t) = m.raw_header(&nav).unwrap();
        assert_eq!((h.packet_id, t), (0xA1, Some(2_500_000)));
        let mut got = vec![];
        m.decode(&h, &nav, |c, v| got.push((c.0, v))).unwrap();
        assert_eq!(got, vec![(0, 161.0), (1, 2500.0), (2, 123.5)]);
        // A packet with no timestamp field reports None; the daemon uses the receive time.
        let (h, t) = m.raw_header(&[0xA2, 0x08, 0x20]).unwrap();
        assert_eq!((h.packet_id, t), (0xA2, None));
        // Wrong size, unknown id, empty datagram: errors, not panics.
        assert!(matches!(m.raw_header(&[0xA1, 1, 2]), Err(DecodeError::PayloadLength { .. })));
        assert_eq!(m.raw_header(&[0x77, 0, 0]).unwrap_err(), DecodeError::UnknownPacket(0x77));
        assert!(m.raw_header(&[]).is_err());
        // Two packet types without an id offset cannot be told apart.
        assert!(Mission::from_toml(&text.replace("raw_id_offset = 0\n", "")).is_err());
        // Time markers are refused under VTP framing, where the header carries the time.
        assert!(Mission::from_toml(&text.replace("framing = \"raw\"\nraw_id_offset = 0\n", "")).is_err());
        assert!(Mission::from_toml(&text.replace("time = \"ms\"", "time = \"fortnights\"")).is_err());
    }

    #[test]
    fn rejects_bad_schemas() {
        let dup_id = GOOD.replace("id = 2", "id = 1");
        assert!(matches!(Mission::from_toml(&dup_id), Err(SchemaError::Invalid(_))));
        let zero_scale = GOOD.replace("scale = 0.01", "scale = 0.0");
        assert!(matches!(Mission::from_toml(&zero_scale), Err(SchemaError::Invalid(_))));
        let unknown_key = GOOD.replace("unit = \"m\"", "unitt = \"m\"");
        assert!(matches!(Mission::from_toml(&unknown_key), Err(SchemaError::Parse(_))));
        let bad_type = GOOD.replace("\"f32\"", "\"f16\"");
        assert!(matches!(Mission::from_toml(&bad_type), Err(SchemaError::Parse(_))));
        assert!(Mission::from_toml("not toml [").is_err());
    }

    const CCSDS: &str = r#"
downrange_schema = 2
[mission]
name = "cubesat"
[link]
framing = "ccsds"
[[packet]]
id = 1
name = "hk"
apid = 100
  [[packet.field]]
  name = "t"
  type = "u32"
  endian = "big"
  time = "s"
  [[packet.field]]
  name = "vbat"
  type = "u16"
  endian = "big"
  scale = 0.001
  unit = "V"
[[packet]]
id = 2
name = "adcs"
apid = 2047
  [[packet.field]]
  name = "mode"
  type = "u8"
"#;

    /// A space packet: version 0, type 0, no secondary header flag, unsegmented.
    fn space_packet(apid: u16, count: u16, data: &[u8]) -> Vec<u8> {
        let mut p = Vec::new();
        p.extend_from_slice(&(apid & 0x07ff).to_be_bytes());
        p.extend_from_slice(&(0xc000 | (count & 0x3fff)).to_be_bytes());
        p.extend_from_slice(&((data.len() - 1) as u16).to_be_bytes());
        p.extend_from_slice(data);
        p
    }

    #[test]
    fn ccsds_packets_are_found_by_apid_with_big_endian_time() {
        let m = Mission::from_toml(CCSDS).unwrap();
        assert_eq!(m.framing, Framing::Ccsds);
        let mut data = 1_000u32.to_be_bytes().to_vec();
        data.extend_from_slice(&7_412u16.to_be_bytes());
        let p = space_packet(100, 5, &data);
        let (h, t, apid, count) = m.ccsds_header(&p).unwrap();
        assert_eq!((h.packet_id, t, apid, count), (1, Some(1_000_000_000), 100, 5));
        let mut got = Vec::new();
        m.decode(&h, &p[6..], |c, v| got.push((c.0, v))).unwrap();
        assert!((got[1].1 - 7.412).abs() < 1e-12, "{got:?}");
        let (h, t, ..) = m.ccsds_header(&space_packet(2047, 16383, &[3])).unwrap();
        assert_eq!((h.packet_id, t), (2, None));
    }

    #[test]
    fn what_isnt_a_space_packet_for_this_mission_is_refused() {
        let m = Mission::from_toml(CCSDS).unwrap();
        assert_eq!(m.ccsds_header(&space_packet(5, 0, &[1])).unwrap_err(), DecodeError::UnknownApid(5));
        let mut v1 = space_packet(2047, 0, &[1]);
        v1[0] |= 0x20;
        assert!(m.ccsds_header(&v1).unwrap_err().to_string().contains("version"));
        let mut seg = space_packet(2047, 0, &[1]);
        seg[2] &= 0x3f;
        assert!(m.ccsds_header(&seg).unwrap_err().to_string().contains("segment"));
        let mut long = space_packet(2047, 0, &[1]);
        long.push(0);
        assert!(m.ccsds_header(&long).unwrap_err().to_string().contains("length field"));
        assert!(matches!(
            m.ccsds_header(&space_packet(2047, 0, &[1, 2])),
            Err(DecodeError::PayloadLength { .. })
        ));
        assert!(m.ccsds_header(&[0; 6]).is_err());
    }

    #[test]
    fn ccsds_missions_must_give_each_packet_its_own_apid() {
        let err = |t: &str| Mission::from_toml(t).unwrap_err().to_string();
        assert!(err(&CCSDS.replace("apid = 2047", "apid = 100")).contains("both have apid 100"));
        assert!(err(&CCSDS.replace("apid = 2047", "apid = 2048")).contains("past 2047"));
        assert!(err(&CCSDS.replace("apid = 2047\n", "")).contains("needs an apid"));
        assert!(err(&CCSDS.replace("framing = \"ccsds\"", "framing = \"vtp\"")).contains("only applies with"));
    }

    #[test]
    fn a_big_endian_raw_timestamp_is_read_big_endian() {
        let text = r#"
downrange_schema = 2
[mission]
name = "r"
[link]
framing = "raw"
[[packet]]
id = 1
name = "p"
  [[packet.field]]
  name = "t"
  type = "u32"
  endian = "big"
  time = "ms"
"#;
        let m = Mission::from_toml(text).unwrap();
        let (_, t) = m.raw_header(&258u32.to_be_bytes()).unwrap();
        assert_eq!(t, Some(258_000));
    }

    #[test]
    fn signed_bit_fields_sign_extend() {
        let text = r#"
downrange_schema = 2
[mission]
name = "s"
[[packet]]
id = 1
name = "p"
  [[packet.field]]
  name = "temp"
  type = "u16"
  bits = [4, 12]
  signed = true
  scale = 0.1
  [[packet.field]]
  name = "flag"
  type = "u16"
  at = 0
  bits = [0, 4]
"#;
        let m = Mission::from_toml(text).unwrap();
        let h = Header {
            packet_id: 1,
            seq: 0,
            t_vehicle_us: 0,
            payload_len: 2,
        };
        let decode = |w: u16| {
            let mut got = Vec::new();
            m.decode(&h, &w.to_le_bytes(), |_, v| got.push(v)).unwrap();
            got
        };
        // 12 bits of 0xFFE = -2, then 0x7FF = 2047 and 0x800 = -2048.
        assert_eq!(decode((0xFFE << 4) | 0x5), vec![-0.2, 5.0]);
        assert!((decode(0x7FF << 4)[0] - 204.7).abs() < 1e-9);
        assert!((decode(0x800 << 4)[0] + 204.8).abs() < 1e-9);
        let no_bits = text.replace("  bits = [4, 12]\n", "");
        assert!(Mission::from_toml(&no_bits)
            .unwrap_err()
            .to_string()
            .contains("signed = true goes with bits"));
    }

    #[test]
    fn cuc_and_cds_time_codes_give_the_packet_time() {
        let text = |tc: &str| {
            format!(
                r#"
downrange_schema = 2
[mission]
name = "t"
[link]
framing = "ccsds"
[[packet]]
id = 1
name = "hk"
apid = 7
  [packet.timecode]
{tc}
  [[packet.field]]
  name = "v"
  type = "u8"
  at = 8
"#
            )
        };
        let pkt = |data: &[u8]| {
            let mut p = vec![0x00, 7, 0xc0, 0, 0, (data.len() - 1) as u8];
            p.extend_from_slice(data);
            p
        };
        // CUC 4+2: 2_000_000_000 s and 0x8000/0x10000 = half a second.
        let m = Mission::from_toml(&text("  format = \"cuc\"\n  coarse = 4\n  fine = 2")).unwrap();
        let mut d = 2_000_000_000u32.to_be_bytes().to_vec();
        d.extend_from_slice(&[0x80, 0x00, 0, 0, 9]);
        let (_, t, ..) = m.ccsds_header(&pkt(&d)).unwrap();
        assert_eq!(t, Some(2_000_000_000_500_000));
        // CDS 2-byte day, ms of day, 2 bytes of microseconds: day 24855, 12:00:00.250, +125 us.
        let m = Mission::from_toml(&text("  format = \"cds\"\n  day_octets = 2\n  submillis_octets = 2")).unwrap();
        let mut d = 24_855u16.to_be_bytes().to_vec();
        d.extend_from_slice(&43_200_250u32.to_be_bytes());
        d.extend_from_slice(&125u16.to_be_bytes());
        d.push(9);
        let (_, t, ..) = m.ccsds_header(&pkt(&d)).unwrap();
        assert_eq!(t, Some(24_855 * 86_400_000_000 + 43_200_250_000 + 125));
        // A timecode past the fields still counts in the payload length; bad shapes are refused.
        assert!(Mission::from_toml(&text("  format = \"cuc\"\n  coarse = 5")).is_err());
        assert!(Mission::from_toml(&text("  format = \"cds\"\n  submillis_octets = 3")).is_err());
        assert!(Mission::from_toml(&text("  format = \"gps\""))
            .unwrap_err()
            .to_string()
            .contains("not cuc or cds"));
    }

    #[test]
    fn packets_sharing_an_apid_are_picked_by_select() {
        let text = r#"
downrange_schema = 2
[mission]
name = "pus"
[link]
framing = "ccsds"
[[packet]]
id = 1
name = "hk"
apid = 50
select = [{ at = 0, type = "u8", value = 3 }, { at = 1, type = "u8", value = 25 }]
  [[packet.field]]
  name = "v"
  type = "u16"
  at = 2
  endian = "big"
[[packet]]
id = 2
name = "event"
apid = 50
select = [{ at = 0, type = "u8", value = 5 }]
  [[packet.field]]
  name = "code"
  type = "u8"
  at = 2
[[packet]]
id = 3
name = "other"
apid = 50
  [[packet.field]]
  name = "raw"
  type = "u32"
"#;
        let m = Mission::from_toml(text).unwrap();
        let pkt = |data: &[u8]| {
            let mut p = vec![0x00, 50, 0xc0, 0, 0, (data.len() - 1) as u8];
            p.extend_from_slice(data);
            p
        };
        assert_eq!(m.ccsds_header(&pkt(&[3, 25, 1, 2])).unwrap().0.packet_id, 1);
        assert_eq!(m.ccsds_header(&pkt(&[5, 0, 9])).unwrap().0.packet_id, 2);
        // Service 3, subservice 26: not housekeeping; same length as "other", which takes it.
        assert_eq!(m.ccsds_header(&pkt(&[3, 26, 1, 2])).unwrap().0.packet_id, 3);
        assert!(matches!(m.ccsds_header(&pkt(&[9, 9, 9, 9, 9])), Err(DecodeError::NoSelectMatches(_))));
        let twice = text.replace("select = [{ at = 0, type = \"u8\", value = 5 }]\n", "");
        assert!(Mission::from_toml(&twice)
            .unwrap_err()
            .to_string()
            .contains("no select to tell them apart"));
        let vtp = "downrange_schema = 2\n[mission]\nname = \"x\"\n[[packet]]\nid = 1\nname = \"p\"\nselect = [{ at = 0, type = \"u8\", value = 1 }]\n  [[packet.field]]\n  name = \"a\"\n  type = \"u8\"\n";
        assert!(Mission::from_toml(vtp)
            .unwrap_err()
            .to_string()
            .contains("only applies with CCSDS or CAN"));
    }
}
