use std::sync::Arc;

use domain::test_suite::{self, Check, Extraction, Step, TestSuite};
use gpui::{AppContext as _, Context, Entity, SharedString, Subscription, Window};
use gpui_component::input::{InputEvent, InputState};
use uuid::Uuid;

use super::fields::{
    Field, SourceKind, check_fields, extraction_fields, same_check_shape, same_extraction_shape,
    with_check_field, with_extraction_field,
};
use crate::test_suite_view::{TestSuiteView, typed::TypedEdit};

pub(super) mod render;

/// A check or extraction of the selected step, by index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::test_suite_view) enum Target {
    Check(usize),
    Extraction(usize),
}

/// The inputs of the selected step's checks and extractions, in order.
pub(in crate::test_suite_view) struct StepDetails {
    step_id: Uuid,
    checks: Vec<FieldRow<Check>>,
    extractions: Vec<FieldRow<Extraction>>,
}

/// The inputs of one check or extraction.
struct FieldRow<T> {
    /// The value the inputs were last set from.
    shown: T,
    inputs: Vec<(Field, Entity<InputState>)>,
    _subscriptions: Vec<Subscription>,
}

impl<T> FieldRow<T> {
    fn input(&self, field: Field) -> Option<&Entity<InputState>> {
        self.inputs
            .iter()
            .find(|(f, _)| *f == field)
            .map(|(_, i)| i)
    }
}

/// What the editor needs to know about checks or extractions to keep their
/// inputs in step with the draft.
trait Editable: Clone + PartialEq + 'static {
    fn fields(&self) -> Vec<(Field, String)>;
    fn with_field(&self, field: Field, text: &str) -> Option<Self>;
    fn same_shape(&self, other: &Self) -> bool;
}

impl Editable for Check {
    fn fields(&self) -> Vec<(Field, String)> {
        check_fields(self)
    }
    fn with_field(&self, field: Field, text: &str) -> Option<Self> {
        with_check_field(self, field, text)
    }
    fn same_shape(&self, other: &Self) -> bool {
        same_check_shape(self, other)
    }
}

impl Editable for Extraction {
    fn fields(&self) -> Vec<(Field, String)> {
        extraction_fields(self)
    }
    fn with_field(&self, field: Field, text: &str) -> Option<Self> {
        with_extraction_field(self, field, text)
    }
    fn same_shape(&self, other: &Self) -> bool {
        same_extraction_shape(self, other)
    }
}

impl TestSuiteView {
    /// Shows the step's checks and extractions; `None` shows none.
    pub fn select_step(
        &mut self,
        step_id: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(page) = self.body.api_mut()
            && page.selected_step != step_id
        {
            page.selected_step = step_id;
            self.sync_details(window, cx);
            cx.notify();
        }
    }

    #[cfg(test)]
    pub fn selected_step(&self) -> Option<Uuid> {
        self.body.api()?.selected_step
    }

    pub fn add_check(
        &mut self,
        step_id: Uuid,
        check: Check,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_details(window, cx, |suite| {
            test_suite::add_check(suite, step_id, check)
        });
    }

    /// Replaces a check, for choices made from a menu; typing goes through
    /// the inputs.
    pub fn set_check(
        &mut self,
        step_id: Uuid,
        index: usize,
        check: Check,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_details(window, cx, |suite| {
            test_suite::set_check(suite, step_id, index, check)
        });
    }

    pub fn remove_check(
        &mut self,
        step_id: Uuid,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_details(window, cx, |suite| {
            test_suite::remove_check(suite, step_id, index)
        });
    }

    /// Adds an unnamed extraction from a JSON path.
    pub fn add_extraction(&mut self, step_id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_details(window, cx, |suite| {
            test_suite::add_extraction(suite, step_id, Extraction::default())
        });
    }

    /// Points the extraction at another kind of source, keeping its name.
    pub(in crate::test_suite_view) fn set_extraction_source(
        &mut self,
        step_id: Uuid,
        index: usize,
        kind: SourceKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(current) = self.step(step_id).and_then(|s| s.extract.get(index)) else {
            return;
        };
        if SourceKind::of(&current.source) == Some(kind) {
            return;
        }
        let extraction = Extraction::new(current.name.clone(), kind.source());
        self.commit_details(window, cx, |suite| {
            test_suite::set_extraction(suite, step_id, index, extraction)
        });
    }

    pub fn remove_extraction(
        &mut self,
        step_id: Uuid,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_details(window, cx, |suite| {
            test_suite::remove_extraction(suite, step_id, index)
        });
    }

    /// The input of a field of the selected step's check or extraction.
    #[cfg(test)]
    pub(in crate::test_suite_view) fn field_input(
        &self,
        target: Target,
        field: Field,
    ) -> Option<Entity<InputState>> {
        let details = self.body.api()?.details.as_ref()?;
        match target {
            Target::Check(i) => details.checks.get(i)?.input(field),
            Target::Extraction(i) => details.extractions.get(i)?.input(field),
        }
        .cloned()
    }

    pub(in crate::test_suite_view) fn step(&self, step_id: Uuid) -> Option<&Step> {
        self.draft.as_ref()?.api()?.step(step_id)
    }

    fn commit_details(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Arc<TestSuite>) -> bool,
    ) {
        if self.commit(cx, f) {
            self.sync_details(window, cx);
        }
    }

    /// Keeps the inputs showing the selected step's checks and extractions:
    /// rebuilds those whose kind changed and updates those changed by
    /// something other than typing in them.
    pub(in crate::test_suite_view) fn sync_details(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_details(false, window, cx);
    }

    fn update_details(&mut self, restore: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(selected) = self.body.api().map(|page| page.selected_step) else {
            return;
        };
        let found = selected
            .and_then(|id| self.step(id))
            .map(|step| (step.id, step.checks.clone(), step.extract.clone()));
        let Some(page) = self.body.api_mut() else {
            return;
        };
        let Some((step_id, checks, extractions)) = found else {
            page.selected_step = None;
            page.details = None;
            return;
        };
        let mut details = match page.details.take() {
            Some(details) if details.step_id == step_id => details,
            _ => StepDetails {
                step_id,
                checks: Vec::new(),
                extractions: Vec::new(),
            },
        };
        sync_rows(
            &mut details.checks,
            &checks,
            restore,
            Target::Check,
            step_id,
            window,
            cx,
        );
        sync_rows(
            &mut details.extractions,
            &extractions,
            restore,
            Target::Extraction,
            step_id,
            window,
            cx,
        );
        page.details = Some(details);
    }

    fn field_typed(
        &mut self,
        step_id: Uuid,
        target: Target,
        field: Field,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        let Some(step) = self.step(step_id) else {
            return;
        };
        let edit = match target {
            Target::Check(index) => step
                .checks
                .get(index)
                .and_then(|check| check.with_field(field, text))
                .map(|check| TypedEdit::Check {
                    step_id,
                    index,
                    check,
                }),
            Target::Extraction(index) => step
                .extract
                .get(index)
                .and_then(|extraction| extraction.with_field(field, text))
                .map(|extraction| TypedEdit::Extraction {
                    step_id,
                    index,
                    extraction,
                }),
        };
        if let Some(edit) = edit {
            self.type_edit(edit, cx);
        }
    }

    /// Saves typed fields now and puts back the stored value in fields left
    /// with text that isn't one, like a status that isn't a number.
    pub(in crate::test_suite_view) fn finish_field(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.emit_pending(cx);
        self.update_details(true, window, cx);
        cx.notify();
    }
}

/// Matches `rows` to `values` by index. With `restore`, inputs whose text
/// doesn't stand for their row's value get the value's text back.
fn sync_rows<T: Editable>(
    rows: &mut Vec<FieldRow<T>>,
    values: &[T],
    restore: bool,
    target: impl Fn(usize) -> Target,
    step_id: Uuid,
    window: &mut Window,
    cx: &mut Context<TestSuiteView>,
) {
    rows.truncate(values.len());
    for (index, value) in values.iter().enumerate() {
        match rows.get_mut(index) {
            Some(row) if row.shown.same_shape(value) => {
                if restore || row.shown != *value {
                    update_inputs(row, value, window, cx);
                }
                row.shown = value.clone();
            }
            _ => {
                let row = new_row(value, target(index), step_id, window, cx);
                if index < rows.len() {
                    rows[index] = row;
                } else {
                    rows.push(row);
                }
            }
        }
    }
}

fn update_inputs<T: Editable>(
    row: &FieldRow<T>,
    value: &T,
    window: &mut Window,
    cx: &mut Context<TestSuiteView>,
) {
    for (field, text) in value.fields() {
        let Some(input) = row.input(field) else {
            continue;
        };
        let current = input.read(cx).value();
        if value.with_field(field, &current).as_ref() != Some(value) {
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
    }
}

fn new_row<T: Editable>(
    value: &T,
    target: Target,
    step_id: Uuid,
    window: &mut Window,
    cx: &mut Context<TestSuiteView>,
) -> FieldRow<T> {
    let (inputs, subscriptions) = value
        .fields()
        .into_iter()
        .map(|(field, text)| {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(field.placeholder())
                    .default_value(SharedString::from(text))
            });
            let subscription = cx.subscribe_in(
                &input,
                window,
                move |this, input, event, window, cx| match event {
                    InputEvent::Change => {
                        let text = input.read(cx).value();
                        this.field_typed(step_id, target, field, &text, cx)
                    }
                    InputEvent::PressEnter { .. } | InputEvent::Blur => {
                        this.finish_field(window, cx)
                    }
                    InputEvent::Focus => {}
                },
            );
            ((field, input), subscription)
        })
        .unzip();
    FieldRow {
        shown: value.clone(),
        inputs,
        _subscriptions: subscriptions,
    }
}
