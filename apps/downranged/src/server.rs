//! TCP server: streams new samples, analysis results and health to each connected client.
//!
//! Each client gets its own thread and its own cursors. A lock is held only while
//! copying new data into that client's buffer. Socket writes happen after every
//! lock is released, so a slow or dead client can stall only itself.
//!
//! The server only binds loopback addresses (enforced in `Daemon::start_*`).
//! Nothing a client sends is ever read.

use std::io::{self, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use web_time::Instant;

use downrange_core::ipc::{encode_analysis, encode_hello, DataWriter, Health, Hello, PROTOCOL};
use downrange_core::store::ChannelStore;

use crate::analysis::AnalysisState;
use crate::{Options, Stats};

const MAX_CLIENTS: u64 = 8;
/// Samples per channel sent in one message. A client that is behind catches up over several messages.
const MAX_BLOCK: u64 = 16_384;
/// History sent to a client when it connects.
const BACKLOG: u64 = 65_536;
/// Soft cap on one message. Bounds the time a lock is held.
const MAX_MESSAGE_BYTES: usize = 8 << 20;

#[allow(clippy::too_many_arguments)]
pub(crate) fn start(
    addr: &str,
    source: &'static str,
    opts: &Options,
    store: Arc<Mutex<ChannelStore>>,
    analysis: Arc<Mutex<AnalysisState>>,
    stats: Arc<Stats>,
    stop: Arc<AtomicBool>,
    start: Instant,
    threads: &mut Vec<JoinHandle<()>>,
) -> io::Result<SocketAddr> {
    let listener = TcpListener::bind(addr)?;
    listener.set_nonblocking(true)?;
    let local = listener.local_addr()?;
    let hello = hello_for(source, &opts.mission, &analysis.lock().unwrap());
    let period = Duration::from_micros(1_000_000 / opts.client_hz.max(1) as u64);
    let queue = opts.queue;
    threads.push(crate::spawn("downrange-accept", move || {
        let mut clients: Vec<JoinHandle<()>> = Vec::new();
        while !stop.load(Relaxed) {
            match listener.accept() {
                Ok((stream, peer)) => {
                    if stats.clients.load(Relaxed) >= MAX_CLIENTS {
                        crate::log(
                            "warn",
                            "client_rejected",
                            serde_json::json!({ "peer": peer.to_string(), "reason": "too many clients" }),
                        );
                        continue;
                    }
                    stats.clients.fetch_add(1, Relaxed);
                    crate::log("info", "client_connected", serde_json::json!({ "peer": peer.to_string() }));
                    let stats_outer = stats.clone();
                    let (store, analysis, stats, stop, mut hello) = (store.clone(), analysis.clone(), stats.clone(), stop.clone(), hello.clone());
                    // Limits changed since the daemon started: a client connecting now is told
                    // the ones in force, not the ones in the mission file.
                    if let Some(now) = stats.limits_now.lock().unwrap().as_ref() {
                        for (c, spec) in hello.channels.iter_mut().zip(now) {
                            c.limit = *spec;
                        }
                    }
                    let spawned = crate::spawn("downrange-client", move || {
                        let why = client_loop(stream, &hello, &store, &analysis, &stats, &stop, start, period, queue);
                        stats.clients.fetch_sub(1, Relaxed);
                        crate::log(
                            "info",
                            "client_disconnected",
                            serde_json::json!({ "peer": peer.to_string(), "reason": why.err().map(|e| e.to_string()) }),
                        );
                    });
                    match spawned {
                        Ok(h) => clients.push(h),
                        Err(_) => {
                            stats_outer.clients.fetch_sub(1, Relaxed);
                        }
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(20)),
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
            clients.retain(|h| !h.is_finished());
        }
        for h in clients {
            let _ = h.join();
        }
    })?);
    Ok(local)
}

fn start_cursors(store: &ChannelStore) -> Vec<u64> {
    store.rings().map(|(_, r)| r.head().saturating_sub(BACKLOG).max(r.first())).collect()
}

/// Copy samples past each cursor into the message. Returns the number of blocks written.
fn write_blocks(w: &mut DataWriter<'_>, store: &ChannelStore, cursors: &mut [u64]) -> u16 {
    let mut bytes = 0usize;
    for (id, ring) in store.rings() {
        let cur = &mut cursors[id.0 as usize];
        if *cur >= ring.head() {
            continue;
        }
        if bytes > MAX_MESSAGE_BYTES {
            break;
        }
        let skipped = ring.first().saturating_sub(*cur);
        let from = (*cur).max(ring.first());
        let to = ring.head().min(from + MAX_BLOCK);
        let (first, chunks) = ring.range(from, to);
        w.block(id.0, first, skipped, &chunks);
        bytes += (to - from) as usize * 17;
        *cur = to;
    }
    w.blocks()
}

#[allow(clippy::too_many_arguments)]
fn client_loop(
    mut stream: TcpStream,
    hello: &Hello,
    store: &Mutex<ChannelStore>,
    analysis: &Mutex<AnalysisState>,
    stats: &Stats,
    stop: &AtomicBool,
    start: Instant,
    period: Duration,
    queue: usize,
) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_nodelay(true)?;
    // A client that does not read for 2 s is disconnected. It can reconnect.
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut buf = Vec::with_capacity(1 << 16);
    encode_hello(hello, &mut buf);
    stream.write_all(&buf)?;

    let mut client = Client::new(hello, &store.lock().unwrap(), &analysis.lock().unwrap());
    let mut next = Instant::now();
    while !stop.load(Relaxed) {
        buf.clear();
        client.next(&mut buf, &stats.health(start, queue), store, analysis, stats);
        stream.write_all(&buf)?;
        next += period;
        match next.checked_duration_since(Instant::now()) {
            Some(wait) => std::thread::sleep(wait),
            None => next = Instant::now(),
        }
    }
    Ok(())
}

/// What a client is told first: the mission, its channels, the analysis outputs to expect.
pub(crate) fn hello_for(source: &str, mission: &downrange_core::schema::Mission, analysis: &AnalysisState) -> Hello {
    Hello {
        protocol: PROTOCOL,
        mission: mission.name.clone(),
        channels: mission.channels.clone(),
        health_fields: Health::FIELDS.iter().map(|s| s.to_string()).collect(),
        source: source.into(),
        estimated: analysis.series_info.clone(),
        analysis: analysis.info.clone(),
        daemon_version: downrange_core::version::APP.into(),
    }
}

/// One client's place in the stream: what it has been sent of every channel, estimate,
/// prediction, event and limit change. The TCP server keeps one per connection. The in-tab
/// engine keeps one for the console in the same tab. Both send exactly these bytes.
pub(crate) struct Client {
    cursors: Vec<u64>,
    est_cursors: Vec<u64>,
    has_analysis: bool,
    pred_seq: u64,
    event_rev: u64,
    trans_seq: u64,
    alarm_seq: u64,
}

impl Client {
    pub(crate) fn new(hello: &Hello, store: &ChannelStore, analysis: &AnalysisState) -> Client {
        Client {
            cursors: start_cursors(store),
            est_cursors: start_cursors(&analysis.series),
            has_analysis: hello.analysis.is_some(),
            // A new client gets every event and transition, and the most recent predictions.
            pred_seq: analysis.next_prediction_seq.saturating_sub(64),
            event_rev: 0,
            trans_seq: 0,
            alarm_seq: 0,
        }
    }

    /// Append the next messages to `buf`: new samples with `health`, new estimates, analysis
    /// results and limit changes. Locks are held only while copying.
    pub(crate) fn next(&mut self, buf: &mut Vec<u8>, health: &Health, store: &Mutex<ChannelStore>, analysis: &Mutex<AnalysisState>, stats: &Stats) {
        {
            let s = store.lock().unwrap();
            let mut w = DataWriter::begin(buf, health);
            write_blocks(&mut w, &s, &mut self.cursors);
            w.finish();
        }
        if self.has_analysis {
            let a = analysis.lock().unwrap();
            let mark = buf.len();
            let mut w = DataWriter::begin_estimated(buf);
            let n = write_blocks(&mut w, &a.series, &mut self.est_cursors);
            w.finish();
            if n == 0 {
                buf.truncate(mark);
            }
            let update = a.update_since(self.pred_seq, self.event_rev, self.trans_seq);
            self.pred_seq = a.next_prediction_seq;
            self.event_rev = a.event_revision;
            self.trans_seq = a.transitions.len() as u64;
            drop(a);
            if !update.is_empty() {
                encode_analysis(&update, buf);
            }
        }
        // Limit state: sent on connect if anything is or was out of limits, then on every change.
        let book = stats.alarms.lock().unwrap();
        if book.seq != self.alarm_seq {
            let update = downrange_core::ipc::AlarmUpdate {
                seq: book.seq,
                active: book.active(),
                changes: book.since(self.alarm_seq).cloned().collect(),
            };
            self.alarm_seq = book.seq;
            drop(book);
            downrange_core::ipc::encode_alarms(&update, buf);
        }
    }
}
