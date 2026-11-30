//! Reading camera frames, for the console's `camera` widget and for recording them with the
//! telemetry (`downranged run --camera`).
//!
//! A source is a file path, an image some other program keeps rewriting (for example
//! `ffmpeg -i rtsp://camera/stream -vf fps=10 -update 1 -y frame.jpg`), or `http://host:port/path`,
//! an MJPEG stream (multipart/x-mixed-replace) or a still image fetched again for every frame.
//! Frames stay encoded, as the camera sent them: nothing here decodes a picture.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
// std's Instant: a browser tab never runs a camera reader (it has no threads or sockets).
use std::time::{Duration, Instant, SystemTime};

/// Largest encoded frame accepted.
pub const MAX_ENCODED: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    File(String),
    Http { host: String, port: u16, path: String },
}

/// "http://host:port/path" to (host, port, path). Anything else is None.
pub fn parse_url(source: &str) -> Option<(String, u16, String)> {
    let rest = source.trim().strip_prefix("http://")?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if authority.is_empty() || authority.contains('@') || path.chars().any(|c| c.is_control() || c == ' ') {
        return None;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !h.ends_with(']') || h.starts_with('[') => (h, p.parse().ok()?),
        _ => (authority, 80),
    };
    Some((host.trim_matches(|c| c == '[' || c == ']').to_string(), port, path.to_string()))
}

impl Source {
    pub fn parse(source: &str) -> Result<Source, String> {
        let s = source.trim();
        if s.starts_with("http://") {
            let (host, port, path) = parse_url(s).ok_or("not a usable http:// address")?;
            Ok(Source::Http { host, port, path })
        } else if s.contains("://") {
            Err("only files and http:// streams are read. For RTSP or HTTPS, bridge with ffmpeg (docs/12-dashboards.md)".into())
        } else if s.is_empty() {
            Err("no camera source".into())
        } else {
            Ok(Source::File(s.to_string()))
        }
    }

    /// Whether every address the source reaches is this computer.
    pub fn is_local(&self) -> bool {
        match self {
            Source::File(_) => true,
            Source::Http { host, port, .. } => (host.as_str(), *port)
                .to_socket_addrs()
                .map(|mut a| a.all(|x| x.ip().is_loopback()))
                .unwrap_or(false),
        }
    }

    /// Read frames until `alive` says stop, reconnecting after a failure. Each frame, or why there
    /// is none, goes to `out`. At most one frame per `period` is passed on; the rest are dropped so
    /// the picture never falls behind the camera.
    pub fn follow(&self, period: Duration, alive: &dyn Fn() -> bool, out: &mut dyn FnMut(Result<Vec<u8>, String>)) {
        match self {
            Source::File(path) => file_loop(path, period, alive, out),
            Source::Http { host, port, path } => {
                while alive() {
                    if let Err(why) = http_once(host, *port, path, period, alive, out) {
                        out(Err(why));
                        std::thread::sleep(Duration::from_secs(2));
                    }
                }
            }
        }
    }
}

fn file_loop(path: &str, period: Duration, alive: &dyn Fn() -> bool, out: &mut dyn FnMut(Result<Vec<u8>, String>)) {
    let mut seen: Option<(SystemTime, u64)> = None;
    while alive() {
        match std::fs::metadata(path) {
            Err(e) => out(Err(format!("{path}: {e}"))),
            Ok(meta) => {
                let stamp = (meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), meta.len());
                if seen != Some(stamp) {
                    seen = Some(stamp);
                    if meta.len() as usize > MAX_ENCODED {
                        out(Err(format!("{path}: larger than {} MB", MAX_ENCODED / 1024 / 1024)));
                    } else {
                        // A writer may be half way through the file. The reader of `out` decides
                        // whether the bytes are a whole picture.
                        out(std::fs::read(path).map_err(|e| e.to_string()));
                    }
                }
            }
        }
        std::thread::sleep(period);
    }
}

/// One HTTP exchange. Returns when the stream ends or fails.
fn http_once(
    host: &str,
    port: u16,
    path: &str,
    period: Duration,
    alive: &dyn Fn() -> bool,
    out: &mut dyn FnMut(Result<Vec<u8>, String>),
) -> Result<(), String> {
    let addr = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("{host}: {e}"))?
        .next()
        .ok_or(format!("{host}: no address"))?;
    let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|e| format!("{host}:{port}: {e}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(3))).ok();
    let mut w = stream.try_clone().map_err(|e| e.to_string())?;
    write!(
        w,
        "GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nUser-Agent: downrange\r\nAccept: */*\r\nConnection: close\r\n\r\n"
    )
    .map_err(|e| e.to_string())?;
    let mut r = BufReader::new(stream.take(u64::MAX));
    let mut line = String::new();
    // Headers are read with a ceiling: a server that never sends a newline must not grow this string.
    Read::take(&mut r, 8192).read_line(&mut line).map_err(|e| e.to_string())?;
    if !line.contains(" 200") {
        return Err(format!("the camera answered: {}", line.trim().chars().take(60).collect::<String>()));
    }
    let (mut multipart, mut length) = (false, None);
    for _ in 0..64 {
        line.clear();
        if Read::take(&mut r, 8192).read_line(&mut line).map_err(|e| e.to_string())? == 0 || line.trim().is_empty() {
            break;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("content-type:") && lower.contains("multipart") {
            multipart = true;
        }
        if let Some(v) = lower.strip_prefix("content-length:") {
            length = v.trim().parse::<usize>().ok();
        }
    }
    if !multipart {
        // A still image. The caller asks again for the next one.
        let mut body = Vec::new();
        r.take(length.unwrap_or(MAX_ENCODED).min(MAX_ENCODED) as u64 + 1)
            .read_to_end(&mut body)
            .map_err(|e| e.to_string())?;
        if body.len() > MAX_ENCODED {
            return Err("a frame larger than 16 MB".into());
        }
        out(Ok(body));
        std::thread::sleep(period);
        return Ok(());
    }
    // MJPEG: find each JPEG by its start and end markers. That works whatever the part
    // headers look like, and they differ between cameras.
    let mut buf: Vec<u8> = Vec::with_capacity(256 * 1024);
    let mut chunk = [0u8; 16 * 1024];
    let mut last = Instant::now() - period;
    while alive() {
        let n = r.read(&mut chunk).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("the camera closed the stream".into());
        }
        buf.extend_from_slice(&chunk[..n]);
        while let Some(end) = next_jpeg(&mut buf)? {
            if last.elapsed() >= period {
                last = Instant::now();
                out(Ok(buf[..end].to_vec()));
            }
            buf.drain(..end);
        }
    }
    Ok(())
}

/// Drops bytes before the next JPEG start marker and returns where that JPEG ends, if all of it
/// is in `buf`.
fn next_jpeg(buf: &mut Vec<u8>) -> Result<Option<usize>, String> {
    let Some(start) = buf.windows(2).position(|w| w == [0xFF, 0xD8]) else {
        // Keep one byte in case a marker is split across reads.
        let keep = buf.len().saturating_sub(1);
        buf.drain(..keep);
        return Ok(None);
    };
    buf.drain(..start);
    match buf[2..].windows(2).position(|w| w == [0xFF, 0xD9]) {
        Some(end) => Ok(Some(2 + end + 2)),
        None if buf.len() > MAX_ENCODED => Err("a frame larger than 16 MB".into()),
        None => Ok(None),
    }
}

/// A JPEG starts FF D8 and ends FF D9. A PNG starts with its 8-byte signature.
pub fn looks_like_image(b: &[u8]) -> bool {
    (b.len() > 4 && b.starts_with(&[0xFF, 0xD8]) && b.ends_with(&[0xFF, 0xD9])) || b.starts_with(b"\x89PNG\r\n\x1a\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_and_camera_args() {
        assert_eq!(
            Source::parse("http://127.0.0.1:8080/stream").unwrap(),
            Source::Http {
                host: "127.0.0.1".into(),
                port: 8080,
                path: "/stream".into()
            }
        );
        assert!(Source::parse("rtsp://cam/1").is_err());
        assert_eq!(Source::parse(" frame.jpg ").unwrap(), Source::File("frame.jpg".into()));
        assert!(Source::parse("http://127.0.0.1:1/").unwrap().is_local());
    }

    #[test]
    fn jpegs_are_cut_out_of_a_stream() {
        let mut buf = b"--boundary\r\nContent-Type: image/jpeg\r\n\r\n\xFF\xD8abc\xFF\xD9\r\n--b\r\n\xFF\xD8de".to_vec();
        let end = next_jpeg(&mut buf).unwrap().unwrap();
        assert_eq!(&buf[..end], b"\xFF\xD8abc\xFF\xD9");
        assert!(looks_like_image(&buf[..end]));
        buf.drain(..end);
        assert_eq!(next_jpeg(&mut buf).unwrap(), None);
        assert!(buf.starts_with(b"\xFF\xD8de"));
        assert!(!looks_like_image(b"\xFF\xD8de"));
    }
}
