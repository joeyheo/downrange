//! Downrange's setup flow and a replay engine, built to run inside a browser tab.
//!
//! The hosted page has no server behind it. The file a visitor chooses is read by this code in
//! their own tab and goes nowhere else. One entry point takes an operation name and JSON and
//! returns JSON, shaped like the daemon's browser API so the same page script drives both.
//!
//! What runs here is the real thing for these parts: the CSV reader and proposer, the page
//! templates, the frame packer, the mission decoder and the limit checker. What does not run
//! here yet: derived channels, analysis modules, model-based checks, recording files and any
//! live input. The page says so.

use std::fmt::Write as _;

use downrange_core::limits::AlarmBook;
use downrange_core::schema::Mission;
use downrange_core::wire;
use downrange_setup::csv::Table;
use downrange_setup::infer::{Proposal, Source};
use downrange_setup::{project, template};

/// Largest file the page accepts. Everything is held in the tab's memory.
pub const MAX_CSV_BYTES: usize = 64 << 20;
/// Most samples of one channel returned by one call. More than this is thinned for display.
const MAX_PER_CALL: usize = 20_000;

struct Run {
    mission: Mission,
    layout: serde_json::Value,
    files: serde_json::Value,
    /// Microseconds since the first row, and the frame.
    frames: Vec<(u64, Vec<u8>)>,
    next: usize,
    clock_us: u64,
    alarms: AlarmBook,
    alarm_seq: u64,
    samples: u64,
    decode_errors: u64,
    t_vehicle_us: i64,
}

#[derive(Default)]
pub struct Engine {
    pending: Option<(String, Table)>,
    run: Option<Run>,
    generation: u64,
}

fn push_num(out: &mut String, v: f64) {
    if v.is_finite() {
        let _ = write!(out, "{v}");
    } else {
        out.push_str("null");
    }
}

impl Run {
    fn end_us(&self) -> u64 {
        self.frames.last().map_or(0, |f| f.0)
    }

    fn rewind(&mut self) {
        self.next = 0;
        self.clock_us = 0;
        self.alarms = AlarmBook::new(self.mission.limits.clone());
        self.alarm_seq = 0;
        self.samples = 0;
        self.decode_errors = 0;
        self.t_vehicle_us = 0;
    }

    /// Decode every frame up to `to_us` and return what a page needs to draw it, in the same
    /// shape as one message of the daemon's stream.
    fn advance(&mut self, to_us: u64) -> String {
        self.clock_us = to_us.min(self.end_us());
        let n = self.mission.channels.len();
        let mut ts: Vec<Vec<i64>> = vec![Vec::new(); n];
        let mut vs: Vec<Vec<f64>> = vec![Vec::new(); n];
        while self.next < self.frames.len() && self.frames[self.next].0 <= self.clock_us {
            let frame = &self.frames[self.next].1;
            self.next += 1;
            let Ok((header, payload)) = wire::parse(frame) else {
                self.decode_errors += 1;
                continue;
            };
            let t = header.t_vehicle_us as i64;
            self.t_vehicle_us = t;
            let (alarms, samples) = (&mut self.alarms, &mut self.samples);
            let ok = self.mission.decode(&header, payload, |ch, v| {
                let i = ch.0 as usize;
                ts[i].push(t);
                vs[i].push(v);
                alarms.update(ch.0, t, v);
                *samples += 1;
            });
            if ok.is_err() {
                self.decode_errors += 1;
            }
        }
        let mut out = String::from("{\"s\":[");
        let mut any = false;
        for i in 0..n {
            if ts[i].is_empty() {
                continue;
            }
            if any {
                out.push(',');
            }
            any = true;
            let len = ts[i].len();
            let stride = len.div_ceil(MAX_PER_CALL).max(1);
            let _ = write!(out, "[{i},[");
            let mut values = String::new();
            let mut first = true;
            for k in (0..len).filter(|k| k.is_multiple_of(stride) || *k == len - 1) {
                if !first {
                    out.push(',');
                    values.push(',');
                }
                first = false;
                let _ = write!(out, "{}", ts[i][k]);
                push_num(&mut values, vs[i][k]);
            }
            let _ = write!(out, "],[{values}]]");
        }
        out.push(']');
        if self.alarms.seq != self.alarm_seq {
            let changes: Vec<_> = self.alarms.since(self.alarm_seq).cloned().collect();
            self.alarm_seq = self.alarms.seq;
            let _ = write!(
                out,
                ",\"al\":{}",
                serde_json::json!({ "active": self.alarms.active(), "changes": changes })
            );
        }
        let (warn, alarm) = self.alarms.counts();
        let ended = self.next >= self.frames.len();
        let _ = write!(
            out,
            ",\"h\":{},\"clock_us\":{},\"end_us\":{}",
            serde_json::json!({
                "rx_frames": self.next, "samples": self.samples, "seq_lost": 0, "wire_errors": 0, "crc_errors": 0,
                "decode_errors": self.decode_errors, "dec_dropped": 0, "rec_dropped": 0, "rec_state": 0, "rec_frames": 0,
                "alarms_warn": warn, "alarms_alarm": alarm, "t_vehicle_us": self.t_vehicle_us, "rx_age_ms": 0,
            }),
            self.clock_us,
            self.end_us()
        );
        if ended {
            out.push_str(",\"ended\":true");
        }
        out.push('}');
        out
    }
}

#[derive(serde::Deserialize)]
struct Analyze {
    file: String,
    text: String,
}

#[derive(serde::Deserialize)]
struct Apply {
    proposal: Proposal,
    #[serde(default)]
    pages: Vec<String>,
}

#[derive(serde::Deserialize)]
struct Move {
    /// Advance the clock by this much.
    #[serde(default)]
    dt_us: u64,
    /// Or jump to this time since the first row.
    #[serde(default)]
    to_us: Option<u64>,
}

impl Engine {
    /// One operation. `input` and the result are JSON text.
    pub fn call(&mut self, op: &str, input: &str) -> Result<String, String> {
        let bad = |e: serde_json::Error| format!("bad request: {e}");
        match op {
            "session" => Ok(self.session().to_string()),
            "analyze" => {
                let a: Analyze = serde_json::from_str(input).map_err(bad)?;
                if a.text.len() > MAX_CSV_BYTES {
                    return Err(format!(
                        "the file is {} MB; this page takes up to {} MB. The desktop importer takes more.",
                        a.text.len() >> 20,
                        MAX_CSV_BYTES >> 20
                    ));
                }
                let stem = a.file.rsplit_once('.').map_or(a.file.as_str(), |x| x.0);
                let (table, proposal) = downrange_setup::logs::read(&a.text, stem)?;
                let out = serde_json::json!({
                    "file": a.file, "proposal": proposal, "templates": template::offers(&proposal),
                    "preview": table.rows.iter().take(5).collect::<Vec<_>>(), "headers": table.headers,
                });
                self.pending = Some((a.file, table));
                Ok(out.to_string())
            }
            "apply" => {
                let a: Apply = serde_json::from_str(input).map_err(bad)?;
                let Some((file, table)) = self.pending.as_ref() else {
                    return Err("No file is waiting. Choose the file again.".into());
                };
                if !project::fits(&a.proposal, table) {
                    return Err("the proposal does not match the file that was analysed".into());
                }
                let mut p = a.proposal;
                project::tidy(&mut p);
                let built = project::build(&p, &a.pages, file)?;
                let mission = Mission::from_toml(&built.mission_toml).map_err(|e| e.to_string())?;
                let mut frames = Vec::new();
                let mut rows = project::Rows::default();
                if p.source == Source::DataLog {
                    rows = project::frames(table, &p, &built.mission_toml, |rel_ns, _, bytes| {
                        frames.push((rel_ns / 1000, bytes.to_vec()))
                    })?;
                    // The page plays frames in time order. A file whose clock steps back is sorted.
                    frames.sort_by_key(|f| f.0);
                }
                let written = serde_json::json!({
                    "dir": p.name, "pages": built.pages, "frames": rows.frames, "recording": p.source == Source::DataLog,
                    "rows_without_time": rows.rows_without_time, "cells_unreadable": rows.cells_unreadable,
                    "feed_command": project::feed_command(table, &p, &format!("{}/mission.toml", p.name)),
                });
                let report = project::report(table, &p, &built, file, written.clone());
                let layout_toml = project::import_layout(&built, table, &p);
                let layout: toml::Value = toml::from_str(&layout_toml).map_err(|e| e.to_string())?;
                let alarms = AlarmBook::new(mission.limits.clone());
                self.run = Some(Run {
                    layout: serde_json::to_value(layout).map_err(|e| e.to_string())?,
                    files: serde_json::json!({
                        "mission.toml": built.mission_toml, "layout.toml": layout_toml,
                        "import-report.json": serde_json::to_string_pretty(&report).unwrap_or_default(),
                    }),
                    mission,
                    frames,
                    next: 0,
                    clock_us: 0,
                    alarms,
                    alarm_seq: 0,
                    samples: 0,
                    decode_errors: 0,
                    t_vehicle_us: 0,
                });
                self.generation += 1;
                Ok(serde_json::json!({ "written": written }).to_string())
            }
            "advance" => {
                let m: Move = serde_json::from_str(input).map_err(bad)?;
                let run = self.run.as_mut().ok_or("nothing is loaded")?;
                match m.to_us {
                    Some(t) => {
                        // A jump replays from the start, so limits end up in the state they
                        // would have had. The page throws away what it had drawn.
                        run.rewind();
                        Ok(run.advance(t))
                    }
                    None => {
                        let to = run.clock_us.saturating_add(m.dt_us);
                        Ok(run.advance(to))
                    }
                }
            }
            "files" => Ok(self.run.as_ref().ok_or("nothing is loaded")?.files.to_string()),
            other => Err(format!("unknown operation '{other}'")),
        }
    }

    fn session(&self) -> serde_json::Value {
        let session = self.run.as_ref().map(|r| {
            serde_json::json!({
                "mission": r.mission.name, "source": "replay", "channels": r.mission.channels, "layout": r.layout,
                "layout_note": "layout file made by the importer", "udp": "", "has_analysis": false, "end_us": r.end_us(),
            })
        });
        serde_json::json!({
            "version": downrange_core::version::APP, "generation": self.generation, "setup": true, "hosted": true,
            "projects": serde_json::Value::Null, "project": self.run.as_ref().map(|r| r.mission.name.clone()),
            "project_has_recording": self.run.as_ref().is_some_and(|r| !r.frames.is_empty()), "session": session,
        })
    }
}

// ---- The boundary with JavaScript: bytes in, bytes out. ----

thread_local! {
    static ENGINE: std::cell::RefCell<Engine> = std::cell::RefCell::new(Engine::default());
}

/// Room for the page to write `len` bytes into.
#[no_mangle]
pub extern "C" fn downrange_alloc(len: usize) -> *mut u8 {
    let mut buf = Vec::<u8>::with_capacity(len.max(1));
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

/// Give back memory from `downrange_alloc` or a result of `downrange_call`.
///
/// # Safety
/// `ptr` and `cap` must be exactly what `downrange_alloc(cap)` returned, or a `downrange_call` result
/// with `cap` = 5 + its length, and must not be used afterwards.
#[no_mangle]
pub unsafe extern "C" fn downrange_free(ptr: *mut u8, cap: usize) {
    if !ptr.is_null() {
        drop(Vec::from_raw_parts(ptr, 0, cap.max(1)));
    }
}

/// Run one operation. Returns a block: 4 bytes of length (little-endian), 1 byte that is 1 for
/// success and 0 for an error message, then that many bytes of UTF-8. Free it with
/// `downrange_free(ptr, 5 + length)`.
///
/// # Safety
/// Both pointer and length pairs must describe readable memory, as written by the page into
/// blocks from `downrange_alloc`.
#[no_mangle]
pub unsafe extern "C" fn downrange_call(op: *const u8, op_len: usize, input: *const u8, input_len: usize) -> *mut u8 {
    let op = String::from_utf8_lossy(std::slice::from_raw_parts(op, op_len)).into_owned();
    let input = String::from_utf8_lossy(std::slice::from_raw_parts(input, input_len)).into_owned();
    let result = ENGINE.with(|e| e.borrow_mut().call(&op, &input));
    let (ok, text) = match result {
        Ok(t) => (1u8, t),
        Err(t) => (0u8, t),
    };
    let mut out = Vec::with_capacity(5 + text.len());
    out.extend((text.len() as u32).to_le_bytes());
    out.push(ok);
    out.extend(text.as_bytes());
    debug_assert_eq!(out.len(), out.capacity());
    let ptr = out.as_mut_ptr();
    std::mem::forget(out);
    ptr
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(rows: usize) -> String {
        let mut text = String::from("time_ms,PT-OX [psi],tc1 (degC),valve,state\n");
        for i in 0..rows {
            text.push_str(&format!(
                "{},{},{},{},{}\n",
                i * 100,
                100 + i,
                20.5,
                i % 2,
                if i < rows / 2 { "IDLE" } else { "FIRE" }
            ));
        }
        text
    }

    fn call(e: &mut Engine, op: &str, input: serde_json::Value) -> serde_json::Value {
        serde_json::from_str(&e.call(op, &input.to_string()).unwrap_or_else(|m| panic!("{op}: {m}"))).unwrap()
    }

    #[test]
    fn import_then_play_pause_and_seek() {
        let mut e = Engine::default();
        assert!(call(&mut e, "session", serde_json::json!({}))["session"].is_null());
        assert!(e.call("advance", "{}").is_err());
        let mut a = call(&mut e, "analyze", serde_json::json!({ "file": "burn 3.csv", "text": log(100) }));
        assert_eq!(a["proposal"]["name"], "burn-3");
        // Switch one suggested limit on, as the page's tick box does.
        let cols = a["proposal"]["columns"].as_array_mut().unwrap();
        let pt = cols.iter_mut().find(|c| c["name"] == "pt_ox").unwrap();
        pt["limit"] = serde_json::json!({ "alarm_high": 150.0 });
        let w = call(&mut e, "apply", serde_json::json!({ "proposal": a["proposal"], "pages": [] }));
        assert_eq!(w["written"]["frames"], 100);
        let s = call(&mut e, "session", serde_json::json!({}));
        assert_eq!((s["hosted"].as_bool(), s["session"]["source"].as_str()), (Some(true), Some("replay")));
        assert_eq!(s["session"]["end_us"], 9_900_000);
        assert_eq!(s["session"]["channels"].as_array().unwrap().len(), 4);
        assert!(s["session"]["layout"]["page"].as_array().unwrap().len() >= 3);

        // One second of play: rows at 0, 100, ..., 1000 ms.
        let m = call(&mut e, "advance", serde_json::json!({ "dt_us": 1_000_000 }));
        assert_eq!(m["s"][0][0], 0);
        assert_eq!(m["s"][0][1].as_array().unwrap().len(), 11);
        assert_eq!(m["s"][0][2][10], 110.0);
        assert_eq!((m["h"]["rx_frames"].as_u64(), m["h"]["samples"].as_u64()), (Some(11), Some(44)));
        assert!(m.get("ended").is_none() && m.get("al").is_none());
        // Nothing new if the clock doesn't move.
        assert_eq!(call(&mut e, "advance", serde_json::json!({ "dt_us": 0 }))["s"], serde_json::json!([]));
        // Past row 50 the value crosses 150 and the limit the user ticked raises an alarm.
        let m = call(&mut e, "advance", serde_json::json!({ "dt_us": 5_000_000 }));
        assert_eq!(m["al"]["active"][0]["level"], 2);
        assert_eq!(m["h"]["alarms_alarm"], 1);
        // Jump back before the crossing: everything is replayed from the start and the alarm is gone.
        let m = call(&mut e, "advance", serde_json::json!({ "to_us": 2_000_000 }));
        assert_eq!(m["s"][0][1].as_array().unwrap().len(), 21);
        assert_eq!((m["h"]["alarms_alarm"].as_u64(), m["clock_us"].as_u64()), (Some(0), Some(2_000_000)));
        // Run off the end.
        let m = call(&mut e, "advance", serde_json::json!({ "dt_us": 60_000_000 }));
        assert_eq!(
            (m["ended"].as_bool(), m["clock_us"].as_u64(), m["h"]["rx_frames"].as_u64()),
            (Some(true), Some(9_900_000), Some(100))
        );
        // The project files are there to download, and the mission file loads.
        let files = call(&mut e, "files", serde_json::json!({}));
        let mission = Mission::from_toml(files["mission.toml"].as_str().unwrap()).unwrap();
        assert!(mission.limits[0].is_some());
        assert!(files["layout.toml"].as_str().unwrap().contains("[[page]]"));
        assert!(files["import-report.json"].as_str().unwrap().contains("\"proposal\""));
    }

    #[test]
    fn errors_come_back_as_messages() {
        let mut e = Engine::default();
        assert!(e.call("analyze", "not json").unwrap_err().contains("bad request"));
        assert!(e
            .call("analyze", &serde_json::json!({ "file": "x.csv", "text": "" }).to_string())
            .unwrap_err()
            .contains("no rows"));
        assert!(e.call("apply", r#"{"proposal":null}"#).is_err());
        assert!(e.call("launch", "{}").unwrap_err().contains("unknown operation"));
        // A definition table loads with no frames and ends at once.
        let text = "Name,Type,Units\npc,uint16,psi\ntemp,float,degC\n";
        let a: serde_json::Value = serde_json::from_str(
            &e.call("analyze", &serde_json::json!({ "file": "f.csv", "text": text }).to_string())
                .unwrap(),
        )
        .unwrap();
        e.call("apply", &serde_json::json!({ "proposal": a["proposal"] }).to_string()).unwrap();
        let m: serde_json::Value = serde_json::from_str(&e.call("advance", r#"{"dt_us":1000}"#).unwrap()).unwrap();
        assert_eq!(m["ended"], true);
    }

    #[test]
    fn the_byte_boundary_round_trips() {
        let op = b"session";
        let input = b"{}";
        unsafe {
            let block = downrange_call(op.as_ptr(), op.len(), input.as_ptr(), input.len());
            let len = u32::from_le_bytes([*block, *block.add(1), *block.add(2), *block.add(3)]) as usize;
            assert_eq!(*block.add(4), 1);
            let text = std::str::from_utf8(std::slice::from_raw_parts(block.add(5), len)).unwrap().to_string();
            assert!(text.contains("\"hosted\":true"));
            downrange_free(block, 5 + len);
            let p = downrange_alloc(16);
            downrange_free(p, 16);
        }
    }
}
