//! The UI's data path against a real daemon, without opening a window.

use std::net::UdpSocket;
use std::sync::Arc;
use std::time::{Duration, Instant};

use downrange_core::schema::Mission;
use downrange_gen::{DemoRocket, Framer, Impair, DEMO_MISSION_TOML};
use downrange_ui::link::{Conn, Link};
use downranged::{Daemon, Options};

fn daemon(tcp: &str) -> Daemon {
    let mut o = Options::new(Arc::new(Mission::from_toml(DEMO_MISSION_TOML).unwrap()));
    o.udp = "127.0.0.1:0".into();
    o.tcp = Some(tcp.into());
    Daemon::start_live(o).unwrap()
}

fn send(d: &Daemon, n: usize, rocket: &mut DemoRocket, framer: &mut Framer) {
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    sock.connect(d.udp_addr.unwrap()).unwrap();
    for i in 0..n {
        framer.push(&rocket.next_packet(), |b| {
            sock.send(b).unwrap();
        });
        if i % 64 == 0 {
            std::thread::sleep(Duration::from_micros(200));
        }
    }
}

fn until(what: &str, f: impl Fn() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(10), "timed out: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn ui_model_mirrors_the_daemon_and_survives_a_daemon_restart() {
    let d = daemon("127.0.0.1:0");
    let addr = d.tcp_addr.unwrap().to_string();
    let link = Link::spawn(addr.clone(), 1 << 16, || {});
    let (mut rocket, mut framer) = (DemoRocket::new(4, None), Framer::new(Impair::default(), 4));
    send(&d, 5000, &mut rocket, &mut framer);
    until("ui has every sample", || {
        link.model.lock().unwrap().health.samples > 0 && {
            let m = link.model.lock().unwrap();
            m.rings.iter().map(|r| r.head()).sum::<u64>() == d.health().samples && d.health().decoded_frames == framer.sent
        }
    });
    {
        let m = link.model.lock().unwrap();
        let store = d.store.lock().unwrap();
        assert_eq!(m.conn, Conn::Connected);
        assert_eq!(m.skipped, 0);
        for (id, ring) in store.rings() {
            let ui = &m.rings[id.0 as usize];
            assert_eq!(ui.head(), ring.head());
            for i in ring.first()..ring.head() {
                assert_eq!(ui.get(i), ring.get(i));
            }
        }
    }
    // Daemon goes away. The UI must say so and keep the last values.
    let samples_before: u64 = link.model.lock().unwrap().rings.iter().map(|r| r.head()).sum();
    d.stop();
    until("ui reports the loss", || matches!(link.model.lock().unwrap().conn, Conn::Lost(_)));
    assert_eq!(link.model.lock().unwrap().rings.iter().map(|r| r.head()).sum::<u64>(), samples_before);

    // Daemon comes back on the same port. The UI reconnects on its own.
    let d2 = daemon(&addr);
    until("ui reconnects", || {
        let m = link.model.lock().unwrap();
        m.conn == Conn::Connected && m.generation == 2
    });
    send(&d2, 500, &mut rocket, &mut framer);
    until("ui sees new data", || {
        link.model.lock().unwrap().rings.iter().map(|r| r.head()).sum::<u64>() == d2.health().samples && d2.health().samples > 0
    });
    d2.stop();
}

/// A recording destination that fails after a fixed number of bytes.
struct TinyDisk(std::io::Cursor<Vec<u8>>, usize);

impl std::io::Write for TinyDisk {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.0.get_ref().len() + buf.len() > self.1 {
            return Err(std::io::Error::new(std::io::ErrorKind::StorageFull, "no space left on device"));
        }
        self.0.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl std::io::Seek for TinyDisk {
    fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
        self.0.seek(pos)
    }
}

impl downranged::record::Sink for TinyDisk {
    fn sync(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn the_operator_view_shows_analysis_results_and_a_failed_recorder() {
    use downrange_flight::sim::{Fault, FaultKind};
    use downrange_ui::view::{self, Level};

    let mission = Arc::new(Mission::from_toml(DEMO_MISSION_TOML).unwrap());
    let mut o = Options::new(mission.clone());
    o.udp = "127.0.0.1:0".into();
    o.tcp = Some("127.0.0.1:0".into());
    o.sync_ms = 50;
    let recorder = downranged::record::Recorder::to_sink(Box::new(TinyDisk(Default::default(), 150_000)), &mission, None).unwrap();
    let d = Daemon::start_live_with(
        o,
        downranged::Overrides {
            recorder: Some(recorder),
            analyzer: None,
        },
    )
    .unwrap();
    let link = Link::spawn(d.tcp_addr.unwrap().to_string(), 1 << 16, || {});

    // One flight with an accelerometer bias from t = 9 s, stopped mid-descent at t = 40 s.
    let mut rocket = DemoRocket::new(
        1,
        Some(Fault {
            kind: FaultKind::AccelBias(1.0),
            start_s: 9.0,
        }),
    );
    let mut framer = Framer::new(Impair::default(), 1);
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    sock.connect(d.udp_addr.unwrap()).unwrap();
    let mut i = 0;
    loop {
        let p = rocket.next_packet();
        if p.t_us > 40_000_000 {
            break;
        }
        framer.push(&p, |b| {
            sock.send(b).unwrap();
        });
        i += 1;
        if i % 64 == 0 {
            std::thread::sleep(Duration::from_micros(400));
        }
    }
    until("ui has the event and the recorder failure", || {
        let m = link.model.lock().unwrap();
        m.events.len() == 1
            && m.health.rec_state == downrange_core::ipc::REC_FAILED
            && m.health.decoded_frames == framer.sent
            && m.health.ana_queue == 0
            && m.transitions.len() >= 3
    });
    std::thread::sleep(Duration::from_millis(150));
    let m = link.model.lock().unwrap();
    let hello = m.hello.as_ref().unwrap();
    let now = m.health.t_vehicle_us as i64;

    // Recorder: red, explicit, with the loss count.
    let rec = view::recorder(&m.health);
    assert_eq!(rec.level, Level::Bad);
    assert!(
        rec.text.contains("RECORDING FAILED") && rec.text.contains("NOT being saved"),
        "{}",
        rec.text
    );
    // Telemetry and analysis are reported as healthy at the same time: the failure is contained.
    assert_eq!(
        view::analysis(&m.health, hello.analysis.as_ref().map(|a| a.module.as_str())).level,
        Level::Good
    );
    assert_eq!(m.health.decoded_frames, framer.sent);

    // Phase, estimate overlay, event, prediction.
    assert_eq!(view::phase(&m.transitions), Some("descent"));
    let (est, sigma) = view::overlay_for(hello, "baro.alt").expect("baro.alt has an estimate overlay");
    let baro = hello.channels.iter().position(|c| c.name == "baro.alt").unwrap();
    let (measured, estimated) = (m.rings[baro].latest().unwrap(), m.est_rings[est].latest().unwrap());
    assert!(
        (measured.1 - estimated.1).abs() < 15.0,
        "measured {} estimated {}",
        measured.1,
        estimated.1
    );
    assert!(m.est_rings[sigma.unwrap()].latest().unwrap().1 > 0.0);

    let e = &m.events[0];
    assert_eq!(
        view::event_state(e, now).level,
        Level::Bad,
        "the bias persists, so the event is still open"
    );
    let evidence = view::event_evidence(e).join("\n");
    assert!(evidence.contains("anomaly") && evidence.contains("baro.alt, imu.az"));
    assert!(e.candidates.len() >= 4);

    // The last prediction was made in coast. In descent it must be shown as stale history, not as current.
    let p = view::prediction(m.predictions.last(), now);
    assert!(!p.current);
    assert!(p.status.text.contains("STALE"));
    // While it was current it was marked suspect, because the event was already open.
    let last = m.predictions.last().unwrap();
    let then = view::prediction(Some(last), last.t_made_us + 100_000);
    assert!(then.current && then.status.text.starts_with("SUSPECT"));
    drop(m);
    d.stop();
}
