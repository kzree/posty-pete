use std::{cell::RefCell, rc::Rc};

use domain::{
    collection::{Folder, Item, SavedRequest},
    request::{HttpMethod, Request},
    test_suite::{
        Check, ExtractSource, Extraction, ReferenceProblem, Step, test_support::api_suite,
    },
};
use gpui::{TestAppContext, VisualTestContext};

use super::{
    api::{
        fields::{Field, SourceKind},
        step_details::Target,
        steps::step_rows,
    },
    number_field::NumberField,
    *,
};
use crate::test_support::{open_view, type_into};

struct Fixture {
    collection: Arc<Collection>,
    other: Arc<Collection>,
    /// In the folder Users.
    get_user: RequestRef,
    health: RequestRef,
    ping: RequestRef,
    staging: Uuid,
    production: Uuid,
}

fn fixture() -> Fixture {
    let mut api = Collection::new("API");
    let folder = Folder::new("Users");
    let folder_id = folder.id;
    let get_user = SavedRequest::new(
        "Get user",
        Request {
            method: HttpMethod::Post,
            ..Request::default()
        },
    );
    let health = SavedRequest::new("Health", Request::default());
    let reference = |collection: &Collection, saved: &SavedRequest| RequestRef {
        collection_id: collection.id,
        request_id: saved.id,
    };
    let (get_user_ref, health_ref) = (reference(&api, &get_user), reference(&api, &health));
    api.add_item(None, Item::Folder(folder));
    api.add_item(Some(folder_id), Item::Request(get_user));
    api.add_item(None, Item::Request(health));
    let (staging, production) = (Environment::new("Staging"), Environment::new("Production"));
    let (staging_id, production_id) = (staging.id, production.id);
    api.environments = vec![staging, production];
    let mut other = Collection::new("Other");
    let ping = SavedRequest::new("Ping", Request::default());
    let ping_ref = reference(&other, &ping);
    other.add_item(None, Item::Request(ping));
    Fixture {
        collection: Arc::new(api),
        other: Arc::new(other),
        get_user: get_user_ref,
        health: health_ref,
        ping: ping_ref,
        staging: staging_id,
        production: production_id,
    }
}

fn shown(f: &Fixture, suite: &TestSuite, active: Option<Uuid>) -> Shown {
    Shown::Suite(ShownSuite {
        suite: Arc::new(suite.clone()),
        collections: vec![f.collection.clone(), f.other.clone()],
        shared: Vec::new(),
        active_environment: active,
    })
}

#[test]
fn chosen_environment_falls_back_to_the_active_one() {
    let f = fixture();
    let c = &f.collection;
    assert_eq!(
        chosen_environment(c, None, Some(f.staging)),
        Some(f.staging)
    );
    assert_eq!(chosen_environment(c, None, None), None);
    assert_eq!(
        chosen_environment(c, Some(Some(f.production)), Some(f.staging)),
        Some(f.production)
    );
    assert_eq!(chosen_environment(c, Some(None), Some(f.staging)), None);
    assert_eq!(
        chosen_environment(c, Some(Some(Uuid::new_v4())), Some(f.staging)),
        Some(f.staging)
    );
    assert_eq!(chosen_environment(c, None, Some(Uuid::new_v4())), None);
}

#[test]
fn step_rows_show_names_locations_and_broken_references() {
    let f = fixture();
    let mut renamed = Step::new(f.health);
    renamed.name = Some("Is it up?".into());
    renamed.enabled = false;
    let deleted = RequestRef {
        request_id: Uuid::new_v4(),
        ..f.health
    };
    let suite = api_suite(
        Some(f.collection.id),
        vec![
            Step::new(f.get_user),
            renamed,
            Step::new(f.ping),
            Step::new(deleted),
        ],
    );
    let rows = step_rows(&suite, &[f.collection.clone(), f.other.clone()]);
    let summary: Vec<_> = rows
        .iter()
        .map(|row| {
            (
                row.columns.name.to_string(),
                row.columns.method,
                row.columns.location.as_ref().map(|l| l.to_string()),
                row.enabled,
                row.columns.problem,
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            (
                "Get user".into(),
                Some(HttpMethod::Post),
                Some("API / Users".into()),
                true,
                None
            ),
            (
                "Is it up?".into(),
                Some(HttpMethod::Get),
                Some("API".into()),
                false,
                None
            ),
            (
                "Ping".into(),
                Some(HttpMethod::Get),
                Some("Other".into()),
                true,
                Some(ReferenceProblem::OtherCollection)
            ),
            (
                "Deleted request".into(),
                None,
                None,
                true,
                Some(ReferenceProblem::Missing)
            ),
        ]
    );
}

type Events = Rc<RefCell<Vec<Arc<TestSuite>>>>;

fn open<'a>(
    f: &Fixture,
    suite: &TestSuite,
    cx: &'a mut TestAppContext,
) -> (Entity<TestSuiteView>, Events, &'a mut VisualTestContext) {
    let (view, cx) = open_view(cx, TestSuiteView::new);
    let events = Events::default();
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, event: &TestSuiteViewEvent, _| {
            if let TestSuiteViewEvent::Changed(suite) = event {
                sink.borrow_mut().push(suite.clone());
            }
        })
        .detach()
    });
    let shown = shown(f, suite, Some(f.staging));
    view.update_in(cx, |view, window, cx| {
        view.show(suite.id, shown, window, cx)
    });
    cx.run_until_parked();
    (view, events, cx)
}

fn steps(suite: &TestSuite) -> Vec<(RequestRef, Option<String>, bool)> {
    let api = suite.api().unwrap();
    api.steps
        .iter()
        .map(|step| (step.request, step.name.clone(), step.enabled))
        .collect()
}

#[gpui::test]
fn step_edits_are_emitted_right_away(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = api_suite(Some(f.collection.id), Vec::new());
    let (view, events, cx) = open(&f, &suite, cx);

    view.update(cx, |view, cx| {
        view.add_step(f.health, cx);
        view.add_step(f.get_user, cx);
    });
    assert_eq!(events.borrow().len(), 2);
    let added = events.borrow().last().unwrap().clone();
    assert_eq!(
        steps(&added),
        [(f.health, None, true), (f.get_user, None, true)]
    );

    let api = added.api().unwrap();
    let (first, second) = (api.steps[0].id, api.steps[1].id);
    view.update(cx, |view, cx| {
        view.move_step(second, 0, cx);
        view.set_step_enabled(first, false, cx);
        view.rename_step(first, "Health", cx);
        view.rename_step(second, "Fetch", cx);
        view.set_step_request(first, f.ping, cx);
    });
    let last = events.borrow().last().unwrap().clone();
    assert_eq!(
        steps(&last),
        [
            (f.get_user, Some("Fetch".into()), true),
            (f.ping, None, false)
        ]
    );
    // Renaming "Health" to its request's name changed nothing.
    assert_eq!(events.borrow().len(), 6);

    view.update(cx, |view, cx| {
        view.duplicate_step(second, cx);
        view.remove_step(first, cx);
    });
    let last = events.borrow().last().unwrap().clone();
    assert_eq!(steps(&last).len(), 2);
    assert!(view.update(cx, |view, _| view.take_pending()).is_none());
}

#[gpui::test]
fn the_name_saves_after_typing_pauses(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = api_suite(None, Vec::new());
    let (view, events, cx) = open(&f, &suite, cx);
    let input = view.read_with(cx, |view, _| view.name.clone());

    type_into(&input, "  Checkout ", cx);
    cx.executor().advance_clock(SAVE_DELAY / 2);
    cx.run_until_parked();
    assert!(events.borrow().is_empty());

    // A reload of the old suite doesn't undo the typing.
    let stale = shown(&f, &suite, None);
    view.update_in(cx, |view, window, cx| {
        view.show(suite.id, stale, window, cx)
    });
    cx.executor().advance_clock(SAVE_DELAY);
    cx.run_until_parked();
    let names: Vec<_> = events.borrow().iter().map(|s| s.name.clone()).collect();
    assert_eq!(names, ["Checkout"]);
    assert_eq!(input.read_with(cx, |input, _| input.value()), "  Checkout ");
}

#[gpui::test]
fn switching_suite_emits_the_pending_name(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = api_suite(None, Vec::new());
    let (view, events, cx) = open(&f, &suite, cx);
    let input = view.read_with(cx, |view, _| view.name.clone());
    type_into(&input, "Renamed", cx);

    let next = api_suite(None, Vec::new());
    let shown = shown(&f, &next, None);
    view.update_in(cx, |view, window, cx| view.show(next.id, shown, window, cx));

    let emitted: Vec<_> = events
        .borrow()
        .iter()
        .map(|s| (s.id, s.name.clone()))
        .collect();
    assert_eq!(emitted, [(suite.id, "Renamed".to_string())]);
    assert_eq!(input.read_with(cx, |input, _| input.value()), "Smoke");
}

#[gpui::test]
fn collection_suites_run_with_the_chosen_environment(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = api_suite(Some(f.collection.id), Vec::new());
    let (view, _, cx) = open(&f, &suite, cx);
    let environment = |cx: &mut VisualTestContext| {
        view.read_with(cx, |view, _| view.environment_override())
            .map(|o| o.environment_id)
    };

    assert_eq!(environment(cx), Some(Some(f.staging)));
    view.update(cx, |view, cx| {
        view.choose_environment(Some(f.production), cx)
    });
    assert_eq!(environment(cx), Some(Some(f.production)));
    view.update(cx, |view, cx| view.choose_environment(None, cx));
    assert_eq!(environment(cx), Some(None));

    let standalone = api_suite(None, Vec::new());
    let shown = shown(&f, &standalone, None);
    view.update_in(cx, |view, window, cx| {
        view.show(standalone.id, shown, window, cx)
    });
    assert_eq!(environment(cx), None);
}

#[gpui::test]
fn a_reload_while_typing_keeps_only_the_typed_name(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = api_suite(Some(f.collection.id), Vec::new());
    let (view, events, cx) = open(&f, &suite, cx);
    let input = view.read_with(cx, |view, _| view.name.clone());
    type_into(&input, "Checkout", cx);

    let detached = TestSuite {
        collection_id: None,
        ..suite.clone()
    };
    let shown = shown(&f, &detached, None);
    view.update_in(cx, |view, window, cx| {
        view.show(suite.id, shown, window, cx)
    });
    cx.executor().advance_clock(SAVE_DELAY);
    cx.run_until_parked();

    let emitted: Vec<_> = events
        .borrow()
        .iter()
        .map(|s| (s.name.clone(), s.collection_id))
        .collect();
    assert_eq!(emitted, [("Checkout".to_string(), None)]);
}

fn first_step(suite: &TestSuite) -> &Step {
    let api = suite.api().unwrap();
    &api.steps[0]
}

fn last_emitted(events: &Events) -> Arc<TestSuite> {
    events.borrow().last().unwrap().clone()
}

fn input(
    view: &Entity<TestSuiteView>,
    target: Target,
    field: Field,
    cx: &mut VisualTestContext,
) -> Entity<InputState> {
    view.read_with(cx, |view, _| view.field_input(target, field))
        .unwrap()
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

fn suite_with_checks(f: &Fixture, checks: Vec<Check>) -> (TestSuite, Uuid) {
    let mut step = Step::new(f.health);
    step.checks = checks;
    let step_id = step.id;
    (api_suite(Some(f.collection.id), vec![step]), step_id)
}

#[gpui::test]
fn adding_a_step_selects_it(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = api_suite(Some(f.collection.id), Vec::new());
    let (view, events, cx) = open(&f, &suite, cx);
    view.update(cx, |view, cx| view.add_step(f.health, cx));
    let step_id = first_step(&last_emitted(&events)).id;
    assert_eq!(
        view.read_with(cx, |view, _| view.selected_step()),
        Some(step_id)
    );

    view.update(cx, |view, cx| view.remove_step(step_id, cx));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |view, _| view.selected_step()), None);
}

#[gpui::test]
fn checks_are_added_edited_and_removed(cx: &mut TestAppContext) {
    let f = fixture();
    let (suite, step_id) = suite_with_checks(&f, vec![Check::unknown("schema")]);
    let (view, events, cx) = open(&f, &suite, cx);
    view.update_in(cx, |view, window, cx| {
        view.select_step(Some(step_id), window, cx);
        view.add_check(step_id, Check::StatusEquals { status: 200 }, window, cx);
        view.add_check(
            step_id,
            Check::StatusInRange { min: 200, max: 299 },
            window,
            cx,
        );
    });
    assert_eq!(events.borrow().len(), 2);

    let status = input(&view, Target::Check(1), Field::Status, cx);
    type_into(&status, "201", cx);
    assert_eq!(events.borrow().len(), 2);
    cx.executor().advance_clock(SAVE_DELAY);
    cx.run_until_parked();
    assert_eq!(
        first_step(&last_emitted(&events)).checks[1],
        Check::StatusEquals { status: 201 }
    );

    // Text that isn't a status isn't saved, and leaving the field puts the
    // saved one back.
    type_into(&status, "20x", cx);
    cx.executor().advance_clock(SAVE_DELAY);
    cx.run_until_parked();
    assert_eq!(events.borrow().len(), 3);
    view.update_in(cx, |view, window, cx| view.finish_field(window, cx));
    assert_eq!(status.read_with(cx, |input, _| input.value()), "201");

    view.update_in(cx, |view, window, cx| {
        view.set_check(
            step_id,
            1,
            Check::StatusClass {
                class: domain::response::StatusClass::ClientError,
            },
            window,
            cx,
        );
        view.remove_check(step_id, 2, window, cx);
    });
    let checks = first_step(&last_emitted(&events)).checks.clone();
    assert_eq!(
        checks,
        [
            Check::unknown("schema"),
            Check::StatusClass {
                class: domain::response::StatusClass::ClientError
            }
        ]
    );
    // The status input went with the check it belonged to.
    assert!(view.read_with(cx, |view, _| {
        view.field_input(Target::Check(1), Field::Status).is_none()
    }));
}

#[gpui::test]
fn extractions_are_added_and_edited(cx: &mut TestAppContext) {
    let f = fixture();
    let (suite, step_id) = suite_with_checks(&f, Vec::new());
    let (view, events, cx) = open(&f, &suite, cx);
    view.update_in(cx, |view, window, cx| {
        view.select_step(Some(step_id), window, cx);
        view.add_extraction(step_id, window, cx);
    });
    let name = input(&view, Target::Extraction(0), Field::Variable, cx);
    let path = input(&view, Target::Extraction(0), Field::Path, cx);
    type_into(&name, "token", cx);
    type_into(&path, "$.data.token", cx);
    view.update_in(cx, |view, window, cx| view.finish_field(window, cx));
    assert_eq!(
        first_step(&last_emitted(&events)).extract,
        [Extraction::new(
            "token",
            ExtractSource::JsonPath {
                path: "$.data.token".into()
            }
        )]
    );

    view.update_in(cx, |view, window, cx| {
        view.set_extraction_source(step_id, 0, SourceKind::Header, window, cx)
    });
    let header = input(&view, Target::Extraction(0), Field::HeaderName, cx);
    type_into(&header, "X-Id", cx);
    view.update_in(cx, |view, window, cx| view.finish_field(window, cx));
    assert_eq!(
        first_step(&last_emitted(&events)).extract,
        [Extraction::new(
            "token",
            ExtractSource::Header {
                name: "X-Id".into()
            }
        )]
    );
}

#[gpui::test]
fn a_reload_while_typing_keeps_typed_check_and_extraction_fields(cx: &mut TestAppContext) {
    let f = fixture();
    let (mut suite, step_id) = suite_with_checks(
        &f,
        vec![
            Check::TimeBelow { ms: 500 },
            Check::HeaderExists {
                name: "ETag".into(),
            },
        ],
    );
    let api = suite.api_mut().unwrap();
    api.steps[0].extract = vec![Extraction::new("id", ExtractSource::Status)];
    let (view, events, cx) = open(&f, &suite, cx);
    view.update_in(cx, |view, window, cx| {
        view.select_step(Some(step_id), window, cx)
    });
    let header = input(&view, Target::Check(1), Field::HeaderName, cx);
    let name = input(&view, Target::Extraction(0), Field::Variable, cx);
    let ms = input(&view, Target::Check(0), Field::Ms, cx);
    type_into(&header, "Location", cx);
    type_into(&name, "code", cx);

    let mut stored = TestSuite {
        collection_id: None,
        ..suite.clone()
    };
    let api = stored.api_mut().unwrap();
    api.steps[0].checks[0] = Check::TimeBelow { ms: 900 };
    api.steps[0]
        .checks
        .push(Check::BodyContains { text: "ok".into() });
    let shown = shown(&f, &stored, None);
    view.update_in(cx, |view, window, cx| {
        view.show(suite.id, shown, window, cx)
    });
    cx.executor().advance_clock(SAVE_DELAY);
    cx.run_until_parked();

    assert_eq!(events.borrow().len(), 1);
    let emitted = last_emitted(&events);
    assert_eq!(emitted.collection_id, None);
    let step = first_step(&emitted);
    assert_eq!(
        step.checks,
        [
            Check::TimeBelow { ms: 900 },
            Check::HeaderExists {
                name: "Location".into()
            },
            Check::BodyContains { text: "ok".into() },
        ]
    );
    assert_eq!(
        step.extract,
        [Extraction::new("code", ExtractSource::Status)]
    );
    assert_eq!(header.read_with(cx, |input, _| input.value()), "Location");
    assert_eq!(ms.read_with(cx, |input, _| input.value()), "900");
}

mod load;
mod load_options;
mod load_run;
mod options;
mod results;
mod run;
mod runs;
