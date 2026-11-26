//! How does the monitor's false-event rate change with sensor rate?
//! Clean flights only. Prints flights with at least one event, per rate.
//!
//!   cargo run --release -p downrange-flight --example rate_sweep -- [flights]
use downrange_flight::pipeline::{run, Scenario};
use downrange_flight::sim::Sensors;

fn main() {
    let n: u64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(300);
    println!("| accel Hz | baro Hz | clean flights | flights with an event | rate |");
    println!("|---|---|---|---|---|");
    for (a, b) in [(100, 50), (200, 100), (500, 500), (1000, 1000)] {
        let mut with_event = 0;
        for seed in 0..n {
            let mut sc = Scenario::nominal(seed);
            sc.sensors = Sensors {
                accel_hz: a,
                baro_hz: b,
                ..sc.sensors
            };
            let log = run(&sc);
            if !log.events.is_empty() {
                with_event += 1;
            }
        }
        println!("| {a} | {b} | {n} | {with_event} | {:.1}% |", with_event as f64 * 100.0 / n as f64);
    }
}
