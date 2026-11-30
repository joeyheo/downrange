//! Flight report: one self-contained HTML file from a recording.
//!
//!   downranged report <file.mcap> --out report.html [--title "..."] [--channels a.b,c.d] [--template t.html]
//!
//! No scripts, no external fonts, no network: plots are inline SVG. It opens in any browser and
//! prints. The numbers come from the same decode, limit and analysis code as live and replay.
//!
//! A template is an HTML file with placeholders: {{title}} {{generated}} {{summary}} {{limits}}
//! {{alarms}} {{analysis}} {{plots}} {{channels}} {{calibration}} {{as_run}} {{notes}} {{style}}.
//! {{as_run}} carries its own heading, and is empty when no as-run record was given. Any of them may be left out.

use std::fmt::Write as _;
use std::sync::Arc;

use downrange_core::decimate;
use downrange_core::limits::{self, AlarmBook};
use downrange_core::schema::Mission;
use downrange_core::store::ChannelStore;

use crate::analysis::AnalysisState;
use crate::record::FileInfo;
use crate::{make_engine, record, DecodeCore, Options, Stats};

pub const DEFAULT_TEMPLATE: &str = r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>{{title}}</title>
<style>{{style}}</style></head><body>
<h1>{{title}}</h1>
<p class="dim">{{generated}}</p>
<h2>Summary</h2>{{summary}}
<h2>Limits</h2>{{limits}}
<h2>Limit changes</h2>{{alarms}}
<h2>Analysis</h2>{{analysis}}
<h2>Plots</h2>{{plots}}
<h2>Channels</h2>{{channels}}
<h2>Calibration</h2>{{calibration}}
{{as_run}}
<h2>Notes</h2>{{notes}}
</body></html>
"#;

pub const STYLE: &str = "body{font:14px/1.45 system-ui,sans-serif;max-width:1040px;margin:24px auto;padding:0 16px;color:#1c1e22}\
h1{font-size:22px;margin-bottom:2px}h2{font-size:16px;margin-top:28px;border-bottom:1px solid #d5d8dd;padding-bottom:4px}\
table{border-collapse:collapse;width:100%;font-size:13px}th,td{text-align:left;padding:3px 10px 3px 0;border-bottom:1px solid #eceef1;vertical-align:top}\
td.n,th.n{text-align:right;font-family:ui-monospace,monospace}.dim{color:#70757d}.ok{color:#1e7a3c}.warn{color:#b06f00}.alarm{color:#c0281e;font-weight:600}\
.plot{margin:14px 0}.plot svg{width:100%;height:auto;border:1px solid #e3e5e9}.plot .cap{font-size:12px;color:#40454c}\
code{font-family:ui-monospace,monospace;font-size:12px}h3{font-size:14px;margin-top:18px}@media print{h2{break-after:avoid}.plot{break-inside:avoid}}";

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn num(v: f64) -> String {
    if !v.is_finite() {
        return if v.is_nan() { "NaN".into() } else { "inf".into() };
    }
    if v != 0.0 && (v.abs() >= 1e7 || v.abs() < 1e-3) {
        format!("{v:.3e}")
    } else {
        format!("{v:.3}")
    }
}

/// Everything the report shows, gathered in one pass over the recording.
pub struct ReportData {
    pub mission: Arc<Mission>,
    pub info: FileInfo,
    pub store: ChannelStore,
    pub alarms: AlarmBook,
    pub analysis: AnalysisState,
    pub health: downrange_core::ipc::Health,
    pub t0_us: i64,
    pub t1_us: i64,
}

pub fn gather(path: &std::path::Path, mission: Arc<Mission>) -> std::io::Result<ReportData> {
    let file = record::read_file(path)?;
    gather_frames(mission, file.frames.iter().map(|f| (f.data.as_slice(), f.rx_mono_ns)), file.info)
}

/// The same decode, limits and analysis, over frames that are already in memory. Used for
/// recordings, and by evaluations that run many simulated cases without touching the disk.
pub fn gather_frames<'a>(mission: Arc<Mission>, frames: impl Iterator<Item = (&'a [u8], u64)>, info: FileInfo) -> std::io::Result<ReportData> {
    let stats = Stats::default();
    let mut store = ChannelStore::with_capacities(&mission.capacities);
    let opts = Options::new(mission.clone());
    let (mut engine, state) = make_engine(&opts, None, &stats)?;
    let mut core = DecodeCore::new(mission.clone());
    let mut count = 0u64;
    for (data, rx_mono_ns) in frames {
        core.handle(data, rx_mono_ns, &mut store, &stats);
        engine.feed(&core.tapped, &state, &stats);
        count += 1;
    }
    let info = FileInfo { frames: count, ..info };
    let times = || store.rings().filter_map(|(_, r)| Some((r.get(r.first())?.0, r.latest_time()?)));
    let t0_us = times().map(|t| t.0).min().unwrap_or(0);
    let t1_us = times().map(|t| t.1).max().unwrap_or(0);
    stats.store_evicted.store(store.evicted(), std::sync::atomic::Ordering::Relaxed);
    let health = stats.health(web_time::Instant::now(), 0);
    let analysis = std::mem::replace(&mut *state.lock().unwrap(), AnalysisState::new(None));
    Ok(ReportData {
        mission,
        info,
        store,
        alarms: core.alarms,
        analysis,
        health,
        t0_us,
        t1_us,
    })
}

struct Stat {
    n: usize,
    min: f64,
    max: f64,
    mean: f64,
    last: f64,
}

fn stat(store: &ChannelStore, ch: u16) -> Option<Stat> {
    let ring = store.ring(downrange_core::ChannelId(ch));
    let (_, chunks) = ring.range(ring.first(), ring.head());
    let mut s = Stat {
        n: 0,
        min: f64::INFINITY,
        max: f64::NEG_INFINITY,
        mean: 0.0,
        last: f64::NAN,
    };
    let mut sum = 0.0;
    for c in chunks {
        for v in c.v.iter().copied().filter(|v| v.is_finite()) {
            s.n += 1;
            s.min = s.min.min(v);
            s.max = s.max.max(v);
            sum += v;
            s.last = v;
        }
    }
    (s.n > 0).then(|| {
        s.mean = sum / s.n as f64;
        s
    })
}

/// One channel against time as inline SVG. Vertical lines mark limit changes (amber or red) and
/// analysis events (purple). Horizontal dashed lines are the channel's limit bands.
fn svg(d: &ReportData, ch: u16) -> Option<String> {
    let ring = d.store.ring(downrange_core::ChannelId(ch));
    let (w, h, left, bottom, top) = (1000.0, 220.0, 64.0, 22.0, 8.0);
    let dec = decimate::minmax(ring, d.t0_us, d.t1_us, 900, i64::MAX);
    let pts: Vec<[f64; 2]> = dec.segments.iter().flatten().copied().collect();
    if pts.is_empty() || d.t1_us <= d.t0_us {
        return None;
    }
    let limit = d.mission.limits[ch as usize];
    let mut lo = pts.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
    let mut hi = pts.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max);
    // Show a limit band when it is near the data, so "how close did it get" can be read off.
    let bands: Vec<(f64, &str)> = limit
        .iter()
        .flat_map(|l| {
            [
                (l.alarm_low, "#c0281e"),
                (l.warn_low, "#b06f00"),
                (l.warn_high, "#b06f00"),
                (l.alarm_high, "#c0281e"),
            ]
        })
        .filter_map(|(v, c)| v.map(|v| (v, c)))
        .collect();
    let span0 = (hi - lo).max(1e-9);
    for (v, _) in &bands {
        if *v > lo - span0 && *v < hi + span0 {
            lo = lo.min(*v);
            hi = hi.max(*v);
        }
    }
    if hi - lo < 1e-12 {
        lo -= 0.5;
        hi += 0.5;
    }
    let pad = (hi - lo) * 0.06;
    let (lo, hi) = (lo - pad, hi + pad);
    let (t0, t1) = (d.t0_us as f64 * 1e-6, d.t1_us as f64 * 1e-6);
    let x = |t: f64| left + (t - t0) / (t1 - t0) * (w - left - 6.0);
    let y = |v: f64| top + (hi - v) / (hi - lo) * (h - top - bottom);
    let mut s = String::new();
    let _ = write!(s, r#"<svg viewBox="0 0 {w} {h}" xmlns="http://www.w3.org/2000/svg" role="img">"#);
    let _ = write!(
        s,
        r##"<rect x="{left}" y="{top}" width="{}" height="{}" fill="#fafbfc"/>"##,
        w - left - 6.0,
        h - top - bottom
    );
    for k in 0..=4 {
        let v = lo + (hi - lo) * k as f64 / 4.0;
        let _ = write!(
            s,
            r##"<line x1="{left}" x2="{}" y1="{y:.1}" y2="{y:.1}" stroke="#e6e8ec"/><text x="{}" y="{:.1}" font-size="11" text-anchor="end" fill="#555" font-family="monospace">{}</text>"##,
            w - 6.0,
            left - 6.0,
            y(v) + 4.0,
            num(v),
            y = y(v)
        );
    }
    for k in 0..=5 {
        let t = t0 + (t1 - t0) * k as f64 / 5.0;
        let _ = write!(
            s,
            r##"<text x="{:.1}" y="{}" font-size="11" text-anchor="{}" fill="#555" font-family="monospace">{:.1} s</text>"##,
            x(t),
            h - 6.0,
            if k == 5 { "end" } else { "middle" },
            t
        );
    }
    for (v, color) in &bands {
        if *v >= lo && *v <= hi {
            let _ = write!(
                s,
                r#"<line x1="{left}" x2="{}" y1="{y:.1}" y2="{y:.1}" stroke="{color}" stroke-dasharray="6 4"/>"#,
                w - 6.0,
                y = y(*v)
            );
        }
    }
    for r in d.alarms.log.iter().filter(|r| r.channel == ch) {
        let color = if r.to == limits::ALARM {
            "#c0281e"
        } else if r.to == limits::WARN {
            "#b06f00"
        } else {
            "#1e7a3c"
        };
        let _ = write!(
            s,
            r#"<line x1="{x:.1}" x2="{x:.1}" y1="{top}" y2="{}" stroke="{color}" stroke-width="1.2"/>"#,
            h - bottom,
            x = x(r.t_us as f64 * 1e-6)
        );
    }
    for e in &d.analysis.events {
        let _ = write!(
            s,
            r##"<line x1="{x:.1}" x2="{x:.1}" y1="{top}" y2="{}" stroke="#7a3fb8" stroke-dasharray="2 3"/>"##,
            h - bottom,
            x = x(e.t_detect_us as f64 * 1e-6)
        );
    }
    for seg in &dec.segments {
        let mut path = String::new();
        for (k, p) in seg.iter().enumerate() {
            let _ = write!(path, "{}{:.1},{:.1}", if k == 0 { "M" } else { "L" }, x(p[0]), y(p[1]));
        }
        let _ = write!(s, r##"<path d="{path}" fill="none" stroke="#1464c8" stroke-width="1.3"/>"##);
    }
    s.push_str("</svg>");
    Some(s)
}

/// Channels plotted when none are asked for: analysis inputs, channels with limits, derived
/// channels, then the first channel of each packet. At most sixteen.
pub fn default_plots(m: &Mission) -> Vec<u16> {
    let mut out: Vec<u16> = Vec::new();
    let mut add = |ch: u16| {
        if !out.contains(&ch) && out.len() < 16 {
            out.push(ch);
        }
    };
    for ch in m.analysis.iter().flat_map(|a| a.inputs.values()) {
        add(ch.0);
    }
    for (i, _) in m.limits.iter().enumerate().filter(|(_, l)| l.is_some()) {
        add(i as u16);
    }
    for d in &m.derived {
        add(d.channel.0);
    }
    let mut seen = std::collections::BTreeSet::new();
    for c in &m.channels {
        if seen.insert(c.name.split('.').next().unwrap_or("").to_string()) {
            add(c.id);
        }
    }
    out
}

pub struct ReportOptions {
    pub title: Option<String>,
    /// Channel names to plot. Empty: `default_plots`.
    pub channels: Vec<String>,
    pub template: Option<String>,
    /// Shown in the header. The caller supplies it so the report itself reads no clock.
    pub generated: String,
    pub source: String,
    /// The procedure's as-run record, if one was given. Shown as its own section.
    pub as_run: Vec<downrange_core::asrun::Event>,
}

pub fn render(d: &ReportData, o: &ReportOptions) -> Result<String, String> {
    let m = &d.mission;
    let h = &d.health;
    let title = o.title.clone().unwrap_or_else(|| format!("{}: flight report", m.name));
    let level_class = |l: u8| ["ok", "warn", "alarm"][l.min(2) as usize];

    let mut summary = String::from("<table>");
    let mut row = |k: &str, v: String| {
        let _ = write!(summary, "<tr><th>{}</th><td>{}</td></tr>", esc(k), v);
    };
    row("Recording", format!("<code>{}</code>", esc(&o.source)));
    row("Mission", esc(&m.name));
    row(
        "Written by",
        esc(&format!(
            "Downrange {}, recording format {}",
            d.info.written_by.as_deref().unwrap_or("unknown (before 0.1.0-alpha.1)"),
            d.info.recording_format.map_or("unversioned".to_string(), |v| v.to_string())
        )),
    );
    row(
        "Vehicle time covered",
        format!(
            "{:.2} s to {:.2} s ({:.2} s)",
            d.t0_us as f64 * 1e-6,
            d.t1_us as f64 * 1e-6,
            (d.t1_us - d.t0_us) as f64 * 1e-6
        ),
    );
    let offs: Vec<i64> = d.info.time.iter().filter_map(|n| n.offset_us).collect();
    row(
        "Time source",
        esc(&match (d.info.time.first(), offs.iter().min(), offs.iter().max()) {
            (None, ..) => "this computer's clock, uncorrected".to_string(),
            (Some(n), Some(lo), Some(hi)) => format!(
                "{}. This computer minus GPS UTC: {:+.1} ms to {:+.1} ms",
                n.source,
                *lo as f64 / 1e3,
                *hi as f64 / 1e3
            ),
            (Some(n), ..) => format!("{}, which never had a fix: this computer's clock, uncorrected", n.source),
        }),
    );
    row("Frames in file / decoded", format!("{} / {}", d.info.frames, h.decoded_frames));
    row("Samples", format!("{}", h.samples));
    let clean = h.seq_lost + h.crc_errors + h.wire_errors + h.decode_errors == 0;
    row(
        "Link",
        format!(
            "<span class=\"{}\">{} lost upstream, {} CRC errors, {} bad frames, {} duplicates, {} late</span>",
            if clean { "ok" } else { "warn" },
            h.seq_lost,
            h.crc_errors,
            h.wire_errors + h.decode_errors,
            h.seq_dup,
            h.seq_late
        ),
    );
    row("Vehicle clock", format!("{} wraps, {} resets", h.clock_wraps, h.clock_epochs));
    if d.info.truncated {
        row(
            "File",
            "<span class=\"warn\">The recording has no footer: it was cut off. Everything up to the last sync is here.</span>".into(),
        );
    }
    let (warn_now, alarm_now) = d.alarms.counts();
    row(
        "Limits",
        format!(
            "{} changes. At the end: <span class=\"{}\">{} at alarm</span>, <span class=\"{}\">{} at warning</span>",
            d.alarms.seq,
            if alarm_now > 0 { "alarm" } else { "ok" },
            alarm_now,
            if warn_now > 0 { "warn" } else { "ok" },
            warn_now
        ),
    );
    row(
        "Analysis",
        format!("{} events, {} phase transitions", d.analysis.events.len(), d.analysis.transitions.len()),
    );
    summary.push_str("</table>");

    // Limits: one row per limited channel, with how far the data went.
    let mut lim = String::new();
    let limited: Vec<usize> = m.limits.iter().enumerate().filter(|(_, l)| l.is_some()).map(|(i, _)| i).collect();
    if limited.is_empty() {
        lim.push_str("<p class=\"dim\">This mission sets no limits.</p>");
    } else {
        lim.push_str("<table><tr><th>Channel</th><th class=n>Alarm low</th><th class=n>Warn low</th><th class=n>Warn high</th><th class=n>Alarm high</th><th class=n>Min seen</th><th class=n>Max seen</th><th>Worst</th><th>At end</th></tr>");
        for i in limited {
            let (c, l) = (&m.channels[i], m.limits[i].unwrap());
            let st = stat(&d.store, i as u16);
            let worst = d
                .alarms
                .log
                .iter()
                .filter(|r| r.channel as usize == i)
                .map(|r| r.to)
                .max()
                .unwrap_or(limits::OK);
            let end = d.alarms.level(i as u16);
            let f = |v: Option<f64>| v.map_or("".to_string(), num);
            let _ = write!(
                lim,
                "<tr><td>{} <span class=dim>{}</span></td><td class=n>{}</td><td class=n>{}</td><td class=n>{}</td><td class=n>{}</td><td class=n>{}</td><td class=n>{}</td><td class={}>{}</td><td class={}>{}</td></tr>",
                esc(&c.name),
                esc(&c.unit),
                f(l.alarm_low),
                f(l.warn_low),
                f(l.warn_high),
                f(l.alarm_high),
                st.as_ref().map_or("no data".into(), |s| num(s.min)),
                st.as_ref().map_or(String::new(), |s| num(s.max)),
                level_class(worst),
                limits::level_name(worst),
                level_class(end),
                limits::level_name(end)
            );
        }
        lim.push_str("</table>");
    }

    let mut al = String::new();
    if d.alarms.log.is_empty() {
        al.push_str("<p class=\"dim\">No channel left its limits.</p>");
    } else {
        if d.alarms.seq as usize > d.alarms.log.len() {
            let _ = write!(
                al,
                "<p class=warn>Showing the last {} of {} changes.</p>",
                d.alarms.log.len(),
                d.alarms.seq
            );
        }
        al.push_str(
            "<table><tr><th class=n>T+ s</th><th>Channel</th><th>From</th><th>To</th><th class=n>Value</th><th class=n>Limit crossed</th></tr>",
        );
        for r in &d.alarms.log {
            let c = &m.channels[r.channel as usize];
            let _ = write!(
                al,
                "<tr><td class=n>{:.3}</td><td>{}</td><td class={}>{}</td><td class={}>{}</td><td class=n>{} {}</td><td class=n>{}</td></tr>",
                r.t_us as f64 * 1e-6,
                esc(&c.name),
                level_class(r.from),
                limits::level_name(r.from),
                level_class(r.to),
                limits::level_name(r.to),
                num(r.value),
                esc(&c.unit),
                r.limit.map_or(String::new(), num)
            );
        }
        al.push_str("</table>");
    }

    let mut an = String::new();
    match &d.analysis.info {
        None => an.push_str("<p class=\"dim\">This mission has no analysis module.</p>"),
        Some(info) => {
            let _ = write!(
                an,
                "<p>Module <code>{}</code>. Components: <code>{}</code>.</p>",
                esc(&info.module),
                esc(&info.components.join(", "))
            );
            an.push_str("<p class=\"dim\">Everything in this section is computed, not measured. Assumptions:</p><ul>");
            for a in &info.assumptions {
                let _ = write!(an, "<li class=dim>{}</li>", esc(a));
            }
            an.push_str("</ul>");
            if !d.analysis.transitions.is_empty() {
                an.push_str("<h3>Phase transitions</h3><table><tr><th class=n>T+ s</th><th>From</th><th>To</th><th>Evidence</th></tr>");
                for t in &d.analysis.transitions {
                    let _ = write!(
                        an,
                        "<tr><td class=n>{:.3}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                        t.t_us as f64 * 1e-6,
                        esc(&t.from),
                        esc(&t.to),
                        esc(&t.evidence)
                    );
                }
                an.push_str("</table>");
            }
            an.push_str("<h3>Monitor events</h3>");
            if d.analysis.events.is_empty() {
                an.push_str("<p class=\"dim\">None.</p>");
            }
            for e in &d.analysis.events {
                let _ = write!(
                    an,
                    "<p><b>Event {}</b>: {}<br>Onset T+{:.2} s, detected T+{:.2} s, last T+{:.2} s. Statistic {} against threshold {} ({}). Mean residual {} {} ({} sigma) over {} samples on <code>{}</code>.</p>",
                    e.id,
                    esc(&e.claim),
                    e.t_onset_us as f64 * 1e-6,
                    e.t_detect_us as f64 * 1e-6,
                    e.t_last_us as f64 * 1e-6,
                    num(e.statistic),
                    num(e.threshold),
                    esc(&e.rule),
                    num(e.mean_residual),
                    esc(&e.residual_unit),
                    num(e.mean_residual_sigmas),
                    e.samples,
                    esc(&e.channels.join(", "))
                );
                an.push_str("<p class=\"dim\">Possible explanations. These are not conclusions:</p><ul>");
                for c in &e.candidates {
                    let _ = write!(an, "<li>{} <span class=dim>Check: {}</span></li>", esc(&c.hypothesis), esc(&c.check));
                }
                an.push_str("</ul>");
            }
            // The last prediction of each quantity made while it was still valid.
            let mut seen = std::collections::BTreeSet::new();
            let mut rows = String::new();
            for p in d
                .analysis
                .predictions
                .iter()
                .rev()
                .filter(|p| p.validity == downrange_core::analysis::Validity::Valid)
            {
                if seen.insert(p.quantity.clone()) {
                    let _ = write!(
                        rows,
                        "<tr><td>{}</td><td class=n>{} +/- {} {}</td><td class=n>{:.2}</td><td><code>{}</code></td></tr>",
                        esc(&p.quantity),
                        num(p.value),
                        num(2.0 * p.sigma),
                        esc(&p.unit),
                        p.t_made_us as f64 * 1e-6,
                        esc(&p.method)
                    );
                }
            }
            if !rows.is_empty() {
                let _ = write!(an, "<h3>Last valid predictions</h3><table><tr><th>Quantity</th><th class=n>Value, 2 sigma</th><th class=n>Made at T+ s</th><th>Method</th></tr>{rows}</table>");
            }
        }
    }

    let chosen: Vec<u16> = if o.channels.is_empty() {
        default_plots(m)
    } else {
        let mut v = Vec::new();
        for n in &o.channels {
            v.push(
                m.channel_by_name(n)
                    .ok_or(format!("--channels: '{n}' is not a channel in this mission"))?
                    .0,
            );
        }
        v
    };
    let mut plots = String::new();
    for ch in chosen {
        let c = &m.channels[ch as usize];
        match svg(d, ch) {
            Some(g) => {
                let kind = if c.kind == "derived" {
                    format!(" <span class=dim>derived: <code>{}</code></span>", esc(c.expr.as_deref().unwrap_or("")))
                } else {
                    String::new()
                };
                let _ = write!(
                    plots,
                    "<div class=plot><div class=cap><b>{}</b> [{}]{}</div>{}</div>",
                    esc(&c.name),
                    esc(&c.unit),
                    kind,
                    g
                );
            }
            None => {
                let _ = write!(plots, "<p class=dim>{}: no data.</p>", esc(&c.name));
            }
        }
    }
    plots.push_str("<p class=dim>Blue: the channel, drawn as min and max per column. Dashed horizontal: limit bands. Solid vertical: limit changes. Dotted purple vertical: monitor events.</p>");

    let mut chans = String::from("<table><tr><th>Channel</th><th>Unit</th><th>Kind</th><th class=n>Samples</th><th class=n>Min</th><th class=n>Mean</th><th class=n>Max</th><th class=n>Last</th></tr>");
    for c in &m.channels {
        let st = stat(&d.store, c.id);
        let last = st.as_ref().map_or(String::new(), |s| {
            c.state_name(s.last).map_or(num(s.last), |n| format!("{} ({})", esc(n), num(s.last)))
        });
        let _ = write!(
            chans,
            "<tr><td>{}</td><td>{}</td><td>{}</td><td class=n>{}</td><td class=n>{}</td><td class=n>{}</td><td class=n>{}</td><td class=n>{}</td></tr>",
            esc(&c.name),
            esc(&c.unit),
            esc(&c.kind),
            st.as_ref().map_or(0, |s| s.n),
            st.as_ref().map_or(String::new(), |s| num(s.min)),
            st.as_ref().map_or(String::new(), |s| num(s.mean)),
            st.as_ref().map_or(String::new(), |s| num(s.max)),
            last
        );
    }
    chans.push_str("</table>");
    if h.store_evicted > 0 {
        let _ = write!(chans, "<p class=warn>{} samples were older than the mission's memory settings keep. Statistics and plots cover what was kept. The recording still has everything: raise store.retention_s or the budget and run the report again.</p>", h.store_evicted);
    }

    let notes = "<ul><li>Produced offline from the raw recording by the same decode, limit and analysis code Downrange runs live.</li>\
<li>Estimates, predictions and monitor events are computed. They are not measurements, and the analysis has not been validated against flight data.</li>\
<li>Downrange is experimental software. This report is not a certified record.</li></ul>";

    let template = o.template.as_deref().unwrap_or(DEFAULT_TEMPLATE);
    // Calibration as of the day the run was recorded, so a later lapse doesn't mark old data.
    let mut calibration = String::new();
    let day = crate::calib::recorded_on(&d.info);
    let rows = day.map(|day| crate::calib::rows(m, day)).unwrap_or_default();
    if m.channels.iter().all(|c| c.sensor.is_none()) {
        calibration.push_str("<p class=\"dim\">No channel names its sensor in the mission file.</p>");
    } else if let Some(day) = day {
        let _ = write!(
            calibration,
            "<p class=\"dim\">As of {}, the day this was recorded.</p><table><tr><th>Channel</th><th>Sensor</th><th>Calibrated</th><th>By</th><th>Certificate</th><th>Due</th><th>Conversion</th><th>Status</th></tr>",
            downrange_core::calib::civil_from_days(day)
        );
        for r in &rows {
            let s = &r.sensor.def;
            let class = if r.status.is_problem() {
                "alarm"
            } else if matches!(r.status, downrange_core::calib::Status::DueSoon(_)) {
                "warn"
            } else {
                "ok"
            };
            let _ = write!(
                calibration,
                "<tr><td><code>{}</code></td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td><code>{}</code></td><td class=\"{class}\">{}</td></tr>",
                esc(r.channel),
                esc(&r.sensor.label()),
                esc(&s.calibrated),
                esc(&s.by),
                esc(&s.certificate),
                esc(&r.sensor.due_date),
                esc(&r.sensor.conversion),
                esc(&r.status.words())
            );
        }
        calibration.push_str("</table>");
    } else {
        calibration.push_str("<p class=\"dim\">The recording has no receive times, so the calibration status on the day can't be worked out.</p>");
    }
    Ok(template
        .replace("{{style}}", STYLE)
        .replace("{{title}}", &esc(&title))
        .replace("{{generated}}", &esc(&o.generated))
        .replace("{{summary}}", &summary)
        .replace("{{limits}}", &lim)
        .replace("{{alarms}}", &al)
        .replace("{{analysis}}", &an)
        .replace("{{plots}}", &plots)
        .replace("{{channels}}", &chans)
        .replace("{{calibration}}", &calibration)
        .replace(
            "{{as_run}}",
            &if o.as_run.is_empty() {
                String::new()
            } else {
                format!("<h2>As run</h2>{}", crate::asrun::section(&o.as_run))
            },
        )
        .replace("{{notes}}", notes))
}
