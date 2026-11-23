use std::{collections::HashMap, sync::Arc, time::Duration};

use chrono::{DateTime, Utc};
use domain::{
    http::Client,
    test_suite::{
        ApiSuite, LoadPlan, LoadProgress, LoadSnapshot, RunContext, RunEvent, RunHandle,
        RunProgress, RunSummary, RunVariables, Step, StepResult, StepRun, TestRunRecord,
        spawn_api_run, spawn_load_test, spawn_single_step,
    },
};
use futures::{Stream, StreamExt as _, channel::oneshot};
use gpui::{Context, EventEmitter, Task};
use uuid::Uuid;

use self::single_steps::SingleSteps;

mod single_steps;
#[cfg(test)]
mod tests;

pub enum TestRunsEvent {
    /// The suite's run, or a step of it run on its own, changed.
    Changed(Uuid),
    /// Sent after `Changed` when a run ends.
    Ended(EndedRun),
}

/// What a run has done so far, by suite type.
#[derive(Clone)]
pub enum RunState {
    Api(Arc<RunProgress>),
    Load(LoadProgress),
}

/// What a run reports. Each is moved once, so boxing the large API event
/// wouldn't pay off.
#[allow(clippy::large_enum_variant)]
enum RunUpdate {
    Api(RunEvent),
    Load(Arc<LoadSnapshot>),
    /// The updates stopped before the last one; ends the run as cancelled
    /// this long after it started.
    Abandoned(Duration),
}

impl RunState {
    pub fn is_running(&self) -> bool {
        match self {
            Self::Api(progress) => progress.is_running(),
            Self::Load(progress) => progress.is_running(),
        }
    }

    pub fn api(&self) -> Option<&Arc<RunProgress>> {
        match self {
            Self::Api(progress) => Some(progress),
            Self::Load(_) => None,
        }
    }

    pub fn load(&self) -> Option<&LoadProgress> {
        match self {
            Self::Load(progress) => Some(progress),
            Self::Api(_) => None,
        }
    }

    fn apply(&mut self, update: RunUpdate) {
        match (self, update) {
            (Self::Api(progress), RunUpdate::Api(event)) => Arc::make_mut(progress).apply(event),
            (Self::Load(progress), RunUpdate::Load(snapshot)) => progress.apply(snapshot),
            (Self::Api(progress), RunUpdate::Abandoned(elapsed)) => {
                Arc::make_mut(progress).abandon(elapsed)
            }
            (Self::Load(progress), RunUpdate::Abandoned(elapsed)) => progress.abandon(elapsed),
            (Self::Api(_), RunUpdate::Load(_)) | (Self::Load(_), RunUpdate::Api(_)) => {
                debug_assert!(false, "a run got an update of another kind");
                tracing::error!("ignoring a run update of another kind");
            }
        }
    }
}

/// A run that just ended, for recording it. A load run's state holds its
/// last snapshot and what it started with.
#[derive(Clone)]
pub struct EndedRun {
    pub suite_id: Uuid,
    pub started_at: DateTime<Utc>,
    pub finished_at: DateTime<Utc>,
    pub state: RunState,
}

impl EndedRun {
    pub fn record(&self) -> Option<TestRunRecord> {
        match &self.state {
            RunState::Api(progress) => {
                TestRunRecord::api(self.suite_id, self.started_at, self.finished_at, progress)
            }
            RunState::Load(progress) => {
                TestRunRecord::load(self.suite_id, self.started_at, self.finished_at, progress)
            }
        }
    }
}

/// A suite's current or last run.
struct TestRun {
    state: RunState,
    started_at: DateTime<Utc>,
    /// Set while running; dropping it stops the run.
    handle: Option<RunHandle>,
    /// Applies the run's updates until the last one.
    _updates: Task<()>,
    /// Tells this run's updates from those of an earlier run of the suite.
    generation: u64,
}

/// Owns the test runs, by suite id; different suites run side by side, and
/// runs go on while other pages show. Dropping a run stops it.
#[derive(Default)]
pub struct TestRuns {
    runs: HashMap<Uuid, TestRun>,
    generation: u64,
    single_steps: SingleSteps,
}

impl EventEmitter<TestRunsEvent> for TestRuns {}

impl TestRuns {
    pub fn is_running(&self, suite_id: Uuid) -> bool {
        self.state(suite_id).is_some_and(RunState::is_running)
    }

    /// Whether the suite's run was asked to stop and hasn't ended yet.
    pub fn is_stopping(&self, suite_id: Uuid) -> bool {
        self.runs
            .get(&suite_id)
            .is_some_and(|run| run.state.is_running() && run.handle.is_none())
    }

    pub fn is_step_running(&self, suite_id: Uuid, step_id: Uuid) -> bool {
        self.single_steps.is_running(suite_id, step_id)
    }

    /// The ids of the suites running now.
    pub fn running(&self) -> Vec<Uuid> {
        self.runs
            .iter()
            .filter(|(_, run)| run.state.is_running())
            .map(|(id, _)| *id)
            .collect()
    }

    /// The load test running now; only one runs at a time.
    pub fn running_load(&self) -> Option<Uuid> {
        self.runs
            .iter()
            .find(|(_, run)| matches!(run.state, RunState::Load(_)) && run.state.is_running())
            .map(|(id, _)| *id)
    }

    pub fn state(&self, suite_id: Uuid) -> Option<&RunState> {
        self.runs.get(&suite_id).map(|run| &run.state)
    }

    /// What the suite page shows for the suite's steps run on their own.
    pub fn step_runs(&self, suite_id: Uuid) -> HashMap<Uuid, StepRun> {
        self.single_steps.step_runs(suite_id)
    }

    pub fn run_api(
        &mut self,
        suite_id: Uuid,
        client: Client,
        suite: ApiSuite,
        context: RunContext,
        cx: &mut Context<Self>,
    ) {
        let state = RunState::Api(Arc::new(RunProgress::new(&suite)));
        let (handle, events) = spawn_api_run(client, suite, context);
        self.start(suite_id, state, handle, events.map(RunUpdate::Api), cx);
    }

    /// Runs `plan` unless a load test is running.
    pub fn run_load(&mut self, suite_id: Uuid, plan: LoadPlan, cx: &mut Context<Self>) -> bool {
        if self.running_load().is_some() || self.is_running(suite_id) {
            return false;
        }
        let state = RunState::Load(LoadProgress::starting(&plan));
        let (handle, snapshots) = spawn_load_test(plan);
        self.start(suite_id, state, handle, snapshots.map(RunUpdate::Load), cx);
        true
    }

    /// Replaces the suite's last run and forgets its steps run on their own.
    fn start(
        &mut self,
        suite_id: Uuid,
        state: RunState,
        handle: RunHandle,
        mut updates: impl Stream<Item = RunUpdate> + Unpin + 'static,
        cx: &mut Context<Self>,
    ) {
        self.generation += 1;
        let generation = self.generation;
        let task = cx.spawn(async move |this, cx| {
            while let Some(update) = updates.next().await {
                let delivered = this.update(cx, |this, cx| {
                    this.on_update(suite_id, generation, update, cx);
                });
                if delivered.is_err() {
                    return;
                }
            }
            this.update(cx, |this, cx| this.abandon(suite_id, generation, cx))
                .ok();
        });
        self.single_steps.forget_suite(suite_id);
        self.runs.insert(
            suite_id,
            TestRun {
                state,
                started_at: Utc::now(),
                handle: Some(handle),
                _updates: task,
                generation,
            },
        );
        cx.emit(TestRunsEvent::Changed(suite_id));
    }

    fn on_update(
        &mut self,
        suite_id: Uuid,
        generation: u64,
        update: RunUpdate,
        cx: &mut Context<Self>,
    ) {
        let Some(run) = self
            .runs
            .get_mut(&suite_id)
            .filter(|run| run.generation == generation)
        else {
            return;
        };
        run.state.apply(update);
        let ended = (!run.state.is_running()).then(|| {
            run.handle = None;
            EndedRun {
                suite_id,
                started_at: run.started_at,
                finished_at: Utc::now(),
                state: run.state.clone(),
            }
        });
        cx.emit(TestRunsEvent::Changed(suite_id));
        if let Some(ended) = ended {
            cx.emit(TestRunsEvent::Ended(ended));
        }
    }

    /// Ends the run if its updates stopped without the last one, e.g. after
    /// a panic, so it doesn't stay running.
    fn abandon(&mut self, suite_id: Uuid, generation: u64, cx: &mut Context<Self>) {
        let Some(run) = self
            .runs
            .get(&suite_id)
            .filter(|run| run.generation == generation && run.state.is_running())
        else {
            return;
        };
        let elapsed = (Utc::now() - run.started_at).to_std().unwrap_or_default();
        self.on_update(suite_id, generation, RunUpdate::Abandoned(elapsed), cx);
    }

    /// Stops the suite's run; its last update ends it.
    pub fn stop(&mut self, suite_id: Uuid, cx: &mut Context<Self>) {
        if let Some(handle) = self
            .runs
            .get_mut(&suite_id)
            .and_then(|run| run.handle.take())
        {
            handle.cancel();
            cx.emit(TestRunsEvent::Changed(suite_id));
        }
    }

    /// Keeps the responses of the run iteration the suite page shows.
    pub fn keep_previews_of(
        &mut self,
        suite_id: Uuid,
        iteration: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let Some(RunState::Api(progress)) = self.runs.get_mut(&suite_id).map(|run| &mut run.state)
        else {
            return;
        };
        Arc::make_mut(progress).keep_previews_of(iteration);
        cx.emit(TestRunsEvent::Changed(suite_id));
    }

    /// Stops and forgets the runs of the suites `keep` turns down.
    pub fn retain_suites(&mut self, keep: impl Fn(Uuid) -> bool) {
        self.runs.retain(|id, _| keep(*id));
        self.single_steps.retain_suites(keep);
    }

    /// Runs a step of an API suite on its own, with the variables of the
    /// suite's last run (its data row with the extracted values on top).
    /// `index` is the step's place in the suite.
    pub fn run_step(
        &mut self,
        suite_id: Uuid,
        client: Client,
        step: Step,
        index: usize,
        context: RunContext,
        cx: &mut Context<Self>,
    ) {
        let step_id = step.id;
        let variables = self.step_variables(suite_id);
        let (handle, result) = spawn_single_step(client, step, index, context, variables);
        self.start_step(suite_id, step_id, handle, result, cx);
    }

    fn step_variables(&self, suite_id: Uuid) -> RunVariables {
        self.state(suite_id)
            .and_then(RunState::api)
            .and_then(|progress| progress.summary().map(RunSummary::step_variables))
            .unwrap_or_default()
    }

    fn start_step(
        &mut self,
        suite_id: Uuid,
        step_id: Uuid,
        handle: RunHandle,
        result: oneshot::Receiver<StepResult>,
        cx: &mut Context<Self>,
    ) {
        let task = cx.spawn(async move |this, cx| {
            let result = result.await.ok();
            this.update(cx, |this, cx| {
                if this.single_steps.finish(suite_id, step_id, result) {
                    cx.emit(TestRunsEvent::Changed(suite_id));
                }
            })
            .ok();
        });
        self.single_steps.insert(suite_id, step_id, handle, task);
        cx.emit(TestRunsEvent::Changed(suite_id));
    }
}
