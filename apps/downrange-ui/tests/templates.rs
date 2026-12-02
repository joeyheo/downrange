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
        // The race cars have a fourth for laps, and the rocket one for recovery.
        let pages = if !layout.ui.tabs {
            1
        } else if ["fsae", "fsae-ev", "baja", "rocket"].contains(&t.id) {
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
