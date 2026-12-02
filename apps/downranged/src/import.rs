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

/// Several logs of one flight or test as one project: each file is its own packet, named after
/// the file, and every row goes into one recording on a shared clock. Files line up by their own
/// time columns, so this is for logs whose clocks share a zero, as flight computers that count
/// from liftoff do. `files` are (file name, text).
pub fn analyze_many(files: &[(String, String)], name: &str) -> Result<Analysis, String> {
    if files.len() == 1 {
        return analyze(&files[0].1, &files[0].0);
    }
    let mut parts = Vec::new();
    let mut packets: Vec<String> = Vec::new();
    for (file, text) in files {
        let a = analyze(text, file)?;
        let p = &a.proposal;
        if p.source != Source::DataLog {
            return Err(format!("{file} isn't a data log, so it can't be lined up with the others"));
        }
        if p.time.index.is_none() || matches!(p.time.unit.as_str(), "clock" | "datetime") {
            return Err(format!(
                "{file} has no time column counted in seconds from a zero, so it can't be lined up with the others. Import it on its own."
            ));
        }
        if p.decimal_comma {
            return Err(format!("{file} uses decimal commas. Import it on its own."));
        }
        let stem = Path::new(file).file_stem().and_then(|s| s.to_str()).unwrap_or("log");
        let mut packet = infer::sanitize(stem);
        if packet.is_empty() || packet.starts_with(|c: char| c.is_ascii_digit()) {
            packet = format!("log_{packet}");
        }
        while packets.contains(&packet) {
            packet.push('_');
        }
        packets.push(packet.clone());
        parts.push((file.clone(), packet, a));
    }
    // One table: a time column in seconds, then each file's columns side by side. A row
    // carries one file's values and leaves the others' cells empty.
    let mut headers = vec!["time [s]".to_string()];
    let mut rows: Vec<(f64, usize, Vec<String>)> = Vec::new();
    let mut columns = Vec::new();
    let mut notes = Vec::new();
    let mut rate_hz: f64 = 0.0;
    let width: usize = 1 + parts.iter().map(|(_, _, a)| a.table.headers.len()).sum::<usize>();
    let mut offset = 1;
    for (k, (file, packet, a)) in parts.iter().enumerate() {
        let (t, p) = (&a.table, &a.proposal);
        let ti = p.time.index.unwrap_or(0);
        headers.extend(t.headers.iter().map(|h| format!("{packet}/{h}")));
        for c in &p.columns {
            let mut c = c.clone();
            c.index += offset;
            c.packet = packet.clone();
            if c.index == offset + ti {
                c.used = false;
            }
            columns.push(c);
        }
        for r in &t.rows {
            let Some(secs) = infer::time_seconds(&r[ti], &p.time, false) else {
                continue;
            };
            let mut row = vec![String::new(); width];
            row[0] = format!("{secs}");
            for (j, cell) in r.iter().enumerate() {
                if j != ti {
                    row[offset + j] = cell.clone();
                }
            }
            rows.push((secs, k, row));
        }
        notes.push(format!("{file}: packet {packet}, {} rows.", t.rows.len()));
        notes.extend(p.notes.iter().map(|n| format!("{file}: {n}")));
        rate_hz = rate_hz.max(p.rate_hz);
        offset += t.headers.len();
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    notes.insert(0, format!("{} files on one clock, lined up by their own time columns.", parts.len()));
    let table = Table {
        delimiter: ',',
        headers,
        headers_invented: false,
        units_row: None,
        rows: rows.into_iter().map(|(_, _, r)| r).collect(),
        comments: 0,
        ragged: 0,
        decimal_comma: false,
    };
    let proposal = Proposal {
        source: Source::DataLog,
        name: infer::sanitize(name).replace('_', "-"),
        rows: table.rows.len(),
        time: infer::TimeCol {
            index: Some(0),
            unit: "s".into(),
            reason: "each file's own time column, in seconds".into(),
            confidence: infer::Confidence::High,
        },
        rate_hz,
        decimal_comma: false,
        columns,
        notes,
    };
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
    put(&out.layout, &project::import_layout(&built, table, proposal))?;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A Blue Raven low-rate file and an AltOS export of the same made-up flight, both
    /// counting from liftoff.
    const RAVEN: &str = "Year,Month,Day,Time,Flight_Time_(s),Sync,Temperature_(F),Baro_Press_(atm),Baro_Altitude_ASL_(feet),Baro_Altitude_AGL_(feet),Batt_Volts,Apo_Volts,Main_Volts,Velocity_Up,Liftoff,Apogee,Apo_fired,Main_fired\n\
2025,4,1,10:00:00.000,-1.00,1,70.0,0.95,1000.0,0.0,4.1,4.0,4.0,0.0,0,0,0,0\n\
2025,4,1,10:00:11.000,10.00,2,69.0,0.80,6000.0,5000.0,4.1,4.0,4.0,200.0,1,0,0,0\n\
2025,4,1,10:00:21.000,20.00,3,68.0,0.75,8000.0,7000.0,4.1,0.0,4.0,0.0,1,1,1,0\n";
    const ALTOS: &str = "#version,serial,flight,call,time,state,state_name,acceleration,pressure,altitude,height,speed,temperature,drogue_voltage,main_voltage,battery_voltage\n\
6,17000,2,N0CALL,-0.50,2,pad,0.0,100000,300,0.0,0.0,20.0,4.1,4.1,4.1\n\
6,17000,2,N0CALL,5.00,3,boost,90.0,90000,1200,900.0,150.0,20.0,4.1,4.1,4.1\n\
6,17000,2,N0CALL,20.00,6,drogue,-9.8,80000,2400,2100.0,0.0,19.0,0.0,4.1,4.1\n";

    #[test]
    fn two_flight_computers_go_into_one_project_on_one_clock() {
        let files = vec![
            ("raven_lr.csv".to_string(), RAVEN.to_string()),
            ("telemetrum.csv".to_string(), ALTOS.to_string()),
        ];
        let a = analyze_many(&files, "test flight").unwrap();
        assert_eq!(a.proposal.packets(), ["raven_lr", "telemetrum"]);
        assert_eq!(a.table.rows.len(), 6);
        // Rows in time order, each carrying one file's values.
        let times: Vec<f64> = a.table.rows.iter().map(|r| r[0].parse().unwrap()).collect();
        assert_eq!(times, [-1.0, -0.5, 5.0, 10.0, 20.0, 20.0]);
        let agl = a.proposal.columns.iter().find(|c| c.channel() == "raven_lr.baro_alt_agl").unwrap();
        assert_eq!((agl.unit.as_str(), a.table.rows[3][agl.index].as_str()), ("ft", "5000.0"));
        assert_eq!(a.table.rows[2][agl.index], "", "an AltOS row leaves the Raven's cells empty");

        let dir = std::env::temp_dir().join(format!("downrange-import-many-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let w = write_project(&a.table, &a.proposal, &[], &dir, "raven_lr.csv, telemetrum.csv").unwrap();
        let layout = std::fs::read_to_string(&w.layout).unwrap();
        // T-0 is the files' own zero: the recording starts a second before it.
        assert!(layout.contains("[time]\nt0 = 1.0"), "{layout}");
        assert!(layout.contains("name = \"Flight review\""), "{layout}");
        assert!(
            layout.find("Flight review").unwrap() < layout.find("name = \"Overview\"").unwrap(),
            "the review page comes first"
        );
        assert!(layout.contains("x_range = [-1.0, 20.0]"), "{layout}");
        assert_eq!(w.frames, 6);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_without_a_time_from_zero_is_refused_with_the_reason() {
        let files = vec![
            ("raven_lr.csv".to_string(), RAVEN.to_string()),
            ("clock.csv".to_string(), "Time,pc\n10:00:00,1\n10:00:01,2\n".to_string()),
        ];
        let e = analyze_many(&files, "x").err().unwrap();
        assert!(e.contains("clock.csv") && e.contains("on its own"), "{e}");
    }
}
