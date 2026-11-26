//! First-run setup, end to end: a CSV becomes a project that the daemon's own parsers accept,
//! the recording holds the file's numbers, and the browser console serves it over real sockets
//! and refuses what it should.

mod common;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use downrange_core::schema::Mission;
use downranged::{import, web};

fn log_csv(rows: usize) -> String {
    let mut text = String::from("# test log\ntime_ms,PT-OX [psi],tc1 (degC),Vbat_V,valve_ox,state,comment\n");
    for i in 0..rows {
        let state = if i < rows / 2 { "IDLE" } else { "FIRE" };
        // One empty cell and one unreadable cell, on purpose.
        let tc = if i == 5 {
            String::new()
        } else if i == 6 {
            "bad".into()
        } else {
            format!("{:.2}", 20.0 + i as f64 * 0.25)
        };
        text.push_str(&format!(
            "{},{:.3},{tc},{:.3},{},{state},note {i}\n",
            i * 20,
            100.0 + i as f64 * 1.5,
            12.0 - i as f64 * 0.001,
            (i >= rows / 2) as u8
        ));
    }
    text
}

fn project_dir(name: &str) -> std::path::PathBuf {
    let dir = common::tmp(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn channel<'a>(data: &'a downranged::report::ReportData, name: &str) -> &'a downrange_core::store::ChannelRing {
    data.store
        .ring(data.mission.channel_by_name(name).unwrap_or_else(|| panic!("no channel {name}")))
}

#[test]
fn a_csv_log_becomes_a_project_whose_recording_holds_the_same_numbers() {
    let rows = 200;
    let a = import::analyze(&log_csv(rows), "burn 3.csv").unwrap();
    assert_eq!(a.proposal.name, "burn-3");
    let dir = project_dir("import-log");
    let w = import::write_project(&a.table, &a.proposal, &[], &dir, "burn 3.csv").unwrap();
    assert_eq!((w.frames, w.rows_without_time, w.cells_unreadable), (rows as u64, 0, 1));
    assert_eq!(w.pages, ["overview", "trends", "channels", "fluids", "power"]);
    assert!(w.feed_command.contains("--time time_ms:ms"), "{}", w.feed_command);

    // The mission file loads with the daemon's parser, and the layout is TOML with those pages.
    let mission = Arc::new(Mission::from_toml(&std::fs::read_to_string(&w.mission).unwrap()).unwrap());
    let names: Vec<&str> = mission.channels.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["tm.pt_ox", "tm.tc1", "tm.vbat", "tm.valve_ox", "tm.state"]);
    assert!(mission.limits.iter().all(|l| l.is_none()), "the importer never switches a limit on");
    let layout = web::layout_json(&std::fs::read_to_string(&w.layout).unwrap()).unwrap();
    assert_eq!(layout["page"].as_array().unwrap().len(), 5);

    // The recording goes through the same decode path as any other and gives back the cells.
    let data = downranged::report::gather(w.recording.as_ref().unwrap(), mission.clone()).unwrap();
    assert_eq!(data.health.decoded_frames, rows as u64);
    assert_eq!((data.health.seq_lost, data.health.crc_errors, data.health.decode_errors), (0, 0, 0));
    let pt = channel(&data, "tm.pt_ox");
    assert_eq!(pt.len(), rows);
    for i in [0u64, 1, 57, 199] {
        let (t, v, _) = pt.get(i).unwrap();
        assert_eq!(t, i as i64 * 20_000, "row {i} time");
        assert!((v - (100.0 + i as f64 * 1.5)).abs() < 1e-3, "row {i}: {v}");
    }
    let tc = channel(&data, "tm.tc1");
    assert!(
        tc.get(5).unwrap().1.is_nan() && tc.get(6).unwrap().1.is_nan(),
        "an empty or unreadable cell is no sample, not a zero"
    );
    assert!((tc.get(7).unwrap().1 - 21.75).abs() < 1e-4);
    let state = channel(&data, "tm.state");
    assert_eq!((state.get(0).unwrap().1, state.get(199).unwrap().1), (0.0, 1.0));
    assert_eq!(mission.channels[4].states, vec![(0, "IDLE".to_string()), (1, "FIRE".into())]);

    // Round trip: export that recording as CSV and import the export. Same channels, same numbers.
    let out = project_dir("import-export");
    let exported = downranged::export_csv(w.recording.as_ref().unwrap(), mission, &out).unwrap();
    let text = std::fs::read_to_string(exported.files.iter().find(|f| f.ends_with("tm.csv")).unwrap()).unwrap();
    let b = import::analyze(&text, "tm.csv").unwrap();
    assert_eq!(b.proposal.time.index, Some(0));
    assert_eq!(b.proposal.time.unit, "s");
    let used: Vec<String> = b.proposal.used().map(|c| format!("{} {}", c.channel(), c.unit)).collect();
    assert_eq!(used, ["tm.pt_ox psi", "tm.tc1 degC", "tm.vbat V", "tm.valve_ox ", "tm.state "]);
    let rx = b.proposal.columns.iter().find(|c| c.header == "t_rx_s").unwrap();
    assert!(!rx.used && rx.reason.contains("another time column"));
    let dir2 = project_dir("import-again");
    let w2 = import::write_project(&b.table, &b.proposal, &["trends".into()], &dir2, "tm.csv").unwrap();
    assert_eq!(w2.pages, ["trends"]);
    let m2 = Arc::new(Mission::from_toml(&std::fs::read_to_string(&w2.mission).unwrap()).unwrap());
    let again = downranged::report::gather(w2.recording.as_ref().unwrap(), m2).unwrap();
    let pt2 = channel(&again, "tm.pt_ox");
    assert_eq!(pt2.len(), rows);
    for i in [0u64, 57, 199] {
        assert_eq!(pt2.get(i).unwrap().0, pt.get(i).unwrap().0);
        assert!((pt2.get(i).unwrap().1 - pt.get(i).unwrap().1).abs() < 1e-3);
    }
}

#[test]
fn a_definition_table_becomes_a_mission_with_its_limits_and_no_recording() {
    let text = "Name,Type,Units,Packet,Scale,Min,Max,States\nchamber_p,uint16,psi,engine,0.1,0,900,\nmode,uint8,,engine,,,,0=SAFE;1=ARMED\nalt,double,m,nav,,,,\nlat,double,deg,nav,,,,\nlon,double,deg,nav,,,,\n";
    let a = import::analyze(text, "fields.csv").unwrap();
    let dir = project_dir("import-def");
    let w = import::write_project(&a.table, &a.proposal, &[], &dir, "fields.csv").unwrap();
    assert!(w.recording.is_none() && w.frames == 0);
    assert!(
        w.pages.contains(&"flight".to_string()) && w.pages.contains(&"alarms".to_string()),
        "{:?}",
        w.pages
    );
    let mission = Mission::from_toml(&std::fs::read_to_string(&w.mission).unwrap()).unwrap();
    let p = mission.channel_by_name("engine.chamber_p").unwrap();
    assert_eq!(mission.limits[p.0 as usize].unwrap().alarm_high, Some(900.0));
    // And text lines pack into frames that this mission decodes.
    let mut feed = downrange_setup::feed::LineFeed::new(
        downrange_setup::feed::Encoder::from_mission(&std::fs::read_to_string(&w.mission).unwrap()).unwrap(),
        downrange_setup::feed::Format::Json,
        None,
    )
    .unwrap();
    let mut frames = Vec::new();
    feed.line(r#"{"chamber_p": 512.3, "mode": "ARMED", "alt": 120.5}"#, 1000, |f| {
        frames.push(f.to_vec())
    });
    assert_eq!(frames.len(), 2);
    let (h, payload) = downrange_core::wire::parse(&frames[0]).unwrap();
    let mut got = Vec::new();
    mission
        .decode(&h, payload, |ch, v| got.push((mission.channels[ch.0 as usize].name.clone(), v)))
        .unwrap();
    assert!((got[0].1 - 512.3).abs() < 0.05);
    assert_eq!(got[1], ("engine.mode".to_string(), 1.0));
    // A file with nothing usable is refused with a reason, and nothing is written.
    let none = import::analyze("note\nhello\nworld\nagain\n", "n.csv").unwrap();
    let dir = project_dir("import-none");
    assert!(import::write_project(&none.table, &none.proposal, &[], &dir, "n.csv")
        .unwrap_err()
        .contains("no column is usable"));
    assert!(!dir.exists());
}

fn http(addr: std::net::SocketAddr, request: &str, body: &[u8]) -> (u16, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    s.write_all(request.as_bytes()).unwrap();
    s.write_all(body).unwrap();
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    let text = String::from_utf8_lossy(&out).into_owned();
    let status = text.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let body = text.split_once("\r\n\r\n").map(|x| x.1.to_string()).unwrap_or_default();
    (status, body)
}

fn get(addr: std::net::SocketAddr, path: &str) -> (u16, String) {
    http(addr, &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n", addr.port()), b"")
}

fn post(addr: std::net::SocketAddr, path: &str, extra: &str, body: &[u8]) -> (u16, String) {
    http(
        addr,
        &format!(
            "POST {path} HTTP/1.1\r\nHost: localhost:{}\r\nContent-Length: {}\r\n{extra}\r\n",
            addr.port(),
            body.len()
        ),
        body,
    )
}

/// Read the stream until `want` events have arrived, or the server closes it.
fn stream(addr: std::net::SocketAddr, generation: u64, want: usize) -> String {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s.write_all(format!("GET /api/stream?gen={generation} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes())
        .unwrap();
    let mut out = Vec::new();
    let mut buf = [0u8; 65536];
    while String::from_utf8_lossy(&out).matches("\n\n").count() < want + 1 {
        match s.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[test]
fn the_browser_console_runs_the_setup_flow_and_refuses_what_it_should() {
    let stop = Arc::new(AtomicBool::new(false));
    let projects = project_dir("web-projects");
    let hub = web::Hub::new(Some(projects.clone()), stop.clone());
    let (addr, handle) = web::start("127.0.0.1:0", hub.clone()).unwrap();

    // It will not bind anything but loopback.
    let refused = web::start("0.0.0.0:0", web::Hub::new(None, stop.clone())).err().unwrap();
    assert!(refused.to_string().contains("only loopback"), "{refused}");

    // The pages, with headers that keep them to themselves.
    let (status, body) = get(addr, "/");
    assert!(status == 200 && body.contains("<title>Downrange</title>") && body.contains("/app.js"));
    assert_eq!(get(addr, "/app.js").0, 200);
    assert_eq!(get(addr, "/app.css").0, 200);
    assert_eq!(get(addr, "/etc/passwd").0, 404);
    assert_eq!(get(addr, "/../Cargo.toml").0, 404);
    let raw = {
        let mut s = TcpStream::connect(addr).unwrap();
        s.write_all(format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n", addr.port()).as_bytes())
            .unwrap();
        let mut t = String::new();
        let _ = s.read_to_string(&mut t);
        t
    };
    assert!(raw.contains("Content-Security-Policy: default-src 'self'") && raw.contains("X-Content-Type-Options: nosniff"));
    // No external address anywhere in what the browser is sent.
    for page in ["/", "/app.js", "/app.css"] {
        let b = get(addr, page).1;
        assert!(
            !b.contains("http://") && !b.contains("https://") && !b.contains("//cdn"),
            "{page} points outside"
        );
    }

    // Nothing to show yet, and the setup flow is on.
    let session: serde_json::Value = serde_json::from_str(&get(addr, "/api/session").1).unwrap();
    assert!(session["session"].is_null() && session["setup"] == true);

    // A page on another site reaching 127.0.0.1 through its own host name is refused.
    let (status, body) = http(addr, "GET /api/session HTTP/1.1\r\nHost: evil.example\r\n\r\n", b"");
    assert!(status == 403 && body.contains("loopback"), "{status} {body}");
    assert_eq!(http(addr, "GET / HTTP/1.1\r\n\r\n", b"").0, 403);
    // A cross-site form post can't carry the header, and one from another origin is refused too.
    let csv = log_csv(120);
    assert_eq!(post(addr, "/api/import/analyze", "", csv.as_bytes()).0, 403);
    assert_eq!(
        post(
            addr,
            "/api/import/analyze",
            "X-Downrange: 1\r\nOrigin: https://evil.example\r\n",
            csv.as_bytes()
        )
        .0,
        403
    );
    // Sizes are bounded before the body is read.
    let (status, _) = http(
        addr,
        "POST /api/import/apply HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Downrange: 1\r\nContent-Length: 99999999999\r\n\r\n",
        b"",
    );
    assert_eq!(status, 413);
    assert_eq!(http(addr, "DELETE /api/session HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n", b"").0, 405);
    assert_eq!(
        http(addr, &format!("GET /{} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n", "a".repeat(40_000)), b"").0,
        431
    );
    // Applying with no file waiting is a clear error, not a crash.
    assert_eq!(post(addr, "/api/import/apply", "X-Downrange: 1\r\n", b"{}").0, 400);

    // The flow: analyse, edit the proposal, apply.
    let (status, body) = post(
        addr,
        "/api/import/analyze",
        "X-Downrange: 1\r\nX-File-Name: burn%203.csv\r\nOrigin: http://localhost:1\r\n",
        csv.as_bytes(),
    );
    assert_eq!(status, 200, "{body}");
    let mut analysed: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(analysed["file"], "burn 3.csv");
    assert_eq!(analysed["proposal"]["name"], "burn-3");
    assert_eq!(analysed["templates"].as_array().unwrap().len(), 7);
    let cols = analysed["proposal"]["columns"].as_array_mut().unwrap();
    let pt = cols.iter_mut().find(|c| c["name"] == "pt_ox").unwrap();
    pt["name"] = "Ox Tank!".into();
    pt["limit"] = pt["suggested_limit"].clone();
    let vbat = cols.iter_mut().find(|c| c["name"] == "vbat").unwrap();
    vbat["used"] = false.into();
    let apply = serde_json::json!({ "proposal": analysed["proposal"], "pages": ["overview", "flight", "alarms"] });
    let (status, body) = post(addr, "/api/import/apply", "X-Downrange: 1\r\n", apply.to_string().as_bytes());
    assert_eq!(status, 200, "{body}");
    let written: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(written["written"]["frames"], 120);
    // "flight" was asked for but nothing fits it, so it is not written.
    assert_eq!(written["written"]["pages"], serde_json::json!(["overview", "alarms"]));
    let dir = std::path::PathBuf::from(written["written"]["dir"].as_str().unwrap());
    assert!(dir.starts_with(&projects) && dir.join("data.mcap").exists());
    let mission = Mission::from_toml(&std::fs::read_to_string(dir.join("mission.toml")).unwrap()).unwrap();
    let ox = mission.channel_by_name("tm.ox_tank").expect("the edited name, made safe");
    assert!(mission.limits[ox.0 as usize].is_some(), "the limit the user ticked is on");
    assert!(mission.channel_by_name("tm.vbat").is_none());

    // The same file again goes to a new folder. Nothing of the user's is overwritten.
    post(
        addr,
        "/api/import/analyze",
        "X-Downrange: 1\r\nX-File-Name: burn%203.csv\r\n",
        csv.as_bytes(),
    );
    let again: serde_json::Value =
        serde_json::from_str(&post(addr, "/api/import/apply", "X-Downrange: 1\r\n", apply.to_string().as_bytes()).1).unwrap();
    assert_ne!(again["written"]["dir"], written["written"]["dir"]);

    // Now there is a session, replaying the file, with the chosen pages.
    let session: serde_json::Value = serde_json::from_str(&get(addr, "/api/session").1).unwrap();
    let generation = session["generation"].as_u64().unwrap();
    assert_eq!(session["session"]["source"], "replay");
    assert_eq!(session["session"]["channels"].as_array().unwrap().len(), 4);
    assert_eq!(session["session"]["layout"]["page"][0]["name"], "Overview");
    assert_eq!(session["project_has_recording"], true);

    // The stream carries samples for the first channel and the health counters.
    let text = stream(addr, generation, 3);
    assert!(text.contains("text/event-stream"));
    let first = text.split("data: ").nth(1).unwrap().split("\n\n").next().unwrap();
    let msg: serde_json::Value = serde_json::from_str(first).unwrap();
    assert!(msg["h"]["rx_frames"].as_u64().is_some());
    let mut seen = 0;
    for part in text.split("data: ").skip(1) {
        if let Ok(m) = serde_json::from_str::<serde_json::Value>(part.split("\n\n").next().unwrap()) {
            seen += m["s"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|c| c[0] == 0)
                .map(|c| c[1].as_array().unwrap().len())
                .sum::<usize>();
        }
    }
    assert!(seen > 0, "no samples for channel 0 in {} bytes", text.len());
    // A tab from before the session changed is told to reload.
    assert!(stream(addr, generation - 1, 1).contains("event: reload"));

    // Replay again bumps the generation; an unknown action is 404.
    assert_eq!(post(addr, "/api/project/replay", "X-Downrange: 1\r\n", b"").0, 200);
    let after: serde_json::Value = serde_json::from_str(&get(addr, "/api/session").1).unwrap();
    assert!(after["generation"].as_u64().unwrap() > generation);
    assert_eq!(post(addr, "/api/project/erase", "X-Downrange: 1\r\n", b"").0, 404);

    hub.shutdown();
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    handle.join().unwrap();
}

#[test]
fn a_console_attached_to_a_running_daemon_shows_it_and_has_no_setup() {
    let stop = Arc::new(AtomicBool::new(false));
    let d = downranged::Daemon::start_live(common::opts(None, false)).unwrap();
    let hub = web::Hub::new(None, stop.clone());
    let mut session = d.session("live");
    session.set_layout(None);
    assert!(session.layout_note.contains("made from the channel list"));
    hub.attach(session);
    let (addr, handle) = web::start("127.0.0.1:0", hub).unwrap();
    let s: serde_json::Value = serde_json::from_str(&get(addr, "/api/session").1).unwrap();
    assert_eq!((s["setup"].as_bool(), s["session"]["source"].as_str()), (Some(false), Some("live")));
    assert!(
        !s["session"]["layout"]["page"].as_array().unwrap().is_empty(),
        "pages are made for a mission with no layout file"
    );
    let (status, body) = post(addr, "/api/import/analyze", "X-Downrange: 1\r\n", b"t,a\n0,1\n1,2\n");
    assert!(status == 409 && body.contains("Setup is off"), "{status} {body}");
    // A layout file that does not parse falls back to made pages and says so.
    let bad = common::tmp("bad-layout.toml");
    std::fs::write(&bad, "this is = not [toml").unwrap();
    let mut session = d.session("live");
    session.set_layout(Some(&bad));
    assert!(session.layout_note.contains("does not parse") && session.layout["page"].is_array());
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    handle.join().unwrap();
    d.stop();
}

#[test]
fn workspaces_know_every_simulator_downrange_gen_has() {
    assert_eq!(downrange_setup::workspace::SIMULATORS, downrange_gen::SCENARIOS);
}
