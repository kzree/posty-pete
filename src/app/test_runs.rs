use std::{collections::HashSet, sync::Arc};

use domain::{
    http::Client,
    test_suite::{RunContext, TestSuite},
};
use gpui::{Context, SharedString, Window};
use uuid::Uuid;

use super::{Workspace, show_error};
use crate::{
    load_state::LoadState,
    test_runs::{RunState, TestRunsEvent},
    test_suite_view::SuiteTab,
};

mod load_runs;
mod past_runs;

/// What a run of the suite shown starts from.
struct PreparedRun {
    suite_id: Uuid,
    suite: Arc<TestSuite>,
    client: Client,
    context: RunContext,
}

impl Workspace {
    pub(super) fn on_test_runs_event(&mut self, event: &TestRunsEvent, cx: &mut Context<Self>) {
        match event {
            TestRunsEvent::Changed(suite_id) => {
                if self.test_suite_view.read(cx).id() == Some(*suite_id) {
                    self.sync_test_run(cx);
                } else {
                    self.sync_other_load_run(cx);
                }
            }
            TestRunsEvent::Ended(run) => {
                let run = run.clone();
                self.history.update(cx, |history, _| {
                    history.record_test_run(move || run.record())
                });
                // Which commands apply depends on it.
                cx.notify();
            }
        }
    }

    /// The suite shown, with its pending edits saved, unless it's running or
    /// `step` of it is.
    fn prepare_run(
        &mut self,
        step: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<PreparedRun> {
        let suite_id = self.current_test_suite()?;
        let runs = self.test_runs.read(cx);
        if runs.is_running(suite_id) || step.is_some_and(|id| runs.is_step_running(suite_id, id)) {
            return None;
        }
        self.flush_pending_edits(cx);
        let suite = self.test_suites.read(cx).shared(suite_id)?;
        let client = match self.client.get() {
            Ok(client) => client,
            Err(error) => {
                let title = match step {
                    Some(_) => "Couldn't run the step",
                    None => "Couldn't run the test suite",
                };
                show_error(title, error, window, cx);
                return None;
            }
        };
        Some(PreparedRun {
            suite_id,
            suite,
            client,
            context: self.test_run_context(cx),
        })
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

    pub(super) fn run_shown_suite(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(run) = self.prepare_run(None, window, cx) else {
            return;
        };
        let Some(suite) = run.suite.api().cloned() else {
            return self.confirm_load_run(run, window, cx);
        };
        self.test_runs.update(cx, |runs, cx| {
            runs.run_api(run.suite_id, run.client, suite, run.context, cx)
        });
        self.test_suite_view
            .update(cx, |view, cx| view.show_tab(SuiteTab::Suite, cx));
        cx.notify();
    }

    pub(super) fn run_single_step(
        &mut self,
        step_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(run) = self.prepare_run(Some(step_id), window, cx) else {
            return;
        };
        let Some((index, step)) = run.suite.api().and_then(|suite| {
            suite
                .steps
                .iter()
                .enumerate()
                .find(|(_, step)| step.id == step_id)
        }) else {
            return;
        };
        let step = step.clone();
        self.test_runs.update(cx, |runs, cx| {
            runs.run_step(run.suite_id, run.client, step, index, run.context, cx)
        });
    }

    pub(super) fn stop_shown_suite(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.current_test_suite() {
            self.test_runs.update(cx, |runs, cx| runs.stop(id, cx));
        }
    }

    pub(super) fn keep_shown_iteration_previews(
        &mut self,
        iteration: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.test_suite_view.read(cx).id() {
            self.test_runs
                .update(cx, |runs, cx| runs.keep_previews_of(id, iteration, cx));
        }
    }

    /// Hands the suite page its suite's run and steps run on their own.
    pub(super) fn sync_test_run(&mut self, cx: &mut Context<Self>) {
        let id = self.test_suite_view.read(cx).id();
        let runs = self.test_runs.read(cx);
        let state = id.and_then(|id| runs.state(id));
        let progress = state.and_then(RunState::api).cloned();
        let load = state.and_then(RunState::load).cloned();
        let step_runs = id.map(|id| runs.step_runs(id)).unwrap_or_default();
        let stopping = id.is_some_and(|id| runs.is_stopping(id));
        self.test_suite_view.update(cx, |view, cx| {
            view.set_stopping(stopping, cx);
            view.set_run(progress, cx);
            view.set_load_run(load, cx);
            view.set_step_runs(step_runs, cx);
        });
        self.sync_other_load_run(cx);
    }

    /// Tells the suite page which other load test runs, if any.
    fn sync_other_load_run(&mut self, cx: &mut Context<Self>) {
        let shown = self.test_suite_view.read(cx).id();
        let name = self
            .test_runs
            .read(cx)
            .running_load()
            .filter(|&id| Some(id) != shown)
            .and_then(|id| self.test_suites.read(cx).get(id))
            .map(|suite| SharedString::from(suite.name.clone()));
        self.test_suite_view
            .update(cx, |view, cx| view.set_other_load_run(name, cx));
    }

    /// Stops and forgets the runs of deleted suites.
    pub(super) fn prune_test_runs(&mut self, cx: &mut Context<Self>) {
        let suites = self.test_suites.read(cx);
        if suites.load_state() == LoadState::Loading {
            return;
        }
        let ids: HashSet<Uuid> = suites.all().iter().map(|suite| suite.id).collect();
        self.test_runs
            .update(cx, |runs, _| runs.retain_suites(|id| ids.contains(&id)));
    }
}
