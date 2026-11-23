use std::fs;

use domain::{
    response::StatusClass,
    store::test_support::TempDir,
    test_suite::{ApiOptions, DataPreview},
};

use super::*;
use crate::test_suite_view::{
    api::options::{ApiField, PreviewState},
    number_field::NumberField,
};

fn options(suite: &TestSuite) -> &ApiOptions {
    let api = suite.api().unwrap();
    &api.options
}

fn option_input(
    view: &Entity<TestSuiteView>,
    field: NumberField,
    cx: &mut VisualTestContext,
) -> Entity<InputState> {
    view.read_with(cx, |view, _| view.number_input(field).unwrap())
}

fn input_text(input: &Entity<InputState>, cx: &mut VisualTestContext) -> String {
    input.read_with(cx, |input, _| input.value().to_string())
}

fn preview(view: &Entity<TestSuiteView>, cx: &mut VisualTestContext) -> Option<PreviewState> {
    view.read_with(cx, |view, _| view.preview_state().cloned())
}

#[gpui::test]
fn repeat_and_delay_save_after_typing_pauses(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = api_suite(Some(f.collection.id), Vec::new());
    let (view, events, cx) = open(&f, &suite, cx);
    let (repeat, delay) = (
        option_input(&view, NumberField::Api(ApiField::Repeat), cx),
        option_input(&view, NumberField::Api(ApiField::DelayMs), cx),
    );
    assert_eq!(input_text(&repeat, cx), "1");
    assert_eq!(input_text(&delay, cx), "0");

    type_into(&repeat, "3", cx);
    type_into(&delay, "250", cx);
    assert!(events.borrow().is_empty());
    cx.executor().advance_clock(SAVE_DELAY);
    cx.run_until_parked();
    assert_eq!(
        *options(&last_emitted(&events)),
        ApiOptions {
            repeat: 3,
            delay_ms: 250,
            data_file: None,
        }
    );

    type_into(&repeat, "0", cx);
    cx.executor().advance_clock(SAVE_DELAY);
    cx.run_until_parked();
    assert_eq!(events.borrow().len(), 1);
    view.update_in(cx, |view, window, cx| view.finish_numbers(window, cx));
    assert_eq!(input_text(&repeat, cx), "3");
}

#[gpui::test]
fn a_reload_while_typing_keeps_the_typed_option(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = api_suite(Some(f.collection.id), Vec::new());
    let (view, events, cx) = open(&f, &suite, cx);
    let repeat = option_input(&view, NumberField::Api(ApiField::Repeat), cx);
    let delay = option_input(&view, NumberField::Api(ApiField::DelayMs), cx);
    type_into(&repeat, "5", cx);

    let mut stored = suite.clone();
    let api = stored.api_mut().unwrap();
    api.options.delay_ms = 100;
    api.options.data_file = Some("missing.csv".into());
    let shown = shown(&f, &stored, None);
    view.update_in(cx, |view, window, cx| {
        view.show(stored.id, shown, window, cx)
    });
    assert_eq!(input_text(&repeat, cx), "5");
    assert_eq!(input_text(&delay, cx), "100");

    cx.executor().advance_clock(SAVE_DELAY);
    cx.run_until_parked();
    assert_eq!(
        *options(&last_emitted(&events)),
        ApiOptions {
            repeat: 5,
            delay_ms: 100,
            data_file: Some("missing.csv".into()),
        }
    );
}

#[gpui::test]
fn a_reload_keeps_text_that_isnt_a_value_yet(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = api_suite(Some(f.collection.id), Vec::new());
    let (view, _, cx) = open(&f, &suite, cx);
    let repeat = option_input(&view, NumberField::Api(ApiField::Repeat), cx);
    let name = view.read_with(cx, |view, _| view.name.clone());
    type_into(&repeat, "", cx);
    type_into(&name, " ", cx);

    let mut stored = suite.clone();
    stored.name = "Renamed".into();
    let api = stored.api_mut().unwrap();
    api.options.repeat = 4;
    let shown = shown(&f, &stored, None);
    view.update_in(cx, |view, window, cx| {
        view.show(stored.id, shown, window, cx)
    });
    assert_eq!(input_text(&repeat, cx), "");
    assert_eq!(input_text(&name, cx), " ");

    view.update_in(cx, |view, window, cx| view.finish_numbers(window, cx));
    assert_eq!(input_text(&repeat, cx), "4");
}

#[gpui::test]
fn a_data_file_saves_right_away_and_is_previewed(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = api_suite(None, Vec::new());
    let (view, events, cx) = open(&f, &suite, cx);
    let dir = TempDir::new();
    fs::create_dir_all(dir.path()).unwrap();
    let path = dir.path().join("users.csv");
    fs::write(&path, "user,pass\nann,1\nbob,2\ncid,3\ndee,4\n").unwrap();

    view.update(cx, |view, cx| view.set_data_file(Some(path.clone()), cx));
    assert_eq!(
        options(&last_emitted(&events)).data_file.as_ref(),
        Some(&path)
    );
    assert_eq!(preview(&view, cx), Some(PreviewState::Reading));
    cx.run_until_parked();
    assert_eq!(
        preview(&view, cx),
        Some(PreviewState::Ready(DataPreview {
            columns: vec!["user".into(), "pass".into()],
            rows: vec![
                vec!["ann".into(), "1".into()],
                vec!["bob".into(), "2".into()],
                vec!["cid".into(), "3".into()],
            ],
            total_rows: 4,
        }))
    );

    view.update(cx, |view, cx| view.set_data_file(None, cx));
    assert_eq!(options(&last_emitted(&events)).data_file, None);
    assert_eq!(preview(&view, cx), None);

    let missing = dir.path().join("missing.json");
    view.update(cx, |view, cx| view.set_data_file(Some(missing), cx));
    cx.run_until_parked();
    let state = preview(&view, cx);
    assert!(
        matches!(&state, Some(PreviewState::Failed(error))
            if error.starts_with("Couldn't read the data file")),
        "{state:?}"
    );
}

#[gpui::test]
fn generated_steps_follow_tree_order_and_check_for_2xx(cx: &mut TestAppContext) {
    let f = fixture();
    let users = f
        .collection
        .items
        .iter()
        .find_map(|item| match item {
            Item::Folder(folder) => Some(folder.id),
            Item::Request(_) => None,
        })
        .unwrap();
    let suite = api_suite(Some(f.collection.id), vec![Step::new(f.ping)]);
    let (view, events, cx) = open(&f, &suite, cx);

    view.update(cx, |view, cx| {
        view.generate_steps(f.collection.id, Some(users), cx);
        view.generate_steps(f.collection.id, None, cx);
    });
    assert_eq!(events.borrow().len(), 2);
    let last = last_emitted(&events);
    let api = last.api().unwrap();
    let requests: Vec<_> = api.steps.iter().map(|s| s.request).collect();
    assert_eq!(requests, [f.ping, f.get_user, f.get_user, f.health]);
    let two_xx = [Check::StatusClass {
        class: StatusClass::Success,
    }];
    assert!(api.steps[0].checks.is_empty());
    assert!(api.steps[1..].iter().all(|s| s.checks == two_xx));

    view.update(cx, |view, cx| {
        view.generate_steps(f.collection.id, Some(Uuid::new_v4()), cx)
    });
    assert_eq!(events.borrow().len(), 2);
}
