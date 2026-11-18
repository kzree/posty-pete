//! Load tests: weighted endpoints under virtual users or a request rate,
//! each finished request reported to a [`LoadSink`].

mod engine;
mod plan;
mod weights;

pub use engine::{LoadEnd, LoadNote, LoadSample, LoadSink, SampleOutcome, spawn_load_run};
pub use plan::{Clamped, LoadLimits, LoadPlan, LoadStartError, PlannedEndpoint};

#[cfg(test)]
mod tests;
