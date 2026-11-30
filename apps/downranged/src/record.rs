//! Raw recording in MCAP.
//!
//! What is stored: every accepted datagram, byte for byte, before any validation
//! or decoding. A frame with a bad CRC is recorded too. Decoder bugs can be fixed
//! later and the recording decoded again.
//!
//! Message fields: `log_time` is the wall-clock receive time (Unix ns),
//! `publish_time` is the monotonic receive time (ns since daemon start).
//! The mission TOML is stored as a metadata record so the file is self-describing.
//!
//! Durability: every `sync_ms` the current chunk is closed, flushed and fsynced.
//! After a crash or power loss the file has no footer. Chunks completed before the
//! failure are still readable. Data received after the last sync may be lost.
//!
//! When storage fails (disk full, I/O error) the recorder cannot save frames and
//! says so: state FAILED, every unsaved frame counted. It then tries every 2 s to
//! start a new segment file next to the first one. If that works, recording
//! resumes in the new file. The frames in between are lost and stay counted.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use downrange_core::ipc::{REC_ON, TIME_GPS};
use downrange_core::schema::Mission;
use mcap::records::{MessageHeader, Metadata, Record};

use crate::{mark_rec_failed, Frame, Stats};

pub const TOPIC: &str = "vtp/raw";
pub const ENCODING: &str = "vtp0";
pub const MISSION_METADATA: &str = "downrange.mission";
/// Where time came from, written when it changes and once a minute. See [`TimeNote`].
pub const TIME_METADATA: &str = "downrange.time";
/// Camera frames are on `camera/<name>`, one encoded picture per message, stamped like frames.
pub const CAMERA_TOPIC_PREFIX: &str = "camera/";
/// How often a failed recorder tries to start a new segment.
pub const RETRY_EVERY: Duration = Duration::from_secs(2);

/// Keep the operating system's own error (for example "No space left on device") when there is one.
fn other(e: mcap::McapError) -> io::Error {
    match e {
        mcap::McapError::Io(e) => e,
        e => io::Error::other(e.to_string()),
    }
}

/// Where recorded bytes go. A file in production; tests substitute sinks that fail.
pub trait Sink: Write + Seek + Send {
    /// Make everything written so far durable.
    fn sync(&mut self) -> io::Result<()>;
}

impl Sink for File {
    fn sync(&mut self) -> io::Result<()> {
        self.sync_data()
    }
}

/// A recording held in memory, for a browser tab, which has no files. `bytes` gives the MCAP
/// file written so far; after `Recorder::finish` it is complete.
#[derive(Clone, Default)]
pub struct Memory(Arc<Mutex<io::Cursor<Vec<u8>>>>);

impl Memory {
    pub fn bytes(&self) -> Vec<u8> {
        self.0.lock().unwrap().get_ref().clone()
    }

    pub fn len(&self) -> usize {
        self.0.lock().unwrap().get_ref().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Write for Memory {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for Memory {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.0.lock().unwrap().seek(pos)
    }
}

impl Sink for Memory {
    fn sync(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Clone)]
struct Shared(Arc<Mutex<Box<dyn Sink>>>);

impl Write for Shared {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.lock().unwrap().flush()
    }
}

impl Seek for Shared {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.0.lock().unwrap().seek(pos)
    }
}

/// Opens segment `n` (1 = first continuation) after a failure.
pub type Reopen = Box<dyn FnMut(u32) -> io::Result<Box<dyn Sink>> + Send>;

struct Segment {
    writer: mcap::Writer<BufWriter<Shared>>,
    sink: Shared,
    channel: u16,
    /// Channel per camera, added when its first frame comes.
    cameras: BTreeMap<String, u16>,
}

impl Segment {
    fn open(
        sink: Box<dyn Sink>,
        mission_name: &str,
        mission_toml: &str,
        system_toml: Option<&str>,
        models: &str,
        segment: u32,
    ) -> io::Result<Segment> {
        let sink = Shared(Arc::new(Mutex::new(sink)));
        let opts = mcap::WriteOptions::new()
            .compression(None)
            .profile("downrange")
            .library(concat!("downranged ", env!("CARGO_PKG_VERSION")));
        let mut writer = opts.create(BufWriter::with_capacity(1 << 20, sink.clone())).map_err(other)?;
        let mut md = BTreeMap::new();
        md.insert("name".to_string(), mission_name.to_string());
        md.insert("toml".to_string(), mission_toml.to_string());
        // The system definition the run was monitored against. A replay uses the same one.
        if let Some(s) = system_toml {
            md.insert("system".to_string(), s.to_string());
        }
        md.insert("segment".to_string(), segment.to_string());
        md.insert("recording_format".to_string(), downrange_core::version::RECORDING_FORMAT.to_string());
        md.insert("downrange_version".to_string(), downrange_core::version::APP.to_string());
        md.insert("analysis_models".to_string(), models.to_string());
        writer
            .write_metadata(&Metadata {
                name: MISSION_METADATA.into(),
                metadata: md,
            })
            .map_err(other)?;
        let channel = writer.add_channel(0, TOPIC, ENCODING, &BTreeMap::new()).map_err(other)?;
        let mut s = Segment {
            writer,
            sink,
            channel,
            cameras: BTreeMap::new(),
        };
        s.sync()?;
        Ok(s)
    }

    fn sync(&mut self) -> io::Result<()> {
        self.writer.flush().map_err(other)?;
        self.sink.0.lock().unwrap().sync()
    }
}

pub struct Recorder {
    segment: Option<Segment>,
    reopen: Option<Reopen>,
    mission_name: String,
    mission_toml: String,
    system_toml: Option<String>,
    models: String,
    seq: u32,
    /// Segments opened so far, including the first.
    pub segments: u32,
    /// How often a failed recorder tries to start a new segment.
    pub retry_every: Duration,
    /// The GPS time source, described, when one is configured. Its state and offset go into the file.
    pub time_source: Option<String>,
    last_time: Option<(u64, i64, Instant)>,
}

/// `flight.mcap` -> `flight.part2.mcap`, `flight.part3.mcap`, ...
pub fn segment_path(first: &Path, n: u32) -> PathBuf {
    let stem = first.file_stem().and_then(|s| s.to_str()).unwrap_or("recording");
    let ext = first.extension().and_then(|s| s.to_str()).unwrap_or("mcap");
    first.with_file_name(format!("{stem}.part{}.{ext}", n + 1))
}

impl Recorder {
    /// Record to a new file. Refuses to overwrite an existing one.
    pub fn create(path: &Path, mission: &Mission) -> io::Result<Recorder> {
        let file = File::options().write(true).create_new(true).open(path)?;
        let first = path.to_path_buf();
        let reopen: Reopen = Box::new(move |n| {
            let f = File::options().write(true).create_new(true).open(segment_path(&first, n))?;
            Ok(Box::new(f) as Box<dyn Sink>)
        });
        Self::to_sink(Box::new(file), mission, Some(reopen))
    }

    /// Record to any sink. `reopen` supplies continuation sinks after a failure; None means a failure is final.
    pub fn to_sink(sink: Box<dyn Sink>, mission: &Mission, reopen: Option<Reopen>) -> io::Result<Recorder> {
        let models = crate::analysis::model_versions(mission);
        let system_toml = mission.system.as_ref().map(|s| s.source.clone());
        let segment = Segment::open(sink, &mission.name, &mission.source, system_toml.as_deref(), &models, 1)?;
        Ok(Recorder {
            segment: Some(segment),
            reopen,
            mission_name: mission.name.clone(),
            mission_toml: mission.source.clone(),
            system_toml,
            models,
            seq: 0,
            segments: 1,
            retry_every: RETRY_EVERY,
            time_source: None,
            last_time: None,
        })
    }

    pub fn is_failed(&self) -> bool {
        self.segment.is_none()
    }

    /// Write one frame. On error the current segment is abandoned and the recorder is failed
    /// until [`Recorder::try_recover`] succeeds.
    pub fn write(&mut self, f: &Frame) -> io::Result<()> {
        let Some(seg) = self.segment.as_mut() else {
            return Err(io::Error::other("recorder has failed"));
        };
        let header = MessageHeader {
            channel_id: seg.channel,
            sequence: self.seq,
            log_time: f.rx_wall_ns,
            publish_time: f.rx_mono_ns,
        };
        self.seq = self.seq.wrapping_add(1);
        let r = seg.writer.write_to_known_channel(&header, f.bytes()).map_err(other);
        if r.is_err() {
            self.segment = None;
        }
        r
    }

    /// Write one camera frame. Errors fail the recorder as a frame write does.
    pub fn write_image(&mut self, img: &crate::video::Image) -> io::Result<()> {
        let Some(seg) = self.segment.as_mut() else {
            return Err(io::Error::other("recorder has failed"));
        };
        let channel = match seg.cameras.get(&img.camera) {
            Some(c) => *c,
            None => {
                let enc = if img.data.starts_with(b"\x89PNG") { "png" } else { "jpeg" };
                let topic = format!("{CAMERA_TOPIC_PREFIX}{}", img.camera);
                match seg.writer.add_channel(0, &topic, enc, &BTreeMap::new()) {
                    Ok(c) => {
                        seg.cameras.insert(img.camera.clone(), c);
                        c
                    }
                    Err(e) => {
                        self.segment = None;
                        return Err(other(e));
                    }
                }
            }
        };
        let header = MessageHeader {
            channel_id: channel,
            sequence: self.seq,
            log_time: img.rx_wall_ns,
            publish_time: img.rx_mono_ns,
        };
        self.seq = self.seq.wrapping_add(1);
        let r = seg.writer.write_to_known_channel(&header, &img.data).map_err(other);
        if r.is_err() {
            self.segment = None;
        }
        r
    }

    /// Close the current chunk, flush user-space buffers, fsync.
    pub fn sync(&mut self) -> io::Result<()> {
        let Some(seg) = self.segment.as_mut() else {
            return Err(io::Error::other("recorder has failed"));
        };
        let r = seg.sync();
        if r.is_err() {
            self.segment = None;
        }
        r
    }

    /// After a failure, try to start a new segment. Returns true if recording can continue.
    pub fn try_recover(&mut self) -> bool {
        if self.segment.is_some() {
            return true;
        }
        let Some(reopen) = self.reopen.as_mut() else { return false };
        let n = self.segments;
        match reopen(n).and_then(|sink| {
            Segment::open(
                sink,
                &self.mission_name,
                &self.mission_toml,
                self.system_toml.as_deref(),
                &self.models,
                n + 1,
            )
        }) {
            Ok(seg) => {
                self.segment = Some(seg);
                self.last_time = None;
                self.segments += 1;
                true
            }
            Err(_) => false,
        }
    }

    /// Write a time note if the time source's state changed, its offset moved by more than 1 ms,
    /// or a minute has passed. Each note closes the current chunk, so this isn't per frame.
    pub fn note_time(&mut self, stats: &Stats, wall_ns: u64) -> io::Result<()> {
        let Some(source) = &self.time_source else { return Ok(()) };
        let state = stats.time_source.load(Relaxed);
        let offset = stats.time_offset_us.load(Relaxed) as i64;
        let due = match self.last_time {
            None => true,
            Some((st, off, at)) => st != state || (state == TIME_GPS && (off - offset).abs() > 1000) || at.elapsed() >= Duration::from_secs(60),
        };
        if !due {
            return Ok(());
        }
        let Some(seg) = self.segment.as_mut() else {
            return Err(io::Error::other("recorder has failed"));
        };
        let mut md = BTreeMap::new();
        md.insert("wall_ns".to_string(), wall_ns.to_string());
        md.insert("source".to_string(), source.clone());
        md.insert("state".to_string(), if state == TIME_GPS { "gps" } else { "waiting" }.to_string());
        if state == TIME_GPS {
            md.insert("offset_us".to_string(), offset.to_string());
        }
        let r = seg
            .writer
            .write_metadata(&Metadata {
                name: TIME_METADATA.into(),
                metadata: md,
            })
            .map_err(other);
        match r {
            Ok(()) => self.last_time = Some((state, offset, Instant::now())),
            Err(_) => self.segment = None,
        }
        r
    }

    pub fn finish(mut self) -> io::Result<()> {
        let Some(mut seg) = self.segment.take() else {
            return Err(io::Error::other("recorder has failed"));
        };
        seg.writer.finish().map_err(other)?;
        let r = seg.sink.0.lock().unwrap().sync();
        r
    }
}

pub(crate) fn run(
    mut rec: Recorder,
    rx: Receiver<Box<Frame>>,
    images: Option<Receiver<crate::video::Image>>,
    stats: Arc<Stats>,
    stop: Arc<AtomicBool>,
    sync_ms: u64,
) {
    let mut last_sync = Instant::now();
    let mut last_retry = Instant::now();
    // Frames and bytes handed to the writer since the last successful sync. They sit in
    // user-space and page-cache buffers. If the next write or sync fails they did not reach
    // the disk in a readable form, so they are moved from "recorded" to "dropped".
    let (mut unsynced_frames, mut unsynced_bytes) = (0u64, 0u64);
    let retry_every = rec.retry_every;
    stats.rec_segments.store(1, Relaxed);
    let fail = |stats: &Stats, what: &str, err: &io::Error, unsynced_frames: &mut u64, unsynced_bytes: &mut u64| {
        // Counters first, state last. Anyone who sees FAILED must already see the corrected
        // counts: frames that were buffered but never synced are not claimed as recorded.
        stats.rec_frames.fetch_sub(*unsynced_frames, Relaxed);
        stats.rec_bytes.fetch_sub(*unsynced_bytes, Relaxed);
        stats.rec_dropped.fetch_add(*unsynced_frames, Relaxed);
        mark_rec_failed(stats);
        crate::log(
            "error",
            "recording_failed",
            serde_json::json!({
                "detail": format!("{what}: {err}. Raw frames are NOT being saved. Retrying with a new segment file every {:.1} s.", retry_every.as_secs_f64()),
                "frames_lost_since_last_sync": *unsynced_frames,
            }),
        );
        *unsynced_frames = 0;
        *unsynced_bytes = 0;
    };
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(frame) => {
                stats.rec_deq.fetch_add(1, Relaxed);
                if rec.is_failed() {
                    // Keep draining so the receive thread never sees a full queue because of us.
                    stats.rec_dropped.fetch_add(1, Relaxed);
                } else {
                    match rec.write(&frame) {
                        Ok(()) => {
                            stats.rec_frames.fetch_add(1, Relaxed);
                            stats.rec_bytes.fetch_add(frame.len as u64, Relaxed);
                            unsynced_frames += 1;
                            unsynced_bytes += frame.len as u64;
                        }
                        Err(e) => {
                            stats.rec_dropped.fetch_add(1, Relaxed);
                            fail(&stats, "write error", &e, &mut unsynced_frames, &mut unsynced_bytes);
                            last_retry = Instant::now();
                        }
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if stop.load(Relaxed) {
                    break;
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
        // Camera frames: a few a second, written between telemetry frames. While the recorder
        // has failed they are dropped and counted, like frames.
        while let Some(img) = images.as_ref().and_then(|r| r.try_recv().ok()) {
            if rec.is_failed() {
                stats.cam_dropped.fetch_add(1, Relaxed);
                continue;
            }
            match rec.write_image(&img) {
                Ok(()) => {
                    stats.cam_frames.fetch_add(1, Relaxed);
                    stats.cam_bytes.fetch_add(img.data.len() as u64, Relaxed);
                }
                Err(e) => {
                    stats.cam_dropped.fetch_add(1, Relaxed);
                    fail(&stats, "write error", &e, &mut unsynced_frames, &mut unsynced_bytes);
                    last_retry = Instant::now();
                }
            }
        }
        if !rec.is_failed() {
            let wall = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as u64);
            if let Err(e) = rec.note_time(&stats, wall) {
                fail(&stats, "write error", &e, &mut unsynced_frames, &mut unsynced_bytes);
                last_retry = Instant::now();
            }
        }
        if rec.is_failed() {
            if last_retry.elapsed() >= retry_every {
                last_retry = Instant::now();
                if rec.try_recover() {
                    stats.rec_state.store(REC_ON, Relaxed);
                    stats.rec_segments.store(rec.segments as u64, Relaxed);
                    crate::log(
                        "warn",
                        "recording_resumed",
                        serde_json::json!({ "segment": rec.segments, "detail": "recording resumed in a new segment file; frames received while failed were lost and are counted in rec_dropped" }),
                    );
                    last_sync = Instant::now();
                }
            }
        } else if unsynced_frames > 0 && last_sync.elapsed() >= Duration::from_millis(sync_ms) {
            let t = Instant::now();
            match rec.sync() {
                Ok(()) => {
                    unsynced_frames = 0;
                    unsynced_bytes = 0;
                }
                Err(e) => {
                    fail(&stats, "sync error", &e, &mut unsynced_frames, &mut unsynced_bytes);
                    last_retry = Instant::now();
                }
            }
            stats.rec_sync_us.store(t.elapsed().as_micros() as u64, Relaxed);
            last_sync = Instant::now();
        }
    }
    if !rec.is_failed() {
        if let Err(e) = rec.finish() {
            fail(&stats, "error closing the recording", &e, &mut unsynced_frames, &mut unsynced_bytes);
        }
    }
}

/// One camera frame from a recording.
pub struct RecordedImage {
    pub camera: String,
    pub rx_wall_ns: u64,
    pub rx_mono_ns: u64,
    pub data: Vec<u8>,
}

pub struct RecordedFrame {
    pub rx_wall_ns: u64,
    pub rx_mono_ns: u64,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileInfo {
    pub frames: u64,
    /// The file ended without a footer or with a damaged tail. Frames before the damage were recovered.
    pub truncated: bool,
    /// Mission TOML embedded at record time, if present.
    pub mission_toml: Option<String>,
    /// The system definition recorded with the run, if there was one.
    pub system_toml: Option<String>,
    /// Recording format version. None for files written before versions were recorded (0.1.0-dev).
    pub recording_format: Option<u32>,
    /// Downrange version that wrote the file, if recorded.
    pub written_by: Option<String>,
    /// Analysis module and component versions in use when the file was recorded, if recorded.
    pub analysis_models: Option<String>,
    /// Wall-clock receive time of the first frame, Unix ns: the day the run was made.
    pub first_rx_wall_ns: Option<u64>,
    /// The GPS time source's state over the run, oldest first. Empty when there was none.
    pub time: Vec<TimeNote>,
}

/// One time note from a recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeNote {
    /// This computer's clock when the note was written, Unix ns.
    pub wall_ns: u64,
    pub source: String,
    /// This computer's clock minus GPS UTC, microseconds. None while the GPS had no fix.
    pub offset_us: Option<i64>,
}

impl FileInfo {
    /// None if analysis results from this build are comparable with the ones produced at record time.
    /// Otherwise a sentence saying why not.
    pub fn analysis_mismatch(&self, mission: &Mission) -> Option<String> {
        let now = crate::analysis::model_versions(mission);
        match &self.analysis_models {
            Some(then) if *then != now && !then.is_empty() && !now.is_empty() => Some(format!(
                "recorded with analysis models [{then}], this build has [{now}]. Analysis results will differ from what was shown live"
            )),
            _ => None,
        }
    }
}

pub struct RecordedFile {
    pub frames: Vec<RecordedFrame>,
    /// Camera frames, in file order. Empty when no camera was recorded.
    pub images: Vec<RecordedImage>,
    pub info: FileInfo,
}

/// Read every raw frame from a recording. Tolerates a missing footer.
/// The whole file is read into memory; fine for flights, not for day-long captures yet.
pub fn read_file(path: &Path) -> io::Result<RecordedFile> {
    read_bytes(&std::fs::read(path)?)
}

pub fn read_bytes(buf: &[u8]) -> io::Result<RecordedFile> {
    // The MCAP library can panic on some damaged files (found by fuzzing).
    // A damaged recording must be an error the caller can report, never a crash.
    std::panic::catch_unwind(|| read_bytes_inner(buf)).unwrap_or_else(|_| {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the recording is damaged in a way the MCAP reader cannot recover from",
        ))
    })
}

fn read_bytes_inner(buf: &[u8]) -> io::Result<RecordedFile> {
    let opts = mcap::read::Options::IgnoreEndMagic;
    let mut frames = Vec::new();
    let mut images = Vec::new();
    let mut truncated = mcap::Summary::read(buf).ok().flatten().is_none();
    let stream = mcap::MessageStream::new_with_options(buf, opts.into()).map_err(other)?;
    for msg in stream {
        match msg {
            Ok(m) if m.channel.topic == TOPIC => frames.push(RecordedFrame {
                rx_wall_ns: m.log_time,
                rx_mono_ns: m.publish_time,
                data: m.data.into_owned(),
            }),
            Ok(m) if m.channel.topic.starts_with(CAMERA_TOPIC_PREFIX) => images.push(RecordedImage {
                camera: m.channel.topic[CAMERA_TOPIC_PREFIX.len()..].to_string(),
                rx_wall_ns: m.log_time,
                rx_mono_ns: m.publish_time,
                data: m.data.into_owned(),
            }),
            Ok(_) => {}
            Err(_) => {
                truncated = true;
                break;
            }
        }
    }
    let mut mission_toml = None;
    let mut system_toml = None;
    let mut recording_format = None;
    let mut written_by = None;
    let mut analysis_models = None;
    let mut time = Vec::new();
    if let Ok(reader) = mcap::read::LinearReader::new_with_options(buf, opts.into()) {
        for rec in reader {
            match rec {
                Ok(Record::Metadata(m)) if m.name == MISSION_METADATA => {
                    mission_toml = m.metadata.get("toml").cloned();
                    system_toml = m.metadata.get("system").cloned();
                    written_by = m.metadata.get("downrange_version").cloned();
                    analysis_models = m.metadata.get("analysis_models").cloned();
                    if let Some(v) = m.metadata.get("recording_format") {
                        let v: u32 = v
                            .parse()
                            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, format!("recording_format '{v}' is not a number")))?;
                        downrange_core::version::check("recording format", v, downrange_core::version::RECORDING_FORMAT)
                            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                        recording_format = Some(v);
                    }
                }
                Ok(Record::Metadata(m)) if m.name == TIME_METADATA => time.push(TimeNote {
                    wall_ns: m.metadata.get("wall_ns").and_then(|v| v.parse().ok()).unwrap_or(0),
                    source: m.metadata.get("source").cloned().unwrap_or_default(),
                    offset_us: m.metadata.get("offset_us").and_then(|v| v.parse().ok()),
                }),
                Err(_) => break,
                Ok(_) => {}
            }
        }
    }
    Ok(RecordedFile {
        info: FileInfo {
            first_rx_wall_ns: frames.first().map(|f| f.rx_wall_ns).filter(|&t| t > 0),
            frames: frames.len() as u64,
            truncated,
            mission_toml,
            system_toml,
            recording_format,
            written_by,
            analysis_models,
            time,
        },
        frames,
        images,
    })
}
