//! Records produced by analysis modules. Vehicle-agnostic: core knows the shape
//! of an estimate series, a prediction and a monitor event, not what they mean.
//!
//! These types are deliberately separate from measured samples. A measured value
//! lives in the channel store. Nothing in this file can be written there.

use serde::{Deserialize, Serialize};

/// What an estimated series is, relative to the quantity it describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeriesRole {
    /// The estimate itself.
    Estimate,
    /// Its 1-sigma uncertainty.
    Sigma,
    /// A residual between a measurement and the estimate, in sigmas.
    Residual,
    /// A detector's decision statistic.
    Statistic,
}

/// One estimated time series. Stored and streamed like a channel, in its own id space.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeriesInfo {
    pub id: u16,
    pub name: String,
    pub unit: String,
    pub role: SeriesRole,
    /// Name of the measured channel this series is an estimate of, if there is one.
    pub of: Option<String>,
    /// Component that produced it, with version: "vertical-kf/0.1".
    pub producer: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalysisInfo {
    pub module: String,
    /// Every component with its version: estimator, model, detector.
    pub components: Vec<String>,
    /// What the module assumes. Shown to the operator, not hidden in a manual.
    pub assumptions: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Validity {
    Valid,
    /// A number exists but an open monitor event questions its inputs.
    Suspect,
    /// The model does not apply. `value` is not meaningful.
    NotApplicable,
}

/// A forecast. One record per prediction made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PredictionRec {
    /// Monotonic index within this session.
    pub seq: u64,
    pub t_made_us: i64,
    /// What is predicted: "apogee_altitude".
    pub quantity: String,
    pub unit: String,
    pub value: f64,
    pub sigma: f64,
    /// Seconds from `t_made_us` until the predicted event, and its 1-sigma.
    pub eta_s: f64,
    pub eta_sigma_s: f64,
    pub validity: Validity,
    /// Why it is suspect or not applicable. Empty when valid.
    pub reason: String,
    pub model: String,
    pub estimator: String,
    pub method: String,
    /// The prediction should not be shown as current after this vehicle time.
    pub stale_after_us: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    pub hypothesis: String,
    pub check: String,
}

/// A monitor finding. Updated in place while the condition persists (`revision` increments).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventRec {
    pub id: u64,
    pub revision: u64,
    pub detector: String,
    /// How much is being asserted: "anomaly" means inconsistent with the model, cause not isolated.
    pub claim: String,
    pub summary: String,
    pub t_onset_us: i64,
    pub t_detect_us: i64,
    pub t_last_us: i64,
    pub refires: u32,
    pub statistic: f64,
    pub threshold: f64,
    pub rule: String,
    /// Mean residual over the detection window, in physical units and in sigmas.
    pub mean_residual: f64,
    pub residual_unit: String,
    pub mean_residual_sigmas: f64,
    pub samples: u32,
    pub channels: Vec<String>,
    pub estimator: String,
    pub context: String,
    pub candidates: Vec<Candidate>,
}

/// A discrete state change reported by a module (for a rocket: a flight phase).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransitionRec {
    pub seq: u64,
    pub t_us: i64,
    pub from: String,
    pub to: String,
    pub evidence: String,
}

/// Incremental update sent to clients. Lists carry only what is new or changed since the last update.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AnalysisUpdate {
    pub predictions: Vec<PredictionRec>,
    pub events: Vec<EventRec>,
    pub transitions: Vec<TransitionRec>,
}

impl AnalysisUpdate {
    pub fn is_empty(&self) -> bool {
        self.predictions.is_empty() && self.events.is_empty() && self.transitions.is_empty()
    }
}
