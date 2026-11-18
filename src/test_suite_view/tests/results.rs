use domain::test_suite::{
    RunEvent, StepProgress, StepResult, StepState,
    test_support::{STEP_ELAPSED, json_response, step_result},
};

use super::*;
use crate::test_suite_view::step_result::{DetailsTab, ShownResult};

fn result(step: &Step, state: StepState, body: &str) -> StepResult {
    StepResult {
        response: Some(json_response(body)),
        ..step_result(step, state)
    }
}

fn record_run_steps(
    view: &Entity<TestSuiteView>,
    cx: &mut VisualTestContext,
) -> Rc<RefCell<Vec<Uuid>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    cx.update(|_, cx| {
        cx.subscribe(view, move |_, event: &TestSuiteViewEvent, _| {
            if let TestSuiteViewEvent::RunStep(id) = event {
                sink.borrow_mut().push(*id);
            }
        })
        .detach()
    });
    seen
}

fn shown_body(view: &Entity<TestSuiteView>, cx: &mut VisualTestContext) -> String {
    cx.run_until_parked();
    view.read_with(cx, |view, cx| view.result.body.read(cx).value().to_string())
}

#[gpui::test]
fn run_step_selects_the_step_and_shows_its_result(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = api_suite(None, vec![Step::new(f.health), Step::new(f.ping)]);
    let second = suite_steps(&suite)[1].clone();
    let (view, events, cx) = open(&f, &suite, cx);
    let seen = record_run_steps(&view, cx);
    let input = view.read_with(cx, |view, _| view.name.clone());

    type_into(&input, "Checkout", cx);
    view.update_in(cx, |view, window, cx| view.run_step(second.id, window, cx));

    assert_eq!(*seen.borrow(), [second.id]);
    assert_eq!(last_emitted(&events).name, "Checkout");
    view.read_with(cx, |view, _| {
        assert_eq!(view.selected_step(), Some(second.id));
        assert_eq!(view.details_tab(), DetailsTab::Result);
    });
}

#[gpui::test]
fn steps_dont_run_alone_during_a_run_or_twice(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = api_suite(None, vec![Step::new(f.health)]);
    let api = suite.api().unwrap();
    let step = api.steps[0].clone();
    let (view, _, cx) = open(&f, &suite, cx);
    let seen = record_run_steps(&view, cx);

    let running = Arc::new(RunProgress::new(api));
    view.update(cx, |view, cx| view.set_run(Some(running), cx));
    view.update_in(cx, |view, window, cx| view.run_step(step.id, window, cx));
    assert!(seen.borrow().is_empty());

    view.update(cx, |view, cx| view.set_run(None, cx));
    let alone = HashMap::from([(step.id, StepRun::Running)]);
    view.update(cx, |view, cx| view.set_step_runs(alone, cx));
    view.update_in(cx, |view, window, cx| view.run_step(step.id, window, cx));
    assert!(seen.borrow().is_empty());
    assert_eq!(
        view.read_with(cx, |view, _| view.step_progress(step.id)),
        Some(StepProgress::Running)
    );

    view.update(cx, |view, cx| view.set_step_runs(HashMap::new(), cx));
    view.update_in(cx, |view, window, cx| view.run_step(step.id, window, cx));
    assert_eq!(*seen.borrow(), [step.id]);
}

#[gpui::test]
fn a_step_run_alone_shows_over_the_runs_result(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = api_suite(None, vec![Step::new(f.health)]);
    let api = suite.api().unwrap();
    let step = api.steps[0].clone();
    let (view, _, cx) = open(&f, &suite, cx);
    view.update_in(cx, |view, window, cx| {
        view.select_step(Some(step.id), window, cx)
    });
    let mut progress = RunProgress::new(api);
    progress.apply(RunEvent::Started {
        steps: 1,
        iterations: 1,
    });
    progress.apply(RunEvent::StepFinished(result(
        &step,
        StepState::Failed,
        r#"{"from":"run"}"#,
    )));
    view.update(cx, |view, cx| view.set_run(Some(Arc::new(progress)), cx));

    let shown = view.read_with(cx, |view, _| view.shown_result(step.id));
    assert!(matches!(shown, Some(ShownResult::Run { .. })));
    assert_eq!(shown_body(&view, cx), r#"{"from":"run"}"#);

    let alone = Arc::new(result(&step, StepState::Passed, r#"{"from":"alone"}"#));
    let runs = HashMap::from([(step.id, StepRun::Done(alone))]);
    view.update(cx, |view, cx| view.set_step_runs(runs, cx));

    let shown = view.read_with(cx, |view, _| view.shown_result(step.id));
    assert!(matches!(shown, Some(ShownResult::Single(_))));
    assert_eq!(shown_body(&view, cx), r#"{"from":"alone"}"#);
    assert_eq!(
        view.read_with(cx, |view, _| view.step_progress(step.id)),
        Some(StepProgress::Done {
            state: StepState::Passed,
            elapsed: STEP_ELAPSED,
        })
    );

    view.update(cx, |view, cx| view.set_step_runs(HashMap::new(), cx));
    view.update(cx, |view, cx| view.set_run(None, cx));
    assert!(view.read_with(cx, |view, _| view.shown_result(step.id).is_none()));
    assert_eq!(shown_body(&view, cx), "");
}

#[gpui::test]
fn running_the_suite_shows_results(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = api_suite(None, vec![Step::new(f.health)]);
    let (view, _, cx) = open(&f, &suite, cx);
    assert_eq!(
        view.read_with(cx, |view, _| view.details_tab()),
        DetailsTab::Setup
    );
    view.update(cx, |view, cx| view.run(cx));
    assert_eq!(
        view.read_with(cx, |view, _| view.details_tab()),
        DetailsTab::Result
    );
}

fn suite_steps(suite: &TestSuite) -> &[Step] {
    let api = suite.api().unwrap();
    &api.steps
}
