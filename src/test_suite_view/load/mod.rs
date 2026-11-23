//! A load test's page below the shared header: its current or last run,
//! then its load, duration, timeout and thresholds, then its endpoints.

use std::sync::Arc;

use domain::test_suite::{self, LoadEndpoint, LoadProgress, TestSuite, Thresholds};
use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, Window, div};
use gpui_component::v_flex;
use uuid::Uuid;

use super::{SuiteTab, TestSuiteView, number_field::NumberField, number_field::NumberInput};

use options::DurationUnit;

pub(super) mod endpoints;
pub(super) mod live;
pub(super) mod options;
mod past_run;

pub(super) const ORDER_PROBLEM: &str = "Danger must be at least the warning time.";

pub(super) struct LoadPage {
    /// The test's load, duration, timeout and threshold inputs, then each
    /// endpoint's weight and threshold inputs.
    pub(super) numbers: Vec<NumberInput>,
    pub(super) duration_unit: DurationUnit,
    /// The fixed duration before switching to until stopped, to go back to.
    pub(super) last_fixed_secs: Option<u32>,
    /// The test's current or last run, from [`TestSuiteView::set_load_run`].
    pub(super) run: Option<LoadProgress>,
}

impl LoadPage {
    pub(super) const RUN_DISABLED: &str = "Add an endpoint to run the load test";

    pub(super) fn new(window: &mut Window, cx: &mut Context<TestSuiteView>) -> Self {
        Self {
            numbers: options::TEST_FIELDS
                .map(|field| NumberInput::new(field, window, cx))
                .into(),
            duration_unit: DurationUnit::Seconds,
            last_fixed_secs: None,
            run: None,
        }
    }

    /// Forgets what belonged to the suite shown before.
    pub(super) fn reset(&mut self) {
        self.numbers
            .retain(|number| options::TEST_FIELDS.contains(&number.field));
        self.last_fixed_secs = None;
        self.run = None;
    }

    pub(super) fn is_running(&self) -> bool {
        self.run.as_ref().is_some_and(LoadProgress::is_running)
    }
}

/// An endpoint field's value in `suite`; `None` without that endpoint.
pub(super) fn endpoint_number(field: NumberField, suite: &TestSuite) -> Option<Option<u32>> {
    let (id, read): (Uuid, fn(&LoadEndpoint) -> Option<u32>) = match field {
        NumberField::EndpointWeight(id) => (id, |e| Some(e.weight)),
        NumberField::EndpointWarningMs(id) => (id, |e| e.thresholds?.warning_ms),
        NumberField::EndpointDangerMs(id) => (id, |e| e.thresholds?.danger_ms),
        _ => return None,
    };
    let endpoint = suite.load()?.endpoints.iter().find(|e| e.id == id)?;
    Some(read(endpoint))
}

/// Sets an endpoint field in `suite`; false if that changed nothing.
pub(super) fn set_endpoint_number(
    field: NumberField,
    suite: &mut Arc<TestSuite>,
    value: Option<u32>,
) -> bool {
    let thresholds = |id: Uuid, suite: &TestSuite| {
        let endpoint = suite.load()?.endpoints.iter().find(|e| e.id == id)?;
        Some(endpoint.thresholds.unwrap_or_default())
    };
    match field {
        NumberField::EndpointWeight(id) => {
            value.is_some_and(|weight| test_suite::set_endpoint_weight(suite, id, weight))
        }
        NumberField::EndpointWarningMs(id) => thresholds(id, suite).is_some_and(|own| {
            let own = Thresholds {
                warning_ms: value,
                ..own
            };
            test_suite::set_endpoint_thresholds(suite, id, Some(own))
        }),
        NumberField::EndpointDangerMs(id) => thresholds(id, suite).is_some_and(|own| {
            let own = Thresholds {
                danger_ms: value,
                ..own
            };
            test_suite::set_endpoint_thresholds(suite, id, Some(own))
        }),
        _ => false,
    }
}

impl TestSuiteView {
    pub(super) fn render_load_body(
        &self,
        suite: &TestSuite,
        page: &LoadPage,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if suite.load().is_none() {
            return div().into_any_element();
        }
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
            .children(self.render_load_run(cx))
            .child(self.render_load_options(suite, page, cx))
            .child(self.render_endpoints(suite, page, cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use domain::test_suite::test_support::{load_endpoint, load_test, request_ref};

    use super::*;

    #[test]
    fn endpoint_numbers_read_and_write_their_endpoint() {
        let endpoint = load_endpoint(request_ref(), 2);
        let id = endpoint.id;
        let mut suite = Arc::new(load_test(None, vec![endpoint]));
        let (weight, warning, danger) = (
            NumberField::EndpointWeight(id),
            NumberField::EndpointWarningMs(id),
            NumberField::EndpointDangerMs(id),
        );
        assert_eq!(weight.value(&suite), Some(Some(2)));
        assert_eq!(warning.value(&suite), Some(None));
        assert_eq!(
            NumberField::EndpointWeight(Uuid::new_v4()).value(&suite),
            None
        );

        assert!(weight.set(&mut suite, Some(5)));
        assert!(!weight.set(&mut suite, None));
        assert!(danger.set(&mut suite, Some(800)));
        assert!(warning.set(&mut suite, Some(300)));
        let endpoint = &suite.load().unwrap().endpoints[0];
        assert_eq!(endpoint.weight, 5);
        assert_eq!(
            endpoint.thresholds,
            Some(Thresholds {
                warning_ms: Some(300),
                danger_ms: Some(800),
            })
        );

        assert!(warning.set(&mut suite, None));
        assert!(danger.set(&mut suite, None));
        assert_eq!(suite.load().unwrap().endpoints[0].thresholds, None);
        assert!(!NumberField::EndpointDangerMs(Uuid::new_v4()).set(&mut suite, Some(1)));
    }
}
