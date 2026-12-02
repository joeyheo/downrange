//! Import a CSV: propose a mission file and dashboard pages, write them out as a project
//! folder, and for a data log write the rows as a recording.
//!
//! The proposing is in the `downrange-setup` crate and is rules only. This module does the file
//! work and checks the result with the same parser the daemon uses, so a project that was
//! written is a project that loads.

use std::io;
use std::path::{Path, PathBuf};

use downrange_core::schema::Mission;
use downrange_core::wire::MAX_FRAME;
use downrange_setup::csv::Table;
use downrange_setup::infer::{self, Proposal, Source};
use downrange_setup::project;
use downrange_setup::template::{self, Offer};

use crate::record::Recorder;
use crate::Frame;

/// Largest CSV accepted, in bytes. The whole file is held in memory while it is read.
pub const MAX_CSV_BYTES: usize = 256 << 20;

pub struct Analysis {
    pub table: Table,
    pub proposal: Proposal,
    pub offers: Vec<Offer>,
}

/// Read CSV text and propose a setup for it. `file_name` is used for the mission name.
pub fn analyze(text: &str, file_name: &str) -> Result<Analysis, String> {
    if text.len() > MAX_CSV_BYTES {
        return Err(format!("the file is {} MB; the limit is {} MB", text.len() >> 20, MAX_CSV_BYTES >> 20));
    }
    let stem = Path::new(file_name).file_stem().and_then(|s| s.to_str()).unwrap_or("import");
    let (table, proposal) = downrange_setup::logs::read(text, stem)?;
    let offers = template::offers(&proposal);
    Ok(Analysis { table, proposal, offers })
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Written {
    pub dir: PathBuf,
    pub mission: PathBuf,
    pub layout: PathBuf,
    pub report: PathBuf,
    /// The rows as a recording. None for a definition table, which has no samples.
    pub recording: Option<PathBuf>,
    pub pages: Vec<String>,
    pub frames: u64,
    /// Rows left out of the recording because their time could not be read.
    pub rows_without_time: u64,
    /// Cells that were neither a number nor a known state name.
    pub cells_unreadable: u64,
    /// The command that feeds live text lines into this mission.
    pub feed_command: String,
}

fn write_recording(table: &Table, p: &Proposal, mission_text: &str, mission: &Mission, path: &Path, out: &mut Written) -> io::Result<()> {
    let bad = |e: String| io::Error::new(io::ErrorKind::InvalidData, e);
    let mut rec = Recorder::create(path, mission)?;
    let mut frame = Box::new(Frame {
        rx_mono_ns: 0,
        rx_wall_ns: 0,
        len: 0,
        data: [0; MAX_FRAME],
    });
    let mut failed = None;
    let rows = project::frames(table, p, mission_text, |rel_ns, wall_ns, bytes| {
        frame.rx_mono_ns = rel_ns;
        frame.rx_wall_ns = wall_ns;
        frame.len = bytes.len() as u16;
        frame.data[..bytes.len()].copy_from_slice(bytes);
        if failed.is_none() {
            failed = rec.write(&frame).err();
        }
    })
    .map_err(bad)?;
    if let Some(e) = failed {
        return Err(e);
    }
    (out.frames, out.rows_without_time, out.cells_unreadable) = (rows.frames, rows.rows_without_time, rows.cells_unreadable);
    rec.finish()
}

/// Write the project folder for a proposal. `pages` are template ids; an empty list means the
/// ones the templates tick by default. The proposal may have been edited by the user: names,
/// units, which columns are used, limits.
pub fn write_project(table: &Table, proposal: &Proposal, pages: &[String], dir: &Path, source_file: &str) -> Result<Written, String> {
    let built = project::build(proposal, pages, source_file)?;
    let mission = Mission::from_toml(&built.mission_toml).map_err(|e| format!("the proposed mission file does not load: {e}"))?;
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let mut out = Written {
        dir: dir.to_path_buf(),
        mission: dir.join("mission.toml"),
        layout: dir.join("layout.toml"),
        report: dir.join("import-report.json"),
        recording: None,
        pages: built.pages.clone(),
        frames: 0,
        rows_without_time: 0,
        cells_unreadable: 0,
        feed_command: String::new(),
    };
    let put = |path: &Path, text: &str| std::fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()));
    put(&out.mission, &built.mission_toml)?;
    put(&out.layout, &built.layout_toml)?;
    if proposal.source == Source::DataLog {
        let path = dir.join("data.mcap");
        write_recording(table, proposal, &built.mission_toml, &mission, &path, &mut out)
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        out.recording = Some(path);
    }
    out.feed_command = project::feed_command(table, proposal, &out.mission.display().to_string());
    let report = project::report(table, proposal, &built, source_file, serde_json::to_value(&out).unwrap());
    put(&out.report, &serde_json::to_string_pretty(&report).unwrap())?;
    Ok(out)
}

/// A proposal made from a mission that already exists, so the page templates can be used on
/// it. Roles come from channel names and units, the same way as for an imported file.
pub fn proposal_from_mission(mission: &Mission) -> Proposal {
    let columns = mission
        .channels
        .iter()
        .enumerate()
        .map(|(i, ch)| {
            let (packet, name) = ch.name.split_once('.').unwrap_or(("", &ch.name));
            infer::Column {
                index: i,
                header: ch.name.clone(),
                packet: packet.into(),
                name: name.into(),
                unit: ch.unit.clone(),
                ty: "f64".into(),
                role: if ch.states.is_empty() {
                    infer::role_of(name, &ch.unit)
                } else {
                    infer::Role::State
                },
                states: ch.states.clone(),
                scale: 1.0,
                offset: 0.0,
                used: true,
                reason: "from the mission file".into(),
                confidence: infer::Confidence::High,
                stats: None,
                suggested_limit: None,
                limit: ch.limit.map(|l| infer::Limit {
                    alarm_low: l.alarm_low,
                    warn_low: l.warn_low,
                    warn_high: l.warn_high,
                    alarm_high: l.alarm_high,
                    persist: (l.persist > 1).then_some(l.persist),
                    hysteresis: (l.hysteresis > 0.0).then_some(l.hysteresis),
                }),
            }
        })
        .collect();
    Proposal {
        source: Source::Definition,
        name: mission.name.clone(),
        rows: 0,
        time: infer::TimeCol {
            index: None,
            unit: "us".into(),
            reason: String::new(),
            confidence: infer::Confidence::High,
        },
        rate_hz: 10.0,
        decimal_comma: false,
        columns,
        notes: Vec::new(),
    }
}

/// Dashboard pages for a mission that has no layout file: the templates' default choice.
pub fn default_layout(mission: &Mission) -> String {
    let p = proposal_from_mission(mission);
    let ids: Vec<&str> = template::offers(&p).iter().filter(|o| o.default).map(|o| o.id).collect();
    template::layout_toml(&p, &ids)
}
