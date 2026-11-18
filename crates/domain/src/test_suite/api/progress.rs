//! What a run's page shows: its events folded into per-iteration step
//! states and a tally.

use std::{collections::HashMap, sync::Arc, time::Duration};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::test_suite::{ApiSuite, DataFileError, RunEvent, RunSummary, StepResult, StepState};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunPhase {
    Running,
    Finished,
    Cancelled,
    DataFileFailed(DataFileError),
}

/// A step's state in one iteration of a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepProgress {
    Queued,
    Running,
    Done {
        state: StepState,
        elapsed: Duration,
    },
    /// The run ended before the step got a result.
    NotRun,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tally {
    pub passed: usize,
    /// Failed steps and steps with an error.
    pub failed: usize,
    pub skipped: usize,
}

#[derive(Clone, Debug)]
pub struct RunProgress {
    phase: RunPhase,
    /// The steps the run started with, in order.
    step_ids: Vec<Uuid>,
    /// 0 until the run has started.
    iterations: usize,
    /// The latest iteration started.
    iteration: usize,
    running: Option<(usize, Uuid)>,
    /// By iteration, shared so a clone stays cheap as results pile up.
    results: Vec<Arc<HashMap<Uuid, Arc<StepResult>>>>,
    summary: Option<RunSummary>,
}

impl RunProgress {
    /// A run of `suite` that hasn't sent any events yet.
    pub fn new(suite: &ApiSuite) -> Self {
        Self {
            phase: RunPhase::Running,
            step_ids: suite.steps.iter().map(|step| step.id).collect(),
            iterations: 0,
            iteration: 0,
            running: None,
            results: Vec::new(),
            summary: None,
        }
    }

    pub fn apply(&mut self, event: RunEvent) {
        match event {
            RunEvent::DataFileFailed(error) => self.phase = RunPhase::DataFileFailed(error),
            RunEvent::Started { iterations, .. } => {
                self.iterations = iterations;
                self.results = vec![Arc::default(); iterations];
            }
            RunEvent::IterationStarted { iteration, .. } => self.iteration = iteration,
            RunEvent::StepStarted {
                iteration, step_id, ..
            } => self.running = Some((iteration, step_id)),
            RunEvent::StepFinished(result) => {
                if self.running == Some((result.iteration, result.step_id)) {
                    self.running = None;
                }
                if let Some(results) = self.results.get_mut(result.iteration) {
                    Arc::make_mut(results).insert(result.step_id, Arc::new(result));
                }
            }
            RunEvent::Finished(summary) => self.end(RunPhase::Finished, summary),
            RunEvent::Cancelled(summary) => self.end(RunPhase::Cancelled, summary),
        }
    }

    fn end(&mut self, phase: RunPhase, summary: RunSummary) {
        self.phase = phase;
        self.running = None;
        self.summary = Some(summary);
    }

    pub fn phase(&self) -> &RunPhase {
        &self.phase
    }

    pub fn is_running(&self) -> bool {
        self.phase == RunPhase::Running
    }

    /// The steps the run started with, in order.
    pub fn step_ids(&self) -> &[Uuid] {
        &self.step_ids
    }

    /// How many times the steps run; 0 until the run has started.
    pub fn iterations(&self) -> usize {
        self.iterations
    }

    /// The latest iteration started (0-based).
    pub fn current_iteration(&self) -> usize {
        self.iteration
    }

    /// `None` for a step the run didn't start with.
    pub fn step(&self, iteration: usize, step_id: Uuid) -> Option<StepProgress> {
        if !self.step_ids.contains(&step_id) {
            return None;
        }
        if let Some(result) = self.result(iteration, step_id) {
            return Some(StepProgress::Done {
                state: result.state,
                elapsed: result.elapsed,
            });
        }
        Some(match self.phase {
            RunPhase::Running if self.running == Some((iteration, step_id)) => {
                StepProgress::Running
            }
            RunPhase::Running => StepProgress::Queued,
            _ => StepProgress::NotRun,
        })
    }

    pub fn result(&self, iteration: usize, step_id: Uuid) -> Option<&Arc<StepResult>> {
        self.results.get(iteration)?.get(&step_id)
    }

    /// Counts across every iteration so far.
    pub fn tally(&self) -> Tally {
        if let Some(summary) = &self.summary {
            return Tally {
                passed: summary.passed,
                failed: summary.failed,
                skipped: summary.skipped,
            };
        }
        let mut tally = Tally::default();
        for result in self.results.iter().flat_map(|results| results.values()) {
            match result.state {
                StepState::Passed => tally.passed += 1,
                StepState::Failed | StepState::Error => tally.failed += 1,
                StepState::Skipped => tally.skipped += 1,
            }
        }
        tally
    }

    /// Set once the run finished or was cancelled.
    pub fn summary(&self) -> Option<&RunSummary> {
        self.summary.as_ref()
    }
}

/// E.g. "84 ms", "2.4 s", "1 min 5 s".
pub fn duration_text(duration: Duration) -> String {
    let ms = duration.as_millis();
    match ms {
        0..1_000 => format!("{ms} ms"),
        1_000..60_000 => format!("{:.1} s", duration.as_secs_f64()),
        _ => {
            let secs = duration.as_secs();
            format!("{} min {} s", secs / 60, secs % 60)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_suite::{RequestRef, Step};

    fn suite(steps: usize) -> ApiSuite {
        let request = RequestRef {
            collection_id: Uuid::new_v4(),
            request_id: Uuid::new_v4(),
        };
        ApiSuite {
            steps: (0..steps).map(|_| Step::new(request)).collect(),
            ..ApiSuite::default()
        }
    }

    fn finished(iteration: usize, index: usize, step: &Step, state: StepState) -> RunEvent {
        RunEvent::StepFinished(StepResult {
            iteration,
            index,
            step_id: step.id,
            name: "Step".into(),
            state,
            elapsed: Duration::from_millis(12),
            checks: Vec::new(),
            extracted: Vec::new(),
            error: None,
            response: None,
        })
    }

    fn started(iteration: usize, index: usize, step: &Step) -> RunEvent {
        RunEvent::StepStarted {
            iteration,
            index,
            step_id: step.id,
        }
    }

    #[test]
    fn steps_go_from_queued_to_running_to_done() {
        let suite = suite(2);
        let (a, b) = (&suite.steps[0], &suite.steps[1]);
        let mut progress = RunProgress::new(&suite);
        assert_eq!(progress.step(0, a.id), Some(StepProgress::Queued));

        progress.apply(RunEvent::Started {
            steps: 2,
            iterations: 1,
        });
        progress.apply(RunEvent::IterationStarted {
            iteration: 0,
            row: None,
        });
        progress.apply(started(0, 0, a));
        assert_eq!(progress.step(0, a.id), Some(StepProgress::Running));
        assert_eq!(progress.step(0, b.id), Some(StepProgress::Queued));

        progress.apply(finished(0, 0, a, StepState::Failed));
        progress.apply(finished(0, 1, b, StepState::Skipped));
        let done = |state| StepProgress::Done {
            state,
            elapsed: Duration::from_millis(12),
        };
        assert_eq!(progress.step(0, a.id), Some(done(StepState::Failed)));
        assert_eq!(progress.step(0, b.id), Some(done(StepState::Skipped)));
        assert_eq!(
            progress.tally(),
            Tally {
                passed: 0,
                failed: 1,
                skipped: 1
            }
        );
        assert!(progress.is_running());
        assert_eq!(progress.step(0, Uuid::new_v4()), None);

        progress.apply(RunEvent::Finished(RunSummary {
            failed: 1,
            skipped: 1,
            ..RunSummary::default()
        }));
        assert_eq!(progress.phase(), &RunPhase::Finished);
        assert!(progress.summary().is_some());
    }

    #[test]
    fn results_are_kept_per_iteration() {
        let suite = suite(1);
        let step = &suite.steps[0];
        let mut progress = RunProgress::new(&suite);
        progress.apply(RunEvent::Started {
            steps: 1,
            iterations: 3,
        });
        progress.apply(finished(0, 0, step, StepState::Passed));
        progress.apply(RunEvent::IterationStarted {
            iteration: 1,
            row: Some(1),
        });
        progress.apply(finished(1, 0, step, StepState::Error));

        assert_eq!(progress.iterations(), 3);
        assert_eq!(progress.current_iteration(), 1);
        assert_eq!(
            progress.result(0, step.id).unwrap().state,
            StepState::Passed
        );
        assert_eq!(progress.result(1, step.id).unwrap().state, StepState::Error);
        assert_eq!(progress.step(2, step.id), Some(StepProgress::Queued));
        assert_eq!(progress.tally().failed, 1);
    }

    #[test]
    fn a_cancelled_run_leaves_unfinished_steps_not_run() {
        let suite = suite(2);
        let (a, b) = (&suite.steps[0], &suite.steps[1]);
        let mut progress = RunProgress::new(&suite);
        progress.apply(RunEvent::Started {
            steps: 2,
            iterations: 1,
        });
        progress.apply(finished(0, 0, a, StepState::Passed));
        progress.apply(started(0, 1, b));
        progress.apply(RunEvent::Cancelled(RunSummary {
            passed: 1,
            ..RunSummary::default()
        }));

        assert_eq!(progress.phase(), &RunPhase::Cancelled);
        assert_eq!(progress.step(0, b.id), Some(StepProgress::NotRun));
        assert_eq!(progress.tally().passed, 1);
    }

    #[test]
    fn cancel_and_data_file_failure_can_come_first() {
        let suite = suite(1);
        let step = &suite.steps[0];
        let mut cancelled = RunProgress::new(&suite);
        cancelled.apply(RunEvent::Cancelled(RunSummary::default()));
        assert_eq!(cancelled.step(0, step.id), Some(StepProgress::NotRun));
        assert_eq!(cancelled.iterations(), 0);

        let mut failed = RunProgress::new(&suite);
        failed.apply(RunEvent::DataFileFailed(DataFileError::Empty));
        assert_eq!(
            failed.phase(),
            &RunPhase::DataFileFailed(DataFileError::Empty)
        );
        assert!(!failed.is_running());
        assert_eq!(failed.tally(), Tally::default());
    }

    #[test]
    fn durations_read_naturally() {
        assert_eq!(duration_text(Duration::from_millis(84)), "84 ms");
        assert_eq!(duration_text(Duration::from_millis(2_440)), "2.4 s");
        assert_eq!(duration_text(Duration::from_secs(65)), "1 min 5 s");
    }
}
