//! Mutation fuzzing on the stable toolchain, as an ordinary test.
//!
//! It starts from valid inputs (real frames, the demo mission file, real stream messages, a real
//! recording), damages them at random and feeds them to the same entry points the libFuzzer
//! targets use. A test fails if anything panics or if any single allocation exceeds 256 MB.
//!
//! This is a smoke test. It has no coverage feedback, so it explores far less than libFuzzer.
//! Passing it does not show the parsers are safe.
//!
//!   DOWNRANGE_FUZZ_ITERS=2000000 DOWNRANGE_FUZZ_SEED=7 cargo test --release -p downranged --test fuzz_smoke

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use downrange_core::ipc::{self, Health};
use downrange_core::wire;
use downrange_gen::{DemoRocket, Framer, Impair, DEMO_MISSION_TOML};
use downranged::fuzzing;

/// Records the largest single allocation any thread asks for.
struct Watch;
static LARGEST: AtomicUsize = AtomicUsize::new(0);
const LIMIT: usize = 256 << 20;

unsafe impl GlobalAlloc for Watch {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        LARGEST.fetch_max(l.size(), Relaxed);
        if l.size() > LIMIT {
            return std::ptr::null_mut();
        }
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        LARGEST.fetch_max(new, Relaxed);
        if new > LIMIT {
            return std::ptr::null_mut();
        }
        System.realloc(p, l, new)
    }
}

#[global_allocator]
static A: Watch = Watch;

/// Run the mutation loop, then check that nothing asked for a huge allocation.
fn check(name: &str, seeds: &[Vec<u8>], text: bool, n: usize, f: fn(&[u8])) {
    common::fuzzkit::run(name, seeds, text, n, f);
    let largest = LARGEST.load(Relaxed);
    assert!(largest <= LIMIT, "{name}: a single allocation of {largest} bytes was requested");
}

fn frames(n: usize) -> Vec<Vec<u8>> {
    let mut rocket = DemoRocket::new(11, None);
    let mut framer = Framer::new(Impair::default(), 1);
    let mut out = Vec::new();
    while out.len() < n {
        let p = rocket.next_packet();
        framer.push(&p, |d| out.push(d.to_vec()));
    }
    out
}

#[test]
fn vtp_datagrams() {
    let mut seeds = frames(40);
    // Frames the fuzz mission accepts: imu (f32 + i16) and baro (f64 + u64).
    let mut f = Vec::new();
    let mut imu = 9.81f32.to_le_bytes().to_vec();
    imu.extend_from_slice(&100i16.to_le_bytes());
    wire::encode(1, 0, 1_000, &imu, &mut f);
    seeds.push(f.clone());
    f.clear();
    let mut baro = 120.5f64.to_le_bytes().to_vec();
    baro.extend_from_slice(&7u64.to_le_bytes());
    wire::encode(2, 1, 2_000, &baro, &mut f);
    seeds.push(f);
    check("wire", &seeds, false, common::fuzzkit::iters(), fuzzing::wire);
}

#[test]
fn raw_datagrams() {
    let mut a = vec![1u8];
    a.extend_from_slice(&5000u32.to_le_bytes());
    a.extend_from_slice(&1.5f32.to_le_bytes());
    let mut b = vec![2u8];
    b.extend_from_slice(&12.25f64.to_le_bytes());
    b.extend_from_slice(&(-9i64).to_le_bytes());
    check("raw", &[a, b], false, common::fuzzkit::iters(), fuzzing::raw);
}

#[test]
fn datagram_sequences() {
    // A short flight for the fuzz mission, as [flags, len, bytes] records, in both wrapped and unwrapped form.
    let mut wrapped = Vec::new();
    let mut unwrapped = Vec::new();
    let mut frame = Vec::new();
    for k in 0..400u32 {
        let t = k as u64 * 10_000;
        let (id, payload): (u8, Vec<u8>) = if k % 2 == 0 {
            let mut p = (9.81f32 + (k as f32 * 0.3).min(60.0)).to_le_bytes().to_vec();
            p.extend_from_slice(&(k as i16).to_le_bytes());
            (1, p)
        } else {
            let mut p = (k as f64 * 0.8).to_le_bytes().to_vec();
            p.extend_from_slice(&(k as u64).to_le_bytes());
            (2, p)
        };
        let mut body = vec![id];
        body.extend_from_slice(&t.to_le_bytes());
        body.extend_from_slice(&payload);
        wrapped.push(2u8);
        wrapped.extend_from_slice(&(body.len() as u16).to_le_bytes());
        wrapped.extend_from_slice(&body);
        frame.clear();
        wire::encode(id, k, t, &payload, &mut frame);
        unwrapped.push(0u8);
        unwrapped.extend_from_slice(&(frame.len() as u16).to_le_bytes());
        unwrapped.extend_from_slice(&frame);
    }
    let mut raw = Vec::new();
    for k in 0..200u32 {
        let mut d = vec![1u8];
        d.extend_from_slice(&(k * 10).to_le_bytes());
        d.extend_from_slice(&(k as f32).to_le_bytes());
        raw.push(1u8);
        raw.extend_from_slice(&(d.len() as u16).to_le_bytes());
        raw.extend_from_slice(&d);
    }
    // Each input runs hundreds of frames through the estimator, so use fewer iterations.
    check(
        "datagrams",
        &[wrapped, unwrapped, raw],
        false,
        common::fuzzkit::iters() / 20,
        fuzzing::datagrams,
    );
}

#[test]
fn mission_files() {
    let seeds = vec![
        DEMO_MISSION_TOML.as_bytes().to_vec(),
        include_bytes!("../../../examples/custom-udp/legacy-vehicle.toml").to_vec(),
        b"downrange_schema = 1\n[mission]\nname = \"m\"\n[store]\ncapacity = 1000\nretention_s = 5\nmemory_budget_mb = 1\n[[packet]]\nid = 1\nname = \"p\"\nrate_hz = 10\n[[packet.field]]\nname = \"x\"\ntype = \"u8\"\n".to_vec(),
    ];
    check("mission", &seeds, true, common::fuzzkit::iters() / 4, fuzzing::mission);
}

#[test]
fn stream_messages() {
    let d = downranged::Daemon::start_live(common::opts(None, true)).unwrap();
    let mut rocket = DemoRocket::new(5, None);
    let mut framer = Framer::new(Impair::default(), 1);
    common::pump(&d, &mut rocket, &mut framer, 3000, None);
    common::wait_for(&d, "frames decoded", |h| h.decoded_frames >= 3000);
    // Capture real messages: hello, data, estimated, analysis.
    let mut s = std::net::TcpStream::connect(d.tcp_addr.unwrap()).unwrap();
    s.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
    let mut seeds: Vec<Vec<u8>> = Vec::new();
    let mut scratch = Vec::new();
    let n = Health::FIELDS.len() as u8;
    let mut kinds = std::collections::BTreeSet::new();
    while seeds.len() < 40 && (kinds.len() < 4 || seeds.len() < 12) {
        ipc::read_message(&mut s, &mut scratch).expect("daemon sends messages");
        kinds.insert(scratch[0]);
        let mut v = vec![n];
        v.extend_from_slice(&scratch);
        if v.len() < 200_000 {
            seeds.push(v);
        }
    }
    drop(s);
    d.stop();
    assert!(kinds.len() >= 3, "expected hello, data and analysis messages, got kinds {kinds:?}");
    check("stream", &seeds, false, common::fuzzkit::iters(), fuzzing::stream);
}

#[test]
fn ccsds_packets() {
    let mut a = vec![0x00, 100, 0xc0, 0x05, 0x00, 0x05];
    a.extend_from_slice(&1_000u32.to_be_bytes());
    a.extend_from_slice(&0x7ff8u16.to_be_bytes());
    let mut b = vec![0x07, 0xff, 0xc0, 0x00, 0x00, 0x07];
    b.extend_from_slice(&1.5f64.to_be_bytes());
    check("ccsds", &[a, b], false, common::fuzzkit::iters(), fuzzing::ccsds);
}

#[test]
fn can_frames() {
    let mut a = 291u32.to_be_bytes().to_vec();
    a.extend_from_slice(&[0x2e, 0xe0, 1, 2, 3, 4, 5, 6]);
    let mut b = (0x18fef100u32 | 0x8000_0000).to_be_bytes().to_vec();
    b.push(7);
    check("can", &[a, b], false, common::fuzzkit::iters(), fuzzing::can);
}

#[test]
fn device_streams() {
    let mut aprs = vec![0u8, 0xc0, 0x00];
    aprs.extend_from_slice(&downrange_setup::aprs::ax25_frame(
        "APRS",
        "KD9XYZ-11",
        b"!3259.00N/10658.50WO090/050/A=004600",
    ));
    aprs.push(0xc0);
    let mut altos = vec![1u8];
    altos.extend_from_slice(b"TELEM 224f01080b05765e00701f1a1bbeb8d7b60b070605140c000600000000000000003fa988\r\n");
    let modbus = vec![2u8, 0, 1, 0, 0, 0, 7, 0, 4, 4, 64, 82, 72, 16];
    let mut candump = vec![3u8];
    candump.extend_from_slice(b"(1700000000.0) can0 123#DEADBEEF\n  can0  18FEF100   [2]  01 02\n(1.0) can0 7##1AABB\n");
    // GPS time sentences go through the same line branch.
    candump.extend_from_slice(
        b"$GPRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W*6A\n$GNZDA,123520.25,23,03,1994,00,00\n$GPGGA,123521,,,,,1,08,,,,,,,*\n",
    );
    let mut kiss = vec![4u8];
    kiss.extend_from_slice(&downrange_setup::aprs::kiss_frame(&downrange_setup::aprs::ax25_frame(
        "APRS",
        "N0CALL",
        b"`c51!f>/>\"4^}",
    )));
    check(
        "devices",
        &[aprs, altos, modbus, candump, kiss],
        false,
        common::fuzzkit::iters(),
        fuzzing::devices,
    );
}

#[test]
fn imported_files() {
    let dbc = b"BO_ 291 ENGINE: 8 ECU\n SG_ RPM : 7|16@0+ (0.25,0) [0|16383.75] \"rpm\" X\n SG_ T : 36|12@1- (0.5,0) [0|1] \"\" X\nVAL_ 291 RPM 0 \"off\" ;\n".to_vec();
    let xtce = br#"<SpaceSystem name="S"><TelemetryMetaData><ParameterTypeSet><IntegerParameterType name="U11"><IntegerDataEncoding sizeInBits="11"/></IntegerParameterType><IntegerParameterType name="U5"><IntegerDataEncoding sizeInBits="5"/></IntegerParameterType><IntegerParameterType name="U32"><IntegerDataEncoding sizeInBits="32"/></IntegerParameterType></ParameterTypeSet><ParameterSet><Parameter name="APID" parameterTypeRef="U11"/><Parameter name="X" parameterTypeRef="U5"/><Parameter name="H" parameterTypeRef="U32"/><Parameter name="V" parameterTypeRef="U32"/></ParameterSet><ContainerSet><SequenceContainer name="P" abstract="true"><EntryList><ParameterRefEntry parameterRef="X"/><ParameterRefEntry parameterRef="APID"/><ParameterRefEntry parameterRef="H"/></EntryList></SequenceContainer><SequenceContainer name="HK"><EntryList><ParameterRefEntry parameterRef="V"/></EntryList><BaseContainer containerRef="P"><RestrictionCriteria><Comparison parameterRef="APID" value="5"/></RestrictionCriteria></BaseContainer></SequenceContainer></ContainerSet></TelemetryMetaData></SpaceSystem>"#.to_vec();
    let altos = b"#version,serial,flight,call,time,state,state_name,acceleration,pressure,altitude,height\n6, 5115, 1,VA3NPN,    -0.30, 3,   boost,   -0.00,  86444.00, 1319.67,   -0.19\n".to_vec();
    let cats = b"link,ts[deciseconds],state,errors,lat[deg/10000],lon[deg/10000],altitude[m],velocity[m/s],battery[decivolts],pyro1,pyro2\n1,992,3,0,393897,-82899,0,5,99,0,0\n".to_vec();
    check("imports", &[dbc, xtce, altos, cats], true, common::fuzzkit::iters() / 4, fuzzing::imports);
}
