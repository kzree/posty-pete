//! What run history keeps of a finished run: counts, and per iteration and
//! step the state, time, checks, extracted values and error. No response
//! headers or bodies.

use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    CheckOutcome, CheckResult, ExtractedValue, LoadRunRecord, ResponsePreview, RunPhase,
    RunProgress, StepResult, StepState, SuiteType, Tally, api::response_query::cap,
};
use crate::{body_format::BodyFormat, send_error::SendError};

/// Iterations past this keep only their counts, so a large data file
/// doesn't make a huge row.
pub const MAX_STORED_ITERATIONS: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunOutcome {
    Passed,
    Failed,
    Cancelled,
    /// A load run that ran its full duration.
    Finished,
    /// The run couldn't start, e.g. its data file couldn't be read.
    Error,
}

impl RunOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Finished => "finished",
            Self::Error => "error",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "passed" => Some(Self::Passed),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            "finished" => Some(Self::Finished),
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

/// Stored as JSON in the `summary` column, with the kind in its own column.
/// Every kind keeps a top-level `duration_ms`.
#[derive(Clone, Debug, PartialEq)]
pub enum RunRecordSummary {
    Api(ApiRunRecord),
    Load(LoadRunRecord),
}

impl RunRecordSummary {
    pub fn kind(&self) -> SuiteType {
        match self {
            Self::Api(_) => SuiteType::Api,
            Self::Load(_) => SuiteType::Load,
        }
    }

    pub fn duration(&self) -> Duration {
        Duration::from_millis(match self {
            Self::Api(api) => api.duration_ms,
            Self::Load(load) => load.duration_ms,
        })
    }

    pub fn headline(&self) -> RunHeadline {
        match self {
            Self::Api(api) => RunHeadline::Api(api.tally),
            Self::Load(load) => RunHeadline::Load {
                requests: load.total.requests,
                requests_per_second: load.total.requests_per_second,
            },
        }
    }
}

/// What a runs list shows of a run besides its outcome and time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RunHeadline {
    Api(Tally),
    Load {
        requests: u64,
        requests_per_second: f64,
    },
}

/// A saved run, as a runs list shows it; the summary stays in the database.
#[derive(Clone, Debug, PartialEq)]
pub struct TestRunListing {
    pub id: i64,
    pub suite_id: Uuid,
    pub kind: SuiteType,
    pub started_at: DateTime<Utc>,
    pub finished_at: DateTime<Utc>,
    pub outcome: RunOutcome,
    /// `None` when the summary's counts can't be read.
    pub headline: Option<RunHeadline>,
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

/// A step's result without its response: the status is kept, headers and
/// body aren't.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredStepResult {
    pub index: usize,
    pub step_id: Uuid,
    pub name: String,
    pub state: StepState,
    pub elapsed_ms: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<CheckOutcome>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extracted: Vec<ExtractedValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<SendError>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    /// E.g. "404 Not Found". Runs saved before it was kept don't have it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_text: Option<String>,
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
            RunPhase::DataFileFailed(error) => (RunOutcome::Error, Some(error.clone())),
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
            state: result.state,
            elapsed_ms: millis(result.elapsed),
            checks: result.checks.iter().map(capped_check).collect(),
            extracted: result.extracted.iter().map(capped_extraction).collect(),
            error: result.error.as_ref().map(|error| SendError {
                message: cap(&error.message),
                hint: error.hint.as_deref().map(cap),
            }),
            status: result.response.as_ref().map(|response| response.status),
            status_text: result
                .response
                .as_ref()
                .map(|response| cap(&response.status_text)),
        }
    }

    /// The result for showing a past run: its response keeps only the
    /// status, like a live result whose headers and body were dropped.
    pub fn to_step_result(&self, iteration: usize) -> StepResult {
        StepResult {
            iteration,
            index: self.index,
            step_id: self.step_id,
            name: self.name.clone(),
            state: self.state,
            elapsed: Duration::from_millis(self.elapsed_ms),
            checks: self.checks.clone(),
            extracted: self.extracted.clone(),
            error: self.error.clone(),
            response: self
                .status_label()
                .map(|(status, status_text)| ResponsePreview {
                    status,
                    status_text,
                    headers: Vec::new(),
                    body: String::new(),
                    body_format: BodyFormat::Text,
                    truncated: false,
                    dropped: true,
                }),
        }
    }

    /// The status code and its label: "404 Not Found", or just "404" for
    /// runs saved without the text.
    pub fn status_label(&self) -> Option<(u16, String)> {
        let code = self.status?;
        let text = self.status_text.clone();
        Some((code, text.unwrap_or_else(|| code.to_string())))
    }
}

fn capped_check(check: &CheckOutcome) -> CheckOutcome {
    CheckOutcome {
        label: cap(&check.label),
        result: CheckResult {
            passed: check.result.passed,
            expected: cap(&check.result.expected),
            actual: cap(&check.result.actual),
        },
    }
}

fn capped_extraction(value: &ExtractedValue) -> ExtractedValue {
    ExtractedValue {
        label: cap(&value.label),
        name: cap(&value.name),
        value: match &value.value {
            Ok(text) => Ok(cap(text)),
            Err(problem) => Err(cap(problem)),
        },
    }
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_suite::{
        DataFileError, MAX_RESULT_CHARS, RunEvent, RunSummary,
        test_support::{
            API_RUN_RECORD_V1, api_steps, run_summary, step_result_at, steps, stored_result, tally,
        },
    };

    fn started(iterations: usize, steps: usize) -> RunEvent {
        RunEvent::Started { steps, iterations }
    }

    fn api(progress: &RunProgress) -> Option<TestRunRecord> {
        let at = DateTime::UNIX_EPOCH;
        TestRunRecord::api(Uuid::nil(), at, at, progress)
    }

    fn api_record(record: &TestRunRecord) -> &ApiRunRecord {
        match &record.summary {
            RunRecordSummary::Api(api) => api,
            RunRecordSummary::Load(_) => panic!("not an API run"),
        }
    }

    #[test]
    fn a_running_run_has_no_record() {
        let suite = api_steps(steps(1));
        let mut progress = RunProgress::new(&suite);
        progress.apply(started(1, 1));
        assert!(api(&progress).is_none());
    }

    #[test]
    fn outcomes_follow_the_phase_and_failures() {
        let suite = api_steps(steps(1));
        let step = &suite.steps[0];
        let end = |state, event: fn(RunSummary) -> RunEvent| {
            let mut progress = RunProgress::new(&suite);
            progress.apply(started(1, 1));
            progress.apply(RunEvent::StepFinished(step_result_at(0, 0, step, state)));
            let failed = usize::from(state != StepState::Passed);
            progress.apply(event(run_summary(0, failed, 0)));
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
        let suite = api_steps(steps(2));
        let (a, b) = (&suite.steps[0], &suite.steps[1]);
        let mut first = step_result_at(0, 0, a, StepState::Failed);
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
            dropped: false,
        });
        let mut second = step_result_at(0, 1, b, StepState::Error);
        second.error = Some(SendError::new("connection refused"));

        let mut progress = RunProgress::new(&suite);
        progress.apply(started(1, 2));
        progress.apply(RunEvent::StepFinished(first.clone()));
        progress.apply(RunEvent::StepFinished(second.clone()));
        progress.apply(RunEvent::Finished(RunSummary {
            duration: Duration::from_millis(30),
            ..run_summary(0, 2, 0)
        }));

        let record = api(&progress).unwrap();
        let api = api_record(&record);
        assert_eq!(api.duration_ms, 30);
        assert_eq!(api.step_ids, vec![a.id, b.id]);
        let stored = &api.results[0];
        assert_eq!(stored.len(), 2);
        assert_eq!(
            stored[0].status_label(),
            Some((500, "Internal Server Error".into()))
        );
        let Ok(value) = &stored[0].extracted[0].value else {
            panic!("expected a value");
        };
        assert_eq!(value.chars().count(), MAX_RESULT_CHARS + 1);

        let restored = stored[0].to_step_result(0);
        assert_eq!(restored.checks, first.checks);
        let response = restored.response.unwrap();
        assert_eq!(
            (response.status, response.status_text.as_str()),
            (500, "Internal Server Error")
        );
        assert!(response.dropped && response.headers.is_empty() && response.body.is_empty());
        let errored = stored[1].to_step_result(0);
        assert_eq!(errored.error, second.error);
        assert!(errored.response.is_none());
    }

    #[test]
    fn only_the_first_iterations_keep_results() {
        let suite = api_steps(steps(1));
        let step = &suite.steps[0];
        let iterations = MAX_STORED_ITERATIONS + 5;
        let mut progress = RunProgress::new(&suite);
        progress.apply(started(iterations, 1));
        for iteration in 0..iterations {
            progress.apply(RunEvent::StepFinished(step_result_at(
                iteration,
                0,
                step,
                StepState::Passed,
            )));
        }
        progress.apply(RunEvent::Finished(run_summary(iterations, 0, 0)));

        let record = api(&progress).unwrap();
        let api = api_record(&record);
        assert_eq!(api.iterations, iterations);
        assert_eq!(api.results.len(), MAX_STORED_ITERATIONS);
        assert_eq!(api.tally.passed, iterations);
    }

    #[test]
    fn kinds_and_outcomes_round_trip_as_text() {
        for kind in [SuiteType::Api, SuiteType::Load] {
            assert_eq!(SuiteType::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(SuiteType::Api.as_str(), "api");
        assert_eq!(SuiteType::Load.as_str(), "load");
        for outcome in [
            RunOutcome::Passed,
            RunOutcome::Failed,
            RunOutcome::Cancelled,
            RunOutcome::Finished,
            RunOutcome::Error,
        ] {
            assert_eq!(RunOutcome::parse(outcome.as_str()), Some(outcome));
        }
        assert_eq!(SuiteType::parse("other"), None);
    }

    #[test]
    fn records_saved_before_status_text_still_decode() {
        let api: ApiRunRecord = serde_json::from_str(API_RUN_RECORD_V1).unwrap();
        assert_eq!(api.tally, tally(2, 3, 1));
        assert_eq!(api.duration_ms, 1234);
        assert_eq!(api.iterations, 2);
        let (first, second) = (&api.results[0], &api.results[1]);
        assert_eq!(first[0].state, StepState::Passed);
        assert_eq!(
            first[0].checks[0].result,
            CheckResult {
                passed: true,
                expected: "200".into(),
                actual: "200".into(),
            }
        );
        assert_eq!(first[0].extracted[0].value, Ok("abc".into()));
        assert_eq!(first[0].extracted[1].value, Err("No header X-Id".into()));
        assert_eq!(first[1].status_label(), Some((404, "404".into())));
        assert_eq!(first[2].state, StepState::Skipped);
        assert_eq!(first[2].status_label(), None);
        assert_eq!(second[0].state, StepState::Error);
        assert_eq!(
            second[0].error.as_ref().unwrap().hint.as_deref(),
            Some("Is the server running?")
        );
        assert_eq!(second[1].error, Some(SendError::new("Request was deleted")));
    }

    #[test]
    fn the_saved_format_is_unchanged_apart_from_status_text() {
        let old: serde_json::Value = serde_json::from_str(API_RUN_RECORD_V1).unwrap();
        let api: ApiRunRecord = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(serde_json::to_value(&api).unwrap(), old);

        let data_file_failed = r#"{"tally":{"passed":0,"failed":0,"skipped":0},"duration_ms":0,
            "step_ids":["00000000-0000-0000-0000-000000000001"],"iterations":0,"results":[],
            "data_file_error":"The data file is empty"}"#;
        let api: ApiRunRecord = serde_json::from_str(data_file_failed).unwrap();
        assert_eq!(
            api.data_file_error.as_deref(),
            Some("The data file is empty")
        );
        assert!(api.results.is_empty());
    }

    #[test]
    fn status_text_is_saved_next_to_the_code() {
        let stored = stored_result(Uuid::nil(), "Ping", StepState::Passed);
        let json = serde_json::to_value(&stored).unwrap();
        assert_eq!(json["status"], 200);
        assert_eq!(json["status_text"], "200 OK");
        let back: StoredStepResult = serde_json::from_value(json).unwrap();
        assert_eq!(back, stored);
        assert_eq!(back.status_label(), Some((200, "200 OK".into())));
    }
}
