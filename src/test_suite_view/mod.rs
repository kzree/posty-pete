use std::{collections::HashMap, sync::Arc};

use domain::{
    collection::Collection,
    environment::Environment,
    test_suite::{EnvironmentOverride, RequestRef, SuiteType, TestSuite},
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

use crate::{settings::AppSettings, ui::auto_saved::SAVE_DELAY};
use api::ApiPage;
use load::LoadPage;
use number_field::NumberInput;
use runs::Runs;
pub use runs::SuiteTab;
use typed::{FieldKey, TypedEdit, TypedEdits};

mod api;
mod header;
mod load;
mod number_field;
mod request_picker;
mod request_ref;
mod row_drag;
mod run;
mod runs;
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
    collections: Vec<Arc<Collection>>,
    shared: Vec<Arc<Environment>>,
    active_environment: Option<Uuid>,
    /// The environment picked for a collection suite's runs, by suite id;
    /// suites not listed use their collection's active environment.
    environment_choices: HashMap<Uuid, Option<Uuid>>,
    name: Entity<InputState>,
    /// The tab shown, and the suite's saved runs.
    runs: Runs,
    /// Set by [`TestSuiteView::set_stopping`].
    stopping: bool,
    /// Set by [`TestSuiteView::set_other_load_run`].
    other_load_run: Option<SharedString>,
    /// What the suite's type shows below the header.
    body: SuiteBody,
    _subscriptions: Vec<Subscription>,
}

enum SuiteBody {
    Api(Box<ApiPage>),
    Load(LoadPage),
}

impl SuiteBody {
    fn suite_type(&self) -> SuiteType {
        match self {
            Self::Api(_) => SuiteType::Api,
            Self::Load(_) => SuiteType::Load,
        }
    }

    fn api(&self) -> Option<&ApiPage> {
        match self {
            Self::Api(page) => Some(page),
            Self::Load(_) => None,
        }
    }

    fn api_mut(&mut self) -> Option<&mut ApiPage> {
        match self {
            Self::Api(page) => Some(page),
            Self::Load(_) => None,
        }
    }

    fn number_inputs(&self) -> &[NumberInput] {
        match self {
            Self::Api(page) => &page.numbers,
            Self::Load(page) => &page.numbers,
        }
    }

    fn number_inputs_mut(&mut self) -> &mut [NumberInput] {
        match self {
            Self::Api(page) => &mut page.numbers,
            Self::Load(page) => &mut page.numbers,
        }
    }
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
        let settings_sub = cx.observe_global::<AppSettings>(|_, cx| cx.notify());
        let body = SuiteBody::Api(Box::new(ApiPage::new(window, cx)));
        Self {
            id: None,
            loading: false,
            draft: None,
            synced: None,
            save: None,
            typed: TypedEdits::default(),
            collections: Vec::new(),
            shared: Vec::new(),
            active_environment: None,
            environment_choices: HashMap::new(),
            name,
            runs: Runs::default(),
            stopping: false,
            other_load_run: None,
            body,
            _subscriptions: vec![name_sub, settings_sub],
        }
    }

    /// Shows the suite `id`. For the suite already shown, pending typed
    /// edits win over the stored suite; switching suite emits them first.
    pub fn show(&mut self, id: Uuid, shown: Shown, window: &mut Window, cx: &mut Context<Self>) {
        let same = self.id == Some(id);
        if !same {
            self.emit_pending(cx);
        }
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
        let suite_type = stored.as_ref().map(|suite| suite.suite_type());
        self.synced = stored;
        self.id = Some(id);
        let rebuilt = self.sync_body(suite_type, same, window, cx);
        if !same {
            self.runs.reset();
            self.stopping = false;
        }
        self.request_runs(cx);
        self.sync_details(window, cx);
        self.sync_name_input(!same, window, cx);
        self.sync_endpoint_inputs(window, cx);
        self.sync_duration_unit(!same || rebuilt);
        self.sync_number_inputs(!same || rebuilt, window, cx);
        self.sync_data_preview(cx);
        cx.notify();
    }

    /// Gives the body the shown suite's type, true if it built a new one; a
    /// body kept for another suite forgets that suite's state.
    fn sync_body(
        &mut self,
        suite_type: Option<SuiteType>,
        same: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match (suite_type, &mut self.body) {
            (Some(SuiteType::Api), SuiteBody::Load(_)) => {
                self.body = SuiteBody::Api(Box::new(ApiPage::new(window, cx)));
                true
            }
            (Some(SuiteType::Load), SuiteBody::Api(_)) => {
                self.body = SuiteBody::Load(LoadPage::new(window, cx));
                true
            }
            (_, SuiteBody::Api(page)) if !same => {
                page.reset();
                false
            }
            (_, SuiteBody::Load(page)) if !same => {
                page.reset();
                false
            }
            _ => false,
        }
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
        if self.draft.is_some() {
            self.sync_name_input(true, window, cx);
        }
    }

    /// Shows the draft's name, by [`TypedEdits::replaces_input`].
    fn sync_name_input(&mut self, restore: bool, window: &mut Window, cx: &mut Context<Self>) {
        let name = self
            .draft
            .as_ref()
            .map(|d| d.name.clone())
            .unwrap_or_default();
        let text = self.name_value(cx);
        let shown = Some(text.trim()).filter(|text| !text.is_empty());
        if text != name
            && self
                .typed
                .replaces_input(FieldKey::Name, shown, &name.as_str(), restore)
        {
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
        let body = match (&self.body, self.runs.tab) {
            (_, SuiteTab::Runs) => self.render_runs(cx),
            (SuiteBody::Api(page), SuiteTab::Suite) => self.render_api_body(suite, page, cx),
            (SuiteBody::Load(page), SuiteTab::Suite) => self.render_load_body(suite, page, cx),
        };
        v_flex()
            .id("test-suite-view")
            .role(Role::Group)
            .aria_label(type_label(suite.suite_type()))
            .size_full()
            .child(self.render_header(suite, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_suite_tabs(cx))
                    .child(body),
            )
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

impl Render for TestSuiteView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_details(window, cx);
        self.sync_endpoint_inputs(window, cx);
        self.sync_placeholders(window, cx);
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
