//! Runs the first intelligence demonstration from the command line.
//!
//!   downrange-flight-demo run [--seed N] [--fault accel-bias=1.0@6.0] [--csv out.csv]
//!   downrange-flight-demo mc  [--flights N]

use downrange_flight::pipeline::{monte_carlo, run, McConfig, McResult, Scenario};
use downrange_flight::predict::Validity;
use downrange_flight::sim::{Fault, FaultKind};
use std::io::Write;

fn parse_fault(s: &str) -> Result<Fault, String> {
    let (kind, at) = s.split_once('@').ok_or("fault must look like accel-bias=1.0@6.0")?;
    let (name, val) = kind.split_once('=').ok_or("fault must look like accel-bias=1.0@6.0")?;
    let val: f64 = val.parse().map_err(|_| format!("bad number '{val}'"))?;
    let start_s: f64 = at.parse().map_err(|_| format!("bad time '{at}'"))?;
    let kind = match name {
        "accel-bias" => FaultKind::AccelBias(val),
        "accel-scale" => FaultKind::AccelScale(val),
        "baro-bias" => FaultKind::BaroBias(val),
        other => return Err(format!("unknown fault '{other}' (accel-bias, accel-scale, baro-bias)")),
    };
    Ok(Fault { kind, start_s })
}

fn print_mc(title: &str, r: &McResult) {
    println!("\n### {title}");
    println!("flights {}  diverged {}  mean apogee {:.0} m", r.flights, r.diverged, r.mean_apogee_m);
    println!(
        "estimator: mean NIS {:.3} (ideal 1)  mean NEES {:.3} (ideal 2)  RMSE h {:.2} m  v {:.2} m/s",
        r.mean_nis, r.mean_nees, r.rmse_h_m, r.rmse_v_mps
    );
    println!(
        "| after burnout | n | median err | p95 err | median err % | mean sigma | 1s cover | 2s cover | sigma x for 95% | median t_apogee err |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|");
    for p in &r.predictions {
        println!(
            "| {:.1} s | {} | {:.2} m | {:.2} m | {:.2}% | {:.2} m | {:.1}% | {:.1}% | {:.2} | {:.2} s |",
            p.after_burnout_s,
            p.n,
            p.median_abs_err_m,
            p.p95_abs_err_m,
            p.median_abs_err_pct,
            p.mean_sigma_m,
            100.0 * p.cover_1s,
            100.0 * p.cover_2s,
            p.sigma_scale_for_95,
            p.median_tta_err_s
        );
    }
    println!(
        "monitor: flights with any event {}  detected after fault {}  events before fault {}  delay median {:.2} s  p95 {:.2} s",
        r.flights_with_event, r.detected, r.early_events, r.median_delay_s, r.p95_delay_s
    );
    if r.median_abs_pred_err_after_fault_m.is_finite() {
        println!(
            "prediction 2 s after fault start: median abs apogee error {:.2} m",
            r.median_abs_pred_err_after_fault_m
        );
    }
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("downrange-flight-demo {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let get = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();
    match args.first().map(String::as_str) {
        Some("run") => {
            let mut sc = Scenario::nominal(get("--seed").and_then(|s| s.parse().ok()).unwrap_or(1));
            sc.keep_rows = true;
            if let Some(f) = get("--fault") {
                sc.fault = Some(parse_fault(&f)?);
            }
            let log = run(&sc);
            println!("truth apogee {:.1} m at t = {:.2} s", log.truth_apogee_m, log.truth_apogee_t);
            println!("\nphase transitions");
            for t in &log.transitions {
                println!("  t={:6.2} s  {} -> {}   [{}]", t.t, t.from.name(), t.to.name(), t.evidence);
            }
            println!("\napogee predictions (every 1 s of coast)");
            for p in log.predictions.iter().step_by(10) {
                let tag = match p.validity {
                    Validity::Valid => "valid".to_string(),
                    Validity::Suspect(w) => format!("SUSPECT: {w}"),
                    Validity::NotApplicable(w) => format!("n/a: {w}"),
                };
                println!(
                    "  t={:6.2} s  apogee {:7.1} +/- {:5.1} m (1s)  in {:5.2} s   error vs truth {:+6.1} m   [{}]",
                    p.t_made,
                    p.apogee_m,
                    p.apogee_sigma_m,
                    p.time_to_apogee_s,
                    p.apogee_m - log.truth_apogee_m,
                    tag
                );
            }
            println!("\nmonitor events: {}", log.events.len());
            for e in &log.events {
                println!("  {} claims {:?} (not a confirmed fault)", e.detector, e.claim);
                println!(
                    "    onset ~ t={:.2} s, detected t={:.2} s, phase {}",
                    e.t_onset, e.t_detect, e.phase_at_detect
                );
                println!("    still firing at t={:.2} s ({} re-fires folded into this event)", e.t_last, e.refires);
                println!(
                    "    statistic {:.2} > threshold {:.1} (slack {:.1}), side {:?}",
                    e.statistic, e.threshold, e.slack, e.side
                );
                println!(
                    "    evidence: {} baro samples, mean innovation {:+.2} m ({:+.2} sigma)",
                    e.samples, e.mean_innovation_m, e.mean_normalized_innovation
                );
                println!("    channels {:?}, estimator {}", e.channels, e.estimator);
                println!("    candidate explanations (unranked):");
                for c in &e.candidates {
                    println!("      - {}. Check: {}", c.hypothesis, c.check);
                }
            }
            if let Some(path) = get("--csv") {
                let mut f = std::io::BufWriter::new(std::fs::File::create(&path).map_err(|e| e.to_string())?);
                writeln!(
                    f,
                    "t,phase,truth_h,truth_v,accel,baro,est_h,est_v,sigma_h,sigma_v,innovation,normalized_innovation,cusum_high,cusum_low"
                )
                .unwrap();
                let opt = |o: Option<f64>| o.map(|v| format!("{v:.5}")).unwrap_or_default();
                for r in &log.rows {
                    writeln!(
                        f,
                        "{:.3},{},{:.4},{:.4},{:.4},{},{:.4},{:.4},{:.4},{:.4},{},{},{:.4},{:.4}",
                        r.t,
                        r.phase.name(),
                        r.truth_h,
                        r.truth_v,
                        r.accel,
                        opt(r.baro),
                        r.est_h,
                        r.est_v,
                        r.sigma_h,
                        r.sigma_v,
                        opt(r.innovation),
                        opt(r.normalized_innovation),
                        r.cusum_high,
                        r.cusum_low
                    )
                    .unwrap();
                }
                println!("\nwrote {} rows to {path}", log.rows.len());
            }
            Ok(())
        }
        Some("mc") => {
            let flights = get("--flights").and_then(|s| s.parse().ok()).unwrap_or(500);
            let base = McConfig {
                flights,
                ..Default::default()
            };
            print_mc("A. Nominal. True Cd spread 10%, assumed 10%", &monte_carlo(&base));
            print_mc(
                "B. Overconfident prior. True Cd spread 20%, assumed 10%",
                &monte_carlo(&McConfig {
                    truth_cd_sigma_frac: 0.20,
                    ..base.clone()
                }),
            );
            for (name, kind) in [
                ("C. Accelerometer bias +1.0 m/s^2 from t = 6 s", FaultKind::AccelBias(1.0)),
                ("D. Accelerometer bias +0.3 m/s^2 from t = 6 s", FaultKind::AccelBias(0.3)),
                ("E. Barometer bias +15 m step at t = 6 s", FaultKind::BaroBias(15.0)),
                ("F. Accelerometer scale 1.05 from t = 0 s", FaultKind::AccelScale(1.05)),
            ] {
                let start_s = if matches!(kind, FaultKind::AccelScale(_)) { 0.0 } else { 6.0 };
                print_mc(
                    name,
                    &monte_carlo(&McConfig {
                        fault: Some(Fault { kind, start_s }),
                        ..base.clone()
                    }),
                );
            }
            Ok(())
        }
        Some("time") => {
            // Cost of one apogee prediction (7 trajectories) and of one trajectory, from a typical burnout state.
            use downrange_flight::predict::{coast_to_apogee, predict_apogee};
            use std::time::Instant;
            let p = [[0.01, 0.002], [0.002, 0.01]];
            let n = 5000;
            let t = Instant::now();
            let mut acc = 0.0;
            for i in 0..n {
                acc += predict_apogee(0.0, [110.0, 105.0 + (i % 7) as f64 * 0.01], p, 880.0, 88.0, 0.0, 0.01).apogee_m;
            }
            let per_pred = t.elapsed().as_secs_f64() / n as f64 * 1e6;
            let t = Instant::now();
            for i in 0..n {
                acc += coast_to_apogee(110.0, 105.0 + (i % 7) as f64 * 0.01, 880.0, 0.0, 0.01).0;
            }
            let per_traj = t.elapsed().as_secs_f64() / n as f64 * 1e6;
            println!("unscented apogee prediction (7 trajectories, RK4 dt=10 ms, ~8.3 s horizon): {per_pred:.1} us");
            println!("single trajectory: {per_traj:.1} us   (checksum {acc:.1})");
            println!(
                "a 1,000-trajectory Monte Carlo of the same model would cost about {:.1} ms",
                per_traj * 1000.0 / 1000.0
            );
            Ok(())
        }
        _ => Err("usage: downrange-flight-demo run [--seed N] [--fault accel-bias=1.0@6.0] [--csv out.csv] | mc [--flights N] | time".into()),
    }
}
