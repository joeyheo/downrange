//! Mutation fuzzing on the stable toolchain, as an ordinary test.
//!
//! It starts from valid inputs (real frames, the demo mission file, real stream messages, a real
//! recording), damages them at random and feeds them to the same entry points the libFuzzer
//! targets use. A test fails if anything panics or if any single allocation exceeds 256 MB.
//!
//! This is a smoke test. It has no coverage feedback, so it explores far less than libFuzzer.
//! Passing it does not show the parsers are safe. See docs/10-fuzzing.md.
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
