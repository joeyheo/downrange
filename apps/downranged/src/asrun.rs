//! The as-run record as a page: the procedure as it was run, step by step, and every event in
//! order. `downranged as-run <file.jsonl> --out as-run.html`, and the As-run section of
//! `downranged report --as-run <file.jsonl>`.

use std::fmt::Write as _;

use downrange_core::asrun::Event;

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Where each step ended up: the last tick, untick or self-tick that touched it.
pub struct StepEnd<'a> {
    pub step: usize,
    pub text: &'a str,
    pub last: &'a Event,
    /// How many times it was ticked and unticked, all told.
    pub changes: usize,
}

/// The steps the record mentions, in step order, with where each ended up. A reset clears the
/// slate: only events after the last reset count.
pub fn steps(events: &[Event]) -> Vec<StepEnd<'_>> {
    let from = events.iter().rposition(|e| e.kind == "reset").map_or(0, |i| i + 1);
    let mut out: Vec<StepEnd> = Vec::new();
    for e in &events[from..] {
        let Some(n) = e.step else { continue };
        if !matches!(e.kind.as_str(), "tick" | "untick" | "auto") {
            continue;
        }
        match out.iter_mut().find(|s| s.step == n) {
            Some(s) => {
                s.last = e;
                s.text = &e.text;
                s.changes += 1;
            }
            None => out.push(StepEnd {
                step: n,
                text: &e.text,
                last: e,
                changes: 1,
            }),
        }
    }
    out.sort_by_key(|s| s.step);
    out
}

/// The As-run section: who ran it, the steps where they ended up, then the whole log.
pub fn section(events: &[Event]) -> String {
    let mut h = String::new();
    let start = events.iter().find(|e| e.kind == "start");
    let ops: Vec<&str> = {
        let mut v: Vec<&str> = events.iter().map(|e| e.by.as_str()).filter(|b| !b.is_empty()).collect();
        v.dedup();
        let mut seen = Vec::new();
        for b in v {
            if !seen.contains(&b) {
                seen.push(b);
            }
        }
        seen
    };
    let _ = write!(
        h,
        "<p>{}{}. Started {}, last entry {}.</p>",
        start.map_or(String::new(), |s| format!("Mission <code>{}</code>, ", esc(&s.text))),
        if ops.is_empty() {
            "no operator name given".to_string()
        } else {
            format!("operator {}", esc(&ops.join(", ")))
        },
        esc(&events.first().map_or(String::new(), |e| e.utc.clone())),
        esc(&events.last().map_or(String::new(), |e| e.utc.clone())),
    );
    let resets = events.iter().filter(|e| e.kind == "reset").count();
    if resets > 0 {
        let _ = write!(
            h,
            "<p class=\"dim\">Reset {resets} time(s). The steps below are from after the last reset; the log has everything.</p>"
        );
    }
    h.push_str("<h3>Steps</h3><table><tr><th>#</th><th>Step</th><th>Ended</th><th>Mission time</th><th>UTC</th><th>By</th><th>Value then</th></tr>");
    let ended = steps(events);
    // Steps the procedure had that nobody ticked, from the list in the start line.
    if let Some(all) = start.map(|s| &s.steps).filter(|v| !v.is_empty()) {
        for (i, text) in all.iter().enumerate() {
            if !ended.iter().any(|s| s.step == i + 1) {
                let _ = write!(
                    h,
                    "<tr><td class=\"n\">{}</td><td>{}</td><td class=\"alarm\">not done</td><td></td><td></td><td></td><td></td></tr>",
                    i + 1,
                    esc(text)
                );
            }
        }
    }
    for s in ended {
        let (word, class) = match s.last.kind.as_str() {
            "tick" => ("done", "ok"),
            "auto" => ("ticked itself", "ok"),
            _ => ("unticked", "warn"),
        };
        let note = if s.changes > 1 {
            format!(" <span class=\"dim\">({} changes)</span>", s.changes)
        } else {
            String::new()
        };
        let _ = write!(
            h,
            "<tr><td class=\"n\">{}</td><td>{}</td><td class=\"{class}\">{word}{note}</td><td>{}</td><td>{}</td><td>{}</td><td><code>{}</code></td></tr>",
            s.step,
            esc(s.text),
            esc(&s.last.met),
            esc(&s.last.utc),
            esc(&s.last.by),
            esc(&s.last.value)
        );
    }
    h.push_str("</table><h3>Log</h3><table><tr><th>UTC</th><th>Mission time</th><th>What</th><th>By</th><th>Detail</th></tr>");
    for e in events {
        let what = match e.kind.as_str() {
            "start" => "record started".to_string(),
            "tick" => format!("ticked step {}", e.step.unwrap_or(0)),
            "untick" => format!("unticked step {}", e.step.unwrap_or(0)),
            "auto" => format!("step {} ticked itself", e.step.unwrap_or(0)),
            "reset" => "reset".into(),
            "note" => "note".into(),
            "limits" => "limits changed".into(),
            other => other.to_string(),
        };
        let detail = [e.text.as_str(), e.value.as_str()]
            .iter()
            .filter(|x| !x.is_empty())
            .map(|x| esc(x))
            .collect::<Vec<_>>()
            .join(" &middot; ");
        let _ = write!(
            h,
            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            esc(&e.utc),
            esc(&e.met),
            esc(&what),
            esc(&e.by),
            detail
        );
    }
    h.push_str("</table>");
    h
}

/// A whole page, for `downranged as-run`.
pub fn page(title: &str, events: &[Event]) -> String {
    format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><title>{t}</title><style>{style}</style></head><body><h1>{t}</h1>{body}</body></html>\n",
        t = esc(title),
        style = crate::report::STYLE,
        body = section(events)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(kind: &str, step: Option<usize>, text: &str, by: &str) -> Event {
        Event {
            utc: "2026-11-29T21:40:12Z".into(),
            kind: kind.into(),
            step,
            text: text.into(),
            by: by.into(),
            ..Default::default()
        }
    }

    #[test]
    fn the_last_change_to_each_step_after_the_last_reset_wins() {
        let log = vec![
            ev("start", None, "stand", "Joey"),
            ev("tick", Some(1), "Arm", "Joey"),
            ev("reset", None, "every step unticked", "Joey"),
            ev("tick", Some(2), "Pressurise", "Joey"),
            ev("tick", Some(1), "Arm", "Ana"),
            ev("untick", Some(2), "Pressurise", "Ana"),
            ev("tick", Some(2), "Pressurise", "Ana"),
            ev("auto", Some(3), "Fire", ""),
            ev("note", None, "<hold> for wind", "Ana"),
        ];
        let s = steps(&log);
        assert_eq!(
            s.iter().map(|x| (x.step, x.last.kind.as_str(), x.changes)).collect::<Vec<_>>(),
            [(1, "tick", 1), (2, "tick", 3), (3, "auto", 1)]
        );
        let mut log = log;
        log[0].steps = vec!["Arm".into(), "Pressurise".into(), "Fire".into(), "Safe".into()];
        let html = section(&log);
        assert!(
            html.contains("<td class=\"n\">4</td><td>Safe</td><td class=\"alarm\">not done</td>"),
            "{html}"
        );
        assert!(html.contains("operator Joey, Ana"), "{html}");
        assert!(html.contains("Reset 1 time(s)"));
        assert!(html.contains("&lt;hold&gt; for wind"), "notes are escaped");
        assert!(html.contains("(3 changes)"));
    }
}
