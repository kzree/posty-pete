//! What a run's page shows: its events folded into per-iteration step
//! states and a tally.

use std::{collections::HashMap, sync::Arc, time::Duration};

use uuid::Uuid;

use crate::test_suite::{
    ApiRunRecord, ApiSuite, RunEvent, RunOutcome, RunSummary, StepResult, StepState, Tally,
};

/// How many of the latest iterations keep their results' response headers
/// and body; older ones keep the rest of each result.
pub const PREVIEW_ITERATIONS: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunPhase {
    Running,
    Finished,
    Cancelled,
    /// Why the data file couldn't be loaded.
    DataFileFailed(String),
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
    /// The latest iteration with a result.
    newest: usize,
    /// An older iteration that keeps its responses, being looked at.
    pinned: Option<usize>,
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
            newest: 0,
            pinned: None,
            summary: None,
        }
    }

    /// A saved run of `outcome`, finished, with the results the record kept;
    /// their responses keep only the status.
    pub fn from_record(outcome: RunOutcome, record: &ApiRunRecord) -> Self {
        let phase = match (&record.data_file_error, outcome) {
            (Some(error), _) => RunPhase::DataFileFailed(error.clone()),
            (None, RunOutcome::Cancelled) => RunPhase::Cancelled,
            (None, _) => RunPhase::Finished,
        };
        let results: Vec<_> = record
            .results
            .iter()
            .enumerate()
            .map(|(iteration, results)| {
                let results = results
                    .iter()
                    .map(|stored| (stored.step_id, Arc::new(stored.to_step_result(iteration))))
                    .collect();
                Arc::new(results)
            })
            .collect();
        let last = results.len().saturating_sub(1);
        let summary = record.data_file_error.is_none().then(|| RunSummary {
            tally: record.tally,
            duration: Duration::from_millis(record.duration_ms),
            ..RunSummary::default()
        });
        Self {
            phase,
            step_ids: record.step_ids.clone(),
            iterations: record.iterations,
            iteration: last,
            running: None,
            results,
            newest: last,
            pinned: None,
            summary,
        }
    }

    /// The step's name as the run gave it, from its first result.
    pub fn step_name(&self, step_id: Uuid) -> Option<&str> {
        self.results
            .iter()
            .find_map(|results| results.get(&step_id))
            .map(|result| result.name.as_str())
    }

    pub fn apply(&mut self, event: RunEvent) {
        match event {
            RunEvent::DataFileFailed(error) => {
                self.phase = RunPhase::DataFileFailed(error.to_string())
            }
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
                let iteration = result.iteration;
                if let Some(results) = self.results.get_mut(iteration) {
                    Arc::make_mut(results).insert(result.step_id, Arc::new(result));
                    self.newest = self.newest.max(iteration);
                    if let Some(old) = iteration.checked_sub(PREVIEW_ITERATIONS) {
                        self.drop_previews(old);
                    }
                }
            }
            RunEvent::Finished(summary) => self.end(RunPhase::Finished, summary),
            RunEvent::Cancelled(summary) => self.end(RunPhase::Cancelled, summary),
        }
    }

    /// Keeps the responses of `iteration` (while it still has them) besides
    /// the latest [`PREVIEW_ITERATIONS`]; `None` keeps only the latest.
    pub fn keep_previews_of(&mut self, iteration: Option<usize>) {
        let Some(old) = std::mem::replace(&mut self.pinned, iteration) else {
            return;
        };
        if Some(old) != iteration && old + PREVIEW_ITERATIONS <= self.newest {
            self.drop_previews(old);
        }
    }

    fn drop_previews(&mut self, iteration: usize) {
        if self.pinned == Some(iteration) {
            return;
        }
        let Some(results) = self.results.get_mut(iteration) else {
            return;
        };
        if !results.values().any(|result| result.has_response_content()) {
            return;
        }
        for result in Arc::make_mut(results).values_mut() {
            if result.has_response_content() {
                *result = Arc::new(result.without_response_content());
            }
        }
    }

    /// Ends a run whose events stopped before its last one, as cancelled
    /// after `duration`, with the results it got.
    pub fn abandon(&mut self, duration: Duration) {
        if !self.is_running() {
            return;
        }
        let summary = RunSummary {
            tally: self.tally(),
            duration,
            ..RunSummary::default()
        };
        self.end(RunPhase::Cancelled, summary);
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
            return summary.tally;
        }
        let mut tally = Tally::default();
        for result in self.results.iter().flat_map(|results| results.values()) {
            tally.count(result.state);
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
    use chrono::DateTime;

    use super::*;
    use crate::test_suite::{
        DataFileError, RunRecordSummary, Step,
        test_support::{
            STEP_ELAPSED, api_run_record, api_steps, json_response, run_summary, step_finished,
            step_result_at, steps, stored_result, tally,
        },
    };

    fn started(iteration: usize, index: usize, step: &Step) -> RunEvent {
        RunEvent::StepStarted {
            iteration,
            index,
            step_id: step.id,
        }
    }

    #[test]
    fn steps_go_from_queued_to_running_to_done() {
        let suite = api_steps(steps(2));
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

        progress.apply(step_finished(0, 0, a, StepState::Failed));
        progress.apply(step_finished(0, 1, b, StepState::Skipped));
        let done = |state| StepProgress::Done {
            state,
            elapsed: STEP_ELAPSED,
        };
        assert_eq!(progress.step(0, a.id), Some(done(StepState::Failed)));
        assert_eq!(progress.step(0, b.id), Some(done(StepState::Skipped)));
        assert_eq!(progress.tally(), tally(0, 1, 1));
        assert!(progress.is_running());
        assert_eq!(progress.step(0, Uuid::new_v4()), None);

        progress.apply(RunEvent::Finished(run_summary(0, 1, 1)));
        assert_eq!(progress.phase(), &RunPhase::Finished);
        assert!(progress.summary().is_some());
    }

    #[test]
    fn results_are_kept_per_iteration() {
        let suite = api_steps(steps(1));
        let step = &suite.steps[0];
        let mut progress = RunProgress::new(&suite);
        progress.apply(RunEvent::Started {
            steps: 1,
            iterations: 3,
        });
        progress.apply(step_finished(0, 0, step, StepState::Passed));
        progress.apply(RunEvent::IterationStarted {
            iteration: 1,
            row: Some(1),
        });
        progress.apply(step_finished(1, 0, step, StepState::Error));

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
        let suite = api_steps(steps(2));
        let (a, b) = (&suite.steps[0], &suite.steps[1]);
        let mut progress = RunProgress::new(&suite);
        progress.apply(RunEvent::Started {
            steps: 2,
            iterations: 1,
        });
        progress.apply(step_finished(0, 0, a, StepState::Passed));
        progress.apply(started(0, 1, b));
        progress.apply(RunEvent::Cancelled(run_summary(1, 0, 0)));

        assert_eq!(progress.phase(), &RunPhase::Cancelled);
        assert_eq!(progress.step(0, b.id), Some(StepProgress::NotRun));
        assert_eq!(progress.tally().passed, 1);
    }

    #[test]
    fn an_abandoned_run_is_cancelled_with_its_results_so_far() {
        let suite = api_steps(steps(2));
        let (a, b) = (&suite.steps[0], &suite.steps[1]);
        let mut progress = RunProgress::new(&suite);
        progress.apply(RunEvent::Started {
            steps: 2,
            iterations: 1,
        });
        progress.apply(step_finished(0, 0, a, StepState::Failed));
        progress.apply(started(0, 1, b));

        progress.abandon(Duration::from_secs(3));

        assert_eq!(progress.phase(), &RunPhase::Cancelled);
        assert_eq!(progress.step(0, b.id), Some(StepProgress::NotRun));
        let summary = progress.summary().unwrap();
        assert_eq!(summary.tally, tally(0, 1, 0));
        assert_eq!(summary.duration, Duration::from_secs(3));

        progress.abandon(Duration::from_secs(9));
        assert_eq!(progress.summary().unwrap().duration, Duration::from_secs(3));
    }

    #[test]
    fn cancel_and_data_file_failure_can_come_first() {
        let suite = api_steps(steps(1));
        let step = &suite.steps[0];
        let mut cancelled = RunProgress::new(&suite);
        cancelled.apply(RunEvent::Cancelled(RunSummary::default()));
        assert_eq!(cancelled.step(0, step.id), Some(StepProgress::NotRun));
        assert_eq!(cancelled.iterations(), 0);

        let mut failed = RunProgress::new(&suite);
        failed.apply(RunEvent::DataFileFailed(DataFileError::Empty));
        assert_eq!(
            failed.phase(),
            &RunPhase::DataFileFailed(DataFileError::Empty.to_string())
        );
        assert!(!failed.is_running());
        assert_eq!(failed.tally(), Tally::default());
    }

    /// A run of `suite` with `iterations` iterations, the first `ran` of
    /// them done with every step answered with a JSON body.
    fn run_with_responses(suite: &ApiSuite, iterations: usize, ran: usize) -> RunProgress {
        let mut progress = RunProgress::new(suite);
        progress.apply(RunEvent::Started {
            steps: suite.steps.len(),
            iterations,
        });
        for iteration in 0..ran {
            run_iteration(&mut progress, suite, iteration);
        }
        progress
    }

    fn run_iteration(progress: &mut RunProgress, suite: &ApiSuite, iteration: usize) {
        progress.apply(RunEvent::IterationStarted {
            iteration,
            row: Some(iteration),
        });
        for (index, step) in suite.steps.iter().enumerate() {
            let mut result = step_result_at(iteration, index, step, StepState::Passed);
            result.response = Some(json_response("{}"));
            progress.apply(RunEvent::StepFinished(result));
        }
    }

    fn iterations_with_previews(progress: &RunProgress) -> Vec<usize> {
        (0..progress.iterations())
            .filter(|&iteration| {
                progress.step_ids().iter().all(|id| {
                    progress
                        .result(iteration, *id)
                        .is_some_and(|result| result.has_response_content())
                })
            })
            .collect()
    }

    #[test]
    fn only_the_latest_iterations_keep_response_previews() {
        let suite = api_steps(steps(2));
        let progress = run_with_responses(&suite, 20, 20);

        assert_eq!(
            iterations_with_previews(&progress),
            (20 - PREVIEW_ITERATIONS..20).collect::<Vec<_>>()
        );
        let old = progress.result(0, suite.steps[1].id).unwrap();
        let response = old.response.as_ref().unwrap();
        assert!(response.dropped);
        assert_eq!(
            (response.status, response.status_text.as_str()),
            (200, "200 OK")
        );
        assert!(response.body.is_empty() && response.headers.is_empty());
        assert_eq!(old.state, StepState::Passed);
        assert_eq!(progress.tally().passed, 40);
    }

    #[test]
    fn a_pinned_iteration_keeps_its_previews_until_unpinned() {
        let suite = api_steps(steps(1));
        let mut progress = run_with_responses(&suite, 10, 3);
        progress.keep_previews_of(Some(1));
        for iteration in 3..10 {
            run_iteration(&mut progress, &suite, iteration);
        }
        assert_eq!(iterations_with_previews(&progress), [1, 5, 6, 7, 8, 9]);

        progress.keep_previews_of(Some(8));
        assert_eq!(iterations_with_previews(&progress), [5, 6, 7, 8, 9]);

        progress.keep_previews_of(None);
        progress.apply(RunEvent::Finished(run_summary(10, 0, 0)));
        assert_eq!(iterations_with_previews(&progress), [5, 6, 7, 8, 9]);
    }

    #[test]
    fn previews_dropped_while_shared_leave_the_shared_copy_alone() {
        let suite = api_steps(steps(1));
        let step = &suite.steps[0];
        let mut progress = run_with_responses(&suite, PREVIEW_ITERATIONS + 1, 1);
        let shared = progress.clone();
        for iteration in 1..=PREVIEW_ITERATIONS {
            run_iteration(&mut progress, &suite, iteration);
        }
        assert!(!progress.result(0, step.id).unwrap().has_response_content());
        assert!(shared.result(0, step.id).unwrap().has_response_content());
    }

    /// A saved run of steps "Login" (passed) and "Get user" (failed) over
    /// two iterations, of which the first was kept.
    fn saved_run() -> ApiRunRecord {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let mut failed = stored_result(b, "Get user", StepState::Failed);
        failed.index = 1;
        let results = vec![vec![stored_result(a, "Login", StepState::Passed), failed]];
        let saved = api_run_record(Uuid::nil(), DateTime::UNIX_EPOCH, vec![a, b], results);
        let RunRecordSummary::Api(api) = saved.summary else {
            unreachable!("an API run record");
        };
        api
    }

    #[test]
    fn a_saved_run_reads_as_a_finished_one() {
        let saved = saved_run();
        let (a, b) = (saved.step_ids[0], saved.step_ids[1]);
        let progress = RunProgress::from_record(RunOutcome::Failed, &saved);

        assert_eq!(progress.phase(), &RunPhase::Finished);
        assert_eq!(progress.step_ids(), [a, b]);
        assert_eq!(
            (progress.iterations(), progress.current_iteration()),
            (2, 0)
        );
        assert_eq!(progress.tally(), tally(1, 1, 0));
        assert_eq!(
            progress.summary().map(|s| s.duration),
            Some(Duration::from_millis(800))
        );
        assert_eq!(
            progress.step(0, b),
            Some(StepProgress::Done {
                state: StepState::Failed,
                elapsed: STEP_ELAPSED,
            })
        );
        assert_eq!(progress.step(1, a), Some(StepProgress::NotRun));
        let result = progress.result(0, b).unwrap();
        let response = result.response.as_ref().unwrap();
        assert_eq!((response.status, response.dropped), (200, true));
        assert_eq!(result.index, 1);
        assert_eq!(progress.step_name(b), Some("Get user"));
    }

    #[test]
    fn saved_stops_and_data_file_errors_keep_their_phase() {
        let mut cancelled = saved_run();
        cancelled.results[0].pop();
        let b = cancelled.step_ids[1];
        let progress = RunProgress::from_record(RunOutcome::Cancelled, &cancelled);
        assert_eq!(progress.phase(), &RunPhase::Cancelled);
        assert_eq!(progress.step(0, b), Some(StepProgress::NotRun));
        assert_eq!(progress.step_name(b), None);

        let failed = ApiRunRecord {
            step_ids: vec![Uuid::new_v4()],
            data_file_error: Some("The data file is empty".into()),
            ..ApiRunRecord::default()
        };
        let progress = RunProgress::from_record(RunOutcome::Error, &failed);
        assert_eq!(
            progress.phase(),
            &RunPhase::DataFileFailed("The data file is empty".into())
        );
        assert!(progress.summary().is_none() && !progress.is_running());
    }

    #[test]
    fn durations_read_naturally() {
        assert_eq!(duration_text(Duration::from_millis(84)), "84 ms");
        assert_eq!(duration_text(Duration::from_millis(2_440)), "2.4 s");
        assert_eq!(duration_text(Duration::from_secs(65)), "1 min 5 s");
    }
}
