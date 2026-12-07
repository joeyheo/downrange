//! Data and view-model side of the workstation. No drawing code here, so it can be tested without a display.
pub mod alarmbook;
pub mod asrun;
pub mod files;
pub mod geo;
pub mod i18n;
pub mod impact;
// The daemon in a browser tab, and what feeds it there. Built for the browser, and for tests.
#[cfg(any(target_arch = "wasm32", test))]
pub mod intab;
pub mod laps;
pub mod layout;
pub mod link;
pub mod linkwatch;
pub mod mesh;
pub mod ops;
pub mod orbit;
pub mod sysedit;
pub mod vehicle;
pub mod view;
