use std::{collections::HashMap, sync::Arc};

use domain::test_suite::{RunHandle, RunSummary, StepResult, SuiteKind, spawn_single_step};
use gpui::{Context, Task, Window};
use uuid::Uuid;

use super::super::{Workspace, show_error};
use crate::test_suite_view::StepRun;

/// A step run on its own, and its latest result.
struct SingleStep {
    /// Set while running; dropping it stops the step.
    handle: Option<RunHandle>,
    result: Option<Arc<StepResult>>,
    /// Waits for the result; dropped with the entry.
    _task: Task<()>,
}

/// Steps run on their own since their suite's last run started, by suite
/// and step id.
#[derive(Default)]
pub(super) struct SingleSteps {
    by_suite: HashMap<Uuid, HashMap<Uuid, SingleStep>>,
}

impl SingleSteps {
    fn is_running(&self, suite_id: Uuid, step_id: Uuid) -> bool {
        self.by_suite
            .get(&suite_id)
            .and_then(|steps| steps.get(&step_id))
            .is_some_and(|step| step.handle.is_some())
    }

    /// Stops and forgets the suite's steps.
    pub(super) fn forget_suite(&mut self, suite_id: Uuid) {
        self.by_suite.remove(&suite_id);
    }

    pub(super) fn retain_suites(&mut self, mut keep: impl FnMut(Uuid) -> bool) {
        self.by_suite.retain(|id, _| keep(*id));
    }

    /// What the suite page shows for the suite's steps.
    pub(super) fn step_runs(&self, suite_id: Uuid) -> HashMap<Uuid, StepRun> {
        let Some(steps) = self.by_suite.get(&suite_id) else {
            return HashMap::new();
        };
        steps
            .iter()
            .filter_map(|(id, step)| {
                let run = match (&step.handle, &step.result) {
                    (Some(_), _) => StepRun::Running,
                    (None, Some(result)) => StepRun::Done(result.clone()),
                    (None, None) => return None,
                };
                Some((*id, run))
            })
            .collect()
    }
}

impl Workspace {
    /// Runs a step of the suite shown on its own, with the variables of the
    /// suite's last run (its data row with the extracted values on top).
    pub(in crate::app) fn run_single_step(
        &mut self,
        step_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(suite_id) = self.current_test_suite() else {
            return;
        };
        let runs = &self.test_runs;
        if runs.is_running(suite_id) || runs.single_steps.is_running(suite_id, step_id) {
            return;
        }
        self.flush_pending_edits(cx);
        let suites = self.test_suites.read(cx);
        let Some(SuiteKind::Api(suite)) = suites.get(suite_id).map(|s| &s.kind) else {
            return;
        };
        let Some((index, step)) = suite
            .steps
            .iter()
            .enumerate()
            .find(|(_, step)| step.id == step_id)
        else {
            return;
        };
        let step = step.clone();
        let client = match self.client.get() {
            Ok(client) => client,
            Err(error) => return show_error("Couldn't run the step", error, window, cx),
        };
        let variables = self
            .test_runs
            .progress(suite_id)
            .and_then(|progress| progress.summary().map(RunSummary::step_variables))
            .unwrap_or_default();
        let context = self.test_run_context(cx);
        let (handle, result) = spawn_single_step(client, step, index, context, variables);
        let task = cx.spawn(async move |this, cx| {
            let result = result.await.ok();
            this.update(cx, |this, cx| {
                this.single_step_finished(suite_id, step_id, result, cx)
            })
            .ok();
        });
        let step = SingleStep {
            handle: Some(handle),
            result: None,
            _task: task,
        };
        let steps = self.test_runs.single_steps.by_suite.entry(suite_id);
        steps.or_default().insert(step_id, step);
        self.sync_test_run(cx);
    }

    fn single_step_finished(
        &mut self,
        suite_id: Uuid,
        step_id: Uuid,
        result: Option<StepResult>,
        cx: &mut Context<Self>,
    ) {
        let Some(step) = self
            .test_runs
            .single_steps
            .by_suite
            .get_mut(&suite_id)
            .and_then(|steps| steps.get_mut(&step_id))
        else {
            return;
        };
        step.handle = None;
        step.result = result.map(Arc::new);
        if self.test_suite_view.read(cx).id() == Some(suite_id) {
            self.sync_test_run(cx);
        }
    }
}
