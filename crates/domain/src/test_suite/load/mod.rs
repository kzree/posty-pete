//! Load tests: weighted endpoints under virtual users or a request rate,
//! each finished request reported to a [`LoadSink`].

mod engine;
mod live;
mod metrics;
mod plan;
mod record;
mod report;
mod thresholds;
mod weights;

pub use engine::{LoadEnd, LoadNote, LoadSample, LoadSink, SampleOutcome, spawn_load_run};
pub use live::{
    LatencyLevels, LoadProgress, LoadRow, LoadRunInfo, RunEndpoint, clock_text, length_text,
    load_text,
};
use metrics::LoadCollector;
pub use metrics::{EndpointStats, Latency, LoadNotes, LoadSnapshot, LoadStats, RateShortfall};
pub use plan::{Clamped, LoadLimits, LoadPlan, LoadStartError, PlannedEndpoint};
pub use record::{LoadRunRecord, StoredEndpoint, StoredLatency, StoredLoadStats};
pub use report::{LoadSnapshots, spawn_load_test};
pub use thresholds::ThresholdLevel;

#[cfg(test)]
mod metrics_tests;
#[cfg(test)]
mod tests;
