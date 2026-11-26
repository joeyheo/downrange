//! Release-gate tests added for v0.1.0-alpha.1: counter reconciliation, client reconnect,
//! memory limits, version checks, and clock epochs through recording and replay.

use std::collections::BTreeMap;
use std::io::BufWriter;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use downrange_core::ipc::Message;
use downrange_core::schema::{Mission, BYTES_PER_SAMPLE, DEFAULT_BUDGET_MB};
use downrange_core::ChannelId;
use downrange_gen::{DemoRocket, Framer, Impair, DEMO_MISSION_TOML};
use downranged::{record, verify, Daemon};

mod common;
use common::*;

#[test]
fn every_frame_is_accounted_for_under_loss_corruption_reordering_and_duplication() {
    let path = tmp("accounting.mcap");
    let d = Daemon::start_live(opts(Some(path.clone()), true)).unwrap();
    let (_client, _) = Client::connect(&d);
    let impair = Impair {
        loss: 0.05,
        corrupt: 0.03,
        reorder: 0.05,
        duplicate: 0.03,
    };
    let framer = send(&d, 20_000, impair, 21);
    assert!(framer.dropped > 500 && framer.corrupted > 300 && framer.reordered > 500 && framer.duplicated > 300);
    let h = wait_for(&d, "everything sent to be handled", |h| {
        h.rx_frames == framer.sent && h.dec_queue == 0 && h.rec_queue == 0 && h.rec_frames + h.rec_dropped == h.rx_frames
    });
    // Lost before the application: the sender dropped them, so the daemon never saw them.
    // They show up only as gaps in the sequence numbers.
    assert_eq!(h.rx_frames, framer.sent, "nothing is lost on loopback at this rate");
    // seq_lost counts sequence numbers never seen in a valid frame: dropped by the sender, or damaged
    // on the way. A loss at the very end of the run cannot be seen, because no later frame reveals it.
    let missing = framer.dropped + framer.corrupted;
    assert!(
        h.seq_lost <= missing && h.seq_lost + 8 >= missing,
        "seq_lost {} but {} dropped + {} corrupted",
        h.seq_lost,
        framer.dropped,
        framer.corrupted
    );
    // Lost inside the application: none at this rate, and each stage says so separately.
    assert_eq!((h.dec_dropped, h.rec_dropped, h.ana_dropped), (0, 0, 0));
    // Recorder: every received datagram is in the file, damaged ones included.
    assert_eq!(h.rec_frames, h.rx_frames);
    // Decoder: every received datagram is either decoded or counted under exactly one reason.
    assert_eq!(
        h.rx_frames,
        h.decoded_frames + h.wire_errors + h.crc_errors + h.decode_errors + h.dec_dropped,
        "decoded {} + wire {} + crc {} + decode {} + dropped {} != received {}",
        h.decoded_frames,
        h.wire_errors,
        h.crc_errors,
        h.decode_errors,
        h.dec_dropped,
        h.rx_frames
    );
    // Every corrupted frame is rejected. A corrupted frame that was also duplicated is rejected twice.
    let rejected = h.wire_errors + h.crc_errors + h.decode_errors;
    assert!(rejected >= framer.corrupted, "rejected {rejected} < corrupted {}", framer.corrupted);
    // Every duplicate is either a second valid copy (seq_dup) or a second damaged copy (rejected again).
    assert_eq!(
        h.seq_dup + (rejected - framer.corrupted),
        framer.duplicated,
        "duplicates are counted, and do not hide loss"
    );
    // Late = reordered or duplicated.
    assert!(h.seq_late >= h.seq_dup && h.seq_late <= h.seq_dup + framer.reordered);
    let live = d.stop();
    // The recording replays to the same samples and the same analysis results.
    let (offline, info, _) = verify(&path, mission()).unwrap();
    assert_eq!(info.frames, live.health.rec_frames);
    assert_eq!(offline.digest, live.digest);
    assert_eq!(offline.analysis_digest, live.analysis_digest);
    assert_eq!(offline.health.seq_lost, live.health.seq_lost);
    assert_eq!(offline.health.crc_errors, live.health.crc_errors);
    let _ = std::fs::remove_file(path);
}

fn drain_channel(client: &mut Client, d: &Daemon, ch: u16, from_index: Option<u64>) -> (u64, Vec<i64>) {
    let head = d.store.lock().unwrap().ring(ChannelId(ch)).head();
    let mut first = None;
    let mut next = from_index;
    let mut times = Vec::new();
    let t = Instant::now();
    while next.is_none_or(|n| n < head) {
        assert!(t.elapsed() < Duration::from_secs(10), "client stalled at index {next:?} of {head}");
        if let Message::Data { blocks, .. } = client.next() {
            for b in blocks.iter().filter(|b| b.channel == ch) {
                if let Some(n) = next {
                    assert_eq!(b.first_index, n, "gap or repeat in the stream");
                }
                first.get_or_insert(b.first_index);
                next = Some(b.first_index + b.t_us.len() as u64);
                times.extend_from_slice(&b.t_us);
            }
        }
    }
    (first.unwrap_or(0), times)
}

#[test]
fn a_client_that_reconnects_gets_the_history_and_then_a_gapless_stream() {
    let d = Daemon::start_live(opts(None, true)).unwrap();
    let az = mission().channel_by_name("imu.az").unwrap().0;
    let mut rocket = DemoRocket::new(3, None);
    let mut framer = Framer::new(Impair::default(), 3);

    let (mut c1, _) = Client::connect(&d);
    wait_for(&d, "client 1 registered", |h| h.clients == 1);
    pump(&d, &mut rocket, &mut framer, 3000, None);
    wait_for(&d, "first part decoded", |h| h.decoded_frames == framer.sent);
    let (first1, t1) = drain_channel(&mut c1, &d, az, Some(0));
    assert_eq!(first1, 0);
    drop(c1);
    wait_for(&d, "client 1 gone", |h| h.clients == 0);

    // Telemetry keeps arriving while no client is connected.
    pump(&d, &mut rocket, &mut framer, 3000, None);
    wait_for(&d, "second part decoded", |h| h.decoded_frames == framer.sent);

    let (mut c2, hello) = Client::connect(&d);
    assert_eq!(hello.daemon_version, downrange_core::version::APP);
    wait_for(&d, "client 2 registered", |h| h.clients == 1);
    let (first2, t2) = drain_channel(&mut c2, &d, az, None);
    assert_eq!(first2, 0, "a new client is sent the history the daemon still holds, from its start");
    assert!(t2.len() > t1.len());
    assert_eq!(&t2[..t1.len()], &t1[..], "the history matches what the first client saw");
    assert!(t2.windows(2).all(|w| w[0] < w[1]));

    // And the stream continues without a gap after the catch-up.
    pump(&d, &mut rocket, &mut framer, 1000, None);
    wait_for(&d, "third part decoded", |h| h.decoded_frames == framer.sent);
    let (_, t3) = drain_channel(&mut c2, &d, az, Some(t2.len() as u64));
    assert!(!t3.is_empty() && t3[0] > *t2.last().unwrap());
    let h = d.health();
    assert_eq!((h.dec_dropped, h.rec_dropped), (0, 0), "client churn costs acquisition nothing");
    d.stop();
}

fn big_mission(extra_store: &str) -> String {
    let mut s = format!("downrange_schema = 1\n[mission]\nname = \"big\"\n{extra_store}");
    for id in 1..=100 {
        s += &format!("[[packet]]\nid = {id}\nname = \"p{id}\"\n");
        for f in 0..100 {
            s += &format!("  [[packet.field]]\n  name = \"f{f}\"\n  type = \"f32\"\n");
        }
    }
    s
}

#[test]
fn ten_thousand_channels_with_no_store_settings_stay_inside_the_default_budget() {
    let m = Mission::from_toml(&big_mission("")).unwrap();
    assert_eq!(m.channels.len(), 10_000);
    assert!(m.capacity_scaled);
    assert!(
        m.store_bytes_when_full() <= DEFAULT_BUDGET_MB << 20,
        "{} MB when full, default budget is {DEFAULT_BUDGET_MB} MB",
        m.store_bytes_when_full() >> 20
    );
    // Unscaled, the same file would ask for 10,000 x 262,144 samples = 44 GB.
    assert_eq!(m.capacities.iter().sum::<usize>() * BYTES_PER_SAMPLE, m.store_bytes_when_full());
    let w = m.warnings.join("\n");
    assert!(w.contains("memory_budget_mb") && w.contains("scaled"), "the operator is told: {w}");
    assert!(w.contains("no store.retention_s"), "{w}");
    // The daemon starts with it and allocates nothing until data arrives.
    let d = Daemon::start_live(opts_for(Arc::new(m), None, false)).unwrap();
    let h = d.health();
    assert_eq!(h.store_bytes, 0);
    assert!(h.store_bytes_max <= (DEFAULT_BUDGET_MB as u64) << 20);
    d.stop();
}

#[test]
fn a_budget_too_small_for_the_channel_count_is_an_error_not_a_silent_overrun() {
    let e = Mission::from_toml(&big_mission("[store]\nmemory_budget_mb = 1\n"))
        .unwrap_err()
        .to_string();
    assert!(e.contains("too small for 10000 channels") && e.contains("11 MB"), "{e}");
}

#[test]
fn a_full_channel_buffer_evicts_the_oldest_samples_and_counts_them() {
    let toml = DEMO_MISSION_TOML.replace("capacity = 262144", "capacity = 64");
    assert_ne!(toml, DEMO_MISSION_TOML);
    let m = Arc::new(Mission::from_toml(&toml).unwrap());
    assert!(m.capacities.iter().all(|c| *c == 64));
    let path = tmp("evict.mcap");
    let d = Daemon::start_live(opts_for(m.clone(), Some(path.clone()), true)).unwrap();
    let (mut client, _) = Client::connect(&d);
    wait_for(&d, "client registered", |h| h.clients == 1);
    let az = m.channel_by_name("imu.az").unwrap().0;
    let framer = send(&d, 6000, Impair::default(), 4);
    // The eviction counter is published a few times a second, so wait for it to catch up with the store.
    let kept = || d.store.lock().unwrap().rings().map(|(_, r)| r.len() as u64).sum::<u64>();
    let h = wait_for(&d, "all decoded, and every sample either still in memory or counted as evicted", |h| {
        h.decoded_frames == framer.sent && h.rec_frames == framer.sent && h.store_evicted > 0 && h.store_evicted == h.samples - kept()
    });
    assert!(h.store_bytes <= h.store_bytes_max && h.store_bytes_max == 21 * 64 * 17);
    // Eviction is retention, not loss: nothing was dropped, the recording has every frame,
    // and a connected client was sent every sample or told how many it missed.
    assert_eq!((h.dec_dropped, h.rec_dropped), (0, 0));
    let head = d.store.lock().unwrap().ring(ChannelId(az)).head();
    let (mut got, mut skipped, mut next) = (0u64, 0u64, 0u64);
    let t = Instant::now();
    while next < head {
        assert!(t.elapsed() < Duration::from_secs(10));
        if let Message::Data { blocks, .. } = client.next() {
            for b in blocks.iter().filter(|b| b.channel == az) {
                assert_eq!(b.first_index, next + b.skipped, "skipped samples are reported, not hidden");
                skipped += b.skipped;
                got += b.t_us.len() as u64;
                next = b.first_index + b.t_us.len() as u64;
            }
        }
    }
    assert_eq!(got + skipped, head);
    let live = d.stop();
    let (offline, info, _) = verify(&path, m).unwrap();
    assert_eq!(info.frames, framer.sent);
    assert_eq!(
        offline.digest, live.digest,
        "the recording decodes to every sample, including the evicted ones"
    );
    assert_eq!(offline.health.store_evicted, live.health.store_evicted);
    let _ = std::fs::remove_file(path);
}

#[test]
fn clock_epochs_and_analysis_survive_recording_and_replay_with_a_noisy_link() {
    let path = tmp("epochs.mcap");
    let d = Daemon::start_live(opts(Some(path.clone()), false)).unwrap();
    let impair = Impair {
        loss: 0.02,
        corrupt: 0.01,
        reorder: 0.05,
        duplicate: 0.02,
    };
    // Three boots of the flight computer. Each restarts vehicle time and the sequence counter.
    let mut sent = 0;
    for boot in 0..3u64 {
        let f = send(&d, 5000, impair, 30 + boot);
        sent += f.sent;
        wait_for(&d, "boot handled", |h| h.rx_frames == sent && h.dec_queue == 0 && h.ana_queue == 0);
        std::thread::sleep(Duration::from_millis(120));
    }
    let h = d.health();
    assert_eq!(h.clock_epochs, 2, "two reboots, two new epochs");
    assert_eq!(h.ana_dropped, 0);
    let live = d.stop();
    let (offline, _, analysis) = verify(&path, mission()).unwrap();
    assert_eq!(
        offline.health.clock_epochs, 2,
        "the recording carries what is needed to find the epochs again"
    );
    assert_eq!(offline.digest, live.digest);
    assert_eq!(
        offline.analysis_digest, live.analysis_digest,
        "analysis sees the same aligned time axis live and offline"
    );
    // Downstream of the clock tracker, time only moves forward.
    assert!(analysis.transitions.windows(2).all(|w| w[0].t_us <= w[1].t_us));
    for (_, ring) in analysis.series.rings() {
        let (_, chunks) = ring.range(0, u64::MAX);
        let times: Vec<i64> = chunks.iter().flat_map(|c| c.t.iter().copied()).collect();
        assert!(times.windows(2).all(|w| w[0] <= w[1]), "an estimated series went back in time");
    }
    let _ = std::fs::remove_file(path);
}

fn write_recording(name: &str, metadata: &[(&str, &str)]) -> std::path::PathBuf {
    let path = tmp(name);
    let file = std::fs::File::create(&path).unwrap();
    let mut w = mcap::WriteOptions::new().profile("downrange").create(BufWriter::new(file)).unwrap();
    let mut md = BTreeMap::new();
    md.insert("name".to_string(), "demo-rocket".to_string());
    md.insert("toml".to_string(), DEMO_MISSION_TOML.to_string());
    for (k, v) in metadata {
        md.insert(k.to_string(), v.to_string());
    }
    w.write_metadata(&mcap::records::Metadata {
        name: record::MISSION_METADATA.into(),
        metadata: md,
    })
    .unwrap();
    w.finish().unwrap();
    path
}

fn downranged(args: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_downranged")).args(args).output().unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn a_recording_from_a_newer_format_is_refused_with_a_message_that_says_what_to_do() {
    let path = write_recording("newer.mcap", &[("recording_format", "99"), ("downrange_version", "9.0.0")]);
    let e = record::read_file(&path).err().expect("must be refused").to_string();
    assert!(
        e.contains("recording format version 99 is newer") && e.contains("Upgrade Downrange"),
        "{e}"
    );
    for cmd in ["verify", "replay", "export"] {
        let mut args = vec![cmd, path.to_str().unwrap()];
        if cmd == "export" {
            args.extend_from_slice(&["--out", "/nonexistent-downrange-test-dir"]);
        }
        let (ok, stdout, stderr) = downranged(&args);
        assert!(!ok, "{cmd} must fail on a newer recording");
        assert!(stderr.contains("newer") && stdout.is_empty(), "{cmd}: {stderr}");
    }
    let _ = std::fs::remove_file(path);
}

#[test]
fn a_recording_written_before_version_keys_existed_still_reads() {
    let path = write_recording("old.mcap", &[]);
    let f = record::read_file(&path).unwrap();
    assert_eq!(f.info.recording_format, None);
    assert_eq!(f.info.written_by, None);
    assert!(f.info.mission_toml.is_some());
    assert_eq!(f.info.analysis_mismatch(&mission()), None, "nothing recorded, so nothing to compare");
    let _ = std::fs::remove_file(path);
}

#[test]
fn a_recording_made_with_different_analysis_models_says_so_on_verify() {
    let path = write_recording(
        "models.mcap",
        &[("recording_format", "1"), ("analysis_models", "rocket-vertical: vertical-kf/9.9")],
    );
    let f = record::read_file(&path).unwrap();
    let why = f.info.analysis_mismatch(&mission()).expect("mismatch is reported");
    assert!(why.contains("vertical-kf/9.9") && why.contains("will differ"), "{why}");
    let (ok, stdout, _) = downranged(&["verify", path.to_str().unwrap()]);
    assert!(ok);
    let j: serde_json::Value = serde_json::from_str(stdout.lines().next().unwrap()).unwrap();
    assert!(j["analysis_models_differ"].as_str().is_some_and(|s| s.contains("9.9")), "{stdout}");
    let _ = std::fs::remove_file(path);

    // A recording made by this build records its own models and matches.
    let path = tmp("same-models.mcap");
    let d = Daemon::start_live(opts(Some(path.clone()), false)).unwrap();
    let framer = send(&d, 200, Impair::default(), 1);
    wait_for(&d, "recorded", |h| h.rec_frames == framer.sent);
    d.stop();
    let f = record::read_file(&path).unwrap();
    assert_eq!(f.info.recording_format, Some(downrange_core::version::RECORDING_FORMAT));
    assert_eq!(f.info.written_by.as_deref(), Some(downrange_core::version::APP));
    assert!(f.info.analysis_models.as_deref().is_some_and(|m| m.starts_with("rocket-vertical: ")));
    assert_eq!(f.info.analysis_mismatch(&mission()), None);
    let _ = std::fs::remove_file(path);
}

#[test]
fn a_mission_file_from_a_newer_schema_is_refused_and_a_missing_key_is_a_warning() {
    let newer = DEMO_MISSION_TOML.replace("downrange_schema = 2", "downrange_schema = 3");
    assert_ne!(newer, DEMO_MISSION_TOML);
    let e = Mission::from_toml(&newer).unwrap_err().to_string();
    assert!(
        e.contains("mission schema") && e.contains("version 3 is newer") && e.contains("Upgrade Downrange"),
        "{e}"
    );

    let dir = tmp("mission-newer.toml");
    std::fs::write(&dir, &newer).unwrap();
    let (ok, _, stderr) = downranged(&["run", "--mission", dir.to_str().unwrap(), "--duration", "0.1"]);
    assert!(!ok && stderr.contains("newer"), "{stderr}");
    let _ = std::fs::remove_file(dir);

    let missing = DEMO_MISSION_TOML.replace("downrange_schema = 2", "");
    let m = Mission::from_toml(&missing).unwrap();
    assert!(m.warnings.iter().any(|w| w.contains("downrange_schema")), "{:?}", m.warnings);
    assert!(mission().warnings.is_empty(), "the demo mission is clean: {:?}", mission().warnings);
}

#[test]
fn every_binary_reports_its_version() {
    let (ok, stdout, _) = downranged(&["--version"]);
    assert!(ok);
    assert_eq!(stdout.trim(), downrange_core::version::banner("downranged"));
    assert!(stdout.contains(env!("CARGO_PKG_VERSION")));
}
