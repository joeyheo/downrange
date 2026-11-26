//! Downrange rocket module, first increment.
//!
//! Scope, stated plainly: this is a vertical-only (1-D) model. It assumes the
//! accelerometer axis stays aligned with the local vertical. That is good
//! enough to validate the Measured -> Estimated -> Predicted -> Monitored
//! chain with known ground truth. It is not a flight-ready navigator.
//!
//! Nothing here depends on the telemetry runtime. Every function is
//! deterministic given its inputs and seed.

pub mod analyzer;
pub mod atmo;
pub mod kf;
pub mod monitor;
pub mod phase;
pub mod pipeline;
pub mod predict;
pub mod rng;
pub mod sim;
