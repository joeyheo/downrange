//! Write a proposal out as a mission file.

use crate::infer::{Column, Limit, Proposal, Source};

/// A TOML basic string.
pub fn q(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A float that TOML reads back as a float.
pub fn num(v: f64) -> String {
    let s = format!("{v}");
    if s.contains(['.', 'e', 'E']) || !v.is_finite() {
        s
    } else {
        format!("{s}.0")
    }
}

fn limit_inline(l: &Limit) -> String {
    let mut parts = Vec::new();
    for (k, v) in [
        ("alarm_low", l.alarm_low),
        ("warn_low", l.warn_low),
        ("warn_high", l.warn_high),
        ("alarm_high", l.alarm_high),
    ] {
        if let Some(v) = v {
            parts.push(format!("{k} = {}", num(v)));
        }
    }
    if let Some(n) = l.persist.filter(|n| *n > 1) {
        parts.push(format!("persist = {n}"));
    }
    if let Some(h) = l.hysteresis.filter(|h| *h > 0.0) {
        parts.push(format!("hysteresis = {}", num(h)));
    }
    format!("{{ {} }}", parts.join(", "))
}

fn field(c: &Column, out: &mut String) {
    out.push_str("  [[packet.field]]\n");
    if c.header != c.name {
        out.push_str(&format!("  # from {}: {}\n", q(&c.header), c.reason.replace('\n', " ")));
    }
    out.push_str(&format!("  name = {}\n  type = {}\n", q(&c.name), q(&c.ty)));
    if !c.unit.is_empty() {
        out.push_str(&format!("  unit = {}\n", q(&c.unit)));
    }
    if c.scale != 1.0 {
        out.push_str(&format!("  scale = {}\n", num(c.scale)));
    }
    if c.offset != 0.0 {
        out.push_str(&format!("  offset = {}\n", num(c.offset)));
    }
    if !c.states.is_empty() {
        let s: Vec<String> = c.states.iter().map(|(k, v)| format!("{} = {}", q(&k.to_string()), q(v))).collect();
        out.push_str(&format!("  states = {{ {} }}\n", s.join(", ")));
    }
    match (&c.limit, &c.suggested_limit) {
        (Some(l), _) if !l.is_empty() => out.push_str(&format!("  limit = {}\n", limit_inline(l))),
        (_, Some(s)) => out.push_str(&format!(
            "  # Not active. The range in the imported file, widened. Set real limits yourself:\n  # limit = {}\n",
            limit_inline(s)
        )),
        _ => {}
    }
}

/// The mission file for a proposal. Loads with `downrange_core::schema::Mission::from_toml`.
pub fn mission_toml(p: &Proposal, source_file: &str) -> String {
    let mut out = String::new();
    out.push_str(&format!("# Mission file proposed by `downrange import` from {}.\n", q(source_file)));
    out.push_str("# Every name, unit and type here is a guess from that one file. Read it through once.\n");
    if p.source == Source::Definition {
        out.push_str("# Fields are packed in this order, little-endian, with no gaps. Your sender must match.\n");
    } else {
        out.push_str("# The packet layout below is Downrange's own. Send text lines with `downrange-feed` and it packs them.\n");
    }
    out.push_str("\ndownrange_schema = 2\n\n[mission]\n");
    out.push_str(&format!(
        "name = {}\n\n[link]\nudp = \"127.0.0.1:48620\"\n\n[server]\ntcp = \"127.0.0.1:48621\"\n",
        q(&p.name)
    ));
    for (i, packet) in p.packets().iter().enumerate() {
        out.push_str(&format!(
            "\n[[packet]]\nid = {}\nname = {}\nrate_hz = {}\n",
            i + 1,
            q(packet),
            num(p.rate_hz)
        ));
        for c in p.used().filter(|c| &c.packet == packet) {
            field(c, &mut out);
        }
    }
    let skipped: Vec<&Column> = p.columns.iter().filter(|c| !c.used).collect();
    if !skipped.is_empty() {
        out.push_str("\n# Left out:\n");
        for c in skipped {
            out.push_str(&format!("#   {}: {}\n", q(&c.header), c.reason));
        }
    }
    out
}

#[cfg(test)]
mod limit_tests {
    use super::*;

    #[test]
    fn persist_and_hysteresis_are_written_only_when_set() {
        let plain = Limit {
            warn_high: Some(740.0),
            ..Default::default()
        };
        assert_eq!(limit_inline(&plain), "{ warn_high = 740.0 }");
        let held = Limit {
            warn_high: Some(740.0),
            alarm_high: Some(800.0),
            persist: Some(5),
            hysteresis: Some(15.0),
            ..Default::default()
        };
        let text = limit_inline(&held);
        assert_eq!(text, "{ warn_high = 740.0, alarm_high = 800.0, persist = 5, hysteresis = 15.0 }");
        // And the mission parser reads them back.
        #[derive(serde::Deserialize)]
        struct W {
            v: downrange_core::limits::LimitSpec,
        }
        let spec = toml::from_str::<W>(&format!("v = {text}")).unwrap().v;
        assert_eq!((spec.persist, spec.hysteresis), (5, 15.0));
    }
}
