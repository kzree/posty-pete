use std::{collections::HashMap, sync::Arc};

use domain::{
    collection::Collection,
    environment::Environment,
    test_suite::{EnvironmentOverride, RequestRef, RunProgress, SuiteKind, SuiteType, TestSuite},
};
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, InteractiveElement, IntoElement,
    ParentElement, Render, Role, SharedString, StatefulInteractiveElement, Styled, Subscription,
    Task, Window, div, prelude::FluentBuilder as _,
};
use gpui_component::{
    ActiveTheme, IconName, Sizable,
    button::{Button, ButtonVariants},
    input::{InputEvent, InputState},
    v_flex,
};
use uuid::Uuid;

use crate::ui::auto_saved::SAVE_DELAY;
use options::{DataFilePreview, OptionInputs};
use runs::Runs;
pub use runs::SuiteTab;
use step_details::StepDetails;
use step_result::ResultPane;
pub use step_result::StepRun;
use typed::{TypedEdit, TypedEdits};

mod fields;
mod generate;
mod header;
mod options;
mod request_picker;
mod run;
mod runs;
mod step_details;
mod step_result;
mod steps;
mod typed;

pub enum TestSuiteViewEvent {
    Back,
    /// The edited suite, to store in place of the one with its id.
    Changed(Arc<TestSuite>),
    OpenRequest(RequestRef),
    /// Open the collection's environments.
    ManageEnvironments(Uuid),
    /// Open the shared environments, with this one selected if given.
    ManageSharedEnvironments(Option<Uuid>),
    /// Run the suite shown, as edited.
    Run,
    Stop,
    /// Run this step of the suite shown on its own.
    RunStep(Uuid),
    /// The run iteration shown, so its responses are kept; `None` follows
    /// the latest.
    ShowIteration(Option<usize>),
    /// Load the saved runs of the suite shown, for [`TestSuiteView::set_runs`].
    LoadRuns,
    /// Load this saved run, for [`TestSuiteView::set_past_run`].
    OpenRun(i64),
}

#[derive(Clone, Debug)]
pub enum Shown {
    /// Test suites are still loading.
    Loading,
    Missing,
    Suite(ShownSuite),
}

#[derive(Clone, Debug)]
pub struct ShownSuite {
    pub suite: Arc<TestSuite>,
    pub collections: Vec<Arc<Collection>>,
    pub shared: Vec<Arc<Environment>>,
    /// The active environment of the suite's collection.
    pub active_environment: Option<Uuid>,
}

/// The `/tests/:id` page: one test suite, edited in place. Edits save
/// through [`TestSuiteViewEvent::Changed`]: list edits right away, typing
/// after [`SAVE_DELAY`].
pub struct TestSuiteView {
    id: Option<Uuid>,
    loading: bool,
    /// The suite as edited; `None` when it's missing or loading.
    draft: Option<Arc<TestSuite>>,
    /// The suite as last stored or emitted.
    synced: Option<Arc<TestSuite>>,
    /// Set from a typed edit until it's emitted.
    save: Option<Task<()>>,
    /// The typed edits in the draft that aren't emitted yet.
    typed: TypedEdits,
    /// The step whose checks and extractions are shown.
    selected_step: Option<Uuid>,
    /// The inputs of the selected step's checks and extractions.
    details: Option<StepDetails>,
    collections: Vec<Arc<Collection>>,
    shared: Vec<Arc<Environment>>,
    active_environment: Option<Uuid>,
    /// The environment picked for a collection suite's runs, by suite id;
    /// suites not listed use their collection's active environment.
    environment_choices: HashMap<Uuid, Option<Uuid>>,
    name: Entity<InputState>,
    options: OptionInputs,
    /// The preview of the draft's data file.
    data_preview: Option<DataFilePreview>,
    /// Why the file picker didn't open.
    picker_error: Option<SharedString>,
    /// The shown suite's current or last run.
    run: Option<Arc<RunProgress>>,
    /// The run iteration whose results the steps show; `None` follows the
    /// latest.
    shown_iteration: Option<usize>,
    /// The shown suite's steps run on their own, by step id.
    step_runs: HashMap<Uuid, StepRun>,
    result: ResultPane,
    /// The tab shown, and the suite's saved runs.
    runs: Runs,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<TestSuiteViewEvent> for TestSuiteView {}

impl TestSuiteView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Suite name"));
        let name_sub = cx.subscribe_in(&name, window, |this, _, event, window, cx| match event {
            InputEvent::Change => this.name_changed(cx),
            InputEvent::PressEnter { .. } | InputEvent::Blur => this.finish_name(window, cx),
            InputEvent::Focus => {}
        });
        let options = OptionInputs::new(window, cx);
        let result = ResultPane::new(window, cx);
        Self {
            id: None,
            loading: false,
            draft: None,
            synced: None,
            save: None,
            typed: TypedEdits::default(),
            selected_step: None,
            details: None,
            collections: Vec::new(),
            shared: Vec::new(),
            active_environment: None,
            environment_choices: HashMap::new(),
            name,
            options,
            data_preview: None,
            picker_error: None,
            run: None,
            shown_iteration: None,
            step_runs: HashMap::new(),
            result,
            runs: Runs::default(),
            _subscriptions: vec![name_sub],
        }
    }

    /// Shows the suite `id`. For the suite already shown, pending typed
    /// edits win over the stored suite; switching suite emits them first.
    pub fn show(&mut self, id: Uuid, shown: Shown, window: &mut Window, cx: &mut Context<Self>) {
        let same = self.id == Some(id);
        if !same {
            self.emit_pending(cx);
        }
        let shown_name = self.draft.as_ref().filter(|_| same).map(|d| d.name.clone());
        let shown_options = self
            .draft
            .as_deref()
            .filter(|_| same)
            .and_then(TestSuite::api)
            .map(|api| api.options.clone());
        self.loading = matches!(shown, Shown::Loading);
        let stored = match shown {
            Shown::Suite(shown) => {
                self.collections = shown.collections;
                self.shared = shown.shared;
                self.active_environment = shown.active_environment;
                Some(shown.suite)
            }
            Shown::Loading | Shown::Missing => None,
        };
        let editing = same && !self.typed.is_empty() && stored.is_some();
        if editing {
            self.draft = stored.clone().map(|stored| self.typed.apply(stored));
        } else {
            self.save = None;
            self.typed.clear();
            self.draft = stored.clone();
        }
        self.synced = stored;
        self.id = Some(id);
        if !same {
            self.selected_step = None;
            self.picker_error = None;
            self.run = None;
            self.shown_iteration = None;
            self.step_runs.clear();
            self.runs.reset();
        }
        self.request_runs(cx);
        self.sync_details(window, cx);
        self.sync_option_inputs(shown_options, window, cx);
        self.sync_data_preview(cx);

        let new_name = self.draft.as_ref().map(|d| d.name.clone());
        let replace_input = match &shown_name {
            None => true,
            Some(shown) => new_name.as_ref() != Some(shown) && self.name_value(cx).trim() == shown,
        };
        if replace_input {
            let value = new_name.unwrap_or_default();
            self.name
                .update(cx, |input, cx| input.set_value(value, window, cx));
        }
        cx.notify();
    }

    /// The suite shown, or last shown.
    pub fn id(&self) -> Option<Uuid> {
        self.id
    }

    /// Takes the edit waiting for its save delay, or any edit not emitted yet.
    pub fn take_pending(&mut self) -> Option<Arc<TestSuite>> {
        self.save = None;
        self.typed.clear();
        let draft = self.draft.clone()?;
        if self.synced.as_ref() == Some(&draft) {
            return None;
        }
        self.synced = Some(draft.clone());
        Some(draft)
    }

    /// What a collection suite's run uses instead of the collection's active
    /// environment; `None` for a standalone suite.
    pub fn environment_override(&self) -> Option<EnvironmentOverride> {
        let collection = self.suite_collection()?;
        Some(EnvironmentOverride {
            collection_id: collection.id,
            environment_id: self.chosen_environment(collection),
        })
    }

    /// Picks the environment a collection suite runs with; `None` runs it
    /// without one.
    pub fn choose_environment(&mut self, environment_id: Option<Uuid>, cx: &mut Context<Self>) {
        if let Some(id) = self.id {
            self.environment_choices.insert(id, environment_id);
            cx.notify();
        }
    }

    fn suite_collection(&self) -> Option<&Arc<Collection>> {
        let collection_id = self.draft.as_ref()?.collection_id?;
        self.collections.iter().find(|c| c.id == collection_id)
    }

    fn chosen_environment(&self, collection: &Collection) -> Option<Uuid> {
        let choice = self
            .id
            .and_then(|id| self.environment_choices.get(&id).copied());
        chosen_environment(collection, choice, self.active_environment)
    }

    /// Applies `f` to the draft and re-renders if it changed something.
    fn edit(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Arc<TestSuite>) -> bool,
    ) -> bool {
        let Some(draft) = self.draft.as_mut() else {
            return false;
        };
        let changed = f(draft);
        if changed {
            cx.notify();
        }
        changed
    }

    /// An edit saved right away.
    fn commit(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Arc<TestSuite>) -> bool,
    ) -> bool {
        let changed = self.edit(cx, f);
        if changed {
            self.emit_pending(cx);
        }
        changed
    }

    /// A typed edit, saved once typing pauses.
    fn type_edit(&mut self, edit: TypedEdit, cx: &mut Context<Self>) {
        let Some(draft) = self.draft.as_mut() else {
            return;
        };
        let edited = edit.apply(draft.clone());
        if edited == *draft {
            return;
        }
        *draft = edited;
        self.typed.insert(edit);
        cx.notify();
        self.save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            this.update(cx, |this, cx| this.emit_pending(cx)).ok();
        }));
    }

    fn emit_pending(&mut self, cx: &mut Context<Self>) {
        if let Some(suite) = self.take_pending() {
            cx.emit(TestSuiteViewEvent::Changed(suite));
        }
    }

    fn name_value(&self, cx: &App) -> SharedString {
        self.name.read(cx).value()
    }

    fn name_changed(&mut self, cx: &mut Context<Self>) {
        let value = self.name_value(cx);
        let name = value.trim();
        if name.is_empty() {
            return;
        }
        self.type_edit(TypedEdit::Name(name.to_string()), cx);
    }

    /// Saves the name now, putting the stored one back if it was cleared.
    fn finish_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.emit_pending(cx);
        let Some(name) = self.draft.as_ref().map(|d| d.name.clone()) else {
            return;
        };
        if self.name_value(cx).trim() != name {
            self.name
                .update(cx, |input, cx| input.set_value(name, window, cx));
        }
    }

    fn render_message(
        &self,
        text: &'static str,
        back: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .id("test-suite-message")
            .role(Role::Group)
            .aria_label(text)
            .size_full()
            .items_start()
            .gap_2()
            .p_4()
            .when(back, |this| {
                this.child(
                    Button::new("test-suite-back")
                        .ghost()
                        .small()
                        .icon(IconName::ChevronLeft)
                        .label("Back")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(TestSuiteViewEvent::Back))),
                )
            })
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(text),
            )
    }

    fn render_suite(&self, suite: &TestSuite, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match &suite.kind {
            SuiteKind::Api(_) if self.runs.tab == SuiteTab::Runs => v_flex()
                .flex_1()
                .min_h_0()
                .child(self.render_suite_tabs(cx))
                .child(self.render_runs(cx))
                .into_any_element(),
            SuiteKind::Api(api) => v_flex()
                .flex_1()
                .min_h_0()
                .child(self.render_suite_tabs(cx))
                .children(self.render_run_summary(cx))
                .child(self.render_options(&api.options, cx))
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .child(self.render_steps(suite, cx))
                        .when(!api.steps.is_empty(), |this| {
                            this.child(self.render_details(suite, cx))
                        }),
                )
                .into_any_element(),
            SuiteKind::Load(load) => div()
                .px_4()
                .pt_4()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(endpoint_count(load.endpoints.len()))
                .into_any_element(),
        };
        v_flex()
            .id("test-suite-view")
            .role(Role::Group)
            .aria_label(type_label(suite.suite_type()))
            .size_full()
            .child(self.render_header(suite, cx))
            .child(body)
    }
}

/// The environment a collection suite runs with: the one picked, if it
/// still exists, or else the collection's active one.
fn chosen_environment(
    collection: &Collection,
    choice: Option<Option<Uuid>>,
    active: Option<Uuid>,
) -> Option<Uuid> {
    match choice {
        Some(None) => None,
        Some(Some(id)) if collection.environment(id).is_some() => Some(id),
        _ => active.filter(|id| collection.environment(*id).is_some()),
    }
}

fn type_label(suite_type: SuiteType) -> &'static str {
    match suite_type {
        SuiteType::Api => "API test suite",
        SuiteType::Load => "Load test",
    }
}

/// What a load test holds, until its editor shows it.
fn endpoint_count(count: usize) -> SharedString {
    match count {
        0 => "No endpoints yet.".into(),
        1 => "1 endpoint".into(),
        n => format!("{n} endpoints").into(),
    }
}

impl Render for TestSuiteView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_details(window, cx);
        self.sync_data_preview(cx);
        self.sync_result_body(window, cx);
        match self.draft.clone() {
            Some(suite) => self.render_suite(&suite, cx).into_any_element(),
            None if self.loading => self
                .render_message("Loading test suite…", false, cx)
                .into_any_element(),
            None => self
                .render_message("Test suite not found.", true, cx)
                .into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests;
