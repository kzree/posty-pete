use domain::test_suite::{
    LoadModel, LoadTest, RunDuration, Thresholds,
    test_support::{load_endpoint, load_test},
};

use super::*;
use crate::{
    settings::AppSettings,
    test_suite_view::{
        load::{
            EndpointField, ORDER_PROBLEM,
            options::{DurationUnit, LoadField, LoadKind, thresholds_problem},
        },
        number_field::NumberField,
    },
};

fn test(suite: &TestSuite) -> LoadTest {
    suite.load().unwrap().clone()
}

fn number(
    view: &Entity<TestSuiteView>,
    field: NumberField,
    cx: &mut VisualTestContext,
) -> Entity<InputState> {
    view.read_with(cx, |view, _| view.number_input(field).unwrap())
}

fn text(input: &Entity<InputState>, cx: &mut VisualTestContext) -> String {
    input.read_with(cx, |input, _| input.value().to_string())
}

fn placeholder(input: &Entity<InputState>, cx: &mut VisualTestContext) -> String {
    input.read_with(cx, |input, _| {
        input.presentation().placeholder().to_string()
    })
}

fn settle(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(SAVE_DELAY);
    cx.run_until_parked();
}

#[gpui::test]
fn switching_the_load_kind_keeps_the_number(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = load_test(None, Vec::new());
    let (view, events, cx) = open(&f, &suite, cx);
    let users = number(&view, NumberField::Load(LoadField::VirtualUsers), cx);
    assert_eq!(text(&users, cx), "10");

    type_into(&users, "40", cx);
    assert!(events.borrow().is_empty());
    settle(cx);
    assert_eq!(
        test(&last_emitted(&events)).load,
        LoadModel::VirtualUsers(40)
    );

    view.update_in(cx, |view, window, cx| {
        view.set_load_kind(LoadKind::RequestsPerSecond, window, cx)
    });
    assert_eq!(
        test(&last_emitted(&events)).load,
        LoadModel::RequestsPerSecond(40)
    );
    let rate = number(&view, NumberField::Load(LoadField::RequestsPerSecond), cx);
    assert_eq!(text(&rate, cx), "40");

    let saved = events.borrow().len();
    type_into(&rate, "0", cx);
    settle(cx);
    assert_eq!(events.borrow().len(), saved);
    assert!(
        NumberField::Load(LoadField::RequestsPerSecond)
            .problem("0")
            .is_some()
    );
    view.update_in(cx, |view, window, cx| view.finish_numbers(window, cx));
    assert_eq!(text(&rate, cx), "40");
}

#[gpui::test]
fn durations_are_typed_in_seconds_or_minutes_or_run_until_stopped(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = load_test(None, Vec::new());
    let (view, events, cx) = open(&f, &suite, cx);
    let unit = |cx: &mut VisualTestContext| view.read_with(cx, |view, _| view.duration_unit());
    assert_eq!(unit(cx), Some(DurationUnit::Minutes));
    let minutes = number(&view, NumberField::Load(LoadField::DurationMinutes), cx);
    let seconds = number(&view, NumberField::Load(LoadField::DurationSeconds), cx);
    assert_eq!(text(&minutes, cx), "1");

    type_into(&minutes, "5", cx);
    settle(cx);
    assert_eq!(
        test(&last_emitted(&events)).duration,
        RunDuration::Fixed(300)
    );

    view.update_in(cx, |view, window, cx| {
        view.set_duration_unit(DurationUnit::Seconds, window, cx)
    });
    assert_eq!(text(&seconds, cx), "300");
    type_into(&seconds, "90", cx);
    settle(cx);
    assert_eq!(
        test(&last_emitted(&events)).duration,
        RunDuration::Fixed(90)
    );

    view.update_in(cx, |view, window, cx| {
        view.set_duration_unit(DurationUnit::Minutes, window, cx)
    });
    assert_eq!(
        test(&last_emitted(&events)).duration,
        RunDuration::Fixed(120)
    );
    assert_eq!(text(&minutes, cx), "2");

    view.update_in(cx, |view, window, cx| {
        view.set_run_until_stopped(true, window, cx)
    });
    assert_eq!(
        test(&last_emitted(&events)).duration,
        RunDuration::Indefinite
    );
    view.update_in(cx, |view, window, cx| {
        view.set_run_until_stopped(false, window, cx)
    });
    assert_eq!(
        test(&last_emitted(&events)).duration,
        RunDuration::Fixed(120)
    );
    assert_eq!(unit(cx), Some(DurationUnit::Minutes));
}

#[gpui::test]
fn timeout_and_thresholds_save_and_fill_endpoint_placeholders(cx: &mut TestAppContext) {
    let f = fixture();
    let endpoint = load_endpoint(f.health, 1);
    let id = endpoint.id;
    let suite = load_test(Some(f.collection.id), vec![endpoint]);
    let (view, events, cx) = open(&f, &suite, cx);
    let timeout = number(&view, NumberField::Load(LoadField::TimeoutMs), cx);
    let endpoint_warning = number(
        &view,
        NumberField::Endpoint(id, EndpointField::WarningMs),
        cx,
    );
    assert_eq!(text(&timeout, cx), "");
    assert_eq!(placeholder(&timeout, cx), "30000");
    assert_eq!(placeholder(&endpoint_warning, cx), "Off");

    type_into(&timeout, "1500", cx);
    type_into(
        &number(&view, NumberField::Load(LoadField::WarningMs), cx),
        "300",
        cx,
    );
    type_into(
        &number(&view, NumberField::Load(LoadField::DangerMs), cx),
        "200",
        cx,
    );
    settle(cx);
    let saved = test(&last_emitted(&events));
    assert_eq!(saved.timeout_ms, Some(1500));
    assert_eq!(
        saved.thresholds,
        Thresholds {
            warning_ms: Some(300),
            danger_ms: Some(200),
        }
    );
    assert_eq!(thresholds_problem(&saved), Some(ORDER_PROBLEM));

    view.update_in(cx, |view, window, cx| view.finish_numbers(window, cx));
    assert_eq!(placeholder(&endpoint_warning, cx), "300");
    assert_eq!(
        placeholder(
            &number(
                &view,
                NumberField::Endpoint(id, EndpointField::DangerMs),
                cx
            ),
            cx
        ),
        "200"
    );

    type_into(&timeout, "", cx);
    settle(cx);
    assert_eq!(test(&last_emitted(&events)).timeout_ms, None);

    cx.update(|_, cx| AppSettings::update(cx, |s| s.requests.timeout_secs = 0));
    view.update_in(cx, |view, window, cx| view.sync_placeholders(window, cx));
    assert_eq!(placeholder(&timeout, cx), "None");
}
