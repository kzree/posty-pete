use std::{collections::HashMap, sync::Arc};

use domain::test_suite::{RunPhase, RunProgress, StepProgress, StepRun, duration_text};
use gpui::{AnyElement, Context, IntoElement, SharedString, Styled};
use gpui_component::{ActiveTheme, Icon, IconName, Sizable, spinner::Spinner};
use uuid::Uuid;

use super::{ApiPage, step_result::ShownResult};
use crate::test_suite_view::{
    TestSuiteView, TestSuiteViewEvent,
    run::{iteration_switcher, summary_bar},
};

/// The run whose results the steps list and result pane show: the suite's
/// own, with its steps run on their own, or a past one, read-only.
#[derive(Clone, Copy)]
pub(in crate::test_suite_view) struct ShownRun<'a> {
    run: Option<&'a RunProgress>,
    /// The iteration (0-based) whose results show.
    iteration: usize,
    /// `None` for a past run.
    step_runs: Option<&'a HashMap<Uuid, StepRun>>,
}

impl<'a> ShownRun<'a> {
    pub(in crate::test_suite_view) fn past(run: &'a RunProgress, iteration: usize) -> Self {
        Self {
            run: Some(run),
            iteration: iteration.min(run.current_iteration()),
            step_runs: None,
        }
    }

    /// A past run: no editing, no running steps.
    pub(in crate::test_suite_view) fn read_only(&self) -> bool {
        self.step_runs.is_none()
    }

    /// The step's latest result: from running it on its own since the last
    /// run started, or else from the run's shown iteration.
    pub(in crate::test_suite_view) fn result(&self, step_id: Uuid) -> Option<ShownResult> {
        match self.step_runs.and_then(|runs| runs.get(&step_id)) {
            Some(StepRun::Running) => return Some(ShownResult::Running),
            Some(StepRun::Done(result)) => return Some(ShownResult::Single(result.clone())),
            None => {}
        }
        let run = self.run?;
        Some(ShownResult::Run {
            result: run.result(self.iteration, step_id)?.clone(),
            iteration: self.iteration,
            iterations: run.iterations(),
        })
    }

    /// The step's state in the shown iteration, or of its run on its own.
    pub(in crate::test_suite_view) fn progress(&self, step_id: Uuid) -> Option<StepProgress> {
        match self.step_runs.and_then(|runs| runs.get(&step_id)) {
            Some(StepRun::Running) => Some(StepProgress::Running),
            Some(StepRun::Done(result)) => Some(StepProgress::Done {
                state: result.state,
                elapsed: result.elapsed,
            }),
            None => self.run?.step(self.iteration, step_id),
        }
    }

    /// "‹ Iteration 2 of 6 ›", for runs with more than one iteration.
    pub(in crate::test_suite_view) fn switcher(
        &self,
        cx: &mut Context<TestSuiteView>,
    ) -> Option<AnyElement> {
        let run = self.run?;
        let show: fn(&mut TestSuiteView, usize, &mut Context<TestSuiteView>) = if self.read_only() {
            TestSuiteView::show_past_iteration
        } else {
            TestSuiteView::show_iteration
        };
        iteration_switcher(
            self.iteration,
            run.current_iteration(),
            run.iterations(),
            show,
            cx,
        )
    }
}

impl ApiPage {
    pub(in crate::test_suite_view) fn is_running(&self) -> bool {
        self.run.as_ref().is_some_and(|run| run.is_running())
    }

    /// The iteration whose results the steps show.
    pub(in crate::test_suite_view) fn shown_iteration(&self) -> usize {
        let Some(run) = &self.run else {
            return 0;
        };
        let latest = run.current_iteration();
        self.shown_iteration.unwrap_or(latest).min(latest)
    }

    pub(in crate::test_suite_view) fn shown_run(&self) -> ShownRun<'_> {
        ShownRun {
            run: self.run.as_deref(),
            iteration: self.shown_iteration(),
            step_runs: Some(&self.step_runs),
        }
    }
}

impl TestSuiteView {
    /// The shown suite's current or last run.
    pub fn set_run(&mut self, run: Option<Arc<RunProgress>>, cx: &mut Context<Self>) {
        let Some(page) = self.body.api_mut() else {
            return;
        };
        // A new run follows its latest iteration.
        if run.as_ref().is_some_and(|run| run.iterations() == 0) {
            page.shown_iteration = None;
        }
        page.run = run;
        cx.notify();
    }

    /// Shows the results of `iteration` (0-based) of the run.
    pub fn show_iteration(&mut self, iteration: usize, cx: &mut Context<Self>) {
        let Some(page) = self.body.api_mut() else {
            return;
        };
        let Some(run) = &page.run else {
            return;
        };
        if iteration < run.iterations() && page.shown_iteration != Some(iteration) {
            page.shown_iteration = Some(iteration);
            cx.emit(TestSuiteViewEvent::ShowIteration(Some(iteration)));
            cx.notify();
        }
    }

    pub fn is_running(&self) -> bool {
        self.body.api().is_some_and(ApiPage::is_running)
    }

    /// Whether the suite shown is an API suite with steps to run.
    pub fn can_run(&self) -> bool {
        self.draft
            .as_deref()
            .and_then(|suite| suite.api())
            .is_some_and(|api| !api.steps.is_empty())
    }

    pub(in crate::test_suite_view) fn render_run_summary(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let run = self.body.api()?.run.as_ref()?;
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let (icon, status): (AnyElement, SharedString) = match run.phase() {
            RunPhase::Running => (
                Spinner::new().xsmall().color(muted).into_any_element(),
                "Running".into(),
            ),
            RunPhase::Finished => (
                Icon::new(IconName::CircleCheck)
                    .xsmall()
                    .text_color(muted)
                    .into_any_element(),
                "Finished".into(),
            ),
            RunPhase::Cancelled => (
                Icon::new(IconName::Ban)
                    .xsmall()
                    .text_color(muted)
                    .into_any_element(),
                "Stopped".into(),
            ),
            RunPhase::DataFileFailed(error) => (
                Icon::new(IconName::TriangleAlert)
                    .xsmall()
                    .text_color(danger)
                    .into_any_element(),
                error.clone().into(),
            ),
        };
        let started = !matches!(run.phase(), RunPhase::DataFileFailed(_));
        let duration = run.summary().map(|s| duration_text(s.duration));
        Some(
            summary_bar(icon, status, started.then(|| run.tally()), duration, cx)
                .into_any_element(),
        )
    }
}
