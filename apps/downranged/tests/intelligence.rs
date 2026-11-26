//! The live analysis pipeline, end to end: telemetry in over UDP, estimates,
//! predictions and monitor events out over the client stream, and the same
//! results again from the recording.

mod common;
use common::*;

use std::time::{Duration, Instant};

use downrange_core::analysis::{AnalysisInfo, EventRec, PredictionRec, SeriesInfo, SeriesRole, TransitionRec, Validity};
use downrange_core::ipc::{Hello, Message, ANA_FAILED, ANA_ON};
use downrange_flight::sim::{Fault, FaultKind};
use downrange_gen::{DemoRocket, Framer, Impair};
use downranged::analysis::{Analyzer, Out, Tap};
use downranged::{verify, Daemon, Overrides};

/// Everything a client collected from the stream.
#[derive(Default)]
struct Seen {
    est: Vec<Vec<(i64, f64)>>,
    measured: Vec<Vec<(i64, f64)>>,
    predictions: Vec<PredictionRec>,
    events: Vec<EventRec>,
    transitions: Vec<TransitionRec>,
}

fn collect(client: &mut Client, hello: &Hello, done: impl Fn(&Seen) -> bool) -> Seen {
    let mut seen = Seen {
        est: vec![vec![]; hello.estimated.len()],
        measured: vec![vec![]; hello.channels.len()],
        ..Default::default()
    };
    let t = Instant::now();
    while !done(&seen) {
        assert!(
            t.elapsed() < Duration::from_secs(20),
            "client timed out: {} predictions, {} events, {} transitions",
            seen.predictions.len(),
            seen.events.len(),
            seen.transitions.len()
        );
        match client.next() {
            Message::Estimated { blocks } => {
                for b in blocks {
                    seen.est[b.channel as usize].extend(b.t_us.iter().copied().zip(b.values.iter().copied()));
                }
            }
            Message::Data { blocks, .. } => {
                for b in blocks {
                    seen.measured[b.channel as usize].extend(b.t_us.iter().copied().zip(b.values.iter().copied()));
                }
            }
            Message::Analysis(u) => {
                seen.predictions.extend(u.predictions);
                for e in u.events {
                    match seen.events.iter_mut().find(|x| x.id == e.id) {
                        Some(slot) => *slot = e,
                        None => seen.events.push(e),
                    }
                }
                seen.transitions.extend(u.transitions);
            }
            Message::Alarms(_) => {}
            Message::Hello(_) => panic!("second hello"),
        }
    }
    seen
}

/// One whole simulated flight (pad, boost, coast, descent, landing, re-arm), about 83 s of vehicle time.
fn fly(d: &Daemon, seed: u64, fault: Option<Fault>, impair: Impair) -> Framer {
    let mut rocket = DemoRocket::new(seed, fault);
    let mut framer = Framer::new(impair, seed);
    let sock = socket_to(d);
    let mut i = 0u64;
    loop {
        let p = rocket.next_packet();
        if rocket.flights_started > 1 {
            break;
        }
        framer.push(&p, |b| {
            sock.send(b).unwrap();
        });
        i += 1;
        if i.is_multiple_of(64) {
            std::thread::sleep(Duration::from_micros(400));
        }
        // A whole flight is about 14,000 frames and the daemon's queues hold 8,192. Sent in one
        // burst, a busy CI runner can overflow the analysis or recorder queue, and then replay
        // rightly differs from the live run. Seen once on Linux CI as a digest mismatch.
        if i.is_multiple_of(1024) {
            drain(d);
        }
    }
    framer
}

fn landed(s: &Seen) -> bool {
    s.transitions.iter().any(|t| t.to == "landed")
}

const BIAS: Fault = Fault {
    kind: FaultKind::AccelBias(1.0),
    start_s: 9.0,
};

#[test]
fn injected_accelerometer_bias_is_estimated_predicted_detected_live_and_again_on_replay() {
    let path = tmp("bias.mcap");
    let d = Daemon::start_live(opts(Some(path.clone()), true)).unwrap();
    let (mut client, hello) = Client::connect(&d);

    // The stream describes its analysis module before any data flows.
    let info = hello.analysis.clone().expect("the demo mission configures an analysis module");
    assert_eq!(info.module, "rocket-vertical");
    assert!(info.components.iter().any(|c| c.starts_with("vertical-kf/")) && info.assumptions.len() >= 3);
    let series = |name: &str| {
        hello
            .estimated
            .iter()
            .position(|s| s.name == name)
            .unwrap_or_else(|| panic!("series {name}"))
    };
    let est_alt = &hello.estimated[series("est.alt")];
    assert_eq!(
        (est_alt.role, est_alt.of.as_deref(), est_alt.unit.as_str()),
        (SeriesRole::Estimate, Some("baro.alt"), "m")
    );
    assert_eq!(hello.estimated[series("est.alt_sigma")].role, SeriesRole::Sigma);

    let framer = fly(&d, 1, Some(BIAS), Impair::default());
    let h = wait_for(&d, "the flight to be decoded and analysed", |h| {
        h.decoded_frames == framer.sent && h.ana_queue == 0 && h.dec_queue == 0
    });
    assert_eq!((h.ana_state, h.ana_dropped), (ANA_ON, 0));
    let seen = collect(&mut client, &hello, |s| {
        landed(s) && !s.events.is_empty() && s.events[0].t_last_us > 70_000_000
    });

    // Measured and estimated altitude arrive as separate streams and agree before the fault.
    let baro = hello.channels.iter().position(|c| c.name == "baro.alt").unwrap();
    let est = &seen.est[series("est.alt")];
    let at = |v: &[(i64, f64)], t_us: i64| v.iter().find(|s| s.0 >= t_us).unwrap().1;
    assert!(seen.measured[baro].len() > 3000 && est.len() > 6000);
    for t in [6_000_000, 7_500_000, 8_900_000] {
        assert!(
            (at(est, t) - at(&seen.measured[baro], t)).abs() < 3.0,
            "estimate and barometer disagree at t={t} before any fault"
        );
    }
    let sigma = at(&seen.est[series("est.alt_sigma")], 8_000_000);
    assert!(sigma > 0.01 && sigma < 2.0, "altitude sigma {sigma}");

    // Phases, in order, each with the evidence that triggered it.
    let phases: Vec<&str> = seen.transitions.iter().map(|t| t.to.as_str()).collect();
    assert_eq!(&phases[..4], ["boost", "coast", "descent", "landed"]);
    assert!(seen.transitions.iter().all(|t| !t.evidence.is_empty()));

    // Exactly one monitor event: after the fault, within 3 s, claiming an anomaly and nothing more.
    assert_eq!(seen.events.len(), 1, "one persistent condition, one event");
    let e = &seen.events[0];
    assert_eq!(e.claim, "anomaly");
    assert!(
        e.t_onset_us >= 9_000_000 && e.t_detect_us < 12_000_000,
        "onset {} detect {}",
        e.t_onset_us,
        e.t_detect_us
    );
    assert!(e.statistic > e.threshold && e.samples >= 5 && e.refires > 0);
    assert!(
        e.mean_residual < 0.0,
        "a positive accelerometer bias makes the barometer read low against the estimate"
    );
    assert_eq!(e.channels, vec!["baro.alt".to_string(), "imu.az".to_string()]);
    assert!(e.candidates.len() >= 4);
    assert!(e.candidates.iter().any(|c| c.hypothesis.contains("accelerometer")) && e.candidates.iter().any(|c| c.hypothesis.contains("barometer")));
    assert!(e.summary.contains("Cause not isolated"));

    // Predictions: only in coast, each with model, estimator, uncertainty and validity.
    // Valid before the detection, suspect from the detection on.
    assert!(seen.predictions.len() > 60);
    let (burnout, apogee) = (seen.transitions[1].t_us, seen.transitions[2].t_us);
    for p in &seen.predictions {
        assert!(p.t_made_us >= burnout && p.t_made_us <= apogee + 200_000);
        assert_eq!((p.quantity.as_str(), p.unit.as_str()), ("apogee_altitude", "m"));
        assert!(p.sigma > 0.0 && p.value.is_finite() && !p.model.is_empty() && !p.estimator.is_empty() && p.stale_after_us > p.t_made_us);
        // A prediction stamped exactly at the detection time was computed from the accelerometer sample
        // that arrived just before the barometer sample that tripped the detector. Either label is right for it.
        if p.t_made_us != e.t_detect_us {
            let want = if p.t_made_us > e.t_detect_us {
                Validity::Suspect
            } else {
                Validity::Valid
            };
            assert_eq!(p.validity, want, "prediction at {} us", p.t_made_us);
        }
        assert_eq!(p.reason.is_empty(), p.validity == Validity::Valid);
    }
    // Before the fault the prediction is close to where the vehicle actually went.
    let peak = seen.measured[baro].iter().map(|s| s.1).fold(f64::MIN, f64::max);
    let early = seen.predictions.iter().find(|p| p.t_made_us >= 8_500_000).unwrap();
    assert!(
        (early.value - peak).abs() / peak < 0.03,
        "predicted {} vs peak barometer {}",
        early.value,
        peak
    );

    let live = d.stop();
    assert_eq!(live.health.ana_events, 1);
    // Replay can only match a live run that saw and saved everything. If this fails, the sender
    // outran the daemon and the digest comparison below would fail for that reason alone.
    let h = &live.health;
    assert_eq!((h.dec_dropped, h.rec_dropped, h.ana_dropped), (0, 0, 0), "the live run dropped data");

    // Offline: the recording alone reproduces every analysis output, bit for bit.
    let (offline, _, state) = verify(&path, mission()).unwrap();
    assert_eq!(offline.analysis_digest, live.analysis_digest);
    assert_eq!(state.events.len(), 1);
    assert_eq!(
        (
            state.events[0].t_onset_us,
            state.events[0].t_detect_us,
            state.events[0].statistic.to_bits()
        ),
        (e.t_onset_us, e.t_detect_us, e.statistic.to_bits())
    );
    assert_eq!(state.next_prediction_seq, live.health.ana_predictions);

    // Replay: a client connected to a replay session can investigate the same event.
    let r = Daemon::start_replay(&path, opts(None, true), 0.0).unwrap();
    let (mut rc, rhello) = Client::connect(&r);
    assert_eq!(rhello.source, "replay");
    let again = collect(&mut rc, &rhello, |s| {
        landed(s) && !s.events.is_empty() && s.events[0].t_last_us > 70_000_000
    });
    assert_eq!(again.events.len(), 1);
    assert_eq!(
        (again.events[0].t_onset_us, again.events[0].t_detect_us, again.events[0].samples),
        (e.t_onset_us, e.t_detect_us, e.samples)
    );
    assert_eq!(again.events[0].candidates, e.candidates);
    let t = Instant::now();
    while !r.replay_finished() {
        assert!(t.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(r.stop().analysis_digest, live.analysis_digest);
    let _ = std::fs::remove_file(path);
}

#[test]
fn a_clean_flight_raises_no_event_and_predicts_apogee_within_two_percent() {
    let d = Daemon::start_live(opts(None, true)).unwrap();
    let (mut client, hello) = Client::connect(&d);
    let framer = fly(&d, 5, None, Impair::default());
    wait_for(&d, "analysed", |h| h.decoded_frames == framer.sent && h.ana_queue == 0);
    let seen = collect(&mut client, &hello, landed);
    assert!(
        seen.events.is_empty(),
        "clean flight raised {:?}",
        seen.events.iter().map(|e| &e.summary).collect::<Vec<_>>()
    );
    assert!(seen.predictions.iter().all(|p| p.validity == Validity::Valid));
    let est_alt = hello.estimated.iter().position(|s| s.name == "est.alt").unwrap();
    let peak = seen.est[est_alt].iter().map(|s| s.1).fold(f64::MIN, f64::max);
    let burnout = seen.transitions.iter().find(|t| t.to == "coast").unwrap().t_us;
    let p = seen.predictions.iter().find(|p| p.t_made_us >= burnout + 2_000_000).unwrap();
    assert!(
        (p.value - peak).abs() / peak < 0.02,
        "2 s after burnout: predicted {:.1} m, flew to {:.1} m",
        p.value,
        peak
    );
    // The reported uncertainty shrinks toward apogee.
    assert!(seen.predictions.last().unwrap().sigma < seen.predictions.first().unwrap().sigma / 5.0);
    d.stop();
}

#[test]
fn analysis_survives_packet_loss_without_diverging() {
    // 5% loss, 2% reordering, 1% corruption on the link feeding the estimator.
    let d = Daemon::start_live(opts(None, true)).unwrap();
    let (mut client, hello) = Client::connect(&d);
    let framer = fly(
        &d,
        6,
        None,
        Impair {
            loss: 0.05,
            reorder: 0.02,
            corrupt: 0.01,
            duplicate: 0.0,
        },
    );
    wait_for(&d, "analysed", |h| h.rx_frames == framer.sent && h.dec_queue == 0 && h.ana_queue == 0);
    let seen = collect(&mut client, &hello, landed);
    let est_alt = hello.estimated.iter().position(|s| s.name == "est.alt").unwrap();
    let baro = hello.channels.iter().position(|c| c.name == "baro.alt").unwrap();
    assert!(seen.est.iter().flatten().all(|s| s.1.is_finite()), "an estimate went non-finite");
    assert_eq!(d.health().ana_state, ANA_ON);
    // The estimate still tracks the barometer through the whole flight.
    let peak_est = seen.est[est_alt].iter().map(|s| s.1).fold(f64::MIN, f64::max);
    let peak_baro = seen.measured[baro].iter().map(|s| s.1).fold(f64::MIN, f64::max);
    assert!(
        (peak_est - peak_baro).abs() < 5.0,
        "peak estimate {peak_est} vs peak barometer {peak_baro}"
    );
    // Lost packets alone must not look like a sensor fault.
    assert!(
        seen.events.is_empty(),
        "packet loss raised a monitor event: {:?}",
        seen.events.iter().map(|e| (&e.summary, e.t_detect_us)).collect::<Vec<_>>()
    );
    d.stop();
}

struct Explodes {
    after: u32,
    seen: u32,
}

impl Analyzer for Explodes {
    fn info(&self) -> AnalysisInfo {
        AnalysisInfo {
            module: "explodes".into(),
            components: vec![],
            assumptions: vec![],
        }
    }
    fn series(&self) -> Vec<SeriesInfo> {
        vec![SeriesInfo {
            id: 0,
            name: "x".into(),
            unit: String::new(),
            role: SeriesRole::Estimate,
            of: None,
            producer: "explodes".into(),
        }]
    }
    fn on_sample(&mut self, s: &Tap, out: &mut Out) {
        self.seen += 1;
        out.series.push((0, s.t_us, s.value));
        if self.seen > self.after {
            panic!("deliberate failure inside an analysis module (expected in this test)");
        }
    }
}

#[test]
fn a_crashing_analysis_module_cannot_stop_acquisition_or_recording() {
    let path = tmp("explodes.mcap");
    let over = Overrides {
        recorder: None,
        analyzer: Some(Box::new(Explodes { after: 500, seen: 0 })),
    };
    let d = Daemon::start_live_with(opts(Some(path.clone()), true), over).unwrap();
    let (mut client, _) = Client::connect(&d);
    let framer = send(&d, 8000, Impair::default(), 2);
    let h = wait_for(&d, "all decoded and recorded", |h| {
        h.decoded_frames == framer.sent && h.rec_frames == framer.sent && h.ana_state == ANA_FAILED
    });
    assert_eq!((h.dec_dropped, h.rec_dropped, h.rec_errors), (0, 0, 0));
    assert!(
        h.ana_samples >= 400 && h.ana_samples <= 600,
        "analysis stopped where it failed: {}",
        h.ana_samples
    );
    // Clients are told, and keep getting telemetry.
    let told = (0..100).any(|_| matches!(client.next(), Message::Data { health, .. } if health.ana_state == ANA_FAILED));
    assert!(told);
    // More telemetry after the failure is still decoded and recorded.
    let more = send(&d, 100, Impair::default(), 3);
    let _ = more;
    let s = d.stop();
    assert!(s.health.rec_frames >= framer.sent);
    let _ = std::fs::remove_file(path);
}

struct Slow;

impl Analyzer for Slow {
    fn info(&self) -> AnalysisInfo {
        AnalysisInfo {
            module: "slow".into(),
            components: vec![],
            assumptions: vec![],
        }
    }
    fn series(&self) -> Vec<SeriesInfo> {
        vec![]
    }
    fn on_sample(&mut self, _: &Tap, _: &mut Out) {
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_slow_analysis_module_loses_its_own_input_not_telemetry() {
    let mut o = opts(None, false);
    o.analysis_queue = 256;
    let d = Daemon::start_live_with(
        o,
        Overrides {
            recorder: None,
            analyzer: Some(Box::new(Slow)),
        },
    )
    .unwrap();
    let t = Instant::now();
    // 8,000 packets carry about 7,000 analysis inputs. At 2 ms each the module needs 14 s. Decode must not wait for it.
    let framer = send(&d, 8000, Impair::default(), 4);
    let h = wait_for(&d, "decode to finish", |h| {
        h.decoded_frames + h.dec_dropped == framer.sent && h.dec_queue == 0
    });
    assert!(
        t.elapsed() < Duration::from_secs(5),
        "decode took {:?}; it waited for analysis",
        t.elapsed()
    );
    assert_eq!(h.dec_dropped, 0);
    assert!(
        h.ana_dropped > 1000,
        "the analysis queue should have overflowed, dropped {}",
        h.ana_dropped
    );
    assert_eq!(h.ana_state, ANA_ON);
    d.stop();
}

#[test]
fn analysis_can_be_switched_off_and_unknown_modules_are_refused() {
    let mut o = opts(None, true);
    o.analysis = false;
    let d = Daemon::start_live(o).unwrap();
    let (_, hello) = Client::connect(&d);
    assert!(hello.analysis.is_none() && hello.estimated.is_empty());
    let framer = send(&d, 500, Impair::default(), 1);
    let h = wait_for(&d, "decoded", |h| h.decoded_frames == framer.sent);
    assert_eq!((h.ana_state, h.ana_samples), (0, 0));
    d.stop();

    let toml = downrange_gen::DEMO_MISSION_TOML;
    for (bad, needle) in [
        (
            toml.replace("module = \"rocket-vertical\"", "module = \"warp-drive\""),
            "unknown analysis module",
        ),
        (toml.replace("beta = 880.0", "betta = 880.0"), "betta"),
        (toml.replace("baro = \"baro.alt\"", "barometer = \"baro.alt\""), "analysis.inputs.baro"),
        (toml.replace("beta = 880.0 ", "beta = -1.0 "), "must be positive"),
    ] {
        let m = std::sync::Arc::new(downrange_core::schema::Mission::from_toml(&bad).unwrap());
        let Err(e) = Daemon::start_live(opts_for(m, None, false)) else {
            panic!("should refuse: {needle}")
        };
        assert!(e.to_string().contains(needle), "{e}");
    }
}
