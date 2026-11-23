//! Builders for suites, steps, step results and run records in tests.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use chrono::{DateTime, TimeDelta, Utc};
use uuid::Uuid;

use super::LoadRunRecord;
use super::{
    ApiRunRecord, ApiSuite, EndpointStats, Latency, LoadEndpoint, LoadLimits, LoadNote, LoadNotes,
    LoadProgress, LoadRunInfo, LoadSample, LoadSink, LoadSnapshot, LoadStats, LoadTest, RequestRef,
    ResponsePreview, RunDuration, RunEndpoint, RunEvent, RunHandle, RunOutcome, RunRecordSummary,
    RunSummary, Step, StepResult, StepState, StoredStepResult, SuiteKind, SuiteType, Tally,
    TestRunRecord, TestSuite,
};
use crate::{body_format::BodyFormat, request::HttpMethod};

/// An API run record's `summary` JSON as saved before task 157: three
/// steps over two iterations, with checks, extracted values and errors.
pub const API_RUN_RECORD_V1: &str = include_str!("fixtures/api_run_record_v1.json");

/// A load run record's `summary` JSON as first saved (task 153): two
/// endpoints, capped load, test and endpoint thresholds, one timing out.
pub const LOAD_RUN_RECORD_V1: &str = include_str!("fixtures/load_run_record_v1.json");

/// A run handle not tied to a run, and what resolves once it's dropped.
pub fn run_handle() -> (RunHandle, futures::channel::oneshot::Receiver<()>) {
    RunHandle::new()
}

/// How long every built step result took.
pub const STEP_ELAPSED: Duration = Duration::from_millis(12);

/// A reference to a request that doesn't exist.
pub fn request_ref() -> RequestRef {
    RequestRef {
        collection_id: Uuid::new_v4(),
        request_id: Uuid::new_v4(),
    }
}

/// A step for a request that doesn't exist.
pub fn step() -> Step {
    Step::new(request_ref())
}

pub fn steps(count: usize) -> Vec<Step> {
    (0..count).map(|_| step()).collect()
}

pub fn steps_for(requests: &[RequestRef]) -> Vec<Step> {
    requests.iter().copied().map(Step::new).collect()
}

pub fn api_steps(steps: Vec<Step>) -> ApiSuite {
    ApiSuite {
        steps,
        ..ApiSuite::default()
    }
}

/// An API suite named "Smoke".
pub fn api_suite(collection_id: Option<Uuid>, steps: Vec<Step>) -> TestSuite {
    TestSuite::new("Smoke", collection_id, SuiteKind::Api(api_steps(steps)))
}

/// A load test named "Load".
pub fn load_test(collection_id: Option<Uuid>, endpoints: Vec<LoadEndpoint>) -> TestSuite {
    let load = LoadTest {
        endpoints,
        ..LoadTest::default()
    };
    TestSuite::new("Load", collection_id, SuiteKind::Load(load))
}

pub fn load_endpoint(request: RequestRef, weight: u32) -> LoadEndpoint {
    LoadEndpoint {
        weight,
        ..LoadEndpoint::new(request)
    }
}

/// Caps of `max_virtual_users` and `max_requests_per_second`, and a 10 s
/// timeout.
pub fn load_limits(max_virtual_users: u32, max_requests_per_second: u32) -> LoadLimits {
    LoadLimits {
        max_virtual_users,
        max_requests_per_second,
        timeout: Some(Duration::from_secs(10)),
    }
}

/// `test` started as planned: endpoints named "Endpoint 1", "Endpoint 2"…,
/// all GETs to 127.0.0.1, with no stats yet.
pub fn load_progress(test: &LoadTest) -> LoadProgress {
    let endpoints = test
        .endpoints
        .iter()
        .enumerate()
        .map(|(index, endpoint)| RunEndpoint {
            id: endpoint.id,
            name: format!("Endpoint {}", index + 1),
            method: HttpMethod::Get,
            host: "127.0.0.1".into(),
            request: endpoint.request,
            weight: endpoint.weight,
            thresholds: endpoint.thresholds,
        })
        .collect();
    let snapshot = LoadSnapshot {
        elapsed: Duration::ZERO,
        total: LoadStats::default(),
        endpoints: test
            .endpoints
            .iter()
            .map(|endpoint| EndpointStats {
                id: endpoint.id,
                stats: LoadStats::default(),
            })
            .collect(),
        notes: LoadNotes::default(),
        end: None,
    };
    let info = LoadRunInfo {
        load: test.load,
        duration: match test.duration {
            RunDuration::Fixed(secs) => Some(Duration::from_secs(secs.into())),
            RunDuration::Indefinite => None,
        },
        timeout: None,
        thresholds: test.thresholds,
        endpoints,
    };
    LoadProgress {
        info: Arc::new(info),
        snapshot: Arc::new(snapshot),
    }
}

/// `requests` over a second, with average, p95, p99 and max `latency_ms`.
pub fn load_stats(requests: u64, latency_ms: [u64; 4]) -> LoadStats {
    let [average, p95, p99, max] = latency_ms.map(Duration::from_millis);
    LoadStats {
        requests,
        requests_per_second: requests as f64,
        recent_requests_per_second: requests as f64,
        latency: Some(Latency {
            average,
            p95,
            p99,
            max,
        }),
        ..LoadStats::default()
    }
}

/// Keeps every sample and note it gets.
#[derive(Default)]
pub struct RecordingSink {
    pub samples: Mutex<Vec<LoadSample>>,
    pub notes: Mutex<Vec<LoadNote>>,
}

impl RecordingSink {
    pub fn samples(&self) -> Vec<LoadSample> {
        self.samples.lock().unwrap().clone()
    }

    pub fn notes(&self) -> Vec<LoadNote> {
        self.notes.lock().unwrap().clone()
    }
}

impl LoadSink for RecordingSink {
    fn record(&self, sample: LoadSample) {
        self.samples.lock().unwrap().push(sample);
    }

    fn note(&self, note: LoadNote) {
        self.notes.lock().unwrap().push(note);
    }
}

/// A suite without steps or endpoints.
pub fn empty_suite(name: &str, collection_id: Option<Uuid>, suite_type: SuiteType) -> TestSuite {
    TestSuite::new(name, collection_id, SuiteKind::new(suite_type))
}

/// The first iteration's result for the suite's first step.
pub fn step_result(step: &Step, state: StepState) -> StepResult {
    step_result_at(0, 0, step, state)
}

/// A result named "Step" that took [`STEP_ELAPSED`], without a response.
pub fn step_result_at(iteration: usize, index: usize, step: &Step, state: StepState) -> StepResult {
    StepResult {
        iteration,
        index,
        step_id: step.id,
        name: "Step".into(),
        state,
        elapsed: STEP_ELAPSED,
        checks: Vec::new(),
        extracted: Vec::new(),
        error: None,
        response: None,
    }
}

pub fn tally(passed: usize, failed: usize, skipped: usize) -> Tally {
    Tally {
        passed,
        failed,
        skipped,
    }
}

/// A summary with these counts, 0 duration and no variables.
pub fn run_summary(passed: usize, failed: usize, skipped: usize) -> RunSummary {
    RunSummary {
        tally: tally(passed, failed, skipped),
        ..RunSummary::default()
    }
}

pub fn step_finished(iteration: usize, index: usize, step: &Step, state: StepState) -> RunEvent {
    RunEvent::StepFinished(step_result_at(iteration, index, step, state))
}

/// A 200 response with a JSON `body`.
pub fn json_response(body: &str) -> ResponsePreview {
    ResponsePreview {
        status: 200,
        status_text: "200 OK".into(),
        headers: vec![("content-type".into(), "application/json".into())],
        body: body.into(),
        body_format: BodyFormat::Json,
        truncated: false,
        dropped: false,
    }
}

/// The first step's stored result: 200 OK after [`STEP_ELAPSED`].
pub fn stored_result(step_id: Uuid, name: &str, state: StepState) -> StoredStepResult {
    StoredStepResult {
        index: 0,
        step_id,
        name: name.into(),
        state,
        elapsed_ms: STEP_ELAPSED.as_millis() as u64,
        checks: Vec::new(),
        extracted: Vec::new(),
        error: None,
        status: Some(200),
        status_text: Some("200 OK".into()),
    }
}

/// A failed API run of two iterations, one step passed and one failed, that
/// took 800 ms. `results` are the iterations it kept.
pub fn api_run_record(
    suite_id: Uuid,
    started_at: DateTime<Utc>,
    step_ids: Vec<Uuid>,
    results: Vec<Vec<StoredStepResult>>,
) -> TestRunRecord {
    TestRunRecord {
        suite_id,
        started_at,
        finished_at: started_at + TimeDelta::seconds(1),
        outcome: RunOutcome::Failed,
        summary: RunRecordSummary::Api(ApiRunRecord {
            tally: tally(1, 1, 0),
            duration_ms: 800,
            step_ids,
            iterations: 2,
            results,
            data_file_error: None,
        }),
    }
}

/// A finished load run of [`LOAD_RUN_RECORD_V1`], started at `started_at`.
pub fn load_run_record(suite_id: Uuid, started_at: DateTime<Utc>) -> TestRunRecord {
    let load: LoadRunRecord = serde_json::from_str(LOAD_RUN_RECORD_V1).unwrap();
    TestRunRecord {
        suite_id,
        started_at,
        finished_at: started_at + TimeDelta::milliseconds(load.duration_ms as i64),
        outcome: RunOutcome::Finished,
        summary: RunRecordSummary::Load(load),
    }
}
