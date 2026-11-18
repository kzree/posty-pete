use domain::test_suite::{
    PREVIEW_BODY_BYTES, ResponsePreview, StepProgress, StepResult, StepState,
};
use gpui::{
    AnyElement, App, Context, Div, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, Stateful, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder as _,
    relative,
};
use gpui_component::{
    ActiveTheme, Disableable, Icon, IconName, Sizable, StyledExt, button::Button, h_flex,
    input::Editor, scroll::ScrollableElement, spinner::Spinner, tab::TabBar, v_flex,
};
use uuid::Uuid;

use super::{
    CheckRow, DetailsTab, ExtractionRow, ResponseTab, ResultRows, ShownResult,
    dropped_response_note, result_rows,
};
use crate::{
    test_suite_view::{
        TestSuiteView,
        api::{ApiPage, run::ShownRun},
        run::state_look,
    },
    ui::{response_parts::headers_list, status_tag::status_tag},
};

const HISTORY_RESPONSE_NOTE: &str = "Response bodies and headers aren't kept in run history.";

fn truncated_note() -> String {
    format!("Showing the first {} KB", PREVIEW_BODY_BYTES / 1024)
}

impl TestSuiteView {
    /// The step's name, its "Run step" button and the Setup / Result tabs;
    /// just the name when `read_only`.
    pub(in crate::test_suite_view) fn render_details_header(
        &self,
        step_id: Uuid,
        name: SharedString,
        read_only: bool,
        page: &ApiPage,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let disabled = self.run_step_disabled(step_id);
        let run_step = (!read_only).then(|| {
            Button::new("test-suite-run-step")
                .outline()
                .xsmall()
                .icon(IconName::Play)
                .label("Run step")
                .tooltip(
                    disabled
                        .unwrap_or("Run this step with the variables from the suite's last run"),
                )
                .disabled(disabled.is_some())
                .on_click(
                    cx.listener(move |this, _, window, cx| this.run_step(step_id, window, cx)),
                )
        });
        let selected = DetailsTab::ALL
            .iter()
            .position(|tab| *tab == page.result.tab)
            .unwrap_or(0);
        v_flex()
            .flex_none()
            .child(
                h_flex()
                    .px_4()
                    .pt_2()
                    .when(read_only, |this| this.pb_2())
                    .gap_2()
                    .child(
                        div()
                            .id("test-suite-step-details-heading")
                            .role(Role::Heading)
                            .aria_level(2)
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_semibold()
                            .child(name),
                    )
                    .children(run_step),
            )
            .when(!read_only, |this| {
                this.child(
                    TabBar::new("test-suite-details-tabs")
                        .px_4()
                        .underline()
                        .small()
                        .selected_index(selected)
                        .on_click(cx.listener(|this, ix: &usize, _, cx| {
                            this.show_details_tab(DetailsTab::ALL[*ix], cx)
                        }))
                        .children(DetailsTab::ALL.map(DetailsTab::label)),
                )
            })
    }

    /// The step's result in `run`; a past run's says responses aren't kept.
    pub(in crate::test_suite_view) fn render_result(
        &self,
        step_id: Uuid,
        run: ShownRun,
        page: &ApiPage,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let message = |child: AnyElement| {
            div()
                .p_4()
                .text_sm()
                .text_color(muted)
                .child(child)
                .into_any_element()
        };
        let shown = run.result(step_id);
        let Some(result) = shown.as_ref().and_then(|shown| shown.result().cloned()) else {
            let running = || {
                h_flex()
                    .gap_1p5()
                    .child(Spinner::new().xsmall().color(muted))
                    .child("Running…")
                    .into_any_element()
            };
            return message(match (&shown, run.progress(step_id)) {
                (Some(ShownResult::Running), _) | (_, Some(StepProgress::Running)) => running(),
                (_, Some(StepProgress::Queued)) => "Queued".into_any_element(),
                (_, Some(StepProgress::NotRun)) => {
                    "The run stopped before this step.".into_any_element()
                }
                _ => "No result yet. Run the suite or this step to see one.".into_any_element(),
            });
        };
        let source = shown.as_ref().and_then(ShownResult::source);
        let status = result
            .response
            .as_ref()
            .map(|response| (response.status, response.status_text.clone().into()));
        let outcome = result_outcome(&result, source, status, cx);
        let Some(response) = result.response.as_ref().filter(|r| !r.dropped) else {
            let note = if run.read_only() {
                Some(HISTORY_RESPONSE_NOTE.to_owned())
            } else {
                dropped_response_note(&result)
            };
            return v_flex()
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .child(outcome)
                .children(
                    note.map(|note| div().px_4().pb_3().text_sm().text_color(muted).child(note)),
                )
                .into_any_element();
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex_none()
                    .max_h(relative(0.5))
                    .overflow_y_scrollbar()
                    .child(outcome),
            )
            .child(self.render_response(response, page, cx))
            .into_any_element()
    }

    fn render_response(
        &self,
        response: &ResponsePreview,
        page: &ApiPage,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let selected = ResponseTab::ALL
            .iter()
            .position(|tab| *tab == page.result.response_tab)
            .unwrap_or(0);
        let headers_label = format!("Headers ({})", response.headers.len());
        let content = match page.result.response_tab {
            ResponseTab::Body => div()
                .flex_1()
                .min_h_0()
                .p_2()
                .child(
                    Editor::new(&page.result.body)
                        .readonly(true)
                        .h(relative(1.)),
                )
                .into_any_element(),
            ResponseTab::Headers => div()
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .p_4()
                .child(headers_list(&response.headers, cx))
                .into_any_element(),
        };
        v_flex()
            .id("test-suite-step-response")
            .role(Role::Group)
            .aria_label("Response")
            .flex_1()
            .min_h_0()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                TabBar::new("test-suite-response-tabs")
                    .px_4()
                    .underline()
                    .small()
                    .selected_index(selected)
                    .on_click(cx.listener(|this, ix: &usize, _, cx| {
                        this.show_response_tab(ResponseTab::ALL[*ix], cx)
                    }))
                    .child("Body")
                    .child(headers_label)
                    .when(response.truncated, |this| {
                        this.suffix(div().text_xs().text_color(muted).child(truncated_note()))
                    }),
            )
            .child(content)
            .into_any_element()
    }
}

/// A result's headline, error, checks and extracted values. `status` is
/// the response's status code and its label.
fn result_outcome(
    result: &StepResult,
    source: Option<SharedString>,
    status: Option<(u16, SharedString)>,
    cx: &App,
) -> Stateful<Div> {
    let muted = cx.theme().muted_foreground;
    let rows = result_rows(result);
    v_flex()
        .id("test-suite-step-result")
        .role(Role::Group)
        .aria_label("Step result")
        .px_4()
        .py_3()
        .gap_3()
        .child(headline(result, &rows, source, status, cx))
        .children(rows.error.as_ref().map(|error| {
            v_flex()
                .gap_0p5()
                .text_sm()
                .child(
                    div()
                        .text_color(cx.theme().danger)
                        .child(error.message.clone()),
                )
                .children(
                    error
                        .hint
                        .clone()
                        .map(|hint| div().text_xs().text_color(muted).child(hint)),
                )
        }))
        .when(!rows.checks.is_empty(), |this| {
            this.child(section(
                "Checks",
                rows.checks_summary.clone(),
                rows.checks
                    .iter()
                    .enumerate()
                    .map(|(index, row)| check_row(index, row, cx))
                    .collect(),
                cx,
            ))
        })
        .when(!rows.extractions.is_empty(), |this| {
            this.child(section(
                "Extracted values",
                None,
                rows.extractions
                    .iter()
                    .enumerate()
                    .map(|(index, row)| extraction_row(index, row, cx))
                    .collect(),
                cx,
            ))
        })
}

/// The step's state, time, status and where the result came from.
fn headline(
    result: &StepResult,
    rows: &ResultRows,
    source: Option<SharedString>,
    status: Option<(u16, SharedString)>,
    cx: &App,
) -> impl IntoElement {
    let (icon, color) = state_look(result.state, cx);
    let muted = cx.theme().muted_foreground;
    h_flex()
        .gap_2()
        .flex_wrap()
        .text_sm()
        .child(
            h_flex()
                .gap_1p5()
                .text_color(color)
                .child(Icon::new(icon).xsmall())
                .child(rows.headline.clone()),
        )
        .children(status.map(|(code, label)| status_tag(code, label)))
        .children(source.map(|source| div().text_xs().text_color(muted).child(source)))
}

fn section(
    title: &'static str,
    summary: Option<String>,
    rows: Vec<AnyElement>,
    cx: &App,
) -> impl IntoElement {
    v_flex()
        .gap_1p5()
        .child(
            h_flex()
                .gap_2()
                .child(
                    div()
                        .id(SharedString::from(format!("test-suite-result-{title}")))
                        .role(Role::Heading)
                        .aria_level(3)
                        .text_sm()
                        .font_semibold()
                        .child(title),
                )
                .children(summary.map(|summary| {
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(summary)
                })),
        )
        .child(
            v_flex()
                .id(SharedString::from(format!(
                    "test-suite-result-{title}-list"
                )))
                .role(Role::List)
                .aria_label(title)
                .gap_2()
                .children(rows),
        )
}

fn check_row(index: usize, row: &CheckRow, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let state = if row.passed {
        StepState::Passed
    } else {
        StepState::Failed
    };
    let (icon, color) = state_look(state, cx);
    let actual_color = if row.passed {
        theme.foreground
    } else {
        theme.danger
    };
    let word = if row.passed { "Passed" } else { "Failed" };
    h_flex()
        .id(("test-suite-result-check", index))
        .role(Role::ListItem)
        .aria_label(SharedString::from(format!("{word}: {}", row.label)))
        .items_start()
        .gap_2()
        .child(
            div()
                .pt_0p5()
                .child(Icon::new(icon).xsmall().text_color(color)),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(div().text_sm().child(row.label.clone()))
                .child(value_line(
                    "Expected",
                    row.expected.clone(),
                    theme.foreground,
                    cx,
                ))
                .child(value_line("Actual", row.actual.clone(), actual_color, cx)),
        )
        .into_any_element()
}

fn extraction_row(index: usize, row: &ExtractionRow, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (passed, value) = match &row.value {
        Ok(value) => (true, value.clone()),
        Err(problem) => (false, problem.clone()),
    };
    let state = if passed {
        StepState::Passed
    } else {
        StepState::Failed
    };
    let (icon, color) = state_look(state, cx);
    let (label, value_color) = if passed {
        ("Value", theme.foreground)
    } else {
        ("Not extracted", theme.danger)
    };
    h_flex()
        .id(("test-suite-result-extraction", index))
        .role(Role::ListItem)
        .aria_label(SharedString::from(row.label.clone()))
        .items_start()
        .gap_2()
        .child(
            div()
                .pt_0p5()
                .child(Icon::new(icon).xsmall().text_color(color)),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(div().text_sm().child(row.label.clone()))
                .child(value_line(label, value, value_color, cx)),
        )
        .into_any_element()
}

/// "Expected  2xx", with the label muted.
fn value_line(label: &'static str, value: String, color: gpui::Hsla, cx: &App) -> impl IntoElement {
    h_flex()
        .items_start()
        .gap_2()
        .text_xs()
        .child(
            div()
                .w_20()
                .flex_none()
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(div().flex_1().min_w_0().text_color(color).child(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_truncated_note_names_the_preview_size() {
        assert_eq!(truncated_note(), "Showing the first 64 KB");
    }
}
