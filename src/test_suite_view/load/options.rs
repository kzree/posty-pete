//! A load test's load (virtual users or requests per second, capped by
//! Settings › Requests), duration, request timeout and thresholds.

use std::sync::Arc;

use domain::{
    settings::RequestSettings,
    test_suite::{self, LoadModel, LoadTest, RunDuration, TestSuite, Thresholds},
};
use gpui::{Context, Pixels, Window, px};

use super::{LoadPage, ORDER_PROBLEM};
use crate::test_suite_view::{SuiteBody, TestSuiteView, number_field::NumberField};

mod render;

/// The test's own number fields, each with an input on the page.
pub(in crate::test_suite_view) const TEST_FIELDS: [NumberField; 7] = [
    NumberField::VirtualUsers,
    NumberField::RequestsPerSecond,
    NumberField::DurationSeconds,
    NumberField::DurationMinutes,
    NumberField::TimeoutMs,
    NumberField::WarningMs,
    NumberField::DangerMs,
];

const NUMBER_WIDTH: Pixels = px(72.);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::test_suite_view) enum LoadKind {
    VirtualUsers,
    RequestsPerSecond,
}

impl LoadKind {
    const ALL: [Self; 2] = [Self::VirtualUsers, Self::RequestsPerSecond];

    fn of(load: LoadModel) -> Self {
        match load {
            LoadModel::VirtualUsers(_) => Self::VirtualUsers,
            LoadModel::RequestsPerSecond(_) => Self::RequestsPerSecond,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::VirtualUsers => "Virtual users",
            Self::RequestsPerSecond => "Requests per second",
        }
    }

    fn with(self, amount: u32) -> LoadModel {
        match self {
            Self::VirtualUsers => LoadModel::VirtualUsers(amount),
            Self::RequestsPerSecond => LoadModel::RequestsPerSecond(amount),
        }
    }
}

/// The unit a fixed duration is typed in; the test stores seconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::test_suite_view) enum DurationUnit {
    Seconds,
    Minutes,
}

impl DurationUnit {
    const ALL: [Self; 2] = [Self::Seconds, Self::Minutes];

    /// Minutes for whole minutes, else seconds.
    pub(in crate::test_suite_view) fn for_duration(duration: RunDuration) -> Self {
        match duration {
            RunDuration::Fixed(secs) if secs >= 60 && secs % 60 == 0 => Self::Minutes,
            _ => Self::Seconds,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Seconds => "seconds",
            Self::Minutes => "minutes",
        }
    }

    fn field(self) -> NumberField {
        match self {
            Self::Seconds => NumberField::DurationSeconds,
            Self::Minutes => NumberField::DurationMinutes,
        }
    }
}

fn amount(load: LoadModel) -> u32 {
    match load {
        LoadModel::VirtualUsers(n) | LoadModel::RequestsPerSecond(n) => n,
    }
}

/// A test field's value in `suite`; `None` without that field, as for the
/// load kind or duration not chosen.
pub(in crate::test_suite_view) fn load_number(
    field: NumberField,
    suite: &TestSuite,
) -> Option<Option<u32>> {
    let test = suite.load()?;
    let value = match (field, test.load, test.duration) {
        (NumberField::VirtualUsers, LoadModel::VirtualUsers(n), _)
        | (NumberField::RequestsPerSecond, LoadModel::RequestsPerSecond(n), _)
        | (NumberField::DurationSeconds, _, RunDuration::Fixed(n)) => Some(n),
        (NumberField::DurationMinutes, _, RunDuration::Fixed(secs)) if secs % 60 == 0 => {
            Some(secs / 60)
        }
        (NumberField::TimeoutMs, ..) => test.timeout_ms,
        (NumberField::WarningMs, ..) => test.thresholds.warning_ms,
        (NumberField::DangerMs, ..) => test.thresholds.danger_ms,
        _ => return None,
    };
    Some(value)
}

/// Sets a test field in `suite`; false if that changed nothing or the
/// field isn't there.
pub(in crate::test_suite_view) fn set_load_number(
    field: NumberField,
    suite: &mut Arc<TestSuite>,
    value: Option<u32>,
) -> bool {
    let Some(test) = suite.load() else {
        return false;
    };
    let thresholds = test.thresholds;
    let fixed = matches!(test.duration, RunDuration::Fixed(_));
    let kind = LoadKind::of(test.load);
    match (field, value) {
        (NumberField::VirtualUsers, Some(n)) if kind == LoadKind::VirtualUsers => {
            test_suite::set_load_model(suite, LoadModel::VirtualUsers(n))
        }
        (NumberField::RequestsPerSecond, Some(n)) if kind == LoadKind::RequestsPerSecond => {
            test_suite::set_load_model(suite, LoadModel::RequestsPerSecond(n))
        }
        (NumberField::DurationSeconds, Some(secs)) if fixed => {
            test_suite::set_run_duration(suite, RunDuration::Fixed(secs))
        }
        (NumberField::DurationMinutes, Some(minutes)) if fixed => {
            test_suite::set_run_duration(suite, RunDuration::Fixed(minutes.saturating_mul(60)))
        }
        (NumberField::TimeoutMs, ms) => test_suite::set_load_timeout(suite, ms),
        (NumberField::WarningMs, ms) => test_suite::set_load_thresholds(
            suite,
            Thresholds {
                warning_ms: ms,
                ..thresholds
            },
        ),
        (NumberField::DangerMs, ms) => test_suite::set_load_thresholds(
            suite,
            Thresholds {
                danger_ms: ms,
                ..thresholds
            },
        ),
        _ => false,
    }
}

/// The Settings › Requests cap for the load, and whether the load is above
/// it, so it runs at the cap.
pub(in crate::test_suite_view) fn load_cap(
    load: LoadModel,
    requests: &RequestSettings,
) -> (u32, bool) {
    let cap = match load {
        LoadModel::VirtualUsers(_) => requests.load_max_virtual_users(),
        LoadModel::RequestsPerSecond(_) => requests.load_max_requests_per_second(),
    };
    (cap, amount(load) > cap)
}

fn cap_text(load: LoadModel, requests: &RequestSettings) -> (String, bool) {
    let (cap, clamped) = load_cap(load, requests);
    let unit = match load {
        LoadModel::VirtualUsers(_) => "users",
        LoadModel::RequestsPerSecond(_) => "req/s",
    };
    let text = if clamped {
        format!("Above the cap of {cap} {unit} in Settings › Requests, so it runs at {cap}.")
    } else {
        format!("Up to {cap} {unit}, the cap in Settings › Requests.")
    };
    (text, clamped)
}

/// What an empty timeout uses.
pub(in crate::test_suite_view) fn timeout_hint(requests: &RequestSettings) -> String {
    match requests.timeout_secs {
        0 => "Empty: no timeout, from Settings › Requests.".into(),
        secs => format!("Empty: {secs} s, from Settings › Requests."),
    }
}

/// What's wrong with the test's thresholds, if anything.
pub(in crate::test_suite_view) fn thresholds_problem(test: &LoadTest) -> Option<&'static str> {
    (!test.thresholds.is_ordered()).then_some(ORDER_PROBLEM)
}

impl TestSuiteView {
    fn load_page_mut(&mut self) -> Option<&mut LoadPage> {
        match &mut self.body {
            SuiteBody::Load(page) => Some(page),
            SuiteBody::Api(_) => None,
        }
    }

    /// Switches between virtual users and requests per second, keeping the
    /// number.
    pub(in crate::test_suite_view) fn set_load_kind(
        &mut self,
        kind: LoadKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_numbers(window, cx);
        let Some(load) = self.draft.as_ref().and_then(|s| s.load()).map(|t| t.load) else {
            return;
        };
        self.commit(cx, |suite| {
            test_suite::set_load_model(suite, kind.with(amount(load)))
        });
        self.sync_number_inputs(true, window, cx);
    }

    /// Runs the test until stopped, or for its last fixed duration (a minute
    /// at first).
    pub(in crate::test_suite_view) fn set_run_until_stopped(
        &mut self,
        until_stopped: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_numbers(window, cx);
        let Some(duration) = self
            .draft
            .as_ref()
            .and_then(|s| s.load())
            .map(|t| t.duration)
        else {
            return;
        };
        let Some(page) = self.load_page_mut() else {
            return;
        };
        let duration = match (until_stopped, duration) {
            (true, RunDuration::Fixed(secs)) => {
                page.last_fixed_secs = Some(secs);
                RunDuration::Indefinite
            }
            (false, RunDuration::Indefinite) => page
                .last_fixed_secs
                .map_or(RunDuration::default(), RunDuration::Fixed),
            _ => return,
        };
        page.duration_unit = DurationUnit::for_duration(duration);
        self.commit(cx, |suite| test_suite::set_run_duration(suite, duration));
        self.sync_number_inputs(true, window, cx);
    }

    /// Types the fixed duration in `unit`; switching to minutes rounds it to
    /// the nearest whole minute.
    pub(in crate::test_suite_view) fn set_duration_unit(
        &mut self,
        unit: DurationUnit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_numbers(window, cx);
        let duration = self
            .draft
            .as_ref()
            .and_then(|s| s.load())
            .map(|t| t.duration);
        let Some(page) = self.load_page_mut() else {
            return;
        };
        page.duration_unit = unit;
        if let (DurationUnit::Minutes, Some(RunDuration::Fixed(secs))) = (unit, duration) {
            let rounded = secs.saturating_add(30) / 60 * 60;
            self.commit(cx, |suite| {
                test_suite::set_run_duration(suite, RunDuration::Fixed(rounded.max(60)))
            });
        }
        self.sync_number_inputs(true, window, cx);
        cx.notify();
    }

    /// Picks the duration unit for a newly shown suite, and seconds when
    /// the duration is no longer whole minutes.
    pub(in crate::test_suite_view) fn sync_duration_unit(&mut self, new_suite: bool) {
        let Some(duration) = self
            .draft
            .as_ref()
            .and_then(|s| s.load())
            .map(|t| t.duration)
        else {
            return;
        };
        let Some(page) = self.load_page_mut() else {
            return;
        };
        let derived = DurationUnit::for_duration(duration);
        if new_suite
            || (page.duration_unit == DurationUnit::Minutes && derived != page.duration_unit)
        {
            page.duration_unit = derived;
        }
    }

    #[cfg(test)]
    pub(in crate::test_suite_view) fn duration_unit(&self) -> Option<DurationUnit> {
        match &self.body {
            SuiteBody::Load(page) => Some(page.duration_unit),
            SuiteBody::Api(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use domain::test_suite::test_support::load_test;

    use super::*;

    fn requests(users: u32, rate: u32) -> RequestSettings {
        RequestSettings {
            load_max_virtual_users: users,
            load_max_requests_per_second: rate,
            ..RequestSettings::default()
        }
    }

    #[test]
    fn load_fields_follow_the_chosen_kind_and_duration() {
        let mut suite = Arc::new(load_test(None, Vec::new()));
        assert_eq!(
            load_number(NumberField::VirtualUsers, &suite),
            Some(Some(10))
        );
        assert_eq!(load_number(NumberField::RequestsPerSecond, &suite), None);
        assert_eq!(
            load_number(NumberField::DurationMinutes, &suite),
            Some(Some(1))
        );
        assert_eq!(load_number(NumberField::TimeoutMs, &suite), Some(None));

        assert!(!set_load_number(
            NumberField::RequestsPerSecond,
            &mut suite,
            Some(5)
        ));
        assert!(set_load_number(
            NumberField::VirtualUsers,
            &mut suite,
            Some(40)
        ));
        assert!(!set_load_number(
            NumberField::VirtualUsers,
            &mut suite,
            None
        ));
        assert!(set_load_number(
            NumberField::DurationSeconds,
            &mut suite,
            Some(90)
        ));
        assert_eq!(load_number(NumberField::DurationMinutes, &suite), None);
        assert!(set_load_number(
            NumberField::DurationMinutes,
            &mut suite,
            Some(3)
        ));
        assert!(set_load_number(
            NumberField::TimeoutMs,
            &mut suite,
            Some(1500)
        ));
        assert!(set_load_number(
            NumberField::DangerMs,
            &mut suite,
            Some(800)
        ));
        assert!(set_load_number(
            NumberField::WarningMs,
            &mut suite,
            Some(900)
        ));
        let test = suite.load().unwrap();
        assert_eq!(test.load, LoadModel::VirtualUsers(40));
        assert_eq!(test.duration, RunDuration::Fixed(180));
        assert_eq!(test.timeout_ms, Some(1500));
        assert_eq!(thresholds_problem(test), Some(ORDER_PROBLEM));

        Arc::make_mut(&mut suite).load_mut().unwrap().duration = RunDuration::Indefinite;
        assert_eq!(load_number(NumberField::DurationSeconds, &suite), None);
        assert!(!set_load_number(
            NumberField::DurationSeconds,
            &mut suite,
            Some(5)
        ));
    }

    #[test]
    fn load_above_the_cap_is_flagged() {
        let caps = requests(500, 2_000);
        assert_eq!(load_cap(LoadModel::VirtualUsers(500), &caps), (500, false));
        assert_eq!(load_cap(LoadModel::VirtualUsers(501), &caps), (500, true));
        assert_eq!(
            load_cap(LoadModel::RequestsPerSecond(2_500), &caps),
            (2_000, true)
        );
        assert_eq!(
            load_cap(LoadModel::VirtualUsers(5), &requests(0, 0)),
            (1, true)
        );
        assert!(
            cap_text(LoadModel::VirtualUsers(501), &caps)
                .0
                .contains("runs at 500")
        );
    }

    #[test]
    fn duration_unit_is_minutes_for_whole_minutes() {
        assert_eq!(
            DurationUnit::for_duration(RunDuration::Fixed(120)),
            DurationUnit::Minutes
        );
        assert_eq!(
            DurationUnit::for_duration(RunDuration::Fixed(90)),
            DurationUnit::Seconds
        );
        assert_eq!(
            DurationUnit::for_duration(RunDuration::Fixed(30)),
            DurationUnit::Seconds
        );
        assert_eq!(
            DurationUnit::for_duration(RunDuration::Indefinite),
            DurationUnit::Seconds
        );
    }

    #[test]
    fn timeout_hint_names_the_setting() {
        assert_eq!(
            timeout_hint(&RequestSettings::default()),
            "Empty: 30 s, from Settings › Requests."
        );
        let none = RequestSettings {
            timeout_secs: 0,
            ..RequestSettings::default()
        };
        assert_eq!(
            timeout_hint(&none),
            "Empty: no timeout, from Settings › Requests."
        );
    }
}
