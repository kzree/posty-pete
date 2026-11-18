//! An API suite's page below the shared header: run options, steps, step
//! details and results.

use std::{collections::HashMap, sync::Arc};

use domain::test_suite::{RunProgress, StepRun, TestSuite};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, SharedString, Styled, Window, div,
    prelude::FluentBuilder as _,
};
use gpui_component::{ActiveTheme, v_flex};
use uuid::Uuid;

use super::{
    SuiteTab, TestSuiteView,
    number_field::{NumberField, NumberInput},
};
use options::DataFilePreview;
use step_details::StepDetails;
use step_result::ResultPane;

pub(super) mod fields;
mod generate;
pub(super) mod options;
pub(super) mod past_run;
mod run;
pub(super) mod step_details;
pub(super) mod step_result;
pub(super) mod steps;

pub(super) struct ApiPage {
    /// The step whose checks and extractions are shown.
    selected_step: Option<Uuid>,
    /// The inputs of the selected step's checks and extractions.
    details: Option<StepDetails>,
    /// Repeat and delay.
    pub(super) numbers: Vec<NumberInput>,
    /// The preview of the draft's data file.
    data_preview: Option<DataFilePreview>,
    /// Why the file picker didn't open.
    picker_error: Option<SharedString>,
    /// The shown suite's current or last run.
    run: Option<Arc<RunProgress>>,
    /// The run iteration whose results the steps show; `None` follows the
    /// latest.
    pub(super) shown_iteration: Option<usize>,
    /// The shown suite's steps run on their own, by step id.
    step_runs: HashMap<Uuid, StepRun>,
    pub(super) result: ResultPane,
}

impl ApiPage {
    pub(super) fn new(window: &mut Window, cx: &mut Context<TestSuiteView>) -> Self {
        Self {
            selected_step: None,
            details: None,
            numbers: [NumberField::Repeat, NumberField::DelayMs]
                .map(|field| NumberInput::new(field, window, cx))
                .into(),
            data_preview: None,
            picker_error: None,
            run: None,
            shown_iteration: None,
            step_runs: HashMap::new(),
            result: ResultPane::new(window, cx),
        }
    }

    /// Forgets what belonged to the suite shown before.
    pub(super) fn reset(&mut self) {
        self.selected_step = None;
        self.picker_error = None;
        self.run = None;
        self.shown_iteration = None;
        self.step_runs.clear();
    }
}

impl TestSuiteView {
    pub(super) fn render_api_body(
        &self,
        suite: &TestSuite,
        page: &ApiPage,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(api) = suite.api() else {
            return div().into_any_element();
        };
        let tabs = self.render_suite_tabs(cx);
        if self.runs.tab == SuiteTab::Runs {
            return v_flex()
                .flex_1()
                .min_h_0()
                .child(tabs)
                .child(self.render_runs(cx))
                .into_any_element();
        }
        v_flex()
            .flex_1()
            .min_h_0()
            .child(tabs)
            .children(self.render_run_summary(cx))
            .child(self.render_options(&api.options, page, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(self.render_steps(suite, page, cx))
                    .when(!api.steps.is_empty(), |this| {
                        this.child(self.render_details(suite, page, cx))
                    }),
            )
            .into_any_element()
    }
}
