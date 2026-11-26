//! Analysis plug-ins: a separate program supplies the estimator. It must work live and on
//! replay, and a broken one must not reach telemetry or recording.

use std::sync::Arc;

use downrange_core::schema::Mission;
use downrange_gen::{DemoRocket, Framer, Impair};
use downranged::{plugin, verify, Daemon};

mod common;
use common::*;

fn mission_with(plugin_name: &str) -> Arc<Mission> {
    let demo = include_str!("../../../missions/demo-rocket.toml");
    // Swap the built-in analysis section for a plug-in.
    let start = demo.find("[analysis]").expect("the demo mission has an analysis section");
    let end = demo[start..].find("\n[[").map_or(demo.len(), |i| start + i);
    let toml = format!(
        "{}[analysis]\nmodule = \"external\"\nplugin = \"{plugin_name}\"\ninputs = {{ altitude = \"baro.alt\" }}\nparams = {{ drop_m = 5.0, ceiling_m = 400.0 }}\n{}",
        &demo[..start],
        &demo[end..]
    );
    Arc::new(Mission::from_toml(&toml).unwrap_or_else(|e| panic!("{e}")))
}

fn fly(d: &Daemon, packets: usize) -> u64 {
    let mut rocket = DemoRocket::new(3, None);
    let mut framer = Framer::new(Impair::default(), 3);
    pump(d, &mut rocket, &mut framer, packets, None);
    framer.sent
}

const DEMO: &str = env!("CARGO_BIN_EXE_downrange-plugin-demo");

#[test]
fn a_plugin_estimates_live_and_gives_the_same_results_on_replay() {
    plugin::register("watch-ok", vec![DEMO.to_string()]);
    let m = mission_with("watch-ok");
    let path = tmp("plugin-ok.mcap");
    let d = Daemon::start_live(opts_for(m.clone(), Some(path.clone()), false)).unwrap();
    // 30 s of flight: through apogee near T+15.7 s and above 400 m.
    let sent = fly(&d, 5000);
    let h = wait_for(&d, "analysed", |h| {
        h.decoded_frames == sent && h.dec_queue == 0 && h.ana_queue == 0 && h.rec_frames == sent
    });
    assert_eq!((h.ana_dropped, h.ana_events), (0, 1), "one ceiling event");
    {
        let st = d.analysis.lock().unwrap();
        let info = st.info.as_ref().unwrap();
        assert_eq!(info.module, "external");
        assert!(info.components[0].contains("apogee-watch/0.1"), "{:?}", info.components);
        assert!(
            info.assumptions.iter().any(|a| a.contains("outside Downrange")),
            "the operator is told who computed it"
        );
        assert_eq!(st.series_info[0].name, "ext.peak_alt");
        assert_eq!(st.series_info[0].of.as_deref(), Some("baro.alt"));
        assert_eq!(st.transitions.len(), 1);
        assert_eq!(
            (st.transitions[0].from.as_str(), st.transitions[0].to.as_str()),
            ("ascending", "descending")
        );
        let e = &st.events[0];
        assert_eq!(
            (e.threshold, e.channels.clone(), e.candidates.len()),
            (400.0, vec!["baro.alt".to_string()], 2)
        );
        assert!(e.statistic > 400.0 && e.detector.starts_with("apogee-watch"));
    }
    let live = d.stop();

    // Replay starts the plug-in again and must arrive at the same outputs.
    let (offline, _, state) = verify(&path, m).unwrap();
    assert_eq!(offline.analysis_digest, live.analysis_digest);
    assert_eq!((state.events.len(), state.transitions.len()), (1, 1));
    std::fs::remove_file(&path).ok();
}

#[test]
fn a_mission_naming_a_plugin_nobody_allowed_runs_without_analysis() {
    // Nothing registered under this name: the mission cannot start a program by itself.
    let m = mission_with("never-registered");
    let d = Daemon::start_live(opts_for(m, None, false)).unwrap();
    let sent = fly(&d, 600);
    let h = wait_for(&d, "decoded", |h| h.decoded_frames == sent);
    assert_eq!((h.ana_samples, h.seq_lost), (0, 0));
    assert!(d.analysis.lock().unwrap().info.is_none());
    d.stop();
}

#[test]
fn a_mission_cannot_carry_a_command() {
    let demo = include_str!("../../../missions/demo-rocket.toml");
    for bad in [
        "plugin = \"rm -rf /\"",
        "plugin = \"../../bin/sh\"",
        "plugin = \"\"",
        "command = [\"sh\"]",
    ] {
        let start = demo.find("[analysis]").unwrap();
        let end = demo[start..].find("\n[[").map_or(demo.len(), |i| start + i);
        let toml = format!("{}[analysis]\nmodule = \"external\"\n{bad}\n{}", &demo[..start], &demo[end..]);
        assert!(Mission::from_toml(&toml).is_err(), "{bad}");
    }
    // A plug-in name on a built-in module is a mistake, and said so.
    assert!(Mission::from_toml(&demo.replace("[analysis]", "[analysis]\nplugin = \"x\"")).is_err());
    assert!(plugin::parse_flag("a=python3 x.py --flag").unwrap().1.len() == 3);
    for bad in ["", "a", "=x", "a="] {
        assert!(plugin::parse_flag(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_broken_plugin_is_stopped_and_telemetry_and_recording_carry_on() {
    for (k, how) in ["garbage", "exit", "flood", "hang"].into_iter().enumerate() {
        let name = format!("watch-{how}");
        plugin::register(&name, vec![DEMO.to_string(), "--misbehave".into(), how.into()]);
        let path = tmp(&format!("plugin-{how}.mcap"));
        let d = Daemon::start_live(opts_for(mission_with(&name), Some(path.clone()), false)).unwrap();
        let sent = fly(&d, 3000);
        // Every frame is still received, decoded and recorded.
        let h = wait_for(&d, how, |h| {
            h.decoded_frames == sent && h.rec_frames == sent && h.ana_state == downrange_core::ipc::ANA_FAILED
        });
        assert_eq!((h.seq_lost, h.rec_dropped, h.dec_dropped), (0, 0, 0), "{how}");
        d.stop();
        std::fs::remove_file(&path).ok();
        let _ = k;
    }
    // A program that cannot be started is an error at start, with the name in it.
    plugin::register("watch-missing", vec!["/no/such/program".into()]);
    let err = Daemon::start_live(opts_for(mission_with("watch-missing"), None, false))
        .err()
        .expect("must not start");
    assert!(err.to_string().contains("watch-missing"), "{err}");
    // So is a program that never describes itself (here: one that is not a plug-in at all).
    plugin::register("watch-mute", vec![env!("CARGO_BIN_EXE_downranged").into(), "--version".into()]);
    let err = Daemon::start_live(opts_for(mission_with("watch-mute"), None, false))
        .err()
        .expect("must not start");
    assert!(err.to_string().contains("did not describe itself"), "{err}");
}
