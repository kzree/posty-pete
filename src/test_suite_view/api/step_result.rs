use std::{collections::HashMap, sync::Arc};

use domain::test_suite::{
    PREVIEW_ITERATIONS, StepProgress, StepResult, StepRun, StepState, duration_text,
};
use gpui::{AppContext as _, Context, Entity, SharedString, Window};
use gpui_component::input::EditorState;
use uuid::Uuid;

use crate::test_suite_view::{TestSuiteView, TestSuiteViewEvent};
use crate::{settings::AppSettings, ui::response_parts::editor_language};

pub(in crate::test_suite_view) mod render;

/// What the step details pane shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetailsTab {
    Setup,
    Result,
}

impl DetailsTab {
    pub(in crate::test_suite_view) const ALL: [Self; 2] = [Self::Setup, Self::Result];

    pub(in crate::test_suite_view) fn label(self) -> &'static str {
        match self {
            Self::Setup => "Setup",
            Self::Result => "Result",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResponseTab {
    Body,
    Headers,
}

impl ResponseTab {
    pub(in crate::test_suite_view) const ALL: [Self; 2] = [Self::Body, Self::Headers];
}

/// The result tab's state.
pub(in crate::test_suite_view) struct ResultPane {
    pub(in crate::test_suite_view) tab: DetailsTab,
    pub(in crate::test_suite_view) response_tab: ResponseTab,
    /// The response body of the result shown.
    pub(in crate::test_suite_view) body: Entity<EditorState>,
    /// The result whose body `body` holds.
    body_of: Option<Arc<StepResult>>,
}

impl ResultPane {
    pub(in crate::test_suite_view) fn new(
        window: &mut Window,
        cx: &mut Context<TestSuiteView>,
    ) -> Self {
        let wrap = AppSettings::get(cx).appearance.wrap_responses;
        let body = cx.new(|cx| EditorState::new(window, cx).soft_wrap(wrap));
        Self {
            tab: DetailsTab::Setup,
            response_tab: ResponseTab::Body,
            body,
            body_of: None,
        }
    }
}

/// The result a step shows.
#[derive(Clone, Debug)]
pub(in crate::test_suite_view) enum ShownResult {
    /// The step is running on its own.
    Running,
    /// From running the step on its own.
    Single(Arc<StepResult>),
    /// From the suite's run, in the shown iteration (0-based) of
    /// `iterations`.
    Run {
        result: Arc<StepResult>,
        iteration: usize,
        iterations: usize,
    },
}

impl ShownResult {
    pub(in crate::test_suite_view) fn result(&self) -> Option<&Arc<StepResult>> {
        match self {
            Self::Running => None,
            Self::Single(result) | Self::Run { result, .. } => Some(result),
        }
    }

    /// Where the result came from, e.g. "Iteration 2 of 3".
    pub(in crate::test_suite_view) fn source(&self) -> Option<SharedString> {
        match self {
            Self::Running => None,
            Self::Single(_) => Some("Run on its own".into()),
            Self::Run { iterations, .. } if *iterations < 2 => None,
            Self::Run {
                iteration,
                iterations,
                ..
            } => Some(format!("Iteration {} of {iterations}", iteration + 1).into()),
        }
    }
}

/// A step result as the result tab lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::test_suite_view) struct ResultRows {
    /// E.g. "Failed · 12 ms".
    pub headline: String,
    /// E.g. "1 of 3 checks failed".
    pub checks_summary: Option<String>,
    pub checks: Vec<CheckRow>,
    pub extractions: Vec<ExtractionRow>,
    pub error: Option<ErrorRow>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::test_suite_view) struct CheckRow {
    pub label: String,
    pub passed: bool,
    pub expected: String,
    pub actual: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::test_suite_view) struct ExtractionRow {
    pub label: String,
    /// The value, or why it couldn't be extracted.
    pub value: Result<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::test_suite_view) struct ErrorRow {
    pub message: String,
    pub hint: Option<String>,
}

pub(in crate::test_suite_view) fn state_word(state: StepState) -> &'static str {
    match state {
        StepState::Passed => "Passed",
        StepState::Failed => "Failed",
        StepState::Error => "Error",
        StepState::Skipped => "Skipped",
    }
}

fn shown_text(text: &str) -> String {
    if text.is_empty() {
        "(empty)".into()
    } else {
        text.to_owned()
    }
}

/// Why a run result has no body or headers to show, if they were dropped.
pub(in crate::test_suite_view) fn dropped_response_note(result: &StepResult) -> Option<String> {
    result
        .response
        .as_ref()
        .is_some_and(|response| response.dropped)
        .then(|| {
            format!(
                "Response not kept: only the latest {PREVIEW_ITERATIONS} iterations keep their \
                 body and headers."
            )
        })
}

pub(in crate::test_suite_view) fn result_rows(result: &StepResult) -> ResultRows {
    let headline = match result.state {
        StepState::Skipped => "Skipped: the step is turned off".to_owned(),
        state => format!("{} · {}", state_word(state), duration_text(result.elapsed)),
    };
    let failed = result.checks.iter().filter(|c| !c.result.passed).count();
    let total = result.checks.len();
    let checks_summary = match (total, failed) {
        (0, _) => None,
        (1, 0) => Some("The check passed".to_owned()),
        (_, 0) => Some(format!("All {total} checks passed")),
        (1, _) => Some("The check failed".to_owned()),
        (_, failed) => Some(format!("{failed} of {total} checks failed")),
    };
    ResultRows {
        headline,
        checks_summary,
        checks: result
            .checks
            .iter()
            .map(|outcome| CheckRow {
                label: outcome.label.clone(),
                passed: outcome.result.passed,
                expected: shown_text(&outcome.result.expected),
                actual: shown_text(&outcome.result.actual),
            })
            .collect(),
        extractions: result
            .extracted
            .iter()
            .map(|extracted| ExtractionRow {
                label: extracted.label.clone(),
                value: extracted
                    .value
                    .as_deref()
                    .map(shown_text)
                    .map_err(String::clone),
            })
            .collect(),
        error: result.error.as_ref().map(|error| ErrorRow {
            message: error.message.clone(),
            hint: error.hint.clone(),
        }),
    }
}

impl TestSuiteView {
    /// Hands the view the shown suite's steps run on their own, by step id.
    pub fn set_step_runs(&mut self, step_runs: HashMap<Uuid, StepRun>, cx: &mut Context<Self>) {
        if let Some(page) = self.body.api_mut() {
            page.step_runs = step_runs;
            cx.notify();
        }
    }

    /// Runs the step on its own with the variables of the suite's last run,
    /// and shows its result.
    pub fn run_step(&mut self, step_id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.run_step_disabled(step_id).is_some() {
            return;
        }
        self.emit_pending(cx);
        self.select_step(Some(step_id), window, cx);
        self.show_details_tab(DetailsTab::Result, cx);
        cx.emit(TestSuiteViewEvent::RunStep(step_id));
    }

    /// Why the step can't run on its own now, if it can't.
    pub(in crate::test_suite_view) fn run_step_disabled(
        &self,
        step_id: Uuid,
    ) -> Option<&'static str> {
        if self.step(step_id).is_none() {
            Some("The step was removed")
        } else if self.is_running() {
            Some("Wait for the suite's run to finish")
        } else if self
            .body
            .api()
            .is_some_and(|page| matches!(page.step_runs.get(&step_id), Some(StepRun::Running)))
        {
            Some("The step is running")
        } else {
            None
        }
    }

    pub fn show_details_tab(&mut self, tab: DetailsTab, cx: &mut Context<Self>) {
        if let Some(result) = self.body.api_mut().map(|page| &mut page.result)
            && result.tab != tab
        {
            result.tab = tab;
            cx.notify();
        }
    }

    pub fn show_response_tab(&mut self, tab: ResponseTab, cx: &mut Context<Self>) {
        if let Some(result) = self.body.api_mut().map(|page| &mut page.result)
            && result.response_tab != tab
        {
            result.response_tab = tab;
            cx.notify();
        }
    }

    #[cfg(test)]
    pub(in crate::test_suite_view) fn details_tab(&self) -> Option<DetailsTab> {
        self.body.api().map(|page| page.result.tab)
    }

    /// The step's latest result: from running it on its own since the last
    /// run started, or else from the run's shown iteration.
    pub(in crate::test_suite_view) fn shown_result(&self, step_id: Uuid) -> Option<ShownResult> {
        let page = self.body.api()?;
        match page.step_runs.get(&step_id) {
            Some(StepRun::Running) => return Some(ShownResult::Running),
            Some(StepRun::Done(result)) => return Some(ShownResult::Single(result.clone())),
            None => {}
        }
        let run = page.run.as_ref()?;
        let iteration = page.shown_iteration();
        Some(ShownResult::Run {
            result: run.result(iteration, step_id)?.clone(),
            iteration,
            iterations: run.iterations(),
        })
    }

    /// The step's state in the shown iteration, or of its run on its own.
    pub(in crate::test_suite_view) fn step_progress(&self, step_id: Uuid) -> Option<StepProgress> {
        let page = self.body.api()?;
        match page.step_runs.get(&step_id) {
            Some(StepRun::Running) => Some(StepProgress::Running),
            Some(StepRun::Done(result)) => Some(StepProgress::Done {
                state: result.state,
                elapsed: result.elapsed,
            }),
            None => page.run.as_ref()?.step(page.shown_iteration(), step_id),
        }
    }

    /// Keeps the response body editor holding the selected step's result.
    pub(in crate::test_suite_view) fn sync_result_body(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(selected) = self.body.api().map(|page| page.selected_step) else {
            return;
        };
        let shown = selected
            .and_then(|id| self.shown_result(id))
            .and_then(|shown| shown.result().cloned())
            .filter(|result| result.has_response_content());
        let Some(pane) = self.body.api_mut().map(|page| &mut page.result) else {
            return;
        };
        let same = match (&shown, &pane.body_of) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let (language, text) = shown
            .as_ref()
            .and_then(|result| result.response.as_ref())
            .map_or(("text", String::new()), |response| {
                (editor_language(response.body_format), response.body.clone())
            });
        let wrap = AppSettings::get(cx).appearance.wrap_responses;
        pane.body.update(cx, |state, cx| {
            state.set_soft_wrap(wrap, window, cx);
            state.set_highlighter(language, cx);
            state.set_value(text, window, cx);
        });
        pane.body_of = shown;
    }
}

#[cfg(test)]
mod tests {
    use domain::{
        send_error::SendError,
        test_suite::{
            CheckOutcome, CheckResult, ExtractedValue,
            test_support::{json_response, step, step_result},
        },
    };

    use super::*;

    fn result(state: StepState) -> StepResult {
        step_result(&step(), state)
    }

    fn outcome(label: &str, passed: bool, expected: &str, actual: &str) -> CheckOutcome {
        CheckOutcome {
            label: label.into(),
            result: CheckResult {
                passed,
                expected: expected.into(),
                actual: actual.into(),
            },
        }
    }

    #[test]
    fn checks_and_extractions_become_rows() {
        let mut failed = result(StepState::Failed);
        failed.checks = vec![
            outcome("Status is 2xx", true, "2xx", "201"),
            outcome("Header X-Id exists", false, "present", ""),
        ];
        failed.extracted = vec![
            ExtractedValue {
                label: "token ← $.token".into(),
                name: "token".into(),
                value: Ok("abc".into()),
            },
            ExtractedValue {
                label: "id ← $.id".into(),
                name: "id".into(),
                value: Err("$.id not found".into()),
            },
            ExtractedValue {
                label: "note ← $.note".into(),
                name: "note".into(),
                value: Ok(String::new()),
            },
        ];

        let rows = result_rows(&failed);

        assert_eq!(rows.headline, "Failed · 12 ms");
        assert_eq!(rows.checks_summary.as_deref(), Some("1 of 2 checks failed"));
        assert_eq!(
            rows.checks,
            [
                CheckRow {
                    label: "Status is 2xx".into(),
                    passed: true,
                    expected: "2xx".into(),
                    actual: "201".into(),
                },
                CheckRow {
                    label: "Header X-Id exists".into(),
                    passed: false,
                    expected: "present".into(),
                    actual: "(empty)".into(),
                },
            ]
        );
        assert_eq!(
            rows.extractions,
            [
                ExtractionRow {
                    label: "token ← $.token".into(),
                    value: Ok("abc".into()),
                },
                ExtractionRow {
                    label: "id ← $.id".into(),
                    value: Err("$.id not found".into()),
                },
                ExtractionRow {
                    label: "note ← $.note".into(),
                    value: Ok("(empty)".into()),
                },
            ]
        );
        assert_eq!(rows.error, None);
    }

    #[test]
    fn errors_and_skips_read_naturally() {
        let mut error = result(StepState::Error);
        error.error = Some(SendError {
            message: "Connection refused".into(),
            hint: Some("Is the server running?".into()),
        });
        let rows = result_rows(&error);
        assert_eq!(rows.headline, "Error · 12 ms");
        assert_eq!(rows.checks_summary, None);
        assert_eq!(
            rows.error,
            Some(ErrorRow {
                message: "Connection refused".into(),
                hint: Some("Is the server running?".into()),
            })
        );

        let skipped = result_rows(&result(StepState::Skipped));
        assert_eq!(skipped.headline, "Skipped: the step is turned off");
    }

    #[test]
    fn check_summaries_count_failures() {
        let summary = |outcomes: Vec<CheckOutcome>| {
            let mut r = result(StepState::Passed);
            r.checks = outcomes;
            result_rows(&r).checks_summary
        };
        let pass = || outcome("a", true, "", "");
        let fail = || outcome("b", false, "", "");
        assert_eq!(summary(vec![pass()]).as_deref(), Some("The check passed"));
        assert_eq!(summary(vec![fail()]).as_deref(), Some("The check failed"));
        assert_eq!(
            summary(vec![pass(), pass()]).as_deref(),
            Some("All 2 checks passed")
        );
        assert_eq!(
            summary(vec![fail(), fail(), pass()]).as_deref(),
            Some("2 of 3 checks failed")
        );
    }

    #[test]
    fn a_dropped_response_says_so() {
        let mut kept = result(StepState::Passed);
        kept.response = Some(json_response("{}"));
        assert_eq!(dropped_response_note(&kept), None);
        assert_eq!(dropped_response_note(&result(StepState::Error)), None);

        let dropped = kept.without_response_content();
        assert!(
            dropped_response_note(&dropped)
                .unwrap()
                .starts_with("Response not kept")
        );
    }
}
