use std::{collections::HashMap, sync::Arc};

use chrono::{DateTime, Utc};
use domain::test_suite::{
    RunContext, RunEvent, RunHandle, RunProgress, TestRunRecord, spawn_api_run,
};
use futures::StreamExt as _;
use gpui::{Context, Task, Window};
use uuid::Uuid;

use super::{Workspace, show_error};
use crate::{collections::LoadState, test_suite_view::SuiteTab};

mod past_runs;
mod single_steps;

/// A suite's current or last run.
struct TestRun {
    progress: Arc<RunProgress>,
    started_at: DateTime<Utc>,
    /// Set while running; dropping it stops the run.
    handle: Option<RunHandle>,
    /// Hands the run's events to the Workspace until the last one.
    _events: Task<()>,
    /// Tells this run's events from those of an earlier run of the suite.
    generation: u64,
}

/// Runs by suite id; different suites run side by side. Dropping a run
/// stops it.
#[derive(Default)]
pub(super) struct TestRuns {
    runs: HashMap<Uuid, TestRun>,
    generation: u64,
    single_steps: single_steps::SingleSteps,
}

impl TestRuns {
    pub(super) fn is_running(&self, suite_id: Uuid) -> bool {
        self.runs
            .get(&suite_id)
            .is_some_and(|run| run.progress.is_running())
    }

    /// The ids of the suites running now.
    pub(super) fn running(&self) -> Vec<Uuid> {
        self.runs
            .iter()
            .filter(|(_, run)| run.progress.is_running())
            .map(|(id, _)| *id)
            .collect()
    }

    fn progress(&self, suite_id: Uuid) -> Option<Arc<RunProgress>> {
        self.runs.get(&suite_id).map(|run| run.progress.clone())
    }
}

impl Workspace {
    /// Runs the suite shown, with its pending edits saved first.
    pub(super) fn run_shown_suite(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.current_test_suite() else {
            return;
        };
        if self.test_runs.is_running(id) {
            return;
        }
        self.flush_pending_edits(cx);
        let Some(suite) = self.test_suites.read(cx).get(id).and_then(|s| s.api()) else {
            return;
        };
        let suite = suite.clone();
        let client = match self.client.get() {
            Ok(client) => client,
            Err(error) => return show_error("Couldn't run the test suite", error, window, cx),
        };
        let context = self.test_run_context(cx);
        let progress = Arc::new(RunProgress::new(&suite));
        let (handle, mut events) = spawn_api_run(client, suite, context);
        self.test_runs.generation += 1;
        let generation = self.test_runs.generation;
        let task = cx.spawn(async move |this, cx| {
            while let Some(event) = events.next().await {
                let delivered = this.update(cx, |this, cx| {
                    this.on_run_event(id, generation, event, cx);
                });
                if delivered.is_err() {
                    break;
                }
            }
        });
        self.test_runs.single_steps.forget_suite(id);
        self.test_runs.runs.insert(
            id,
            TestRun {
                progress,
                started_at: Utc::now(),
                handle: Some(handle),
                _events: task,
                generation,
            },
        );
        self.sync_test_run(cx);
        self.test_suite_view
            .update(cx, |view, cx| view.show_tab(SuiteTab::Steps, cx));
        cx.notify();
    }

    /// What the shown suite's steps resolve against.
    fn test_run_context(&self, cx: &Context<Self>) -> RunContext {
        RunContext {
            collections: self.collections.read(cx).all().to_vec(),
            shared: self.shared_environments.read(cx).all().to_vec(),
            selection: self.environments.clone(),
            environment: self.test_suite_view.read(cx).environment_override(),
        }
    }

    /// Stops the suite's run; its `Cancelled` event ends it.
    pub(super) fn stop_test_run(&mut self, suite_id: Uuid) {
        if let Some(handle) = self
            .test_runs
            .runs
            .get_mut(&suite_id)
            .and_then(|run| run.handle.take())
        {
            handle.cancel();
        }
    }

    pub(super) fn stop_shown_suite(&mut self) {
        if let Some(id) = self.current_test_suite() {
            self.stop_test_run(id);
        }
    }

    fn on_run_event(
        &mut self,
        suite_id: Uuid,
        generation: u64,
        event: RunEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(run) = self
            .test_runs
            .runs
            .get_mut(&suite_id)
            .filter(|run| run.generation == generation)
        else {
            return;
        };
        Arc::make_mut(&mut run.progress).apply(event);
        let ended = !run.progress.is_running();
        if ended {
            run.handle = None;
            let (started_at, progress) = (run.started_at, run.progress.clone());
            let finished_at = Utc::now();
            self.history.update(cx, |history, _| {
                history.record_test_run(move || {
                    TestRunRecord::api(suite_id, started_at, finished_at, &progress)
                })
            });
        }
        if self.test_suite_view.read(cx).id() == Some(suite_id) {
            self.sync_test_run(cx);
        }
        if ended {
            // Which commands apply depends on it.
            cx.notify();
        }
    }

    /// Keeps the responses of the run iteration the suite page shows.
    pub(super) fn keep_shown_iteration_previews(
        &mut self,
        iteration: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let Some(run) = self
            .test_suite_view
            .read(cx)
            .id()
            .and_then(|id| self.test_runs.runs.get_mut(&id))
        else {
            return;
        };
        Arc::make_mut(&mut run.progress).keep_previews_of(iteration);
        self.sync_test_run(cx);
    }

    /// Hands the suite page its suite's run and steps run on their own.
    pub(super) fn sync_test_run(&mut self, cx: &mut Context<Self>) {
        let id = self.test_suite_view.read(cx).id();
        let progress = id.and_then(|id| self.test_runs.progress(id));
        let step_runs = id
            .map(|id| self.test_runs.single_steps.step_runs(id))
            .unwrap_or_default();
        self.test_suite_view.update(cx, |view, cx| {
            view.set_run(progress, cx);
            view.set_step_runs(step_runs, cx);
        });
    }

    /// Stops and forgets the runs of deleted suites.
    pub(super) fn prune_test_runs(&mut self, cx: &mut Context<Self>) {
        let suites = self.test_suites.read(cx);
        if suites.load_state() == LoadState::Loading {
            return;
        }
        self.test_runs
            .runs
            .retain(|id, _| suites.get(*id).is_some());
        self.test_runs
            .single_steps
            .retain_suites(|id| suites.get(id).is_some());
    }
}
