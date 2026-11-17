use std::sync::Arc;

use domain::test_suite::{
    RunPhase, RunProgress, StepProgress, StepState, SuiteKind, Tally, duration_text,
};
use gpui::{
    AnyElement, App, Context, Hsla, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme, Disableable, Icon, IconName, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    spinner::Spinner,
};
use uuid::Uuid;

use super::{TestSuiteView, TestSuiteViewEvent};

/// What the header's run button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RunButton {
    Run,
    Stop,
    /// With the reason it's disabled.
    Disabled(&'static str),
}

impl TestSuiteView {
    /// Saves the pending edits and asks to run the suite as shown.
    pub fn run(&mut self, cx: &mut Context<Self>) {
        if self.run_button() != RunButton::Run {
            return;
        }
        self.emit_pending(cx);
        cx.emit(TestSuiteViewEvent::Run);
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if self.is_running() {
            cx.emit(TestSuiteViewEvent::Stop);
        }
    }

    /// The shown suite's current or last run.
    pub fn set_run(&mut self, run: Option<Arc<RunProgress>>, cx: &mut Context<Self>) {
        // A new run follows its latest iteration.
        if run.as_ref().is_some_and(|run| run.iterations() == 0) {
            self.shown_iteration = None;
        }
        self.run = run;
        cx.notify();
    }

    /// Shows the results of `iteration` (0-based) of the run.
    pub fn show_iteration(&mut self, iteration: usize, cx: &mut Context<Self>) {
        let Some(run) = &self.run else {
            return;
        };
        if iteration < run.iterations() {
            self.shown_iteration = Some(iteration);
            cx.notify();
        }
    }

    pub fn is_running(&self) -> bool {
        self.run.as_ref().is_some_and(|run| run.is_running())
    }

    /// Whether the suite shown is an API suite with steps to run.
    pub fn can_run(&self) -> bool {
        matches!(
            self.draft.as_deref().map(|suite| &suite.kind),
            Some(SuiteKind::Api(api)) if !api.steps.is_empty()
        )
    }

    pub(super) fn run_button(&self) -> RunButton {
        match self.draft.as_deref().map(|suite| &suite.kind) {
            Some(SuiteKind::Load(_)) => {
                RunButton::Disabled("Running load tests comes in a later version")
            }
            _ if self.is_running() => RunButton::Stop,
            _ if !self.can_run() => RunButton::Disabled("Add a step to run the suite"),
            _ => RunButton::Run,
        }
    }

    /// The iteration whose results the steps show.
    pub(super) fn shown_iteration(&self) -> usize {
        let Some(run) = &self.run else {
            return 0;
        };
        let latest = run.current_iteration();
        self.shown_iteration.unwrap_or(latest).min(latest)
    }

    /// The step's state in the shown iteration; `None` without a run or
    /// for a step added since it started.
    pub(super) fn step_progress(&self, step_id: Uuid) -> Option<StepProgress> {
        self.run.as_ref()?.step(self.shown_iteration(), step_id)
    }

    pub(super) fn render_run_button(&self, cx: &mut Context<Self>) -> Button {
        let button = Button::new("test-suite-run").small();
        match self.run_button() {
            RunButton::Stop => button
                .outline()
                .icon(IconName::Square)
                .label("Stop")
                .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
            RunButton::Run => button
                .primary()
                .icon(IconName::Play)
                .label("Run")
                .on_click(cx.listener(|this, _, _, cx| this.run(cx))),
            RunButton::Disabled(reason) => button
                .primary()
                .icon(IconName::Play)
                .label("Run")
                .tooltip(reason)
                .disabled(true),
        }
    }

    pub(super) fn render_run_summary(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let run = self.run.as_ref()?;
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
            h_flex()
                .id("test-suite-run-summary")
                .role(Role::Status)
                .aria_label("Run summary")
                .mx_4()
                .mb_2()
                .px_3()
                .py_1p5()
                .gap_3()
                .flex_wrap()
                .text_sm()
                .rounded(theme.radius)
                .bg(theme.muted)
                .child(h_flex().gap_1p5().child(icon).child(status))
                .when_some(started.then(|| run.tally()), |this, tally| {
                    this.child(tally_text(tally, cx))
                })
                .children(duration.map(|d| div().text_color(muted).child(d)))
                .into_any_element(),
        )
    }

    /// "‹ Iteration 2 of 6 ›", for runs with more than one iteration.
    pub(super) fn render_iteration_switcher(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let iterations = self.run.as_ref()?.iterations();
        if iterations < 2 {
            return None;
        }
        let shown = self.shown_iteration();
        let latest = self.run.as_ref()?.current_iteration();
        Some(
            h_flex()
                .gap_1()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(
                    Button::new("test-suite-previous-iteration")
                        .ghost()
                        .xsmall()
                        .icon(IconName::ChevronLeft)
                        .tooltip("Previous iteration")
                        .disabled(shown == 0)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.show_iteration(shown.saturating_sub(1), cx)
                        })),
                )
                .child(iteration_text(shown, iterations))
                .child(
                    Button::new("test-suite-next-iteration")
                        .ghost()
                        .xsmall()
                        .icon(IconName::ChevronRight)
                        .tooltip("Next iteration")
                        .disabled(shown >= latest)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.show_iteration(shown + 1, cx)),
                        ),
                )
                .into_any_element(),
        )
    }
}

fn iteration_text(shown: usize, iterations: usize) -> SharedString {
    format!("Iteration {} of {iterations}", shown + 1).into()
}

fn tally_text(tally: Tally, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let failed_color = if tally.failed > 0 {
        theme.danger
    } else {
        theme.muted_foreground
    };
    h_flex()
        .gap_3()
        .child(format!("{} passed", tally.passed))
        .child(
            div()
                .text_color(failed_color)
                .child(format!("{} failed", tally.failed)),
        )
        .child(
            div()
                .text_color(theme.muted_foreground)
                .child(format!("{} skipped", tally.skipped)),
        )
}

/// A step row's state: an icon and a word, with the time once it ran.
pub(super) fn step_status(progress: StepProgress, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let icon = |name: IconName, color: Hsla| {
        Icon::new(name)
            .xsmall()
            .text_color(color)
            .into_any_element()
    };
    let (icon, label, color): (AnyElement, SharedString, Hsla) = match progress {
        StepProgress::Queued => (icon(IconName::Dash, muted), "Queued".into(), muted),
        StepProgress::Running => (
            Spinner::new().xsmall().color(muted).into_any_element(),
            "Running".into(),
            muted,
        ),
        StepProgress::NotRun => (icon(IconName::Minus, muted), "Not run".into(), muted),
        StepProgress::Done { state, elapsed } => {
            let (name, word, color) = match state {
                StepState::Passed => (IconName::CircleCheck, "Passed", theme.success),
                StepState::Failed => (IconName::CircleX, "Failed", theme.danger),
                StepState::Error => (IconName::CircleAlert, "Error", theme.danger),
                StepState::Skipped => (IconName::Ban, "Skipped", muted),
            };
            let label = match state {
                StepState::Skipped => word.into(),
                _ => format!("{word} · {}", duration_text(elapsed)).into(),
            };
            (icon(name, color), label, color)
        }
    };
    h_flex()
        .flex_none()
        .min_w(px(112.))
        .gap_1()
        .text_xs()
        .text_color(color)
        .child(icon)
        .child(label)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iterations_are_counted_from_one() {
        assert_eq!(iteration_text(1, 6), "Iteration 2 of 6");
    }
}
