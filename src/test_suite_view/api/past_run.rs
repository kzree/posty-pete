//! A saved run of an API suite, shown read-only through the steps list and
//! result pane of the live run.

use std::time::Duration;

use domain::test_suite::{
    ApiRunRecord, RunOutcome, RunProgress, StepProgress, StepState, TestRunRecord, duration_text,
};
use gpui::{AnyElement, Context, IntoElement, ParentElement, SharedString, Styled, div};
use gpui_component::{ActiveTheme, Icon, Sizable, v_flex};
use uuid::Uuid;

use super::{ApiPage, run::ShownRun, step_details::render::details_pane, steps::render_past_row};
use crate::test_suite_view::{
    TestSuiteView,
    run::summary_bar,
    runs::{OpenedRun, outcome_look, outcome_word},
};

/// A step of a past run, as its steps list shows it.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::test_suite_view) struct PastStep {
    pub(in crate::test_suite_view) id: Uuid,
    pub(in crate::test_suite_view) name: SharedString,
    pub(in crate::test_suite_view) progress: Option<StepProgress>,
}

impl TestSuiteView {
    /// The opened run's steps in its shown iteration, and the step whose
    /// result shows: the one selected, or else the first that didn't pass.
    pub(in crate::test_suite_view) fn past_steps(
        &self,
        opened: &OpenedRun,
        run: &RunProgress,
    ) -> (Vec<PastStep>, Option<Uuid>) {
        let shown = ShownRun::past(run, opened.iteration);
        let steps = past_steps(run, shown, |id| self.row(id).map(|row| row.name));
        let selected = opened
            .selected_step
            .filter(|id| steps.iter().any(|step| step.id == *id));
        let first_not_passed = || {
            steps
                .iter()
                .find(|step| {
                    !matches!(
                        step.progress,
                        Some(StepProgress::Done {
                            state: StepState::Passed | StepState::Skipped,
                            ..
                        })
                    )
                })
                .or(steps.first())
                .map(|step| step.id)
        };
        let shown_step = selected.or_else(first_not_passed);
        (steps, shown_step)
    }

    pub(in crate::test_suite_view) fn render_api_past_run(
        &self,
        record: &TestRunRecord,
        api: &ApiRunRecord,
        run: &RunProgress,
        opened: &OpenedRun,
        page: &ApiPage,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let shown = ShownRun::past(run, opened.iteration);
        let (steps, shown_step) = self.past_steps(opened, run);
        let rows = steps
            .iter()
            .enumerate()
            .map(|(index, step)| {
                let selected = shown_step == Some(step.id);
                render_past_row(
                    index,
                    step.id,
                    step.name.clone(),
                    selected,
                    step.progress,
                    cx,
                )
            })
            .collect();
        let list = self.render_steps_list(
            shown,
            rows,
            Vec::new(),
            "The run didn't get to any steps.",
            cx,
        );
        let result = shown_step
            .and_then(|id| steps.iter().find(|step| step.id == id))
            .map(|step| {
                details_pane(cx)
                    .child(self.render_details_header(step.id, step.name.clone(), true, page, cx))
                    .child(self.render_result(step.id, shown, page, cx))
            });
        v_flex()
            .flex_1()
            .min_h_0()
            .child(past_summary(record, api, cx))
            .children(
                kept_iterations_note(api)
                    .map(|note| div().mx_4().mb_2().text_xs().text_color(muted).child(note)),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(list)
                    .children(result),
            )
            .into_any_element()
    }
}

/// The run's outcome, counts and time.
fn past_summary(
    record: &TestRunRecord,
    api: &ApiRunRecord,
    cx: &mut Context<TestSuiteView>,
) -> impl IntoElement {
    let (icon, color) = outcome_look(record.outcome, cx);
    let status: SharedString = match (&api.data_file_error, record.outcome) {
        (Some(error), RunOutcome::Error) => error.clone().into(),
        _ => outcome_word(record.outcome).into(),
    };
    let started = record.outcome != RunOutcome::Error;
    summary_bar(
        Icon::new(icon)
            .xsmall()
            .text_color(color)
            .into_any_element(),
        status,
        started.then_some(api.tally),
        started.then(|| duration_text(Duration::from_millis(api.duration_ms))),
        cx,
    )
}

/// The run's steps in order, named as it recorded them, or as they're
/// named now if it never got to them; those also gone from the suite are
/// left out.
fn past_steps(
    run: &RunProgress,
    shown: ShownRun,
    current_name: impl Fn(Uuid) -> Option<SharedString>,
) -> Vec<PastStep> {
    run.step_ids()
        .iter()
        .filter_map(|&id| {
            let name = run
                .step_name(id)
                .map(|name| SharedString::from(name.to_owned()))
                .or_else(|| current_name(id))?;
            Some(PastStep {
                id,
                name,
                progress: shown.progress(id),
            })
        })
        .collect()
}

/// Why some iterations of a run have no step details, if some don't.
fn kept_iterations_note(record: &ApiRunRecord) -> Option<String> {
    (record.iterations > record.results.len()).then(|| {
        format!(
            "Step results are kept for the first {} of {} iterations.",
            record.results.len(),
            record.iterations
        )
    })
}

#[cfg(test)]
mod tests {
    use domain::test_suite::{
        MAX_STORED_ITERATIONS, Tally,
        test_support::{STEP_ELAPSED, stored_result},
    };

    use super::*;

    #[test]
    fn past_steps_follow_the_runs_steps() {
        let (a, b, gone) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let record = ApiRunRecord {
            tally: Tally::default(),
            duration_ms: 30,
            step_ids: vec![a, b, gone],
            iterations: 1,
            results: vec![vec![stored_result(a, "Login", StepState::Failed)]],
            data_file_error: None,
        };
        let run = RunProgress::from_record(RunOutcome::Cancelled, &record);
        let shown = ShownRun::past(&run, 0);
        let steps = past_steps(&run, shown, |id| (id == b).then(|| "Get user".into()));
        assert_eq!(
            steps,
            [
                PastStep {
                    id: a,
                    name: "Login".into(),
                    progress: Some(StepProgress::Done {
                        state: StepState::Failed,
                        elapsed: STEP_ELAPSED,
                    }),
                },
                PastStep {
                    id: b,
                    name: "Get user".into(),
                    progress: Some(StepProgress::NotRun),
                },
            ]
        );
    }

    #[test]
    fn runs_past_the_kept_iterations_say_so() {
        let mut record = ApiRunRecord {
            iterations: 250,
            results: vec![Vec::new(); MAX_STORED_ITERATIONS],
            ..ApiRunRecord::default()
        };
        assert_eq!(
            kept_iterations_note(&record).as_deref(),
            Some("Step results are kept for the first 100 of 250 iterations.")
        );
        record.iterations = 100;
        assert_eq!(kept_iterations_note(&record), None);
    }
}
