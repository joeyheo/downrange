//! One command to run Downrange. It starts the daemon, the workstation and, for the demo, the
//! simulated rocket, as separate processes, and stops them together.
//!
//! The daemon and the workstation stay separate programs. This launcher only saves
//! typing: everything it does can be done by hand with `downranged`, `downrange-gen` and `downrange-ui`.

use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

const USAGE: &str = "\
downrange: run Downrange with one command

  downrange demo [--scenario rocket|orbit|stand|loop] [--loop-fault <fault>] [--headless] [--no-fault] [--out <dir>]
  downrange run --mission <file.toml> [--record <out.mcap>]
  downrange replay <file.mcap> [--speed <x>]
  downrange                      the start screen: recent workspaces, templates, a new one, updates
  downrange new [--template rocket|orbit|stand|loop|pass|tvac|balloon|drone|fsae|fsae-ev|baja|solar|cansat] [--name <n>] [--in <folder>] [--list]
  downrange update [check|install|rollback]
  downrange import <file.csv> [--out <dir>] [--pages a,b,c] [--dry-run]
  downrange open <workspace dir> [--web] [--live] [--edit] [--no-simulator]
  downrange web
  downrange --version

Start here if you have a CSV of your own:
import  read a CSV log of a past test, or a CSV table listing your fields, and write a project
        folder: a proposed mission file, dashboard pages, and the log as a recording.
open    show a project. Its recording is replayed; with --live the daemon listens on the
        mission's UDP port and records. --web serves the browser console instead of the window.
web     do the import in a browser: choose a file, check the proposal, pick pages.

demo    simulated rocket flight with an accelerometer fault at T+9 s, live in the workstation.
        Records to <dir>/demo-flight.mcap. Close the window or press Ctrl-C to stop.
        --headless runs one flight fast with no window and prints what the analysis found.
        --scenario orbit shows a simulated satellite instead: ground track, globe and attitude.
        Records to <dir>/demo-orbit.mcap.
        --scenario stand shows a simulated engine test stand with a schematic (P&ID) page.
        Records to <dir>/demo-stand.mcap.
        --scenario loop shows a simulated pump loop monitored against its model, with a flow-meter
        fault at T+50 s (change it with --loop-fault, for example pump-degrade=0.85@50 or none).
        Records to <dir>/demo-loop.mcap and evaluates the loop's requirements at the end.
run     start the daemon for your own telemetry (see the mission file for the UDP port) and open the workstation
replay  serve a recording through the same decode and analysis path and open the workstation

Nothing here needs a network connection. All sockets are on 127.0.0.1.
";

const DEMO_MISSION: &str = include_str!("../../../../missions/demo-rocket.toml");
const DEMO_ORBIT_MISSION: &str = include_str!("../../../../missions/demo-orbit.toml");
const DEMO_STAND_MISSION: &str = include_str!("../../../../missions/demo-stand.toml");
const DEMO_LOOP_MISSION: &str = include_str!("../../../../missions/demo-loop.toml");
const DEMO_LOOP_SYSTEM: &str = include_str!("../../../../systems/demo-loop.system.toml");

fn example_layout(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let rel = format!("examples/layouts/{name}");
    exe.ancestors().skip(1).take(4).map(|d| d.join(&rel)).find(|p| p.is_file())
}

/// The example console for the stand demo: beside the binaries in a release archive, or in the
/// source tree when run from `target/release`.
fn stand_layout() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let rel = "examples/layouts/stand-console.layout.toml";
    exe.ancestors().skip(1).take(4).map(|d| d.join(rel)).find(|p| p.is_file())
}
const STREAM_ADDR: &str = "127.0.0.1:48621";

fn sibling(name: &str) -> Result<PathBuf, String> {
    let dir = std::env::current_exe()
        .map_err(|e| format!("cannot find my own location: {e}"))?
        .parent()
        .map(Path::to_path_buf)
        .ok_or("cannot find my own directory")?;
    let p = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    if p.is_file() {
        Ok(p)
    } else {
        Err(format!(
            "{} is not next to this program ({}). Build everything first: cargo build --release --workspace",
            name,
            dir.display()
        ))
    }
}

/// Child processes, stopped in reverse order when this is dropped.
/// The second field is the file whose appearance tells the daemon to stop cleanly.
struct Kids(Vec<(&'static str, Child)>, Option<PathBuf>);

impl Kids {
    fn spawn(&mut self, name: &'static str, cmd: &mut Command) -> Result<(), String> {
        let child = cmd.spawn().map_err(|e| format!("cannot start {name}: {e}"))?;
        self.0.push((name, child));
        Ok(())
    }

    fn get(&mut self, name: &str) -> Option<&mut Child> {
        self.0.iter_mut().find(|(n, _)| *n == name).map(|(_, c)| c)
    }

    /// Ask a child to finish its work and exit. The daemon closes its recording properly on SIGINT.
    fn stop(&mut self, name: &str) {
        let Some(i) = self.0.iter().position(|(n, _)| *n == name) else { return };
        let (_, mut child) = self.0.remove(i);
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        let wait = |child: &mut Child, secs: u64| {
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(secs) {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            false
        };
        // The daemon watches for a stop file. This works on every platform and lets it close the recording.
        if name == "downranged" {
            if let Some(f) = &self.1 {
                if std::fs::write(f, b"stop").is_ok() && wait(&mut child, 5) {
                    let _ = std::fs::remove_file(f);
                    return;
                }
            }
        }
        #[cfg(unix)]
        {
            let _ = Command::new("kill").args(["-INT", &child.id().to_string()]).status();
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(3) {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
        }
        // No polite signal on this platform, or the child ignored it. A recording cut off here
        // is still readable up to its last sync (one second at most is missing).
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Drop for Kids {
    fn drop(&mut self) {
        while let Some((name, _)) = self.0.last() {
            let name = *name;
            self.stop(name);
        }
    }
}

fn log_file(path: &Path) -> Result<Stdio, String> {
    std::fs::File::create(path)
        .map(Stdio::from)
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn last_lines(path: &Path, n: usize) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// Wait until the daemon accepts clients. Fails early, with its log, if the daemon exits.
fn wait_for_daemon(kids: &mut Kids, log: &Path) -> Result<(), String> {
    let addr: SocketAddr = STREAM_ADDR.parse().unwrap();
    let t = Instant::now();
    loop {
        // The daemon must still be running. If it exited, something answering on the port is not it.
        let exited = kids.get("downranged").is_none_or(|c| matches!(c.try_wait(), Ok(Some(_))));
        if exited {
            return Err(format!(
                "the daemon exited at start. Is another program using {STREAM_ADDR} or the telemetry port? Its log ({}):\n{}",
                log.display(),
                last_lines(log, 8)
            ));
        }
        // A connection is not enough: another service may own the port. Wait for a Downrange HELLO.
        if let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_millis(200)) {
            let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
            let mut scratch = Vec::new();
            let hello = downrange_core::ipc::read_message(&mut s, &mut scratch)
                .ok()
                .and_then(|_| downrange_core::ipc::decode(&scratch, 0).ok());
            match hello {
                Some(downrange_core::ipc::Message::Hello(_)) => return Ok(()),
                _ => {
                    return Err(format!(
                        "something is listening on {STREAM_ADDR} but it is not this version of downranged. Stop it, or change server.tcp in the mission file. Daemon log ({}):\n{}",
                        log.display(),
                        last_lines(log, 8)
                    ))
                }
            }
        }
        if t.elapsed() > Duration::from_secs(10) {
            return Err(format!(
                "the daemon did not come up on {STREAM_ADDR}. Its log ({}):\n{}",
                log.display(),
                last_lines(log, 8)
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn wait_for_window_or_ctrl_c(kids: &mut Kids, stop: &AtomicBool) {
    loop {
        if stop.load(Relaxed) {
            return;
        }
        match kids.get("downrange-ui").map(|c| c.try_wait()) {
            Some(Ok(None)) => std::thread::sleep(Duration::from_millis(100)),
            _ => return,
        }
    }
}

fn value(args: &[String], flag: &str) -> Option<String> {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
}

fn has(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn demo(args: &[String], stop: &AtomicBool) -> Result<(), String> {
    let (downranged, gen) = (sibling("downranged")?, sibling("downrange-gen")?);
    let headless = has(args, "--headless");
    let ui = if headless { None } else { Some(sibling("downrange-ui")?) };
    let out = match value(args, "--out") {
        Some(d) => PathBuf::from(d),
        None => {
            let secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            std::env::temp_dir().join(format!("downrange-demo-{secs}"))
        }
    };
    std::fs::create_dir_all(&out).map_err(|e| format!("cannot create {}: {e}", out.display()))?;
    let scenario = value(args, "--scenario").unwrap_or_else(|| "rocket".into());
    if !["rocket", "orbit", "stand", "loop"].contains(&scenario.as_str()) {
        return Err(format!("unknown scenario '{scenario}'. Use rocket, orbit, stand or loop"));
    }
    if scenario == "stand" {
        return demo_stand(args, stop);
    }
    if scenario == "loop" {
        return demo_loop(args, stop);
    }
    let orbit = scenario == "orbit";
    let mission = out.join(if orbit { "demo-orbit.toml" } else { "demo-rocket.toml" });
    std::fs::write(&mission, if orbit { DEMO_ORBIT_MISSION } else { DEMO_MISSION })
        .map_err(|e| format!("cannot write {}: {e}", mission.display()))?;
    let rec = out.join(if orbit { "demo-orbit.mcap" } else { "demo-flight.mcap" });
    if rec.exists() {
        return Err(format!(
            "{} already exists. Downrange never overwrites a recording. Pick another --out",
            rec.display()
        ));
    }
    let log = out.join("daemon.log");

    let stop_file = out.join("stop-daemon");
    let _ = std::fs::remove_file(&stop_file);
    let mut kids = Kids(Vec::new(), Some(stop_file.clone()));
    kids.spawn(
        "downranged",
        Command::new(&downranged)
            .arg("run")
            .arg("--stop-file")
            .arg(&stop_file)
            .arg("--mission")
            .arg(&mission)
            .arg("--record")
            .arg(&rec)
            .stderr(log_file(&log)?),
    )?;
    wait_for_daemon(&mut kids, &log)?;

    let mut g = Command::new(&gen);
    if orbit {
        g.args(["--scenario", "orbit"]);
    } else if !has(args, "--no-fault") {
        g.args(["--fault", "accel-bias=1.0@9.0"]);
    }
    g.stderr(Stdio::null());
    if orbit && headless {
        println!("One simulated orbit (95 minutes) at 400x speed, no window. About 15 seconds.");
        g.args(["--seconds", "5700", "--speed", "400"]);
        kids.spawn("downrange-gen", &mut g)?;
        if let Some(c) = kids.get("downrange-gen") {
            let _ = c.wait();
        }
        std::thread::sleep(Duration::from_millis(1200));
    } else if orbit {
        println!("Live orbit demo at 60x: a 500 km, 51.6 degree orbit. One orbit takes about 95 s here.");
        println!("The satellite is simulated: spherical Earth, J2 node drift only, no drag.");
        println!("Close the window or press Ctrl-C to stop.");
        g.args(["--speed", "60"]);
        kids.spawn("downrange-gen", &mut g)?;
        kids.spawn("downrange-ui", Command::new(ui.unwrap()).args(["--page", "Map & 3-D"]))?;
        wait_for_window_or_ctrl_c(&mut kids, stop);
        kids.stop("downrange-ui");
    } else if headless {
        println!("One simulated flight at 20x speed, no window. About 5 seconds.");
        g.args(["--seconds", "85", "--speed", "20"]);
        kids.spawn("downrange-gen", &mut g)?;
        if let Some(c) = kids.get("downrange-gen") {
            let _ = c.wait();
        }
        std::thread::sleep(Duration::from_millis(1200));
    } else {
        println!("Live demo. One flight takes about 80 s and then repeats.");
        println!("  T+5 s liftoff, T+7 s burnout, T+9 s a 1 m/s^2 accelerometer bias appears,");
        println!("  near T+10.8 s the monitor flags it, near T+15.7 s apogee.");
        println!("Close the window or press Ctrl-C to stop.");
        kids.spawn("downrange-gen", &mut g)?;
        kids.spawn("downrange-ui", &mut Command::new(ui.unwrap()))?;
        wait_for_window_or_ctrl_c(&mut kids, stop);
        kids.stop("downrange-ui");
    }
    kids.stop("downrange-gen");
    kids.stop("downranged");

    println!("\nOffline check of the recording (same decode, same analysis):");
    let status = Command::new(&downranged)
        .arg("verify")
        .arg(&rec)
        .args(if headless { &["--events"][..] } else { &[][..] })
        .status()
        .map_err(|e| format!("cannot run downranged verify: {e}"))?;
    println!("\nRecording: {}", rec.display());
    println!("Daemon log: {}", log.display());
    println!("Look at it again:  downrange replay {}", rec.display());
    println!(
        "Export to CSV:     downranged export {} --out {}",
        rec.display(),
        out.join("export").display()
    );
    println!(
        "Flight report:     downranged report {} --out {}",
        rec.display(),
        out.join("report.html").display()
    );
    if status.success() {
        Ok(())
    } else {
        Err("the offline check failed".into())
    }
}

/// The circulation loop: one command for the whole model-driven workflow. Start the simulated
/// source, monitor it against its system definition, record, then evaluate the requirements.
fn demo_loop(args: &[String], stop: &AtomicBool) -> Result<(), String> {
    let (downranged, gen) = (sibling("downranged")?, sibling("downrange-gen")?);
    let headless = has(args, "--headless");
    let out = match value(args, "--out") {
        Some(d) => PathBuf::from(d),
        None => {
            let secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            std::env::temp_dir().join(format!("downrange-demo-{secs}"))
        }
    };
    std::fs::create_dir_all(&out).map_err(|e| format!("cannot create {}: {e}", out.display()))?;
    let (mission, system) = (out.join("demo-loop.toml"), out.join("demo-loop.system.toml"));
    std::fs::write(&mission, DEMO_LOOP_MISSION).map_err(|e| format!("cannot write {}: {e}", mission.display()))?;
    std::fs::write(&system, DEMO_LOOP_SYSTEM).map_err(|e| format!("cannot write {}: {e}", system.display()))?;
    let rec = out.join("demo-loop.mcap");
    if rec.exists() {
        return Err(format!(
            "{} already exists. Downrange never overwrites a recording. Pick another --out",
            rec.display()
        ));
    }
    let log = out.join("daemon.log");
    let stop_file = out.join("stop-daemon");
    let _ = std::fs::remove_file(&stop_file);
    let mut kids = Kids(Vec::new(), Some(stop_file.clone()));
    kids.spawn(
        "downranged",
        Command::new(&downranged)
            .arg("run")
            .arg("--stop-file")
            .arg(&stop_file)
            .arg("--mission")
            .arg(&mission)
            .arg("--system")
            .arg(&system)
            .arg("--record")
            .arg(&rec)
            .stderr(log_file(&log)?),
    )?;
    wait_for_daemon(&mut kids, &log)?;
    let fault = value(args, "--loop-fault").unwrap_or_else(|| "flow-bias=1.5@50".into());
    let mut g = Command::new(&gen);
    g.args(["--scenario", "loop"]).stderr(Stdio::null());
    if fault != "none" {
        g.args(["--loop-fault", &fault]);
    }
    if headless {
        println!("One simulated run of the loop (100 s) at 20x speed, no window. Fault: {fault}.");
        g.args(["--seconds", "100", "--speed", "20"]);
        kids.spawn("downrange-gen", &mut g)?;
        if let Some(c) = kids.get("downrange-gen") {
            let _ = c.wait();
        }
        std::thread::sleep(Duration::from_millis(1200));
    } else {
        println!("Live loop demo. The pump steps through 1200, 2400 and 1800 rpm over 120 s, then repeats.");
        println!("Fault: {fault}. The checks compare flow, pressure and motor current with a model of the loop.");
        println!("The loop is simulated, and the model shares its equations. Close the window or press Ctrl-C to stop.");
        kids.spawn("downrange-gen", &mut g)?;
        let mut ui = Command::new(sibling("downrange-ui")?);
        match example_layout("loop-console.layout.toml") {
            Some(layout) => {
                ui.arg("--layout").arg(layout).args(["--page", "Loop"]);
            }
            None => {
                println!("The example console (examples/layouts/loop-console.layout.toml) was not found. Showing generated pages.");
                ui.args(["--page", "Overview"]);
            }
        }
        kids.spawn("downrange-ui", &mut ui)?;
        wait_for_window_or_ctrl_c(&mut kids, stop);
        kids.stop("downrange-ui");
    }
    kids.stop("downrange-gen");
    kids.stop("downranged");
    println!("\nRequirements, evaluated from the recording alone:");
    let results = out.join("verification.json");
    let status = Command::new(&downranged)
        .arg("evaluate")
        .arg(&rec)
        .arg("--out")
        .arg(&results)
        .status()
        .map_err(|e| format!("cannot run downranged evaluate: {e}"))?;
    println!("\nRecording: {}", rec.display());
    println!("Events:            downranged verify {} --events", rec.display());
    println!("Look at it again:  downrange replay {}", rec.display());
    println!(
        "Report:            downranged report {} --out {}",
        rec.display(),
        out.join("report.html").display()
    );
    // Exit code 2 from evaluate means a requirement failed. With a fault injected, that is the expected result.
    match status.code() {
        Some(0) | Some(2) => Ok(()),
        _ => Err("the requirements evaluation could not run".into()),
    }
}

/// The engine test stand: daemon, generator and the example console with its schematic page.
fn demo_stand(args: &[String], stop: &AtomicBool) -> Result<(), String> {
    let (downranged, gen) = (sibling("downranged")?, sibling("downrange-gen")?);
    let headless = has(args, "--headless");
    let out = match value(args, "--out") {
        Some(d) => PathBuf::from(d),
        None => {
            let secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            std::env::temp_dir().join(format!("downrange-demo-{secs}"))
        }
    };
    std::fs::create_dir_all(&out).map_err(|e| format!("cannot create {}: {e}", out.display()))?;
    let mission = out.join("demo-stand.toml");
    std::fs::write(&mission, DEMO_STAND_MISSION).map_err(|e| format!("cannot write {}: {e}", mission.display()))?;
    let rec = out.join("demo-stand.mcap");
    if rec.exists() {
        return Err(format!(
            "{} already exists. Downrange never overwrites a recording. Pick another --out",
            rec.display()
        ));
    }
    let log = out.join("daemon.log");
    let stop_file = out.join("stop-daemon");
    let _ = std::fs::remove_file(&stop_file);
    let mut kids = Kids(Vec::new(), Some(stop_file.clone()));
    kids.spawn(
        "downranged",
        Command::new(&downranged)
            .arg("run")
            .arg("--stop-file")
            .arg(&stop_file)
            .arg("--mission")
            .arg(&mission)
            .arg("--record")
            .arg(&rec)
            .stderr(log_file(&log)?),
    )?;
    wait_for_daemon(&mut kids, &log)?;
    let mut g = Command::new(&gen);
    g.args(["--scenario", "stand"]).stderr(Stdio::null());
    if headless {
        println!("Two simulated hot-fire sequences (120 s) at 20x speed, no window. About 6 seconds.");
        g.args(["--seconds", "120", "--speed", "20"]);
        kids.spawn("downrange-gen", &mut g)?;
        if let Some(c) = kids.get("downrange-gen") {
            let _ = c.wait();
        }
        std::thread::sleep(Duration::from_millis(1200));
    } else {
        println!("Live test-stand demo. One sequence takes 60 s and then repeats:");
        println!("  10 s pressurize, 20 s chill-down, 25 s fire, 40 s shutdown, 42 s purge and vent.");
        println!("The stand is simulated. The numbers come from no engine model.");
        println!("Close the window or press Ctrl-C to stop.");
        kids.spawn("downrange-gen", &mut g)?;
        let mut ui = Command::new(sibling("downrange-ui")?);
        match stand_layout() {
            Some(layout) => {
                ui.arg("--layout").arg(layout).args(["--page", "Stand"]);
            }
            None => {
                println!("The example console (examples/layouts/stand-console.layout.toml) was not found. Showing generated pages.");
                ui.args(["--page", "Overview"]);
            }
        }
        kids.spawn("downrange-ui", &mut ui)?;
        wait_for_window_or_ctrl_c(&mut kids, stop);
        kids.stop("downrange-ui");
    }
    kids.stop("downrange-gen");
    kids.stop("downranged");
    println!("\nOffline check of the recording (same decode, same limits):");
    let status = Command::new(&downranged)
        .arg("verify")
        .arg(&rec)
        .status()
        .map_err(|e| format!("cannot run downranged verify: {e}"))?;
    println!("\nRecording: {}", rec.display());
    println!("Look at it again:  downrange replay {}", rec.display());
    println!(
        "Test report:       downranged report {} --out {}",
        rec.display(),
        out.join("report.html").display()
    );
    if status.success() {
        Ok(())
    } else {
        Err("the offline check failed".into())
    }
}

fn run(args: &[String], stop: &AtomicBool) -> Result<(), String> {
    let (downranged, ui) = (sibling("downranged")?, sibling("downrange-ui")?);
    let mission = value(args, "--mission").ok_or("run needs --mission <file.toml>")?;
    let log = std::env::temp_dir().join(format!("downranged-{}.log", std::process::id()));
    let mut d = Command::new(&downranged);
    d.arg("run").arg("--mission").arg(&mission).stderr(log_file(&log)?);
    match value(args, "--record") {
        Some(r) => {
            d.arg("--record").arg(r);
        }
        None => println!("No --record given: telemetry is shown but NOT saved."),
    }
    let stop_file = std::env::temp_dir().join(format!("downranged-stop-{}", std::process::id()));
    let _ = std::fs::remove_file(&stop_file);
    d.arg("--stop-file").arg(&stop_file);
    let mut kids = Kids(Vec::new(), Some(stop_file));
    kids.spawn("downranged", &mut d)?;
    wait_for_daemon(&mut kids, &log)?;
    println!("Daemon running, log in {}. Close the window or press Ctrl-C to stop.", log.display());
    kids.spawn("downrange-ui", &mut Command::new(ui))?;
    wait_for_window_or_ctrl_c(&mut kids, stop);
    Ok(())
}

/// Run a downranged command in the foreground with the same arguments, and wait for it.
fn pass_through(command: &str, args: &[String]) -> Result<(), String> {
    let status = Command::new(sibling("downranged")?)
        .arg(command)
        .args(&args[1..])
        .status()
        .map_err(|e| format!("cannot start downranged: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        // downranged has already printed why.
        std::process::exit(status.code().unwrap_or(1));
    }
}

fn open(args: &[String], stop: &AtomicBool) -> Result<(), String> {
    use downrange_setup::workspace;
    let dir = PathBuf::from(
        args.get(1)
            .filter(|a| !a.starts_with("--"))
            .ok_or("open needs a workspace folder: downrange open <dir>")?,
    );
    let info = workspace::inspect(&dir)
        .map_err(|e| format!("{e}\nMake a workspace with `downrange new`, `downrange import <file.csv>`, or the start screen."))?;
    let mission = dir.join("mission.toml");
    // Remember it for the start screen. Failing to write the list never stops an open.
    let mut recent = workspace::Recent::load(&workspace::recent_path());
    recent.touch(&dir, &info.name, workspace::now_unix());
    let _ = recent.save(&workspace::recent_path());
    let live = has(args, "--live");
    if has(args, "--web") {
        let mut forwarded = vec!["web".to_string(), "--open".into(), dir.display().to_string()];
        if live {
            forwarded.push("--live".into());
        }
        return pass_through("web", &forwarded);
    }
    let (downranged, ui) = (sibling("downranged")?, sibling("downrange-ui")?);
    let recording = dir.join("data.mcap");
    let log = std::env::temp_dir().join(format!("downranged-open-{}.log", std::process::id()));
    let mut d = Command::new(&downranged);
    let listening = live || !info.has_recording;
    // The built-in simulator runs when nothing of the user's is set up to feed this workspace.
    let simulate = listening && info.input.is_none() && !has(args, "--no-simulator");
    let simulator = info.simulator.clone().filter(|_| simulate);
    if listening {
        d.arg("run").arg("--mission").arg(&mission);
        if simulator.is_some() {
            println!("{}: simulated data, not recorded.", info.name);
        } else {
            let out = dir.join(format!("live-{}.mcap", workspace::now_unix()));
            d.arg("--record").arg(&out);
            println!("{}: listening for telemetry. Recording to {}.", info.name, out.display());
            if info.input.is_none() {
                println!("Feed it text lines with:  your-program | downrange-feed --mission {}", mission.display());
            }
        }
    } else {
        d.arg("replay").arg(&recording).arg("--mission").arg(&mission);
        println!("{}: replaying {}.", info.name, recording.display());
    }
    if info.has_system {
        d.arg("--system").arg(dir.join("system.toml"));
    }
    // Limits set in the workstation's limits window. The daemon re-reads the file when it
    // changes, so it is named even before it exists.
    d.arg("--limits").arg(dir.join("limits.toml"));
    // Pause, speed and skip for a replay: a small file the window writes and the daemon reads.
    let control = std::env::temp_dir().join(format!("downrange-replay-{}.ctl", std::process::id()));
    let _ = std::fs::remove_file(&control);
    if !listening {
        d.env("DOWNRANGE_REPLAY_CONTROL", &control);
    }
    d.stderr(log_file(&log)?);
    let stop_file = std::env::temp_dir().join(format!("downranged-stop-{}", std::process::id()));
    let _ = std::fs::remove_file(&stop_file);
    d.arg("--stop-file").arg(&stop_file);
    let mut kids = Kids(Vec::new(), Some(stop_file));
    kids.spawn("downranged", &mut d)?;
    wait_for_daemon(&mut kids, &log)?;
    if let Some(sim) = &simulator {
        let mut g = Command::new(sibling("downrange-gen")?);
        g.arg("--scenario").arg(sim).stdout(Stdio::null()).stderr(Stdio::null());
        let speed = downrange_setup::workspace::SIMULATORS.iter().find(|k| k.0 == sim).map_or(1.0, |k| k.1);
        if speed != 1.0 {
            g.arg("--speed").arg(speed.to_string());
        }
        kids.spawn("downrange-gen", &mut g)?;
    }
    if let (true, Some(input)) = (listening, &info.input) {
        // Its counts and complaints go to the terminal, where the person starting it can see them.
        let mut f = Command::new(sibling("downrange-feed")?);
        f.arg("--mission")
            .arg(&mission)
            .args(input.feed_args()?)
            .current_dir(&dir)
            .stdin(Stdio::null());
        kids.spawn("downrange-feed", &mut f)?;
        println!("Reading {} input from {}.", input.source, input.address);
    }
    println!("Close the window or press Ctrl-C to stop.");
    let mut window = Command::new(ui);
    let layout = dir.join("layout.toml");
    if layout.exists() {
        // Open on the layout's own first page, the one built to be the whole picture, and not
        // on the built-in plots page.
        let first = std::fs::read_to_string(&layout)
            .ok()
            .and_then(|t| t.parse::<toml::Table>().ok())
            .and_then(|t| t.get("page")?.as_array()?.first()?.get("name")?.as_str().map(String::from));
        window.arg("--layout").arg(&layout);
        if let Some(name) = first {
            window.arg("--page").arg(name);
        }
    }
    if has(args, "--edit") {
        window.arg("--edit");
    }
    if !listening {
        window.env("DOWNRANGE_REPLAY_CONTROL", &control);
    }
    kids.spawn("downrange-ui", &mut window)?;
    wait_for_window_or_ctrl_c(&mut kids, stop);
    drop(kids);
    if has(args, "--then-home") && !stop.load(Relaxed) {
        return home();
    }
    Ok(())
}

/// The start screen: recent workspaces, templates, a blank one, updates.
fn home() -> Result<(), String> {
    let status = Command::new(sibling("downrange-ui")?)
        .arg("--home")
        .status()
        .map_err(|e| format!("cannot start downrange-ui: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("the start screen closed with an error".into())
    }
}

/// `downrange new`: make a workspace from a template, or a blank one, and say where it is.
fn new_workspace(args: &[String]) -> Result<(), String> {
    use downrange_setup::workspace;
    // Asking for help mustn't make a workspace called "workspace".
    if has(args, "--help") || has(args, "-h") {
        print!("{USAGE}");
        return Ok(());
    }
    let parent = value(args, "--in").map(PathBuf::from).unwrap_or_else(workspace::default_workspaces_dir);
    if has(args, "--list") {
        for t in workspace::TEMPLATES {
            println!("{:<8} {}\n         {}", t.id, t.title, t.what);
        }
        return Ok(());
    }
    let dir = match value(args, "--template") {
        Some(id) => workspace::create_from_template(&id, &parent)?,
        None => workspace::create_blank(&value(args, "--name").unwrap_or_else(|| "workspace".into()), &parent)?,
    };
    println!("Made {}", dir.display());
    println!("Open it with:  downrange open {}", shell_quote(&dir.display().to_string()));
    Ok(())
}

fn shell_quote(s: &str) -> String {
    if s.contains(' ') {
        format!("\"{s}\"")
    } else {
        s.to_string()
    }
}

fn replay(args: &[String], stop: &AtomicBool) -> Result<(), String> {
    let (downranged, ui) = (sibling("downranged")?, sibling("downrange-ui")?);
    let file = args
        .get(1)
        .filter(|a| !a.starts_with("--"))
        .ok_or("replay needs a recording: downrange replay <file.mcap>")?;
    let log = std::env::temp_dir().join(format!("downranged-replay-{}.log", std::process::id()));
    let mut d = Command::new(&downranged);
    d.arg("replay").arg(file).stderr(log_file(&log)?);
    if let Some(s) = value(args, "--speed") {
        d.arg("--speed").arg(s);
    }
    let control = std::env::temp_dir().join(format!("downrange-replay-{}.ctl", std::process::id()));
    let _ = std::fs::remove_file(&control);
    d.env("DOWNRANGE_REPLAY_CONTROL", &control);
    let stop_file = std::env::temp_dir().join(format!("downranged-stop-{}", std::process::id()));
    let _ = std::fs::remove_file(&stop_file);
    d.arg("--stop-file").arg(&stop_file);
    let mut kids = Kids(Vec::new(), Some(stop_file));
    kids.spawn("downranged", &mut d)?;
    wait_for_daemon(&mut kids, &log)?;
    println!("Replaying {file}. Close the window or press Ctrl-C to stop.");
    kids.spawn("downrange-ui", Command::new(ui).env("DOWNRANGE_REPLAY_CONTROL", &control))?;
    wait_for_window_or_ctrl_c(&mut kids, stop);
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if has(&args, "--version") || has(&args, "-V") {
        println!("{}", downrange_core::version::banner("downrange"));
        return;
    }
    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = stop.clone();
        let _ = ctrlc::set_handler(move || stop.store(true, Relaxed));
    }
    let result = match args.first().map(String::as_str) {
        Some("demo") => demo(&args, &stop),
        Some("run") => run(&args, &stop),
        Some("replay") => replay(&args, &stop),
        Some("import") => pass_through("import", &args),
        Some("web") => pass_through("web", &args),
        Some("open") => open(&args, &stop),
        Some("new") => new_workspace(&args),
        Some("update") => {
            let mut forwarded = vec!["update".to_string()];
            forwarded.extend(args.iter().skip(1).cloned());
            if forwarded.len() == 1 {
                forwarded.push("check".into());
            }
            match sibling("downrange-update") {
                Ok(p) => match Command::new(p).args(&forwarded[1..]).status() {
                    Ok(st) if st.success() => Ok(()),
                    Ok(st) => std::process::exit(st.code().unwrap_or(1)),
                    Err(e) => Err(format!("cannot start downrange-update: {e}")),
                },
                Err(e) => Err(e),
            }
        }
        Some("home") | None => home(),
        _ => {
            print!("{USAGE}");
            return;
        }
    };
    if let Err(e) = result {
        eprintln!("downrange: {e}");
        std::process::exit(1);
    }
}
