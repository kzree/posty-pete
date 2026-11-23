//! A load test's page below the shared header: its current or last run,
//! then its load, duration, timeout and thresholds, then its endpoints.

use std::sync::Arc;

use domain::test_suite::{self, LoadEndpoint, LoadProgress, TestSuite, Thresholds};
use gpui::{AnyElement, Context, IntoElement, ParentElement, SharedString, Styled, Window, div};
use gpui_component::v_flex;
use uuid::Uuid;

use super::{
    SuiteTab, TestSuiteView,
    number_field::{NumberField, NumberInput, NumberRule},
};

use options::{DurationUnit, LoadField};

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
            numbers: LoadField::ALL
                .map(|field| NumberInput::new(NumberField::Load(field), window, cx))
                .into(),
            duration_unit: DurationUnit::Seconds,
            last_fixed_secs: None,
            run: None,
        }
    }

    /// Forgets what belonged to the suite shown before.
    pub(super) fn reset(&mut self) {
        self.numbers
            .retain(|number| matches!(number.field, NumberField::Load(_)));
        self.last_fixed_secs = None;
        self.run = None;
    }

    pub(super) fn is_running(&self) -> bool {
        self.run.as_ref().is_some_and(LoadProgress::is_running)
    }
}

/// An endpoint's weight or threshold override.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EndpointField {
    Weight,
    WarningMs,
    DangerMs,
}

impl EndpointField {
    pub(super) const ALL: [Self; 3] = [Self::Weight, Self::WarningMs, Self::DangerMs];

    pub(super) fn rule(self) -> NumberRule {
        match self {
            Self::Weight => NumberRule::FROM_ONE,
            Self::WarningMs | Self::DangerMs => NumberRule::OPTIONAL_MS,
        }
    }

    /// An empty threshold uses the test's, so it shows that.
    pub(super) fn placeholder(self, suite: &TestSuite) -> SharedString {
        let thresholds = suite.load().map(|test| test.thresholds).unwrap_or_default();
        let fallback = |ms: Option<u32>| {
            ms.map_or(
                SharedString::from(NumberRule::OPTIONAL_MS.placeholder),
                |ms| ms.to_string().into(),
            )
        };
        match self {
            Self::Weight => self.rule().placeholder.into(),
            Self::WarningMs => fallback(thresholds.warning_ms),
            Self::DangerMs => fallback(thresholds.danger_ms),
        }
    }

    /// The field's value for endpoint `id` in `suite`; `None` without that
    /// endpoint.
    pub(super) fn value(self, id: Uuid, suite: &TestSuite) -> Option<Option<u32>> {
        let endpoint = endpoint(id, suite)?;
        Some(match self {
            Self::Weight => Some(endpoint.weight),
            Self::WarningMs => endpoint.thresholds.and_then(|own| own.warning_ms),
            Self::DangerMs => endpoint.thresholds.and_then(|own| own.danger_ms),
        })
    }

    /// Sets the field of endpoint `id` in `suite`; false if that changed
    /// nothing.
    pub(super) fn set(self, id: Uuid, suite: &mut Arc<TestSuite>, value: Option<u32>) -> bool {
        let Some(own) = endpoint(id, suite).map(|e| e.thresholds.unwrap_or_default()) else {
            return false;
        };
        let own = match self {
            Self::Weight => {
                return value
                    .is_some_and(|weight| test_suite::set_endpoint_weight(suite, id, weight));
            }
            Self::WarningMs => Thresholds {
                warning_ms: value,
                ..own
            },
            Self::DangerMs => Thresholds {
                danger_ms: value,
                ..own
            },
        };
        test_suite::set_endpoint_thresholds(suite, id, Some(own))
    }
}

fn endpoint(id: Uuid, suite: &TestSuite) -> Option<&LoadEndpoint> {
    suite.load()?.endpoints.iter().find(|e| e.id == id)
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
            NumberField::Endpoint(id, EndpointField::Weight),
            NumberField::Endpoint(id, EndpointField::WarningMs),
            NumberField::Endpoint(id, EndpointField::DangerMs),
        );
        assert_eq!(weight.value(&suite), Some(Some(2)));
        assert_eq!(warning.value(&suite), Some(None));
        assert_eq!(
            NumberField::Endpoint(Uuid::new_v4(), EndpointField::Weight).value(&suite),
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
        assert!(
            !NumberField::Endpoint(Uuid::new_v4(), EndpointField::DangerMs)
                .set(&mut suite, Some(1))
        );
    }
}
