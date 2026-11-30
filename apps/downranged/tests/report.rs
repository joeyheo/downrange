//! The HTML flight report: built from a recording, self-contained, and honest about what it shows.

use downrange_flight::sim::{Fault, FaultKind};
use downrange_gen::{DemoRocket, Framer, Impair};
use downranged::report::{default_plots, gather, render, ReportOptions, DEFAULT_TEMPLATE};
use downranged::Daemon;

mod common;
use common::*;

fn options() -> ReportOptions {
    ReportOptions {
        title: None,
        channels: Vec::new(),
        template: None,
        generated: "test".into(),
        source: "flight <1> & co.mcap".into(),
        as_run: Vec::new(),
    }
}

fn recording(name: &str) -> std::path::PathBuf {
    let path = tmp(name);
    let d = Daemon::start_live(opts(Some(path.clone()), false)).unwrap();
    // About 26 s of flight: launch, an accelerometer fault at T+9 s, apogee.
    let fault = Fault {
        kind: FaultKind::AccelBias(1.0),
        start_s: 9.0,
    };
    let mut rocket = DemoRocket::new(7, Some(fault));
    let mut framer = Framer::new(Impair::default(), 7);
    pump(&d, &mut rocket, &mut framer, 4500, None);
    let sent = framer.sent;
    wait_for(&d, "all frames", |h| h.decoded_frames >= sent && h.rec_frames >= sent);
    d.stop();
    path
}

#[test]
fn report_is_self_contained_and_matches_the_recording() {
    let path = recording("report");
    let data = gather(&path, mission()).unwrap();
    let html = render(&data, &options()).unwrap();

    // Self-contained: no scripts, no links out, nothing fetched.
    for banned in ["<script", "http://", "https://", "<link", "<img", "@import", "url("] {
        let body = html.replace("http://www.w3.org/2000/svg", "");
        assert!(!body.contains(banned), "report contains {banned}");
    }
    assert!(!html.contains("{{"), "a placeholder was left in the report");
    // The file name is escaped, not injected.
    assert!(html.contains("flight &lt;1&gt; &amp; co.mcap"));

    // The numbers are the recording's numbers.
    assert_eq!(data.health.decoded_frames, data.info.frames);
    assert!(html.contains(&format!("{} / {}", data.info.frames, data.health.decoded_frames)));
    assert!(html.contains("0 lost upstream"));
    // The demo mission's g limit trips during boost; the report lists it and marks the plot.
    assert!(data.alarms.seq >= 2);
    assert!(html.contains("imu.g"));
    assert!(html.contains("derived: <code>imu.az / g0</code>"));
    // The injected fault is found and reported as computed, with hypotheses not conclusions.
    assert_eq!(data.analysis.events.len(), 1);
    assert!(html.contains("These are not conclusions"));
    assert!(html.contains("computed, not measured"));
    assert!(html.contains("not a certified record"));
    // One plot per default channel.
    assert_eq!(html.matches("<svg").count(), default_plots(&data.mission).len());

    // Same recording, same report.
    let again = render(&gather(&path, mission()).unwrap(), &options()).unwrap();
    assert_eq!(html, again);
    std::fs::remove_file(&path).ok();
}

#[test]
fn template_and_channel_selection() {
    let path = recording("report-template");
    let data = gather(&path, mission()).unwrap();
    let mut o = options();
    o.title = Some("Flight 12 <draft>".into());
    o.channels = vec!["baro.alt".into(), "imu.g".into()];
    o.template = Some("<html><h1>{{title}}</h1>ACME ROCKETRY{{plots}}{{alarms}}</html>".into());
    let html = render(&data, &o).unwrap();
    assert!(html.starts_with("<html><h1>Flight 12 &lt;draft&gt;</h1>ACME ROCKETRY"));
    assert_eq!(html.matches("<svg").count(), 2);
    // Sections the template leaves out are left out.
    assert!(!html.contains("Vehicle time covered"));

    o.channels = vec!["no.such".into()];
    assert!(render(&data, &o).unwrap_err().contains("no.such"));
    assert!(DEFAULT_TEMPLATE.contains("{{notes}}"));
    std::fs::remove_file(&path).ok();
}
