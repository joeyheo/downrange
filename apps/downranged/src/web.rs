//! The browser console: a small HTTP server on a loopback address.
//!
//! It serves three files that are compiled into this program, the current session as JSON, a
//! one-way stream of new samples (server-sent events), and the CSV setup flow. It reads nothing
//! from the internet and the pages load nothing from it.
//!
//! What keeps it safe to leave running:
//! - it binds loopback addresses only, and there is no option to change that;
//! - a request whose Host header is not a loopback name is refused, so a web page on another
//!   site cannot reach it by pointing a host name at 127.0.0.1;
//! - anything that changes state needs a header a cross-site page cannot send;
//! - request sizes, connection count and read times are bounded;
//! - each browser tab has its own thread and write timeout. A stuck tab stalls only itself.
//!
//! Nothing a browser sends reaches a vehicle. There is no path for it.

use std::fmt::Write as _;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use web_time::Instant;

use downrange_core::schema::Mission;
use downrange_core::store::ChannelStore;

use crate::analysis::AnalysisState;
use crate::{import, Daemon, Options, Stats};

const INDEX: &str = include_str!("../web/index.html");
const APP_JS: &str = include_str!("../web/app.js");
const APP_CSS: &str = include_str!("../web/app.css");

const MAX_CONNECTIONS: u64 = 32;
const MAX_HEAD: usize = 16 << 10;
const MAX_JSON_BODY: usize = 8 << 20;
/// How often a browser is sent new samples.
const TICK: Duration = Duration::from_millis(100);
/// Samples of history sent to a tab when it connects, across all channels.
const BACKLOG_POINTS: u64 = 300_000;
/// Most samples of one channel sent in one tick. Above this the display stream is thinned.
const MAX_PER_TICK: u64 = 1000;

/// What a browser is looking at: one mission's live or replayed data.
pub struct Session {
    pub mission: Arc<Mission>,
    pub store: Arc<Mutex<ChannelStore>>,
    pub analysis: Arc<Mutex<AnalysisState>>,
    pub stats: Arc<Stats>,
    pub start: Instant,
    pub queue: usize,
    /// "live" or "replay".
    pub source: String,
    /// The layout file as JSON, or null.
    pub layout: serde_json::Value,
    /// Where the layout came from, or why the one asked for was not used.
    pub layout_note: String,
    /// Set when a replay has reached the end of its recording. None for a live session.
    pub ended: Option<Arc<AtomicBool>>,
}

impl Session {
    /// Use the layout file at `path`, or pages made from the channel list if there is none or
    /// it does not parse.
    pub fn set_layout(&mut self, path: Option<&Path>) {
        let made = || layout_json(&import::default_layout(&self.mission)).unwrap_or(serde_json::Value::Null);
        match path.map(|p| (p, std::fs::read_to_string(p))) {
            Some((p, Ok(text))) => match layout_json(&text) {
                Ok(v) => {
                    self.layout = v;
                    self.layout_note = format!("layout file {}", p.display());
                }
                Err(e) => {
                    self.layout = made();
                    self.layout_note = format!("{} does not parse ({e}). Showing pages made from the channel list.", p.display());
                }
            },
            Some((p, Err(e))) => {
                self.layout = made();
                self.layout_note = format!("cannot read {} ({e}). Showing pages made from the channel list.", p.display());
            }
            None => {
                self.layout = made();
                self.layout_note = "No layout file given. These pages were made from the channel list.".into();
            }
        }
    }
}

/// A layout file as JSON. Only checks that it is TOML: the browser ignores keys it does not know.
pub fn layout_json(text: &str) -> Result<serde_json::Value, String> {
    let v: toml::Value = toml::from_str(text).map_err(|e| e.to_string())?;
    serde_json::to_value(v).map_err(|e| e.to_string())
}

/// Shared between the listener, every browser tab and whoever started the server.
pub struct Hub {
    pub stop: Arc<AtomicBool>,
    generation: AtomicU64,
    session: Mutex<Option<Arc<Session>>>,
    /// Some: the setup flow is on and projects are written under this folder.
    projects: Option<PathBuf>,
    pending: Mutex<Option<(String, downrange_setup::csv::Table)>>,
    /// A daemon this hub started itself, for a project opened from the browser.
    owned: Mutex<Option<Daemon>>,
    project: Mutex<Option<PathBuf>>,
    connections: AtomicU64,
}

impl Hub {
    pub fn new(projects: Option<PathBuf>, stop: Arc<AtomicBool>) -> Arc<Hub> {
        Arc::new(Hub {
            stop,
            generation: AtomicU64::new(1),
            session: Mutex::new(None),
            projects,
            pending: Mutex::new(None),
            owned: Mutex::new(None),
            project: Mutex::new(None),
            connections: AtomicU64::new(0),
        })
    }

    /// Show this session. Tabs that are open reload.
    pub fn attach(&self, s: Session) {
        *self.session.lock().unwrap() = Some(Arc::new(s));
        self.generation.fetch_add(1, Relaxed);
    }

    fn current(&self) -> Option<Arc<Session>> {
        self.session.lock().unwrap().clone()
    }

    /// Stop a daemon this hub started. Call before exit so its recording is finished properly.
    pub fn shutdown(&self) {
        if let Some(d) = self.owned.lock().unwrap().take() {
            d.stop();
        }
    }

    /// Open a project folder: replay its recording if it has one (`live` false), or listen for
    /// live telemetry on the mission's UDP port and record it into the folder.
    pub fn open_project(&self, dir: &Path, live: bool) -> Result<(), String> {
        let mission_path = dir.join("mission.toml");
        let text = std::fs::read_to_string(&mission_path).map_err(|e| format!("cannot read {}: {e}", mission_path.display()))?;
        let mission = Arc::new(Mission::from_toml(&text).map_err(|e| format!("{}: {e}", mission_path.display()))?);
        let recording = dir.join("data.mcap");
        let replay = !live && recording.exists();
        // One at a time: the old one holds the UDP port.
        if let Some(d) = self.owned.lock().unwrap().take() {
            d.stop();
        }
        let mut opts = Options::new(mission.clone());
        opts.tcp = None;
        let daemon = if replay {
            Daemon::start_replay(&recording, opts, 1.0).map_err(|e| format!("cannot replay {}: {e}", recording.display()))?
        } else {
            let stamp = web_time::SystemTime::now()
                .duration_since(web_time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            opts.record = Some(dir.join(format!("live-{stamp}.mcap")));
            Daemon::start_live(opts).map_err(|e| format!("cannot start receiving on {}: {e}", mission.udp))?
        };
        let mut session = daemon.session(if replay { "replay" } else { "live" });
        let layout = dir.join("layout.toml");
        session.set_layout(layout.exists().then_some(layout.as_path()));
        *self.owned.lock().unwrap() = Some(daemon);
        *self.project.lock().unwrap() = Some(dir.to_path_buf());
        self.attach(session);
        Ok(())
    }
}

struct Request {
    method: String,
    path: String,
    query: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

fn loopback_name(host: &str) -> bool {
    let h = host.trim();
    let name = if let Some(rest) = h.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        h.rsplit_once(':')
            .map_or(h, |(n, port)| if port.chars().all(|c| c.is_ascii_digit()) { n } else { h })
    };
    matches!(name.to_ascii_lowercase().as_str(), "127.0.0.1" | "localhost" | "::1")
}

fn read_request(stream: &mut TcpStream, max_body: impl Fn(&str) -> usize) -> Result<Request, (u16, String)> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if buf.len() > MAX_HEAD {
            return Err((431, "request header too large".into()));
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Err((400, "connection closed before the request was complete".into())),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(_) => return Err((408, "timed out reading the request".into())),
        }
    };
    let head = std::str::from_utf8(&buf[..head_end]).map_err(|_| (400, "request header is not text".to_string()))?;
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or("").split(' ');
    let (method, target) = (first.next().unwrap_or("").to_string(), first.next().unwrap_or("").to_string());
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    let (path, query) = target
        .split_once('?')
        .map_or((target.clone(), String::new()), |(p, q)| (p.to_string(), q.to_string()));
    let mut req = Request {
        method,
        path,
        query,
        headers,
        body: buf[head_end + 4..].to_vec(),
    };
    if req.header("Transfer-Encoding").is_some() {
        return Err((411, "send a Content-Length".into()));
    }
    let len: usize = match req.header("Content-Length") {
        Some(v) => v.parse().map_err(|_| (400, "bad Content-Length".to_string()))?,
        None => 0,
    };
    let limit = max_body(&req.path);
    if len > limit {
        return Err((413, format!("body is {len} bytes; the limit here is {limit}")));
    }
    while req.body.len() < len {
        match stream.read(&mut chunk) {
            Ok(0) => return Err((400, "connection closed before the body was complete".into())),
            Ok(n) => req.body.extend_from_slice(&chunk[..n]),
            Err(_) => return Err((408, "timed out reading the body".into())),
        }
    }
    req.body.truncate(len);
    Ok(req)
}

fn respond(stream: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) -> io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        411 => "Length Required",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'self'; img-src 'self' data:\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)
}

fn json(stream: &mut TcpStream, status: u16, v: &serde_json::Value) -> io::Result<()> {
    respond(stream, status, "application/json", v.to_string().as_bytes())
}

fn error(stream: &mut TcpStream, status: u16, message: &str) -> io::Result<()> {
    json(stream, status, &serde_json::json!({ "error": message }))
}

fn session_json(hub: &Hub) -> serde_json::Value {
    let session = hub.current().map(|s| {
        serde_json::json!({
            "mission": s.mission.name,
            "source": s.source,
            "channels": s.mission.channels,
            "layout": s.layout,
            "layout_note": s.layout_note,
            "udp": s.mission.udp,
            "has_analysis": s.analysis.lock().unwrap().info.is_some(),
        })
    });
    let project = hub.project.lock().unwrap().clone();
    serde_json::json!({
        "version": downrange_core::version::APP,
        "generation": hub.generation.load(Relaxed),
        "setup": hub.projects.is_some(),
        "projects": hub.projects.as_ref().map(|p| p.display().to_string()),
        "project": project.as_ref().map(|p| p.display().to_string()),
        "project_has_recording": project.as_ref().is_some_and(|p| p.join("data.mcap").exists()),
        "session": session,
    })
}

fn push_num(out: &mut String, v: f64) {
    if v.is_finite() {
        let _ = write!(out, "{v}");
    } else {
        out.push_str("null");
    }
}

/// New samples past each cursor as `[[id,[t..],[v..]],..]`. Thins a channel that has more than
/// `MAX_PER_TICK` new samples by sending every k-th one and always the newest.
fn write_samples(out: &mut String, store: &ChannelStore, cursors: &mut [u64], most: u64) {
    out.push('[');
    let mut any = false;
    for (id, ring) in store.rings() {
        let cur = &mut cursors[id.0 as usize];
        let (from, to) = ((*cur).max(ring.first()), ring.head());
        if from >= to {
            continue;
        }
        *cur = to;
        let stride = (to - from).div_ceil(most).max(1);
        let (_, chunks) = ring.range(from, to);
        let (mut ts, mut vs) = (String::new(), String::new());
        let mut k = 0u64;
        let last = to - from - 1;
        for c in &chunks {
            for (t, v) in c.t.iter().zip(c.v) {
                if k.is_multiple_of(stride) || k == last {
                    if !ts.is_empty() {
                        ts.push(',');
                        vs.push(',');
                    }
                    let _ = write!(ts, "{t}");
                    push_num(&mut vs, *v);
                }
                k += 1;
            }
        }
        if any {
            out.push(',');
        }
        any = true;
        let _ = write!(out, "[{},[{ts}],[{vs}]]", id.0);
    }
    out.push(']');
}

fn stream_loop(mut stream: TcpStream, hub: &Hub, generation: u64) -> io::Result<()> {
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n")?;
    let Some(s) = hub.current().filter(|_| hub.generation.load(Relaxed) == generation) else {
        return stream.write_all(b"event: reload\ndata: {}\n\n");
    };
    let per_channel = (BACKLOG_POINTS / s.mission.channels.len().max(1) as u64).clamp(200, 6000);
    let mut cursors: Vec<u64> = s
        .store
        .lock()
        .unwrap()
        .rings()
        .map(|(_, r)| r.head().saturating_sub(per_channel).max(r.first()))
        .collect();
    let (mut alarm_seq, mut event_rev) = (0u64, 0u64);
    let mut last_health = Instant::now() - Duration::from_secs(5);
    let mut msg = String::with_capacity(1 << 16);
    let mut next = Instant::now();
    // The history a tab gets on connecting is sent whole. After that a channel is thinned.
    let mut most = per_channel.max(MAX_PER_TICK);
    while !hub.stop.load(Relaxed) {
        if hub.generation.load(Relaxed) != generation {
            return stream.write_all(b"event: reload\ndata: {}\n\n");
        }
        msg.clear();
        msg.push_str("data: {\"s\":");
        write_samples(&mut msg, &s.store.lock().unwrap(), &mut cursors, most);
        most = MAX_PER_TICK;
        if s.ended.as_ref().is_some_and(|e| e.load(Relaxed)) {
            msg.push_str(",\"ended\":true");
        }
        {
            let book = s.stats.alarms.lock().unwrap();
            if book.seq != alarm_seq {
                let changes: Vec<_> = book.since(alarm_seq).cloned().collect();
                alarm_seq = book.seq;
                let _ = write!(msg, ",\"al\":{}", serde_json::json!({ "active": book.active(), "changes": changes }));
            }
        }
        {
            let a = s.analysis.lock().unwrap();
            if a.event_revision != event_rev {
                event_rev = a.event_revision;
                let _ = write!(msg, ",\"ev\":{}", serde_json::to_string(&a.events).unwrap_or_else(|_| "[]".into()));
            }
        }
        if last_health.elapsed() >= Duration::from_millis(500) {
            last_health = Instant::now();
            let _ = write!(msg, ",\"h\":{}", crate::health_json(&s.stats.health(s.start, s.queue)));
        }
        msg.push_str("}\n\n");
        stream.write_all(msg.as_bytes())?;
        next += TICK;
        match next.checked_duration_since(Instant::now()) {
            Some(wait) => std::thread::sleep(wait),
            None => next = Instant::now(),
        }
    }
    Ok(())
}

fn percent_decode(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| b.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn free_dir(base: &Path, name: &str) -> PathBuf {
    let name = if name.is_empty() { "import" } else { name };
    let mut dir = base.join(name);
    let mut n = 2;
    while dir.exists() {
        dir = base.join(format!("{name}-{n}"));
        n += 1;
    }
    dir
}

fn post(hub: &Hub, req: &Request) -> Result<serde_json::Value, (u16, String)> {
    let Some(projects) = &hub.projects else {
        return Err((
            409,
            "Setup is off: this console is attached to a running daemon. Start `downrange web` to import a file.".into(),
        ));
    };
    match req.path.as_str() {
        "/api/import/analyze" => {
            let text = String::from_utf8_lossy(&req.body);
            let name: String = percent_decode(req.header("X-File-Name").unwrap_or("import.csv"))
                .chars()
                .filter(|c| !c.is_control() && !"/\\".contains(*c))
                .take(120)
                .collect();
            let a = import::analyze(&text, &name).map_err(|e| (400, e))?;
            let out = serde_json::json!({ "file": name, "proposal": a.proposal, "templates": a.offers, "preview": a.table.rows.iter().take(5).collect::<Vec<_>>(), "headers": a.table.headers });
            *hub.pending.lock().unwrap() = Some((name, a.table));
            Ok(out)
        }
        "/api/import/apply" => {
            #[derive(serde::Deserialize)]
            struct Apply {
                proposal: downrange_setup::infer::Proposal,
                #[serde(default)]
                pages: Vec<String>,
            }
            let apply: Apply = serde_json::from_slice(&req.body).map_err(|e| (400, format!("bad request: {e}")))?;
            let pending = hub.pending.lock().unwrap();
            let Some((file, table)) = pending.as_ref() else {
                return Err((409, "No file is waiting. Choose the file again.".into()));
            };
            if !downrange_setup::project::fits(&apply.proposal, table) {
                return Err((400, "the proposal does not match the file that was analysed".into()));
            }
            let mut p = apply.proposal;
            downrange_setup::project::tidy(&mut p);
            let dir = free_dir(projects, &p.name);
            let written = import::write_project(table, &p, &apply.pages, &dir, file).map_err(|e| (400, e))?;
            drop(pending);
            hub.open_project(&dir, false).map_err(|e| (400, e))?;
            Ok(serde_json::json!({ "written": written }))
        }
        "/api/project/replay" | "/api/project/live" => {
            let Some(dir) = hub.project.lock().unwrap().clone() else {
                return Err((409, "No project is open.".into()));
            };
            hub.open_project(&dir, req.path.ends_with("live")).map_err(|e| (400, e))?;
            Ok(serde_json::json!({ "ok": true }))
        }
        _ => Err((404, "not found".into())),
    }
}

fn handle(mut stream: TcpStream, hub: &Hub) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let limit = |path: &str| match path {
        "/api/import/analyze" => import::MAX_CSV_BYTES,
        p if p.starts_with("/api/") => MAX_JSON_BODY,
        _ => 0,
    };
    let req = match read_request(&mut stream, limit) {
        Ok(r) => r,
        Err((status, message)) => return error(&mut stream, status, &message),
    };
    if !req.header("Host").is_some_and(loopback_name) {
        return error(
            &mut stream,
            403,
            "This console only answers to a loopback address. Open http://127.0.0.1 with the port it printed.",
        );
    }
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") | ("GET", "/index.html") => respond(&mut stream, 200, "text/html; charset=utf-8", INDEX.as_bytes()),
        ("GET", "/app.js") => respond(&mut stream, 200, "text/javascript; charset=utf-8", APP_JS.as_bytes()),
        ("GET", "/app.css") => respond(&mut stream, 200, "text/css; charset=utf-8", APP_CSS.as_bytes()),
        ("GET", "/api/session") => json(&mut stream, 200, &session_json(hub)),
        ("GET", "/api/stream") => {
            let generation = req
                .query
                .split('&')
                .find_map(|kv| kv.strip_prefix("gen="))
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            stream_loop(stream, hub, generation)
        }
        ("POST", _) => {
            // A page on another site can't add this header without a preflight, which is never answered.
            if req.header("X-Downrange") != Some("1") || req.header("Origin").is_some_and(|o| !loopback_name(o.split("://").nth(1).unwrap_or(""))) {
                return error(&mut stream, 403, "refused: not sent by this console");
            }
            match post(hub, &req) {
                Ok(v) => json(&mut stream, 200, &v),
                Err((status, message)) => error(&mut stream, status, &message),
            }
        }
        ("GET", _) => error(&mut stream, 404, "not found"),
        _ => error(&mut stream, 405, "method not allowed"),
    }
}

/// Start serving on `addr`, which must be a loopback address. Port 0 picks a free port.
pub fn start(addr: &str, hub: Arc<Hub>) -> io::Result<(SocketAddr, JoinHandle<()>)> {
    let parsed: SocketAddr = addr
        .parse()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, format!("web address '{addr}': {e}")))?;
    if !parsed.ip().is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("refusing to serve the browser console on {addr}: it has no login, so only loopback addresses are allowed. For another computer, forward the port over SSH."),
        ));
    }
    let listener = TcpListener::bind(parsed)?;
    listener.set_nonblocking(true)?;
    let local = listener.local_addr()?;
    let handle = crate::spawn("downrange-web", move || {
        while !hub.stop.load(Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    if hub.connections.load(Relaxed) >= MAX_CONNECTIONS {
                        let _ = error(&mut stream, 503, "too many connections");
                        continue;
                    }
                    hub.connections.fetch_add(1, Relaxed);
                    let h = hub.clone();
                    let spawned = crate::spawn("downrange-web-conn", move || {
                        let _ = handle(stream, &h);
                        h.connections.fetch_sub(1, Relaxed);
                    });
                    if spawned.is_err() {
                        hub.connections.fetch_sub(1, Relaxed);
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(15)),
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
    })?;
    Ok((local, handle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_loopback_names_pass() {
        for ok in ["127.0.0.1", "127.0.0.1:48622", "localhost:8080", "LOCALHOST", "[::1]:9", "[::1]"] {
            assert!(loopback_name(ok), "{ok}");
        }
        for bad in [
            "evil.example",
            "127.0.0.1.evil.example",
            "evil.example:80",
            "192.168.1.5:48622",
            "",
            "localhost.evil.example",
        ] {
            assert!(!loopback_name(bad), "{bad}");
        }
    }

    #[test]
    fn samples_are_thinned_but_the_newest_is_always_sent() {
        let mut store = ChannelStore::new(2, 8192);
        for i in 0..5000 {
            store
                .ring_mut(downrange_core::ChannelId(0))
                .push(i, if i == 7 { f64::NAN } else { i as f64 }, 0);
        }
        store.ring_mut(downrange_core::ChannelId(1)).push(1, 2.5, 0);
        let mut cursors = vec![0, 0];
        let mut out = String::new();
        write_samples(&mut out, &store, &mut cursors, 1000);
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        let ch0 = &v[0];
        assert_eq!(ch0[0], 0);
        let ts = ch0[1].as_array().unwrap();
        assert_eq!(ts.len(), 1001);
        assert_eq!(ts.last().unwrap(), 4999);
        assert_eq!(v[1], serde_json::json!([1, [1], [2.5]]));
        assert_eq!(cursors, [5000, 1]);
        // Nothing new: an empty list, and NaN goes out as null.
        out.clear();
        write_samples(&mut out, &store, &mut cursors, 1000);
        assert_eq!(out, "[]");
        out.clear();
        store.ring_mut(downrange_core::ChannelId(1)).push(2, f64::NAN, 0);
        let mut c2 = vec![5000, 1];
        write_samples(&mut out, &store, &mut c2, 1000);
        assert_eq!(out, "[[1,[2],[null]]]");
    }
}
