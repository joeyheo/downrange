//! Long-running test of the whole live path at the W1b rate.
//!
//!   downrange-soak [--seconds 3600] [--out <dir>] [--sample-s 10] [--keep]
//!
//! One process holds a sender, the daemon and a decoding client, talking over loopback.
//! The traffic is the W1b mix: 40 channels at 1 kHz, 10 at 10 Hz, 20 at 10 Hz, 1,020 frames/s.
//! Two of the 1 kHz channels carry a simulated rocket's accelerometer and barometer, flight
//! after flight, so the estimator, the apogee predictor and the monitor work the whole time.
//! Every fifth flight has a 1 m/s^2 accelerometer bias from t = 9 s.
//!
//! The vehicle clock is a 32-bit microsecond counter. It is started so that it wraps one third
//! of the way through the run, and the vehicle "reboots" (counter and sequence back to zero)
//! two thirds of the way through, while on the pad.
//!
//! Output: `soak-timeseries.csv` (one row per sample interval) and `soak-summary.json`.
//! After the run the recording is decoded and analysed offline and both digests are compared
//! with the live ones.

use std::io::Write;
use std::net::{TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

use downrange_core::ipc::{self, Message};
use downrange_core::schema::Mission;
use downrange_core::wire;
use downrange_flight::sim::{Fault, FaultKind, SensorSuite, Sensors, Sim, Vehicle};
use downranged::{Daemon, Options};

const WRAP: u64 = 1 << 32;

fn mission_toml() -> String {
    let mut s = String::from(
        "downrange_schema = 1\n\n[mission]\nname = \"soak-w1b\"\n\n[link]\ntime_wrap_bits = 32\n\n\
         [store]\ncapacity = 262144\nretention_s = 600\nmemory_budget_mb = 256\n\n\
         [analysis]\nmodule = \"rocket-vertical\"\n[analysis.inputs]\naccel = \"p1.f0\"\nbaro = \"p1.f1\"\n\
         [analysis.params]\nbeta = 880.0\nbeta_sigma_frac = 0.10\naccel_sigma = 0.15\nbaro_sigma = 0.8\n\n",
    );
    for (id, fields, hz) in [(1, 40, 1000), (2, 10, 10), (3, 20, 10)] {
        s += &format!("[[packet]]\nid = {id}\nname = \"p{id}\"\nrate_hz = {hz}\n");
        for f in 0..fields {
            s += &format!("  [[packet.field]]\n  name = \"f{f}\"\n  type = \"f32\"\n");
        }
    }
    s
}

fn proc_cpu_s() -> f64 {
    std::fs::read_to_string("/proc/self/stat")
        .ok()
        .and_then(|s| {
            let rest = s.rsplit_once(')')?.1.to_string();
            let f: Vec<&str> = rest.split_whitespace().collect();
            Some((f.get(11)?.parse::<f64>().ok()? + f.get(12)?.parse::<f64>().ok()?) / 100.0)
        })
        .unwrap_or(0.0)
}

fn status_mb(key: &str) -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with(key))
                .and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok())
        })
        .map(|kb| kb / 1024.0)
        .unwrap_or(0.0)
}

#[derive(Default)]
struct ClientStats {
    messages: AtomicU64,
    data: AtomicU64,
    estimated: AtomicU64,
    analysis: AtomicU64,
    samples: AtomicU64,
    errors: AtomicU64,
    connects: AtomicU64,
}

fn client(addr: std::net::SocketAddr, st: Arc<ClientStats>, stop: Arc<AtomicBool>) {
    let mut scratch = Vec::new();
    while !stop.load(Relaxed) {
        let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_secs(1)) else {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        };
        st.connects.fetch_add(1, Relaxed);
        s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut health_len = 0;
        while !stop.load(Relaxed) {
            if ipc::read_message(&mut s, &mut scratch).is_err() {
                if !stop.load(Relaxed) {
                    st.errors.fetch_add(1, Relaxed);
                }
                break;
            }
            match ipc::decode(&scratch, health_len) {
                Ok(Message::Hello(h)) => health_len = h.health_fields.len(),
                Ok(Message::Data { blocks, .. }) => {
                    st.data.fetch_add(1, Relaxed);
                    st.samples.fetch_add(blocks.iter().map(|b| b.values.len() as u64).sum(), Relaxed);
                }
                Ok(Message::Estimated { .. }) => {
                    st.estimated.fetch_add(1, Relaxed);
                }
                Ok(Message::Analysis(_)) => {
                    st.analysis.fetch_add(1, Relaxed);
                }
                Ok(Message::Alarms(_)) => {}
                Err(_) => {
                    st.errors.fetch_add(1, Relaxed);
                    break;
                }
            }
            st.messages.fetch_add(1, Relaxed);
        }
    }
}

struct Flight {
    sim: Sim,
    sensors: SensorSuite,
    landed_ticks: u64,
}

fn new_flight(n: u64) -> Flight {
    let fault = n.is_multiple_of(5).then_some(Fault {
        kind: FaultKind::AccelBias(1.0),
        start_s: 9.0,
    });
    let cfg = Sensors {
        accel_hz: 1000,
        baro_hz: 1000,
        ..Sensors::default()
    };
    Flight {
        sim: Sim::new(Vehicle::default(), 5.0),
        sensors: SensorSuite::new(cfg, fault, 1000 + n),
        landed_ticks: 0,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("{}", downrange_core::version::banner("downrange-soak"));
        return;
    }
    let get = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();
    let seconds: f64 = get("--seconds").and_then(|s| s.parse().ok()).unwrap_or(3600.0);
    let sample_s: f64 = get("--sample-s").and_then(|s| s.parse().ok()).unwrap_or(10.0);
    let out = std::path::PathBuf::from(get("--out").unwrap_or_else(|| ".".into()));
    std::fs::create_dir_all(&out).expect("output directory");
    let keep = args.iter().any(|a| a == "--keep");

    let mission = Arc::new(Mission::from_toml(&mission_toml()).expect("soak mission is valid"));
    assert!(mission.warnings.is_empty(), "{:?}", mission.warnings);
    let mut opts = Options::new(mission.clone());
    opts.udp = "127.0.0.1:0".into();
    opts.tcp = Some("127.0.0.1:0".into());
    let rec_path = out.join(format!("soak-{}.mcap", std::process::id()));
    let _ = std::fs::remove_file(&rec_path);
    opts.record = Some(rec_path.clone());
    let d = Daemon::start_live(opts).expect("daemon starts");
    let rss_start = status_mb("VmRSS:");

    let cstats = Arc::new(ClientStats::default());
    let cstop = Arc::new(AtomicBool::new(false));
    let cthread = {
        let (addr, st, stop) = (d.tcp_addr.unwrap(), cstats.clone(), cstop.clone());
        std::thread::spawn(move || client(addr, st, stop))
    };

    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    sock.connect(d.udp_addr.unwrap()).unwrap();
    let mut csv = std::io::BufWriter::new(std::fs::File::create(out.join("soak-timeseries.csv")).unwrap());
    writeln!(
        csv,
        "t_s,rss_mb,cpu_pct,frames_sent,rx_frames,decoded_frames,rec_frames,dec_dropped,rec_dropped,ana_dropped,seq_lost,\
         max_dec_queue,max_rec_queue,max_ana_queue,lat_p50_us,lat_p95_us,lat_p99_us,lat_max_us,\
         ana_lat_p50_us,ana_lat_p95_us,ana_lat_p99_us,ana_lat_max_us,ana_exec_p50_us,ana_exec_p95_us,ana_exec_p99_us,ana_exec_max_us,\
         store_mb,store_evicted,rec_state,rec_segments,rec_errors,rec_sync_ms,rec_mb,clock_epochs,clock_wraps,clock_drift_ppm,\
         ana_state,ana_samples,ana_events,ana_predictions,clients,client_messages,client_errors,client_connects,flights"
    )
    .unwrap();

    let total_ticks = (seconds * 1000.0) as u64;
    let wrap_at_tick = total_ticks / 3;
    let reboot_after_tick = total_ticks * 2 / 3;
    // Counter value at tick 0, chosen so the 32-bit counter wraps at wrap_at_tick.
    let mut counter_base: u64 = WRAP - (wrap_at_tick * 1000) % WRAP;
    let mut base_tick = 0u64;
    let mut rebooted_at: Option<u64> = None;

    let mut flight_no = 1u64;
    let mut flight = new_flight(flight_no);
    let payload_slow: Vec<Vec<u8>> = [10usize, 20]
        .iter()
        .map(|n| (0..*n).flat_map(|i| (i as f32 * 0.5).to_le_bytes()).collect())
        .collect();
    let mut p1 = vec![0u8; 160];
    for i in 2..40 {
        p1[i * 4..i * 4 + 4].copy_from_slice(&(i as f32 * 0.5).to_le_bytes());
    }
    let (mut accel, mut baro) = (9.81f32, 0f32);
    let (mut sent, mut send_errors, mut seq) = (0u64, 0u64, 0u32);
    let mut frame = Vec::with_capacity(wire::MAX_FRAME);
    let (mut max_dq, mut max_rq, mut max_aq) = (0u64, 0u64, 0u64);
    let (mut run_dq, mut run_rq, mut run_aq) = (0u64, 0u64, 0u64);
    let mut rss_series: Vec<(f64, f64)> = Vec::new();
    let start = Instant::now();
    let mut next_sample = sample_s;
    let mut cpu_prev = (proc_cpu_s(), 0.0f64);
    let cpu_start = cpu_prev.0;

    for tick in 1..=total_ticks {
        // Vehicle: one truth step per millisecond.
        let truth = flight.sim.step();
        let s = flight.sensors.sample(&truth);
        if let Some(a) = s.accel {
            accel = a as f32;
        }
        if let Some(b) = s.baro {
            baro = b as f32;
        }
        if flight.sim.landed() {
            flight.landed_ticks += 1;
            if flight.landed_ticks >= 5000 {
                flight_no += 1;
                flight = new_flight(flight_no);
                if tick >= reboot_after_tick && rebooted_at.is_none() {
                    // Vehicle reboot on the pad: time counter and sequence counter start again from zero.
                    rebooted_at = Some(tick);
                    counter_base = 0;
                    base_tick = tick;
                    seq = 0;
                }
            }
        }
        let t_vehicle = (counter_base + (tick - base_tick) * 1000) % WRAP;
        p1[0..4].copy_from_slice(&accel.to_le_bytes());
        p1[4..8].copy_from_slice(&baro.to_le_bytes());
        let mut send = |id: u8, payload: &[u8], seq: &mut u32| {
            frame.clear();
            wire::encode(id, *seq, t_vehicle, payload, &mut frame);
            *seq = seq.wrapping_add(1);
            match sock.send(&frame) {
                Ok(_) => sent += 1,
                Err(_) => send_errors += 1,
            }
        };
        send(1, &p1, &mut seq);
        if tick.is_multiple_of(100) {
            send(2, &payload_slow[0], &mut seq);
            send(3, &payload_slow[1], &mut seq);
        }
        if let Some(wait) = Duration::from_millis(tick).checked_sub(start.elapsed()) {
            std::thread::sleep(wait);
        }
        if tick.is_multiple_of(50) {
            let h = d.health();
            run_dq = run_dq.max(h.dec_queue);
            run_rq = run_rq.max(h.rec_queue);
            run_aq = run_aq.max(h.ana_queue);
        }
        let t = tick as f64 / 1000.0;
        if t >= next_sample || tick == total_ticks {
            next_sample += sample_s;
            let h = d.health();
            let now = (proc_cpu_s(), start.elapsed().as_secs_f64());
            let cpu_pct = (now.0 - cpu_prev.0) / (now.1 - cpu_prev.1).max(1e-9) * 100.0;
            cpu_prev = now;
            let rss = status_mb("VmRSS:");
            rss_series.push((t, rss));
            let us = |ns: u64| ns as f64 / 1e3;
            writeln!(
                csv,
                "{t:.0},{rss:.1},{cpu_pct:.1},{sent},{},{},{},{},{},{},{},{run_dq},{run_rq},{run_aq},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1},{:.2},{:.2},{:.2},{:.2},{:.1},{},{},{},{},{:.2},{:.1},{},{},{:.1},{},{},{},{},{},{},{},{},{flight_no}",
                h.rx_frames, h.decoded_frames, h.rec_frames, h.dec_dropped, h.rec_dropped, h.ana_dropped, h.seq_lost,
                us(h.lat_p50_ns), us(h.lat_p95_ns), us(h.lat_p99_ns), us(h.lat_max_ns),
                us(h.ana_lat_p50_ns), us(h.ana_lat_p95_ns), us(h.ana_lat_p99_ns), us(h.ana_lat_max_ns),
                us(h.ana_exec_p50_ns), us(h.ana_exec_p95_ns), us(h.ana_exec_p99_ns), us(h.ana_exec_max_ns),
                h.store_bytes as f64 / 1e6, h.store_evicted, h.rec_state, h.rec_segments, h.rec_errors,
                h.rec_sync_us as f64 / 1e3, h.rec_bytes as f64 / 1e6,
                h.clock_epochs, h.clock_wraps, h.clock_drift_ppb as i64 as f64 / 1e3,
                h.ana_state, h.ana_samples, h.ana_events, h.ana_predictions, h.clients,
                cstats.messages.load(Relaxed), cstats.errors.load(Relaxed), cstats.connects.load(Relaxed),
            )
            .unwrap();
            csv.flush().unwrap();
            max_dq = max_dq.max(run_dq);
            max_rq = max_rq.max(run_rq);
            max_aq = max_aq.max(run_aq);
            (run_dq, run_rq, run_aq) = (0, 0, 0);
        }
    }
    let send_elapsed = start.elapsed().as_secs_f64();
    // Let the daemon drain.
    let t = Instant::now();
    loop {
        let h = d.health();
        if (h.dec_queue == 0 && h.rec_queue == 0 && h.ana_queue == 0 && h.rx_age_ms > 300) || t.elapsed() > Duration::from_secs(10) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(300));
    let cpu_total = proc_cpu_s() - cpu_start;
    let wall = start.elapsed().as_secs_f64();
    let peak_rss = status_mb("VmHWM:");
    cstop.store(true, Relaxed);
    let _ = cthread.join();
    let live = d.stop();
    let h = live.health;

    // Offline pass over the recording: same decode, same analysis, digests must match.
    let offline = downranged::verify(&rec_path, mission.clone());
    let file_mb = std::fs::metadata(&rec_path).map(|m| m.len() as f64 / 1e6).unwrap_or(0.0);
    if !keep {
        let _ = std::fs::remove_file(&rec_path);
    }
    let (replay_json, replay_ok) = match &offline {
        Ok((s, info, st)) => {
            let ok = s.digest == live.digest
                && s.analysis_digest == live.analysis_digest
                && s.health.clock_epochs == h.clock_epochs
                && s.health.clock_wraps == h.clock_wraps
                && info.frames == h.rec_frames
                && !info.truncated;
            (
                serde_json::json!({
                    "frames_in_file": info.frames, "truncated": info.truncated,
                    "decode_digest_matches_live": s.digest == live.digest,
                    "analysis_digest_matches_live": s.analysis_digest == live.analysis_digest,
                    "clock_epochs": s.health.clock_epochs, "clock_wraps": s.health.clock_wraps,
                    "events": st.events.len(), "predictions": st.next_prediction_seq, "transitions": st.transitions.len(),
                }),
                ok,
            )
        }
        Err(e) => (serde_json::json!({ "error": e.to_string() }), false),
    };

    // Memory trend over the second half of the run, least squares, MB per hour.
    let half: Vec<&(f64, f64)> = rss_series.iter().filter(|(t, _)| *t >= seconds / 2.0).collect();
    let slope_mb_per_h = if half.len() >= 3 {
        let n = half.len() as f64;
        let (mx, my) = (half.iter().map(|p| p.0).sum::<f64>() / n, half.iter().map(|p| p.1).sum::<f64>() / n);
        let sxy: f64 = half.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
        let sxx: f64 = half.iter().map(|p| (p.0 - mx).powi(2)).sum();
        if sxx > 0.0 {
            sxy / sxx * 3600.0
        } else {
            0.0
        }
    } else {
        0.0
    };
    let rss_half_mean = if half.is_empty() {
        0.0
    } else {
        half.iter().map(|p| p.1).sum::<f64>() / half.len() as f64
    };

    let us = |ns: u64| (ns as f64 / 10.0).round() / 100.0;
    let accounting_ok = h.rx_frames == h.rec_frames + h.rec_dropped
        && h.rx_frames == h.decoded_frames + h.dec_dropped + h.wire_errors + h.crc_errors + h.decode_errors
        && sent == h.rx_frames;
    let pass = accounting_ok
        && replay_ok
        && h.dec_dropped == 0
        && h.rec_dropped == 0
        && h.ana_dropped == 0
        && h.rec_errors == 0
        && h.rec_segments == 1
        && h.ana_state == ipc::ANA_ON
        && h.clock_wraps == 1
        && h.clock_epochs == u64::from(rebooted_at.is_some())
        && cstats.errors.load(Relaxed) == 0
        && cstats.connects.load(Relaxed) == 1;
    let summary = serde_json::json!({
        "pass": pass,
        "version": downrange_core::version::APP,
        "seconds_requested": seconds, "send_seconds": (send_elapsed * 10.0).round() / 10.0,
        "workload": "w1b mix with rocket-vertical analysis fed at 1 kHz; 32-bit vehicle clock wrap and one vehicle reboot",
        "frames": {
            "sent": sent, "send_errors": send_errors, "received": h.rx_frames, "lost_before_daemon": sent.saturating_sub(h.rx_frames),
            "recorded": h.rec_frames, "decoded": h.decoded_frames, "samples_stored": h.samples,
            "dropped_recorder_queue": h.rec_dropped, "dropped_decoder_queue": h.dec_dropped,
            "wire_errors": h.wire_errors, "crc_errors": h.crc_errors, "decode_errors": h.decode_errors,
            "seq_lost": h.seq_lost, "seq_late": h.seq_late, "late_samples": h.late_samples,
            "accounting_identities_hold": accounting_ok,
        },
        "queues_max_seen": { "decoder": max_dq, "recorder": max_rq, "analysis": max_aq, "capacity": h.queue_capacity },
        "rx_to_stored_us": { "p50": us(h.lat_p50_ns), "p95": us(h.lat_p95_ns), "p99": us(h.lat_p99_ns), "max": us(h.lat_max_ns) },
        "rx_to_analysis_published_us": { "p50": us(h.ana_lat_p50_ns), "p95": us(h.ana_lat_p95_ns), "p99": us(h.ana_lat_p99_ns), "max": us(h.ana_lat_max_ns) },
        "analysis_call_us": { "p50": us(h.ana_exec_p50_ns), "p95": us(h.ana_exec_p95_ns), "p99": us(h.ana_exec_p99_ns), "max": us(h.ana_exec_max_ns) },
        "analysis": {
            "state": h.ana_state, "inputs": h.ana_samples, "inputs_dropped": h.ana_dropped,
            "predictions": h.ana_predictions, "events": h.ana_events, "flights_started": flight_no,
            "flights_with_injected_bias": flight_no / 5,
        },
        "cpu_percent_of_one_core_whole_process": (cpu_total / wall * 1000.0).round() / 10.0,
        "memory_mb": {
            "rss_at_start": rss_start.round(), "peak_rss": peak_rss.round(),
            "rss_mean_second_half": (rss_half_mean * 10.0).round() / 10.0,
            "rss_slope_second_half_mb_per_hour": (slope_mb_per_h * 100.0).round() / 100.0,
            "store_allocated": (h.store_bytes as f64 / 1e5).round() / 10.0,
            "store_when_full": (h.store_bytes_max as f64 / 1e5).round() / 10.0,
            "store_samples_evicted": h.store_evicted,
        },
        "recorder": {
            "state": h.rec_state, "segments": h.rec_segments, "errors": h.rec_errors,
            "file_mb": (file_mb * 10.0).round() / 10.0, "payload_mb": (h.rec_bytes as f64 / 1e5).round() / 10.0,
            "last_sync_ms": h.rec_sync_us as f64 / 1e3,
        },
        "clock": {
            "wraps": h.clock_wraps, "epochs_started_by_reset": h.clock_epochs,
            "wrap_scheduled_at_s": wrap_at_tick as f64 / 1e3, "reboot_at_s": rebooted_at.map(|t| t as f64 / 1e3),
            "drift_ppm_at_end": h.clock_drift_ppb as i64 as f64 / 1e3,
        },
        "client": {
            "connects": cstats.connects.load(Relaxed), "errors": cstats.errors.load(Relaxed),
            "messages": cstats.messages.load(Relaxed), "data_messages": cstats.data.load(Relaxed),
            "estimated_messages": cstats.estimated.load(Relaxed), "analysis_messages": cstats.analysis.load(Relaxed),
            "samples_received": cstats.samples.load(Relaxed),
        },
        "offline_pass_over_recording": replay_json,
    });
    let text = serde_json::to_string_pretty(&summary).unwrap();
    std::fs::write(out.join("soak-summary.json"), &text).unwrap();
    println!("{text}");
    if !pass {
        std::process::exit(1);
    }
}
