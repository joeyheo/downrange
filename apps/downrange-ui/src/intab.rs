//! A workspace opened in a browser tab, and what feeds it.
//!
//! On a computer, `downrange open` starts the daemon and the console reads its stream over
//! TCP. A tab can't start programs or open sockets, so the daemon's own decode, limits and
//! analysis run in the tab (`downranged::tab::Tab`) and the console reads the same stream from
//! there. What feeds it is one of:
//!
//! - a template's simulator, the code `downrange-gen --scenario` runs;
//! - the rows of a CSV log, through the importer `downranged import` uses;
//! - a recording (`.mcap`) made by the daemon or in a tab;
//! - text lines from a serial port, through the packer `downrange-feed` uses.
//!
//! A workspace here is all text, so it can be kept in the browser's storage and given back as
//! files. Nothing in this module touches the browser; `web.rs` does that.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use downrange_core::limits::LimitSpec;
use downrange_core::schema::Mission;
use downrange_setup::devices::DeviceFeed;
use downrange_setup::feed::{Encoder, Format, LineFeed};
use downrange_setup::workspace::{Input, WorkspaceFile, TEMPLATES};
use downranged::tab::Tab;
use serde::{Deserialize, Serialize};
use web_time::Instant;

/// Everything a workspace is made of, as the files on a computer would hold it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Workspace {
    /// Where it is kept in this browser: "template-rocket", "import-flight-log", ...
    pub key: String,
    pub name: String,
    pub about: String,
    /// mission.toml
    pub mission: String,
    /// system.toml, if the workspace has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    /// layout.toml. None: pages are generated from the mission.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<String>,
    /// limits.toml, the limits set in the console on top of the mission file's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limits: Option<String>,
    /// A built-in simulator that feeds it, as in workspace.toml.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub simulator: Option<String>,
    /// How text lines are read, as in workspace.toml's [input].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<Input>,
}

/// limits.toml: `[limits]` with one table per channel, the file the daemon reloads.
#[derive(Debug, Default, Deserialize)]
struct LimitsFile {
    #[serde(default)]
    limits: BTreeMap<String, LimitSpec>,
}

pub fn parse_limits(text: &str) -> Result<BTreeMap<String, LimitSpec>, String> {
    toml::from_str::<LimitsFile>(text).map(|f| f.limits).map_err(|e| format!("limits: {e}"))
}

/// A template's maps name its imagery pack `imagery.pmtiles`. In a browser the pack is on the
/// site, at `tiles/<template>.pmtiles` beside the page, where the site build copies it.
fn web_tiles(layout: &str, id: &str) -> String {
    if cfg!(target_arch = "wasm32") {
        layout.replace("tiles = \"imagery.pmtiles\"", &format!("tiles = \"tiles/{id}.pmtiles\""))
    } else {
        layout.to_string()
    }
}

impl Workspace {
    /// One of the templates built into the program.
    pub fn template(id: &str) -> Option<Workspace> {
        let t = TEMPLATES.iter().find(|t| t.id == id)?;
        let file = |name: &str| t.files.iter().find(|f| f.0 == name).map(|f| f.1.to_string());
        let ws: WorkspaceFile = toml::from_str(&file("workspace.toml")?).ok()?;
        Some(Workspace {
            key: format!("template-{id}"),
            name: t.title.into(),
            about: t.what.into(),
            mission: file("mission.toml")?,
            system: file("system.toml"),
            layout: file("layout.toml").map(|l| web_tiles(&l, id)),
            limits: None,
            simulator: ws.simulator,
            input: ws.input,
        })
    }

    /// A ground device's own console: its mission and layout, waiting for its serial port.
    pub fn device(id: &str) -> Option<Workspace> {
        let d = downrange_setup::devices::device(id)?;
        Some(Workspace {
            key: format!("device-{id}"),
            name: d.title.into(),
            about: format!("{}. Connect its serial port under Input.", d.what),
            mission: d.mission.into(),
            layout: Some(d.layout.into()),
            input: Some(Input {
                source: "serial".into(),
                device: id.into(),
                ..Default::default()
            }),
            ..Default::default()
        })
    }

    /// A new workspace with a small mission file to rename, opened in the layout editor.
    pub fn blank(name: &str) -> Result<Workspace, String> {
        let (mission, _) = downrange_setup::workspace::blank_files(name)?;
        let name = if name.trim().is_empty() { "My console" } else { name.trim() };
        Ok(Workspace {
            key: format!("blank-{}", downrange_setup::workspace::folder_name(name)),
            name: name.into(),
            about: "A new console. Its mission file has three fields to rename.".into(),
            mission,
            ..Default::default()
        })
    }

    /// The mission with its system definition, as the daemon loads it.
    pub fn load(&self) -> Result<Arc<Mission>, String> {
        let mut m = Mission::from_toml(&self.mission).map_err(|e| format!("mission.toml: {e}"))?;
        if let Some(s) = &self.system {
            m = m.with_system(s).map_err(|e| format!("system.toml: {e}"))?;
        }
        Ok(Arc::new(m))
    }

    /// The line reader for this workspace's [input]. With no [input]: CSV with a header line,
    /// stamped as lines arrive. `format` ("csv", "kv", "json") overrides the format.
    pub fn line_feed(&self, format: Option<&str>) -> Result<LineFeed, String> {
        let enc = Encoder::from_mission(&self.mission)?;
        let input = self.input.clone().unwrap_or_default();
        let format = match format.unwrap_or(input.format.as_str()) {
            "" | "csv" => Format::Csv,
            "json" | "jsonl" => Format::Json,
            "kv" => Format::Kv,
            other => return Err(format!("[input] format '{other}': use csv, json or kv")),
        };
        let time = match input.time.trim() {
            "" => None,
            t => Some(t.rsplit_once(':').ok_or("[input] time needs <name>:<unit>, for example time_ms:ms")?),
        };
        let mut feed = LineFeed::new(enc, format, time)?;
        for (from, to) in &input.map {
            feed.map(from, to)?;
        }
        if !input.columns.is_empty() {
            feed.set_columns(&input.columns.iter().map(String::as_str).collect::<Vec<_>>());
        }
        Ok(feed)
    }
}

/// A file a person gave the page, opened as a workspace with its data.
pub struct Opened {
    pub workspace: Workspace,
    /// Frames to replay: receive time in nanoseconds from the first, and the frame.
    pub frames: Vec<(u64, Vec<u8>)>,
    /// What happened, in a sentence, for the console's note line.
    pub note: String,
}

fn stem(file_name: &str) -> &str {
    file_name.rsplit_once('.').map_or(file_name, |(s, _)| s)
}

/// A CSV log: the importer proposes the mission and pages, as `downranged import` does, and
/// the rows become frames to replay. A definition table (one row per field) gives a mission
/// with no data, waiting for a serial port.
pub fn import_csv(file_name: &str, text: &str) -> Result<Opened, String> {
    let a = downranged::import::analyze(text, file_name)?;
    let built = downrange_setup::project::build(&a.proposal, &[], file_name)?;
    Mission::from_toml(&built.mission_toml).map_err(|e| format!("the proposed mission file does not load: {e}"))?;
    let mut frames = Vec::new();
    let note = if a.proposal.source == downrange_setup::infer::Source::DataLog {
        let rows = downrange_setup::project::frames(&a.table, &a.proposal, &built.mission_toml, |rel_ns, _wall, bytes| {
            frames.push((rel_ns, bytes.to_vec()))
        })?;
        let mut n = format!(
            "{file_name}: {} channels, {} frames, pages {}.",
            a.proposal.used().count(),
            rows.frames,
            built.pages.join(", ")
        );
        if rows.rows_without_time > 0 {
            n.push_str(&format!(" {} rows had no readable time and were left out.", rows.rows_without_time));
        }
        if rows.cells_unreadable > 0 {
            n.push_str(&format!(" {} cells were not numbers or known states.", rows.cells_unreadable));
        }
        n
    } else {
        format!("{file_name} describes fields, not samples: the mission is made, and it waits for data.")
    };
    Ok(Opened {
        workspace: Workspace {
            key: format!("import-{}", downrange_setup::workspace::folder_name(stem(file_name))),
            name: stem(file_name).into(),
            about: format!("Imported from {file_name}."),
            mission: built.mission_toml,
            layout: Some(built.layout_toml),
            ..Default::default()
        },
        frames,
        note,
    })
}

/// A recording. It carries its mission (and system definition), so it opens on its own.
pub fn open_recording(file_name: &str, bytes: &[u8]) -> Result<Opened, String> {
    let file = downranged::record::read_bytes(bytes).map_err(|e| format!("{file_name}: {e}"))?;
    let mission = file
        .info
        .mission_toml
        .clone()
        .ok_or(format!("{file_name} has no mission in it, so it can't be decoded here"))?;
    let t0 = file.frames.first().map_or(0, |f| f.rx_mono_ns);
    let frames: Vec<(u64, Vec<u8>)> = file.frames.into_iter().map(|f| (f.rx_mono_ns.saturating_sub(t0), f.data)).collect();
    let mut note = format!("{file_name}: {} frames.", frames.len());
    if file.info.truncated {
        note.push_str(" The file ends without its index, so it was cut off while recording. Everything before the cut is here.");
    }
    Ok(Opened {
        workspace: Workspace {
            key: format!("recording-{}", downrange_setup::workspace::folder_name(stem(file_name))),
            name: stem(file_name).into(),
            about: format!("Recording {file_name}."),
            mission,
            system: file.info.system_toml,
            ..Default::default()
        },
        frames,
        note,
    })
}

/// A mission file on its own: a console that waits for data from a serial port.
pub fn open_mission(file_name: &str, text: &str) -> Result<Opened, String> {
    let m = Mission::from_toml(text).map_err(|e| format!("{file_name}: {e}"))?;
    Ok(Opened {
        workspace: Workspace {
            key: format!("mission-{}", downrange_setup::workspace::folder_name(&m.name)),
            name: m.name.clone(),
            about: format!("Mission file {file_name}."),
            mission: text.into(),
            ..Default::default()
        },
        frames: Vec::new(),
        note: format!("{file_name}: {} channels. Connect a serial port to see data.", m.channels.len()),
    })
}

/// Playback position, in nanoseconds of data time. It moves with the clock times the speed,
/// stands still while paused, and jumps on a skip. A tab the browser puts to sleep stops it:
/// no step counts more than a second of clock time, so coming back is not an avalanche.
#[derive(Debug, Clone)]
pub struct Clock {
    pub pos_ns: f64,
    pub speed: f64,
    pub paused: bool,
    /// Run fast until the data reaches this time, then at `speed`. For a demo that should open
    /// mid-run: the console still sees every packet on the way, so the sequence and limits
    /// follow what happened, but it takes only a few seconds.
    pub catch_up_to_ns: f64,
    /// The speed the last step ran at: `speed`, or faster while catching up.
    pub now_speed: f64,
    last: Option<Instant>,
}

const MAX_STEP_NS: f64 = 1e9;
/// How long catching up takes, in seconds of real time.
const CATCH_UP_S: f64 = 4.0;

impl Clock {
    pub fn new(speed: f64) -> Clock {
        Clock {
            pos_ns: 0.0,
            speed,
            paused: false,
            catch_up_to_ns: 0.0,
            now_speed: speed,
            last: None,
        }
    }

    fn advance(&mut self) -> f64 {
        let now = Instant::now();
        self.now_speed = if self.pos_ns < self.catch_up_to_ns {
            self.speed.max(self.catch_up_to_ns / (CATCH_UP_S * 1e9))
        } else {
            self.speed
        };
        if let (Some(last), false) = (self.last, self.paused) {
            self.pos_ns += (now.duration_since(last).as_nanos() as f64).min(MAX_STEP_NS) * self.now_speed;
        }
        self.last = Some(now);
        self.pos_ns
    }
}

enum Data {
    Simulator {
        scenario: Box<downrange_gen::Scenario>,
        framer: downrange_gen::Framer,
        pending: Option<downrange_gen::Packet>,
    },
    Frames {
        frames: Vec<(u64, Vec<u8>)>,
        next: usize,
    },
    Lines {
        feed: Box<LineFeed>,
        queue: VecDeque<String>,
    },
    /// A ground device's bytes, through its decoder, as `downrange-feed --device` reads them.
    Device {
        feed: Box<DeviceFeed>,
        queue: VecDeque<Vec<u8>>,
    },
    Nothing,
}

/// Most frames handled in one step, so one step can't freeze the page.
const MAX_FRAMES_PER_STEP: usize = 50_000;
/// Lines waiting to be read. Past this the oldest are dropped and counted.
const MAX_QUEUED_LINES: usize = 100_000;

/// The in-tab daemon and what feeds it.
pub struct Feed {
    pub tab: Tab,
    data: Data,
    pub clock: Clock,
    /// Lines dropped because they came faster than the page read them.
    pub lines_dropped: u64,
    /// The same for a device's bytes.
    pub bytes_dropped: u64,
}

impl Feed {
    /// The workspace's own data: its simulator, the frames given, or nothing (wait for lines).
    /// Frames make it a replay; a simulator or nothing make it live.
    pub fn new(ws: &Workspace, frames: Vec<(u64, Vec<u8>)>) -> Result<Feed, String> {
        let mission = ws.load()?;
        let (data, source, speed) = if !frames.is_empty() {
            (Data::Frames { frames, next: 0 }, "replay", 1.0)
        } else if let Some(name) = &ws.simulator {
            let scenario = downrange_gen::Scenario::new(name, 1).ok_or(format!("no simulator called '{name}'"))?;
            let data = Data::Simulator {
                scenario: Box::new(scenario),
                framer: downrange_gen::Framer::new(Default::default(), 1),
                pending: None,
            };
            (data, "live", downrange_gen::Scenario::default_speed(name))
        } else {
            (Data::Nothing, "live", 1.0)
        };
        let mut tab = Tab::new(mission, source)?;
        if let Some(text) = &ws.limits {
            tab.set_limits(&parse_limits(text)?)?;
        }
        Ok(Feed {
            tab,
            data,
            clock: Clock::new(speed),
            lines_dropped: 0,
            bytes_dropped: 0,
        })
    }

    /// Read text lines from now on, instead of the simulator.
    pub fn use_lines(&mut self, feed: LineFeed) {
        self.data = Data::Lines {
            feed: Box::new(feed),
            queue: VecDeque::new(),
        };
    }

    pub fn reads_lines(&self) -> bool {
        matches!(self.data, Data::Lines { .. } | Data::Device { .. })
    }

    /// Read a ground device's bytes from now on.
    pub fn use_device(&mut self, feed: DeviceFeed) {
        self.data = Data::Device {
            feed: Box::new(feed),
            queue: VecDeque::new(),
        };
    }

    /// Bytes from the device, read when the page next steps. Past 4 MB waiting, the oldest go.
    pub fn bytes(&mut self, chunk: Vec<u8>) {
        if let Data::Device { queue, .. } = &mut self.data {
            while queue.iter().map(Vec::len).sum::<usize>() > 4 << 20 {
                if let Some(c) = queue.pop_front() {
                    self.bytes_dropped += c.len() as u64;
                }
            }
            queue.push_back(chunk);
        }
    }

    /// Device counters, if a device is being read.
    pub fn device_stats(&self) -> Option<&downrange_setup::devices::DeviceStats> {
        match &self.data {
            Data::Device { feed, .. } => Some(&feed.stats),
            _ => None,
        }
    }

    /// Line counters, if lines are being read: lines, frames, unreadable lines, unknown names.
    pub fn line_stats(&self) -> Option<&downrange_setup::feed::FeedStats> {
        match &self.data {
            Data::Lines { feed, .. } => Some(&feed.stats),
            _ => None,
        }
    }

    /// One line of text, read when the page next steps.
    pub fn line(&mut self, line: String) {
        if let Data::Lines { queue, .. } = &mut self.data {
            if queue.len() >= MAX_QUEUED_LINES {
                queue.pop_front();
                self.lines_dropped += 1;
            }
            queue.push_back(line);
        }
    }

    /// A replay that has played every frame.
    pub fn ended(&self) -> bool {
        matches!(&self.data, Data::Frames { frames, next } if *next >= frames.len())
    }

    /// Replay progress: seconds played and seconds in all.
    pub fn progress(&self) -> Option<(f64, f64)> {
        match &self.data {
            Data::Frames { frames, .. } => Some((self.clock.pos_ns * 1e-9, frames.last().map_or(0.0, |f| f.0 as f64 * 1e-9))),
            _ => None,
        }
    }

    /// Move the data forward to now, then append the client stream to `out`.
    pub fn step(&mut self, out: &mut Vec<u8>) {
        let pos_ns = self.clock.advance();
        let tab = &mut self.tab;
        let mut handled = 0usize;
        match &mut self.data {
            Data::Simulator { scenario, framer, pending } => {
                let due_us = (pos_ns / 1e3) as u64;
                let now = tab.now_ns();
                let speed = self.clock.now_speed.max(1e-6);
                while handled < MAX_FRAMES_PER_STEP {
                    let p = pending.take().unwrap_or_else(|| scenario.next_packet());
                    if p.t_us > due_us {
                        *pending = Some(p);
                        break;
                    }
                    // Stamped with when it was due, not when this step ran, as if it had been
                    // sent on time over a link. The daemon's clock tracking sees an even stream.
                    let late_ns = ((due_us - p.t_us) as f64 * 1e3 / speed) as u64;
                    let rx = now.saturating_sub(late_ns);
                    framer.push(&p, |b| {
                        tab.push(b, rx);
                        handled += 1;
                    });
                }
            }
            Data::Frames { frames, next } => {
                while *next < frames.len() && (frames[*next].0 as f64) <= pos_ns && handled < MAX_FRAMES_PER_STEP {
                    let (t, bytes) = &frames[*next];
                    tab.push(bytes, *t);
                    *next += 1;
                    handled += 1;
                }
            }
            Data::Lines { feed, queue } => {
                let now = tab.now_ns();
                while let Some(line) = queue.pop_front() {
                    feed.line(&line, now / 1000, |b| tab.push(b, now));
                    handled += 1;
                    if handled >= MAX_FRAMES_PER_STEP {
                        break;
                    }
                }
            }
            Data::Device { feed, queue } => {
                let now = tab.now_ns();
                while let Some(chunk) = queue.pop_front() {
                    feed.push(&chunk, now / 1000, |b| tab.push(b, now));
                    handled += 1;
                    if handled >= MAX_FRAMES_PER_STEP {
                        break;
                    }
                }
            }
            Data::Nothing => {}
        }
        tab.drain(out);
    }

    /// Replay only: skip ahead. What is skipped is still decoded, so limits and events stay right.
    pub fn skip(&mut self, seconds: f64) {
        if matches!(self.data, Data::Frames { .. }) {
            self.clock.pos_ns += seconds * 1e9;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use downrange_core::ipc::{self, Message};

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
    fn a_demo_catches_up_fast_then_runs_at_its_own_speed() {
        let mut c = Clock::new(4.0);
        c.catch_up_to_ns = 100e9;
        c.advance();
        assert_eq!(c.now_speed, 25.0, "100 s in 4 s");
        c.pos_ns = 100e9;
        c.advance();
        assert_eq!(c.now_speed, 4.0);
        // A template that runs faster than the catch-up would doesn't slow down for it.
        let mut c = Clock::new(60.0);
        c.catch_up_to_ns = 100e9;
        c.advance();
        assert_eq!(c.now_speed, 60.0);
    }

    #[test]
    fn every_template_opens_and_its_simulator_produces_data() {
        for t in TEMPLATES {
            let ws = Workspace::template(t.id).unwrap();
            assert!(ws.simulator.is_some(), "{}", t.id);
            let mut feed = Feed::new(&ws, Vec::new()).unwrap_or_else(|e| panic!("{}: {e}", t.id));
            feed.clock.pos_ns = 20e9;
            let mut out = Vec::new();
            feed.step(&mut out);
            let msgs = messages(&out);
            assert!(matches!(&msgs[0], Message::Hello(h) if h.source == "live"), "{}", t.id);
            let h = feed.tab.health();
            assert!(h.decoded_frames > 0, "{}: nothing decoded", t.id);
            assert_eq!(h.crc_errors + h.decode_errors + h.wire_errors, 0, "{}", t.id);
        }
    }

    #[test]
    fn a_csv_log_imports_and_replays_to_the_end() {
        let mut csv = String::from("time_s,P tank [bar],T [degC]\n");
        for i in 0..200 {
            csv.push_str(&format!("{},{},{}\n", i as f64 * 0.1, 10.0 + i as f64 * 0.01, 20.0));
        }
        let o = import_csv("tank.csv", &csv).unwrap();
        assert_eq!(o.frames.len(), 200);
        assert!(o.workspace.layout.is_some());
        let mut feed = Feed::new(&o.workspace, o.frames).unwrap();
        feed.clock.pos_ns = 1e12;
        let mut out = Vec::new();
        feed.step(&mut out);
        assert!(feed.ended());
        assert!(matches!(&messages(&out)[0], Message::Hello(h) if h.source == "replay"));
        assert_eq!(feed.tab.health().decoded_frames, 200);
    }

    #[test]
    fn a_recording_from_the_tab_opens_as_a_workspace() {
        let ws = Workspace::template("stand").unwrap();
        let mut feed = Feed::new(&ws, Vec::new()).unwrap();
        feed.tab.start_recording().unwrap();
        feed.clock.pos_ns = 5e9;
        feed.step(&mut Vec::new());
        let bytes = feed.tab.stop_recording().unwrap().unwrap();
        let o = open_recording("hotfire.mcap", &bytes).unwrap();
        assert!(!o.frames.is_empty());
        let mut again = Feed::new(&o.workspace, o.frames).unwrap();
        again.clock.pos_ns = 1e12;
        again.step(&mut Vec::new());
        assert_eq!(again.tab.digest(), feed.tab.digest());
    }

    #[test]
    fn lines_are_packed_like_downrange_feed() {
        let o = open_mission(
            "m.toml",
            "downrange_schema = 2\n[mission]\nname = \"bench\"\n[[packet]]\nid = 1\nname = \"tm\"\nrate_hz = 10.0\n  [[packet.field]]\n  name = \"volts\"\n  type = \"f32\"\n  unit = \"V\"\n",
        )
        .unwrap();
        let mut feed = Feed::new(&o.workspace, Vec::new()).unwrap();
        feed.use_lines(o.workspace.line_feed(Some("kv")).unwrap());
        for line in ["volts=3.3", "volts=3.4", "garbage line with no pairs", "nope=1"] {
            feed.line(line.into());
        }
        feed.step(&mut Vec::new());
        let s = feed.line_stats().unwrap();
        assert_eq!(s.lines, 4);
        assert!(feed.tab.health().decoded_frames >= 2);
    }

    #[test]
    fn a_blank_workspace_loads_and_takes_lines() {
        let ws = Workspace::blank("Bench rig").unwrap();
        assert_eq!(ws.key, "blank-bench-rig");
        let mut feed = Feed::new(&ws, Vec::new()).unwrap();
        feed.use_lines(ws.line_feed(None).unwrap());
        for l in ["value_a,value_b,state", "1.5,2.5,RUN", "1.6,2.4,IDLE"] {
            feed.line(l.into());
        }
        feed.step(&mut Vec::new());
        assert_eq!(feed.tab.health().decoded_frames, 2);
    }

    #[test]
    fn saved_limits_apply_when_the_workspace_opens() {
        let mut ws = Workspace::template("stand").unwrap();
        let m = ws.load().unwrap();
        let ch = m.channels[0].name.clone();
        ws.limits = Some(format!("[limits.\"{ch}\"]\nwarn_high = -1e12\n"));
        let mut feed = Feed::new(&ws, Vec::new()).unwrap();
        feed.clock.pos_ns = 3e9;
        let mut out = Vec::new();
        feed.step(&mut out);
        assert!(feed.tab.health().alarms_warn >= 1);
        ws.limits = Some("[limits.\"no.such\"]\nwarn_high = 1\n".into());
        assert!(Feed::new(&ws, Vec::new()).is_err());
    }
}
