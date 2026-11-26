//! Turn a checked proposal into the contents of a project: mission file text, layout file text
//! and, for a data log, the rows as frames. No file or network access here, so the daemon and
//! the in-browser build share it.

use downrange_core::schema::Mission;

use crate::csv::Table;
use crate::feed::Encoder;
use crate::infer::{self, Proposal};
use crate::template::{self, Offer};

pub struct Built {
    pub mission_toml: String,
    pub layout_toml: String,
    /// The template ids that were written, in order.
    pub pages: Vec<String>,
    pub offers: Vec<Offer>,
}

/// Make names a person typed safe for a mission file.
pub fn tidy(p: &mut Proposal) {
    p.name = infer::sanitize(&p.name).replace('_', "-");
    for c in p.columns.iter_mut() {
        c.name = infer::sanitize(&c.name);
        c.packet = infer::sanitize(&c.packet);
    }
}

/// True if every column and the time column point inside this table.
pub fn fits(p: &Proposal, table: &Table) -> bool {
    let width = if p.source == infer::Source::DataLog {
        table.headers.len()
    } else {
        table.rows.len()
    };
    p.columns.iter().all(|c| c.index < width) && p.time.index.is_none_or(|i| i < table.headers.len())
}

/// The mission and layout text for a proposal. `pages` are template ids; an empty list means
/// the ones the templates tick by default. Refuses a proposal whose mission file would not load.
pub fn build(p: &Proposal, pages: &[String], source_file: &str) -> Result<Built, String> {
    if p.used().count() == 0 {
        return Err("nothing to import: no column is usable".into());
    }
    let mission_toml = crate::emit::mission_toml(p, source_file);
    Mission::from_toml(&mission_toml).map_err(|e| format!("the proposed mission file does not load: {e}"))?;
    let offers = template::offers(p);
    let chosen: Vec<String> = if pages.is_empty() {
        offers.iter().filter(|o| o.default).map(|o| o.id.to_string()).collect()
    } else {
        pages
            .iter()
            .filter(|p| offers.iter().any(|o| o.id == p.as_str() && o.offered))
            .cloned()
            .collect()
    };
    let ids: Vec<&str> = chosen.iter().map(String::as_str).collect();
    let layout_toml = template::layout_toml(p, &ids);
    Ok(Built {
        mission_toml,
        layout_toml,
        pages: chosen,
        offers,
    })
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Rows {
    pub frames: u64,
    /// Rows left out because their time could not be read.
    pub rows_without_time: u64,
    /// Cells that were neither a number nor a known state name.
    pub cells_unreadable: u64,
}

/// Every row of a data log as frames. `emit` gets nanoseconds since the first row, wall-clock
/// nanoseconds (the same number unless the file carries real dates), and the frame.
pub fn frames(table: &Table, p: &Proposal, mission_toml: &str, mut emit: impl FnMut(u64, u64, &[u8])) -> Result<Rows, String> {
    let mut enc = Encoder::from_mission(mission_toml)?;
    let slots: Vec<(usize, usize)> = p.used().filter_map(|c| Some((c.index, enc.slot(&c.channel())?))).collect();
    let times: Vec<Option<f64>> = match p.time.index {
        Some(i) => table.rows.iter().map(|r| infer::time_seconds(&r[i], &p.time, p.decimal_comma)).collect(),
        None => (0..table.rows.len()).map(|k| Some(k as f64 / p.rate_hz.max(1e-6))).collect(),
    };
    let Some(first) = times.iter().flatten().next().copied() else {
        return Err("no row has a time that can be read".into());
    };
    // Unix time and negative starts are moved to start at zero. A counter that starts at
    // 12.5 s stays at 12.5 s.
    let absolute = first.abs() > 1e8 || p.time.unit == "datetime";
    let zero = if absolute || first < 0.0 { first } else { 0.0 };
    let mut out = Rows::default();
    let mut values: Vec<(usize, f64)> = Vec::with_capacity(slots.len());
    for (row, t) in table.rows.iter().zip(&times) {
        let Some(t) = t.filter(|t| *t >= zero) else {
            out.rows_without_time += 1;
            continue;
        };
        values.clear();
        for (col, slot) in &slots {
            let cell = &row[*col];
            if crate::csv::is_missing(cell) {
                continue;
            }
            match enc.value(*slot, cell, p.decimal_comma) {
                Some(v) => values.push((*slot, v)),
                None => out.cells_unreadable += 1,
            }
        }
        let rel_ns = ((t - first).max(0.0) * 1e9) as u64;
        let wall_ns = if absolute { (t * 1e9) as u64 } else { rel_ns };
        let mut n = 0;
        enc.encode(((t - zero) * 1e6) as u64, &values, |bytes| {
            emit(rel_ns, wall_ns, bytes);
            n += 1;
        });
        out.frames += n;
    }
    Ok(out)
}

fn shell(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-/:".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// The command that feeds live text lines into this mission.
pub fn feed_command(table: &Table, p: &Proposal, mission_path: &str) -> String {
    let time = match (p.time.index, p.time.unit.as_str()) {
        (Some(i), "s" | "ms" | "us" | "ns" | "min") => format!(" --time {}:{}", shell(&table.headers[i]), p.time.unit),
        _ => String::new(),
    };
    format!("your-program | downrange-feed --mission {}{time}", shell(mission_path))
}

/// The report of every guess, as JSON. `written` is whatever the caller wants recorded about
/// where things went.
pub fn report(table: &Table, p: &Proposal, built: &Built, source_file: &str, written: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "source_file": source_file,
        "written": written,
        "proposal": p,
        "templates": built.offers,
        "table": { "delimiter": table.delimiter.to_string(), "rows": table.rows.len(), "comment_lines": table.comments, "ragged_rows": table.ragged, "units_row": table.units_row.is_some(), "header_invented": table.headers_invented },
    })
}
