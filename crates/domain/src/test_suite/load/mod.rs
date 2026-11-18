//! Load tests: weighted endpoints under virtual users or a request rate,
//! each finished request reported to a [`LoadSink`].

mod engine;
mod metrics;
mod plan;
mod report;
mod thresholds;
mod weights;

pub use engine::{LoadEnd, LoadNote, LoadSample, LoadSink, SampleOutcome, spawn_load_run};
use metrics::LoadCollector;
pub use metrics::{EndpointStats, Latency, LoadNotes, LoadSnapshot, LoadStats, RateShortfall};
pub use plan::{Clamped, LoadLimits, LoadPlan, LoadStartError, PlannedEndpoint};
pub use report::{LoadSnapshots, spawn_load_test};
pub use thresholds::ThresholdLevel;

#[cfg(test)]
mod metrics_tests;
#[cfg(test)]
mod tests;
