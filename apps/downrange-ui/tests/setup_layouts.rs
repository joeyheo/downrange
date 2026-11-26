//! Layout files written by the importer's page templates load with the workstation's own parser.

use downrange_setup::{csv, infer, template};
use downrange_ui::layout::Layout;

fn check(text: &str) {
    let p = infer::propose(&csv::parse(text).unwrap(), "t");
    let ids: Vec<&str> = template::offers(&p).iter().filter(|o| o.offered).map(|o| o.id).collect();
    assert!(!ids.is_empty());
    let toml = template::layout_toml(&p, &ids);
    let layout = Layout::from_toml(&toml).unwrap_or_else(|e| panic!("{e}\n{toml}"));
    assert_eq!(layout.pages.len(), ids.len());
    // All 12 columns stay on a 1600-pixel window, as with the built-in templates. With the
    // default minimum column width a window that size dropped to 9 columns and left gaps.
    assert!(layout.ui.min_column_width * 12.0 <= 1600.0, "{}", layout.ui.min_column_width);
    for page in &layout.pages {
        assert!(!page.widgets.is_empty(), "{}", page.name);
        // Every page packs into its grid.
        let (cells, rows) = page.place();
        assert_eq!(cells.len(), page.widgets.len());
        assert!(rows > 0);
    }
}

#[test]
fn every_template_writes_a_layout_the_workstation_loads() {
    // Propulsion: fluids, power, a limit so the alarms page has a table.
    let mut text = String::from("t_s,pt_ox_psi,pt_fuel_psi,tc_degC,flow [L/min],level_%,valve_ox,vbat_V,ibus_A,soc [%],state\n");
    for i in 0..80 {
        text.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{},{}\n",
            i as f64 * 0.1,
            400 + i,
            380 + i,
            20 + i,
            1.5,
            80 - i / 2,
            i % 2,
            12.1,
            2.5,
            90,
            if i < 40 { "IDLE" } else { "RUN" }
        ));
    }
    check(&text);
    // Flight: map, trajectory, attitude.
    check("time,alt_m,lat,lon,qw,qx,qy,qz,accel_z_g,vel_m/s,gyro_x [deg/s],roll_deg\n0.0,1,42.1,-71.2,1,0,0,0,1,3,0.1,2\n0.1,2,42.1,-71.2,1,0,0,0,1,3,0.1,2\n");
    // Many channels: tables and plots split into several widgets.
    let header: Vec<String> = std::iter::once("t".to_string()).chain((0..60).map(|i| format!("sensor{i}_V"))).collect();
    check(&format!("{}\n0.0{}\n0.1{}\n", header.join(","), ",1.5".repeat(60), ",1.6".repeat(60)));
}
