//! What run history keeps of a finished run: counts, and per iteration and
//! step the state, time, checks, extracted values and error. No response
//! headers or bodies.

use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    CheckOutcome, CheckResult, ExtractedValue, RunPhase, RunProgress, StepResult, StepState, Tally,
    api::response_query::cap,
};
use crate::send_error::SendError;

/// Iterations past this keep only their counts, so a large data file
/// doesn't make a huge row.
pub const MAX_STORED_ITERATIONS: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunKind {
    Api,
    Load,
}

impl RunKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Api => "api",
            Self::Load => "load",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "api" => Some(Self::Api),
            "load" => Some(Self::Load),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunOutcome {
    Passed,
    Failed,
    Cancelled,
    /// The run couldn't start, e.g. its data file couldn't be read.
    Error,
}

impl RunOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Error => "error",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "passed" => Some(Self::Passed),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            "error" => Some(Self::Error),
            _ => None,
        }
    }
}

/// A finished run, before or after it's saved.
#[derive(Clone, Debug, PartialEq)]
pub struct TestRunRecord {
    pub suite_id: Uuid,
    pub started_at: DateTime<Utc>,
    pub finished_at: DateTime<Utc>,
    pub outcome: RunOutcome,
    pub summary: RunRecordSummary,
}

/// Load test summaries come with task 153.
#[derive(Clone, Debug, PartialEq)]
pub enum RunRecordSummary {
    Api(ApiRunRecord),
}

impl RunRecordSummary {
    pub fn kind(&self) -> RunKind {
        match self {
            Self::Api(_) => RunKind::Api,
        }
    }
}

/// A saved run, as a runs list shows it; the summary stays in the database.
#[derive(Clone, Debug, PartialEq)]
pub struct TestRunListing {
    pub id: i64,
    pub suite_id: Uuid,
    pub kind: RunKind,
    pub started_at: DateTime<Utc>,
    pub finished_at: DateTime<Utc>,
    pub outcome: RunOutcome,
    /// Set for API runs.
    pub tally: Option<Tally>,
    /// As the run measured it, which leaves out loading the data file.
    pub duration: Option<Duration>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiRunRecord {
    pub tally: Tally,
    pub duration_ms: u64,
    /// The steps the run started with, in order.
    pub step_ids: Vec<Uuid>,
    /// How many iterations the run had, including those not stored.
    pub iterations: usize,
    /// Results of the first [`MAX_STORED_ITERATIONS`] iterations, by
    /// iteration, in step order. Steps the run didn't get to are missing.
    pub results: Vec<Vec<StoredStepResult>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_file_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredStepResult {
    pub index: usize,
    pub step_id: Uuid,
    pub name: String,
    pub state: StoredStepState,
    pub elapsed_ms: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<StoredCheck>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extracted: Vec<StoredExtraction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<StoredError>,
    /// The response status; headers and body aren't kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StoredStepState {
    Passed,
    Failed,
    Skipped,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredCheck {
    pub label: String,
    pub passed: bool,
    pub expected: String,
    pub actual: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredExtraction {
    pub label: String,
    pub name: String,
    pub value: Result<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredError {
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

impl TestRunRecord {
    /// `None` while the run is still going.
    pub fn api(
        suite_id: Uuid,
        started_at: DateTime<Utc>,
        finished_at: DateTime<Utc>,
        progress: &RunProgress,
    ) -> Option<Self> {
        let (outcome, data_file_error) = match progress.phase() {
            RunPhase::Running => return None,
            RunPhase::Finished if progress.tally().failed > 0 => (RunOutcome::Failed, None),
            RunPhase::Finished => (RunOutcome::Passed, None),
            RunPhase::Cancelled => (RunOutcome::Cancelled, None),
            RunPhase::DataFileFailed(error) => (RunOutcome::Error, Some(error.to_string())),
        };
        let step_ids = progress.step_ids().to_vec();
        let results = (0..progress.iterations().min(MAX_STORED_ITERATIONS))
            .map(|iteration| {
                step_ids
                    .iter()
                    .filter_map(|id| progress.result(iteration, *id))
                    .map(|result| StoredStepResult::new(result))
                    .collect()
            })
            .collect();
        let duration = progress
            .summary()
            .map(|summary| summary.duration)
            .unwrap_or_default();
        Some(Self {
            suite_id,
            started_at,
            finished_at,
            outcome,
            summary: RunRecordSummary::Api(ApiRunRecord {
                tally: progress.tally(),
                duration_ms: millis(duration),
                step_ids,
                iterations: progress.iterations(),
                results,
                data_file_error,
            }),
        })
    }
}

impl StoredStepResult {
    fn new(result: &StepResult) -> Self {
        Self {
            index: result.index,
            step_id: result.step_id,
            name: cap(&result.name),
            state: result.state.into(),
            elapsed_ms: millis(result.elapsed),
            checks: result
                .checks
                .iter()
                .map(|check| StoredCheck {
                    label: cap(&check.label),
                    passed: check.result.passed,
                    expected: cap(&check.result.expected),
                    actual: cap(&check.result.actual),
                })
                .collect(),
            extracted: result
                .extracted
                .iter()
                .map(|value| StoredExtraction {
                    label: cap(&value.label),
                    name: cap(&value.name),
                    value: match &value.value {
                        Ok(text) => Ok(cap(text)),
                        Err(problem) => Err(cap(problem)),
                    },
                })
                .collect(),
            error: result.error.as_ref().map(|error| StoredError {
                message: cap(&error.message),
                hint: error.hint.as_deref().map(cap),
            }),
            status: result.response.as_ref().map(|response| response.status),
        }
    }

    /// The result without its response, for showing a past run.
    pub fn to_step_result(&self, iteration: usize) -> StepResult {
        StepResult {
            iteration,
            index: self.index,
            step_id: self.step_id,
            name: self.name.clone(),
            state: self.state.into(),
            elapsed: Duration::from_millis(self.elapsed_ms),
            checks: self
                .checks
                .iter()
                .map(|check| CheckOutcome {
                    label: check.label.clone(),
                    result: CheckResult {
                        passed: check.passed,
                        expected: check.expected.clone(),
                        actual: check.actual.clone(),
                    },
                })
                .collect(),
            extracted: self
                .extracted
                .iter()
                .map(|value| ExtractedValue {
                    label: value.label.clone(),
                    name: value.name.clone(),
                    value: value.value.clone(),
                })
                .collect(),
            error: self.error.as_ref().map(|error| SendError {
                message: error.message.clone(),
                hint: error.hint.clone(),
            }),
            response: None,
        }
    }
}

impl From<StepState> for StoredStepState {
    fn from(state: StepState) -> Self {
        match state {
            StepState::Passed => Self::Passed,
            StepState::Failed => Self::Failed,
            StepState::Skipped => Self::Skipped,
            StepState::Error => Self::Error,
        }
    }
}

impl From<StoredStepState> for StepState {
    fn from(state: StoredStepState) -> Self {
        match state {
            StoredStepState::Passed => Self::Passed,
            StoredStepState::Failed => Self::Failed,
            StoredStepState::Skipped => Self::Skipped,
            StoredStepState::Error => Self::Error,
        }
    }
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        body_format::BodyFormat,
        test_suite::{
            ApiSuite, DataFileError, MAX_RESULT_CHARS, RequestRef, ResponsePreview, RunEvent,
            RunSummary, Step,
        },
    };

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

    fn result(iteration: usize, index: usize, step: &Step, state: StepState) -> StepResult {
        StepResult {
            iteration,
            index,
            step_id: step.id,
            name: format!("Step {index}"),
            state,
            elapsed: Duration::from_millis(12),
            checks: Vec::new(),
            extracted: Vec::new(),
            error: None,
            response: None,
        }
    }

    fn started(iterations: usize, steps: usize) -> RunEvent {
        RunEvent::Started { steps, iterations }
    }

    fn api(progress: &RunProgress) -> Option<TestRunRecord> {
        let at = DateTime::UNIX_EPOCH;
        TestRunRecord::api(Uuid::nil(), at, at, progress)
    }

    fn api_record(record: &TestRunRecord) -> &ApiRunRecord {
        let RunRecordSummary::Api(api) = &record.summary;
        api
    }

    #[test]
    fn a_running_run_has_no_record() {
        let suite = suite(1);
        let mut progress = RunProgress::new(&suite);
        progress.apply(started(1, 1));
        assert!(api(&progress).is_none());
    }

    #[test]
    fn outcomes_follow_the_phase_and_failures() {
        let suite = suite(1);
        let step = &suite.steps[0];
        let end = |state, event: fn(RunSummary) -> RunEvent| {
            let mut progress = RunProgress::new(&suite);
            progress.apply(started(1, 1));
            progress.apply(RunEvent::StepFinished(result(0, 0, step, state)));
            let failed = usize::from(state != StepState::Passed);
            progress.apply(event(RunSummary {
                failed,
                ..RunSummary::default()
            }));
            api(&progress).unwrap().outcome
        };
        assert_eq!(
            end(StepState::Passed, RunEvent::Finished),
            RunOutcome::Passed
        );
        assert_eq!(
            end(StepState::Error, RunEvent::Finished),
            RunOutcome::Failed
        );
        assert_eq!(
            end(StepState::Passed, RunEvent::Cancelled),
            RunOutcome::Cancelled
        );

        let mut failed = RunProgress::new(&suite);
        failed.apply(RunEvent::DataFileFailed(DataFileError::Empty));
        let record = api(&failed).unwrap();
        assert_eq!(record.outcome, RunOutcome::Error);
        assert_eq!(
            api_record(&record).data_file_error.as_deref(),
            Some(DataFileError::Empty.to_string().as_str())
        );
    }

    #[test]
    fn results_keep_checks_and_status_but_no_response() {
        let suite = suite(2);
        let (a, b) = (&suite.steps[0], &suite.steps[1]);
        let mut first = result(0, 0, a, StepState::Failed);
        first.checks = vec![CheckOutcome {
            label: "Status is 200".into(),
            result: CheckResult {
                passed: false,
                expected: "200".into(),
                actual: "500".into(),
            },
        }];
        first.extracted = vec![ExtractedValue {
            label: "Body $.token".into(),
            name: "token".into(),
            value: Ok("x".repeat(MAX_RESULT_CHARS * 3)),
        }];
        first.response = Some(ResponsePreview {
            status: 500,
            status_text: "Internal Server Error".into(),
            headers: vec![("a".into(), "b".into())],
            body: "body".into(),
            body_format: BodyFormat::Text,
            truncated: false,
        });
        let mut second = result(0, 1, b, StepState::Error);
        second.error = Some(SendError::new("connection refused"));

        let mut progress = RunProgress::new(&suite);
        progress.apply(started(1, 2));
        progress.apply(RunEvent::StepFinished(first.clone()));
        progress.apply(RunEvent::StepFinished(second.clone()));
        progress.apply(RunEvent::Finished(RunSummary {
            failed: 2,
            duration: Duration::from_millis(30),
            ..RunSummary::default()
        }));

        let record = api(&progress).unwrap();
        let api = api_record(&record);
        assert_eq!(api.duration_ms, 30);
        assert_eq!(api.step_ids, vec![a.id, b.id]);
        let stored = &api.results[0];
        assert_eq!(stored.len(), 2);
        assert_eq!(stored[0].status, Some(500));
        let Ok(value) = &stored[0].extracted[0].value else {
            panic!("expected a value");
        };
        assert_eq!(value.chars().count(), MAX_RESULT_CHARS + 1);

        let restored = stored[0].to_step_result(0);
        assert_eq!(restored.checks, first.checks);
        assert!(restored.response.is_none());
        assert_eq!(stored[1].to_step_result(0).error, second.error);
    }

    #[test]
    fn only_the_first_iterations_keep_results() {
        let suite = suite(1);
        let step = &suite.steps[0];
        let iterations = MAX_STORED_ITERATIONS + 5;
        let mut progress = RunProgress::new(&suite);
        progress.apply(started(iterations, 1));
        for iteration in 0..iterations {
            progress.apply(RunEvent::StepFinished(result(
                iteration,
                0,
                step,
                StepState::Passed,
            )));
        }
        progress.apply(RunEvent::Finished(RunSummary {
            passed: iterations,
            ..RunSummary::default()
        }));

        let record = api(&progress).unwrap();
        let api = api_record(&record);
        assert_eq!(api.iterations, iterations);
        assert_eq!(api.results.len(), MAX_STORED_ITERATIONS);
        assert_eq!(api.tally.passed, iterations);
    }

    #[test]
    fn kinds_and_outcomes_round_trip_as_text() {
        for kind in [RunKind::Api, RunKind::Load] {
            assert_eq!(RunKind::parse(kind.as_str()), Some(kind));
        }
        for outcome in [
            RunOutcome::Passed,
            RunOutcome::Failed,
            RunOutcome::Cancelled,
            RunOutcome::Error,
        ] {
            assert_eq!(RunOutcome::parse(outcome.as_str()), Some(outcome));
        }
        assert_eq!(RunKind::parse("other"), None);
    }
}
