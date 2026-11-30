//! Static fire report: what a propulsion team hands in after a hot fire.
//!
//!   downranged hotfire <recording.mcap> [--thrust <channel>] [--pressure <channel>] [--out <dir>]
//!                      [--threshold 0.05] [--no-tare] [--propellant-kg <kg>] [--name <motor name>]
//!                      [--diameter-mm <mm> --length-mm <mm> --total-kg <kg>]
//!
//! It writes, into `--out` (default: next to the recording):
//!
//! - `<name>-hotfire.csv`: Time (sec), Pressure (Pa), Thrust (N), from 1 s before ignition to 1 s
//!   after burnout, time zero at ignition. The columns IREC asks for with an instrumented hot fire
//!   (Design, Test & Evaluation Guide, 5.16.5).
//! - `<name>-hotfire.html`: thrust and pressure plots, total impulse, burn time, peak and average
//!   thrust, peak and average pressure, motor class, and Isp when the propellant mass is given.
//! - `<name>.eng`: the thrust curve as a RASP engine file, for OpenRocket and RockSim. Only when
//!   the diameter, length, propellant mass and total mass are all given, since a sim needs them.
//!
//! How the numbers are found, so they can be checked by hand:
//!
//! - Tare: the median thrust of the first 10% of samples (at most 200) is the load cell's zero,
//!   and is taken off every sample. The recording must start before ignition. `--no-tare` keeps
//!   the raw values.
//! - Ignition and burnout: the first and last sample at or above the threshold (default 5%) of
//!   peak thrust. Burn time is the time between them.
//! - Total impulse: thrust integrated over the burn by the trapezoid rule. Average thrust is total
//!   impulse over burn time.
//! - Motor class: the NAR/Tripoli letter for that total impulse (A up to 2.5 N·s, each letter
//!   doubles).
//! - Pressure is converted to pascals as recorded: gauge stays gauge, absolute stays absolute.
//!   Pressure samples are matched to thrust samples by linear interpolation in time.

use std::fmt::Write as _;

use downrange_core::ChannelId;

use crate::report::ReportData;

/// One channel's samples: seconds from the start of the recording, and values in SI units.
#[derive(Debug, Clone, Default)]
pub struct Series {
    pub name: String,
    pub unit: String,
    pub t: Vec<f64>,
    pub v: Vec<f64>,
}

/// Newtons per unit of force, for the units mission files use.
pub fn newtons_per(unit: &str) -> Option<f64> {
    downrange_setup::workspace::newtons_per(unit)
}

/// Pascals per unit of pressure.
pub fn pascals_per(unit: &str) -> Option<f64> {
    Some(match unit.trim() {
        "Pa" => 1.0,
        "kPa" => 1e3,
        "MPa" => 1e6,
        "hPa" | "mbar" => 100.0,
        "bar" | "barg" | "bara" => 1e5,
        "psi" | "psig" | "psia" => 6_894.757_293_168,
        "atm" => 101_325.0,
        "inHg" => 3_386.389,
        "mmHg" | "torr" | "Torr" => 133.322_368,
        _ => return None,
    })
}

/// Every sample of a channel the store still holds, converted with `scale`.
pub fn series(d: &ReportData, ch: u16, scale: f64) -> Series {
    let info = &d.mission.channels[ch as usize];
    let ring = d.store.ring(ChannelId(ch));
    let (_, chunks) = ring.range(ring.first(), ring.head());
    let mut s = Series {
        name: info.name.clone(),
        unit: info.unit.clone(),
        ..Default::default()
    };
    for c in chunks {
        for (t, v) in c.t.iter().zip(c.v.iter()) {
            if v.is_finite() {
                s.t.push((*t - d.t0_us) as f64 * 1e-6);
                s.v.push(*v * scale);
            }
        }
    }
    s
}

/// The channel to use for thrust or pressure: the one named, or the only one whose unit fits,
/// or among several the one whose name says so.
pub fn pick(d: &ReportData, named: Option<&str>, what: &str) -> Result<Option<(u16, f64)>, String> {
    let convert = |unit: &str| if what == "thrust" { newtons_per(unit) } else { pascals_per(unit) };
    let chans = &d.mission.channels;
    if let Some(name) = named {
        let i = chans
            .iter()
            .position(|c| c.name == name)
            .ok_or(format!("no channel called '{name}' in this recording's mission"))?;
        let scale = convert(&chans[i].unit).ok_or(format!("{name} is in '{}', which isn't a {what} unit Downrange converts", chans[i].unit))?;
        return Ok(Some((i as u16, scale)));
    }
    let fits: Vec<usize> = (0..chans.len()).filter(|&i| convert(&chans[i].unit).is_some()).collect();
    let words: &[&str] = if what == "thrust" {
        &["thrust", "load", "force"]
    } else {
        &["chamber", "pc", "cc", "combustion"]
    };
    let by_name: Vec<usize> = fits
        .iter()
        .copied()
        .filter(|&i| {
            let n = chans[i].name.to_ascii_lowercase();
            words
                .iter()
                .any(|w| n.split(|c: char| !c.is_ascii_alphanumeric()).any(|part| part.starts_with(w)))
        })
        .collect();
    let choice = match (fits.len(), by_name.len()) {
        (0, _) => return Ok(None),
        (1, _) => fits[0],
        (_, 1) => by_name[0],
        _ => {
            let names: Vec<&str> = fits.iter().map(|&i| chans[i].name.as_str()).collect();
            return Err(format!("several channels could be {what}: {}. Name one with --{what}.", names.join(", ")));
        }
    };
    Ok(Some((choice as u16, convert(&chans[choice].unit).expect("filtered on it"))))
}

/// Thrust, pressure and the firing's figures from decoded data, with notes on anything that
/// limits them.
pub struct Found {
    pub thrust: Series,
    pub pressure: Option<Series>,
    pub fire: HotFire,
    pub notes: Vec<String>,
}

pub fn from_data(d: &ReportData, thrust: Option<&str>, pressure: Option<&str>, o: &Options) -> Result<Found, String> {
    let (tc, tk) = pick(d, thrust, "thrust")?.ok_or(
        "no channel in newtons, kilonewtons, lbf or kgf. Name the thrust channel with --thrust, and give it a force unit in the mission file",
    )?;
    let th = series(d, tc, tk);
    let p = pick(d, pressure, "pressure")?.map(|(pc, pk)| series(d, pc, pk));
    let fire = analyze(&th, p.as_ref(), o)?;
    let mut notes = Vec::new();
    if p.is_none() {
        notes.push("No pressure channel, so the Pressure (Pa) column is empty. IREC asks for chamber pressure with a hot fire.".into());
    }
    if d.health.store_evicted > 0 {
        notes.push(format!(
            "{} samples were dropped because the run was longer than the mission file's store holds. Raise the capacity in [store] and run this again.",
            d.health.store_evicted
        ));
    }
    if fire.sample_period_s > 0.0 && fire.burn_time_s / fire.sample_period_s < 50.0 {
        notes.push(format!(
            "Only {} thrust samples in the burn. Burn time and impulse are rough at that rate.",
            fire.samples_in_burn
        ));
    }
    Ok(Found {
        thrust: th,
        pressure: p,
        fire,
        notes,
    })
}

#[derive(Debug, Clone)]
pub struct Options {
    /// Fraction of peak thrust that counts as burning.
    pub threshold: f64,
    pub tare: bool,
    pub propellant_kg: Option<f64>,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            threshold: 0.05,
            tare: true,
            propellant_kg: None,
        }
    }
}

/// The figures of one firing. Times are seconds from the start of the recording.
#[derive(Debug, Clone)]
pub struct HotFire {
    pub tare_n: f64,
    pub ignition_s: f64,
    pub burnout_s: f64,
    pub burn_time_s: f64,
    pub total_impulse_ns: f64,
    pub peak_thrust_n: f64,
    pub peak_thrust_at_s: f64,
    pub average_thrust_n: f64,
    pub peak_pressure_pa: Option<f64>,
    pub average_pressure_pa: Option<f64>,
    pub class: String,
    pub isp_s: Option<f64>,
    pub threshold: f64,
    pub samples_in_burn: usize,
    /// Mean time between thrust samples during the burn.
    pub sample_period_s: f64,
}

const G0: f64 = 9.806_65;

/// The NAR/Tripoli letter for a total impulse in N·s: A is 1.26 to 2.50, and each letter doubles.
pub fn motor_class(impulse_ns: f64) -> String {
    if impulse_ns <= 0.625 {
        return "1/4A or smaller".into();
    }
    if impulse_ns <= 1.25 {
        return "1/2A".into();
    }
    let n = (impulse_ns / 2.5).log2().ceil().max(0.0) as u32;
    // Past Z the letters run AA, AB, ..., as the motor classes do.
    let letter = |i: u32| (b'A' + i as u8) as char;
    if n < 26 {
        letter(n).to_string()
    } else {
        format!("{}{}", letter(n / 26 - 1), letter(n % 26))
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    if v.is_empty() {
        return 0.0;
    }
    let m = v.len() / 2;
    if v.len() % 2 == 1 {
        v[m]
    } else {
        0.5 * (v[m - 1] + v[m])
    }
}

/// Linear interpolation of `s` at `t`. None outside its time span.
fn at(s: &Series, t: f64) -> Option<f64> {
    if s.t.is_empty() || t < s.t[0] || t > *s.t.last()? {
        return None;
    }
    let i = s.t.partition_point(|x| *x < t);
    if i == 0 {
        return Some(s.v[0]);
    }
    let (t0, t1, v0, v1) = (s.t[i - 1], s.t[i], s.v[i - 1], s.v[i]);
    Some(if t1 > t0 { v0 + (v1 - v0) * (t - t0) / (t1 - t0) } else { v1 })
}

/// Thrust with the tare taken off, as the report uses it.
pub fn tared(thrust: &Series, o: &Options) -> (Series, f64) {
    let n = (thrust.v.len() / 10).clamp(1, 200).min(thrust.v.len());
    let tare = if o.tare { median(thrust.v[..n].to_vec()) } else { 0.0 };
    let mut s = thrust.clone();
    s.v.iter_mut().for_each(|v| *v -= tare);
    (s, tare)
}

pub fn analyze(thrust: &Series, pressure: Option<&Series>, o: &Options) -> Result<HotFire, String> {
    if thrust.v.len() < 3 {
        return Err(format!("{} has {} samples; a firing needs more", thrust.name, thrust.v.len()));
    }
    if !(0.0..1.0).contains(&o.threshold) || o.threshold == 0.0 {
        return Err("--threshold is a fraction of peak thrust, between 0 and 1".into());
    }
    let (s, tare) = tared(thrust, o);
    let (ipk, &peak) = s.v.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).expect("checked non-empty");
    if peak <= 0.0 {
        return Err(format!(
            "{} never rises above its zero ({tare:.3} N): no firing in this recording",
            thrust.name
        ));
    }
    let level = o.threshold * peak;
    let i0 = s.v[..=ipk].iter().position(|v| *v >= level).expect("the peak is at or above it");
    let i1 = ipk + s.v[ipk..].iter().rposition(|v| *v >= level).expect("the peak is at or above it");
    let (ig, bo) = (s.t[i0], s.t[i1]);
    let mut impulse = 0.0;
    for i in i0..i1 {
        impulse += 0.5 * (s.v[i] + s.v[i + 1]) * (s.t[i + 1] - s.t[i]);
    }
    let burn = bo - ig;
    let (peak_p, avg_p) = match pressure {
        Some(p) if !p.t.is_empty() => {
            let inside: Vec<f64> = p.t.iter().zip(&p.v).filter(|(t, _)| **t >= ig && **t <= bo).map(|(_, v)| *v).collect();
            let peak = inside.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let avg = inside.iter().sum::<f64>() / inside.len().max(1) as f64;
            if inside.is_empty() {
                (None, None)
            } else {
                (Some(peak), Some(avg))
            }
        }
        _ => (None, None),
    };
    Ok(HotFire {
        tare_n: tare,
        ignition_s: ig,
        burnout_s: bo,
        burn_time_s: burn,
        total_impulse_ns: impulse,
        peak_thrust_n: peak,
        peak_thrust_at_s: s.t[ipk],
        average_thrust_n: if burn > 0.0 { impulse / burn } else { 0.0 },
        peak_pressure_pa: peak_p,
        average_pressure_pa: avg_p,
        class: motor_class(impulse),
        isp_s: o.propellant_kg.filter(|m| *m > 0.0).map(|m| impulse / (m * G0)),
        threshold: o.threshold,
        samples_in_burn: i1 - i0 + 1,
        sample_period_s: if i1 > i0 { burn / (i1 - i0) as f64 } else { 0.0 },
    })
}

/// The CSV IREC asks for: Time (sec), Pressure (Pa), Thrust (N). From 1 s before ignition to
/// 1 s after burnout, time zero at ignition, one row per thrust sample. Pressure is left empty
/// where there is no pressure channel or no pressure sample around that time.
pub fn csv(thrust: &Series, pressure: Option<&Series>, hf: &HotFire, o: &Options) -> String {
    let (s, _) = tared(thrust, o);
    let mut out = String::from("Time (sec),Pressure (Pa),Thrust (N)\n");
    for (t, v) in s.t.iter().zip(&s.v) {
        if *t < hf.ignition_s - 1.0 || *t > hf.burnout_s + 1.0 {
            continue;
        }
        let p = pressure.and_then(|p| at(p, *t)).map(|p| format!("{p:.1}")).unwrap_or_default();
        let _ = writeln!(out, "{:.6},{p},{:.3}", t - hf.ignition_s, v);
    }
    out
}

/// Motor details a RASP .eng file needs and a recording can't know.
#[derive(Debug, Clone)]
pub struct EngDetails {
    pub name: String,
    pub diameter_mm: f64,
    pub length_mm: f64,
    pub propellant_kg: f64,
    pub total_kg: f64,
}

/// The burn as a RASP engine file: a header line, then time and thrust from ignition, ending at
/// zero thrust. At most 64 points, which some simulators require; the impulse of the points is
/// within a few percent of the measured one, and the header comment gives the measured value.
pub fn eng(thrust: &Series, hf: &HotFire, o: &Options, e: &EngDetails) -> String {
    let (s, _) = tared(thrust, o);
    let burn: Vec<(f64, f64)> =
        s.t.iter()
            .zip(&s.v)
            .filter(|(t, _)| **t >= hf.ignition_s && **t <= hf.burnout_s)
            .map(|(t, v)| (t - hf.ignition_s, v.max(0.0)))
            .collect();
    let step = burn.len().div_ceil(62).max(1);
    let mut pts: Vec<(f64, f64)> = burn.iter().step_by(step).copied().collect();
    if pts.first().is_some_and(|p| p.0 > 0.0) || pts.is_empty() {
        pts.insert(0, (0.0, burn.first().map_or(0.0, |p| p.1)));
    }
    let end = (hf.burn_time_s + hf.sample_period_s.max(1e-3)).max(pts.last().map_or(0.0, |p| p.0) + 1e-3);
    let name: String = e.name.chars().map(|c| if c.is_whitespace() { '_' } else { c }).collect();
    let mut out = format!(
        "; {name}: measured by Downrange. Total impulse {:.1} N*s, burn {:.3} s, peak {:.1} N.\n",
        hf.total_impulse_ns, hf.burn_time_s, hf.peak_thrust_n
    );
    let _ = writeln!(
        out,
        "{name} {:.0} {:.0} 0 {:.4} {:.4} Downrange",
        e.diameter_mm, e.length_mm, e.propellant_kg, e.total_kg
    );
    for (t, f) in pts.iter().filter(|p| p.0 < end) {
        // RASP reads a zero thrust as the end, so a zero inside the burn is written as a hair above.
        let _ = writeln!(out, "{t:.4} {:.3}", f.max(0.001));
    }
    let _ = writeln!(out, "{end:.4} 0.000");
    out
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// A plot of one series over the firing window, the burn shaded.
fn plot(s: &Series, unit: &str, hf: &HotFire, colour: &str) -> String {
    let (w, h, left, bottom, top) = (1000.0, 240.0, 70.0, 26.0, 10.0);
    let (a, b) = (hf.ignition_s - 1.0, hf.burnout_s + 1.0);
    let pts: Vec<(f64, f64)> =
        s.t.iter()
            .zip(&s.v)
            .filter(|(t, _)| **t >= a && **t <= b)
            .map(|(t, v)| (*t, *v))
            .collect();
    if pts.is_empty() {
        return String::new();
    }
    let lo = pts.iter().map(|p| p.1).fold(f64::INFINITY, f64::min).min(0.0);
    let hi = pts.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max).max(lo + 1e-9);
    let x = |t: f64| left + (t - a) / (b - a) * (w - left - 8.0);
    let y = |v: f64| top + (1.0 - (v - lo) / (hi - lo)) * (h - top - bottom);
    let mut svg = format!("<svg viewBox='0 0 {w} {h}' xmlns='http://www.w3.org/2000/svg' font-family='system-ui,sans-serif' font-size='11'>");
    let _ = write!(
        svg,
        "<rect x='{:.1}' y='{top}' width='{:.1}' height='{:.1}' fill='#f3ede3'/>",
        x(hf.ignition_s),
        x(hf.burnout_s) - x(hf.ignition_s),
        h - top - bottom
    );
    // Round tick values: 1, 2, 2.5 or 5 times a power of ten, about four of them.
    let raw = (hi - lo) / 4.0;
    let mag = 10f64.powf(raw.log10().floor());
    let ystep = [1.0, 2.0, 2.5, 5.0, 10.0]
        .into_iter()
        .map(|m| m * mag)
        .find(|s| *s >= raw)
        .unwrap_or(10.0 * mag);
    let mut v = (lo / ystep).ceil() * ystep;
    while v <= hi + ystep * 1e-9 {
        let _ = write!(
            svg,
            "<line x1='{left}' x2='{:.1}' y1='{:.1}' y2='{:.1}' stroke='#e3e5e9'/><text x='{:.1}' y='{:.1}' text-anchor='end' fill='#555'>{}</text>",
            w - 8.0,
            y(v),
            y(v),
            left - 6.0,
            y(v) + 4.0,
            fmt_si(v)
        );
        v += ystep;
    }
    let span = b - a;
    let step = [0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0]
        .into_iter()
        .find(|s| span / s <= 12.0)
        .unwrap_or(200.0);
    let mut t = ((a - hf.ignition_s) / step).ceil() * step;
    while t + hf.ignition_s <= b {
        let _ = write!(
            svg,
            "<text x='{:.1}' y='{:.1}' text-anchor='middle' fill='#555'>{}</text>",
            x(t + hf.ignition_s),
            h - 8.0,
            trim(t)
        );
        t += step;
    }
    let mut d = String::new();
    // At most about two points per pixel column.
    let every = (pts.len() / 2000).max(1);
    for (i, (t, v)) in pts.iter().step_by(every).enumerate() {
        let _ = write!(d, "{}{:.1},{:.1}", if i == 0 { "M" } else { "L" }, x(*t), y(*v));
    }
    let _ = write!(svg, "<path d='{d}' fill='none' stroke='{colour}' stroke-width='1.4'/>");
    let _ = write!(svg, "<text x='{left}' y='{}' fill='#333'>{unit}</text></svg>", top + 10.0);
    svg
}

fn trim(v: f64) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".into()
    } else {
        s.into()
    }
}

fn fmt_si(v: f64) -> String {
    let a = v.abs();
    if a >= 1e6 {
        format!("{}M", trim(v / 1e6))
    } else if a >= 1e3 {
        format!("{}k", trim(v / 1e3))
    } else {
        trim(v)
    }
}

/// The report page: figures, then plots. One file, no scripts or fonts from anywhere else.
pub fn html(title: &str, thrust: &Series, pressure: Option<&Series>, hf: &HotFire, o: &Options, notes: &[String]) -> String {
    let (s, _) = tared(thrust, o);
    let mut rows: Vec<(&str, String)> = vec![
        ("Total impulse", format!("{:.1} N·s ({} class)", hf.total_impulse_ns, hf.class)),
        ("Burn time", format!("{:.3} s", hf.burn_time_s)),
        (
            "Peak thrust",
            format!("{:.1} N at {:.3} s after ignition", hf.peak_thrust_n, hf.peak_thrust_at_s - hf.ignition_s),
        ),
        ("Average thrust", format!("{:.1} N", hf.average_thrust_n)),
    ];
    if let (Some(pk), Some(av)) = (hf.peak_pressure_pa, hf.average_pressure_pa) {
        rows.push(("Peak pressure", format!("{:.0} Pa ({:.2} bar, {:.1} psi)", pk, pk / 1e5, pk / 6_894.757)));
        rows.push(("Average pressure", format!("{:.0} Pa ({:.2} bar)", av, av / 1e5)));
    }
    if let Some(isp) = hf.isp_s {
        rows.push((
            "Specific impulse",
            format!("{isp:.1} s, from {:.4} kg of propellant", o.propellant_kg.unwrap_or(0.0)),
        ));
    }
    rows.push((
        "Thrust channel",
        format!("{} ({}), zero taken off: {:.3} N", thrust.name, thrust.unit, hf.tare_n),
    ));
    if let Some(p) = pressure {
        rows.push(("Pressure channel", format!("{} ({}), as recorded: gauge stays gauge", p.name, p.unit)));
    }
    rows.push((
        "Burn defined as",
        format!(
            "thrust at or above {:.0}% of peak; {} samples, about {:.0} Hz",
            hf.threshold * 100.0,
            hf.samples_in_burn,
            if hf.sample_period_s > 0.0 { 1.0 / hf.sample_period_s } else { 0.0 }
        ),
    ));
    let mut page = format!(
        "<!doctype html><html lang='en'><head><meta charset='utf-8'><title>{t}</title><style>{style}</style></head><body><h1>{t}</h1>",
        t = esc(title),
        style = crate::report::STYLE
    );
    page.push_str("<table>");
    for (k, v) in rows {
        let _ = write!(page, "<tr><th>{}</th><td>{}</td></tr>", esc(k), esc(&v));
    }
    page.push_str("</table>");
    let _ = write!(page, "<h2>Thrust</h2><div class='plot'>{}</div>", plot(&s, "N", hf, "#c0392b"));
    if let Some(p) = pressure {
        let _ = write!(page, "<h2>Pressure</h2><div class='plot'>{}</div>", plot(p, "Pa", hf, "#1f5fa8"));
    }
    page.push_str("<p class='dim'>Time is seconds from ignition. The shaded band is the burn.</p>");
    if !notes.is_empty() {
        page.push_str("<h2>Notes</h2><ul>");
        for n in notes {
            let _ = write!(page, "<li>{}</li>", esc(n));
        }
        page.push_str("</ul>");
    }
    page.push_str("</body></html>\n");
    page
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A burn: zero, a 0.1 s ramp to 1000 N, 2 s flat, a 0.1 s ramp down, zero. On a load cell
    /// that reads 5 N with nothing on it, sampled at 1 kHz.
    fn trapezoid() -> Series {
        let mut s = Series {
            name: "prop.thrust".into(),
            unit: "N".into(),
            ..Default::default()
        };
        for i in 0..=5000 {
            let t = i as f64 * 1e-3;
            let f = match t {
                t if t < 1.0 => 0.0,
                t if t < 1.1 => (t - 1.0) / 0.1 * 1000.0,
                t if t < 3.1 => 1000.0,
                t if t < 3.2 => (3.2 - t) / 0.1 * 1000.0,
                _ => 0.0,
            };
            s.t.push(t);
            s.v.push(f + 5.0);
        }
        s
    }

    #[test]
    fn a_trapezoid_burn_gives_the_hand_worked_numbers() {
        let th = trapezoid();
        let mut p = th.clone();
        p.name = "prop.chamber_p".into();
        p.v.iter_mut().for_each(|v| *v = (*v - 5.0) * 2000.0);
        let hf = analyze(&th, Some(&p), &Options::default()).unwrap();
        assert!((hf.tare_n - 5.0).abs() < 1e-9);
        // 5% of 1000 N is reached 5 ms into each ramp.
        assert!((hf.ignition_s - 1.005).abs() < 1.5e-3, "{}", hf.ignition_s);
        assert!((hf.burnout_s - 3.195).abs() < 1.5e-3, "{}", hf.burnout_s);
        assert!((hf.burn_time_s - 2.19).abs() < 3e-3);
        // 2 s at 1000 N, two ramps of 0.1 s at half, less the two 5 ms tips below the threshold.
        let expected = 2000.0 + 2.0 * 50.0 - 2.0 * 0.5 * 0.005 * 50.0;
        assert!((hf.total_impulse_ns - expected).abs() < 1.0, "{}", hf.total_impulse_ns);
        assert_eq!(hf.class, "K");
        assert!((hf.peak_thrust_n - 1000.0).abs() < 1e-9);
        assert!((hf.peak_pressure_pa.unwrap() - 2e6).abs() < 1.0);
        assert!((hf.average_thrust_n - hf.total_impulse_ns / hf.burn_time_s).abs() < 1e-9);
    }

    #[test]
    fn the_csv_has_irecs_columns_time_zero_at_ignition() {
        let th = trapezoid();
        let o = Options::default();
        let hf = analyze(&th, None, &o).unwrap();
        let c = csv(&th, None, &hf, &o);
        let mut lines = c.lines();
        assert_eq!(lines.next(), Some("Time (sec),Pressure (Pa),Thrust (N)"));
        let rows: Vec<Vec<&str>> = lines.map(|l| l.split(',').collect()).collect();
        let first: f64 = rows[0][0].parse().unwrap();
        let last: f64 = rows.last().unwrap()[0].parse().unwrap();
        assert!((first + 1.0).abs() < 2e-3 && (last - (hf.burn_time_s + 1.0)).abs() < 2e-3);
        assert!(rows.iter().all(|r| r.len() == 3 && r[1].is_empty()));
        assert!(rows.iter().any(|r| r[0] == "0.000000"));
    }

    #[test]
    fn units_convert_and_classes_double() {
        assert_eq!(newtons_per("lbf").map(|k| (k * 100.0).round()), Some(445.0));
        assert_eq!(pascals_per("psi").map(|k| k.round()), Some(6895.0));
        assert_eq!(pascals_per("bar"), Some(1e5));
        assert_eq!(pascals_per("furlong"), None);
        assert_eq!(motor_class(2.5), "A");
        assert_eq!(motor_class(2.6), "B");
        assert_eq!(motor_class(640.0), "I");
        assert_eq!(motor_class(640.1), "J");
        assert_eq!(motor_class(40_960.0), "O");
        assert_eq!(motor_class(1.0), "1/2A");
    }

    #[test]
    fn the_eng_file_ends_at_zero_and_keeps_the_impulse() {
        let th = trapezoid();
        let o = Options::default();
        let hf = analyze(&th, None, &o).unwrap();
        let e = eng(
            &th,
            &hf,
            &o,
            &EngDetails {
                name: "Test motor".into(),
                diameter_mm: 54.0,
                length_mm: 400.0,
                propellant_kg: 1.1,
                total_kg: 1.9,
            },
        );
        let lines: Vec<&str> = e.lines().collect();
        assert!(lines[0].starts_with(';'));
        assert_eq!(lines[1], "Test_motor 54 400 0 1.1000 1.9000 Downrange");
        let pts: Vec<(f64, f64)> = lines[2..]
            .iter()
            .map(|l| {
                let mut w = l.split_whitespace().map(|x| x.parse::<f64>().unwrap());
                (w.next().unwrap(), w.next().unwrap())
            })
            .collect();
        assert!(pts.len() <= 64);
        assert_eq!(pts.last().unwrap().1, 0.0);
        let mut imp = 0.0;
        for w in pts.windows(2) {
            imp += 0.5 * (w[0].1 + w[1].1) * (w[1].0 - w[0].0);
        }
        assert!((imp - hf.total_impulse_ns).abs() / hf.total_impulse_ns < 0.05, "{imp}");
    }

    #[test]
    fn no_firing_is_said_plainly() {
        let mut th = trapezoid();
        th.v.iter_mut().for_each(|v| *v = 5.0);
        assert!(analyze(&th, None, &Options::default()).unwrap_err().contains("no firing"));
    }

    #[test]
    fn the_page_is_one_file_with_both_plots() {
        let th = trapezoid();
        let o = Options {
            propellant_kg: Some(1.0),
            ..Default::default()
        };
        let hf = analyze(&th, Some(&th), &o).unwrap();
        let page = html("Hot fire 1", &th, Some(&th), &hf, &o, &[]);
        assert_eq!(page.matches("<svg").count(), 2);
        assert!(page.contains("K class") && page.contains("Specific impulse"));
        assert!(!page.contains("<script") && !page.contains("<link") && !page.contains("src="));
    }

    #[test]
    fn the_stand_simulator_firing_is_found_end_to_end() {
        let mission = std::sync::Arc::new(downrange_core::schema::Mission::from_toml(downrange_gen::stand::DEMO_STAND_MISSION_TOML).unwrap());
        let mut sim = downrange_gen::stand::TestStand::new(3);
        let mut framer = downrange_gen::Framer::new(Default::default(), 3);
        let mut frames: Vec<(Vec<u8>, u64)> = Vec::new();
        loop {
            let p = sim.next_packet();
            if p.t_us > 58_000_000 {
                break;
            }
            framer.push(&p, |b| frames.push((b.to_vec(), p.t_us * 1000)));
        }
        let d = crate::report::gather_frames(mission, frames.iter().map(|(b, t)| (b.as_slice(), *t)), Default::default()).unwrap();
        let f = from_data(&d, None, None, &Options::default()).unwrap();
        assert_eq!(f.thrust.name, "prop.thrust");
        assert_eq!(f.pressure.as_ref().unwrap().name, "prop.chamber_p");
        assert_eq!(f.pressure.as_ref().unwrap().unit, "kPa");
        // The simulator fires at 25 s into its cycle.
        assert!(f.fire.ignition_s > 20.0 && f.fire.ignition_s < 30.0, "{}", f.fire.ignition_s);
        assert!(f.fire.burn_time_s > 1.0 && f.fire.total_impulse_ns > 0.0);
        // Chamber pressure arrives in kPa and leaves in Pa.
        assert!(f.fire.peak_pressure_pa.unwrap() > 1e5);
        assert!(f.notes.is_empty(), "{:?}", f.notes);
    }
}
