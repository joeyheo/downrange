//! downrange-feed: read lines of text, send them to the daemon as frames.
//!
//! The mission file says how each packet is packed. This reads values by name from CSV or JSON
//! lines and packs them that way, so the sender only has to print text. It is its own process:
//! whatever the input does, the daemon keeps running.

use std::io::{BufRead, BufReader, Read};
use std::net::{TcpStream, UdpSocket};
use std::time::{Duration, Instant};

use downrange_setup::feed::{Encoder, Format, LineFeed};

const USAGE: &str = "\
downrange-feed: send text lines to a Downrange daemon

  your-program | downrange-feed --mission <mission.toml> [options]

where the lines come from (default: standard input)
  --file <path>          a file. With --follow, keep reading as it grows (like tail -f)
  --tcp <host:port>      connect to a TCP server that prints lines
  --udp <addr:port>      listen for UDP datagrams, one or more lines each
  --serial <device>      a serial device, for example /dev/tty.usbmodem101 or /dev/ttyACM0
  --baud <n>             set the serial speed first (runs `stty`; macOS and Linux only)

what the lines are
  --format csv|json|kv   csv (default): the first line names the columns. json: one object a
                         line. kv: name=value pairs, as in `t=120 pc=310.2 state=FIRE`
  --map <name>=<field>   a name in your text, and the field it is. Repeat for more. For when
                         you can't change what the sender prints
  --columns a,b,c        csv with no header line: these are the column names
  --time <name>:<unit>   the column or key holding time, and its unit: s, ms, us, ns or min.
                         Without it, each line is stamped with this program's clock.

where the frames go
  --to <addr:port>       default: the mission file's [link] udp address

Columns are matched to fields by name: \"packet.field\", or just \"field\" when only one packet
has it. A line that can't be read is counted and skipped. Counts are printed every 5 seconds
and at the end. Serial input has not been tried on real hardware yet.
";

fn value(args: &[String], flag: &str) -> Option<String> {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
}

fn open_serial(device: &str, baud: Option<String>) -> Result<Box<dyn Read>, String> {
    if let Some(b) = baud {
        b.parse::<u32>().map_err(|_| "bad --baud")?;
        // stty names its device flag differently on macOS and Linux.
        let flag = if cfg!(target_os = "macos") { "-f" } else { "-F" };
        let status = std::process::Command::new("stty").args([flag, device, &b, "raw", "-echo"]).status();
        match status {
            Ok(s) if s.success() => {}
            Ok(s) => {
                return Err(format!(
                    "stty could not set {device} to {b} baud (exit {s}). Set it yourself and leave --baud off."
                ))
            }
            Err(e) => return Err(format!("cannot run stty to set the speed ({e}). Set it yourself and leave --baud off.")),
        }
    }
    Ok(Box::new(std::fs::File::open(device).map_err(|e| format!("cannot open {device}: {e}"))?))
}

fn report(feed: &LineFeed, why: &str) {
    let s = &feed.stats;
    eprintln!(
        "downrange-feed {why}: {} lines, {} frames sent, {} lines unreadable, {} values unreadable{}",
        s.lines,
        s.frames,
        s.bad_lines,
        s.bad_values,
        if s.unknown.is_empty() {
            String::new()
        } else {
            format!(", no field for: {}", s.unknown.join(", "))
        }
    );
}

fn real_main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") || args.is_empty() {
        print!("{USAGE}");
        return Ok(());
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("{}", downrange_core::version::banner("downrange-feed"));
        return Ok(());
    }
    let mission_path = value(&args, "--mission").ok_or(format!("no --mission <file.toml> given\n\n{USAGE}"))?;
    let text = std::fs::read_to_string(&mission_path).map_err(|e| format!("cannot read {mission_path}: {e}"))?;
    let mission = downrange_core::schema::Mission::from_toml(&text).map_err(|e| format!("{mission_path}: {e}"))?;
    let enc = Encoder::from_mission(&text)?;
    let format = match value(&args, "--format").as_deref() {
        None | Some("csv") => Format::Csv,
        Some("json") | Some("jsonl") => Format::Json,
        Some("kv") => Format::Kv,
        Some(other) => return Err(format!("--format {other}: use csv, json or kv")),
    };
    let time = value(&args, "--time");
    let time = match &time {
        Some(t) => Some(t.rsplit_once(':').ok_or("--time needs <name>:<unit>, for example time_ms:ms")?),
        None => None,
    };
    let mut feed = LineFeed::new(enc, format, time)?;
    // Before any header is read, so renamed columns are matched.
    for (i, a) in args.iter().enumerate() {
        if a == "--map" {
            let (from, to) = args
                .get(i + 1)
                .and_then(|m| m.split_once('='))
                .ok_or("--map needs <name in the text>=<packet.field>")?;
            feed.map(from, to)?;
        }
    }
    if let Some(cols) = value(&args, "--columns") {
        feed.set_columns(&cols.split(',').collect::<Vec<_>>());
    }
    let to = value(&args, "--to").unwrap_or_else(|| mission.udp.clone());
    let out = UdpSocket::bind("127.0.0.1:0").map_err(|e| format!("cannot open a UDP socket: {e}"))?;
    out.connect(&to).map_err(|e| format!("cannot send to {to}: {e}"))?;
    eprintln!("downrange-feed: mission {}, sending to {to}", mission.name);

    let start = Instant::now();
    let mut last_report = Instant::now();
    let mut handle = |line: &str, feed: &mut LineFeed| {
        feed.line(line, start.elapsed().as_micros() as u64, |frame| {
            let _ = out.send(frame);
        });
        if last_report.elapsed() >= Duration::from_secs(5) {
            last_report = Instant::now();
            report(feed, "so far");
        }
    };

    if let Some(addr) = value(&args, "--udp") {
        let sock = UdpSocket::bind(&addr).map_err(|e| format!("cannot listen on {addr}: {e}"))?;
        let mut buf = vec![0u8; 65_536];
        loop {
            let n = sock.recv(&mut buf).map_err(|e| format!("receive failed: {e}"))?;
            for line in String::from_utf8_lossy(&buf[..n]).lines() {
                handle(line, &mut feed);
            }
        }
    }
    let follow = args.iter().any(|a| a == "--follow");
    let input: Box<dyn Read> = if let Some(path) = value(&args, "--file") {
        Box::new(std::fs::File::open(&path).map_err(|e| format!("cannot open {path}: {e}"))?)
    } else if let Some(addr) = value(&args, "--tcp") {
        Box::new(TcpStream::connect(&addr).map_err(|e| format!("cannot connect to {addr}: {e}"))?)
    } else if let Some(device) = value(&args, "--serial") {
        open_serial(&device, value(&args, "--baud"))?
    } else {
        Box::new(std::io::stdin())
    };
    let mut reader = BufReader::new(input);
    let mut line = Vec::new();
    loop {
        // Bytes, not text: one bad byte from a noisy serial line must not end the run.
        match reader.read_until(b'\n', &mut line) {
            Ok(0) if follow => std::thread::sleep(Duration::from_millis(50)),
            Ok(0) => break,
            Ok(_) => {
                if line.ends_with(b"\n") || !follow {
                    handle(&String::from_utf8_lossy(&line), &mut feed);
                    line.clear();
                }
            }
            Err(e) => {
                report(&feed, "stopped");
                return Err(format!("reading input failed: {e}"));
            }
        }
    }
    report(&feed, "done");
    Ok(())
}

fn main() {
    if let Err(e) = real_main() {
        eprintln!("downrange-feed: {e}");
        std::process::exit(2);
    }
}
