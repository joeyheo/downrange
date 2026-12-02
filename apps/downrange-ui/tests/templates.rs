//! The built-in templates load with the workstation's own parsers, name only channels their
//! mission has, and their first page packs into its grid with no gaps left by mistake.

use downrange_core::ipc::{Health, Hello, PROTOCOL};
use downrange_core::schema::Mission;
use downrange_setup::workspace::TEMPLATES;
use downrange_ui::layout::Layout;

#[test]
fn every_template_layout_loads_and_names_only_real_channels() {
    for t in TEMPLATES {
        let file = |name: &str| t.files.iter().find(|f| f.0 == name).map(|f| f.1);
        let mut mission = Mission::from_toml(file("mission.toml").unwrap()).unwrap();
        if let Some(system) = file("system.toml") {
            mission = mission.with_system(system).unwrap_or_else(|e| panic!("{}: {e}", t.id));
        }
        let layout = Layout::from_toml(file("layout.toml").unwrap()).unwrap_or_else(|e| panic!("{}: {e}", t.id));
        let hello = Hello {
            protocol: PROTOCOL,
            mission: mission.name.clone(),
            channels: mission.channels.clone(),
            health_fields: Health::FIELDS.iter().map(|s| s.to_string()).collect(),
            source: "live".into(),
            estimated: Vec::new(),
            analysis: None,
            daemon_version: String::new(),
        };
        assert_eq!(layout.missing(&hello), Vec::<String>::new(), "{}", t.id);
        // Three pages, except where a competition's rules forbid tabs: then everything is on one.
        // The race cars have a fourth for laps, and the rocket one for recovery. Formula SAE
        // also has an overview.
        let pages = if !layout.ui.tabs {
            1
        } else if t.id == "fsae" {
            5
        } else if ["fsae-ev", "baja", "rocket"].contains(&t.id) {
            4
        } else {
            3
        };
        assert_eq!(layout.pages.len(), pages, "{}", t.id);
        let first = &layout.pages[0];
        assert!(first.widgets.len() >= 9, "{}: the first page is the whole picture", t.id);
        let (cells, rows) = first.place();
        assert_eq!(cells.len(), first.widgets.len());
        // Three stacks of sixteen half-height rows. If the packer left a hole anywhere, the
        // page would come out taller, so this checks there are none.
        assert_eq!(rows, 16, "{}: first page is {rows} rows tall", t.id);
        let used: usize = cells.iter().map(|c| c.cols * c.rows).sum();
        assert_eq!(used, 12 * 16, "{}: every cell of the page is covered", t.id);
        // The status table, not a row of big lamps, carries the secondary values.
        assert!(first.widgets.iter().any(|w| w.kind == downrange_ui::layout::Kind::Table), "{}", t.id);
    }
}

/// Space the page gets in a window of this size: the top bar, clocks and tabs take about 120
/// points, the playback bar 34 and the procedure line 28 (measured on 1280 x 720 screenshots).
fn page_area(w: f32, h: f32, procedure: bool) -> (f32, f32) {
    (w - 16.0, h - 120.0 - 34.0 - if procedure { 28.0 } else { 0.0 })
}

#[test]
fn templates_fit_a_laptop_whole_and_keep_their_readings_on_a_small_screen() {
    for t in TEMPLATES {
        let file = |name: &str| t.files.iter().find(|f| f.0 == name).map(|f| f.1);
        let l = Layout::from_toml(file("layout.toml").unwrap()).unwrap();
        let fit = |p: &downrange_ui::layout::Page, w: f32, h: f32| {
            let (w, h) = page_area(w, h, !l.procedure.is_empty());
            p.fit(w, h, l.ui.gap, l.ui.min_column_width, l.ui.text_scale)
        };
        for p in &l.pages {
            let f = fit(p, 1440.0, 900.0);
            assert_eq!(f.hidden(), Vec::<usize>::new(), "{} {}: left out at 1440 x 900", t.id, p.name);
            let f = fit(p, 1024.0, 640.0);
            for k in f.hidden() {
                assert!(p.widgets[k].keep() > 1, "{} {}: widget {} left out at 1024 x 640", t.id, p.name, k + 1);
            }
        }
    }
}
