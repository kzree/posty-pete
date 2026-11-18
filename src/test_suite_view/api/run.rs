use std::sync::Arc;

use domain::test_suite::{RunPhase, RunProgress, duration_text};
use gpui::{AnyElement, Context, IntoElement, SharedString, Styled};
use gpui_component::{ActiveTheme, Icon, IconName, Sizable, spinner::Spinner};

use super::ApiPage;
use crate::test_suite_view::{
    TestSuiteView, TestSuiteViewEvent,
    run::{iteration_switcher, summary_bar},
};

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
                error.to_string().into(),
            ),
        };
        let started = !matches!(run.phase(), RunPhase::DataFileFailed(_));
        let duration = run.summary().map(|s| duration_text(s.duration));
        Some(
            summary_bar(icon, status, started.then(|| run.tally()), duration, cx)
                .into_any_element(),
        )
    }

    /// "‹ Iteration 2 of 6 ›", for runs with more than one iteration.
    pub(in crate::test_suite_view) fn render_iteration_switcher(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let page = self.body.api()?;
        let run = page.run.as_ref()?;
        iteration_switcher(
            page.shown_iteration(),
            run.current_iteration(),
            run.iterations(),
            Self::show_iteration,
            cx,
        )
    }
}
