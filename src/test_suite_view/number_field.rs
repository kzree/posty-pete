//! Whole-number fields typed into the suite, saved after the save delay
//! like the name: their inputs, parsing and sync. Each kind of field (API
//! options, load test, endpoint) reads, writes and describes itself in its
//! own module.

use std::{sync::Arc, time::Duration};

use domain::test_suite::TestSuite;
use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement, SharedString, Styled,
    Subscription, Window, div, px,
};
use gpui_component::{
    ActiveTheme, Sizable, h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};

use uuid::Uuid;

use super::{
    TestSuiteView,
    api::options::ApiField,
    load::{EndpointField, options::LoadField},
    typed::{FieldKey, TypedEdit},
};
use crate::settings::AppSettings;

/// A number field of the suite, or of one of its endpoints (with its id).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NumberField {
    Api(ApiField),
    Load(LoadField),
    Endpoint(Uuid, EndpointField),
}

/// What a number field takes.
pub(super) struct NumberRule {
    pub(super) min: u32,
    pub(super) max: u32,
    /// Whether empty text stands for no value.
    pub(super) optional: bool,
    pub(super) problem: &'static str,
    pub(super) placeholder: &'static str,
}

impl NumberRule {
    pub(super) const FROM_ONE: Self = Self {
        min: 1,
        max: u32::MAX,
        optional: false,
        problem: "Enter a whole number from 1.",
        placeholder: "1",
    };

    pub(super) const OPTIONAL_MS: Self = Self {
        min: 1,
        max: u32::MAX,
        optional: true,
        problem: "Enter milliseconds from 1, or leave empty.",
        placeholder: "Off",
    };
}

impl NumberField {
    fn rule(self) -> NumberRule {
        match self {
            Self::Api(field) => field.rule(),
            Self::Load(field) => field.rule(),
            Self::Endpoint(_, field) => field.rule(),
        }
    }

    /// The value `text` stands for, if it's one this field takes; `Some(None)`
    /// is an optional field left empty.
    pub(super) fn parse(self, text: &str) -> Option<Option<u32>> {
        let rule = self.rule();
        let text = text.trim();
        if text.is_empty() {
            return rule.optional.then_some(None);
        }
        let value = text.parse::<u32>().ok()?;
        (rule.min..=rule.max)
            .contains(&value)
            .then_some(Some(value))
    }

    /// What's wrong with `text`, if anything.
    pub(super) fn problem(self, text: &str) -> Option<&'static str> {
        self.parse(text).is_none().then(|| self.rule().problem)
    }

    /// The field's value in `suite`; `None` when the suite has no such field.
    pub(super) fn value(self, suite: &TestSuite) -> Option<Option<u32>> {
        match self {
            Self::Api(field) => field.value(suite),
            Self::Load(field) => field.value(suite),
            Self::Endpoint(id, field) => field.value(id, suite),
        }
    }

    /// What an empty input shows: for a field that falls back to another
    /// value, that value.
    pub(super) fn placeholder(self, suite: &TestSuite, timeout: Option<Duration>) -> SharedString {
        match self {
            Self::Api(field) => field.rule().placeholder.into(),
            Self::Load(field) => field.placeholder(timeout),
            Self::Endpoint(_, field) => field.placeholder(suite),
        }
    }

    /// Sets the field in `suite`; false if that changed nothing.
    pub(super) fn set(self, suite: &mut Arc<TestSuite>, value: Option<u32>) -> bool {
        match self {
            Self::Api(field) => field.set(suite, value),
            Self::Load(field) => field.set(suite, value),
            Self::Endpoint(id, field) => field.set(id, suite, value),
        }
    }
}

pub(super) fn value_text(value: Option<u32>) -> String {
    value.map(|value| value.to_string()).unwrap_or_default()
}

/// The input of a number field, wired to the view's typed edits.
pub(super) struct NumberInput {
    pub(super) field: NumberField,
    pub(super) input: Entity<InputState>,
    /// The input's placeholder, kept by [`TestSuiteView::sync_placeholders`].
    placeholder: SharedString,
    _subscription: Subscription,
}

impl NumberInput {
    pub(super) fn new(
        field: NumberField,
        window: &mut Window,
        cx: &mut Context<TestSuiteView>,
    ) -> Self {
        let placeholder = field.rule().placeholder;
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |this, input, event, window, cx| match event {
                InputEvent::Change => {
                    let text = input.read(cx).value();
                    this.number_typed(field, &text, cx)
                }
                InputEvent::PressEnter { .. } | InputEvent::Blur => this.finish_numbers(window, cx),
                InputEvent::Focus => {}
            },
        );
        Self {
            field,
            input,
            placeholder: placeholder.into(),
            _subscription: subscription,
        }
    }
}

/// The input in `inputs` for `field`.
pub(super) fn number_input(inputs: &[NumberInput], field: NumberField) -> Option<&NumberInput> {
    inputs.iter().find(|input| input.field == field)
}

impl TestSuiteView {
    fn number_typed(&mut self, field: NumberField, text: &str, cx: &mut Context<Self>) {
        cx.notify();
        if let Some(value) = field.parse(text) {
            self.type_edit(TypedEdit::Number(field, value), cx);
        }
    }

    /// Saves typed numbers now and puts the stored value back in fields left
    /// with text that isn't one.
    pub(super) fn finish_numbers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.emit_pending(cx);
        self.sync_number_inputs(true, window, cx);
        cx.notify();
    }

    /// Shows the draft's numbers in the body's inputs, by
    /// [`super::typed::TypedEdits::replaces_input`].
    pub(super) fn sync_number_inputs(
        &mut self,
        restore: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = self.draft.as_deref() else {
            return;
        };
        for number in self.body.number_inputs() {
            let Some(value) = number.field.value(draft) else {
                continue;
            };
            let shown = number.field.parse(&number.input.read(cx).value());
            let key = FieldKey::Number(number.field);
            if self.typed.replaces_input(key, shown, &value, restore) {
                number.input.update(cx, |input, cx| {
                    input.set_value(value_text(value), window, cx)
                });
            }
        }
        self.sync_placeholders(window, cx);
    }

    /// Gives each input the placeholder [`NumberField::placeholder`] says,
    /// from the draft and the Requests settings.
    pub(super) fn sync_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.draft.clone() else {
            return;
        };
        let timeout = AppSettings::get(cx).requests.timeout();
        for number in self.body.number_inputs_mut() {
            let text = number.field.placeholder(&draft, timeout);
            if number.placeholder != text {
                number.placeholder = text.clone();
                number
                    .input
                    .update(cx, |input, cx| input.set_placeholder(text, window, cx));
            }
        }
    }

    #[cfg(test)]
    pub(super) fn number_input(&self, field: NumberField) -> Option<Entity<InputState>> {
        number_input(self.body.number_inputs(), field).map(|number| number.input.clone())
    }
}

pub(super) fn field_label(text: &'static str, cx: &Context<TestSuiteView>) -> impl IntoElement {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

/// A labelled number input with its unit, and what's wrong with its text.
pub(super) fn render_number_field(
    title: &'static str,
    unit: &'static str,
    number: &NumberInput,
    cx: &Context<TestSuiteView>,
) -> impl IntoElement {
    let theme = cx.theme();
    let problem = number.field.problem(&number.input.read(cx).value());
    v_flex()
        .gap_0p5()
        .child(field_label(title, cx))
        .child(
            h_flex()
                .gap_1p5()
                .child(
                    div()
                        .w(px(72.))
                        .child(Input::new(&number.input).small().aria_label(title)),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(unit),
                ),
        )
        .children(problem.map(|text| div().text_xs().text_color(theme.danger).child(text)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeat_is_at_least_one_and_delay_any_whole_number() {
        assert_eq!(
            NumberField::Api(ApiField::Repeat).parse(" 3 "),
            Some(Some(3))
        );
        assert_eq!(NumberField::Api(ApiField::Repeat).parse("0"), None);
        assert_eq!(NumberField::Api(ApiField::Repeat).parse("1.5"), None);
        assert_eq!(
            NumberField::Api(ApiField::DelayMs).parse("0"),
            Some(Some(0))
        );
        assert_eq!(NumberField::Api(ApiField::DelayMs).parse("-1"), None);
        assert_eq!(NumberField::Api(ApiField::DelayMs).parse(""), None);
        assert!(NumberField::Api(ApiField::Repeat).problem("0").is_some());
        assert_eq!(NumberField::Api(ApiField::DelayMs).problem("250"), None);
    }

    #[test]
    fn weights_are_at_least_one_and_thresholds_optional() {
        let id = Uuid::new_v4();
        let (weight, warning) = (
            NumberField::Endpoint(id, EndpointField::Weight),
            NumberField::Endpoint(id, EndpointField::WarningMs),
        );
        assert_eq!(weight.parse("2"), Some(Some(2)));
        assert_eq!(weight.parse("0"), None);
        assert_eq!(weight.parse(""), None);
        assert!(weight.problem("x").is_some());
        assert_eq!(warning.parse(" "), Some(None));
        assert_eq!(warning.parse("250"), Some(Some(250)));
        assert_eq!(warning.parse("0"), None);
        assert_eq!(
            NumberField::Endpoint(id, EndpointField::DangerMs).problem("-5"),
            warning.problem("0")
        );
    }

    #[test]
    fn load_amounts_are_at_least_one_and_timeout_optional() {
        for field in [
            NumberField::Load(LoadField::VirtualUsers),
            NumberField::Load(LoadField::RequestsPerSecond),
            NumberField::Load(LoadField::DurationMinutes),
        ] {
            assert_eq!(field.parse("0"), None);
            assert_eq!(field.parse(""), None);
            assert_eq!(field.parse("5"), Some(Some(5)));
        }
        assert_eq!(
            NumberField::Load(LoadField::TimeoutMs).parse(""),
            Some(None)
        );
        assert_eq!(NumberField::Load(LoadField::TimeoutMs).parse("0"), None);
        let (seconds, minutes) = (
            NumberField::Load(LoadField::DurationSeconds),
            NumberField::Load(LoadField::DurationMinutes),
        );
        assert_eq!(seconds.parse("86400"), Some(Some(86_400)));
        assert_eq!(seconds.parse("86401"), None);
        assert_eq!(minutes.parse("1440"), Some(Some(1_440)));
        assert_eq!(minutes.parse("4294967295"), None);
        assert!(minutes.problem("1441").is_some());
        assert_eq!(
            NumberField::Load(LoadField::DangerMs).parse("750"),
            Some(Some(750))
        );
    }
}
