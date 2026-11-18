//! Runs an API suite's steps in order on the HTTP runtime, reporting
//! progress over a channel.

use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

use futures::channel::{mpsc, oneshot};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    body_format::BodyFormat,
    http,
    response::Response,
    send_error::SendError,
    test_suite::{
        ApiSuite, Check, CheckResult, DataFile, DataFileError, Extraction, RunContext, RunHandle,
        Step, check_all, extract_all,
        runner::{cancelled, until_cancelled},
    },
    variables::{Chain, Lookup},
};

/// Values extracted during a run, by name. They win over the data row and
/// every environment.
pub type RunVariables = BTreeMap<String, String>;

pub type RunEvents = mpsc::UnboundedReceiver<RunEvent>;

/// How much of a response body a step result keeps.
pub const PREVIEW_BODY_BYTES: usize = 64 * 1024;

pub const DELETED_REQUEST: &str = "Request was deleted";

const DELETED_REQUEST_NAME: &str = "Deleted request";

/// A run ends with exactly one of `Finished`, `Cancelled` or
/// `DataFileFailed`; no events follow it.
#[derive(Clone, Debug)]
pub enum RunEvent {
    /// Terminal: the data file couldn't be loaded, so the run didn't start.
    /// It's the only event; no other events follow.
    DataFileFailed(DataFileError),
    Started {
        steps: usize,
        /// How many times the steps run: the suite's repeat times the data
        /// file's rows.
        iterations: usize,
    },
    /// Run variables start empty in each iteration.
    IterationStarted {
        iteration: usize,
        /// The data file row (0-based) the iteration runs with.
        row: Option<usize>,
    },
    StepStarted {
        iteration: usize,
        index: usize,
        step_id: Uuid,
    },
    /// Also sent, without `StepStarted`, for a skipped step.
    StepFinished(StepResult),
    /// Terminal: every iteration ran.
    Finished(RunSummary),
    /// Terminal: the run was cancelled; the step in flight has no result.
    /// Comes without `Started` when cancelled while the data file loads.
    Cancelled(RunSummary),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepState {
    /// A response, every check passed and every value extracted.
    Passed,
    /// A response, but a check failed or a value couldn't be extracted.
    Failed,
    /// The step is disabled.
    Skipped,
    /// No response: the request was deleted or couldn't be sent.
    Error,
}

/// A step run on its own, outside the suite's runs.
#[derive(Clone, Debug)]
pub enum StepRun {
    Running,
    Done(Arc<StepResult>),
}

#[derive(Clone, Debug)]
pub struct StepResult {
    /// 0 for a single step.
    pub iteration: usize,
    pub index: usize,
    pub step_id: Uuid,
    /// The step's name, or its request's.
    pub name: String,
    pub state: StepState,
    /// The response time, or how long until the error.
    pub elapsed: Duration,
    pub checks: Vec<CheckOutcome>,
    pub extracted: Vec<ExtractedValue>,
    pub error: Option<SendError>,
    pub response: Option<ResponsePreview>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckOutcome {
    pub label: String,
    #[serde(flatten)]
    pub result: CheckResult,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedValue {
    pub label: String,
    pub name: String,
    /// On an error the variable is left as it was.
    pub value: Result<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResponsePreview {
    pub status: u16,
    pub status_text: String,
    pub headers: Vec<(String, String)>,
    /// The display body (JSON pretty-printed, a placeholder for binary),
    /// cut to [`PREVIEW_BODY_BYTES`].
    pub body: String,
    pub body_format: BodyFormat,
    pub truncated: bool,
    /// The headers and body were let go to bound a long run's memory; the
    /// status is kept.
    pub dropped: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tally {
    pub passed: usize,
    /// Failed steps and steps with an error.
    pub failed: usize,
    pub skipped: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunSummary {
    pub tally: Tally,
    pub duration: Duration,
    /// The last iteration's, for running single steps after the run.
    pub variables: RunVariables,
    /// The last iteration's data file row; empty without a data file.
    pub data_row: RunVariables,
}

/// Runs `suite`'s steps in order with `client` (the settings' client).
pub fn spawn_api_run(
    client: reqwest::Client,
    suite: ApiSuite,
    context: RunContext,
) -> (RunHandle, RunEvents) {
    let (events_tx, events) = mpsc::unbounded();
    let (handle, cancel) = RunHandle::new();
    http::runtime().spawn(run(client, suite, context, events_tx, cancel));
    (handle, events)
}

/// Runs one step on its own (even a disabled one) with `variables`, the
/// last run's. `index` is the step's place in the suite. The receiver gets
/// the result, or is cancelled when the handle is.
pub fn spawn_single_step(
    client: reqwest::Client,
    step: Step,
    index: usize,
    context: RunContext,
    variables: RunVariables,
) -> (RunHandle, oneshot::Receiver<StepResult>) {
    let (result_tx, result) = oneshot::channel();
    let (handle, mut cancel) = RunHandle::new();
    http::runtime().spawn(async move {
        let step_run = run_step(&client, &context, 0, index, &step, &variables);
        if let Some(step_result) = until_cancelled(step_run, &mut cancel).await {
            let _ = result_tx.send(step_result);
        }
    });
    (handle, result)
}

impl StepResult {
    fn new(iteration: usize, index: usize, step: &Step, name: &str, state: StepState) -> Self {
        let name = step
            .name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(name);
        Self {
            iteration,
            index,
            step_id: step.id,
            name: name.to_owned(),
            state,
            elapsed: Duration::ZERO,
            checks: Vec::new(),
            extracted: Vec::new(),
            error: None,
            response: None,
        }
    }

    /// Sets the values this step extracted.
    pub fn set_variables(&self, variables: &mut RunVariables) {
        for extracted in &self.extracted {
            if let Ok(value) = &extracted.value {
                variables.insert(extracted.name.clone(), value.clone());
            }
        }
    }
}

impl RunSummary {
    /// What a single step after the run resolves with: the data row, with
    /// the extracted values on top.
    pub fn step_variables(&self) -> RunVariables {
        let mut variables = self.data_row.clone();
        variables.extend(self.variables.iter().map(|(k, v)| (k.clone(), v.clone())));
        variables
    }
}

impl Tally {
    pub fn count(&mut self, state: StepState) {
        match state {
            StepState::Passed => self.passed += 1,
            StepState::Failed | StepState::Error => self.failed += 1,
            StepState::Skipped => self.skipped += 1,
        }
    }
}

async fn run(
    client: reqwest::Client,
    suite: ApiSuite,
    context: RunContext,
    events: mpsc::UnboundedSender<RunEvent>,
    mut cancel: oneshot::Receiver<()>,
) {
    let emit = |event| {
        // The app may have stopped listening; the run goes on until cancelled.
        let _ = events.unbounded_send(event);
    };
    let start = Instant::now();
    let mut summary = RunSummary::default();
    let data = match suite.options.data_file.clone() {
        Some(path) => {
            let load = tokio::task::spawn_blocking(move || DataFile::load(&path));
            match until_cancelled(load, &mut cancel).await {
                None => return cancel_run(summary, start, emit),
                Some(Ok(Ok(data))) => Some(data),
                Some(Ok(Err(error))) => return emit(RunEvent::DataFileFailed(error)),
                Some(Err(error)) => {
                    return emit(RunEvent::DataFileFailed(DataFileError::Read(
                        error.to_string(),
                    )));
                }
            }
        }
        None => None,
    };
    let rows = data.as_ref().map_or(&[][..], |data| &data.rows[..]);
    let iterations = (suite.options.repeat.max(1) as usize).saturating_mul(rows.len().max(1));
    let delay = Duration::from_millis(suite.options.delay_ms.into());
    // The delay goes between enabled steps, across iterations too.
    let mut first_send = true;
    emit(RunEvent::Started {
        steps: suite.steps.len(),
        iterations,
    });
    for iteration in 0..iterations {
        if cancelled(&mut cancel) {
            return cancel_run(summary, start, emit);
        }
        summary.variables.clear();
        let row_index = (!rows.is_empty()).then(|| iteration % rows.len());
        let row = row_index.map(|i| &rows[i]);
        summary.data_row = row.cloned().unwrap_or_default();
        emit(RunEvent::IterationStarted {
            iteration,
            row: row_index,
        });
        for (index, step) in suite.steps.iter().enumerate() {
            if cancelled(&mut cancel) {
                return cancel_run(summary, start, emit);
            }
            let result = if step.enabled {
                if !first_send
                    && !delay.is_zero()
                    && until_cancelled(tokio::time::sleep(delay), &mut cancel)
                        .await
                        .is_none()
                {
                    return cancel_run(summary, start, emit);
                }
                first_send = false;
                emit(RunEvent::StepStarted {
                    iteration,
                    index,
                    step_id: step.id,
                });
                let variables = Chain(&summary.variables, row);
                let step_run = run_step(&client, &context, iteration, index, step, &variables);
                match until_cancelled(step_run, &mut cancel).await {
                    Some(result) => result,
                    None => return cancel_run(summary, start, emit),
                }
            } else {
                let name = step
                    .request
                    .find(&context.collections)
                    .map_or(DELETED_REQUEST_NAME, |(_, saved)| saved.name.as_str());
                StepResult::new(iteration, index, step, name, StepState::Skipped)
            };
            summary.tally.count(result.state);
            result.set_variables(&mut summary.variables);
            emit(RunEvent::StepFinished(result));
        }
    }
    summary.duration = start.elapsed();
    emit(RunEvent::Finished(summary));
}

fn cancel_run(mut summary: RunSummary, start: Instant, emit: impl Fn(RunEvent)) {
    summary.duration = start.elapsed();
    emit(RunEvent::Cancelled(summary));
}

/// Sends `step`'s request and evaluates the response. Dropping the future
/// aborts the request.
async fn run_step(
    client: &reqwest::Client,
    context: &RunContext,
    iteration: usize,
    index: usize,
    step: &Step,
    variables: &impl Lookup,
) -> StepResult {
    let start = Instant::now();
    let Some((name, request)) = context.resolve(step.request, variables) else {
        let mut result = StepResult::new(
            iteration,
            index,
            step,
            DELETED_REQUEST_NAME,
            StepState::Error,
        );
        result.error = Some(SendError::new(DELETED_REQUEST));
        return result;
    };
    let mut result = StepResult::new(iteration, index, step, name, StepState::Error);
    let response = match http::send(client.clone(), request).await {
        Ok(response) => response,
        Err(error) => {
            result.elapsed = start.elapsed();
            result.error = Some(error);
            return result;
        }
    };
    result.elapsed = response.elapsed;
    let (checks, extract) = (step.checks.clone(), step.extract.clone());
    match tokio::task::spawn_blocking(move || evaluate(&checks, &extract, response)).await {
        Ok((checks, extracted, preview)) => {
            let passed =
                checks.iter().all(|c| c.result.passed) && extracted.iter().all(|e| e.value.is_ok());
            result.state = if passed {
                StepState::Passed
            } else {
                StepState::Failed
            };
            result.checks = checks;
            result.extracted = extracted;
            result.response = Some(preview);
        }
        Err(error) => result.error = Some(SendError::new(format!("checks failed to run: {error}"))),
    }
    result
}

/// Checks and extractions run on the full body, before the preview takes it.
fn evaluate(
    checks: &[Check],
    extract: &[Extraction],
    mut response: Response,
) -> (Vec<CheckOutcome>, Vec<ExtractedValue>, ResponsePreview) {
    let outcomes = checks
        .iter()
        .zip(check_all(checks, &response))
        .map(|(check, result)| CheckOutcome {
            label: check.label(),
            result,
        })
        .collect();
    let extracted = extract
        .iter()
        .zip(extract_all(extract, &response))
        .map(|(extraction, value)| ExtractedValue {
            label: extraction.label(),
            name: extraction.name.trim().to_owned(),
            value: value.map(|(_, value)| value),
        })
        .collect();
    (outcomes, extracted, ResponsePreview::new(&mut response))
}

impl ResponsePreview {
    fn new(response: &mut Response) -> Self {
        let mut body = response.take_display_body();
        let truncated = body.len() > PREVIEW_BODY_BYTES;
        if truncated {
            body.truncate(body.floor_char_boundary(PREVIEW_BODY_BYTES));
        }
        Self {
            status: response.status,
            status_text: response.status_text(),
            headers: std::mem::take(&mut response.headers),
            body,
            body_format: response.body_format(),
            truncated,
            dropped: false,
        }
    }
}

impl StepResult {
    /// The result with its response's headers and body dropped.
    pub fn without_response_content(&self) -> Self {
        Self {
            iteration: self.iteration,
            index: self.index,
            step_id: self.step_id,
            name: self.name.clone(),
            state: self.state,
            elapsed: self.elapsed,
            checks: self.checks.clone(),
            extracted: self.extracted.clone(),
            error: self.error.clone(),
            response: self.response.as_ref().map(|response| ResponsePreview {
                status: response.status,
                status_text: response.status_text.clone(),
                headers: Vec::new(),
                body: String::new(),
                body_format: response.body_format,
                truncated: false,
                dropped: true,
            }),
        }
    }

    /// Whether the response's headers and body are still held.
    pub fn has_response_content(&self) -> bool {
        self.response
            .as_ref()
            .is_some_and(|response| !response.dropped)
    }
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
