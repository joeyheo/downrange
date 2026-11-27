//! The daemon without threads or sockets, for a console in a browser tab.
//!
//! A tab has no UDP port to listen on and no second thread to decode on, so the page hands
//! each frame to `Tab::push` and asks for the client stream with `Tab::drain`. Everything in
//! between is the daemon's own code: `DecodeCore` checks, decodes, derives and checks limits,
//! the analysis engine runs on what it taps, and `server::Client` writes the messages a TCP
//! client would get. A recording replayed through a `Tab` gives the same digests as one
//! replayed through the daemon (tested below).
//!
//! Decode and analysis run inline here, one after the other. In the daemon they are on
//! separate threads behind a bounded queue, so a slow analysis module there costs analysis
//! input, never decode time. Here a slow module slows the page down instead.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};

use downrange_core::ipc::{encode_hello, Health, Hello};
use downrange_core::limits::LimitSpec;
use downrange_core::schema::Mission;
use downrange_core::store::ChannelStore;
use web_time::Instant;

use crate::analysis::{AnalysisState, Engine};
use crate::server::{hello_for, Client};
use downrange_core::ipc::REC_OFF;

use crate::{make_engine, DecodeCore, Options, Stats};

/// Queue capacity reported in health. There is no queue here; this is what a console expects
/// to divide by, so the bars read empty rather than full.
const QUEUE: usize = 8192;

pub struct Tab {
    /// The mission as loaded, before any limit change. Limit changes apply on top of this,
    /// the same way the daemon applies a `limits.toml` on top of its mission file.
    base: Arc<Mission>,
    core: DecodeCore,
    store: Mutex<ChannelStore>,
    engine: Engine,
    analysis: Mutex<AnalysisState>,
    stats: Arc<Stats>,
    start: Instant,
    hello: Hello,
    client: Option<Client>,
    recording: Option<Recording>,
}

/// Raw frames being recorded in memory, as the daemon's `--record` writes them to a file.
struct Recording {
    recorder: crate::record::Recorder,
    memory: crate::record::Memory,
    frame: Box<crate::Frame>,
}

/// Largest recording kept in a tab. Past it recording stops, and what was recorded is kept.
pub const MAX_RECORDING_BYTES: usize = 256 << 20;

impl Tab {
    /// `source` is what the console shows: "live" or "replay".
    pub fn new(mission: Arc<Mission>, source: &str) -> Result<Tab, String> {
        let stats = Arc::new(Stats::default());
        let opts = Options::new(mission.clone());
        let (engine, analysis) = make_engine(&opts, None, &stats).map_err(|e| e.to_string())?;
        let analysis = Arc::try_unwrap(analysis)
            .map_err(|_| "analysis state is shared".to_string())?
            .into_inner()
            .unwrap();
        stats.rec_state.store(REC_OFF, Relaxed);
        stats.store_bytes_max.store(mission.store_bytes_when_full() as u64, Relaxed);
        let hello = hello_for(source, &mission, &analysis);
        Ok(Tab {
            core: DecodeCore::new(mission.clone()),
            store: Mutex::new(ChannelStore::with_capacities(&mission.capacities)),
            base: mission,
            engine,
            analysis: Mutex::new(analysis),
            stats,
            start: Instant::now(),
            hello,
            client: None,
            recording: None,
        })
    }

    pub fn mission(&self) -> &Mission {
        &self.base
    }

    /// Nanoseconds since this engine started, on the same clock `push` expects.
    pub fn now_ns(&self) -> u64 {
        self.start.elapsed().as_nanos() as u64
    }

    /// One datagram, received `rx_mono_ns` after the engine started. Decoded, derived, checked
    /// against limits and given to analysis before this returns.
    pub fn push(&mut self, data: &[u8], rx_mono_ns: u64) {
        self.stats.rx_frames.fetch_add(1, Relaxed);
        self.stats.rx_bytes.fetch_add(data.len() as u64, Relaxed);
        self.stats.last_rx_mono_ns.store(self.now_ns(), Relaxed);
        // The daemon drops these before recording or decoding. So does this.
        if data.len() > downrange_core::wire::MAX_FRAME {
            self.stats.rx_oversize.fetch_add(1, Relaxed);
            return;
        }
        self.record(data, rx_mono_ns);
        let st = &self.stats;
        st.dec_enq.fetch_add(1, Relaxed);
        {
            let mut s = self.store.lock().unwrap();
            self.core.handle(data, rx_mono_ns, &mut s, st);
            st.store_bytes.store(s.allocated_bytes() as u64, Relaxed);
            st.store_evicted.store(s.evicted(), Relaxed);
        }
        if !self.core.tapped.is_empty() && self.engine.active() {
            st.ana_enq.fetch_add(1, Relaxed);
            self.engine.feed(&self.core.tapped, &self.analysis, st);
            st.ana_deq.fetch_add(1, Relaxed);
        }
        st.dec_deq.fetch_add(1, Relaxed);
    }

    /// The client stream since the last call, as length-prefixed messages: `ipc::read_message`
    /// reads them. The first call starts with the hello.
    pub fn drain(&mut self, buf: &mut Vec<u8>) {
        let health = self.health();
        let client = match &mut self.client {
            Some(c) => c,
            None => {
                encode_hello(&self.hello, buf);
                self.client
                    .insert(Client::new(&self.hello, &self.store.lock().unwrap(), &self.analysis.lock().unwrap()))
            }
        };
        client.next(buf, &health, &self.store, &self.analysis, &self.stats);
    }

    /// Start recording raw frames, from the next one. The recording carries the mission, so it
    /// replays anywhere the daemon or this engine runs.
    pub fn start_recording(&mut self) -> Result<(), String> {
        if self.recording.is_some() {
            return Ok(());
        }
        let memory = crate::record::Memory::default();
        let recorder = crate::record::Recorder::to_sink(Box::new(memory.clone()), &self.base, None).map_err(|e| e.to_string())?;
        self.recording = Some(Recording {
            recorder,
            memory,
            frame: Box::new(crate::Frame {
                rx_mono_ns: 0,
                rx_wall_ns: 0,
                len: 0,
                data: [0; downrange_core::wire::MAX_FRAME],
            }),
        });
        self.stats.rec_state.store(downrange_core::ipc::REC_ON, Relaxed);
        Ok(())
    }

    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    /// Frame bytes recorded so far. The file is a little larger: headers and its index.
    pub fn recorded_bytes(&self) -> usize {
        if self.recording.is_some() {
            self.stats.rec_bytes.load(Relaxed) as usize
        } else {
            0
        }
    }

    /// Stop and return the MCAP file. None if nothing was being recorded.
    pub fn stop_recording(&mut self) -> Option<Result<Vec<u8>, String>> {
        let r = self.recording.take()?;
        self.stats.rec_state.store(REC_OFF, Relaxed);
        Some(r.recorder.finish().map(|()| r.memory.bytes()).map_err(|e| e.to_string()))
    }

    fn record(&mut self, data: &[u8], rx_mono_ns: u64) {
        let Some(r) = self.recording.as_mut() else { return };
        let st = &self.stats;
        st.rec_enq.fetch_add(1, Relaxed);
        if r.memory.len() + data.len() > MAX_RECORDING_BYTES {
            st.rec_dropped.fetch_add(1, Relaxed);
            st.rec_deq.fetch_add(1, Relaxed);
            return;
        }
        r.frame.rx_mono_ns = rx_mono_ns;
        r.frame.rx_wall_ns = web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        r.frame.len = data.len() as u16;
        r.frame.data[..data.len()].copy_from_slice(data);
        match r.recorder.write(&r.frame) {
            Ok(()) => {
                st.rec_frames.fetch_add(1, Relaxed);
                st.rec_bytes.fetch_add(data.len() as u64, Relaxed);
            }
            Err(_) => {
                st.rec_errors.fetch_add(1, Relaxed);
                st.rec_state.store(downrange_core::ipc::REC_FAILED, Relaxed);
            }
        }
        st.rec_deq.fetch_add(1, Relaxed);
    }

    pub fn health(&self) -> Health {
        self.stats.health(self.start, QUEUE)
    }

    pub fn digest(&self) -> downrange_core::Digest {
        self.core.digest
    }

    pub fn alarm_digest(&self) -> u64 {
        self.stats.alarm_digest.load(Relaxed)
    }

    /// Replace the limits, the way the daemon takes a changed `limits.toml`: channels not named
    /// keep what the mission file says. Applied from the next frame. Returns the limits now in
    /// force, in channel order.
    pub fn set_limits(&mut self, limits: &BTreeMap<String, LimitSpec>) -> Result<Vec<Option<LimitSpec>>, String> {
        let m = (*self.base).clone().with_limits(limits)?;
        *self.stats.limits_new.lock().unwrap() = Some(m.limits.clone());
        *self.stats.limits_now.lock().unwrap() = Some(m.limits.clone());
        for (c, spec) in self.hello.channels.iter_mut().zip(&m.limits) {
            c.limit = *spec;
        }
        Ok(m.limits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use downrange_core::ipc::{self, Message};

    fn frames(n: usize) -> (Arc<Mission>, Vec<Vec<u8>>) {
        let mission = Arc::new(Mission::from_toml(downrange_gen::DEMO_MISSION_TOML).unwrap());
        let mut rocket = downrange_gen::DemoRocket::new(7, None);
        let mut framer = downrange_gen::Framer::new(Default::default(), 7);
        let mut out = Vec::new();
        while out.len() < n {
            let p = rocket.next_packet();
            framer.push(&p, |b| out.push(b.to_vec()));
        }
        (mission, out)
    }

    fn messages(bytes: &[u8]) -> Vec<Message> {
        let mut r = bytes;
        let (mut out, mut scratch, mut health_len) = (Vec::new(), Vec::new(), 0);
        while !r.is_empty() {
            ipc::read_message(&mut r, &mut scratch).unwrap();
            let m = ipc::decode(&scratch, health_len).unwrap();
            if let Message::Hello(h) = &m {
                health_len = h.health_fields.len();
            }
            out.push(m);
        }
        out
    }

    #[test]
    fn same_digest_as_the_daemon_decode_path() {
        let (mission, fr) = frames(3000);
        let mut tab = Tab::new(mission.clone(), "live").unwrap();
        let mut core = DecodeCore::new(mission.clone());
        let mut store = ChannelStore::with_capacities(&mission.capacities);
        let stats = Stats::default();
        for (i, f) in fr.iter().enumerate() {
            let t = i as u64 * 1_000_000;
            tab.push(f, t);
            core.handle(f, t, &mut store, &stats);
        }
        assert_eq!(tab.digest(), core.digest);
        assert_ne!(tab.digest(), DecodeCore::new(mission).digest);
        assert_eq!(tab.health().decoded_frames, stats.decoded_frames.load(Relaxed));
        // Too long for a frame: counted, not decoded, not recorded.
        tab.start_recording().unwrap();
        tab.push(&vec![0u8; downrange_core::wire::MAX_FRAME + 1], 0);
        assert_eq!(tab.health().rx_oversize, 1);
        assert_eq!(tab.health().rec_frames, 0);
    }

    #[test]
    fn drain_starts_with_hello_then_carries_every_sample() {
        let (mission, fr) = frames(500);
        let mut tab = Tab::new(mission.clone(), "replay").unwrap();
        let mut buf = Vec::new();
        for (i, f) in fr.iter().enumerate() {
            tab.push(f, i as u64 * 1_000_000);
            if i % 50 == 0 {
                tab.drain(&mut buf);
            }
        }
        tab.drain(&mut buf);
        let msgs = messages(&buf);
        let Message::Hello(h) = &msgs[0] else {
            panic!("first message is not hello")
        };
        assert_eq!(h.source, "replay");
        assert_eq!(h.channels.len(), mission.channels.len());
        assert!(msgs[1..].iter().all(|m| !matches!(m, Message::Hello(_))));
        let sent: usize = msgs
            .iter()
            .map(|m| match m {
                Message::Data { blocks, .. } => blocks.iter().map(|b| b.t_us.len()).sum(),
                _ => 0,
            })
            .sum();
        assert_eq!(sent as u64, tab.health().samples);
    }

    #[test]
    fn limit_change_takes_effect_and_is_reported() {
        let (mission, fr) = frames(2000);
        let mut tab = Tab::new(mission.clone(), "live").unwrap();
        let name = mission
            .channels
            .iter()
            .find(|c| c.name == "baro.alt")
            .expect("demo mission has baro.alt")
            .name
            .clone();
        let mut l = BTreeMap::new();
        l.insert(name, toml::from_str::<LimitSpec>("warn_high = -1e9").unwrap());
        let now = tab.set_limits(&l).unwrap();
        assert!(now.iter().flatten().count() >= 1);
        let mut buf = Vec::new();
        for (i, f) in fr.iter().enumerate() {
            tab.push(f, i as u64 * 1_000_000);
        }
        tab.drain(&mut buf);
        assert!(tab.health().alarms_warn >= 1);
        assert!(messages(&buf).iter().any(|m| matches!(m, Message::Alarms(a) if !a.active.is_empty())));
        assert!(tab.set_limits(&BTreeMap::from([("no.such".to_string(), LimitSpec::default())])).is_err());
    }

    #[test]
    fn a_recording_made_in_a_tab_replays_to_the_same_digest() {
        let (mission, fr) = frames(1500);
        let mut tab = Tab::new(mission.clone(), "live").unwrap();
        tab.start_recording().unwrap();
        for (i, f) in fr.iter().enumerate() {
            tab.push(f, i as u64 * 1_000_000);
        }
        let mcap = tab.stop_recording().unwrap().unwrap();
        assert!(!tab.is_recording());
        let file = crate::record::read_bytes(&mcap).unwrap();
        assert_eq!(file.frames.len(), fr.len());
        assert!(!file.info.truncated);
        let mut again = Tab::new(mission, "replay").unwrap();
        for f in &file.frames {
            again.push(&f.data, f.rx_mono_ns);
        }
        assert_eq!(again.digest(), tab.digest());
    }
}
