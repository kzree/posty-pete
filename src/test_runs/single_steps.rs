use std::{collections::HashMap, sync::Arc};

use domain::test_suite::{RunHandle, StepResult, StepRun};
use gpui::Task;
use uuid::Uuid;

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
    pub(super) fn is_running(&self, suite_id: Uuid, step_id: Uuid) -> bool {
        self.by_suite
            .get(&suite_id)
            .and_then(|steps| steps.get(&step_id))
            .is_some_and(|step| step.handle.is_some())
    }

    pub(super) fn insert(
        &mut self,
        suite_id: Uuid,
        step_id: Uuid,
        handle: RunHandle,
        task: Task<()>,
    ) {
        let step = SingleStep {
            handle: Some(handle),
            result: None,
            _task: task,
        };
        let steps = self.by_suite.entry(suite_id).or_default();
        steps.insert(step_id, step);
    }

    /// Stores the step's result; `false` if the step was forgotten.
    pub(super) fn finish(
        &mut self,
        suite_id: Uuid,
        step_id: Uuid,
        result: Option<StepResult>,
    ) -> bool {
        let Some(step) = self
            .by_suite
            .get_mut(&suite_id)
            .and_then(|steps| steps.get_mut(&step_id))
        else {
            return false;
        };
        step.handle = None;
        step.result = result.map(Arc::new);
        true
    }

    /// Stops and forgets the suite's steps.
    pub(super) fn forget_suite(&mut self, suite_id: Uuid) {
        self.by_suite.remove(&suite_id);
    }

    pub(super) fn retain_suites(&mut self, keep: impl Fn(Uuid) -> bool) {
        self.by_suite.retain(|id, _| keep(*id));
    }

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
