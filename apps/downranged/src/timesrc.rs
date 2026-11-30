//! A GPS receiver as a time source: `downranged run --gps-time <source>`.
//!
//! Reads NMEA from a serial device or a TCP port, works out how far this computer's clock is from
//! GPS UTC (`downrange_core::nmea`), puts that in the health every client gets, logs it when it
//! changes, and writes it into the recording. Frames are still stamped with this computer's clock:
//! the offset says how to correct those stamps, it doesn't change them.

use crate::Stats;
use downrange_core::ipc::{TIME_GPS, TIME_GPS_WAITING};
use downrange_core::nmea::Tracker;
use std::io::{self, BufRead, BufReader, Read};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Duration;
use web_time::{Instant, SystemTime, UNIX_EPOCH};

/// No usable sentence for this long and the source counts as waiting again.
pub const STALE_NS: u64 = 3_000_000_000;

/// Where the sentences come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// A serial device, set to `baud` first if given.
    Serial { device: String, baud: Option<u32> },
    /// Raw NMEA lines on a TCP port, as a receiver's network output or `gpspipe -r | nc -l` gives.
    Tcp(String),
}

impl Source {
    /// `tcp:<host:port>`, or a serial device path. `baud` is `--gps-baud`.
    pub fn parse(spec: &str, baud: Option<&str>) -> Result<Source, String> {
        let baud = baud.map(|b| b.parse::<u32>().map_err(|_| format!("bad --gps-baud '{b}'"))).transpose()?;
        match spec.strip_prefix("tcp:") {
            Some(addr) if addr.contains(':') => Ok(Source::Tcp(addr.to_string())),
            Some(_) => Err(format!("--gps-time {spec}: give tcp:<host>:<port>")),
            None if spec.is_empty() => Err("--gps-time needs a serial device or tcp:<host>:<port>".into()),
            None => Ok(Source::Serial {
                device: spec.to_string(),
                baud,
            }),
        }
    }

    /// For logs, the UI and the recording.
    pub fn describe(&self) -> String {
        match self {
            Source::Serial { device, .. } => format!("GPS NMEA on {device}"),
            Source::Tcp(a) => format!("GPS NMEA from tcp:{a}"),
        }
    }

    fn open(&self) -> io::Result<Box<dyn Read + Send>> {
        match self {
            Source::Serial { device, baud } => {
                if let Some(b) = baud {
                    let flag = if cfg!(target_os = "macos") { "-f" } else { "-F" };
                    let ok = std::process::Command::new("stty")
                        .args([flag, device, &b.to_string(), "raw", "-echo"])
                        .status()
                        .is_ok_and(|s| s.success());
                    if !ok {
                        return Err(io::Error::other(format!(
                            "stty could not set {device} to {b} baud. Set it yourself and leave --gps-baud off."
                        )));
                    }
                }
                Ok(Box::new(std::fs::File::open(device)?))
            }
            Source::Tcp(a) => {
                let addr = std::net::ToSocketAddrs::to_socket_addrs(a)?
                    .next()
                    .ok_or_else(|| io::Error::other(format!("{a} does not resolve")))?;
                let s = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
                s.set_read_timeout(Some(Duration::from_millis(500)))?;
                Ok(Box::new(s))
            }
        }
    }
}

fn wall_us() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_micros() as i64)
}

/// What the recorder writes and the log says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub state: &'static str,
    pub offset_us: Option<i64>,
}

/// Reads lines from `r` until it ends, fails or `stop` is set, updating `stats`.
/// `clock` is the host wall clock in microseconds; a test passes its own.
pub fn follow(
    r: impl Read,
    tracker: &mut Tracker,
    stats: &Stats,
    stop: &AtomicBool,
    start: Instant,
    clock: &mut dyn FnMut() -> i64,
    mut on_change: impl FnMut(Note),
) -> io::Result<()> {
    let mut r = BufReader::new(r);
    let mut buf = Vec::new();
    let mut last_logged: Option<i64> = None;
    loop {
        if stop.load(Relaxed) {
            return Ok(());
        }
        buf.clear();
        match r.read_until(b'\n', &mut buf) {
            Ok(0) => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the GPS source closed")),
            Ok(_) => {}
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                // A timed-out read may have kept a partial line in buf; it's dropped, the next line is whole.
                continue;
            }
            Err(e) => return Err(e),
        }
        let host = clock();
        // Bytes, not text: a noisy line must not end the run.
        let line = String::from_utf8_lossy(&buf);
        let before = tracker.bad;
        if tracker.line(&line, host) {
            let est = tracker.estimate().expect("a good line gives an estimate");
            stats.time_offset_us.store(est.offset_us as u64, Relaxed);
            stats.time_last_mono_ns.store((start.elapsed().as_nanos() as u64).max(1), Relaxed);
            let was = stats.time_source.swap(TIME_GPS, Relaxed);
            // Say so on the first fix, and when the offset moves by more than 10 ms.
            if was != TIME_GPS || last_logged.is_none_or(|l| (l - est.offset_us).abs() > 10_000) {
                last_logged = Some(est.offset_us);
                on_change(Note {
                    state: "gps",
                    offset_us: Some(est.offset_us),
                });
            }
        } else if stats.time_source.load(Relaxed) == TIME_GPS && tracker.no_fix > 0 && tracker.estimate().is_some() {
            // Fix lost: the receiver keeps talking but says its time isn't valid.
            let host_now = start.elapsed().as_nanos() as u64;
            if host_now.saturating_sub(stats.time_last_mono_ns.load(Relaxed)) > STALE_NS {
                tracker.reset();
                stats.time_source.store(TIME_GPS_WAITING, Relaxed);
                last_logged = None;
                on_change(Note {
                    state: "waiting",
                    offset_us: None,
                });
            }
        }
        if tracker.bad > before {
            stats.time_bad.fetch_add(tracker.bad - before, Relaxed);
        }
    }
}

/// Start following `src` on its own thread. Reconnects every 2 s after a failure.
/// The thread isn't joined on shutdown: a blocked serial read can't be interrupted.
pub fn start(src: Source, stats: Arc<Stats>, stop: Arc<AtomicBool>, start: Instant) -> io::Result<()> {
    stats.time_source.store(TIME_GPS_WAITING, Relaxed);
    let what = src.describe();
    std::thread::Builder::new().name("downrange-gps-time".into()).spawn(move || {
        let mut tracker = Tracker::default();
        let mut said_error = false;
        while !stop.load(Relaxed) {
            let r = src.open().and_then(|r| {
                crate::log("info", "time_source_connected", serde_json::json!({ "source": what }));
                said_error = false;
                follow(r, &mut tracker, &stats, &stop, start, &mut wall_us, |n| {
                    crate::log(
                        "info",
                        "time_source",
                        serde_json::json!({ "source": what, "state": n.state, "offset_ms": n.offset_us.map(|o| o as f64 / 1e3) }),
                    )
                })
            });
            if let Err(e) = r {
                if !said_error {
                    crate::log("warn", "time_source_lost", serde_json::json!({ "source": what, "detail": e.to_string() }));
                    said_error = true;
                }
                tracker.reset();
                stats.time_source.store(TIME_GPS_WAITING, Relaxed);
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    })?;
    Ok(())
}

/// What `downranged time` prints for a recording.
pub fn summary(notes: &[crate::record::TimeNote], first_rx_wall_ns: Option<u64>) -> String {
    let utc = |ns: u64| {
        let s = (ns / 1_000_000_000) as i64;
        let (days, sod) = (s.div_euclid(86_400), s.rem_euclid(86_400));
        format!(
            "{} {:02}:{:02}:{:02}",
            downrange_core::calib::civil_from_days(days),
            sod / 3600,
            sod / 60 % 60,
            sod % 60
        )
    };
    if notes.is_empty() {
        return format!(
            "time: this computer's clock, uncorrected. No GPS time source was configured{}.\n",
            first_rx_wall_ns.map_or(String::new(), |t| format!(" (first frame {} by that clock)", utc(t)))
        );
    }
    let mut out = format!("time source: {}\n", notes[0].source);
    let offs: Vec<i64> = notes.iter().filter_map(|n| n.offset_us).collect();
    match (offs.iter().min(), offs.iter().max()) {
        (Some(lo), Some(hi)) => out.push_str(&format!(
            "this computer minus GPS UTC: {:+.1} ms to {:+.1} ms over {} notes. Positive: this computer was ahead.\n",
            *lo as f64 / 1e3,
            *hi as f64 / 1e3,
            offs.len()
        )),
        _ => out.push_str("the GPS never had a fix: times are this computer's clock, uncorrected.\n"),
    }
    out.push_str("by this computer's clock, UTC:\n");
    for n in notes {
        match n.offset_us {
            Some(o) => out.push_str(&format!("  {}  {:+.1} ms\n", utc(n.wall_ns), o as f64 / 1e3)),
            None => out.push_str(&format!("  {}  no fix\n", utc(n.wall_ns))),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cs(body: &str) -> String {
        format!("${body}*{:02X}\r\n", body.bytes().fold(0u8, |a, c| a ^ c))
    }

    #[test]
    fn sources_parse() {
        assert_eq!(
            Source::parse("/dev/ttyACM0", Some("9600")).unwrap(),
            Source::Serial {
                device: "/dev/ttyACM0".into(),
                baud: Some(9600)
            }
        );
        assert_eq!(Source::parse("tcp:127.0.0.1:10110", None).unwrap(), Source::Tcp("127.0.0.1:10110".into()));
        assert!(Source::parse("tcp:nowhere", None).is_err());
        assert!(Source::parse("/dev/x", Some("fast")).is_err());
    }

    #[test]
    fn a_stream_of_sentences_sets_the_offset_in_the_health() {
        let base = 1_795_955_696_000_000i64; // 2026-11-29 12:34:56 UTC
        let mut text = String::new();
        text.push_str("garbage line\r\n");
        for s in 56..60 {
            text.push_str(&cs(&format!("GPRMC,1234{s}.00,A,,,,,,,291126,,")));
        }
        // Each line arrives 1.5 s + 50 ms after its second: the host is 1.5 s ahead.
        let mut n = 0i64;
        let mut clock = move || {
            n += 1;
            base + (n - 2) * 1_000_000 + 1_550_000
        };
        let stats = Stats::default();
        let stop = AtomicBool::new(false);
        let mut notes = Vec::new();
        let mut t = Tracker::default();
        let e = follow(text.as_bytes(), &mut t, &stats, &stop, Instant::now(), &mut clock, |n| notes.push(n)).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::UnexpectedEof);
        let h = stats.health(Instant::now(), 1);
        assert_eq!(h.time_source, TIME_GPS);
        assert_eq!(h.time_offset_us as i64, 1_550_000);
        assert_eq!(h.time_bad, 1);
        assert!(h.time_age_ms < 1000);
        assert_eq!(
            notes,
            vec![Note {
                state: "gps",
                offset_us: Some(1_550_000)
            }]
        );
    }
}
