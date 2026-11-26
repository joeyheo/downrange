use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use std::time::{Duration, Instant};

use downrange_core::schema::Mission;
use downranged::{health_json, log, Daemon, Options};

const USAGE: &str = "\
downranged: Downrange telemetry daemon

  downranged run    --mission <file.toml> [--record <out.mcap>] [--udp <addr>] [--tcp <addr>] [--sync-ms <n>] [--duration <s>]
  downranged replay <file.mcap> [--mission <file.toml>] [--speed <x>] [--tcp <addr>] [--exit-at-end]
  downranged verify <file.mcap> [--mission <file.toml>] [--events] [--alarms]
  downranged export <file.mcap> --out <dir> [--mission <file.toml>]

run     receive telemetry over UDP, record raw datagrams, decode, serve clients over TCP
replay  feed a recording through the same decode path and serve it (speed 0 = as fast as possible)
export  write the recording as CSV (one file per packet) plus analysis results as CSV and JSON
verify  decode and analyse a recording offline; print counters and digests (--events also prints phase changes and monitor events)

  downranged system check <system.toml> [--mission <file.toml>]
  downranged evaluate <file.mcap> [--system <system.toml>] [--out <results.json>]
  downranged report <file.mcap> --out <file.html> [--title <t>] [--channels a.b,c.d] [--template <t.html>]
  Any command takes --plugin <name>=<command>: the program to run for a mission whose [analysis]
  section names the external module and a plug-in. See docs/13-plugins.md.
  downranged import <file.csv> [--out <dir>] [--name <n>] [--pages a,b,c] [--rate <hz>] [--dry-run]
  downranged web [--addr <addr>] [--projects <dir>] [--open <project dir>] [--live]
  downranged --version

import  read a CSV log or a CSV table of fields, propose a mission file and dashboard pages,
        and write them to a project folder. --dry-run only prints the proposal.
web     the setup flow and the browser console, with no mission yet. Open the address it prints.
        --open shows a project folder: its recording, or with --live its UDP port.

run and replay also take --web [--web-addr <addr>] [--layout <file.toml>]: serve the browser
console for this session (default http://127.0.0.1:48622). Loopback only; it has no login.
Any command that loads a mission takes --limits <file.toml>: limits per channel that replace
the mission file's, as written by the workstation's limits window.
run and replay also take --stop-file <path>: the daemon stops cleanly when that file appears.
Clients are only served on loopback addresses. --no-analysis turns the mission's analysis module off.
";

struct Args(Vec<String>);

impl Args {
    fn value(&self, flag: &str) -> Option<String> {
        self.0.iter().position(|a| a == flag).and_then(|i| self.0.get(i + 1)).cloned()
    }
    fn has(&self, flag: &str) -> bool {
        self.0.iter().any(|a| a == flag)
    }
    fn positional(&self) -> Option<String> {
        self.0.get(1).filter(|a| !a.starts_with("--")).cloned()
    }
}

/// The mission, with a system definition bound to it when one is given on the command line or
/// was recorded with the run.
const WEB_ADDR: &str = "127.0.0.1:48622";

/// Serve the browser console for a daemon that is already running, if --web was given.
fn attach_web(args: &Args, d: &Daemon, source: &str) -> Result<(), String> {
    if !args.has("--web") && args.value("--web-addr").is_none() {
        return Ok(());
    }
    let hub = downranged::web::Hub::new(None, d.stop_flag());
    let mut session = d.session(source);
    session.set_layout(args.value("--layout").map(PathBuf::from).as_deref());
    let note = session.layout_note.clone();
    hub.attach(session);
    let addr = args.value("--web-addr").unwrap_or_else(|| WEB_ADDR.into());
    let (local, _) = downranged::web::start(&addr, hub).map_err(|e| format!("cannot start the browser console on {addr}: {e}"))?;
    log(
        "info",
        "web_started",
        serde_json::json!({ "url": format!("http://{local}/"), "layout": note }),
    );
    Ok(())
}

/// `--limits <file>`: limits set outside the mission file, usually from the workstation's
/// limits window. Read once at start.
static LIMITS_FILE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LimitsFile {
    #[serde(default)]
    limits: std::collections::BTreeMap<String, downrange_core::limits::LimitSpec>,
}

/// The mission as its file wrote it, before any limits file. Changes are applied on top of this.
static BASE_MISSION: std::sync::OnceLock<Mission> = std::sync::OnceLock::new();

/// Re-read the limits file whenever it changes and hand the new limits to the running daemon.
/// The file is the only way in: nothing here listens on a network. A file that doesn't parse,
/// or names a channel the mission lacks, is reported and the limits in force stay as they are.
fn watch_limits(d: &Daemon) {
    let (Some(Some(path)), Some(base)) = (LIMITS_FILE.get(), BASE_MISSION.get()) else {
        return;
    };
    let (path, base, stats, stop) = (path.clone(), base.clone(), d.stats.clone(), d.stop_flag());
    let stamp = |p: &str| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let mut seen = stamp(&path);
    std::thread::spawn(move || {
        while !stop.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(400));
            let now = stamp(&path);
            if now == seen {
                continue;
            }
            seen = now;
            let limits = match std::fs::read_to_string(&path) {
                Ok(text) => toml::from_str::<LimitsFile>(&text)
                    .map_err(|e| e.to_string())
                    .and_then(|f| base.clone().with_limits(&f.limits)),
                // Deleted: back to what the mission file says.
                Err(_) => Ok(base.clone()),
            };
            match limits {
                Ok(m) => {
                    // The decoder applies it on its next frame. With no telemetry arriving
                    // there is nothing to check, so nothing is lost by waiting for one.
                    *stats.limits_new.lock().unwrap() = Some(m.limits.clone());
                    *stats.limits_now.lock().unwrap() = Some(m.limits.clone());
                    log(
                        "info",
                        "limits_reloaded",
                        serde_json::json!({ "file": path, "limited_channels": m.limits.iter().flatten().count() }),
                    );
                }
                Err(e) => log("warn", "limits_not_reloaded", serde_json::json!({ "file": path, "error": e })),
            }
        }
    });
}

fn apply_limits(mission: Mission) -> Result<Mission, String> {
    let _ = BASE_MISSION.set(mission.clone());
    let Some(Some(path)) = LIMITS_FILE.get() else { return Ok(mission) };
    // No file yet is fine: the workstation writes it the first time limits are saved.
    if !std::path::Path::new(path).exists() {
        return Ok(mission);
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read limits file {path}: {e}"))?;
    let file: LimitsFile = toml::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
    let n = file.limits.len();
    let mission = mission.with_limits(&file.limits).map_err(|e| format!("{path}: {e}"))?;
    log("info", "limits_applied", serde_json::json!({ "file": path, "channels": n }));
    Ok(mission)
}

fn load_with_system(
    path: Option<String>,
    embedded: Option<String>,
    system_path: Option<String>,
    system_embedded: Option<String>,
) -> Result<Arc<Mission>, String> {
    let text = match (path, embedded) {
        (Some(p), _) => std::fs::read_to_string(&p).map_err(|e| format!("cannot read mission file {p}: {e}"))?,
        (None, Some(t)) => t,
        (None, None) => return Err("no --mission <file.toml> given".into()),
    };
    let mission = apply_limits(Mission::from_toml(&text).map_err(|e| e.to_string())?)?;
    let system = match (system_path, system_embedded) {
        (Some(p), _) => Some(std::fs::read_to_string(&p).map_err(|e| format!("cannot read system file {p}: {e}"))?),
        (None, s) => s,
    };
    let mission = match system {
        Some(s) => mission.with_system(&s).map_err(|e| e.to_string())?,
        None => mission,
    };
    for w in mission.system.iter().flat_map(|s| s.warnings.iter()) {
        downranged::log("warn", "system_warning", serde_json::json!({ "detail": w }));
    }
    Ok(Arc::new(mission))
}

fn real_main() -> Result<(), String> {
    let args = Args(std::env::args().skip(1).collect());
    // Programs the operator allows as analysis plug-ins. Given here and nowhere else.
    for (i, a) in args.0.iter().enumerate() {
        if a == "--plugin" {
            let (name, command) = downranged::plugin::parse_flag(args.0.get(i + 1).map(String::as_str).unwrap_or(""))?;
            downranged::plugin::register(&name, command);
        }
    }
    let _ = LIMITS_FILE.set(args.value("--limits"));
    if args.has("--version") || args.has("-V") {
        println!("{}", downrange_core::version::banner("downranged"));
        return Ok(());
    }
    match args.0.first().map(String::as_str) {
        Some("run") => {
            let mission = load_with_system(args.value("--mission"), None, args.value("--system"), None).map_err(|e| format!("{e}\n\n{USAGE}"))?;
            let mut opts = Options::new(mission.clone());
            if let Some(u) = args.value("--udp") {
                opts.udp = u;
            }
            if let Some(t) = args.value("--tcp") {
                opts.tcp = Some(t);
            }
            if let Some(s) = args.value("--sync-ms") {
                opts.sync_ms = s.parse().map_err(|_| "bad --sync-ms")?;
            }
            opts.analysis = !args.has("--no-analysis");
            opts.record = args.value("--record").map(PathBuf::from);
            let duration = args
                .value("--duration")
                .map(|s| s.parse::<f64>().map_err(|_| "bad --duration"))
                .transpose()?;
            for w in &mission.warnings {
                log("warn", "mission_config", serde_json::json!({ "detail": w }));
            }
            let d = Daemon::start_live(opts.clone()).map_err(|e| format!("cannot start: {e}"))?;
            log(
                "info",
                "started",
                serde_json::json!({
                    "version": downrange_core::version::APP, "stream_protocol": downrange_core::version::STREAM_PROTOCOL,
                    "mission": mission.name, "channels": mission.channels.len(),
                    "udp": d.udp_addr.map(|a| a.to_string()), "tcp": d.tcp_addr.map(|a| a.to_string()),
                    "record": opts.record.as_ref().map(|p| p.display().to_string()),
                    "rcvbuf_requested": opts.rcvbuf_bytes, "rcvbuf_granted": d.rcvbuf_granted,
                    "queue": opts.queue, "sync_ms": opts.sync_ms,
                "analysis": mission.analysis.as_ref().filter(|_| opts.analysis).map(|a| a.module.clone()),
                "store_mb_when_full": mission.store_bytes_when_full() / (1 << 20), "store_capacity_scaled_to_budget": mission.capacity_scaled,
                }),
            );
            if opts.record.is_none() {
                log(
                    "warn",
                    "not_recording",
                    serde_json::json!({ "detail": "no --record given; raw telemetry is not being saved" }),
                );
            }
            attach_web(&args, &d, "live")?;
            watch_limits(&d);
            serve(d, duration, false, args.value("--stop-file").map(PathBuf::from))
        }
        Some("replay") => {
            let path = PathBuf::from(args.positional().ok_or(USAGE)?);
            let info = downranged::record::read_file(&path)
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?
                .info;
            let mission = load_with_system(
                args.value("--mission"),
                info.mission_toml.clone(),
                args.value("--system"),
                info.system_toml.clone(),
            )?;
            if let Some(w) = info.analysis_mismatch(&mission) {
                log("warn", "analysis_models_differ", serde_json::json!({ "detail": w }));
            }
            let mut opts = Options::new(mission);
            if let Some(t) = args.value("--tcp") {
                opts.tcp = Some(t);
            }
            let speed = args
                .value("--speed")
                .map(|s| s.parse::<f64>().map_err(|_| "bad --speed"))
                .transpose()?
                .unwrap_or(1.0);
            let d = Daemon::start_replay(&path, opts, speed).map_err(|e| format!("cannot start replay: {e}"))?;
            log(
                "info",
                "replay_started",
                serde_json::json!({ "file": path.display().to_string(), "frames": info.frames, "truncated": info.truncated, "speed": speed, "tcp": d.tcp_addr.map(|a| a.to_string()) }),
            );
            attach_web(&args, &d, "replay")?;
            watch_limits(&d);
            serve(d, None, args.has("--exit-at-end"), args.value("--stop-file").map(PathBuf::from))
        }
        Some("verify") => {
            let path = PathBuf::from(args.positional().ok_or(USAGE)?);
            let info = downranged::record::read_file(&path)
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?
                .info;
            let mission = load_with_system(
                args.value("--mission"),
                info.mission_toml.clone(),
                args.value("--system"),
                info.system_toml.clone(),
            )?;
            let mismatch = info.analysis_mismatch(&mission);
            let mission_for_alarms = mission.clone();
            let (summary, info, analysis) = downranged::verify(&path, mission).map_err(|e| e.to_string())?;
            let h = summary.health;
            println!(
                "{}",
                serde_json::json!({
                    "file": path.display().to_string(), "frames": info.frames, "truncated": info.truncated,
                    "recording_format": info.recording_format, "written_by": info.written_by,
                    "analysis_models_recorded": info.analysis_models, "analysis_models_differ": mismatch,
                    "store_evicted": h.store_evicted,
                    "alarms": { "changes": h.alarm_changes, "warn_at_end": h.alarms_warn, "alarm_at_end": h.alarms_alarm },
                    "decoded_frames": h.decoded_frames, "samples": h.samples, "crc_errors": h.crc_errors, "wire_errors": h.wire_errors,
                    "decode_errors": h.decode_errors, "seq_lost": h.seq_lost, "seq_late": h.seq_late, "late_samples": h.late_samples,
                    "clock_epochs": h.clock_epochs, "clock_wraps": h.clock_wraps,
                    "digest": format!("{:016x}", summary.digest.0),
                    "analysis": {
                        "module": analysis.info.as_ref().map(|i| i.module.clone()),
                        "samples": h.ana_samples, "predictions": analysis.next_prediction_seq,
                        "transitions": analysis.transitions.len(), "events": analysis.events.len(),
                        "digest": format!("{:016x}", summary.analysis_digest.0),
                    },
                })
            );
            if args.has("--alarms") {
                let book = downranged::replay_alarms(&path, mission_for_alarms.clone()).map_err(|e| e.to_string())?;
                for r in &book.log {
                    let ch = &mission_for_alarms.channels[r.channel as usize];
                    println!(
                        "{}",
                        serde_json::json!({
                            "alarm": r.seq, "t_s": r.t_us as f64 / 1e6, "channel": ch.name, "unit": ch.unit,
                            "from": downrange_core::limits::level_name(r.from), "to": downrange_core::limits::level_name(r.to),
                            "value": r.value, "limit": r.limit,
                        })
                    );
                }
            }
            if args.has("--events") {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({ "transitions": analysis.transitions, "events": analysis.events })).unwrap()
                );
            }
            Ok(())
        }
        Some("export") => {
            let path = PathBuf::from(args.positional().ok_or(USAGE)?);
            let out = PathBuf::from(args.value("--out").ok_or("export needs --out <dir>")?);
            let info = downranged::record::read_file(&path)
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?
                .info;
            let mission = load_with_system(
                args.value("--mission"),
                info.mission_toml.clone(),
                args.value("--system"),
                info.system_toml.clone(),
            )?;
            let s = downranged::export_csv(&path, mission, &out).map_err(|e| e.to_string())?;
            println!(
                "{}",
                serde_json::json!({ "rows": s.rows, "frames_skipped": s.frames_skipped, "truncated": info.truncated, "files": s.files.iter().map(|f| f.display().to_string()).collect::<Vec<_>>() })
            );
            Ok(())
        }
        Some("system") => {
            // downranged system check <system.toml> [--mission <file.toml>]
            let path = args
                .0
                .get(2)
                .filter(|a| args.0.get(1).map(String::as_str) == Some("check") && !a.starts_with("--"))
                .ok_or(USAGE)?;
            let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
            let def = downrange_core::system::SystemDef::from_toml(&text).map_err(|e| format!("{path}: {e}"))?;
            let mut out = serde_json::json!({
                "system": def.system.id, "revision": def.system.revision, "components": def.components.len(),
                "connections": def.connections.len(), "checks": def.checks.len(), "requirements": def.requirements.len(),
                "bound_to_mission": serde_json::Value::Null, "warnings": []
            });
            if let Some(m) = args.value("--mission") {
                let mission = load_with_system(Some(m), None, Some(path.clone()), None)?;
                out["bound_to_mission"] = mission.name.clone().into();
                out["warnings"] = mission.system.as_ref().map(|s| s.warnings.clone()).unwrap_or_default().into();
            }
            println!("{out}");
            Ok(())
        }
        Some("evaluate") => {
            let path = PathBuf::from(args.positional().ok_or(USAGE)?);
            let info = downranged::record::read_file(&path)
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?
                .info;
            let mission = load_with_system(
                args.value("--mission"),
                info.mission_toml.clone(),
                args.value("--system"),
                info.system_toml.clone(),
            )?;
            let data = downranged::report::gather(&path, mission).map_err(|e| e.to_string())?;
            let v = downranged::require::evaluate(&data)?;
            print!("{}", downranged::require::summary(&v));
            if let Some(out) = args.value("--out") {
                let json = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
                std::fs::write(&out, json).map_err(|e| format!("cannot write {out}: {e}"))?;
                println!("Evidence written to {out}");
            }
            // The exit code says whether anything failed, so a script can gate on it.
            if v.results.iter().any(|r| r.outcome == downranged::require::Outcome::Fail) {
                std::process::exit(2);
            }
            Ok(())
        }
        Some("report") => {
            let path = PathBuf::from(args.positional().ok_or(USAGE)?);
            let out = PathBuf::from(args.value("--out").ok_or("report needs --out <file.html>")?);
            let info = downranged::record::read_file(&path)
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?
                .info;
            let mission = load_with_system(
                args.value("--mission"),
                info.mission_toml.clone(),
                args.value("--system"),
                info.system_toml.clone(),
            )?;
            let template = match args.value("--template") {
                Some(t) => Some(std::fs::read_to_string(&t).map_err(|e| format!("cannot read template {t}: {e}"))?),
                None => None,
            };
            let data = downranged::report::gather(&path, mission).map_err(|e| e.to_string())?;
            let secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let opts = downranged::report::ReportOptions {
                title: args.value("--title"),
                channels: args
                    .value("--channels")
                    .map(|c| c.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
                    .unwrap_or_default(),
                template,
                generated: format!("Generated by Downrange {} at Unix time {secs}", downrange_core::version::APP),
                source: path.display().to_string(),
            };
            let html = downranged::report::render(&data, &opts)?;
            std::fs::write(&out, &html).map_err(|e| format!("cannot write {}: {e}", out.display()))?;
            println!(
                "{}",
                serde_json::json!({ "report": out.display().to_string(), "bytes": html.len(), "alarm_changes": data.alarms.seq, "events": data.analysis.events.len() })
            );
            Ok(())
        }
        Some("import") => {
            let path = PathBuf::from(args.positional().ok_or(USAGE)?);
            let text = std::fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            let text = String::from_utf8_lossy(&text);
            let file = path.file_name().and_then(|f| f.to_str()).unwrap_or("import.csv").to_string();
            let mut a = downranged::import::analyze(&text, &file)?;
            if let Some(n) = args.value("--name") {
                a.proposal.name = n;
            }
            if let Some(r) = args.value("--rate") {
                a.proposal.rate_hz = r.parse::<f64>().ok().filter(|r| *r > 0.0).ok_or("bad --rate")?;
            }
            if args.has("--json") {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({ "proposal": a.proposal, "templates": a.offers })).unwrap()
                );
            } else {
                print_proposal(&file, &a);
            }
            if args.has("--dry-run") {
                return Ok(());
            }
            let pages: Vec<String> = args
                .value("--pages")
                .map(|p| p.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect())
                .unwrap_or_default();
            let dir = args.value("--out").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(&a.proposal.name));
            if dir.join("mission.toml").exists() && !args.has("--force") {
                return Err(format!(
                    "{} already holds a project. Give another --out, or --force to write over it.",
                    dir.display()
                ));
            }
            let w = downranged::import::write_project(&a.table, &a.proposal, &pages, &dir, &file)?;
            if args.has("--json") {
                println!("{}", serde_json::to_string_pretty(&w).unwrap());
                return Ok(());
            }
            println!("\nWrote {}", w.dir.display());
            println!("  mission.toml         {} channels", a.proposal.used().count());
            println!(
                "  layout.toml          pages: {}",
                if w.pages.is_empty() { "none".into() } else { w.pages.join(", ") }
            );
            if let Some(r) = &w.recording {
                println!(
                    "  {}            {} frames",
                    r.file_name().and_then(|f| f.to_str()).unwrap_or("data.mcap"),
                    w.frames
                );
            }
            println!("  import-report.json   every guess and its reason");
            if w.rows_without_time > 0 {
                println!("  {} rows had no readable time and are not in the recording.", w.rows_without_time);
            }
            if w.cells_unreadable > 0 {
                println!("  {} cells were neither a number nor a known state name.", w.cells_unreadable);
            }
            println!("\nNext:");
            println!("  downrange open {}            look at it (desktop window)", w.dir.display());
            println!("  downrange open {} --web      look at it in a browser", w.dir.display());
            println!("  {}", w.feed_command);
            println!("                                 feed live text lines once the daemon is running");
            Ok(())
        }
        Some("web") => {
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            {
                let stop = stop.clone();
                ctrlc::set_handler(move || stop.store(true, Relaxed)).map_err(|e| e.to_string())?;
            }
            let projects = PathBuf::from(args.value("--projects").unwrap_or_else(|| "downrange-projects".into()));
            let hub = downranged::web::Hub::new(Some(projects.clone()), stop.clone());
            if let Some(dir) = args.value("--open") {
                hub.open_project(std::path::Path::new(&dir), args.has("--live"))?;
            }
            let addr = args.value("--addr").unwrap_or_else(|| WEB_ADDR.into());
            let (local, handle) =
                downranged::web::start(&addr, hub.clone()).map_err(|e| format!("cannot start the browser console on {addr}: {e}"))?;
            log(
                "info",
                "web_started",
                serde_json::json!({ "url": format!("http://{local}/"), "projects": projects.display().to_string() }),
            );
            println!("Open http://{local}/ in a browser. Ctrl-C to stop.");
            let stop_file = args.value("--stop-file").map(PathBuf::from);
            while !stop.load(Relaxed) {
                std::thread::sleep(Duration::from_millis(50));
                if stop_file.as_ref().is_some_and(|p| p.exists()) {
                    stop.store(true, Relaxed);
                }
            }
            hub.shutdown();
            let _ = handle.join();
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

fn serve(d: Daemon, duration: Option<f64>, exit_at_end: bool, stop_file: Option<PathBuf>) -> Result<(), String> {
    let stop = d.stop_flag();
    {
        let stop = stop.clone();
        ctrlc::set_handler(move || stop.store(true, Relaxed)).map_err(|e| e.to_string())?;
    }
    let began = Instant::now();
    let mut last_log = Instant::now();
    while !stop.load(Relaxed) {
        std::thread::sleep(Duration::from_millis(50));
        if duration.is_some_and(|s| began.elapsed().as_secs_f64() >= s) {
            break;
        }
        if exit_at_end && d.replay_finished() {
            break;
        }
        // A way to ask for a clean stop that works on every platform, Windows included,
        // where a parent process cannot send Ctrl-C to a child.
        if stop_file.as_ref().is_some_and(|p| p.exists()) {
            break;
        }
        if last_log.elapsed() >= Duration::from_secs(1) {
            last_log = Instant::now();
            log("info", "health", health_json(&d.health()));
        }
    }
    let s = d.stop();
    let mut j = health_json(&s.health);
    j["digest"] = format!("{:016x}", s.digest.0).into();
    j["analysis_digest"] = format!("{:016x}", s.analysis_digest.0).into();
    log("info", "stopped", j);
    Ok(())
}

fn print_proposal(file: &str, a: &downranged::import::Analysis) {
    use downrange_setup::infer::Source;
    let p = &a.proposal;
    match p.source {
        Source::DataLog => {
            println!(
                "{file}: a data log. {} rows, {} columns, about {} samples a second.",
                p.rows,
                a.table.headers.len(),
                p.rate_hz
            );
            match p.time.index {
                Some(i) => println!(
                    "Time: column \"{}\" in {} ({}; confidence {}).",
                    a.table.headers[i],
                    p.time.unit,
                    p.time.reason,
                    format!("{:?}", p.time.confidence).to_lowercase()
                ),
                None => println!("Time: none found. Rows are spaced at {} Hz. Give --rate to change it.", p.rate_hz),
            }
        }
        Source::Definition => println!("{file}: a definition table with {} fields.", p.rows),
    }
    for n in &p.notes {
        println!("Note: {n}");
    }
    println!(
        "\n  {:<26} {:<8} {:<5} {:<13} {:<7} why",
        "channel", "unit", "type", "looks like", "sure?"
    );
    for c in &p.columns {
        if c.used {
            let role = format!("{:?}", c.role).to_lowercase();
            println!(
                "  {:<26} {:<8} {:<5} {:<13} {:<7} {}",
                c.channel(),
                c.unit,
                c.ty,
                role,
                format!("{:?}", c.confidence).to_lowercase(),
                c.reason
            );
        } else {
            println!("  {:<26} left out: {}", format!("\"{}\"", c.header), c.reason);
        }
    }
    println!("\nPages:");
    for o in &a.offers {
        println!(
            "  [{}] {:<13} {}",
            if o.default {
                "x"
            } else if o.offered {
                " "
            } else {
                "-"
            },
            o.id,
            o.reason
        );
    }
    println!("  x = written unless you give --pages, - = nothing in this data fits");
}

fn main() {
    if let Err(e) = real_main() {
        eprintln!("{e}");
        std::process::exit(2);
    }
}
