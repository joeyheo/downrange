//! Model-based monitoring on the simulated circulation loop: what is detected, how fast, what
//! is wrongly detected, and what the requirements evaluation says. The numbers this prints are
//! the ones in docs/15-model-based-monitoring.md.
//!
//! The thresholds in systems/demo-loop.system.toml were written down first and then looked at
//! on seed 1 only. Everything here is measured on seeds 100 to 129, which were not looked at
//! before the thresholds were fixed.
//! The simulator and the model share their equations, so this says how the method behaves when
//! the model is right. It says nothing about a real pump.

use std::sync::Arc;

use downrange_core::schema::Mission;
use downrange_core::system::{ErrorKind, SystemDef};
use downrange_core::wire;
use downrange_gen::looprig::{LoopFault, LoopFaultKind, LoopRig, DEMO_LOOP_MISSION_TOML, DEMO_LOOP_SYSTEM_TOML};
use downranged::record::FileInfo;
use downranged::report::{gather_frames, ReportData};
use downranged::require::{evaluate, Outcome};

fn mission(system: &str) -> Arc<Mission> {
    Arc::new(
        Mission::from_toml(DEMO_LOOP_MISSION_TOML)
            .unwrap()
            .with_system(system)
            .unwrap_or_else(|e| panic!("{e}")),
    )
}

fn run_with(system: &str, seed: u64, fault: Option<LoopFault>, seconds: f64) -> ReportData {
    let mut rig = LoopRig::new(seed, fault);
    let mut frames = Vec::new();
    let mut seq = 0u32;
    loop {
        let p = rig.next_packet();
        if p.t_us as f64 * 1e-6 > seconds {
            break;
        }
        let mut f = Vec::new();
        wire::encode(p.packet_id, seq, p.t_us, &p.payload, &mut f);
        seq += 1;
        frames.push((f, p.t_us * 1000));
    }
    gather_frames(mission(system), frames.iter().map(|f| (f.0.as_slice(), f.1)), FileInfo::default()).unwrap()
}

fn run(seed: u64, fault: Option<LoopFault>) -> ReportData {
    run_with(DEMO_LOOP_SYSTEM_TOML, seed, fault, 100.0)
}

/// Detection time of the first event from `check`, in seconds.
fn detected(d: &ReportData, check: &str) -> Option<f64> {
    d.analysis
        .events
        .iter()
        .filter(|e| e.detector == format!("check:{check}"))
        .map(|e| e.t_detect_us as f64 * 1e-6)
        .reduce(f64::min)
}

fn outcome(d: &ReportData, id: &str) -> Outcome {
    evaluate(d).unwrap().results.into_iter().find(|r| r.id == id).unwrap().outcome
}

const START: f64 = 50.0;
const SEEDS: std::ops::Range<u64> = 100..130;

#[test]
fn clean_runs_raise_nothing_and_meet_every_requirement() {
    let mut false_events = 0;
    for seed in SEEDS {
        let d = run(seed, None);
        false_events += d.analysis.events.len();
        if seed == 100 {
            let v = evaluate(&d).unwrap();
            assert!(
                v.results.iter().all(|r| r.outcome == Outcome::Pass),
                "{}",
                downranged::require::summary(&v)
            );
            assert_eq!((v.system_id.as_str(), v.system_revision.as_str()), ("demo-loop", "A"));
            // Every result points at the telemetry it rests on.
            assert!(v
                .results
                .iter()
                .all(|r| r.evidence.samples_used > 0 && r.evidence.window_s[1] > r.evidence.window_s[0]));
        }
    }
    println!("clean: {false_events} events in {} runs of 100 s", SEEDS.count());
    assert_eq!(false_events, 0, "false events on clean runs");
}

#[test]
fn every_injected_fault_is_detected_and_the_delay_is_reported() {
    let cases: [(&str, LoopFaultKind, &str, f64); 6] = [
        ("flow meter bias +1.5 L/min", LoopFaultKind::FlowBias(1.5), "flow-model", 1.0),
        ("flow meter drift +0.05 L/min/s", LoopFaultKind::FlowDrift(0.05), "flow-drift", 15.0),
        ("flow meter frozen", LoopFaultKind::FlowFrozen, "flow-frozen", 1.5),
        ("flow meter missing", LoopFaultKind::FlowMissing, "flow-missing", 1.0),
        ("pressure sensor bias +12 kPa", LoopFaultKind::DpBias(12.0), "dp-model", 1.0),
        ("pump delivers 85% (a real change)", LoopFaultKind::PumpDegrade(0.85), "flow-model", 1.5),
    ];
    for (name, kind, check, limit_s) in cases {
        let (mut delays, mut missed) = (Vec::new(), 0);
        for seed in SEEDS {
            let d = run(seed, Some(LoopFault { kind, start_s: START }));
            match detected(&d, check) {
                Some(t) if t >= START => delays.push(t - START),
                Some(t) => panic!("{name}, seed {seed}: {check} fired at {t:.2} s, before the fault"),
                None => missed += 1,
            }
        }
        delays.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let (median, worst) = (delays[delays.len() / 2], *delays.last().unwrap());
        println!(
            "{name:36} by {check:13} missed {missed}/{}  delay median {median:.2} s, worst {worst:.2} s",
            SEEDS.count()
        );
        assert_eq!(missed, 0, "{name}: missed detections");
        assert!(worst <= limit_s, "{name}: worst delay {worst:.2} s is over {limit_s} s");
    }
}

#[test]
fn isolation_narrows_the_cause_only_as_far_as_the_evidence_goes() {
    let suspects = |d: &ReportData, check: &str| -> Vec<String> {
        let e = d
            .analysis
            .events
            .iter()
            .find(|e| e.detector == format!("check:{check}"))
            .unwrap_or_else(|| panic!("no {check} event"));
        e.candidates.iter().map(|c| c.hypothesis.clone()).collect()
    };
    let has = |list: &[String], what: &str| list.iter().any(|h| h.contains(what));

    // A biased flow meter: the flow model and the pressure model both disagree with it, so it
    // stays a suspect. The speed sensor is cleared, because the current model reads it and is quiet.
    let d = run(
        101,
        Some(LoopFault {
            kind: LoopFaultKind::FlowBias(1.5),
            start_s: START,
        }),
    );
    let s = suspects(&d, "flow-model");
    assert!(has(&s, "measurement flow.q") && has(&s, "component P1"), "{s:?}");
    assert!(!has(&s, "measurement loop.pump_speed"), "{s:?}");
    assert!(d
        .analysis
        .events
        .iter()
        .find(|e| e.detector == "check:flow-model")
        .unwrap()
        .summary
        .contains("Ambiguous"));

    // A pump that really delivers less: flow and pressure still agree with each other, so the
    // flow meter is cleared. What is left is the pump, or the model.
    let d = run(
        101,
        Some(LoopFault {
            kind: LoopFaultKind::PumpDegrade(0.85),
            start_s: START,
        }),
    );
    let s = suspects(&d, "flow-model");
    assert!(!has(&s, "measurement flow.q") && has(&s, "component P1"), "{s:?}");
    assert!(detected(&d, "dp-model").is_none(), "the pressure model has no reason to fire");

    // A biased pressure sensor: only the pressure model fires. Nothing else reads that sensor,
    // so nothing can clear it, and the event says so.
    let d = run(
        101,
        Some(LoopFault {
            kind: LoopFaultKind::DpBias(12.0),
            start_s: START,
        }),
    );
    assert!(detected(&d, "flow-model").is_none());
    let e = d.analysis.events.iter().find(|e| e.detector == "check:dp-model").unwrap();
    assert!(e
        .candidates
        .iter()
        .any(|c| c.hypothesis.contains("measurement loop.dp") && c.check.contains("no other check reads")));
    // The event names the components and carries the numbers.
    assert!(
        e.context.contains("check=dp-model") && e.context.contains("V1") && e.context.contains("PDT1"),
        "{}",
        e.context
    );
    assert!(e.statistic > e.threshold && e.estimator.contains("demo-loop rev A") && e.channels.contains(&"loop.dp".to_string()));
}

#[test]
fn a_wrong_model_looks_like_a_fault_and_is_listed_as_one_possibility() {
    // The pump constant in the definition is 20% high. Nothing is wrong with the rig.
    let wrong = DEMO_LOOP_SYSTEM_TOML.replace("k_q = 0.01 ", "k_q = 0.012 ");
    assert_ne!(wrong, DEMO_LOOP_SYSTEM_TOML);
    let d = run_with(&wrong, 102, None, 60.0);
    let e = d
        .analysis
        .events
        .iter()
        .find(|e| e.detector == "check:flow-model")
        .expect("the mismatch is seen");
    assert!(e.candidates.iter().any(|c| c.hypothesis.contains("model or its parameters were wrong")));
}

#[test]
fn requirements_separate_fail_from_not_enough_data() {
    // Flow meter stops at 50 s. Coverage fails. The model requirement passes on what was evaluated before.
    let d = run(
        103,
        Some(LoopFault {
            kind: LoopFaultKind::FlowMissing,
            start_s: START,
        }),
    );
    assert_eq!(outcome(&d, "REQ-LOOP-003"), Outcome::Fail);
    // Flow meter never sends: the model check never ran, and that is not a pass.
    let d = run(
        103,
        Some(LoopFault {
            kind: LoopFaultKind::FlowMissing,
            start_s: 0.0,
        }),
    );
    assert_eq!(outcome(&d, "REQ-LOOP-005"), Outcome::Inconclusive);
    assert_eq!(outcome(&d, "REQ-LOOP-002"), Outcome::Inconclusive, "no flow samples to judge settling by");
    // The run ends before the pump starts: nothing about running can be judged.
    let d = run_with(DEMO_LOOP_SYSTEM_TOML, 103, None, 8.0);
    assert_eq!(outcome(&d, "REQ-LOOP-002"), Outcome::NotEvaluated, "the trigger never happened");
    assert_eq!(outcome(&d, "REQ-LOOP-006"), Outcome::NotEvaluated, "the mode never applied");
    assert_eq!(outcome(&d, "REQ-LOOP-004"), Outcome::Fail, "never observed running");
    // The run ends during the hold: triggered, not finished.
    let d = run_with(DEMO_LOOP_SYSTEM_TOML, 103, None, 20.0);
    assert_eq!(outcome(&d, "REQ-LOOP-002"), Outcome::Inconclusive);
    // A biased flow meter fails the settling requirement and the model requirement, with evidence.
    let d = run(
        103,
        Some(LoopFault {
            kind: LoopFaultKind::FlowBias(2.0),
            start_s: 12.0,
        }),
    );
    let v = evaluate(&d).unwrap();
    let r = v.results.iter().find(|r| r.id == "REQ-LOOP-002").unwrap();
    assert_eq!(r.outcome, Outcome::Fail);
    assert!(r.evidence.first_violation.is_some() && r.evidence.violations > 0);
    let r = v.results.iter().find(|r| r.id == "REQ-LOOP-005").unwrap();
    assert!(r.outcome == Outcome::Fail && !r.evidence.event_ids.is_empty());
    let json = serde_json::to_string(&v).unwrap();
    assert!(json.contains("\"outcome\":\"FAIL\"") && json.contains("\"outcome\":\"PASS\""));
}

#[test]
fn the_same_frames_give_the_same_events() {
    let fault = Some(LoopFault {
        kind: LoopFaultKind::FlowDrift(0.05),
        start_s: 45.0,
    });
    let (a, b) = (run(104, fault), run(104, fault));
    assert_eq!(a.analysis.digest, b.analysis.digest);
    assert_eq!(a.analysis.events, b.analysis.events);
    assert!(!a.analysis.events.is_empty());
}

#[test]
fn a_broken_system_definition_says_what_is_wrong() {
    // A Windows checkout may have CRLF line ends. The patterns below span lines.
    let base = &DEMO_LOOP_SYSTEM_TOML.replace("\r\n", "\n");
    let m = Mission::from_toml(DEMO_LOOP_MISSION_TOML).unwrap();
    let cases: [(&str, &str, ErrorKind, &str); 12] = [
        (
            "downrange_system = 1",
            "downrange_system = 9",
            ErrorKind::UnsupportedVersion,
            "not a format",
        ),
        ("id = \"FT1\"", "id = \"P1\"", ErrorKind::DuplicateId, "used twice"),
        ("to = \"P1.in\"", "to = \"P9.in\"", ErrorKind::MissingReference, "P9.in"),
        ("to = \"P1.in\"", "to = \"P1.nozzle\"", ErrorKind::MissingReference, "P1.nozzle"),
        ("type = \"pump\"", "type = \"warp_core\"", ErrorKind::Corrupt, "warp_core"),
        (
            "from = \"M1.shaft\"\nto = \"P1.shaft\"",
            "from = \"M1.supply\"\nto = \"P1.shaft\"",
            ErrorKind::InvalidConnection,
            "cannot join",
        ),
        ("from = \"TK1.out\"", "from = \"TK1\"", ErrorKind::InvalidConnection, "joins ports"),
        (
            "channel = \"loop.pump_speed\"\n  unit = \"rpm\"",
            "channel = \"loop.dp\"\n  unit = \"rpm\"",
            ErrorKind::IncompatibleUnits,
            "kPa",
        ),
        (
            "channel = \"flow.q\"\n  unit",
            "channel = \"flow.rate\"\n  unit",
            ErrorKind::UnresolvedChannel,
            "flow.rate",
        ),
        (
            "expected = \"param.r * flow.q ^ 2\"",
            "expected = \"param.r * loop.dp ^ 2\"",
            ErrorKind::InvalidDependency,
            "meant to test",
        ),
        (
            "expected = \"param.r * flow.q ^ 2\"",
            "expected = \"param.nothing * flow.q\"",
            ErrorKind::InvalidDependency,
            "param.nothing",
        ),
        (
            "parent = \"LOOP\"\n  [[component.port]]\n  id = \"out\"",
            "parent = \"P1\"\n  [[component.port]]\n  id = \"out\"",
            ErrorKind::InvalidConnection,
            "not a subsystem",
        ),
    ];
    for (from, to, kind, says) in cases {
        assert!(base.contains(from), "the test's own text is stale: {from}");
        let text = base.replacen(from, to, 1);
        let e = m.clone().with_system(&text).err().unwrap_or_else(|| panic!("accepted: {to}"));
        assert_eq!(e.kind, kind, "{to}: {e}");
        assert!(e.message.contains(says), "{to}: {e}");
    }
    // Not TOML at all, an unknown key, half a file: all refused as unreadable, none panics.
    for bad in ["", "{{{{", "[system]\nid = \"x\"\nwobble = 1", &base[..base.len() / 2]] {
        if let Err(e) = SystemDef::from_toml(bad) {
            assert!(
                matches!(e.kind, ErrorKind::Corrupt | ErrorKind::MissingReference | ErrorKind::InvalidValue),
                "{e}"
            );
        } else {
            assert!(bad.len() > 100, "an empty or malformed file was accepted");
        }
    }
    // The liquid path is a physical loop, and that is accepted.
    let def = SystemDef::from_toml(base).unwrap();
    assert_eq!(
        def.connections
            .iter()
            .filter(|c| c.kind == downrange_core::system::ConnectionKind::Material)
            .count(),
        4
    );
    // What is written out reads back the same.
    assert_eq!(SystemDef::from_toml(&def.to_toml()).unwrap(), def);
}

mod common;

#[test]
fn live_monitoring_is_recorded_with_its_definition_and_replays_to_the_same_events() {
    use common::{drain, opts_for, socket_to, tmp, wait_for};
    let m = mission(DEMO_LOOP_SYSTEM_TOML);
    let path = tmp("loop-live.mcap");
    let d = downranged::Daemon::start_live(opts_for(m.clone(), Some(path.clone()), false)).unwrap();
    let sock = socket_to(&d);
    let mut rig = LoopRig::new(
        105,
        Some(LoopFault {
            kind: LoopFaultKind::FlowBias(1.5),
            start_s: 30.0,
        }),
    );
    let (mut seq, mut sent) = (0u32, 0u64);
    loop {
        let p = rig.next_packet();
        if p.t_us > 45_000_000 {
            break;
        }
        let mut f = Vec::new();
        wire::encode(p.packet_id, seq, p.t_us, &p.payload, &mut f);
        sock.send(&f).unwrap();
        seq += 1;
        sent += 1;
        if sent.is_multiple_of(512) {
            drain(&d);
        }
    }
    let h = wait_for(&d, "analysed", |h| {
        h.decoded_frames == sent && h.dec_queue == 0 && h.ana_queue == 0 && h.rec_frames == sent
    });
    assert_eq!((h.ana_dropped, h.seq_lost), (0, 0));
    assert!(h.ana_events >= 2, "the flow model and the pressure model both see a biased flow meter");
    let live = d.stop();

    // The recording carries the definition it was monitored against. Nothing else is needed to replay it.
    let file = downranged::record::read_file(&path).unwrap();
    assert_eq!(file.info.system_toml.as_deref(), Some(DEMO_LOOP_SYSTEM_TOML));
    let from_file = Arc::new(
        Mission::from_toml(file.info.mission_toml.as_deref().unwrap())
            .unwrap()
            .with_system(file.info.system_toml.as_deref().unwrap())
            .unwrap(),
    );
    let (offline, _, state) = downranged::verify(&path, from_file).unwrap();
    assert_eq!(offline.analysis_digest, live.analysis_digest, "replay reproduces every check output");
    assert!(state.events.iter().any(|e| e.detector == "check:flow-model"));
    std::fs::remove_file(&path).ok();
}
