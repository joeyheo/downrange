//! downranged: the headless half of Downrange.
//!
//! Threads and what each one owns:
//!
//! ```text
//! rx        owns the UDP socket. Stamps each datagram, hands a copy to the recorder
//!           queue and the decoder queue with try_send. Never blocks on disk, locks or clients.
//! recorder  owns the recording. Writes raw datagrams. Flushes and fsyncs on a timer.
//! decoder   owns the clock tracker, sequence tracker and digest. Validates, decodes, appends to the store.
//! analysis  owns the analysis module. Fed decoded samples in log order through a bounded queue.
//! server    owns the TCP listener. One thread per client, each with its own cursors.
//! ```
//!
//! Queues are bounded. When one is full the item is dropped at that queue and
//! counted. Each stage can fail or stall without stopping the ones before it:
//! a failed disk does not stop decoding, a failed analysis module does not stop
//! decoding or recording, a stalled client stops nothing.

pub mod analysis;
pub mod asrun;
pub mod calib;
pub mod fuzzing;
pub mod hotfire;
pub mod import;
pub mod monitor;
pub mod plugin;
pub mod record;
pub mod report;
pub mod require;
pub mod rocket;
pub mod server;
pub mod tab;
pub mod timesrc;
pub mod update;
pub mod video;
pub mod web;

use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
// The std types on a computer. In a browser tab, where std's clock panics, the browser's.
use web_time::{Instant, SystemTime, UNIX_EPOCH};

use downrange_core::clock::{ClockTracker, ClockVerdict};
use downrange_core::hist::Histogram;
use downrange_core::ipc::{Health, ANA_FAILED, ANA_OFF, ANA_ON, REC_FAILED, REC_OFF, REC_ON, TIME_GPS, TIME_GPS_WAITING};
use downrange_core::schema::{Framing, Mission};
use downrange_core::store::ChannelStore;
use downrange_core::wire::{self, Header, SeqStatus, SeqTracker, WireError, MAX_FRAME};
use downrange_core::{quality, ChannelId, Digest};

use analysis::{AnalysisState, Analyzer, Engine, Tap};

/// One received datagram with its receive timestamps. Fixed size: queues never allocate.
pub struct Frame {
    /// Nanoseconds since daemon start, monotonic clock, taken right after recv returned.
    pub rx_mono_ns: u64,
    /// Nanoseconds since the Unix epoch, wall clock, same instant.
    pub rx_wall_ns: u64,
    pub len: u16,
    pub data: [u8; MAX_FRAME],
}

impl Frame {
    pub fn bytes(&self) -> &[u8] {
        &self.data[..self.len as usize]
    }
}

macro_rules! counters {
    ($($name:ident),* $(,)?) => {
        #[derive(Default)]
        pub struct Stats {
            $(pub $name: AtomicU64,)*
            /// Limit state as of the last level change, for clients. Written by the decoder.
            pub alarms: Mutex<downrange_core::limits::AlarmBook>,
            /// Limits changed while running, waiting for the decoder to take them. The decoder
            /// owns the limit state, so a change goes through it and never around it.
            pub limits_new: Mutex<Option<Vec<Option<downrange_core::limits::LimitSpec>>>>,
            /// The limits in force after such a change, for clients that connect later.
            pub limits_now: Mutex<Option<Vec<Option<downrange_core::limits::LimitSpec>>>>,
        }
    };
}

counters! {
    rx_frames, rx_bytes, rx_oversize, rx_errors, last_rx_mono_ns,
    wire_errors, crc_errors, decode_errors, seq_lost, seq_late, seq_dup,
    decoded_frames, samples, late_samples,
    dec_dropped, dec_enq, dec_deq,
    rec_state, rec_frames, rec_bytes, rec_dropped, rec_errors, rec_enq, rec_deq, rec_sync_us,
    lat_p50_ns, lat_p95_ns, lat_p99_ns, lat_max_ns,
    ana_lat_p50_ns, ana_lat_p95_ns, ana_lat_p99_ns, ana_lat_max_ns,
    ana_exec_p50_ns, ana_exec_p95_ns, ana_exec_p99_ns, ana_exec_max_ns,
    clients, t_vehicle_us, digest,
    clock_epochs, clock_wraps, clock_drift_ppb, store_bytes, store_bytes_max, store_evicted,
    ana_state, ana_samples, ana_dropped, ana_enq, ana_deq, ana_events, ana_predictions, ana_digest, rec_segments,
    alarms_warn, alarms_alarm, alarm_changes, alarm_digest,
    time_source, time_offset_us, time_last_mono_ns, time_bad,
    cam_frames, cam_bytes, cam_dropped,
}

impl Stats {
    pub fn health(&self, start: Instant, queue_capacity: usize) -> Health {
        let now_ns = start.elapsed().as_nanos() as u64;
        let g = |a: &AtomicU64| a.load(Relaxed);
        let rx_frames = g(&self.rx_frames);
        Health {
            uptime_ms: now_ns / 1_000_000,
            rx_frames,
            rx_bytes: g(&self.rx_bytes),
            rx_oversize: g(&self.rx_oversize),
            rx_age_ms: if rx_frames == 0 {
                u64::MAX
            } else {
                now_ns.saturating_sub(g(&self.last_rx_mono_ns)) / 1_000_000
            },
            rx_errors: g(&self.rx_errors),
            wire_errors: g(&self.wire_errors),
            crc_errors: g(&self.crc_errors),
            decode_errors: g(&self.decode_errors),
            seq_lost: g(&self.seq_lost),
            seq_late: g(&self.seq_late),
            seq_dup: g(&self.seq_dup),
            decoded_frames: g(&self.decoded_frames),
            samples: g(&self.samples),
            late_samples: g(&self.late_samples),
            dec_dropped: g(&self.dec_dropped),
            dec_queue: g(&self.dec_enq).saturating_sub(g(&self.dec_deq)),
            rec_state: g(&self.rec_state),
            rec_frames: g(&self.rec_frames),
            rec_bytes: g(&self.rec_bytes),
            rec_dropped: g(&self.rec_dropped),
            rec_errors: g(&self.rec_errors),
            rec_queue: g(&self.rec_enq).saturating_sub(g(&self.rec_deq)),
            rec_sync_us: g(&self.rec_sync_us),
            queue_capacity: queue_capacity as u64,
            lat_p50_ns: g(&self.lat_p50_ns),
            lat_p99_ns: g(&self.lat_p99_ns),
            lat_max_ns: g(&self.lat_max_ns),
            lat_p95_ns: g(&self.lat_p95_ns),
            ana_lat_p50_ns: g(&self.ana_lat_p50_ns),
            ana_lat_p95_ns: g(&self.ana_lat_p95_ns),
            ana_lat_p99_ns: g(&self.ana_lat_p99_ns),
            ana_lat_max_ns: g(&self.ana_lat_max_ns),
            ana_exec_p50_ns: g(&self.ana_exec_p50_ns),
            ana_exec_p95_ns: g(&self.ana_exec_p95_ns),
            ana_exec_p99_ns: g(&self.ana_exec_p99_ns),
            ana_exec_max_ns: g(&self.ana_exec_max_ns),
            clients: g(&self.clients),
            t_vehicle_us: g(&self.t_vehicle_us),
            clock_epochs: g(&self.clock_epochs),
            clock_wraps: g(&self.clock_wraps),
            clock_drift_ppb: g(&self.clock_drift_ppb),
            store_bytes: g(&self.store_bytes),
            store_bytes_max: g(&self.store_bytes_max),
            store_evicted: g(&self.store_evicted),
            ana_state: g(&self.ana_state),
            ana_samples: g(&self.ana_samples),
            ana_dropped: g(&self.ana_dropped),
            ana_queue: g(&self.ana_enq).saturating_sub(g(&self.ana_deq)),
            ana_events: g(&self.ana_events),
            ana_predictions: g(&self.ana_predictions),
            alarms_warn: g(&self.alarms_warn),
            alarms_alarm: g(&self.alarms_alarm),
            alarm_changes: g(&self.alarm_changes),
            rec_segments: g(&self.rec_segments),
            time_source: match g(&self.time_source) {
                TIME_GPS if now_ns.saturating_sub(g(&self.time_last_mono_ns)) > timesrc::STALE_NS => TIME_GPS_WAITING,
                s => s,
            },
            time_offset_us: g(&self.time_offset_us),
            time_age_ms: match g(&self.time_last_mono_ns) {
                0 => u64::MAX,
                t => now_ns.saturating_sub(t) / 1_000_000,
            },
            time_bad: g(&self.time_bad),
            cam_frames: g(&self.cam_frames),
            cam_dropped: g(&self.cam_dropped),
        }
    }
}

struct HeldFrame {
    header: Header,
    payload: Vec<u8>,
}

/// The decode path. Live, replay and verify all run exactly this code,
/// which is why a replayed recording reproduces the live digest.
pub struct DecodeCore {
    mission: Arc<Mission>,
    seq: SeqTracker,
    clock: ClockTracker,
    held: Vec<HeldFrame>,
    raw_seq: u32,
    /// CCSDS framing: last sequence count seen per APID, and what the gaps add up to.
    ccsds_last: Vec<Option<u16>>,
    ccsds_lost: u64,
    ccsds_late: u64,
    /// The next stored frame follows a gap in its APID's sequence count.
    ccsds_gap: bool,
    tap_mask: Vec<bool>,
    /// Samples stored by the last `handle` call on channels an analysis module listens to.
    pub tapped: Vec<Tap>,
    pub digest: Digest,
    /// Newest value of every channel, NaN until one arrives. Inputs for derived channels.
    latest: Vec<f64>,
    /// Channels stored by the frame being handled.
    updated: Vec<(ChannelId, f64)>,
    /// True for channels some derived channel reads.
    feeds_derived: Vec<bool>,
    vars: Vec<f64>,
    /// Memory of each derived channel's rate(), integral() and the like. Empty for most.
    memory: Vec<Vec<downrange_core::expr::Slot>>,
    /// Limit state. Evaluated on every stored sample of a channel that has a limit.
    pub alarms: downrange_core::limits::AlarmBook,
}

impl DecodeCore {
    pub fn new(mission: Arc<Mission>) -> Self {
        let mut tap_mask = vec![false; mission.channels.len()];
        if let Some(a) = &mission.analysis {
            for ch in a.inputs.values() {
                tap_mask[ch.0 as usize] = true;
            }
        }
        // A system definition's checks listen too.
        for ch in mission.system.iter().flat_map(|s| s.watched()) {
            tap_mask[ch.0 as usize] = true;
        }
        let clock = ClockTracker::new(mission.time_wrap_us, mission.clock_reset_us);
        let latest = vec![f64::NAN; mission.channels.len()];
        let mut feeds_derived = vec![false; mission.channels.len()];
        for d in &mission.derived {
            for ch in &d.inputs {
                feeds_derived[ch.0 as usize] = true;
            }
        }
        let alarms = downrange_core::limits::AlarmBook::new(mission.limits.clone());
        let memory = mission.derived.iter().map(|d| d.expr.new_state()).collect();
        DecodeCore {
            memory,
            mission,
            seq: SeqTracker::default(),
            clock,
            held: Vec::new(),
            raw_seq: 0,
            ccsds_last: vec![None; 2048],
            ccsds_lost: 0,
            ccsds_late: 0,
            ccsds_gap: false,
            tap_mask,
            tapped: Vec::new(),
            digest: Digest::default(),
            latest,
            updated: Vec::new(),
            feeds_derived,
            vars: Vec::new(),
            alarms,
        }
    }

    /// Validate and decode one datagram into the store. `rx_mono_ns` is when it was received.
    /// Returns true if the frame was valid (its samples may still be held pending a clock decision).
    pub fn handle(&mut self, data: &[u8], rx_mono_ns: u64, store: &mut ChannelStore, stats: &Stats) -> bool {
        self.tapped.clear();
        let (header, payload) = match self.mission.framing {
            Framing::Vtp => match wire::parse(data) {
                Ok(x) => x,
                Err(WireError::BadCrc { .. }) => {
                    stats.crc_errors.fetch_add(1, Relaxed);
                    return false;
                }
                Err(_) => {
                    stats.wire_errors.fetch_add(1, Relaxed);
                    return false;
                }
            },
            // Raw framing: the datagram is the packet. There is no checksum to verify and no
            // sequence counter, so corruption and loss on this link are invisible to the daemon.
            Framing::Raw => match self.mission.raw_header(data) {
                Ok((mut header, time)) => {
                    // No timestamp in the packet: fall back to when it was received.
                    header.t_vehicle_us = time.unwrap_or(rx_mono_ns / 1000);
                    header.seq = self.raw_seq;
                    self.raw_seq = self.raw_seq.wrapping_add(1);
                    (header, data)
                }
                Err(_) => {
                    stats.decode_errors.fetch_add(1, Relaxed);
                    return false;
                }
            },
            Framing::Can => match self.mission.can_header(data) {
                Ok((mut header, time)) => {
                    header.t_vehicle_us = time.unwrap_or(rx_mono_ns / 1000);
                    header.seq = self.raw_seq;
                    self.raw_seq = self.raw_seq.wrapping_add(1);
                    (header, &data[4..])
                }
                Err(_) => {
                    stats.decode_errors.fetch_add(1, Relaxed);
                    return false;
                }
            },
            Framing::Ccsds => match self.mission.ccsds_header(data) {
                Ok((mut header, time, apid, count)) => {
                    header.t_vehicle_us = time.unwrap_or(rx_mono_ns / 1000);
                    header.seq = self.raw_seq;
                    self.raw_seq = self.raw_seq.wrapping_add(1);
                    // Each APID counts 0 to 16383 and wraps. Forward by more than one is that many
                    // lost; backward is a repeat or a packet out of order.
                    let last = &mut self.ccsds_last[apid as usize];
                    if let Some(l) = *last {
                        let d = count.wrapping_sub(l.wrapping_add(1)) & 0x3fff;
                        if d < 8192 {
                            if d > 0 {
                                self.ccsds_lost += d as u64;
                                self.ccsds_gap = true;
                            }
                            *last = Some(count);
                        } else {
                            self.ccsds_late += 1;
                        }
                    } else {
                        *last = Some(count);
                    }
                    (header, &data[6..])
                }
                Err(_) => {
                    stats.decode_errors.fetch_add(1, Relaxed);
                    return false;
                }
            },
        };
        if self.mission.payload_len(header.packet_id) != Some(payload.len()) {
            // Unknown packet id or wrong size. Not allowed to influence the clock.
            stats.decode_errors.fetch_add(1, Relaxed);
            return false;
        }
        match self.clock.observe(header.t_vehicle_us, rx_mono_ns) {
            ClockVerdict::Aligned(t) => self.store_frame(&header, payload, t, 0, store, stats),
            ClockVerdict::Held => {
                // At most RESET_CONFIRM_FRAMES - 1 frames are ever held.
                self.held.push(HeldFrame {
                    header,
                    payload: payload.to_vec(),
                });
            }
            ClockVerdict::Released { aligned } => {
                for h in std::mem::take(&mut self.held) {
                    let t = self.clock.align(h.header.t_vehicle_us);
                    self.store_frame(&h.header, &h.payload, t, 0, store, stats);
                }
                self.store_frame(&header, payload, aligned, 0, store, stats);
            }
            ClockVerdict::Reset { aligned, epoch } => {
                // The vehicle restarted. Its sequence counter restarted too.
                self.seq.restart();
                stats.clock_epochs.store(epoch as u64, Relaxed);
                for h in std::mem::take(&mut self.held) {
                    let t = self.clock.align(h.header.t_vehicle_us);
                    self.store_frame(&h.header, &h.payload, t, quality::EPOCH_START, store, stats);
                }
                self.store_frame(&header, payload, aligned, quality::EPOCH_START, store, stats);
            }
        }
        stats.clock_wraps.store(self.clock.wraps as u64, Relaxed);
        if let Some(ppb) = self.clock.drift_ppb() {
            stats.clock_drift_ppb.store(ppb as u64, Relaxed);
        }
        true
    }

    fn store_frame(&mut self, header: &Header, payload: &[u8], t_us: i64, extra_q: u8, store: &mut ChannelStore, stats: &Stats) {
        let mut q = extra_q;
        if let SeqStatus::Gap(_) = self.seq.observe(header.seq) {
            q |= quality::AFTER_GAP;
        }
        if std::mem::take(&mut self.ccsds_gap) {
            q |= quality::AFTER_GAP;
        }
        stats.seq_lost.store(self.seq.lost_estimate() + self.ccsds_lost, Relaxed);
        stats.seq_late.store(self.seq.late_frames + self.ccsds_late, Relaxed);
        stats.seq_dup.store(self.seq.duplicate_frames, Relaxed);
        let (mut stored, mut late) = (0u64, 0u64);
        let (digest, tap_mask, tapped, updated) = (&mut self.digest, &self.tap_mask, &mut self.tapped, &mut self.updated);
        updated.clear();
        let res = self.mission.decode(header, payload, |ch: ChannelId, v: f64| {
            let ring = store.ring_mut(ch);
            // The store keeps time non-decreasing per channel. A sample older than the newest
            // one is not inserted. It is still in the raw recording.
            if ring.latest_time().is_some_and(|last| t_us < last) {
                late += 1;
                return;
            }
            let qq = if v.is_finite() { q } else { q | quality::NON_FINITE };
            ring.push(t_us, v, qq);
            digest.sample(ch, t_us, v, qq);
            stored += 1;
            updated.push((ch, v));
            if tap_mask[ch.0 as usize] {
                tapped.push(Tap {
                    channel: ch,
                    t_us,
                    value: v,
                    quality: qq,
                });
            }
        });
        if res.is_err() {
            stats.decode_errors.fetch_add(1, Relaxed);
            return;
        }
        // Derived channels: recompute each one that reads a channel this frame updated, in the
        // order they were written, so one can feed the next. Then limits, on everything stored.
        let mut any_input = false;
        for (ch, v) in &self.updated {
            self.latest[ch.0 as usize] = *v;
            any_input |= self.feeds_derived[ch.0 as usize];
        }
        if any_input {
            let mission = self.mission.clone();
            let measured = self.updated.len();
            for (n, d) in mission.derived.iter().enumerate() {
                let touched = d.inputs.iter().any(|i| self.updated.iter().any(|(u, _)| u == i));
                // Wait until every input has been seen once. Before that there is nothing honest to compute.
                if !touched
                    || d.inputs
                        .iter()
                        .any(|i| self.latest[i.0 as usize].is_nan() && !self.updated.iter().any(|(u, _)| u == i))
                {
                    continue;
                }
                self.vars.clear();
                self.vars.extend(d.inputs.iter().map(|i| self.latest[i.0 as usize]));
                let v = d.expr.eval_at(&self.vars, t_us as f64 * 1e-6, &mut self.memory[n]);
                let ring = store.ring_mut(d.channel);
                if ring.latest_time().is_some_and(|last| t_us < last) {
                    late += 1;
                    continue;
                }
                let qq = if v.is_finite() { q } else { q | quality::NON_FINITE };
                ring.push(t_us, v, qq);
                self.digest.sample(d.channel, t_us, v, qq);
                stored += 1;
                self.latest[d.channel.0 as usize] = v;
                self.updated.push((d.channel, v));
                // Derived channels can be analysis inputs like any other.
                if self.tap_mask[d.channel.0 as usize] {
                    self.tapped.push(Tap {
                        channel: d.channel,
                        t_us,
                        value: v,
                        quality: qq,
                    });
                }
            }
            let _ = measured;
        }
        let new_limits = stats.limits_new.lock().unwrap().take();
        if self.alarms.has_limits() || new_limits.is_some() {
            let mut changed = false;
            if let Some(specs) = new_limits {
                self.alarms.set_specs(specs, t_us);
                changed = true;
            }
            for (ch, v) in &self.updated {
                changed |= self.alarms.update(ch.0, t_us, *v);
            }
            if changed {
                let (w, a) = self.alarms.counts();
                stats.alarms_warn.store(w, Relaxed);
                stats.alarms_alarm.store(a, Relaxed);
                stats.alarm_changes.store(self.alarms.seq, Relaxed);
                stats.alarm_digest.store(self.alarms.digest, Relaxed);
                *stats.alarms.lock().unwrap() = self.alarms.clone();
            }
        }
        stats.decoded_frames.fetch_add(1, Relaxed);
        stats.samples.fetch_add(stored, Relaxed);
        stats.late_samples.fetch_add(late, Relaxed);
        stats.t_vehicle_us.fetch_max(t_us.max(0) as u64, Relaxed);
        stats.digest.store(self.digest.0, Relaxed);
    }
}

#[derive(Clone)]
pub struct Options {
    pub mission: Arc<Mission>,
    /// UDP address to receive telemetry on. Port 0 picks a free port.
    pub udp: String,
    /// TCP address clients connect to. None disables the server. Must be a loopback address.
    pub tcp: Option<String>,
    /// MCAP file to record raw datagrams into. None disables recording.
    pub record: Option<PathBuf>,
    /// Flush and fsync the recording this often.
    pub sync_ms: u64,
    /// Capacity of the recorder queue and of the decoder queue, in frames.
    pub queue: usize,
    /// Requested kernel receive buffer. The kernel may grant less.
    pub rcvbuf_bytes: usize,
    /// How often each client is sent new samples.
    pub client_hz: u32,
    /// Run the analysis module the mission configures. False turns analysis off.
    pub analysis: bool,
    /// Capacity of the queue feeding the analysis module, in frames.
    pub analysis_queue: usize,
    /// A GPS receiver to take UTC from. None: this computer's clock, as it is.
    pub gps_time: Option<timesrc::Source>,
    /// Cameras to record with the telemetry, by name.
    pub cameras: Vec<(String, video::Source)>,
    /// Camera frames a second, at most, per camera.
    pub camera_fps: f64,
    /// Keep `<dir>/<camera>.jpg` as the newest frame, live and on replay.
    pub camera_out: Option<PathBuf>,
}

impl Options {
    pub fn new(mission: Arc<Mission>) -> Self {
        Options {
            udp: mission.udp.clone(),
            tcp: Some(mission.tcp.clone()),
            mission,
            record: None,
            sync_ms: 1000,
            queue: 8192,
            rcvbuf_bytes: 8 << 20,
            client_hz: 30,
            analysis: true,
            analysis_queue: 8192,
            gps_time: None,
            cameras: Vec::new(),
            camera_fps: 10.0,
            camera_out: None,
        }
    }
}

/// Test and embedding hooks: replace the recorder's destination or the analysis module.
#[derive(Default)]
pub struct Overrides {
    pub recorder: Option<record::Recorder>,
    pub analyzer: Option<Box<dyn Analyzer>>,
}

pub struct Daemon {
    pub stats: Arc<Stats>,
    pub store: Arc<Mutex<ChannelStore>>,
    pub analysis: Arc<Mutex<AnalysisState>>,
    pub udp_addr: Option<SocketAddr>,
    pub tcp_addr: Option<SocketAddr>,
    /// Receive buffer the kernel actually granted, bytes.
    pub rcvbuf_granted: usize,
    stop: Arc<AtomicBool>,
    replay_done: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
    start: Instant,
    queue: usize,
    mission: Arc<Mission>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Summary {
    pub health: Health,
    /// Digest of every decoded sample.
    pub digest: Digest,
    /// Digest of every analysis output. Equal across live and replay when no analysis input was dropped.
    pub analysis_digest: Digest,
    /// Digest of every limit level change. Equal across live and replay.
    pub alarm_digest: u64,
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) -> io::Result<JoinHandle<()>> {
    std::thread::Builder::new().name(name.into()).spawn(f)
}

/// The client stream carries no authentication, so it is only ever served on loopback.
fn check_loopback(addr: &str) -> io::Result<()> {
    let parsed: SocketAddr = addr
        .parse()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, format!("tcp address '{addr}': {e}")))?;
    if parsed.ip().is_loopback() {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("refusing to serve clients on {addr}: the client stream is unauthenticated and only loopback addresses are allowed. For remote viewing, forward the port over SSH."),
        ))
    }
}

fn make_engine(opts: &Options, analyzer: Option<Box<dyn Analyzer>>, stats: &Stats) -> io::Result<(Engine, Arc<Mutex<AnalysisState>>)> {
    let analyzer = match (analyzer, opts.analysis, &opts.mission.analysis) {
        (Some(a), _, _) => Some(a),
        // A mission that names a plug-in nobody has allowed still loads. Analysis is off, and the log says why.
        (None, true, Some(spec)) if spec.module == plugin::MODULE && plugin::command_for(spec.plugin.as_deref().unwrap_or("")).is_none() => {
            log(
                "warn",
                "plugin_not_given",
                serde_json::json!({
                    "plugin": spec.plugin,
                    "detail": "analysis is off: the mission names a plug-in and no program was given for it. Start with --plugin <name>=<command>"
                }),
            );
            None
        }
        (None, true, Some(spec)) => Some(analysis::build(spec, &opts.mission).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?),
        // No analysis module in the mission, and a system definition with checks: run those.
        (None, true, None) if opts.mission.system.as_ref().is_some_and(|s| !s.checks.is_empty()) => {
            let bound = opts.mission.system.clone().expect("checked");
            Some(Box::new(monitor::SystemMonitor::new(bound, &opts.mission)) as Box<dyn Analyzer>)
        }
        _ => None,
    };
    stats.ana_state.store(if analyzer.is_some() { ANA_ON } else { ANA_OFF }, Relaxed);
    let state = Arc::new(Mutex::new(AnalysisState::new(analyzer.as_deref())));
    Ok((Engine::new(analyzer), state))
}

/// The telemetry socket, bound, and the receive buffer the kernel granted.
#[cfg(not(target_arch = "wasm32"))]
fn udp_socket(opts: &Options) -> io::Result<(UdpSocket, usize)> {
    let sock = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::DGRAM, Some(socket2::Protocol::UDP))?;
    let addr: SocketAddr = opts
        .udp
        .parse()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, format!("udp address '{}': {e}", opts.udp)))?;
    // Best effort. A refusal here is not fatal; the granted size is reported.
    let _ = sock.set_recv_buffer_size(opts.rcvbuf_bytes);
    sock.bind(&addr.into())?;
    let rcvbuf_granted = sock.recv_buffer_size().unwrap_or(0);
    Ok((sock.into(), rcvbuf_granted))
}

/// A browser tab has no sockets. `tab::Tab` is fed frames directly instead.
#[cfg(target_arch = "wasm32")]
fn udp_socket(_opts: &Options) -> io::Result<(UdpSocket, usize)> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "a browser tab cannot listen on UDP; the in-tab engine is fed directly",
    ))
}

impl Daemon {
    pub fn start_live(opts: Options) -> io::Result<Daemon> {
        Self::start_live_with(opts, Overrides::default())
    }

    pub fn start_live_with(opts: Options, over: Overrides) -> io::Result<Daemon> {
        if let Some(t) = &opts.tcp {
            check_loopback(t)?;
        }
        let stats = Arc::new(Stats::default());
        let stop = Arc::new(AtomicBool::new(false));
        let start = Instant::now();
        let store = Arc::new(Mutex::new(ChannelStore::with_capacities(&opts.mission.capacities)));
        stats.store_bytes_max.store(opts.mission.store_bytes_when_full() as u64, Relaxed);
        let (engine, ana_state) = make_engine(&opts, over.analyzer, &stats)?;
        let mut threads = Vec::new();

        let (sock, rcvbuf_granted) = udp_socket(&opts)?;
        sock.set_read_timeout(Some(Duration::from_millis(50)))?;
        let udp_addr = sock.local_addr()?;

        // Recorder first: if the file cannot be created, fail before receiving anything.
        let mut recorder = match (over.recorder, &opts.record) {
            (Some(r), _) => Some(r),
            (None, Some(path)) => Some(record::Recorder::create(path, &opts.mission)?),
            (None, None) => None,
        };
        if let Some(src) = &opts.gps_time {
            if let Some(r) = recorder.as_mut() {
                r.time_source = Some(src.describe());
            }
            timesrc::start(src.clone(), stats.clone(), stop.clone(), start)?;
        }
        let latest = match &opts.camera_out {
            Some(d) if !opts.cameras.is_empty() => Some(Arc::new(video::LatestOut::new(d)?)),
            _ => None,
        };
        let (img_tx, img_rx) = match (&recorder, opts.cameras.is_empty()) {
            (Some(_), false) => {
                // About 3 s of frames from two cameras at 10 a second.
                let (tx, rx) = sync_channel::<video::Image>(64);
                (Some(tx), Some(rx))
            }
            _ => (None, None),
        };
        for cam in &opts.cameras {
            video::start(
                cam.clone(),
                opts.camera_fps,
                img_tx.clone(),
                latest.clone(),
                stats.clone(),
                stop.clone(),
                start,
            )?;
        }
        drop(img_tx);
        let rec_tx = match recorder {
            Some(writer) => {
                let (tx, rx) = sync_channel::<Box<Frame>>(opts.queue);
                stats.rec_state.store(REC_ON, Relaxed);
                let (st, sp, sync_ms) = (stats.clone(), stop.clone(), opts.sync_ms);
                threads.push(spawn("downrange-rec", move || record::run(writer, rx, img_rx, st, sp, sync_ms))?);
                Some(tx)
            }
            None => {
                stats.rec_state.store(REC_OFF, Relaxed);
                None
            }
        };

        // Analysis runs on its own thread behind a bounded queue. The decoder never waits for it.
        let ana_tx = if engine.active() {
            let (tx, rx) = sync_channel::<(u64, Vec<Tap>)>(opts.analysis_queue);
            let (st, sp, state) = (stats.clone(), stop.clone(), ana_state.clone());
            threads.push(spawn("downrange-ana", move || analysis_loop(engine, rx, state, st, sp, start))?);
            Some(tx)
        } else {
            None
        };

        let (dec_tx, dec_rx) = sync_channel::<Box<Frame>>(opts.queue);
        {
            let (st, sp, store, mission) = (stats.clone(), stop.clone(), store.clone(), opts.mission.clone());
            threads.push(spawn("downrange-dec", move || {
                decode_loop(mission, dec_rx, ana_tx, store, st, sp, start)
            })?);
        }
        {
            let (st, sp) = (stats.clone(), stop.clone());
            threads.push(spawn("downrange-rx", move || rx_loop(sock, rec_tx, dec_tx, st, sp, start))?);
        }
        let tcp_addr = match &opts.tcp {
            Some(addr) => Some(server::start(
                addr,
                "live",
                &opts,
                store.clone(),
                ana_state.clone(),
                stats.clone(),
                stop.clone(),
                start,
                &mut threads,
            )?),
            None => None,
        };
        Ok(Daemon {
            stats,
            store,
            analysis: ana_state,
            udp_addr: Some(udp_addr),
            tcp_addr,
            rcvbuf_granted,
            stop,
            replay_done: Arc::new(AtomicBool::new(true)),
            threads,
            start,
            queue: opts.queue,
            mission: opts.mission.clone(),
        })
    }

    /// Replay a recording through the same decode and analysis path and serve it to clients.
    /// `speed` 1.0 keeps the recorded inter-arrival times. 0.0 means as fast as possible.
    pub fn start_replay(path: &std::path::Path, opts: Options, speed: f64) -> io::Result<Daemon> {
        if let Some(t) = &opts.tcp {
            check_loopback(t)?;
        }
        let file = record::read_file(path)?;
        // Camera frames go to their files as the replay reaches them.
        let latest = match &opts.camera_out {
            Some(d) if !file.images.is_empty() => Some(video::LatestOut::new(d)?),
            _ => None,
        };
        let stats = Arc::new(Stats::default());
        let stop = Arc::new(AtomicBool::new(false));
        let replay_done = Arc::new(AtomicBool::new(false));
        let start = Instant::now();
        let store = Arc::new(Mutex::new(ChannelStore::with_capacities(&opts.mission.capacities)));
        stats.store_bytes_max.store(opts.mission.store_bytes_when_full() as u64, Relaxed);
        let (mut engine, ana_state) = make_engine(&opts, None, &stats)?;
        let mut threads = Vec::new();
        let tcp_addr = match &opts.tcp {
            Some(addr) => Some(server::start(
                addr,
                "replay",
                &opts,
                store.clone(),
                ana_state.clone(),
                stats.clone(),
                stop.clone(),
                start,
                &mut threads,
            )?),
            None => None,
        };
        {
            let (st, sp, store, mission, done, state) = (
                stats.clone(),
                stop.clone(),
                store.clone(),
                opts.mission.clone(),
                replay_done.clone(),
                ana_state.clone(),
            );
            threads.push(spawn("downrange-replay", move || {
                let mut core = DecodeCore::new(mission);
                let mut first: Option<u64> = None;
                // Where playback is, in nanoseconds of recording time. It advances with the
                // clock times the speed, stands still while paused, and jumps on a skip.
                let mut pos = 0.0f64;
                let mut last = Instant::now();
                let mut control = ReplayControl::from_env(speed);
                let mut next_image = 0usize;
                for f in &file.frames {
                    if sp.load(Relaxed) {
                        break;
                    }
                    if speed > 0.0 {
                        let t0 = *first.get_or_insert(f.rx_mono_ns);
                        let due = f.rx_mono_ns.saturating_sub(t0) as f64;
                        while pos < due && !sp.load(Relaxed) {
                            if let Some(ahead) = control.poll() {
                                pos += ahead;
                            }
                            let now = Instant::now();
                            if !control.paused {
                                pos += now.duration_since(last).as_nanos() as f64 * control.speed;
                            }
                            last = now;
                            if pos < due {
                                let wait = if control.paused {
                                    20_000_000.0
                                } else {
                                    ((due - pos) / control.speed).min(20_000_000.0)
                                };
                                std::thread::sleep(Duration::from_nanos(wait.max(0.0) as u64));
                            }
                        }
                    }
                    if let Some(out) = &latest {
                        // Every camera frame taken up to this telemetry frame, newest per camera.
                        // After a skip ahead that's one write per camera, not one per frame skipped.
                        let mut newest: Vec<&record::RecordedImage> = Vec::new();
                        while let Some(img) = file.images.get(next_image).filter(|i| i.rx_mono_ns <= f.rx_mono_ns) {
                            newest.retain(|n| n.camera != img.camera);
                            newest.push(img);
                            next_image += 1;
                        }
                        for img in newest {
                            if out.write(&img.camera, &img.data).is_ok() {
                                st.cam_frames.fetch_add(1, Relaxed);
                            }
                        }
                    }
                    st.rx_frames.fetch_add(1, Relaxed);
                    st.rx_bytes.fetch_add(f.data.len() as u64, Relaxed);
                    st.last_rx_mono_ns.store(start.elapsed().as_nanos() as u64, Relaxed);
                    {
                        let mut s = store.lock().unwrap();
                        core.handle(&f.data, f.rx_mono_ns, &mut s, &st);
                        st.store_bytes.store(s.allocated_bytes() as u64, Relaxed);
                        st.store_evicted.store(s.evicted(), Relaxed);
                    }
                    engine.feed(&core.tapped, &state, &st);
                }
                done.store(true, Relaxed);
            })?);
        }
        Ok(Daemon {
            stats,
            store,
            analysis: ana_state,
            udp_addr: None,
            tcp_addr,
            rcvbuf_granted: 0,
            stop,
            replay_done,
            threads,
            start,
            queue: opts.queue,
            mission: opts.mission.clone(),
        })
    }

    /// This daemon's data as something the browser console can show. Give it a layout with
    /// `web::Session::set_layout`.
    pub fn session(&self, source: &str) -> web::Session {
        web::Session {
            mission: self.mission.clone(),
            store: self.store.clone(),
            analysis: self.analysis.clone(),
            stats: self.stats.clone(),
            start: self.start,
            queue: self.queue,
            source: source.into(),
            layout: serde_json::Value::Null,
            layout_note: String::new(),
            ended: (source == "replay").then(|| self.replay_done.clone()),
        }
    }

    pub fn health(&self) -> Health {
        self.stats.health(self.start, self.queue)
    }

    pub fn replay_finished(&self) -> bool {
        self.replay_done.load(Relaxed)
    }

    pub fn stop_flag(&self) -> Arc<AtomicBool> {
        self.stop.clone()
    }

    /// Stop all threads, finish the recording, return final counters.
    pub fn stop(mut self) -> Summary {
        self.stop.store(true, Relaxed);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
        Summary {
            health: self.health(),
            digest: Digest(self.stats.digest.load(Relaxed)),
            analysis_digest: Digest(self.stats.ana_digest.load(Relaxed)),
            alarm_digest: self.stats.alarm_digest.load(Relaxed),
        }
    }
}

fn rx_loop(
    sock: UdpSocket,
    rec_tx: Option<SyncSender<Box<Frame>>>,
    dec_tx: SyncSender<Box<Frame>>,
    stats: Arc<Stats>,
    stop: Arc<AtomicBool>,
    start: Instant,
) {
    // One byte larger than the largest accepted frame is enough to detect oversize datagrams.
    let mut buf = [0u8; MAX_FRAME + 1];
    while !stop.load(Relaxed) {
        let n = match sock.recv(&mut buf) {
            Ok(n) => n,
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => continue,
            // Windows reports a datagram larger than the buffer as an error (WSAEMSGSIZE, 10040)
            // where Unix truncates it. Either way it arrived and it is oversize. Count it as that.
            Err(e) if cfg!(windows) && e.raw_os_error() == Some(10040) => MAX_FRAME + 1,
            Err(_) => {
                stats.rx_errors.fetch_add(1, Relaxed);
                continue;
            }
        };
        let rx_mono_ns = start.elapsed().as_nanos() as u64;
        let rx_wall_ns = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
        // Count the frame into the queues before it is counted as received, and take it back
        // out if it never gets there. A health snapshot can then overstate a queue by one frame
        // for an instant, but it can never show "all received, queues empty" while a frame is
        // still on its way to the decoder. Tests and tools wait on exactly that condition.
        let recording = rec_tx.is_some();
        if recording {
            stats.rec_enq.fetch_add(1, Relaxed);
        }
        stats.dec_enq.fetch_add(1, Relaxed);
        stats.rx_frames.fetch_add(1, Relaxed);
        stats.rx_bytes.fetch_add(n as u64, Relaxed);
        stats.last_rx_mono_ns.store(rx_mono_ns, Relaxed);
        if n > MAX_FRAME {
            stats.rx_oversize.fetch_add(1, Relaxed);
            if recording {
                stats.rec_enq.fetch_sub(1, Relaxed);
            }
            stats.dec_enq.fetch_sub(1, Relaxed);
            continue;
        }
        let make = || {
            let mut f = Box::new(Frame {
                rx_mono_ns,
                rx_wall_ns,
                len: n as u16,
                data: [0; MAX_FRAME],
            });
            f.data[..n].copy_from_slice(&buf[..n]);
            f
        };
        // Recorder first: raw capture has priority over decode.
        if let Some(tx) = &rec_tx {
            match tx.try_send(make()) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {
                    stats.rec_enq.fetch_sub(1, Relaxed);
                    stats.rec_dropped.fetch_add(1, Relaxed);
                }
            }
        }
        if dec_tx.try_send(make()).is_err() {
            stats.dec_enq.fetch_sub(1, Relaxed);
            stats.dec_dropped.fetch_add(1, Relaxed);
        }
    }
}

fn decode_loop(
    mission: Arc<Mission>,
    rx: Receiver<Box<Frame>>,
    ana_tx: Option<SyncSender<(u64, Vec<Tap>)>>,
    store: Arc<Mutex<ChannelStore>>,
    stats: Arc<Stats>,
    stop: Arc<AtomicBool>,
    start: Instant,
) {
    let mut core = DecodeCore::new(mission);
    let mut hist = Histogram::new();
    let mut last_publish = Instant::now();
    let publish = |hist: &Histogram, stats: &Stats, store: &Mutex<ChannelStore>| {
        stats.lat_p50_ns.store(hist.percentile(0.50), Relaxed);
        stats.lat_p95_ns.store(hist.percentile(0.95), Relaxed);
        stats.lat_p99_ns.store(hist.percentile(0.99), Relaxed);
        stats.lat_max_ns.store(hist.max(), Relaxed);
        let s = store.lock().unwrap();
        stats.store_bytes.store(s.allocated_bytes() as u64, Relaxed);
        stats.store_evicted.store(s.evicted(), Relaxed);
    };
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(frame) => {
                let ok = core.handle(frame.bytes(), frame.rx_mono_ns, &mut store.lock().unwrap(), &stats);
                if ok {
                    hist.record((start.elapsed().as_nanos() as u64).saturating_sub(frame.rx_mono_ns));
                }
                if let (Some(tx), false) = (&ana_tx, core.tapped.is_empty()) {
                    let n = core.tapped.len() as u64;
                    // try_send: a slow or dead analysis module costs analysis input, never decode time.
                    match tx.try_send((frame.rx_mono_ns, std::mem::take(&mut core.tapped))) {
                        Ok(()) => {
                            stats.ana_enq.fetch_add(1, Relaxed);
                        }
                        Err(_) => {
                            stats.ana_dropped.fetch_add(n, Relaxed);
                        }
                    }
                }
                // Counted as dequeued only when fully handled, so "queue empty" means every
                // counter for the frames received so far is final.
                stats.dec_deq.fetch_add(1, Relaxed);
            }
            Err(RecvTimeoutError::Timeout) => {
                if stop.load(Relaxed) {
                    break;
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if last_publish.elapsed() >= Duration::from_millis(200) {
            last_publish = Instant::now();
            publish(&hist, &stats, &store);
        }
    }
    publish(&hist, &stats, &store);
}

fn analysis_loop(
    mut engine: Engine,
    rx: Receiver<(u64, Vec<Tap>)>,
    state: Arc<Mutex<AnalysisState>>,
    stats: Arc<Stats>,
    stop: Arc<AtomicBool>,
    start: Instant,
) {
    let mut hist = Histogram::new();
    let mut last_publish = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok((rx_mono_ns, batch)) => {
                engine.feed(&batch, &state, &stats);
                stats.ana_deq.fetch_add(1, Relaxed);
                hist.record((start.elapsed().as_nanos() as u64).saturating_sub(rx_mono_ns));
                if last_publish.elapsed() >= Duration::from_millis(200) {
                    last_publish = Instant::now();
                    stats.ana_lat_p50_ns.store(hist.percentile(0.50), Relaxed);
                    stats.ana_lat_p95_ns.store(hist.percentile(0.95), Relaxed);
                    stats.ana_lat_p99_ns.store(hist.percentile(0.99), Relaxed);
                    stats.ana_lat_max_ns.store(hist.max(), Relaxed);
                    engine.publish_timing(&stats);
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if stop.load(Relaxed) {
                    break;
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

/// Decode and analyse a whole recording offline. Returns counters, digests and the analysis results.
/// Decode a recording and return the limit state it ends in, with the log of level changes.
/// The same code path as live, so the changes and their order are the same.
pub fn replay_alarms(path: &std::path::Path, mission: Arc<Mission>) -> io::Result<downrange_core::limits::AlarmBook> {
    let file = record::read_file(path)?;
    let stats = Stats::default();
    let mut store = ChannelStore::with_capacities(&mission.capacities);
    let mut core = DecodeCore::new(mission);
    for f in &file.frames {
        core.handle(&f.data, f.rx_mono_ns, &mut store, &stats);
    }
    Ok(core.alarms)
}

pub fn verify(path: &std::path::Path, mission: Arc<Mission>) -> io::Result<(Summary, record::FileInfo, AnalysisState)> {
    let file = record::read_file(path)?;
    let stats = Stats::default();
    let mut store = ChannelStore::with_capacities(&mission.capacities);
    let opts = Options::new(mission.clone());
    let (mut engine, state) = make_engine(&opts, None, &stats)?;
    let mut core = DecodeCore::new(mission);
    for f in &file.frames {
        stats.rx_frames.fetch_add(1, Relaxed);
        stats.rx_bytes.fetch_add(f.data.len() as u64, Relaxed);
        core.handle(&f.data, f.rx_mono_ns, &mut store, &stats);
        engine.feed(&core.tapped, &state, &stats);
    }
    stats.store_bytes.store(store.allocated_bytes() as u64, Relaxed);
    stats.store_evicted.store(store.evicted(), Relaxed);
    let health = stats.health(Instant::now(), 0);
    drop(engine);
    let state = Arc::try_unwrap(state)
        .map_err(|_| io::Error::other("analysis state still shared"))?
        .into_inner()
        .unwrap();
    Ok((
        Summary {
            health,
            digest: core.digest,
            analysis_digest: Digest(stats.ana_digest.load(Relaxed)),
            alarm_digest: stats.alarm_digest.load(Relaxed),
        },
        file.info,
        state,
    ))
}

/// What `export_csv` wrote.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ExportSummary {
    pub files: Vec<PathBuf>,
    pub rows: u64,
    pub frames_skipped: u64,
    /// Camera frames written under camera/<name>/.
    pub images: u64,
}

/// Export a recording as plain files any tool can read.
///
/// * `<packet>.csv`: one row per valid frame: `t_vehicle_s, t_rx_s, <fields in engineering units>`.
///   `t_vehicle_s` is the raw vehicle timestamp exactly as sent.
/// * `estimates.csv`, `predictions.csv`, `transitions.csv`, `events.json`: analysis outputs, recomputed
///   from the recording, on the aligned mission time axis. Written only if the mission has an analysis module.
/// * `camera/<name>/`: each recorded camera frame as a file, and `frames.csv` with its `t_rx_s`.
pub fn export_csv(path: &std::path::Path, mission: Arc<Mission>, out_dir: &std::path::Path) -> io::Result<ExportSummary> {
    use std::io::Write;
    std::fs::create_dir_all(out_dir)?;
    let file = record::read_file(path)?;
    let mut summary = ExportSummary::default();
    let mut writers: std::collections::BTreeMap<u8, io::BufWriter<std::fs::File>> = Default::default();
    // Channel names are "<packet>.<field>" in schema order, so a packet's columns are a contiguous run.
    let mut row = String::new();
    for f in &file.frames {
        let parsed = match mission.framing {
            Framing::Vtp => wire::parse(&f.data).ok(),
            Framing::Raw => mission.raw_header(&f.data).ok().map(|(mut h, t)| {
                h.t_vehicle_us = t.unwrap_or(f.rx_mono_ns / 1000);
                (h, &f.data[..])
            }),
            Framing::Can => mission.can_header(&f.data).ok().map(|(mut h, t)| {
                h.t_vehicle_us = t.unwrap_or(f.rx_mono_ns / 1000);
                (h, &f.data[4..])
            }),
            Framing::Ccsds => mission.ccsds_header(&f.data).ok().map(|(mut h, t, _, _)| {
                h.t_vehicle_us = t.unwrap_or(f.rx_mono_ns / 1000);
                (h, &f.data[6..])
            }),
        };
        let Some((header, payload)) = parsed else {
            summary.frames_skipped += 1;
            continue;
        };
        row.clear();
        let mut first_channel = None;
        let ok = mission
            .decode(&header, payload, |ch, v| {
                first_channel.get_or_insert(ch);
                row.push(',');
                row.push_str(&format!("{v}"));
            })
            .is_ok();
        let Some(first) = first_channel.filter(|_| ok) else {
            summary.frames_skipped += 1;
            continue;
        };
        let w = match writers.entry(header.packet_id) {
            std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::btree_map::Entry::Vacant(e) => {
                let packet = mission.channels[first.0 as usize].name.split('.').next().unwrap_or("packet").to_string();
                let out = out_dir.join(format!("{packet}.csv"));
                let mut w = io::BufWriter::new(std::fs::File::create(&out)?);
                let n = row.matches(',').count();
                let cols: Vec<String> = mission.channels[first.0 as usize..first.0 as usize + n]
                    .iter()
                    .map(|c| {
                        if c.unit.is_empty() {
                            c.name.clone()
                        } else {
                            format!("{} [{}]", c.name, c.unit)
                        }
                    })
                    .collect();
                writeln!(w, "t_vehicle_s,t_rx_s,{}", cols.join(","))?;
                summary.files.push(out);
                e.insert(w)
            }
        };
        writeln!(w, "{:.6},{:.6}{row}", header.t_vehicle_us as f64 * 1e-6, f.rx_mono_ns as f64 * 1e-9)?;
        summary.rows += 1;
    }
    for w in writers.values_mut() {
        w.flush()?;
    }
    // Camera frames as they were recorded, one file each, and a list with the same t_rx_s as the
    // packet files, which is what lines them up with the data.
    let mut lists: std::collections::BTreeMap<&str, (PathBuf, String)> = Default::default();
    for (i, img) in file.images.iter().enumerate() {
        let (dir, list) = lists
            .entry(img.camera.as_str())
            .or_insert_with(|| (out_dir.join("camera").join(&img.camera), String::from("file,t_rx_s,utc_ns\n")));
        std::fs::create_dir_all(&*dir)?;
        let ext = if img.data.starts_with(b"\x89PNG") { "png" } else { "jpg" };
        let name = format!("{i:08}.{ext}");
        std::fs::write(dir.join(&name), &img.data)?;
        list.push_str(&format!("{name},{:.6},{}\n", img.rx_mono_ns as f64 * 1e-9, img.rx_wall_ns));
        summary.images += 1;
    }
    for (dir, list) in lists.into_values() {
        let out = dir.join("frames.csv");
        std::fs::write(&out, list)?;
        summary.files.push(out);
    }
    let (_, _, state) = verify(path, mission)?;
    if state.info.is_some() {
        let mut add = |name: &str, body: String| -> io::Result<()> {
            let out = out_dir.join(name);
            std::fs::write(&out, body)?;
            summary.files.push(out);
            Ok(())
        };
        let mut est = String::from("t_s,series,value,unit,role,producer\n");
        for (id, ring) in state.series.rings() {
            let info = &state.series_info[id.0 as usize];
            let (_, chunks) = ring.range(0, u64::MAX);
            for c in chunks {
                for (t, v) in c.t.iter().zip(c.v) {
                    est.push_str(&format!(
                        "{:.6},{},{v},{},{:?},{}\n",
                        *t as f64 * 1e-6,
                        info.name,
                        info.unit,
                        info.role,
                        info.producer
                    ));
                }
            }
        }
        add("estimates.csv", est)?;
        let mut pred = String::from("t_made_s,quantity,value,sigma,unit,eta_s,eta_sigma_s,validity,reason,model,estimator,method\n");
        for p in &state.predictions {
            pred.push_str(&format!(
                "{:.6},{},{},{},{},{},{},{:?},\"{}\",{},{},\"{}\"\n",
                p.t_made_us as f64 * 1e-6,
                p.quantity,
                p.value,
                p.sigma,
                p.unit,
                p.eta_s,
                p.eta_sigma_s,
                p.validity,
                p.reason,
                p.model,
                p.estimator,
                p.method
            ));
        }
        add("predictions.csv", pred)?;
        let mut tr = String::from("t_s,from,to,evidence\n");
        for t in &state.transitions {
            tr.push_str(&format!("{:.6},{},{},\"{}\"\n", t.t_us as f64 * 1e-6, t.from, t.to, t.evidence));
        }
        add("transitions.csv", tr)?;
        add("events.json", serde_json::to_string_pretty(&state.events).map_err(io::Error::other)?)?;
    }
    Ok(summary)
}

pub(crate) fn mark_rec_failed(stats: &Stats) {
    stats.rec_errors.fetch_add(1, Relaxed);
    stats.rec_state.store(REC_FAILED, Relaxed);
}

pub(crate) fn mark_ana_failed(stats: &Stats) {
    stats.ana_state.store(ANA_FAILED, Relaxed);
}

/// One JSON object per line on stderr.
pub fn log(level: &str, event: &str, fields: serde_json::Value) {
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let mut obj = serde_json::json!({ "ts_ms": ts, "level": level, "event": event });
    if let (Some(o), serde_json::Value::Object(f)) = (obj.as_object_mut(), fields) {
        o.extend(f);
    }
    eprintln!("{obj}");
}

pub fn health_json(h: &Health) -> serde_json::Value {
    let mut m = serde_json::Map::new();
    for (k, v) in Health::FIELDS.iter().zip(h.to_array()) {
        m.insert((*k).into(), v.into());
    }
    serde_json::Value::Object(m)
}

/// Pause, speed and skip for a replay, read from a small text file that the workstation writes.
/// The file's path comes from `DOWNRANGE_REPLAY_CONTROL`. With no such variable a replay just plays.
/// Lines: `paused=1`, `speed=4`, `skip=60` (seconds of recording to jump ahead by), `n=7` (a counter:
/// a skip is taken once, when the counter changes). Skipping only goes forward: the frames in
/// between are still decoded, just without waiting, so limits and events come out the same.
pub struct ReplayControl {
    path: Option<PathBuf>,
    pub paused: bool,
    pub speed: f64,
    counter: u64,
    checked: Instant,
}

impl ReplayControl {
    pub fn from_env(speed: f64) -> ReplayControl {
        ReplayControl::new(std::env::var_os("DOWNRANGE_REPLAY_CONTROL").map(PathBuf::from), speed)
    }

    pub fn new(path: Option<PathBuf>, speed: f64) -> ReplayControl {
        ReplayControl {
            path,
            paused: false,
            speed,
            counter: 0,
            checked: Instant::now() - Duration::from_secs(1),
        }
    }

    /// Re-read the file, at most every 50 ms. Returns how far to jump ahead, in nanoseconds.
    pub fn poll(&mut self) -> Option<f64> {
        let path = self.path.as_ref()?;
        if self.checked.elapsed() < Duration::from_millis(50) {
            return None;
        }
        self.checked = Instant::now();
        let text = std::fs::read_to_string(path).ok()?;
        let (mut skip, mut counter) = (None, self.counter);
        for line in text.lines() {
            match line.split_once('=').map(|(k, v)| (k.trim(), v.trim())) {
                Some(("paused", v)) => self.paused = v == "1",
                Some(("speed", v)) => {
                    self.speed = v
                        .parse::<f64>()
                        .ok()
                        .filter(|s| *s > 0.0 && s.is_finite())
                        .map_or(self.speed, |s| s.clamp(0.05, 1000.0))
                }
                Some(("skip", v)) => skip = v.parse::<f64>().ok().filter(|s| *s >= 0.0),
                Some(("n", v)) => counter = v.parse().unwrap_or(counter),
                _ => {}
            }
        }
        if counter != self.counter {
            self.counter = counter;
            return skip.map(|s| s * 1e9);
        }
        None
    }
}

#[cfg(test)]
mod replay_control_tests {
    use super::*;

    #[test]
    fn the_control_file_pauses_sets_speed_and_skips_once() {
        let path = std::env::temp_dir().join(format!("downrange-ctl-test-{}", std::process::id()));
        let mut c = ReplayControl::new(Some(path.clone()), 1.0);
        assert_eq!(c.poll(), None, "no file yet: keep playing");
        assert!(!c.paused && c.speed == 1.0);
        std::fs::write(&path, "paused=1\nspeed=4\nskip=12.5\nn=1\n").unwrap();
        c.checked = Instant::now() - Duration::from_secs(1);
        assert_eq!(c.poll(), Some(12.5e9));
        assert!(c.paused && c.speed == 4.0);
        // Same counter: the skip is not taken twice. Rubbish is ignored.
        std::fs::write(&path, "paused=0\nspeed=banana\nskip=99\nn=1\nwhatever\n").unwrap();
        c.checked = Instant::now() - Duration::from_secs(1);
        assert_eq!(c.poll(), None);
        assert!(!c.paused && c.speed == 4.0);
        let _ = std::fs::remove_file(&path);
        assert_eq!(ReplayControl::new(None, 2.0).poll(), None);
    }
}

#[cfg(test)]
mod ccsds_tests {
    use super::*;

    const M: &str = r#"
downrange_schema = 2
[mission]
name = "sat"
[link]
framing = "ccsds"
[[packet]]
id = 1
name = "hk"
apid = 42
  [[packet.field]]
  name = "vbat"
  type = "u16"
  endian = "big"
  scale = 0.001
  unit = "V"
"#;

    fn packet(count: u16, mv: u16) -> Vec<u8> {
        let mut p = vec![0x00, 42];
        p.extend_from_slice(&(0xc000 | (count & 0x3fff)).to_be_bytes());
        p.extend_from_slice(&1u16.to_be_bytes());
        p.extend_from_slice(&mv.to_be_bytes());
        p
    }

    #[test]
    fn gaps_in_an_apids_count_are_counted_lost_across_the_wrap() {
        let mission = Arc::new(Mission::from_toml(M).unwrap());
        let mut core = DecodeCore::new(mission.clone());
        let mut store = ChannelStore::with_capacities(&mission.capacities);
        let stats = Stats::default();
        // 16382, 16383, 0 wrap cleanly; then 3 is two lost; then a repeat of 3 is late.
        for (i, c) in [16382u16, 16383, 0, 3, 3].iter().enumerate() {
            core.handle(&packet(*c, 7000 + i as u16), (i as u64 + 1) * 1_000_000, &mut store, &stats);
        }
        let g = |a: &AtomicU64| a.load(Relaxed);
        assert_eq!((g(&stats.seq_lost), g(&stats.seq_late), g(&stats.decode_errors)), (2, 1, 0));
        // The fourth packet (count 3, after the gap) is marked; the repeat after it is stored too.
        let ring = store.ring(ChannelId(0));
        let (_, v, q) = ring.get(ring.head() - 2).unwrap();
        assert!((v - 7.003).abs() < 1e-12, "{v}");
        assert_ne!(q & downrange_core::quality::AFTER_GAP, 0, "the sample after the gap is marked");
        let (_, _, q) = ring.get(ring.head() - 3).unwrap();
        assert_eq!(q & downrange_core::quality::AFTER_GAP, 0, "the wrap from 16383 to 0 is not a gap");
        assert!(!core.handle(&[0x00, 43, 0xc0, 0, 0, 0, 0], 9_000_000, &mut store, &stats));
        assert_eq!(g(&stats.decode_errors), 1, "an unknown APID is a decode error");
    }
}
