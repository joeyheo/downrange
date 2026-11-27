//! Connection to downranged. A background thread reads the stream into a local
//! copy of the channel store and the analysis results. The UI thread only ever
//! reads that copy.
//!
//! The link has no way to send anything to the daemon. If the UI hangs or
//! crashes, the daemon notices a closed or stalled socket and carries on.

#[cfg(not(target_arch = "wasm32"))]
use std::io;
#[cfg(not(target_arch = "wasm32"))]
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;
use web_time::Instant;

use downrange_core::analysis::{AnalysisUpdate, EventRec, PredictionRec, TransitionRec};
use downrange_core::ipc::{self, Block, Health, Hello, Message};
use downrange_core::store::ChannelRing;

#[derive(Debug, Clone, PartialEq)]
pub enum Conn {
    Connecting,
    Connected,
    /// Not connected. The string is the reason, shown to the operator.
    Lost(String),
}

/// Predictions kept on the UI side.
const PREDICTIONS_KEPT: usize = 4096;

pub struct Model {
    pub conn: Conn,
    pub hello: Option<Hello>,
    /// Measured channels.
    pub rings: Vec<ChannelRing>,
    /// Estimated series. A different id space from `rings`, never mixed with it.
    pub est_rings: Vec<ChannelRing>,
    pub predictions: Vec<PredictionRec>,
    pub events: Vec<EventRec>,
    pub transitions: Vec<TransitionRec>,
    /// Channels out of limits right now, as last reported by the daemon.
    pub alarms_active: Vec<downrange_core::limits::ActiveAlarm>,
    /// Limit level changes, oldest first. Bounded.
    pub alarm_log: Vec<downrange_core::limits::AlarmRec>,
    pub health: Health,
    /// Samples the daemon dropped from memory before this client read them.
    pub skipped: u64,
    pub messages: u64,
    pub last_message: Option<Instant>,
    /// Incremented on every (re)connect. Lets the UI reset per-connection state.
    pub generation: u64,
}

impl Default for Model {
    fn default() -> Self {
        Model {
            conn: Conn::Connecting,
            hello: None,
            rings: Vec::new(),
            est_rings: Vec::new(),
            predictions: Vec::new(),
            events: Vec::new(),
            transitions: Vec::new(),
            alarms_active: Vec::new(),
            alarm_log: Vec::new(),
            health: Health::default(),
            skipped: 0,
            messages: 0,
            last_message: None,
            generation: 0,
        }
    }
}

fn push_blocks(rings: &mut [ChannelRing], blocks: Vec<Block>, skipped: &mut u64) {
    for b in blocks {
        *skipped += b.skipped;
        let Some(ring) = rings.get_mut(b.channel as usize) else { continue };
        for i in 0..b.t_us.len() {
            ring.push(b.t_us[i], b.values[i], b.quality[i]);
        }
    }
}

impl Model {
    /// Apply one message from the daemon. All stream handling goes through here, so it can be tested without a socket.
    pub fn apply(&mut self, msg: Message, capacity: usize) {
        match msg {
            Message::Hello(h) => {
                self.rings = h.channels.iter().map(|_| ChannelRing::new(capacity)).collect();
                self.est_rings = h.estimated.iter().map(|_| ChannelRing::new(capacity)).collect();
                self.predictions.clear();
                self.events.clear();
                self.transitions.clear();
                self.alarms_active.clear();
                self.alarm_log.clear();
                self.hello = Some(*h);
                self.conn = Conn::Connected;
                self.skipped = 0;
                self.generation += 1;
            }
            Message::Data { health, blocks } => {
                self.health = health;
                push_blocks(&mut self.rings, blocks, &mut self.skipped);
            }
            Message::Estimated { blocks } => {
                let mut ignored = 0;
                push_blocks(&mut self.est_rings, blocks, &mut ignored);
            }
            Message::Analysis(AnalysisUpdate {
                predictions,
                events,
                transitions,
            }) => {
                self.predictions.extend(predictions);
                if self.predictions.len() > PREDICTIONS_KEPT {
                    let cut = self.predictions.len() - PREDICTIONS_KEPT;
                    self.predictions.drain(..cut);
                }
                for e in events {
                    match self.events.iter_mut().find(|x| x.id == e.id) {
                        Some(slot) => *slot = e,
                        None => {
                            if self.events.len() >= 4096 {
                                self.events.remove(0);
                            }
                            self.events.push(e)
                        }
                    }
                }
                self.transitions.extend(transitions);
            }
            Message::Alarms(u) => {
                self.alarms_active = u.active;
                self.alarm_log.extend(u.changes);
                if self.alarm_log.len() > downrange_core::limits::LOG_KEPT {
                    let cut = self.alarm_log.len() - downrange_core::limits::LOG_KEPT;
                    self.alarm_log.drain(..cut);
                }
            }
        }
        self.messages += 1;
    }
}

pub struct Link {
    pub model: Arc<Mutex<Model>>,
    pub addr: String,
    stop: Arc<AtomicBool>,
    /// In a browser tab there is no daemon to connect to: a recorded stream plays instead.
    #[cfg(target_arch = "wasm32")]
    replay: Mutex<Replay>,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Link {
    /// `capacity`: samples kept per channel on the UI side.
    /// `on_update` is called after every message, from the link thread.
    pub fn spawn(addr: String, capacity: usize, on_update: impl Fn() + Send + 'static) -> Link {
        let model = Arc::new(Mutex::new(Model::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (m, s, a) = (model.clone(), stop.clone(), addr.clone());
        std::thread::Builder::new()
            .name("downrange-link".into())
            .spawn(move || {
                while !s.load(Relaxed) {
                    let why = session(&a, capacity, &m, &s, &on_update)
                        .err()
                        .map(|e| e.to_string())
                        .unwrap_or_else(|| "closed".into());
                    m.lock().unwrap().conn = Conn::Lost(why);
                    on_update();
                    std::thread::sleep(Duration::from_millis(500));
                }
            })
            .expect("spawn link thread");
        Link { model, addr, stop }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn session(addr: &str, capacity: usize, model: &Mutex<Model>, stop: &AtomicBool, on_update: &impl Fn()) -> io::Result<()> {
    let sock = addr
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "address does not resolve"))?;
    let mut stream = TcpStream::connect_timeout(&sock, Duration::from_secs(1))?;
    // The daemon sends at a fixed rate even when no telemetry arrives. Silence means the daemon is gone or stuck.
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut scratch = Vec::new();
    let mut health_len = 0;
    while !stop.load(Relaxed) {
        ipc::read_message(&mut stream, &mut scratch)?;
        let msg = ipc::decode(&scratch, health_len).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        if let Message::Hello(h) = &msg {
            health_len = h.health_fields.len();
        }
        let mut m = model.lock().unwrap();
        m.apply(msg, capacity);
        m.last_message = Some(Instant::now());
        drop(m);
        on_update();
    }
    Ok(())
}

/// A recorded daemon stream: for each message, milliseconds since the start (u32 LE), its
/// length (u32 LE) and the message as the daemon sent it. `scripts/record-stream.py` writes it.
#[cfg(target_arch = "wasm32")]
pub struct Replay {
    data: &'static [u8],
    pos: usize,
    start: Option<Instant>,
    health_len: usize,
    capacity: usize,
}

#[cfg(target_arch = "wasm32")]
impl Link {
    pub fn replay(name: String, data: &'static [u8], capacity: usize) -> Link {
        Link {
            model: Arc::new(Mutex::new(Model::default())),
            addr: name,
            stop: Arc::new(AtomicBool::new(false)),
            replay: Mutex::new(Replay {
                data,
                pos: 0,
                start: None,
                health_len: 0,
                capacity,
            }),
        }
    }

    /// Apply every recorded message that is due by now. Called once per frame. At the end the
    /// recording starts again, the way a reconnect would: its first message resets the model.
    pub fn pump(&self) {
        let mut r = self.replay.lock().unwrap();
        let start = *r.start.get_or_insert_with(Instant::now);
        let due = start.elapsed().as_millis() as u64;
        let mut m = self.model.lock().unwrap();
        loop {
            let at = r.pos;
            let Some(head) = r.data.get(at..at + 8) else {
                r.pos = 0;
                r.start = Some(Instant::now());
                r.health_len = 0;
                break;
            };
            let t = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as u64;
            let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
            if t > due {
                break;
            }
            let Some(body) = r.data.get(at + 8..at + 8 + len) else {
                m.conn = Conn::Lost("the recorded stream is cut short".into());
                r.pos = r.data.len();
                break;
            };
            match ipc::decode(body, r.health_len) {
                Ok(mut msg) => {
                    if let Message::Hello(h) = &mut msg {
                        r.health_len = h.health_fields.len();
                        // Recorded from a live run, played back here: say so, not LIVE.
                        h.source = "replay".into();
                    }
                    m.apply(msg, r.capacity);
                    m.last_message = Some(Instant::now());
                }
                Err(e) => m.conn = Conn::Lost(format!("recorded stream: {e}")),
            }
            r.pos = at + 8 + len;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use downrange_core::analysis::{SeriesInfo, SeriesRole};
    use downrange_core::schema::ChannelInfo;

    fn hello() -> Message {
        Message::Hello(Box::new(Hello {
            protocol: ipc::PROTOCOL,
            mission: "m".into(),
            channels: vec![ChannelInfo::plain(0, "a.b", "m")],
            health_fields: vec![],
            source: "live".into(),
            estimated: vec![SeriesInfo {
                id: 0,
                name: "est.x".into(),
                unit: "m".into(),
                role: SeriesRole::Estimate,
                of: Some("a.b".into()),
                producer: "p".into(),
            }],
            analysis: None,
            daemon_version: String::new(),
        }))
    }

    fn block(channel: u16, t: &[i64], v: &[f64]) -> Block {
        Block {
            channel,
            first_index: 0,
            skipped: 0,
            t_us: t.to_vec(),
            values: v.to_vec(),
            quality: vec![0; t.len()],
        }
    }

    fn event(id: u64, revision: u64, refires: u32) -> EventRec {
        EventRec {
            id,
            revision,
            detector: "d".into(),
            claim: "anomaly".into(),
            summary: "s".into(),
            t_onset_us: 1,
            t_detect_us: 2,
            t_last_us: 3 + refires as i64,
            refires,
            statistic: 13.0,
            threshold: 12.0,
            rule: "r".into(),
            mean_residual: -1.0,
            residual_unit: "m".into(),
            mean_residual_sigmas: -1.2,
            samples: 9,
            channels: vec![],
            estimator: "e".into(),
            context: String::new(),
            candidates: vec![],
        }
    }

    #[test]
    fn measured_and_estimated_data_never_share_a_buffer() {
        let mut m = Model::default();
        m.apply(hello(), 64);
        m.apply(
            Message::Data {
                health: Health {
                    rx_frames: 3,
                    ..Default::default()
                },
                blocks: vec![block(0, &[1, 2], &[10.0, 11.0])],
            },
            64,
        );
        m.apply(
            Message::Estimated {
                blocks: vec![block(0, &[1, 2, 3], &[9.9, 10.9, 11.9])],
            },
            64,
        );
        assert_eq!(m.rings[0].head(), 2);
        assert_eq!(m.est_rings[0].head(), 3);
        assert_eq!(m.rings[0].latest().unwrap().1, 11.0);
        assert_eq!(m.est_rings[0].latest().unwrap().1, 11.9);
        assert_eq!(m.health.rx_frames, 3);
    }

    #[test]
    fn unknown_ids_non_finite_values_and_skips_are_handled() {
        let mut m = Model::default();
        m.apply(hello(), 64);
        // Channel ids the hello never announced are ignored, not a panic.
        m.apply(
            Message::Data {
                health: Health::default(),
                blocks: vec![block(7, &[1], &[1.0]), block(u16::MAX, &[1], &[1.0])],
            },
            64,
        );
        m.apply(
            Message::Estimated {
                blocks: vec![block(99, &[1], &[1.0])],
            },
            64,
        );
        assert_eq!((m.rings[0].head(), m.est_rings[0].head()), (0, 0));
        // Non-finite values are stored as they came. Showing them is the view's job.
        m.apply(
            Message::Data {
                health: Health::default(),
                blocks: vec![block(0, &[1, 2], &[f64::NAN, f64::INFINITY])],
            },
            64,
        );
        assert!(m.rings[0].get(0).unwrap().1.is_nan());
        // The daemon reporting skipped samples adds up on the client.
        let mut b = block(0, &[3], &[1.0]);
        b.skipped = 41;
        m.apply(
            Message::Data {
                health: Health::default(),
                blocks: vec![b],
            },
            64,
        );
        assert_eq!(m.skipped, 41);
        // Data before any hello is ignored.
        let mut fresh = Model::default();
        fresh.apply(
            Message::Data {
                health: Health::default(),
                blocks: vec![block(0, &[1], &[1.0])],
            },
            64,
        );
        assert!(fresh.rings.is_empty());
    }

    #[test]
    fn events_update_in_place_and_a_reconnect_starts_clean() {
        let mut m = Model::default();
        m.apply(hello(), 64);
        m.apply(
            Message::Analysis(AnalysisUpdate {
                events: vec![event(0, 1, 0)],
                ..Default::default()
            }),
            64,
        );
        m.apply(
            Message::Analysis(AnalysisUpdate {
                events: vec![event(0, 2, 5), event(1, 3, 0)],
                ..Default::default()
            }),
            64,
        );
        assert_eq!(m.events.len(), 2);
        assert_eq!((m.events[0].refires, m.events[0].revision), (5, 2));
        m.apply(
            Message::Data {
                health: Health::default(),
                blocks: vec![block(0, &[1], &[1.0])],
            },
            64,
        );
        let gen = m.generation;
        // The daemon restarted: a new hello arrives on the new connection.
        m.apply(hello(), 64);
        assert_eq!(m.generation, gen + 1);
        assert!(m.events.is_empty() && m.predictions.is_empty() && m.transitions.is_empty());
        assert_eq!((m.rings[0].head(), m.skipped), (0, 0));
    }
}
