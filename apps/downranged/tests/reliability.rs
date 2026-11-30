//! Failure behaviour: storage, vehicle clock, memory, network exposure.

mod common;
use common::*;

use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use downrange_core::ipc::{Message, REC_FAILED, REC_ON};
use downrange_core::schema::Mission;
use downrange_core::{quality, wire};
use downrange_gen::{DemoRocket, Framer, Impair, DEMO_MISSION_TOML};
use downranged::record::{self, Recorder, Reopen, Sink};
use downranged::{verify, Daemon, Overrides};

/// A file that starts refusing writes once `budget` bytes are on it, like a disk filling up.
struct FillingDisk {
    file: File,
    budget: u64,
    written: u64,
    /// Largest write accepted per call. Small values force partial writes.
    max_chunk: usize,
}

impl FillingDisk {
    fn boxed(path: &Path, budget: u64, max_chunk: usize) -> Box<dyn Sink> {
        Box::new(FillingDisk {
            file: File::options().write(true).create_new(true).open(path).unwrap(),
            budget,
            written: 0,
            max_chunk,
        })
    }
}

impl Write for FillingDisk {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let room = self.budget.saturating_sub(self.written) as usize;
        if room == 0 {
            return Err(io::Error::new(io::ErrorKind::StorageFull, "no space left on device"));
        }
        let n = buf.len().min(room).min(self.max_chunk);
        let n = self.file.write(&buf[..n])?;
        self.written += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Seek for FillingDisk {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.file.seek(pos)
    }
}

impl Sink for FillingDisk {
    fn sync(&mut self) -> io::Result<()> {
        self.file.sync_data()
    }
}

#[test]
fn a_full_disk_fails_the_recorder_loudly_and_nothing_else() {
    let path = tmp("full.mcap");
    let recorder = Recorder::to_sink(FillingDisk::boxed(&path, 200_000, usize::MAX), &mission(), None).unwrap();
    let d = Daemon::start_live_with(
        opts(None, true),
        Overrides {
            recorder: Some(recorder),
            analyzer: None,
        },
    )
    .unwrap();
    let (mut client, _) = Client::connect(&d);

    let (mut rocket, mut framer) = (DemoRocket::new(8, None), Framer::new(Impair::default(), 8));
    let mut sent = Vec::new();
    // Some telemetry while the disk still has room, long enough for it to be synced. Then the disk fills.
    pump(&d, &mut rocket, &mut framer, 1000, Some(&mut sent));
    std::thread::sleep(Duration::from_millis(300));
    pump(&d, &mut rocket, &mut framer, 7000, Some(&mut sent));
    // The failure surfaces at the next flush, at most sync_ms after the disk fills.
    let h = wait_for(&d, "everything decoded and the recorder failed", |h| {
        h.decoded_frames == framer.sent && h.rec_queue == 0 && h.rec_state == REC_FAILED
    });

    // The recorder says it failed, counts what it lost, and the totals still add up.
    assert_eq!(h.rec_state, REC_FAILED);
    assert!(h.rec_errors >= 1);
    assert!(h.rec_dropped > 0, "frames after the failure must be counted as not saved");
    assert_eq!(h.rec_frames + h.rec_dropped, h.rx_frames);
    // Decoding never stopped.
    assert_eq!((h.decoded_frames, h.dec_dropped), (framer.sent, 0));

    // A client sees the failed state in the very next health record. This is what the UI shows in red.
    let seen_by_client = (0..50).find_map(|_| match client.next() {
        Message::Data { health, .. } if health.rec_state == REC_FAILED => Some(health),
        _ => None,
    });
    assert!(seen_by_client.is_some_and(|h| h.rec_dropped > 0));

    d.stop();
    // What reached the disk before it filled is still a readable recording: a clean prefix of what was sent.
    let on_disk = record::read_file(&path).unwrap();
    assert!(on_disk.info.truncated);
    // Frames counted as recorded are the ones that were synced before the failure, and all of them can be read back.
    assert!(!on_disk.frames.is_empty());
    // The promise runs one way: nothing is claimed that can't be read back. The file may hold
    // more than was claimed, when the last chunk reached the disk and only the sync after it
    // failed. Those frames are readable, and the recorder still doesn't vouch for them.
    assert!(
        on_disk.frames.len() as u64 >= h.rec_frames,
        "every frame reported as recorded is readable: {} on disk, {} claimed",
        on_disk.frames.len(),
        h.rec_frames
    );
    assert!(h.rec_frames > 0, "what was synced before the disk filled is claimed");
    for (got, want) in on_disk.frames.iter().zip(&sent) {
        assert_eq!(&got.data, want);
    }
    let _ = std::fs::remove_file(path);
}

#[test]
fn recording_resumes_in_a_new_segment_when_storage_comes_back() {
    let first = tmp("seg1.mcap");
    let second = tmp("seg2.mcap");
    let attempts = Arc::new(AtomicU32::new(0));
    let reopen: Reopen = {
        let (attempts, second) = (attempts.clone(), second.clone());
        Box::new(move |_n| {
            // The first two attempts fail, as they would while the disk is still full.
            if attempts.fetch_add(1, Ordering::Relaxed) < 2 {
                return Err(io::Error::new(io::ErrorKind::StorageFull, "still full"));
            }
            Ok(Box::new(File::options().write(true).create_new(true).open(&second)?) as Box<dyn Sink>)
        })
    };
    let mut recorder = Recorder::to_sink(FillingDisk::boxed(&first, 40_000, usize::MAX), &mission(), Some(reopen)).unwrap();
    recorder.retry_every = Duration::from_millis(60);
    let d = Daemon::start_live_with(
        opts(None, false),
        Overrides {
            recorder: Some(recorder),
            analyzer: None,
        },
    )
    .unwrap();

    let (mut rocket, mut framer) = (DemoRocket::new(9, None), Framer::new(Impair::default(), 9));
    pump(&d, &mut rocket, &mut framer, 6000, None);
    wait_for(&d, "the recorder to fail", |h| h.rec_state == REC_FAILED || h.rec_segments == 2);
    // Keep telemetry flowing while the recorder retries, then after it has recovered.
    for _ in 0..12 {
        pump(&d, &mut rocket, &mut framer, 500, None);
        std::thread::sleep(Duration::from_millis(40));
    }
    let h = wait_for(&d, "recording resumed and drained", |h| {
        h.rec_state == REC_ON && h.rec_segments == 2 && h.rec_queue == 0 && h.rx_frames == framer.sent
    });
    assert!(attempts.load(Ordering::Relaxed) >= 3);
    assert!(h.rec_dropped > 0, "the gap is counted, not hidden");
    assert_eq!(h.rec_frames + h.rec_dropped, h.rx_frames);
    assert_eq!(h.decoded_frames, framer.sent);
    d.stop();

    let (a, b) = (record::read_file(&first).unwrap(), record::read_file(&second).unwrap());
    assert!(a.info.truncated, "the failed segment has no footer");
    assert!(!b.info.truncated, "the resumed segment is closed properly");
    assert!(!b.frames.is_empty());
    assert_eq!(
        a.frames.len() as u64 + b.frames.len() as u64,
        h.rec_frames,
        "recorded count equals what can be read back from both segments"
    );
    assert_eq!(b.info.mission_toml.as_deref(), Some(DEMO_MISSION_TOML), "each segment is self-describing");
    // The resumed segment decodes on its own.
    let (summary, _, _) = verify(&second, mission()).unwrap();
    assert_eq!(summary.health.decoded_frames, b.frames.len() as u64);
    let _ = (std::fs::remove_file(first), std::fs::remove_file(second));
}

#[test]
fn partial_writes_do_not_corrupt_a_recording() {
    // The sink accepts at most 7 bytes per write call. Every byte must still land, in order.
    let path = tmp("partial.mcap");
    let m = mission();
    let mut rec = Recorder::to_sink(FillingDisk::boxed(&path, u64::MAX, 7), &m, None).unwrap();
    let (mut rocket, mut framer) = (DemoRocket::new(4, None), Framer::new(Impair::default(), 4));
    let mut sent: Vec<Vec<u8>> = Vec::new();
    for i in 0..600 {
        framer.push(&rocket.next_packet(), |b| sent.push(b.to_vec()));
        let b = sent.last().unwrap();
        let mut f = Box::new(downranged::Frame {
            rx_mono_ns: i,
            rx_wall_ns: 0,
            len: b.len() as u16,
            data: [0; wire::MAX_FRAME],
        });
        f.data[..b.len()].copy_from_slice(b);
        rec.write(&f).unwrap();
        if i % 100 == 99 {
            rec.sync().unwrap();
        }
    }
    rec.finish().unwrap();
    let back = record::read_file(&path).unwrap();
    assert!(!back.info.truncated);
    assert_eq!(back.frames.len(), 600);
    assert!(back.frames.iter().zip(&sent).all(|(a, b)| &a.data == b));
    let _ = std::fs::remove_file(path);
}

#[test]
fn a_failed_recorder_reports_failure_from_every_call() {
    let path = tmp("dead.mcap");
    let mut rec = Recorder::to_sink(FillingDisk::boxed(&path, 20_000, usize::MAX), &mission(), None).unwrap();
    let frame = Box::new(downranged::Frame {
        rx_mono_ns: 0,
        rx_wall_ns: 0,
        len: 1000,
        data: [7; wire::MAX_FRAME],
    });
    let mut failed_at = None;
    for i in 0..2000 {
        if rec.write(&frame).is_err() || (i % 50 == 49 && rec.sync().is_err()) {
            failed_at = Some(i);
            break;
        }
    }
    assert!(failed_at.is_some(), "a 20 kB sink cannot hold megabytes");
    assert!(rec.is_failed());
    assert!(rec.write(&frame).is_err() && rec.sync().is_err());
    assert!(!rec.try_recover(), "no continuation sink was configured");
    assert!(rec.finish().is_err(), "finishing a failed recording must not report success");
    let _ = std::fs::remove_file(path);
}

#[cfg(target_os = "linux")]
#[test]
fn the_operating_systems_own_disk_full_error_is_handled() {
    // /dev/full accepts opens and fails every write with ENOSPC. This is the real error, not a simulated one.
    let sink = Box::new(File::options().write(true).open("/dev/full").unwrap()) as Box<dyn Sink>;
    let Err(e) = Recorder::to_sink(sink, &mission(), None) else {
        panic!("recording to a full device must not start")
    };
    assert!(e.to_string().to_lowercase().contains("no space"), "{e}");
    // Through the daemon: a recorder that cannot be created stops startup before any telemetry is accepted.
    assert!(Daemon::start_live(opts(Some("/dev/full/nope.mcap".into()), false)).is_err());
}

#[test]
fn a_vehicle_reboot_mid_session_does_not_need_a_daemon_restart() {
    let path = tmp("reboot.mcap");
    let d = Daemon::start_live(opts(Some(path.clone()), false)).unwrap();
    // First boot: 3,000 packets, about 17.6 s of vehicle time.
    let first = send(&d, 3000, Impair::default(), 1);
    let before = wait_for(&d, "first boot decoded", |h| h.decoded_frames == first.sent);
    assert_eq!(before.clock_epochs, 0);
    std::thread::sleep(Duration::from_millis(150));
    // The flight computer reboots: vehicle time and the sequence counter both start again from zero.
    let second = send(&d, 3000, Impair::default(), 2);
    let h = wait_for(&d, "second boot decoded", |h| h.decoded_frames == first.sent + second.sent);

    assert_eq!(h.clock_epochs, 1, "exactly one clock reset");
    assert_eq!(h.late_samples, 0, "samples after the reboot must be stored, not thrown away as late");
    assert_eq!(h.seq_late, 0, "the restarted sequence counter is not a stream of late frames");
    assert!(
        h.t_vehicle_us > before.t_vehicle_us + 17_000_000,
        "time kept moving forward: {} -> {}",
        before.t_vehicle_us,
        h.t_vehicle_us
    );
    {
        let store = d.store.lock().unwrap();
        let az = store.ring(mission().channel_by_name("imu.az").unwrap());
        // Every imu sample from both boots is in the store, in strictly increasing time.
        let (_, chunks) = az.range(0, u64::MAX);
        let times: Vec<i64> = chunks.iter().flat_map(|c| c.t.iter().copied()).collect();
        assert!(times.windows(2).all(|w| w[0] < w[1]));
        let marked: Vec<usize> = chunks
            .iter()
            .flat_map(|c| c.q.iter().copied())
            .enumerate()
            .filter(|(_, q)| q & quality::EPOCH_START != 0)
            .map(|(i, _)| i)
            .collect();
        assert!(
            !marked.is_empty() && marked.len() <= 3,
            "the first samples of the new epoch are flagged: {marked:?}"
        );
        // The gap across the reset is about the real 150 ms pause, not zero and not minutes.
        let gap_us = times[marked[0]] - times[marked[0] - 1];
        assert!((100_000..2_000_000).contains(&gap_us), "gap across reset was {gap_us} us");
    }
    let live = d.stop();
    // The raw recording still has the original vehicle timestamps, and decoding it again gives the same result.
    let raw = record::read_file(&path).unwrap();
    let (hdr, _) = wire::parse(&raw.frames[3000].data).unwrap();
    assert!(
        hdr.t_vehicle_us < 100_000,
        "raw timestamp after reboot is preserved as sent: {}",
        hdr.t_vehicle_us
    );
    let (offline, _, _) = verify(&path, mission()).unwrap();
    assert_eq!(offline.digest, live.digest);
    assert_eq!(offline.health.clock_epochs, 1);
    let _ = std::fs::remove_file(path);
}

#[test]
fn a_32_bit_vehicle_clock_wrap_is_handled_live() {
    let toml = DEMO_MISSION_TOML.replace("udp = \"127.0.0.1:48620\"", "udp = \"127.0.0.1:48620\"\ntime_wrap_bits = 32");
    let m = Arc::new(Mission::from_toml(&toml).unwrap());
    let d = Daemon::start_live(opts_for(m.clone(), None, false)).unwrap();
    let sock = socket_to(&d);
    let modulus = 1u64 << 32;
    let start = modulus - 2_000_000; // 2 s before the counter wraps
    let mut frame = Vec::new();
    for i in 0..400u64 {
        frame.clear();
        // A status packet every 10 ms. The counter the vehicle sends is 32 bits wide.
        wire::encode(4, i as u32, (start + i * 10_000) % modulus, &[0x08, 0x20, 1, 0xC4, 20], &mut frame);
        sock.send(&frame).unwrap();
        if i % 50 == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    let h = wait_for(&d, "400 frames", |h| h.decoded_frames == 400);
    assert_eq!((h.clock_wraps, h.clock_epochs, h.late_samples), (1, 0, 0));
    let store = d.store.lock().unwrap();
    let ring = store.ring(m.channel_by_name("status.battery").unwrap());
    assert_eq!(ring.head(), 400);
    let (_, chunks) = ring.range(0, u64::MAX);
    let times: Vec<i64> = chunks.iter().flat_map(|c| c.t.iter().copied()).collect();
    assert!(times.windows(2).all(|w| w[1] - w[0] == 10_000), "time is continuous across the wrap");
    drop(store);
    d.stop();
}

#[test]
fn reordered_and_stale_frames_do_not_trigger_a_clock_reset() {
    let d = Daemon::start_live(opts(None, false)).unwrap();
    let (mut rocket, mut framer) = (
        DemoRocket::new(3, None),
        Framer::new(
            Impair {
                reorder: 0.05,
                duplicate: 0.02,
                loss: 0.02,
                corrupt: 0.0,
            },
            3,
        ),
    );
    pump(&d, &mut rocket, &mut framer, 6000, None);
    let h = wait_for(&d, "all received", |h| h.rx_frames == framer.sent && h.dec_queue == 0);
    assert_eq!(h.clock_epochs, 0);
    assert!(h.seq_late > 0 && h.late_samples > 0);
    // One frame from far in the past: held, then released as late. Still no reset.
    let sock = socket_to(&d);
    let mut frame = Vec::new();
    wire::encode(4, 0, 5, &[0x08, 0x20, 1, 0xC4, 20], &mut frame);
    sock.send(&frame).unwrap();
    pump(&d, &mut rocket, &mut framer, 200, None);
    let h = wait_for(&d, "the rest", |h| h.rx_frames == framer.sent + 1 && h.dec_queue == 0);
    assert_eq!(h.clock_epochs, 0);
    d.stop();
}

#[test]
fn the_client_stream_is_only_served_on_loopback() {
    for addr in ["0.0.0.0:0", "192.168.1.20:48621", "10.0.0.5:0", "[::]:0"] {
        let mut o = opts(None, true);
        o.tcp = Some(addr.into());
        let Err(e) = Daemon::start_live(o) else {
            panic!("{addr} must be refused")
        };
        assert!(e.to_string().contains("loopback"), "{addr}: {e}");
    }
    // Replay is held to the same rule.
    let path = tmp("loopback.mcap");
    let d = Daemon::start_live(opts(Some(path.clone()), false)).unwrap();
    send(&d, 50, Impair::default(), 1);
    d.stop();
    let mut o = opts(None, true);
    o.tcp = Some("0.0.0.0:0".into());
    assert!(Daemon::start_replay(&path, o, 0.0).is_err());
    // Loopback itself works.
    let ok = Daemon::start_live(opts(None, true)).unwrap();
    assert!(ok.tcp_addr.unwrap().ip().is_loopback());
    ok.stop();
    let _ = std::fs::remove_file(path);
}

#[test]
fn idle_channels_cost_no_sample_memory_and_the_budget_is_a_ceiling() {
    // 5,000 channels in 50 packets. Only one packet ever arrives.
    let mut toml = String::from("[mission]\nname = \"wide\"\n[store]\ncapacity = 65536\nretention_s = 60.0\nmemory_budget_mb = 64\n");
    for p in 1..=50 {
        toml.push_str(&format!("[[packet]]\nid = {p}\nname = \"p{p}\"\nrate_hz = 10.0\n"));
        for f in 0..100 {
            toml.push_str(&format!("  [[packet.field]]\n  name = \"f{f}\"\n  type = \"f32\"\n"));
        }
    }
    let m = Arc::new(Mission::from_toml(&toml).unwrap());
    assert_eq!(m.channels.len(), 5000);
    // 10 Hz x 60 s = 600 samples per channel: 51 MB for all of them, inside the 64 MB budget.
    assert_eq!(m.capacities[0], 600);
    assert!(!m.capacity_scaled);
    let d = Daemon::start_live(opts_for(m.clone(), None, false)).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let idle = d.health();
    assert_eq!(idle.store_bytes, 0, "no telemetry yet, so no sample memory");
    assert_eq!(idle.store_bytes_max, 5000 * 600 * 17);

    let sock = socket_to(&d);
    let payload: Vec<u8> = (0..100).flat_map(|i| (i as f32).to_le_bytes()).collect();
    let mut frame = Vec::new();
    for i in 0..2000u32 {
        frame.clear();
        wire::encode(7, i, i as u64 * 100_000, &payload, &mut frame);
        sock.send(&frame).unwrap();
        if i % 64 == 0 {
            std::thread::sleep(Duration::from_micros(300));
        }
    }
    wait_for(&d, "2000 frames", |h| h.decoded_frames == 2000);
    std::thread::sleep(Duration::from_millis(300));
    let h = d.health();
    // Only packet 7's 100 channels hold data, each full at 600 samples.
    assert_eq!(h.store_bytes, 100 * 600 * 17);
    assert!(h.store_bytes <= h.store_bytes_max);
    d.stop();

    // A budget smaller than the request scales every buffer down instead of failing or overshooting.
    let tight = Mission::from_toml(&toml.replace("memory_budget_mb = 64", "memory_budget_mb = 8")).unwrap();
    assert!(tight.capacity_scaled);
    assert!(tight.store_bytes_when_full() <= 8 << 20);
}

/// A GPS receiver on a TCP port that prints RMC once a second, `behind_ms` behind this computer's clock.
fn fake_gps(behind_ms: i64, stop: Arc<std::sync::atomic::AtomicBool>) -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        while !stop.load(Ordering::Relaxed) {
            let now_us = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros() as i64;
            let gps = now_us - behind_ms * 1000;
            let (days, sod) = (gps.div_euclid(86_400_000_000), gps.rem_euclid(86_400_000_000) / 1_000_000);
            // "YYYY-MM-DD" to RMC's ddmmyy.
            let date = downrange_core::calib::civil_from_days(days);
            let body = format!(
                "GPRMC,{:02}{:02}{:02}.00,A,,,,,,,{}{}{},,",
                sod / 3600,
                sod / 60 % 60,
                sod % 60,
                &date[8..10],
                &date[5..7],
                &date[2..4]
            );
            let line = format!("${body}*{:02X}\r\n", body.bytes().fold(0u8, |a, c| a ^ c));
            if s.write_all(line.as_bytes()).is_err() {
                return;
            }
            // Half-second steps, so whole seconds are printed promptly after they start.
            std::thread::sleep(Duration::from_millis(500));
        }
    });
    addr
}

#[test]
fn a_gps_time_source_is_in_the_health_and_the_recording() {
    let path = tmp("gps-time.mcap");
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let gps = fake_gps(400, stop.clone());
    let mut o = opts(Some(path.clone()), false);
    o.gps_time = Some(downranged::timesrc::Source::parse(&format!("tcp:{gps}"), None).unwrap());
    let d = Daemon::start_live(o).unwrap();
    // The fake prints each second up to 500 ms late, on top of being 400 ms behind. The first
    // sentence can be up to 1.4 s off. The offset is the least delayed sentence in the window, so
    // within a few sentences it's between 400 and 900 ms.
    let h = wait_for(&d, "GPS time", |h| {
        h.time_source == downrange_core::ipc::TIME_GPS && (h.time_offset_us as i64) < 950_000
    });
    let off_ms = h.time_offset_us as i64 / 1000;
    assert!((400..950).contains(&off_ms), "offset {off_ms} ms");
    let sent = send(&d, 200, Impair::default(), 1);
    wait_for(&d, "frames recorded", |h| h.rec_frames == sent.sent);
    d.stop();
    stop.store(true, Ordering::Relaxed);
    let file = record::read_file(&path).unwrap();
    assert!(!file.info.time.is_empty(), "time notes in the recording");
    let n = &file.info.time[file.info.time.len() - 1];
    assert!(n.source.starts_with("GPS NMEA from tcp:127.0.0.1:"), "{}", n.source);
    assert!(n.offset_us.is_some_and(|o| (400_000..950_000).contains(&o)), "{:?}", n.offset_us);
    // The frames are all there, around the notes.
    assert_eq!(file.frames.len() as u64, sent.sent);
    let text = downranged::timesrc::summary(&file.info.time, file.info.first_rx_wall_ns);
    assert!(text.contains("this computer minus GPS UTC: +"), "{text}");
}

/// An MJPEG camera on a TCP port. Frame k is a fake JPEG holding the text "frame-k", 20 a second.
fn fake_camera(stop: Arc<std::sync::atomic::AtomicBool>) -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let mut req = [0u8; 1024];
        let _ = io::Read::read(&mut s, &mut req);
        s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=f\r\n\r\n")
            .unwrap();
        let mut k = 0u32;
        while !stop.load(Ordering::Relaxed) {
            let mut jpg = vec![0xFF, 0xD8];
            jpg.extend_from_slice(format!("frame-{k}").as_bytes());
            jpg.extend_from_slice(&[0xFF, 0xD9]);
            if write!(s, "--f\r\nContent-Type: image/jpeg\r\n\r\n").is_err() || s.write_all(&jpg).is_err() {
                return;
            }
            k += 1;
            std::thread::sleep(Duration::from_millis(50));
        }
    });
    addr
}

#[test]
fn camera_frames_are_recorded_and_put_back_in_step_with_the_replay() {
    let path = tmp("camera.mcap");
    let live_dir = tmp("camera-live");
    let replay_dir = tmp("camera-replay");
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cam = fake_camera(stop.clone());
    let mut o = opts(Some(path.clone()), false);
    o.cameras = vec![downranged::video::parse_camera_arg(&format!("pad=http://{cam}/stream")).unwrap()];
    o.camera_fps = 10.0;
    o.camera_out = Some(live_dir.clone());
    let d = Daemon::start_live(o).unwrap();
    // Telemetry spread over about 1.5 s, so camera frames fall between telemetry frames.
    let mut sent = 0;
    for seed in 0..15 {
        sent += send(&d, 40, Impair::default(), 100 + seed).sent;
        std::thread::sleep(Duration::from_millis(100));
    }
    let h = wait_for(&d, "frames recorded", |h| h.rec_frames == sent && h.cam_frames >= 8);
    assert_eq!(h.cam_dropped, 0);
    let live = std::fs::read(live_dir.join("pad.jpg")).unwrap();
    assert!(downranged::video::looks_like_image(&live));
    d.stop();
    stop.store(true, Ordering::Relaxed);

    let file = record::read_file(&path).unwrap();
    assert_eq!(file.frames.len() as u64, sent);
    let imgs = &file.images;
    assert!(imgs.len() >= 8, "{} camera frames", imgs.len());
    assert!(imgs.iter().all(|i| i.camera == "pad"));
    // 10 a second at most, from a camera sending 20: every other frame or so, in order.
    let gaps_ms: Vec<u64> = imgs.windows(2).map(|w| (w[1].rx_mono_ns - w[0].rx_mono_ns) / 1_000_000).collect();
    assert!(gaps_ms.iter().all(|g| *g >= 90), "rate limited: gaps {gaps_ms:?} ms");
    let ids: Vec<u32> = imgs
        .iter()
        .map(|i| {
            std::str::from_utf8(&i.data[2..i.data.len() - 2]).unwrap()["frame-".len()..]
                .parse()
                .unwrap()
        })
        .collect();
    assert!(ids.windows(2).all(|w| w[1] > w[0]), "{ids:?}");
    // Camera and telemetry stamps are on one clock.
    let (t0, t1) = (file.frames[0].rx_mono_ns, file.frames[file.frames.len() - 1].rx_mono_ns);
    assert!(imgs.iter().filter(|i| (t0..=t1).contains(&i.rx_mono_ns)).count() >= 6);

    // Replay as fast as possible: at the end, the file holds the last frame taken before the
    // last telemetry frame. Not the last frame recorded, which came after it.
    let mut ro = opts(None, false);
    ro.camera_out = Some(replay_dir.clone());
    let r = Daemon::start_replay(&path, ro, 0.0).unwrap();
    while !r.replay_finished() {
        std::thread::sleep(Duration::from_millis(10));
    }
    let shown = r.stop().health.cam_frames;
    let want = imgs.iter().rfind(|i| i.rx_mono_ns <= t1).unwrap();
    assert_eq!(std::fs::read(replay_dir.join("pad.jpg")).unwrap(), want.data);
    assert!(shown >= 6, "{shown} frames written on replay");

    // Export puts them in files with the same t_rx_s as the packet CSVs.
    let out = tmp("camera-export");
    let s = downranged::export_csv(&path, mission(), &out).unwrap();
    assert_eq!(s.images, imgs.len() as u64);
    let list = std::fs::read_to_string(out.join("camera/pad/frames.csv")).unwrap();
    assert_eq!(list.lines().count(), imgs.len() + 1);
    assert!(list.starts_with("file,t_rx_s,utc_ns\n00000000.jpg,"));
    for d in [&live_dir, &replay_dir, &out] {
        let _ = std::fs::remove_dir_all(d);
    }
}
