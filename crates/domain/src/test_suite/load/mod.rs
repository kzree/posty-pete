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

use std::sync::{Mutex, MutexGuard, PoisonError};

pub use engine::LoadEnd;
pub(crate) use engine::{LoadNote, LoadSample, LoadSink, SampleOutcome, spawn_load_run};
pub use live::{LatencyLevels, LoadProgress, LoadRow, LoadRunInfo, RunEndpoint};
use metrics::LoadCollector;
pub use metrics::{EndpointStats, Latency, LoadNotes, LoadSnapshot, LoadStats, RateShortfall};
pub use plan::{Clamped, LoadLimits, LoadPlan, LoadStartError, PlannedEndpoint};
pub use record::{LoadRunRecord, StoredEndpoint, StoredLatency, StoredLoadStats};
pub use report::{LoadSnapshots, spawn_load_test};
pub use thresholds::ThresholdLevel;

/// Locks `mutex` even if a panic poisoned it, so the run still ends.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod metrics_tests;
#[cfg(test)]
mod scheduler_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod virtual_time;
