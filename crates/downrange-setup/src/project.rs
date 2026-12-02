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

/// The file's own time zero as T-0, in seconds of the recording's clock, when its time column
/// starts below zero and runs past it, as a flight computer's time from liftoff does. The
/// recording starts at the first row, so this is how far into it the file's zero falls.
pub fn file_t0(table: &Table, p: &Proposal) -> Option<f64> {
    let i = p.time.index?;
    if p.source != infer::Source::DataLog || matches!(p.time.unit.as_str(), "datetime" | "clock") {
        return None;
    }
    let mut times = table.rows.iter().filter_map(|r| infer::time_seconds(&r[i], &p.time, p.decimal_comma));
    let first = times.next()?;
    let last = times.fold(first, f64::max);
    (first < 0.0 && last > 0.0 && first > -1e6).then_some(-first)
}

/// First and last time in the file, seconds on its own clock, rounded out to whole seconds.
pub fn file_span(table: &Table, p: &Proposal) -> Option<[f64; 2]> {
    let i = p.time.index?;
    if matches!(p.time.unit.as_str(), "datetime" | "clock") {
        return None;
    }
    let (lo, hi) = table
        .rows
        .iter()
        .filter_map(|r| infer::time_seconds(&r[i], &p.time, p.decimal_comma))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), t| (a.min(t), b.max(t)));
    (lo.is_finite() && hi > lo).then(|| [lo.floor(), hi.ceil()])
}

/// The layout an import writes: the proposed pages, a flight review page first when the files
/// are flight computer logs Downrange knows, and T-0 at the file's own zero.
pub fn import_layout(built: &Built, table: &Table, p: &Proposal) -> String {
    let channels: Vec<(String, String)> = p.used().map(|c| (c.channel(), c.unit.clone())).collect();
    let t0 = file_t0(table, p);
    // The plots' range is from T-0. Without one, the recording's clock starts at the first row.
    let span = file_span(table, p).map(|[a, b]| if t0.is_some() { [a, b] } else { [0.0, b - a] });
    let page = template::flight_review_page(&channels, span);
    // A review page in feet (a Blue Raven is there) sets the system too, so every page agrees.
    let prefer = page.as_ref().filter(|pg| pg.contains("unit = \"ft\"")).map(|_| "imperial");
    let layout = with_units(&template::with_flight_review(&built.layout_toml, page), &channels, prefer);
    // A log is looked back at whole: plots that would show the last two minutes show all of it,
    // or, when a flight can be found in it, the flight.
    let flight = if t0.is_none() { liftoff(table, p) } else { None };
    let layout = match (&flight, span) {
        (Some(f), _) => layout.replace(
            "  window_s = 120.0\n",
            &format!("  x_range = [-10.0, {}]\n", crate::emit::num((f.landed - f.t0 + 20.0).ceil())),
        ),
        (None, Some([a, b])) if b - a > 120.0 => {
            layout.replace("  window_s = 120.0\n", &format!("  window_s = {}\n", crate::emit::num((b - a).ceil())))
        }
        _ => layout,
    };
    match flight {
        Some(f) => {
            let note = format!(
                "\n# T-0 is liftoff, found in {}: it left the pad's height {:.1} s into the recording. Apogee {:.0}{} above the pad at T+{:.1} s, back down at T+{:.0} s.\n",
                f.channel,
                f.t0,
                f.apogee,
                if f.unit.is_empty() { String::new() } else { format!(" {}", f.unit) },
                f.apogee_at - f.t0,
                f.landed - f.t0
            );
            format!(
                "{}{note}[time]\nt0 = {}\n",
                layout.trim_end_matches('\n'),
                crate::emit::num((f.t0 * 1000.0).round() / 1000.0)
            )
        }
        None => with_t0(&layout, t0),
    }
}

/// A flight found in a log by its altitude: when it left the pad's height, its highest point,
/// and when it came back down. Times are seconds on the recording's clock.
#[derive(Debug, Clone, PartialEq)]
pub struct Flight {
    pub t0: f64,
    pub apogee: f64,
    pub apogee_at: f64,
    pub landed: f64,
    /// The altitude channel it was found in, and its unit.
    pub channel: String,
    pub unit: String,
}

/// Liftoff from the altitude column that rises most: the pad height is the median of the first
/// tenth of the log; a climb of more than 30 above it, reaching at least 50, is the flight; T-0 is
/// the last sample before the climb within 3 of the pad. Landing is the first sample after
/// apogee back within 10 of the pad. None when there's no such climb.
pub fn liftoff(table: &Table, p: &Proposal) -> Option<Flight> {
    let ti = p.time.index?;
    if p.time.unit == "clock" {
        return None;
    }
    let times: Vec<Option<f64>> = table.rows.iter().map(|r| infer::time_seconds(&r[ti], &p.time, p.decimal_comma)).collect();
    let first = times.iter().flatten().next().copied()?;
    let zero = if first.abs() > 1e8 || p.time.unit == "datetime" || first < 0.0 {
        first
    } else {
        0.0
    };
    let series = |c: &infer::Column| -> Vec<(f64, f64)> {
        table
            .rows
            .iter()
            .zip(&times)
            .filter_map(|(r, t)| Some((t.as_ref()? - zero, crate::csv::number(&r[c.index], p.decimal_comma)?)))
            .collect()
    };
    let best = p
        .used()
        .filter(|c| c.role == infer::Role::Altitude)
        .map(|c| (c, series(c)))
        .filter(|(_, s)| s.len() >= 20)
        .max_by(|a, b| {
            let range =
                |s: &[(f64, f64)]| s.iter().map(|x| x.1).fold(f64::NEG_INFINITY, f64::max) - s.iter().map(|x| x.1).fold(f64::INFINITY, f64::min);
            range(&a.1).total_cmp(&range(&b.1))
        })?;
    let s = best.1;
    let mut head: Vec<f64> = s.iter().take((s.len() / 10).max(5)).map(|x| x.1).collect();
    head.sort_by(f64::total_cmp);
    let pad = head[head.len() / 2];
    let climb = s.iter().position(|x| x.1 - pad > 30.0)?;
    let (top_i, top) = s.iter().enumerate().skip(climb).max_by(|a, b| a.1 .1.total_cmp(&b.1 .1))?;
    if top.1 - pad < 50.0 {
        return None;
    }
    let lift = s[..climb].iter().rposition(|x| x.1 - pad <= 3.0).unwrap_or(climb);
    let landed = s[top_i..].iter().find(|x| x.1 - pad < 10.0).map_or(s[s.len() - 1].0, |x| x.0);
    Some(Flight {
        t0: s[lift].0,
        apogee: top.1 - pad,
        apogee_at: top.0,
        landed,
        channel: best.0.channel(),
        unit: best.0.unit.clone(),
    })
}

/// When the channels mix metric and imperial units (a Blue Raven in feet beside a TeleMetrum in
/// metres), show everything in the system most of them use. Each channel keeps its own unit in
/// the data; this is only what the console shows.
pub fn with_units(layout_toml: &str, channels: &[(String, String)], prefer: Option<&str>) -> String {
    let imperial = channels
        .iter()
        .filter(|c| matches!(c.1.as_str(), "ft" | "ft/s" | "mph" | "degF" | "psi" | "lbf" | "lb" | "in" | "mi"))
        .count();
    let metric = channels
        .iter()
        .filter(|c| {
            matches!(
                c.1.as_str(),
                "m" | "km" | "m/s" | "km/h" | "degC" | "Pa" | "kPa" | "hPa" | "bar" | "N" | "kg"
            )
        })
        .count();
    let milli = channels.iter().any(|c| matches!(c.1.as_str(), "mV" | "mA"));
    if (imperial == 0 || metric == 0) && !milli || layout_toml.lines().any(|l| l.trim_start().starts_with("units =")) {
        return layout_toml.to_string();
    }
    let system = prefer.unwrap_or(if imperial >= metric { "imperial" } else { "metric" });
    let why = if prefer.is_some() {
        "the flight review page is in feet"
    } else {
        "most channels use it"
    };
    let what = if imperial > 0 && metric > 0 {
        format!("The files mix metric and imperial units ({imperial} channels imperial, {metric} metric), so readings are shown in one: {system}, since {why}.")
    } else {
        format!("Millivolts and milliamps read as volts and amps, in {system} units.")
    };
    layout_toml.replacen(
        "[ui]\n",
        &format!("[ui]\n# {what}\n# \"\" shows each channel in its own unit. The data isn't changed.\nunits = \"{system}\"\n"),
        1,
    )
}

/// A layout with T-0 set, so plots and clocks read T- and T+ as the file does. Unchanged when
/// there is no T-0 or the layout already has a [time] table.
pub fn with_t0(layout_toml: &str, t0: Option<f64>) -> String {
    match t0 {
        Some(t) if !layout_toml.lines().any(|l| l.trim() == "[time]") => format!(
            "{layout_toml}\n# T-0 is where the file's own time is zero: liftoff, for a flight computer's log.\n[time]\nt0 = {}\n",
            crate::emit::num(t)
        ),
        _ => layout_toml.to_string(),
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::csv::parse;

    /// A made-up log that sits on the pad for a minute, climbs to 1000 m and comes down.
    fn flight_log() -> String {
        let mut text = String::from("timeMPU,altitude,battVolt\n");
        for k in 0..400 {
            let t = k as f64 * 0.5;
            let alt = if t < 60.0 {
                (k % 3) as f64
            } else if t < 75.0 {
                (t - 60.0) / 15.0 * 1000.0
            } else {
                (1000.0 - (t - 75.0) * 10.0).max(0.0)
            };
            text.push_str(&format!("{},{alt:.1},4090\n", 30_000 + k * 500));
        }
        text
    }

    #[test]
    fn liftoff_is_found_from_the_altitude() {
        let t = parse(&flight_log()).unwrap();
        let p = infer::propose(&t, "radio");
        let f = liftoff(&t, &p).unwrap();
        // The recording starts 30 s into the logger's clock; the climb starts 60 s after that.
        assert!((f.t0 - 90.0).abs() < 1.0, "{f:?}");
        assert!((f.apogee - 1000.0).abs() < 5.0 && (f.landed - f.t0 - 115.0).abs() < 3.0, "{f:?}");
        let built = build(&p, &[], "radio.csv").unwrap();
        let layout = import_layout(&built, &t, &p);
        assert!(
            layout.contains("T-0 is liftoff") && layout.contains("Apogee 999 m above the pad") && layout.contains("[time]\nt0 = 90"),
            "{layout}"
        );
        assert!(layout.contains("x_range = [-10.0, 134.0]"), "{layout}");
        // Millivolts: shown as volts.
        assert!(layout.contains("units = \"metric\""), "{layout}");
        toml::from_str::<toml::Value>(&layout).unwrap();
    }

    #[test]
    fn a_log_that_never_climbs_has_no_liftoff() {
        let t =
            parse("t,altitude\n0,1\n1,2\n2,1\n3,2\n4,1\n5,2\n6,1\n7,2\n8,1\n9,2\n10,1\n11,2\n12,1\n13,2\n14,1\n15,2\n16,1\n17,2\n18,1\n19,2\n20,1\n")
                .unwrap();
        let p = infer::propose(&t, "x");
        assert!(liftoff(&t, &p).is_none());
    }

    #[test]
    fn mixed_units_pick_one_system() {
        let ch = |n: &str, u: &str| (n.to_string(), u.to_string());
        let layout = "downrange_layout = 1\n[ui]\nmin_column_width = 84.0\n";
        let mixed = [ch("a.h", "m"), ch("a.v", "m/s"), ch("b.h", "ft")];
        assert!(with_units(layout, &mixed, None).contains("units = \"metric\""));
        assert!(with_units(layout, &mixed, Some("imperial")).contains("units = \"imperial\""));
        let plain = [ch("a.h", "m"), ch("a.v", "m/s")];
        assert_eq!(with_units(layout, &plain, None), layout);
    }
}
