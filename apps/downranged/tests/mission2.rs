//! Mission schema 2: conversions, derived channels, limits and alarms, through the live daemon,
//! a connected client, a recording and an offline replay.

use std::sync::Arc;
use std::time::{Duration, Instant};

use downrange_core::ipc::Message;
use downrange_core::limits::{ALARM, OK, WARN};
use downrange_core::schema::Mission;
use downrange_core::wire;
use downranged::{replay_alarms, verify, Daemon};

mod common;
use common::*;

const MISSION: &str = r#"
downrange_schema = 2
[mission]
name = "engine-stand"
[[packet]]
id = 1
name = "pt"
  [[packet.field]]
  name = "chamber_counts"
  type = "u16"
  endian = "big"
  [[packet.field]]
  name = "status"
  type = "u8"
  bits = [0, 2]
  states = { "0" = "SAFE", "1" = "ARMED", "2" = "FIRING" }
[[packet]]
id = 2
name = "tc"
  [[packet.field]]
  name = "nozzle"
  type = "i16"
  scale = 0.1
  unit = "degC"
  limit = { warn_high = 600.0, alarm_high = 800.0, persist = 2, hysteresis = 20.0 }
[[derived]]
name = "pt.chamber"
expr = "pt.chamber_counts * 250 - 100000"
unit = "Pa"
[[derived]]
name = "eng.thrust"
expr = "max(pt.chamber - 101325, 0) * 0.0005"
unit = "N"
limit = { alarm_high = 2000.0 }
[[derived]]
name = "eng.hot_and_firing"
expr = "if(pt.status == 2 and tc.nozzle > 500, 1, 0)"
[[derived]]
name = "tc.nozzle_rate"
expr = "rate(tc.nozzle)"
unit = "degC/s"
[[derived]]
name = "eng.impulse"
expr = "integral(eng.thrust)"
unit = "N*s"
"#;

fn frame(id: u8, seq: u32, t_us: u64, payload: &[u8]) -> Vec<u8> {
    let mut f = Vec::new();
    wire::encode(id, seq, t_us, payload, &mut f);
    f
}

#[test]
fn derived_channels_and_alarms_live_to_a_client_and_identical_in_replay() {
    let m = Arc::new(Mission::from_toml(MISSION).unwrap());
    assert!(m.warnings.is_empty(), "{:?}", m.warnings);
    let path = tmp("mission2.mcap");
    let d = Daemon::start_live(opts_for(m.clone(), Some(path.clone()), true)).unwrap();
    let (mut client, hello) = Client::connect(&d);
    wait_for(&d, "client registered", |h| h.clients == 1);

    // The client learns kinds, expressions, state names and limits from HELLO alone.
    let info = |n: &str| hello.channels.iter().find(|c| c.name == n).unwrap().clone();
    assert_eq!(info("eng.thrust").kind, "derived");
    assert_eq!(info("eng.thrust").limit.unwrap().alarm_high, Some(2000.0));
    assert_eq!(info("pt.status").state_name(2.0), Some("FIRING"));
    assert_eq!(info("tc.nozzle").kind, "measured");

    let sock = socket_to(&d);
    let mut seq = 0u32;
    let mut send = |id: u8, t_ms: u64, payload: &[u8]| {
        sock.send(&frame(id, seq, t_ms * 1000, payload)).unwrap();
        seq += 1;
        std::thread::sleep(Duration::from_millis(1));
    };
    // A pressure sample before any temperature: the derived channels that only need pressure appear,
    // the one that also needs temperature does not, because one of its inputs has never been seen.
    send(1, 0, &[0x03, 0xE8, 0b0000_0010]); // 1000 counts -> 150,000 Pa; status FIRING
                                            // Temperature climbs: 550 (ok), 650, 650 (warn after 2), 850, 850 (alarm after 2), then falls.
    for (k, t10) in [5500i16, 6500, 6500, 8500, 8500, 7900, 7700, 7700, 5700, 5700].iter().enumerate() {
        send(2, 10 + k as u64 * 10, &t10.to_le_bytes());
    }
    // Pressure rises until thrust passes 2000 N: needs 4,101,325 Pa -> 16,806 counts.
    send(1, 200, &[0x41, 0xA6, 0b0000_0010]); // 16,806 counts
    send(1, 210, &[0x03, 0xE8, 0b0000_0000]); // back down, status SAFE
    let total = seq as u64;
    let h = wait_for(&d, "all frames decoded", |h| h.decoded_frames == total && h.alarm_changes == 6);

    // Values in the store.
    let ch = |n: &str| m.channel_by_name(n).unwrap();
    let series = |n: &str| {
        let s = d.store.lock().unwrap();
        let ring = s.ring(ch(n));
        let (_, chunks) = ring.range(ring.first(), ring.head());
        chunks
            .iter()
            .flat_map(|c| c.t.iter().copied().zip(c.v.iter().copied()))
            .collect::<Vec<(i64, f64)>>()
    };
    assert_eq!(series("pt.chamber"), vec![(0, 150_000.0), (200_000, 4_101_500.0), (210_000, 150_000.0)]);
    let thrust = series("eng.thrust");
    assert!(
        (thrust[0].1 - 24.3375).abs() < 1e-9 && (thrust[1].1 - 2000.0875).abs() < 1e-9,
        "{thrust:?}"
    );
    // hot_and_firing is computed on every temperature sample and every pressure sample once both exist.
    let hot = series("eng.hot_and_firing");
    assert_eq!(hot.len(), 10 + 2, "not computed for the first pressure frame: {hot:?}");
    assert_eq!(hot[0], (10_000, 1.0));
    assert_eq!(hot.last().unwrap(), &(210_000, 0.0), "status went SAFE");
    // Functions with memory: the rate of ten temperature samples, the impulse of three thrust samples.
    let rate = series("tc.nozzle_rate");
    assert_eq!(rate.len(), 10);
    assert!(rate[0].1.is_nan(), "no rate from the first sample");
    let temps = series("tc.nozzle");
    for k in 1..10 {
        let want = (temps[k].1 - temps[k - 1].1) / ((temps[k].0 - temps[k - 1].0) as f64 * 1e-6);
        assert!((rate[k].1 - want).abs() < 1e-6 * want.abs().max(1.0), "{k}: {} vs {want}", rate[k].1);
    }
    let impulse = series("eng.impulse");
    assert_eq!((impulse.len(), impulse[0].1), (3, 0.0));
    let step = 0.5 * (thrust[0].1 + thrust[1].1) * ((thrust[1].0 - thrust[0].0) as f64 * 1e-6);
    assert!((impulse[1].1 - step).abs() < 1e-9, "{impulse:?}");
    assert_eq!(h.samples, 3 * 2 + 10 + 3 + 3 + 12 + 10 + 3);

    // Alarm changes, in order: nozzle warn, nozzle alarm, nozzle warn (780 clears 800 by 20),
    // nozzle ok (570 clears 600 by 20, twice), thrust alarm, thrust ok.
    let log: Vec<(String, u8, u8, i64)> = {
        let book = d.stats.alarms.lock().unwrap();
        book.log
            .iter()
            .map(|r| (m.channels[r.channel as usize].name.clone(), r.from, r.to, r.t_us))
            .collect()
    };
    assert_eq!(
        log,
        vec![
            ("tc.nozzle".to_string(), OK, WARN, 30_000),
            ("tc.nozzle".to_string(), WARN, ALARM, 50_000),
            ("tc.nozzle".to_string(), ALARM, WARN, 80_000),
            ("tc.nozzle".to_string(), WARN, OK, 100_000),
            ("eng.thrust".to_string(), OK, ALARM, 200_000),
            ("eng.thrust".to_string(), ALARM, OK, 210_000),
        ]
    );
    assert_eq!((h.alarms_warn, h.alarms_alarm), (0, 0));

    // The client was told about every change, and its last active list is empty.
    let (mut seen, mut active) = (Vec::new(), None);
    let t = Instant::now();
    while seen.len() < 6 {
        assert!(t.elapsed() < Duration::from_secs(10), "client saw only {} alarm changes", seen.len());
        if let Message::Alarms(u) = client.next() {
            seen.extend(u.changes.iter().map(|r| r.seq));
            active = Some(u.active);
        }
    }
    assert_eq!(seen, vec![1, 2, 3, 4, 5, 6]);
    assert_eq!(active.unwrap(), vec![]);

    // A client that connects later is given the whole history at once.
    let (mut late, _) = Client::connect(&d);
    let t = Instant::now();
    let history = loop {
        assert!(t.elapsed() < Duration::from_secs(10));
        if let Message::Alarms(u) = late.next() {
            break u;
        }
    };
    assert_eq!(history.changes.len(), 6);

    // Replay gives the same samples and the same alarms.
    let live = d.stop();
    let (offline, _, _) = verify(&path, m.clone()).unwrap();
    assert_eq!(offline.digest, live.digest, "derived samples are part of the digest");
    assert_eq!(offline.health.alarm_changes, 6);
    let book = replay_alarms(&path, m.clone()).unwrap();
    assert_eq!(book.log.iter().map(|r| (r.channel, r.from, r.to, r.t_us)).collect::<Vec<_>>().len(), 6);
    assert_eq!(book.digest, live.alarm_digest);
    assert_eq!(offline.alarm_digest, live.alarm_digest);
    let _ = std::fs::remove_file(path);
}

#[test]
fn an_alarm_that_is_still_active_is_reported_with_its_level_and_start() {
    let m = Arc::new(Mission::from_toml(MISSION).unwrap());
    let d = Daemon::start_live(opts_for(m.clone(), None, true)).unwrap();
    let sock = socket_to(&d);
    for (k, t10) in [9000i16, 9000, 9000].iter().enumerate() {
        sock.send(&frame(2, k as u32, k as u64 * 10_000, &t10.to_le_bytes())).unwrap();
    }
    let h = wait_for(&d, "alarm raised", |h| h.alarms_alarm == 1);
    assert_eq!((h.alarms_warn, h.alarm_changes), (0, 1), "straight from ok to alarm is one change");
    let (mut client, _) = Client::connect(&d);
    let t = Instant::now();
    let u = loop {
        assert!(t.elapsed() < Duration::from_secs(10));
        if let Message::Alarms(u) = client.next() {
            break u;
        }
    };
    assert_eq!(u.active.len(), 1);
    let a = &u.active[0];
    assert_eq!(
        (m.channels[a.channel as usize].name.as_str(), a.level, a.since_t_us),
        ("tc.nozzle", ALARM, 10_000)
    );
    d.stop();
}

#[test]
fn limits_changed_while_running_are_used_by_the_decoder_and_told_to_new_clients() {
    use downrange_core::limits::LimitSpec;
    let m = Arc::new(Mission::from_toml(MISSION).unwrap());
    let d = Daemon::start_live(opts_for(m.clone(), None, true)).unwrap();
    let sock = socket_to(&d);
    let nozzle = m.channels.iter().position(|c| c.name == "tc.nozzle").unwrap();
    let mut seq = 0u32;
    let mut send = |t10: i16| {
        sock.send(&frame(2, seq, seq as u64 * 10_000, &t10.to_le_bytes())).unwrap();
        seq += 1;
    };
    // 300 degC is inside the mission file's limits.
    send(3000);
    send(3000);
    wait_for(&d, "frames decoded", |h| h.decoded_frames == 2);
    assert_eq!(d.stats.health(Instant::now(), 0).alarms_warn, 0);
    // A tighter limit arrives the way the limits file watcher delivers it.
    let mut specs = m.limits.clone();
    specs[nozzle] = Some(LimitSpec {
        warn_high: Some(100.0),
        persist: 1,
        ..Default::default()
    });
    *d.stats.limits_new.lock().unwrap() = Some(specs.clone());
    *d.stats.limits_now.lock().unwrap() = Some(specs.clone());
    send(3000);
    let h = wait_for(&d, "warning under the new limit", |h| h.alarms_warn == 1);
    assert_eq!(h.alarms_alarm, 0);
    // Someone connecting now is told the limit in force, not the mission file's.
    let (_client, hello) = Client::connect(&d);
    assert_eq!(hello.channels[nozzle].limit.unwrap().warn_high, Some(100.0));
    // The limit is taken away: the warning clears and the change is in the log.
    specs[nozzle] = None;
    *d.stats.limits_new.lock().unwrap() = Some(specs);
    send(3000);
    let h = wait_for(&d, "warning cleared", |h| h.alarms_warn == 0 && h.alarm_changes == 2);
    assert_eq!(h.alarms_alarm, 0);
    d.stop();
}
