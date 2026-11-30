//! Entry points for fuzzing. Each takes arbitrary bytes and must return without panicking,
//! hanging or asking for an unreasonable amount of memory.
//!
//! The libFuzzer targets in `fuzz/` and the mutation test in `tests/fuzz_smoke.rs` call the same
//! functions, so a crash found by one reproduces in the other.
//!
//! These are the places where Downrange parses bytes it did not produce:
//!
//! | Function | Input | Who can send it |
//! |---|---|---|
//! | `wire` | one VTP datagram | anything that can reach the UDP port |
//! | `raw` | one raw-framed datagram | anything that can reach the UDP port |
//! | `datagrams` | a sequence of datagrams through decode, clock tracking and analysis | same |
//! | `mission` | a mission TOML file | whoever supplies the file, or a recording that embeds one |
//! | `stream` | one client-stream message | a daemon the workstation connects to |
//! | `recording` | an MCAP recording | whoever supplies the file |
//! | `ccsds` | one CCSDS space packet | anything that can reach the UDP port |
//! | `can` | one CAN-framed datagram | anything that can reach the UDP port, or a candump stream |
//! | `devices` | bytes from a ground device: KISS/APRS, TeleDongle lines, a Modbus reply, candump lines | the radio, the TNC, the DAQ, the CAN bus |
//! | `imports` | a DBC, XTCE, AltOS or CATS file | whoever supplies the file |

use std::sync::{Arc, OnceLock};

use downrange_core::schema::Mission;
use downrange_core::store::ChannelStore;
use downrange_core::{ipc, wire};

use crate::{DecodeCore, Options, Stats};

const VTP_MISSION: &str = r#"
downrange_schema = 1
[mission]
name = "fuzz"
[link]
time_wrap_bits = 32
[store]
capacity = 256
[analysis]
module = "rocket-vertical"
[analysis.inputs]
accel = "imu.az"
baro = "baro.alt"
[analysis.params]
beta = 880.0
[[packet]]
id = 1
name = "imu"
  [[packet.field]]
  name = "az"
  type = "f32"
  [[packet.field]]
  name = "n"
  type = "i16"
  scale = 0.01
[[packet]]
id = 2
name = "baro"
  [[packet.field]]
  name = "alt"
  type = "f64"
  [[packet.field]]
  name = "count"
  type = "u64"
  bits = [3, 40]
  limit = { warn_high = 1000.0, alarm_high = 1e9, persist = 2 }
[[derived]]
name = "d.ratio"
expr = "imu.az / baro.alt + sqrt(imu.n) ^ 3"
limit = { alarm_low = -1e6, warn_low = -10.0, warn_high = 10.0, alarm_high = 1e6, hysteresis = 0.5 }
[[derived]]
name = "d.flag"
expr = "if(d.ratio > 1 and not (baro.count == 7), ln(d.ratio), atan2(imu.az, baro.alt))"
[[derived]]
name = "d.memory"
expr = "rate(imu.az) + integral(imu.az) + ema(imu.az, 0.01) + mean(imu.az, 7) + peak(imu.az) - valley(imu.az) + count(imu.az > 0) + rising(delta(imu.az) > prev(imu.az))"
"#;

const RAW_MISSION: &str = r#"
downrange_schema = 1
[mission]
name = "fuzz-raw"
[link]
framing = "raw"
raw_id_offset = 0
time_wrap_bits = 32
[store]
capacity = 256
[[packet]]
id = 1
name = "a"
  [[packet.field]]
  name = "id"
  type = "u8"
  [[packet.field]]
  name = "t"
  type = "u32"
  time = "ms"
  [[packet.field]]
  name = "x"
  type = "f32"
[[packet]]
id = 2
name = "b"
  [[packet.field]]
  name = "id"
  type = "u8"
  [[packet.field]]
  name = "t"
  type = "f64"
  time = "s"
  [[packet.field]]
  name = "y"
  type = "i64"
"#;

fn vtp_mission() -> Arc<Mission> {
    static M: OnceLock<Arc<Mission>> = OnceLock::new();
    M.get_or_init(|| Arc::new(Mission::from_toml(VTP_MISSION).expect("fuzz mission"))).clone()
}

fn raw_mission() -> Arc<Mission> {
    static M: OnceLock<Arc<Mission>> = OnceLock::new();
    M.get_or_init(|| Arc::new(Mission::from_toml(RAW_MISSION).expect("fuzz raw mission")))
        .clone()
}

/// One VTP datagram: header, CRC, then the payload against a schema.
pub fn wire(data: &[u8]) {
    if let Ok((header, payload)) = wire::parse(data) {
        let m = vtp_mission();
        let _ = m.decode(&header, payload, |_, v| {
            std::hint::black_box(v);
        });
    }
}

/// One raw-framed datagram: id lookup, embedded timestamp, payload.
pub fn raw(data: &[u8]) {
    let m = raw_mission();
    if let Ok((header, _)) = m.raw_header(data) {
        let _ = m.decode(&header, data, |_, v| {
            std::hint::black_box(v);
        });
    }
}

/// A sequence of datagrams through the daemon's whole decode path: framing, sequence and clock
/// tracking, the channel store and the analysis module. Format: repeated [flags, len_lo, len_hi, bytes].
/// Bit 0 of flags picks the raw-framed mission for the whole run (taken from the first record).
/// Bit 1 asks for the bytes to be wrapped in a valid VTP frame, so the fuzzer reaches past the CRC.
pub fn datagrams(data: &[u8]) {
    let use_raw = data.first().is_some_and(|f| f & 1 == 1);
    let mission = if use_raw { raw_mission() } else { vtp_mission() };
    let stats = Stats::default();
    let mut store = ChannelStore::with_capacities(&mission.capacities);
    let opts = Options::new(mission.clone());
    let Ok((mut engine, state)) = crate::make_engine(&opts, None, &stats) else {
        return;
    };
    let mut core = DecodeCore::new(mission);
    let mut rest = data;
    let mut rx_ns = 0u64;
    let mut framed = Vec::new();
    let mut seq = 0u32;
    while rest.len() >= 3 {
        let flags = rest[0];
        let len = (u16::from_le_bytes([rest[1], rest[2]]) as usize).min(rest.len() - 3);
        let (body, tail) = rest[3..].split_at(len);
        rest = tail;
        rx_ns += 1_000_000;
        let bytes: &[u8] = if flags & 2 != 0 && !use_raw && body.len() >= 9 {
            // id, 8 bytes of vehicle time, payload. Sequence numbers run in order unless the fuzzer
            // sends an unwrapped frame in between.
            framed.clear();
            let t = u64::from_le_bytes(body[1..9].try_into().unwrap());
            let payload = &body[9..body.len().min(9 + wire::MAX_PAYLOAD)];
            wire::encode(body[0], seq, t, payload, &mut framed);
            seq = seq.wrapping_add(1);
            &framed
        } else {
            body
        };
        core.handle(bytes, rx_ns, &mut store, &stats);
        engine.feed(&core.tapped, &state, &stats);
    }
    // The engine catches a panic in the analysis module so that telemetry keeps flowing.
    // Under fuzzing that panic is the finding, so surface it.
    assert!(
        stats.ana_state.load(std::sync::atomic::Ordering::Relaxed) != ipc::ANA_FAILED,
        "analysis module panicked on fuzzed telemetry"
    );
}

/// A mission file.
pub fn mission(data: &[u8]) {
    if let Ok(text) = std::str::from_utf8(data) {
        if let Ok(m) = Mission::from_toml(text) {
            // A mission that parses must stay inside its own memory budget.
            std::hint::black_box(m.store_bytes_when_full());
        }
    }
}

/// One message of the client stream, as the workstation would decode it. The first byte of the
/// input is the number of health fields the HELLO announced.
pub fn stream(data: &[u8]) {
    if let Some((n, body)) = data.split_first() {
        let _ = ipc::decode(body, *n as usize);
        let mut scratch = Vec::new();
        let mut r = body;
        while ipc::read_message(&mut r, &mut scratch).is_ok() {
            let _ = ipc::decode(&scratch, *n as usize);
        }
    }
}

/// A recording file. If it reads and carries a mission, run the offline decode over it too.
pub fn recording(data: &[u8]) {
    if let Ok(file) = crate::record::read_bytes(data) {
        if let Some(Ok(m)) = file.info.mission_toml.as_deref().map(Mission::from_toml) {
            let m = Arc::new(m);
            // Do not let a hostile embedded mission make the fuzzer allocate a huge store.
            if m.store_bytes_when_full() <= 64 << 20 {
                let stats = Stats::default();
                let mut store = ChannelStore::with_capacities(&m.capacities);
                let mut core = DecodeCore::new(m);
                for f in file.frames.iter().take(10_000) {
                    core.handle(&f.data, f.rx_mono_ns, &mut store, &stats);
                }
            }
        }
    }
}

const CCSDS_MISSION: &str = r#"
downrange_schema = 2
[mission]
name = "fuzz-ccsds"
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
  time = "ms"
  [[packet.field]]
  name = "v"
  type = "u16"
  endian = "big"
  bits = [3, 12]
  signed = true
[[packet]]
id = 2
name = "x"
apid = 2047
  [[packet.field]]
  name = "a"
  type = "f64"
  endian = "big"
"#;

const CAN_MISSION: &str = r#"
downrange_schema = 2
[mission]
name = "fuzz-can"
[link]
framing = "can"
[[packet]]
id = 1
name = "eng"
can_id = 291
  [[packet.field]]
  name = "rpm"
  type = "u16"
  endian = "big"
  [[packet.field]]
  name = "t"
  type = "u64"
  at = 0
  bits = [5, 50]
  signed = true
[[packet]]
id = 2
name = "ext"
can_id = 0x18fef100
  [[packet.field]]
  name = "b"
  type = "u8"
"#;

fn ccsds_mission() -> Arc<Mission> {
    static M: OnceLock<Arc<Mission>> = OnceLock::new();
    M.get_or_init(|| Arc::new(Mission::from_toml(CCSDS_MISSION).expect("fuzz ccsds mission")))
        .clone()
}

fn can_mission() -> Arc<Mission> {
    static M: OnceLock<Arc<Mission>> = OnceLock::new();
    M.get_or_init(|| Arc::new(Mission::from_toml(CAN_MISSION).expect("fuzz can mission")))
        .clone()
}

/// One CCSDS space packet through the daemon's decode path, sequence counts included.
pub fn ccsds(data: &[u8]) {
    let m = ccsds_mission();
    let stats = Stats::default();
    let mut store = ChannelStore::with_capacities(&m.capacities);
    let mut core = DecodeCore::new(m.clone());
    // Twice, so the second sees a sequence count to compare with.
    core.handle(data, 1_000_000, &mut store, &stats);
    core.handle(data, 2_000_000, &mut store, &stats);
}

/// One CAN-framed datagram through the daemon's decode path.
pub fn can(data: &[u8]) {
    let m = can_mission();
    let stats = Stats::default();
    let mut store = ChannelStore::with_capacities(&m.capacities);
    let mut core = DecodeCore::new(m.clone());
    core.handle(data, 1_000_000, &mut store, &stats);
}

/// Bytes from ground devices, through every device reader, GPS time included. The first byte picks which.
pub fn devices(data: &[u8]) {
    let Some((&which, rest)) = data.split_first() else { return };
    match which % 5 {
        0 => {
            let mut feed = downrange_setup::devices::DeviceFeed::new("aprs", None, None).expect("aprs device");
            feed.push(rest, 1, |b| {
                std::hint::black_box(b);
            });
        }
        1 => {
            let mut feed = downrange_setup::devices::DeviceFeed::new("altos", None, None).expect("altos device");
            feed.push(rest, 1, |b| {
                std::hint::black_box(b);
            });
        }
        2 => {
            let _ = std::hint::black_box(downrange_setup::modbus::parse_reply(rest, 1, 3));
            let _ = std::hint::black_box(downrange_setup::modbus::parse_reply(rest, 1, 4));
        }
        3 => {
            // Line readers: candump and a GPS receiver's NMEA.
            let mut gps = downrange_core::nmea::Tracker::default();
            for (i, line) in String::from_utf8_lossy(rest).lines().enumerate() {
                std::hint::black_box(downrange_setup::can::candump_line(line));
                gps.line(line, i as i64 * 1_000_000);
            }
            std::hint::black_box(gps.estimate());
        }
        _ => {
            let mut fixes = Vec::new();
            downrange_setup::aprs::Receiver::default().push(rest, &mut fixes);
            std::hint::black_box(fixes);
        }
    }
}

/// A file someone imports: DBC, XTCE, or a vendor log. Each importer must refuse rubbish with an
/// error, and any mission it does produce must load.
pub fn imports(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    if let Ok(i) = downrange_setup::can::dbc_to_mission(&text, "fuzz") {
        Mission::from_toml(&i.mission_toml).expect("a DBC import that doesn't load");
    }
    if let Ok(i) = downrange_setup::xtce::convert(&text) {
        Mission::from_toml(&i.mission_toml).expect("an XTCE import that doesn't load");
    }
    let _ = std::hint::black_box(downrange_setup::logs::read(&text, "fuzz"));
}
