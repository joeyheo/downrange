//! End-to-end tests over real loopback sockets and real files.

use std::net::{TcpStream, UdpSocket};
use std::time::{Duration, Instant};

use downrange_core::ipc::Message;
use downrange_core::wire;
use downrange_gen::{DemoRocket, Framer, Impair, DEMO_MISSION_TOML};
use downranged::{record, verify, Daemon};

mod common;
use common::*;

#[test]
fn live_decode_equals_offline_decode_equals_replay() {
    let path = tmp("digest.mcap");
    let d = Daemon::start_live(opts(Some(path.clone()), false)).unwrap();
    let impair = Impair {
        loss: 0.02,
        corrupt: 0.02,
        reorder: 0.02,
        duplicate: 0.01,
    };
    let framer = send(&d, 6000, impair, 7);
    wait_for(&d, "all frames decoded", |h| {
        h.rx_frames == framer.sent && h.dec_queue == 0 && h.rec_queue == 0
    });
    let live = d.stop();
    let h = live.health;

    // Nothing was dropped inside the daemon.
    assert_eq!((h.rec_dropped, h.dec_dropped, h.rec_errors, h.rx_errors), (0, 0, 0, 0));
    assert_eq!(h.rec_frames, framer.sent, "every received datagram is in the recording, valid or not");
    // Every corrupted frame was rejected. A flipped bit lands in the CRC-protected region or in magic/version/length.
    // A corrupted frame that was also duplicated is rejected twice.
    let rejected = h.crc_errors + h.wire_errors;
    assert!(
        rejected >= framer.corrupted && rejected <= framer.corrupted + framer.duplicated,
        "rejected {rejected}, corrupted {}",
        framer.corrupted
    );
    assert!(framer.corrupted > 50);
    assert!(h.seq_late > 0 && h.seq_lost > 0 && h.late_samples > 0);
    assert!(h.decoded_frames > 5000);

    // Offline decode of the recording gives the same samples, bit for bit.
    let (offline, info, _) = verify(&path, mission()).unwrap();
    assert!(!info.truncated);
    assert_eq!(info.frames, framer.sent);
    assert_eq!(info.mission_toml.as_deref(), Some(DEMO_MISSION_TOML));
    assert_eq!(offline.digest, live.digest);
    assert_eq!(offline.health.samples, h.samples);
    assert_eq!(
        (offline.health.crc_errors, offline.health.seq_lost, offline.health.late_samples),
        (h.crc_errors, h.seq_lost, h.late_samples)
    );

    // Replay through the daemon gives the same digest again.
    let r = Daemon::start_replay(&path, opts(None, false), 0.0).unwrap();
    let t = Instant::now();
    while !r.replay_finished() {
        assert!(t.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(r.stop().digest, live.digest);
    let _ = std::fs::remove_file(path);
}

#[test]
fn recording_survives_a_crash_after_the_last_sync() {
    let path = tmp("crash.mcap");
    let snapshot = tmp("crash-snapshot.mcap");
    let m = mission();
    let mut rec = record::Recorder::create(&path, &m).unwrap();
    let mut rocket = DemoRocket::new(3, None);
    let mut framer = Framer::new(Impair::default(), 3);
    let mut frames: Vec<Vec<u8>> = vec![];
    let mut write = |rec: &mut record::Recorder, n: usize, frames: &mut Vec<Vec<u8>>| {
        for _ in 0..n {
            framer.push(&rocket.next_packet(), |b| frames.push(b.to_vec()));
            let b = frames.last().unwrap();
            let mut f = Box::new(downranged::Frame {
                rx_mono_ns: frames.len() as u64,
                rx_wall_ns: 0,
                len: b.len() as u16,
                data: [0; wire::MAX_FRAME],
            });
            f.data[..b.len()].copy_from_slice(b);
            rec.write(&f).unwrap();
        }
    };
    write(&mut rec, 1000, &mut frames);
    rec.sync().unwrap();
    write(&mut rec, 300, &mut frames); // never synced
                                       // What is on disk right now is what a power cut would leave behind.
    std::fs::copy(&path, &snapshot).unwrap();
    rec.finish().unwrap();

    let crashed = record::read_file(&snapshot).unwrap();
    assert!(crashed.info.truncated, "a file without a footer must be reported as truncated");
    assert_eq!(crashed.frames.len(), 1000, "everything up to the last sync is recovered");
    for (i, f) in crashed.frames.iter().enumerate() {
        assert_eq!(f.data, frames[i]);
    }
    assert_eq!(crashed.info.mission_toml.as_deref(), Some(DEMO_MISSION_TOML));

    // Cutting bytes off a finished file also degrades to a truncated read, not an error.
    let full = std::fs::read(&path).unwrap();
    for cut in [1usize, 37, 500, full.len() / 2] {
        std::fs::write(&snapshot, &full[..full.len() - cut]).unwrap();
        let r = record::read_file(&snapshot).unwrap();
        assert!(r.info.truncated);
        assert!(r.frames.len() <= 1300);
        assert!(
            r.frames.iter().zip(&frames).all(|(a, b)| &a.data == b),
            "recovered frames must be a prefix of what was written"
        );
    }
    let complete = record::read_file(&path).unwrap();
    assert!(!complete.info.truncated);
    assert_eq!(complete.frames.len(), 1300);
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(snapshot);
}

#[test]
fn recorder_never_overwrites_an_existing_file() {
    let path = tmp("exists.mcap");
    std::fs::write(&path, b"precious").unwrap();
    assert!(Daemon::start_live(opts(Some(path.clone()), false)).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"precious");
    let _ = std::fs::remove_file(path);
}

#[test]
fn client_receives_every_sample_once_and_in_order() {
    let d = Daemon::start_live(opts(None, true)).unwrap();
    let (mut client, hello) = Client::connect(&d);
    assert_eq!(hello.mission, "demo-rocket");
    assert_eq!(hello.source, "live");
    assert_eq!(hello.channels.len(), 21);
    let az = hello.channels.iter().find(|c| c.name == "imu.az").unwrap().id;
    wait_for(&d, "client registered", |h| h.clients == 1);

    let framer = send(&d, 4000, Impair::default(), 11);
    let done = wait_for(&d, "all decoded", |h| h.decoded_frames == framer.sent);
    let mut got: Vec<(i64, f64)> = vec![];
    let mut next_index = 0u64;
    let mut total = 0u64;
    let t = Instant::now();
    while total < done.samples {
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "client only saw {total} of {} samples",
            done.samples
        );
        if let Message::Data { blocks, .. } = client.next() {
            for b in blocks {
                total += b.t_us.len() as u64;
                assert_eq!(b.skipped, 0);
                if b.channel == az {
                    assert_eq!(b.first_index, next_index, "no gap and no repeat in the stream");
                    next_index += b.t_us.len() as u64;
                    got.extend(b.t_us.iter().copied().zip(b.values.iter().copied()));
                }
            }
        }
    }
    // Compare against the daemon's own store.
    let store = d.store.lock().unwrap();
    let ring = store.ring(downrange_core::ChannelId(az));
    assert_eq!(got.len() as u64, ring.head());
    for (i, (t, v)) in got.iter().enumerate() {
        let (rt, rv, _) = ring.get(i as u64).unwrap();
        assert_eq!((*t, *v), (rt, rv));
    }
    assert!(got.windows(2).all(|w| w[0].0 < w[1].0));
    // Pad phase: az reads about +1 g.
    assert!((got[10].1 - 9.81).abs() < 1.0, "az on the pad was {}", got[10].1);
    drop(store);
    d.stop();
}

#[test]
fn a_dead_or_stalled_client_does_not_affect_acquisition() {
    let path = tmp("stalled.mcap");
    let d = Daemon::start_live(opts(Some(path.clone()), true)).unwrap();
    // Client 1 connects and never reads. Client 2 connects and disconnects immediately.
    let stalled = TcpStream::connect(d.tcp_addr.unwrap()).unwrap();
    drop(Client::connect(&d));
    let framer = send(&d, 20_000, Impair::default(), 5);
    let h = wait_for(&d, "all decoded and recorded", |h| {
        h.decoded_frames == framer.sent && h.rec_frames == framer.sent
    });
    assert_eq!((h.dec_dropped, h.rec_dropped), (0, 0));
    // A healthy client connecting now still gets data.
    let (mut c, _) = Client::connect(&d);
    assert!(matches!(c.next(), Message::Data { .. }));
    drop(stalled);
    let s = d.stop();
    assert_eq!(s.health.rec_frames, framer.sent);
    let _ = std::fs::remove_file(path);
}

#[test]
fn bad_input_is_counted_recorded_and_never_decoded() {
    let path = tmp("bad.mcap");
    let d = Daemon::start_live(opts(Some(path.clone()), false)).unwrap();
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    sock.connect(d.udp_addr.unwrap()).unwrap();
    // 1. Garbage. 2. Valid frame, unknown packet id. 3. Valid frame, wrong payload size for id 1.
    // 4. Oversize datagram. 5. One good frame.
    sock.send(b"hello, this is not telemetry").unwrap();
    let mut f = Vec::new();
    wire::encode(200, 0, 1, &[1, 2, 3], &mut f);
    sock.send(&f).unwrap();
    f.clear();
    wire::encode(1, 1, 2, &[0; 5], &mut f);
    sock.send(&f).unwrap();
    sock.send(&vec![0x55u8; wire::MAX_FRAME + 200]).unwrap();
    f.clear();
    wire::encode(4, 2, 3, &[0x08, 0x20, 1, 0xC4, 20], &mut f);
    sock.send(&f).unwrap();
    let h = wait_for(&d, "five datagrams", |h| h.rx_frames == 5 && h.dec_queue == 0 && h.decoded_frames == 1);
    assert_eq!(h.wire_errors, 1);
    assert_eq!(h.decode_errors, 2);
    assert_eq!(h.rx_oversize, 1);
    assert_eq!(h.samples, 4);
    {
        let store = d.store.lock().unwrap();
        let ch = mission().channel_by_name("status.battery").unwrap();
        let (t, v, _) = store.ring(ch).latest().unwrap();
        assert_eq!(t, 3);
        assert!((v - 8.2).abs() < 1e-9, "battery {v}");
        let rssi = mission().channel_by_name("status.rssi").unwrap();
        assert_eq!(store.ring(rssi).latest().unwrap().1, -60.0);
    }
    let s = d.stop();
    // The oversize datagram is the only thing not recorded.
    assert_eq!(s.health.rec_frames, 4);
    assert_eq!(record::read_file(&path).unwrap().frames.len(), 4);
    let _ = std::fs::remove_file(path);
}

#[test]
fn full_queues_drop_and_count_instead_of_blocking() {
    // A tiny queue and a burst with no pacing. Some frames must be dropped, and every one must be accounted for.
    let mut o = opts(None, false);
    o.queue = 4;
    let d = Daemon::start_live(o).unwrap();
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    sock.connect(d.udp_addr.unwrap()).unwrap();
    let mut rocket = DemoRocket::new(2, None);
    let mut framer = Framer::new(Impair::default(), 2);
    for _ in 0..30_000 {
        framer.push(&rocket.next_packet(), |b| {
            let _ = sock.send(b);
        });
    }
    std::thread::sleep(Duration::from_millis(300));
    let h = wait_for(&d, "queue drained", |h| h.dec_queue == 0);
    // received = decoded + dropped at the decoder queue. Frames the kernel dropped never reached us and show up as sequence gaps.
    assert_eq!(h.rx_frames, h.decoded_frames + h.dec_dropped, "{h:?}");
    assert!(h.rx_frames <= framer.sent);
    // Sequence gaps can only explain frames that were sent and not decoded.
    assert!(h.seq_lost <= framer.sent - h.decoded_frames, "{h:?}");
    d.stop();
}

#[test]
fn an_existing_systems_packets_decode_from_a_schema_with_no_downrange_header() {
    // The shipped example: two packed C structs, their own id byte, a uint32 millisecond clock.
    let toml = include_str!("../../../examples/custom-udp/legacy-vehicle.toml");
    let m = std::sync::Arc::new(downrange_core::schema::Mission::from_toml(toml).unwrap());
    let path = tmp("legacy.mcap");
    let d = Daemon::start_live(opts_for(m.clone(), Some(path.clone()), false)).unwrap();
    let sock = socket_to(&d);
    let nav = |ms: u32, alt: f32| {
        let mut b = vec![0x10u8];
        b.extend_from_slice(&ms.to_le_bytes());
        b.extend_from_slice(&alt.to_le_bytes());
        b.extend_from_slice(&12.5f32.to_le_bytes());
        for mg in [3i16, -2, 1000] {
            b.extend_from_slice(&mg.to_le_bytes());
        }
        b.push(2);
        b.extend_from_slice(&0xBEEFu16.to_le_bytes());
        b
    };
    // Start 1 s before their millisecond counter wraps, and run through the wrap.
    let start = u32::MAX - 1000;
    for i in 0..200u32 {
        sock.send(&nav(start.wrapping_add(i * 20), i as f32)).unwrap();
        if i % 50 == 0 {
            let mut pwr = vec![0x20u8];
            pwr.extend_from_slice(&start.wrapping_add(i * 20).to_le_bytes());
            pwr.extend_from_slice(&11_800u16.to_le_bytes());
            pwr.extend_from_slice(&850i16.to_le_bytes());
            pwr.push(31);
            sock.send(&pwr).unwrap();
        }
    }
    // Things that are not their packets: wrong size, unknown id.
    sock.send(&[0x10, 1, 2, 3]).unwrap();
    sock.send(&[0x99; 22]).unwrap();
    let h = wait_for(&d, "206 datagrams", |h| h.rx_frames == 206 && h.decoded_frames + h.decode_errors == 206);
    assert_eq!((h.decoded_frames, h.decode_errors), (204, 2));
    assert_eq!(
        (h.clock_wraps, h.clock_epochs, h.late_samples),
        (1, 0, 0),
        "the uint32 millisecond wrap is unwrapped, not treated as a reboot"
    );
    {
        let store = d.store.lock().unwrap();
        let alt = store.ring(m.channel_by_name("nav.alt").unwrap());
        assert_eq!(alt.head(), 200);
        let (_, chunks) = alt.range(0, u64::MAX);
        let times: Vec<i64> = chunks.iter().flat_map(|c| c.t.iter().copied()).collect();
        assert!(times.windows(2).all(|w| w[1] - w[0] == 20_000), "20 ms spacing straight through the wrap");
        assert_eq!(alt.latest().unwrap().1, 199.0);
        let az = store.ring(m.channel_by_name("nav.az").unwrap()).latest().unwrap().1;
        assert!((az - 9.80665).abs() < 1e-9, "1000 milli-g is {az} m/s^2");
        assert_eq!(store.ring(m.channel_by_name("pwr.bus").unwrap()).latest().unwrap().1, 11.8);
    }
    let live = d.stop();
    assert_eq!(
        live.health.rec_frames, 206,
        "every datagram is recorded raw, including the two that did not decode"
    );
    let (offline, _, _) = verify(&path, m.clone()).unwrap();
    assert_eq!(offline.digest, live.digest);

    // Export: one CSV per packet, engineering units, their timestamps untouched.
    let out = tmp("legacy-export");
    let s = downranged::export_csv(&path, m, &out).unwrap();
    assert_eq!((s.rows, s.frames_skipped), (204, 2));
    let nav_csv = std::fs::read_to_string(out.join("nav.csv")).unwrap();
    let mut lines = nav_csv.lines();
    assert_eq!(
        lines.next().unwrap(),
        "t_vehicle_s,t_rx_s,nav.id,nav.ms [ms],nav.alt [m],nav.vel [m/s],nav.ax [m/s^2],nav.ay [m/s^2],nav.az [m/s^2],nav.state,nav.crc"
    );
    assert_eq!(nav_csv.lines().count(), 201);
    assert!(lines.next().unwrap().starts_with("4294966.295000,"));
    assert_eq!(std::fs::read_to_string(out.join("pwr.csv")).unwrap().lines().count(), 5);
    let _ = (std::fs::remove_file(path), std::fs::remove_dir_all(out));
}

#[test]
fn export_writes_measured_and_analysis_files_for_the_demo_flight() {
    let path = tmp("export.mcap");
    let d = Daemon::start_live(opts(Some(path.clone()), false)).unwrap();
    let framer = send(
        &d,
        3000,
        Impair {
            corrupt: 0.01,
            ..Default::default()
        },
        1,
    );
    wait_for(&d, "received", |h| h.rx_frames == framer.sent && h.dec_queue == 0 && h.rec_queue == 0);
    let live = d.stop();
    let out = tmp("export-dir");
    let s = downranged::export_csv(&path, mission(), &out).unwrap();
    assert_eq!(s.rows, live.health.decoded_frames);
    assert_eq!(s.frames_skipped, framer.corrupted);
    for name in [
        "imu.csv",
        "baro.csv",
        "gps.csv",
        "status.csv",
        "estimates.csv",
        "predictions.csv",
        "transitions.csv",
        "events.json",
    ] {
        assert!(out.join(name).exists(), "{name} missing");
    }
    let est = std::fs::read_to_string(out.join("estimates.csv")).unwrap();
    assert!(est.starts_with("t_s,series,value,unit,role,producer\n") && est.contains(",est.alt,") && est.contains("vertical-kf/"));
    assert!(std::fs::read_to_string(out.join("transitions.csv")).unwrap().contains(",pad,boost,"));
    let events: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(out.join("events.json")).unwrap()).unwrap();
    assert!(events.is_array());
    let _ = (std::fs::remove_file(path), std::fs::remove_dir_all(out));
}
