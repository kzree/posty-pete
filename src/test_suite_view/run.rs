use domain::test_suite::{StepProgress, StepState, Tally, duration_text};
use gpui::{
    AnyElement, App, Context, Div, Hsla, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, Stateful, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder as _,
    px,
};
use gpui_component::{
    ActiveTheme, Disableable, Icon, IconName, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    spinner::Spinner,
};

use super::{
    SuiteBody, TestSuiteView, TestSuiteViewEvent,
    api::step_result::{DetailsTab, state_word},
    load::LoadPage,
};

/// What the header's run button does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum RunButton {
    Run,
    Stop,
    /// Stop was pressed and the run hasn't ended yet.
    Stopping,
    /// With the reason it's disabled.
    Disabled(SharedString),
}

impl TestSuiteView {
    /// Saves the pending edits and asks to run the suite as shown.
    pub fn run(&mut self, cx: &mut Context<Self>) {
        if self.run_button() != RunButton::Run {
            return;
        }
        self.emit_pending(cx);
        self.show_details_tab(DetailsTab::Result, cx);
        cx.emit(TestSuiteViewEvent::Run);
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if self.run_button() == RunButton::Stop {
            cx.emit(TestSuiteViewEvent::Stop);
        }
    }

    /// Whether the shown suite's run was asked to stop; it shows until the
    /// run ends.
    pub fn set_stopping(&mut self, stopping: bool, cx: &mut Context<Self>) {
        if self.stopping != stopping {
            self.stopping = stopping;
            cx.notify();
        }
    }

    pub fn is_running(&self) -> bool {
        match &self.body {
            SuiteBody::Api(page) => page.is_running(),
            SuiteBody::Load(page) => page.is_running(),
        }
    }

    /// Whether the suite shown has steps or endpoints to run.
    pub fn can_run(&self) -> bool {
        self.draft.as_deref().is_some_and(|suite| {
            suite.api().is_some_and(|api| !api.steps.is_empty())
                || suite.load().is_some_and(|load| !load.endpoints.is_empty())
        })
    }

    /// Whether the suite shown can start a run now: it has something to run
    /// and isn't a load test waiting for another one to end.
    pub fn can_start(&self) -> bool {
        self.can_run() && self.blocking_load_run().is_none()
    }

    /// The name of the load test running, when it isn't this one; only one
    /// load test runs at a time.
    pub fn set_other_load_run(&mut self, name: Option<SharedString>, cx: &mut Context<Self>) {
        if self.other_load_run != name {
            self.other_load_run = name;
            cx.notify();
        }
    }

    fn blocking_load_run(&self) -> Option<&SharedString> {
        match self.body {
            SuiteBody::Load(_) => self.other_load_run.as_ref(),
            SuiteBody::Api(_) => None,
        }
    }

    pub(super) fn run_button(&self) -> RunButton {
        match &self.body {
            _ if self.is_running() && self.stopping => RunButton::Stopping,
            _ if self.is_running() => RunButton::Stop,
            SuiteBody::Load(_) if !self.can_run() => {
                RunButton::Disabled(LoadPage::RUN_DISABLED.into())
            }
            _ if !self.can_run() => RunButton::Disabled("Add a step to run the suite".into()),
            _ => match self.blocking_load_run() {
                Some(name) => RunButton::Disabled(load_running_text(name)),
                None => RunButton::Run,
            },
        }
    }

    pub(super) fn render_run_button(&self, cx: &mut Context<Self>) -> Button {
        let button = Button::new("test-suite-run").small();
        match self.run_button() {
            RunButton::Stop => button
                .outline()
                .icon(IconName::Square)
                .label("Stop")
                .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
            RunButton::Stopping => button
                .outline()
                .icon(IconName::Square)
                .label("Stopping…")
                .loading(true),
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
}

fn load_running_text(name: &str) -> SharedString {
    format!("“{name}” is running. Only one load test runs at a time.").into()
}

/// The run's state, counts and time, above its steps.
pub(super) fn summary_bar(
    icon: AnyElement,
    status: SharedString,
    tally: Option<Tally>,
    duration: Option<String>,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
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
        .when_some(tally, |this, tally| this.child(tally_text(tally, cx)))
        .children(duration.map(|d| div().text_color(muted).child(d)))
}

/// "‹ Iteration 2 of 6 ›": `shown` and `last` (the last one that can be
/// shown) are 0-based. `None` for a single iteration.
pub(super) fn iteration_switcher(
    shown: usize,
    last: usize,
    iterations: usize,
    show: fn(&mut TestSuiteView, usize, &mut Context<TestSuiteView>),
    cx: &mut Context<TestSuiteView>,
) -> Option<AnyElement> {
    if iterations < 2 {
        return None;
    }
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
                    .on_click(
                        cx.listener(move |this, _, _, cx| show(this, shown.saturating_sub(1), cx)),
                    ),
            )
            .child(iteration_text(shown, iterations))
            .child(
                Button::new("test-suite-next-iteration")
                    .ghost()
                    .xsmall()
                    .icon(IconName::ChevronRight)
                    .tooltip("Next iteration")
                    .disabled(shown >= last)
                    .on_click(cx.listener(move |this, _, _, cx| show(this, shown + 1, cx))),
            )
            .into_any_element(),
    )
}

fn iteration_text(shown: usize, iterations: usize) -> SharedString {
    format!("Iteration {} of {iterations}", shown + 1).into()
}

pub(super) fn tally_text(tally: Tally, cx: &App) -> Div {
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

/// The icon and color of a step's or check's state.
pub(super) fn state_look(state: StepState, cx: &App) -> (IconName, Hsla) {
    let theme = cx.theme();
    match state {
        StepState::Passed => (IconName::CircleCheck, theme.success),
        StepState::Failed => (IconName::CircleX, theme.danger),
        StepState::Error => (IconName::CircleAlert, theme.danger),
        StepState::Skipped => (IconName::Ban, theme.muted_foreground),
    }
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
            let (name, color) = state_look(state, cx);
            let label = match state {
                StepState::Skipped => state_word(state).into(),
                _ => format!("{} · {}", state_word(state), duration_text(elapsed)).into(),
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
