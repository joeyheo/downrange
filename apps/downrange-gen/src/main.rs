use std::net::UdpSocket;
use std::time::{Duration, Instant};

use downrange_flight::sim::{Fault, FaultKind};
use downrange_gen::{DemoRocket, Framer, Impair};

const USAGE: &str = "\
downrange-gen: simulated rocket or satellite telemetry over UDP

  downrange-gen [--scenario rocket|flight|orbit|stand|loop|pass|tvac|balloon|drone|fsae|fsae-ev|baja|solar|cansat] [--loop-fault <kind>[=<value>]@<seconds>] [--to <addr>] [--seed <n>] [--speed <x>] [--seconds <s>]
             [--loss <p>] [--corrupt <p>] [--reorder <p>] [--duplicate <p>]
             [--burst-ms <n>] [--fault <kind>=<value>@<t>] [--print-mission]

--scenario  rocket (default): repeated flights of a small rocket. Mission: missions/demo-rocket.toml
            stand: an engine test stand running a hot-fire sequence every 60 s. Mission: missions/demo-stand.toml
            loop: a pump circulating water round a loop, for model-based monitoring. Mission: missions/demo-loop.toml
            Faults: flow-bias, flow-drift, flow-frozen, flow-missing, dp-bias, pump-degrade
            orbit: a satellite at 500 km, 51.64 degrees. Mission: missions/demo-orbit.toml. Try --speed 60
            flight: a real flight, Prometheus at Spaceport America Cup 2022, from its own flight
              computer's log. Mission: missions/flight-prometheus.toml
            pass: a CubeSat going over a ground station. Mission: missions/demo-pass.toml. Try --speed 10
            tvac: a thermal vacuum test of a small satellite. Mission: missions/demo-tvac.toml. Try --speed 10
            balloon: a high-altitude balloon to 31 km. Mission: missions/demo-balloon.toml. Try --speed 10
            drone: a survey drone mapping a field. Mission: missions/demo-drone.toml
            fsae: a Formula SAE car on track. Mission: missions/demo-fsae.toml
            fsae-ev: a Formula SAE Electric car in endurance. Mission: missions/demo-fsae-ev.toml
            baja: a Baja SAE car in endurance. Mission: missions/demo-baja.toml. Try --speed 4
            solar: a solar car's race day. Mission: missions/demo-solar.toml. Try --speed 60
            cansat: a CanSat competition flight. Mission: missions/demo-cansat.toml
--to        destination, default 127.0.0.1:48620
--speed     1.0 is real time, 0 sends as fast as possible
--seconds   stop after this much vehicle time (default: run until Ctrl-C)
--loss ...  link impairment probabilities per frame, 0..1
--burst-ms  hold frames and release them in bursts of this length
--fault     accel-bias=1.0@11.0, accel-scale=1.05@0, baro-bias=15@11.0 (t in seconds from flight start)
--print-mission  print the matching mission TOML and exit
";

fn main() {
    if let Err(e) = real_main() {
        eprintln!("{e}");
        std::process::exit(2);
    }
}

fn real_main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("{}", downrange_core::version::banner("downrange-gen"));
        return Ok(());
    }
    let get = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();
    let num = |flag: &str, default: f64| {
        get(flag)
            .map(|s| s.parse::<f64>().map_err(|_| format!("bad value for {flag}")))
            .transpose()
            .map(|v| v.unwrap_or(default))
    };
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{USAGE}");
        return Ok(());
    }
    let scenario = get("--scenario").unwrap_or_else(|| "rocket".into());
    if !downrange_gen::SCENARIOS.iter().any(|s| s.0 == scenario) {
        let names: Vec<&str> = downrange_gen::SCENARIOS.iter().map(|s| s.0).collect();
        return Err(format!("unknown scenario '{scenario}'. Use one of: {}", names.join(", ")));
    }
    if args.iter().any(|a| a == "--print-system") {
        print!("{}", downrange_gen::looprig::DEMO_LOOP_SYSTEM_TOML);
        return Ok(());
    }
    if args.iter().any(|a| a == "--print-mission") {
        print!(
            "{}",
            match scenario.as_str() {
                "orbit" => downrange_gen::orbit::DEMO_ORBIT_MISSION_TOML,
                "stand" => downrange_gen::stand::DEMO_STAND_MISSION_TOML,
                "loop" => downrange_gen::looprig::DEMO_LOOP_MISSION_TOML,
                "flight" => downrange_gen::realflight::FLIGHT_MISSION_TOML,
                "pass" => downrange_gen::pass::DEMO_PASS_MISSION_TOML,
                "tvac" => downrange_gen::tvac::DEMO_TVAC_MISSION_TOML,
                "balloon" => downrange_gen::balloon::DEMO_BALLOON_MISSION_TOML,
                "drone" => downrange_gen::drone::DEMO_DRONE_MISSION_TOML,
                other => downrange_gen::Scenario::mission(other).unwrap_or(downrange_gen::DEMO_MISSION_TOML),
            }
        );
        return Ok(());
    }
    let to = get("--to").unwrap_or_else(|| "127.0.0.1:48620".into());
    let seed = num("--seed", 1.0)? as u64;
    let speed = num("--speed", 1.0)?;
    let seconds = get("--seconds")
        .map(|s| s.parse::<f64>().map_err(|_| "bad value for --seconds".to_string()))
        .transpose()?;
    let burst_us = (num("--burst-ms", 0.0)? * 1000.0) as u64;
    let impair = Impair {
        loss: num("--loss", 0.0)?,
        corrupt: num("--corrupt", 0.0)?,
        reorder: num("--reorder", 0.0)?,
        duplicate: num("--duplicate", 0.0)?,
    };
    let fault = match get("--fault") {
        None => None,
        Some(s) => {
            let (kind, at) = s.split_once('@').ok_or("fault must look like accel-bias=1.0@11.0")?;
            let (name, val) = kind.split_once('=').ok_or("fault must look like accel-bias=1.0@11.0")?;
            let val: f64 = val.parse().map_err(|_| "bad fault value")?;
            let kind = match name {
                "accel-bias" => FaultKind::AccelBias(val),
                "accel-scale" => FaultKind::AccelScale(val),
                "baro-bias" => FaultKind::BaroBias(val),
                _ => return Err("unknown fault kind".into()),
            };
            Some(Fault {
                kind,
                start_s: at.parse().map_err(|_| "bad fault time")?,
            })
        }
    };

    let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    sock.connect(&to).map_err(|e| format!("cannot use destination {to}: {e}"))?;
    let mut rocket = DemoRocket::new(seed, fault);
    let mut sat = downrange_gen::orbit::OrbitSat::new(seed);
    let mut stand = downrange_gen::stand::TestStand::new(seed);
    let loop_fault = get("--loop-fault").map(|s| downrange_gen::looprig::LoopFault::parse(&s)).transpose()?;
    let mut rig = downrange_gen::looprig::LoopRig::new(seed, loop_fault);
    // Built only for the scenario that runs: the flight parses its log, the pass its geometry.
    let mut flight = (scenario == "flight").then(downrange_gen::realflight::RealFlight::new);
    let mut pass = downrange_gen::pass::Pass::new(seed);
    let mut tvac = downrange_gen::tvac::Tvac::new(seed);
    let mut balloon = downrange_gen::balloon::Balloon::new(seed);
    let mut drone = downrange_gen::drone::Drone::new(seed);
    // The competition templates' simulators, through the same chooser the browser uses.
    let mut other = downrange_gen::Scenario::mission(&scenario).and_then(|_| downrange_gen::Scenario::new(&scenario, seed));
    let mut framer = Framer::new(impair, seed);
    let start = Instant::now();
    let mut send_errors = 0u64;
    let mut last_report = Instant::now();
    let mut next_release_us = burst_us;
    eprintln!("downrange-gen: scenario {scenario}, sending to {to}, seed {seed}, speed {speed}");
    loop {
        let p = match scenario.as_str() {
            "orbit" => sat.next_packet(),
            "stand" => stand.next_packet(),
            "loop" => rig.next_packet(),
            "flight" => flight.as_mut().map(|f| f.next_packet()).expect("built above"),
            "pass" => pass.next_packet(),
            "tvac" => tvac.next_packet(),
            "balloon" => balloon.next_packet(),
            "drone" => drone.next_packet(),
            _ => match other.as_mut() {
                Some(s) => s.next_packet(),
                None => rocket.next_packet(),
            },
        };
        if seconds.is_some_and(|s| p.t_us as f64 * 1e-6 > s) {
            break;
        }
        // With bursts, frames are released only at multiples of burst_us.
        let release_us = if burst_us > 0 {
            while p.t_us > next_release_us {
                next_release_us += burst_us;
            }
            next_release_us
        } else {
            p.t_us
        };
        if speed > 0.0 {
            let due = Duration::from_micros((release_us as f64 / speed) as u64);
            if let Some(wait) = due.checked_sub(start.elapsed()) {
                std::thread::sleep(wait);
            }
        }
        framer.push(&p, |bytes| {
            if sock.send(bytes).is_err() {
                send_errors += 1;
            }
        });
        if last_report.elapsed() >= Duration::from_secs(5) {
            last_report = Instant::now();
            eprintln!(
                "downrange-gen: t={:.1}s flight {} sent {} withheld {} corrupted {} reordered {} duplicated {} send_errors {}",
                p.t_us as f64 * 1e-6,
                rocket.flights_started,
                framer.sent,
                framer.dropped,
                framer.corrupted,
                framer.reordered,
                framer.duplicated,
                send_errors
            );
        }
    }
    eprintln!(
        "downrange-gen: done. sent {} withheld {} corrupted {} reordered {} duplicated {} send_errors {}",
        framer.sent, framer.dropped, framer.corrupted, framer.reordered, framer.duplicated, send_errors
    );
    Ok(())
}
