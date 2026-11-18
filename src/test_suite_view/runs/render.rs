use std::{sync::Arc, time::Duration};

use domain::test_suite::{RunOutcome, StepProgress, TestRunListing, TestRunRecord, duration_text};
use gpui::{
    AnyElement, App, Context, Hsla, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme, Icon, IconName, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex,
    scroll::ScrollableElement,
    tab::TabBar,
    v_flex,
};

use super::{
    Listing, OpenedRun, PastRun, PastStepRow, SuiteTab, api_record, kept_iterations_note,
    listing_duration, outcome_word, started_label_now,
};
use crate::{
    settings::AppSettings,
    test_suite_view::{
        TestSuiteView,
        api::step_result::{ShownResult, render::result_outcome},
        run::{iteration_switcher, step_status, summary_bar, tally_text},
    },
};

impl TestSuiteView {
    pub(in crate::test_suite_view) fn render_suite_tabs(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = SuiteTab::ALL
            .iter()
            .position(|tab| *tab == self.runs.tab)
            .unwrap_or(0);
        TabBar::new("test-suite-tabs")
            .px_4()
            .underline()
            .small()
            .selected_index(selected)
            .on_click(cx.listener(|this, ix: &usize, _, cx| this.show_tab(SuiteTab::ALL[*ix], cx)))
            .children(SuiteTab::ALL.map(SuiteTab::label))
    }

    pub(in crate::test_suite_view) fn render_runs(&self, cx: &mut Context<Self>) -> AnyElement {
        match &self.runs.opened {
            Some(opened) => self.render_past_run(opened, cx),
            None => self.render_runs_list(cx),
        }
    }

    fn render_runs_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let content = match &self.runs.listing {
            Listing::NotLoaded | Listing::Loading => message("Loading runs…", cx),
            Listing::Failed => message("Couldn't load the runs.", cx),
            Listing::Loaded(runs) if runs.is_empty() => {
                message("No runs yet. Finished runs of this suite show up here.", cx)
            }
            Listing::Loaded(runs) => v_flex()
                .id("test-suite-runs")
                .role(Role::List)
                .aria_label("Runs")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .children(
                    runs.iter()
                        .enumerate()
                        .map(|(index, run)| run_row(index, run, cx)),
                )
                .into_any_element(),
        };
        let days = AppSettings::get(cx).history.retention_days();
        v_flex()
            .flex_1()
            .min_h_0()
            .px_4()
            .pt_2()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(retention_note(days)),
            )
            .child(content)
            .into_any_element()
    }

    fn render_past_run(&self, opened: &OpenedRun, cx: &mut Context<Self>) -> AnyElement {
        let back = Button::new("test-suite-all-runs")
            .ghost()
            .small()
            .icon(IconName::ChevronLeft)
            .label("All runs")
            .on_click(cx.listener(|this, _, _, cx| this.close_run(cx)));
        let (title, content) = match &opened.run {
            PastRun::Loading => (None, message("Loading the run…", cx)),
            PastRun::Missing => (None, message("This run is no longer in history.", cx)),
            PastRun::Failed => (None, message("Couldn't load the run.", cx)),
            PastRun::Loaded(record) => (
                Some(SharedString::from(format!(
                    "Run from {}",
                    started_label_now(record.started_at)
                ))),
                self.render_past_body(record, opened, cx),
            ),
        };
        v_flex()
            .id("test-suite-past-run")
            .role(Role::Group)
            .aria_label("Past run")
            .flex_1()
            .min_h_0()
            .child(
                h_flex()
                    .px_4()
                    .pt_2()
                    .pb_2()
                    .gap_2()
                    .child(back)
                    .children(title.map(|title| {
                        div()
                            .id("test-suite-past-run-heading")
                            .role(Role::Heading)
                            .aria_level(2)
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_semibold()
                            .child(title)
                    })),
            )
            .child(content)
            .into_any_element()
    }

    fn render_past_body(
        &self,
        record: &Arc<TestRunRecord>,
        opened: &OpenedRun,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let api = api_record(record);
        let (icon, color) = outcome_look(record.outcome, cx);
        let status: SharedString = match (&api.data_file_error, record.outcome) {
            (Some(error), RunOutcome::Error) => error.clone().into(),
            _ => outcome_word(record.outcome).into(),
        };
        let started = record.outcome != RunOutcome::Error;
        let summary = summary_bar(
            Icon::new(icon)
                .xsmall()
                .text_color(color)
                .into_any_element(),
            status,
            started.then_some(api.tally),
            started.then(|| duration_text(Duration::from_millis(api.duration_ms))),
            cx,
        );
        let muted = cx.theme().muted_foreground;
        let iteration = opened.iteration;
        let rows = self.past_step_rows(api, iteration);
        let shown = self.shown_past_step(&rows);
        let list =
            if rows.is_empty() {
                div()
                    .py_2()
                    .text_sm()
                    .text_color(muted)
                    .child("The run didn't get to any steps.")
                    .into_any_element()
            } else {
                v_flex()
                    .id("test-suite-past-steps")
                    .role(Role::List)
                    .aria_label("Steps")
                    .children(rows.iter().enumerate().map(|(index, row)| {
                        past_step_row(index, row, shown == Some(row.step_id), cx)
                    }))
                    .into_any_element()
            };
        let switcher = iteration_switcher(
            iteration,
            api.results.len().saturating_sub(1),
            api.iterations,
            Self::show_past_iteration,
            cx,
        );
        let steps = v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .px_4()
            .pt_2()
            .gap_1()
            .overflow_y_scrollbar()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .id("test-suite-past-steps-heading")
                            .role(Role::Heading)
                            .aria_level(2)
                            .text_sm()
                            .font_semibold()
                            .child("Steps"),
                    )
                    .children(switcher),
            )
            .child(list);
        let result = shown
            .and_then(|id| rows.iter().find(|row| row.step_id == id))
            .map(|row| self.render_past_result(record, iteration, row, cx));
        v_flex()
            .flex_1()
            .min_h_0()
            .child(summary)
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
                    .child(steps)
                    .when_some(result, |this, result| {
                        this.child(
                            v_flex()
                                .id("test-suite-past-step-result")
                                .flex_1()
                                .min_w_0()
                                .min_h_0()
                                .overflow_y_scrollbar()
                                .border_l_1()
                                .border_color(cx.theme().border)
                                .child(result),
                        )
                    }),
            )
            .into_any_element()
    }

    fn render_past_result(
        &self,
        record: &TestRunRecord,
        iteration: usize,
        row: &PastStepRow,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let api = api_record(record);
        let stored = api
            .results
            .get(iteration)
            .and_then(|results| results.iter().find(|r| r.step_id == row.step_id));
        let Some(stored) = stored else {
            return message("The run stopped before this step.", cx);
        };
        let shown = ShownResult::Run {
            result: Arc::new(stored.to_step_result(iteration)),
            iteration,
            iterations: api.iterations,
        };
        let status = stored
            .status_label()
            .map(|(code, label)| (code, SharedString::from(label)));
        let result = shown.result().cloned();
        v_flex()
            .children(result.map(|result| result_outcome(&result, shown.source(), status, cx)))
            .child(
                div()
                    .px_4()
                    .pb_4()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Response bodies and headers aren't kept in run history."),
            )
            .into_any_element()
    }
}

fn retention_note(days: u32) -> String {
    match days {
        1 => "Runs are kept for 1 day, like history.".into(),
        days => format!("Runs are kept for {days} days, like history."),
    }
}

fn message(text: &'static str, cx: &App) -> AnyElement {
    div()
        .py_2()
        .px_4()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text)
        .into_any_element()
}

fn outcome_look(outcome: RunOutcome, cx: &App) -> (IconName, Hsla) {
    let theme = cx.theme();
    match outcome {
        RunOutcome::Passed => (IconName::CircleCheck, theme.success),
        RunOutcome::Failed => (IconName::CircleX, theme.danger),
        RunOutcome::Cancelled => (IconName::Ban, theme.muted_foreground),
        RunOutcome::Error => (IconName::TriangleAlert, theme.danger),
    }
}

fn run_row(index: usize, run: &TestRunListing, cx: &mut Context<TestSuiteView>) -> AnyElement {
    let (radius, hover, muted) = {
        let theme = cx.theme();
        (theme.radius, theme.list_hover, theme.muted_foreground)
    };
    let (icon, color) = outcome_look(run.outcome, cx);
    let word = outcome_word(run.outcome);
    let started = started_label_now(run.started_at);
    let id = run.id;
    h_flex()
        .id(("test-suite-run", index))
        .role(Role::ListItem)
        .aria_label(SharedString::from(format!("{word}, {started}")))
        .gap_3()
        .px_2()
        .py_1p5()
        .text_sm()
        .rounded(radius)
        .hover(move |style| style.bg(hover))
        .on_click(cx.listener(move |this, _, _, cx| this.open_run(id, cx)))
        .child(
            h_flex()
                .w(px(112.))
                .flex_none()
                .gap_1p5()
                .text_color(color)
                .child(Icon::new(icon).xsmall())
                .child(word),
        )
        .child(div().flex_1().min_w_0().truncate().child(started))
        .children(
            run.tally
                .filter(|_| run.outcome != RunOutcome::Error)
                .map(|tally| tally_text(tally, cx)),
        )
        .child(
            div()
                .w(px(80.))
                .flex_none()
                .text_right()
                .text_color(muted)
                .child(listing_duration(run)),
        )
        .into_any_element()
}

fn past_step_row(
    index: usize,
    row: &PastStepRow,
    selected: bool,
    cx: &mut Context<TestSuiteView>,
) -> AnyElement {
    let (radius, active, hover, muted_color) = {
        let theme = cx.theme();
        (
            theme.radius,
            theme.list_active,
            theme.list_hover,
            theme.muted_foreground,
        )
    };
    let step_id = row.step_id;
    let muted = matches!(row.progress, StepProgress::NotRun);
    h_flex()
        .id(("test-suite-past-step", index))
        .role(Role::ListItem)
        .aria_label(row.name.clone())
        .aria_selected(selected)
        .gap_2()
        .px_2()
        .py_1p5()
        .rounded(radius)
        .when(selected, |this| this.bg(active))
        .when(!selected, |this| this.hover(move |style| style.bg(hover)))
        .on_click(cx.listener(move |this, _, _, cx| this.select_past_step(step_id, cx)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_sm()
                .when(muted, |this| this.text_color(muted_color))
                .child(row.name.clone()),
        )
        .child(step_status(row.progress, cx))
        .into_any_element()
}
