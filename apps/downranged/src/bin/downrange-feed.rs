//! downrange-feed: read lines of text, or what a ground device sends, and send it to the daemon
//! as frames.
//!
//! The mission file says how each packet is packed. This reads values by name from CSV or JSON
//! lines and packs them that way, so the sender only has to print text. With --device it reads a
//! device's own format instead, into the mission that comes with the device. It is its own
//! process: whatever the input does, the daemon keeps running.

use std::io::{BufRead, BufReader, Read};
use std::net::{TcpStream, UdpSocket};
use std::time::{Duration, Instant};

use downrange_setup::devices::DeviceFeed;
use downrange_setup::feed::{Encoder, Format, LineFeed};

const USAGE: &str = "\
downrange-feed: send text lines to a Downrange daemon

  your-program | downrange-feed --mission <mission.toml> [options]
  downrange-feed --device <device> --tcp <host:port>|--serial <device> [--callsign <call>]
  downrange-feed --modbus <host[:port]> --mission <mission.toml> --register AIN0=<field> ...

ground devices (--device), each with its own mission; --mission is then optional
  aprs                   a GPS tracker sending APRS, through a KISS TNC: Dire Wolf on
                         --tcp 127.0.0.1:8001, or a hardware TNC on --serial. Mission:
                         missions/gps-tracker.toml, layout templates/devices/gps-tracker.layout.toml
  altos                  an Altus Metrum flight computer (TeleMetrum v2+, TeleMega), through a
                         TeleDongle on --serial. Reads the dongle's TELEM lines. Mission:
                         missions/altus-metrum.toml, layout templates/devices/altus-metrum.layout.toml.
                         Downrange only listens and sends the dongle no commands, so the
                         dongle has to be tuned and monitoring already. Not yet tried with a
                         real TeleDongle
  --callsign <who>       take readings from this sender only: an APRS callsign with SSID, like
                         KD9XYZ-11, or an Altus Metrum serial number. Without it, everything
                         heard is taken; the counts list who was heard

CAN, from candump output, for a mission made by `downranged dbc`
  downrange-feed --candump <file|-> --mission <mission.toml> [--realtime]
                         candump -L or default output. - reads standard input, so on Linux
                         `candump -L can0 | downrange-feed --candump - --mission m.toml` is live.
                         --realtime replays a log file at the pace of its timestamps

Modbus TCP (a LabJack T-series, a PLC, a meter), polled; read only, nothing is written to it
  downrange-feed --modbus <host[:port]> --mission <mission.toml> --register <reg>=<field> ...
  --register <reg>=<field> a register and the field it fills. Repeat for more. <reg> is AIN<n>
                         (a LabJack analog input), <address>:<type> or hr<address>:<type>
                         (holding register), or ir<address>:<type> (input register). Types:
                         u16, i16, u32, i32, f32. Addresses are 0-based, as sent on the wire
  --poll-hz <n>          polls a second (default 10). Neighbouring registers share a request
  --unit <n>             Modbus unit id (default 1)
  --word-order swapped   32-bit values with the low word first, for devices that send them so
  --polls <n>            stop after this many polls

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
    if let Some(device) = value(&args, "--device") {
        return device_main(&args, &device);
    }
    if let Some(addr) = value(&args, "--modbus") {
        return modbus_main(&args, &addr);
    }
    if let Some(src) = value(&args, "--candump") {
        return candump_main(&args, &src);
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

/// --device: bytes from a ground device, through its decoder, into its mission's frames.
fn device_main(args: &[String], device: &str) -> Result<(), String> {
    let text = match value(args, "--mission") {
        Some(p) => Some(std::fs::read_to_string(&p).map_err(|e| format!("cannot read {p}: {e}"))?),
        None => None,
    };
    let mut feed = DeviceFeed::new(device, text.as_deref(), value(args, "--callsign"))?;
    let d = downrange_setup::devices::device(device).expect("DeviceFeed checked it");
    let mission = downrange_core::schema::Mission::from_toml(text.as_deref().unwrap_or(d.mission)).map_err(|e| e.to_string())?;
    let to = value(args, "--to").unwrap_or_else(|| mission.udp.clone());
    let out = UdpSocket::bind("127.0.0.1:0").map_err(|e| format!("cannot open a UDP socket: {e}"))?;
    out.connect(&to).map_err(|e| format!("cannot send to {to}: {e}"))?;
    let mut input: Box<dyn Read> = if let Some(addr) = value(args, "--tcp") {
        Box::new(TcpStream::connect(&addr).map_err(|e| format!("cannot connect to {addr}: {e}. Is Dire Wolf running?"))?)
    } else if let Some(dev) = value(args, "--serial") {
        open_serial(&dev, value(args, "--baud"))?
    } else if let Some(path) = value(args, "--file") {
        Box::new(std::fs::File::open(&path).map_err(|e| format!("cannot open {path}: {e}"))?)
    } else {
        return Err(format!(
            "--device {device} needs --tcp <host:port>, --serial <device> or --file <path>. Usually: {}",
            d.usual_address
        ));
    };
    eprintln!("downrange-feed: {} ({}), mission {}, sending to {to}", d.title, d.id, mission.name);
    let start = Instant::now();
    let mut last_report = Instant::now();
    let show = |feed: &DeviceFeed, when: &str| {
        let s = &feed.stats;
        let heard: Vec<String> = s.heard.iter().map(|(k, n)| format!("{k} ({n})")).collect();
        eprintln!(
            "downrange-feed {when}: {} bytes, {} readings, {} frames, {} from other senders, {} other messages. Heard: {}",
            s.bytes,
            s.readings,
            s.frames,
            s.ignored,
            s.other,
            if heard.is_empty() { "nobody yet".into() } else { heard.join(", ") }
        );
    };
    let mut buf = vec![0u8; 4096];
    loop {
        match input.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                feed.push(&buf[..n], start.elapsed().as_micros() as u64, |frame| {
                    let _ = out.send(frame);
                });
                if last_report.elapsed() >= Duration::from_secs(5) {
                    last_report = Instant::now();
                    show(&feed, "so far");
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => {
                show(&feed, "stopped");
                return Err(format!("reading the device failed: {e}"));
            }
        }
    }
    show(&feed, "done");
    Ok(())
}

/// --candump: candump output (a file, or - for standard input) to CAN datagrams for a mission
/// with `framing = "can"`. With --realtime, a log is replayed at the pace its timestamps say.
fn candump_main(args: &[String], src: &str) -> Result<(), String> {
    let mission_path = value(args, "--mission").ok_or("--candump needs --mission <file.toml>")?;
    let text = std::fs::read_to_string(&mission_path).map_err(|e| format!("cannot read {mission_path}: {e}"))?;
    let mission = downrange_core::schema::Mission::from_toml(&text).map_err(|e| format!("{mission_path}: {e}"))?;
    if mission.framing != downrange_core::schema::Framing::Can {
        return Err(format!(
            "{mission_path} doesn't have framing = \"can\". Make one from a DBC file with downranged dbc"
        ));
    }
    let to = value(args, "--to").unwrap_or_else(|| mission.udp.clone());
    let out = UdpSocket::bind("127.0.0.1:0").map_err(|e| format!("cannot open a UDP socket: {e}"))?;
    out.connect(&to).map_err(|e| format!("cannot send to {to}: {e}"))?;
    let realtime = args.iter().any(|a| a == "--realtime");
    let input: Box<dyn BufRead> = if src == "-" {
        Box::new(BufReader::new(std::io::stdin()))
    } else {
        Box::new(BufReader::new(std::fs::File::open(src).map_err(|e| format!("cannot open {src}: {e}"))?))
    };
    eprintln!("downrange-feed: candump from {src} to {to}, mission {}", mission.name);
    let (mut frames, mut sent, mut unknown, mut other) = (0u64, 0u64, 0u64, 0u64);
    let mut first: Option<(f64, Instant)> = None;
    for line in input.lines() {
        let line = line.map_err(|e| format!("reading {src}: {e}"))?;
        let Some((ts, id, data)) = downrange_setup::can::candump_line(&line) else {
            other += 1;
            continue;
        };
        frames += 1;
        if realtime {
            if let Some(t) = ts {
                let (t0, wall0) = *first.get_or_insert((t, Instant::now()));
                let due = wall0 + Duration::from_secs_f64((t - t0).max(0.0));
                if let Some(wait) = due.checked_duration_since(Instant::now()) {
                    std::thread::sleep(wait);
                }
            }
        }
        let dg = downrange_setup::can::datagram(id, &data);
        if mission.can_header(&dg).is_err() {
            unknown += 1;
        }
        // Sent either way: the daemon counts frames it can't decode, and records them raw.
        let _ = out.send(&dg);
        sent += 1;
    }
    eprintln!(
        "downrange-feed done: {frames} frames read, {sent} sent, {unknown} with an identifier or length the mission doesn't have, {other} other lines"
    );
    Ok(())
}

/// --modbus: poll registers on a Modbus TCP device and pack them into the mission's frames.
/// Reads only: function 3 and 4 requests, nothing that writes.
fn modbus_main(args: &[String], addr: &str) -> Result<(), String> {
    use downrange_setup::modbus::{parse_reg, Poller};
    let mission_path = value(args, "--mission").ok_or("--modbus needs --mission <file.toml>")?;
    let text = std::fs::read_to_string(&mission_path).map_err(|e| format!("cannot read {mission_path}: {e}"))?;
    let mission = downrange_core::schema::Mission::from_toml(&text).map_err(|e| format!("{mission_path}: {e}"))?;
    let mut enc = Encoder::from_mission(&text)?;
    let (mut regs, mut slots) = (Vec::new(), Vec::new());
    for (i, a) in args.iter().enumerate() {
        if a == "--register" {
            let spec = args.get(i + 1).ok_or("--register needs <register>=<field>")?;
            let (reg, field) = spec
                .split_once('=')
                .ok_or(format!("--register {spec}: use <register>=<field>, e.g. AIN0=stand.pc"))?;
            regs.push(parse_reg(reg)?);
            slots.push(enc.slot(field).ok_or(format!("--register {spec}: the mission has no field {field}"))?);
        }
    }
    if regs.is_empty() {
        return Err("--modbus needs at least one --register <register>=<field>, e.g. --register AIN0=stand.pc".into());
    }
    let hz: f64 = value(args, "--poll-hz").map_or(Ok(10.0), |v| v.parse().map_err(|_| format!("--poll-hz {v}: not a number")))?;
    if !(0.01..=1000.0).contains(&hz) {
        return Err("--poll-hz is between 0.01 and 1000".into());
    }
    let unit: u8 = value(args, "--unit").map_or(Ok(1), |v| v.parse().map_err(|_| format!("--unit {v}: 0 to 255")))?;
    let swapped = match value(args, "--word-order").as_deref() {
        None | Some("big") => false,
        Some("swapped") => true,
        Some(o) => return Err(format!("--word-order {o}: big (the default) or swapped")),
    };
    let limit: Option<u64> = value(args, "--polls")
        .map(|v| v.parse().map_err(|_| format!("--polls {v}: a whole number")))
        .transpose()?;
    let addr = if addr.contains(':') { addr.to_string() } else { format!("{addr}:502") };
    let to = value(args, "--to").unwrap_or_else(|| mission.udp.clone());
    let out = UdpSocket::bind("127.0.0.1:0").map_err(|e| format!("cannot open a UDP socket: {e}"))?;
    out.connect(&to).map_err(|e| format!("cannot send to {to}: {e}"))?;
    let mut poller = Poller::new(regs, unit, swapped);
    eprintln!(
        "downrange-feed: polling {addr} (unit {unit}) at {hz} Hz, {} registers in {} requests a poll, mission {}, sending to {to}",
        poller.regs.len(),
        poller.requests_per_poll(),
        mission.name
    );
    let period = Duration::from_secs_f64(1.0 / hz);
    let start = Instant::now();
    let (mut frames, mut late, mut reconnects, mut last_error) = (0u64, 0u64, 0u64, String::new());
    let mut last_report = Instant::now();
    let show = |p: &Poller, frames: u64, late: u64, reconnects: u64, last_error: &str, when: &str| {
        let s = &p.stats;
        eprintln!(
            "downrange-feed {when}: {} polls, {} requests, {frames} frames, {} exceptions, {late} polls late, {reconnects} reconnects{}{}",
            s.polls,
            s.requests,
            s.exceptions,
            if s.last_exception.is_empty() {
                String::new()
            } else {
                format!(". Last exception: {}", s.last_exception)
            },
            if last_error.is_empty() {
                String::new()
            } else {
                format!(". Last error: {last_error}")
            }
        );
    };
    let mut next = Instant::now();
    'outer: loop {
        let sock_addr = std::net::ToSocketAddrs::to_socket_addrs(&addr.as_str())
            .map_err(|e| format!("{addr}: {e}"))?
            .next()
            .ok_or(format!("{addr}: no address"))?;
        let mut stream = match TcpStream::connect_timeout(&sock_addr, Duration::from_secs(3)) {
            Ok(s) => s,
            Err(e) => {
                if poller.stats.polls == 0 && reconnects == 0 {
                    return Err(format!("cannot connect to {addr}: {e}"));
                }
                last_error = format!("connecting: {e}");
                reconnects += 1;
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
        };
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(1).max(period)));
        loop {
            if limit.is_some_and(|n| poller.stats.polls >= n) {
                break 'outer;
            }
            let now = Instant::now();
            if next > now {
                std::thread::sleep(next - now);
            } else if now - next > period {
                late += 1;
                next = now;
            }
            next += period;
            match poller.poll(&mut stream) {
                Ok(vals) => {
                    let v: Vec<(usize, f64)> = vals.iter().zip(&slots).filter_map(|(x, s)| x.map(|x| (*s, x))).collect();
                    if !v.is_empty() {
                        enc.encode(start.elapsed().as_micros() as u64, &v, |b| {
                            frames += 1;
                            let _ = out.send(b);
                        });
                    }
                }
                Err(e) => {
                    last_error = e;
                    reconnects += 1;
                    show(&poller, frames, late, reconnects, &last_error, "reconnecting");
                    std::thread::sleep(Duration::from_secs(1));
                    continue 'outer;
                }
            }
            if last_report.elapsed() >= Duration::from_secs(5) {
                last_report = Instant::now();
                show(&poller, frames, late, reconnects, &last_error, "so far");
            }
        }
    }
    show(&poller, frames, late, reconnects, &last_error, "done");
    Ok(())
}

fn main() {
    if let Err(e) = real_main() {
        eprintln!("downrange-feed: {e}");
        std::process::exit(2);
    }
}
