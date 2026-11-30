//! Reproducible benchmark harness for the telemetry path.
//!
//!   downrange-bench --workload <w1a|w1b|w2|w3|blast|decimate> [--seconds N] [--no-record] [--no-client] [--json]
//!
//! The sender, the daemon and one draining client all run in this process and
//! talk over loopback. The numbers therefore include the sender's CPU use and
//! say nothing about a real radio or network. They measure the daemon's
//! software path: socket read, queueing, MCAP write, decode, store, serve.

use std::io::Read;
use std::net::{TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

use downrange_core::decimate;
use downrange_core::schema::{FieldDef, FieldType, Mission, MissionFile, MissionMeta, PacketDef};
use downrange_core::store::ChannelRing;
use downrange_core::wire;
use downranged::{Daemon, Options};

/// (fields per packet, packets per second, number of such packets)
type Mix = &'static [(usize, u32, usize)];

struct Workload {
    name: &'static str,
    what: &'static str,
    mix: Mix,
    /// Some(n): send n seconds worth of traffic back to back, then idle 1 s. None: steady pacing.
    burst_seconds: Option<u32>,
    unpaced: bool,
}

const WORKLOADS: &[Workload] = &[
    Workload {
        name: "w1a",
        what: "rocket over a low-rate radio: 12 ch @ 20 Hz, 8 ch @ 10 Hz, 10 ch @ 2 Hz",
        mix: &[(12, 20, 1), (8, 10, 1), (10, 2, 1)],
        burst_seconds: None,
        unpaced: false,
    },
    Workload {
        name: "w1b",
        what: "rocket on a wired or HIL link: 40 ch @ 1 kHz, 10 ch @ 10 Hz, 20 ch @ 10 Hz",
        mix: &[(40, 1000, 1), (10, 10, 1), (20, 10, 1)],
        burst_seconds: None,
        unpaced: false,
    },
    Workload {
        name: "w2",
        what: "2,000 channels: 500 @ 1 kHz, 500 @ 100 Hz, 1,000 @ 1 Hz",
        mix: &[(100, 1000, 5), (100, 100, 5), (100, 1, 10)],
        burst_seconds: None,
        unpaced: false,
    },
    Workload {
        name: "w3",
        what: "10,000 channels @ 1 Hz; once per second, 30 s of backlog (3,000 frames) arrives back to back",
        mix: &[(100, 1, 100)],
        burst_seconds: Some(30),
        unpaced: false,
    },
    Workload {
        name: "blast",
        what: "w2 packets sent as fast as the sender can, to find where frames get dropped",
        mix: &[(100, 1000, 5), (100, 100, 5), (100, 1, 10)],
        burst_seconds: None,
        unpaced: true,
    },
];

fn mission_for(mix: Mix, retention_s: Option<f64>, budget_mb: usize) -> (Mission, Vec<(u8, usize, u32)>) {
    let mut packets = Vec::new();
    let mut sched = Vec::new();
    let mut id = 0u8;
    for (fields, hz, count) in mix {
        for _ in 0..*count {
            id += 1;
            packets.push(PacketDef {
                apid: None,
                can_id: None,
                can_extended: false,
                timecode: None,
                select: Vec::new(),
                id,
                name: format!("p{id}"),
                rate_hz: Some(*hz as f64),
                fields: (0..*fields)
                    .map(|f| FieldDef {
                        name: format!("f{f}"),
                        ty: FieldType::F32,
                        unit: String::new(),
                        scale: 1.0,
                        offset: 0.0,
                        frame: None,
                        time: None,
                        endian: None,
                        bits: None,
                        signed: false,
                        at: None,
                        poly: None,
                        table: None,
                        states: None,
                        limit: None,
                        sensor: None,
                        label: None,
                        decimals: None,
                    })
                    .collect(),
            });
            sched.push((id, *fields, *hz));
        }
    }
    let file = MissionFile {
        downrange_schema: Some(downrange_core::version::MISSION_SCHEMA),
        mission: MissionMeta { name: "bench".into() },
        link: Default::default(),
        server: Default::default(),
        store: downrange_core::schema::StoreCfg {
            capacity: 1 << 16,
            retention_s,
            memory_budget_mb: budget_mb,
        },
        analysis: None,
        packets,
        derived: Vec::new(),
    };
    (Mission::from_file(file, String::new()).expect("bench mission is valid"), sched)
}

fn proc_stat() -> (f64, f64) {
    // (cpu seconds used by this process, peak resident set in MB). Linux only; zeros elsewhere.
    let cpu = std::fs::read_to_string("/proc/self/stat").ok().and_then(|s| {
        let rest = s.rsplit_once(')')?.1.to_string();
        let f: Vec<&str> = rest.split_whitespace().collect();
        Some((f.get(11)?.parse::<f64>().ok()? + f.get(12)?.parse::<f64>().ok()?) / 100.0)
    });
    let rss = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM:"))
                .and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok())
        })
        .map(|kb| kb / 1024.0);
    (cpu.unwrap_or(0.0), rss.unwrap_or(0.0))
}

fn current_rss_mb() -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmRSS:"))
                .and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok())
        })
        .map(|kb| kb / 1024.0)
        .unwrap_or(0.0)
}

fn run(w: &Workload, seconds: f64, record: bool, client: bool, retention_s: Option<f64>, budget_mb: usize) -> serde_json::Value {
    let (mission, sched) = mission_for(w.mix, retention_s, budget_mb);
    let store_mb_when_full = mission.store_bytes_when_full() as f64 / 1e6;
    let mission_scaled = mission.capacity_scaled;
    let channels = mission.channels.len();
    let mut opts = Options::new(Arc::new(mission));
    opts.udp = "127.0.0.1:0".into();
    opts.tcp = Some("127.0.0.1:0".into());
    let path = std::env::temp_dir().join(format!("downrange-bench-{}-{}.mcap", std::process::id(), w.name));
    let _ = std::fs::remove_file(&path);
    opts.record = record.then(|| path.clone());
    let d = Daemon::start_live(opts).expect("daemon starts");
    let rss_at_start = current_rss_mb();

    // One client that reads everything, like a UI would.
    let client_bytes = Arc::new(AtomicU64::new(0));
    let client_stop = Arc::new(AtomicBool::new(false));
    let client_thread = client.then(|| {
        let mut s = TcpStream::connect(d.tcp_addr.unwrap()).expect("client connects");
        s.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
        let (bytes, stop) = (client_bytes.clone(), client_stop.clone());
        std::thread::spawn(move || {
            let mut buf = vec![0u8; 1 << 20];
            while !stop.load(Relaxed) {
                match s.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        bytes.fetch_add(n as u64, Relaxed);
                    }
                    Err(_) => {}
                }
            }
        })
    });

    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    sock.connect(d.udp_addr.unwrap()).unwrap();
    let payloads: Vec<Vec<u8>> = sched
        .iter()
        .map(|(_, fields, _)| (0..*fields).flat_map(|i| (i as f32 * 0.5).to_le_bytes()).collect())
        .collect();
    let (cpu0, _) = proc_stat();
    let start = Instant::now();
    let (mut sent, mut send_errors, mut seq) = (0u64, 0u64, 0u32);
    let mut frame = Vec::with_capacity(wire::MAX_FRAME);
    let mut counts = vec![0u64; sched.len()];
    let mut tick = 0u64; // one tick = 1 ms of vehicle time
    let total_ticks = (seconds * 1000.0) as u64;
    let mut max_dec_q = 0u64;
    let mut max_rec_q = 0u64;
    'outer: loop {
        if w.unpaced {
            if start.elapsed().as_secs_f64() >= seconds {
                break;
            }
        } else if w.burst_seconds.is_none() && tick >= total_ticks {
            break;
        }
        tick += 1;
        for (k, (id, _, hz)) in sched.iter().enumerate() {
            let due = tick * *hz as u64 / 1000;
            while counts[k] < due {
                counts[k] += 1;
                frame.clear();
                wire::encode(*id, seq, tick * 1000, &payloads[k], &mut frame);
                seq = seq.wrapping_add(1);
                match sock.send(&frame) {
                    Ok(_) => sent += 1,
                    Err(_) => send_errors += 1,
                }
            }
        }
        if w.unpaced {
            continue;
        }
        let due = match w.burst_seconds {
            // One block of burst_seconds of vehicle time is released per second of wall time.
            Some(b) => {
                let block = tick / (b as u64 * 1000);
                if !tick.is_multiple_of(b as u64 * 1000) {
                    continue;
                }
                if start.elapsed().as_secs_f64() >= seconds {
                    break 'outer;
                }
                Duration::from_secs(block)
            }
            None => Duration::from_millis(tick),
        };
        if let Some(wait) = due.checked_sub(start.elapsed()) {
            std::thread::sleep(wait);
        }
        if tick.is_multiple_of(50) {
            let h = d.health();
            max_dec_q = max_dec_q.max(h.dec_queue);
            max_rec_q = max_rec_q.max(h.rec_queue);
        }
    }
    let send_elapsed = start.elapsed().as_secs_f64();
    // Let the daemon drain what it has.
    let t = Instant::now();
    loop {
        let h = d.health();
        max_dec_q = max_dec_q.max(h.dec_queue);
        max_rec_q = max_rec_q.max(h.rec_queue);
        if (h.dec_queue == 0 && h.rec_queue == 0 && h.rx_age_ms > 100) || t.elapsed() > Duration::from_secs(10) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let (cpu1, rss) = proc_stat();
    let wall = start.elapsed().as_secs_f64();
    client_stop.store(true, Relaxed);
    if let Some(t) = client_thread {
        let _ = t.join();
    }
    let rcvbuf = d.rcvbuf_granted;
    let s = d.stop();
    let h = s.health;
    let file_mb = std::fs::metadata(&path).map(|m| m.len() as f64 / 1e6).unwrap_or(0.0);
    let _ = std::fs::remove_file(&path);
    serde_json::json!({
        "workload": w.name, "description": w.what, "channels": channels,
        "send_seconds": (send_elapsed * 100.0).round() / 100.0,
        "frames_sent": sent, "send_errors": send_errors,
        "frames_per_s_sent": (sent as f64 / send_elapsed).round(),
        "samples_per_s_stored": (h.samples as f64 / send_elapsed).round(),
        "frames_received": h.rx_frames,
        "lost_before_daemon": sent - h.rx_frames,
        "dropped_recorder_queue": h.rec_dropped, "dropped_decoder_queue": h.dec_dropped,
        "frames_recorded": h.rec_frames, "frames_decoded": h.decoded_frames,
        "wire_crc_decode_errors": h.wire_errors + h.crc_errors + h.decode_errors,
        "seq_lost": h.seq_lost,
        "max_queue_seen": { "recorder": max_rec_q, "decoder": max_dec_q, "capacity": h.queue_capacity },
        "rx_to_stored_us": { "p50": h.lat_p50_ns as f64 / 1e3, "p99": h.lat_p99_ns as f64 / 1e3, "max": h.lat_max_ns as f64 / 1e3 },
        "recording_mb": (file_mb * 10.0).round() / 10.0, "payload_mb": (h.rec_bytes as f64 / 1e5).round() / 10.0,
        "last_sync_us": h.rec_sync_us,
        "client_mb_received": (client_bytes.load(Relaxed) as f64 / 1e5).round() / 10.0,
        "process_cpu_percent_of_one_core": ((cpu1 - cpu0) / wall * 1000.0).round() / 10.0,
        "peak_rss_mb": rss.round(),
        "rss_mb_at_start": rss_at_start.round(),
        "store_capacity_scaled_to_budget": mission_scaled,
        "store_samples_evicted": h.store_evicted,
        "store_mb_allocated_at_end": (h.store_bytes as f64 / 1e5).round() / 10.0,
        "store_mb_when_full": store_mb_when_full.round(),
        "retention_s": retention_s,
        "rcvbuf_granted_bytes": rcvbuf,
    })
}

fn decimate_bench() -> serde_json::Value {
    let mut rows = Vec::new();
    for n in [100_000usize, 1_000_000, 10_000_000] {
        let mut ring = ChannelRing::new(n);
        for i in 0..n {
            ring.push(i as i64 * 1000, ((i as f64) * 0.001).sin() + if i % 99_991 == 0 { 5.0 } else { 0.0 }, 0);
        }
        for cols in [800usize, 1920, 3840] {
            let mut times = Vec::new();
            let mut points = 0;
            for _ in 0..15 {
                let t = Instant::now();
                let d = decimate::minmax(&ring, 0, n as i64 * 1000, cols, i64::MAX);
                times.push(t.elapsed().as_secs_f64() * 1e3);
                points = d.points_out();
                std::hint::black_box(&d);
            }
            times.sort_by(|a, b| a.partial_cmp(b).unwrap());
            rows.push(serde_json::json!({ "samples": n, "columns": cols, "points_out": points, "median_ms": (times[7] * 1000.0).round() / 1000.0, "max_ms": (times[14] * 1000.0).round() / 1000.0 }));
        }
    }
    serde_json::json!({ "workload": "decimate", "description": "min/max decimation of one trace, full range, single thread, direct scan (no pyramid)", "rows": rows })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("{}", downrange_core::version::banner("downrange-bench"));
        return;
    }
    let get = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let name = get("--workload").unwrap_or_default();
    let seconds = get("--seconds").and_then(|s| s.parse().ok()).unwrap_or(20.0);
    let result = if name == "decimate" {
        decimate_bench()
    } else if let Some(w) = WORKLOADS.iter().find(|w| w.name == name) {
        run(
            w,
            seconds,
            !has("--no-record"),
            !has("--no-client"),
            get("--retention").and_then(|s| s.parse().ok()),
            get("--budget-mb")
                .and_then(|s| s.parse().ok())
                .unwrap_or(downrange_core::schema::DEFAULT_BUDGET_MB),
        )
    } else {
        eprintln!(
            "usage: downrange-bench --workload <w1a|w1b|w2|w3|blast|decimate> [--seconds N] [--no-record] [--no-client] [--retention S] [--budget-mb N]"
        );
        for w in WORKLOADS {
            eprintln!("  {:8} {}", w.name, w.what);
        }
        eprintln!("  decimate min/max decimation timing for 1e5, 1e6, 1e7 samples");
        std::process::exit(2);
    };
    println!("{}", serde_json::to_string_pretty(&result).unwrap());
}
