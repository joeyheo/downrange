//! The competition templates end to end: each one's simulator, framed as the generator sends
//! it, through the daemon's decoder with the template's own mission file. Every frame decodes,
//! and the derived channels say what the simulator knows to be true.

use std::sync::Arc;

use downrange_core::schema::Mission;
use downrange_core::store::ChannelStore;
use downrange_gen::{Framer, Scenario};
use downranged::{DecodeCore, Stats};

/// Runs a template's simulator for `seconds` of vehicle time and returns the decoder's store.
fn run(id: &str, seconds: f64) -> (Arc<Mission>, ChannelStore, Stats) {
    let t = downrange_setup::workspace::TEMPLATES.iter().find(|t| t.id == id).unwrap();
    let text = t.files.iter().find(|f| f.0 == "mission.toml").unwrap().1;
    let mission = Arc::new(Mission::from_toml(text).unwrap());
    let mut core = DecodeCore::new(mission.clone());
    let mut store = ChannelStore::with_capacities(&mission.capacities);
    let stats = Stats::default();
    let mut sim = Scenario::new(id, 1).unwrap();
    let mut framer = Framer::new(Default::default(), 1);
    loop {
        let p = sim.next_packet();
        if p.t_us as f64 > seconds * 1e6 {
            break;
        }
        framer.push(&p, |d| {
            core.handle(d, p.t_us * 1000, &mut store, &stats);
        });
    }
    (mission, store, stats)
}

fn latest(m: &Mission, s: &ChannelStore, name: &str) -> f64 {
    s.ring(m.channel_by_name(name).unwrap_or_else(|| panic!("no channel {name}")))
        .latest()
        .unwrap_or_else(|| panic!("{name} has no data"))
        .1
}

fn clean(stats: &Stats) {
    use std::sync::atomic::Ordering::Relaxed;
    assert_eq!(stats.decode_errors.load(Relaxed), 0);
    assert_eq!(stats.wire_errors.load(Relaxed), 0);
    assert_eq!(stats.crc_errors.load(Relaxed), 0);
    assert!(stats.decoded_frames.load(Relaxed) > 100);
}

#[test]
fn every_competition_template_decodes_with_its_own_mission() {
    for id in ["fsae", "fsae-ev", "baja", "solar", "cansat"] {
        let (_, _, stats) = run(id, 400.0);
        clean(&stats);
    }
}

#[test]
fn cansat_ground_counts_match_what_the_cansat_sent() {
    // The first flight and a little: the simulator loses about 3% of packets in the air.
    let (m, s, stats) = run("cansat", 300.0);
    clean(&stats);
    let count = latest(&m, &s, "tm.packet_count");
    let received = latest(&m, &s, "gs.received");
    let lost = latest(&m, &s, "gs.lost");
    assert_eq!(received + lost, count, "received {received} + lost {lost} = sent {count}");
    assert!(lost > 0.0 && lost < 15.0, "lost {lost}");
    assert_eq!(latest(&m, &s, "tm.state"), 6.0, "landed");
}

#[test]
fn the_electric_car_s_energy_meter_and_pedal_check_read_sensibly() {
    let (m, s, stats) = run("fsae-ev", 300.0);
    clean(&stats);
    let kwh = latest(&m, &s, "inverter.energy");
    assert!(kwh > 0.3 && kwh < 4.0, "energy after five minutes {kwh} kWh");
    // The pedal sensors agree within the simulator's noise, far inside the rules' 10 points.
    let ring = s.ring(m.channel_by_name("car.apps_disagree").unwrap());
    let (_, chunks) = ring.range(0, u64::MAX);
    let worst = chunks.iter().flat_map(|c| c.v.iter().copied()).fold(0.0f64, f64::max);
    assert!(worst < 5.0, "worst pedal disagreement {worst}");
}

#[test]
fn a_whole_session_of_each_template_stays_inside_its_limits() {
    // A simulated run that sets off its own alarms teaches people to ignore them. CanSat's lost
    // count is the exception that's meant to grow: one flight is checked, not a session.
    for (id, seconds) in [
        ("fsae", 599.0),
        ("fsae-ev", 899.0),
        ("baja", 1799.0),
        ("solar", 43_199.0),
        ("cansat", 359.0),
    ] {
        let (m, _, stats) = run(id, seconds);
        clean(&stats);
        let book = stats.alarms.lock().unwrap();
        let tripped: std::collections::BTreeSet<&str> = book.log.iter().map(|r| m.channels[r.channel as usize].name.as_str()).collect();
        let first: Vec<(i64, f64, u8)> = book.log.iter().take(4).map(|r| (r.t_us / 1_000_000, r.value, r.to)).collect();
        assert!(tripped.is_empty(), "{id}: {tripped:?}, first changes (s, value, level) {first:?}");
    }
}
