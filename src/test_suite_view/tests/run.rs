use std::time::Duration;

use domain::test_suite::{LoadTest, RunEvent, RunSummary, StepProgress, StepResult, StepState};

use super::*;
use crate::test_suite_view::run::RunButton;

#[derive(Debug, PartialEq)]
enum Seen {
    Changed(String),
    Run,
    Stop,
}

fn record(view: &Entity<TestSuiteView>, cx: &mut VisualTestContext) -> Rc<RefCell<Vec<Seen>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    cx.update(|_, cx| {
        cx.subscribe(view, move |_, event: &TestSuiteViewEvent, _| {
            let seen = match event {
                TestSuiteViewEvent::Changed(suite) => Seen::Changed(suite.name.clone()),
                TestSuiteViewEvent::Run => Seen::Run,
                TestSuiteViewEvent::Stop => Seen::Stop,
                _ => return,
            };
            sink.borrow_mut().push(seen);
        })
        .detach()
    });
    seen
}

fn finished(iteration: usize, index: usize, step: &Step, state: StepState) -> RunEvent {
    RunEvent::StepFinished(StepResult {
        iteration,
        index,
        step_id: step.id,
        name: "Step".into(),
        state,
        elapsed: Duration::from_millis(5),
        checks: Vec::new(),
        extracted: Vec::new(),
        error: None,
        response: None,
    })
}

fn done(state: StepState) -> Option<StepProgress> {
    Some(StepProgress::Done {
        state,
        elapsed: Duration::from_millis(5),
    })
}

#[gpui::test]
fn run_saves_the_typed_edits_first(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = api_suite(Some(f.collection.id), vec![Step::new(f.health)]);
    let (view, _, cx) = open(&f, &suite, cx);
    let seen = record(&view, cx);
    let input = view.read_with(cx, |view, _| view.name.clone());

    type_into(&input, "Checkout", cx);
    view.update(cx, |view, cx| view.run(cx));

    assert_eq!(
        *seen.borrow(),
        [Seen::Changed("Checkout".into()), Seen::Run]
    );
}

#[gpui::test]
fn suites_without_steps_and_load_tests_dont_run(cx: &mut TestAppContext) {
    let f = fixture();
    let empty = api_suite(None, Vec::new());
    let (view, _, cx) = open(&f, &empty, cx);
    let seen = record(&view, cx);
    view.update(cx, |view, cx| view.run(cx));
    assert!(matches!(
        view.read_with(cx, |view, _| view.run_button()),
        RunButton::Disabled(_)
    ));

    let load = TestSuite::new("Load", None, SuiteKind::Load(LoadTest::default()));
    let shown = shown(&f, &load, None);
    view.update_in(cx, |view, window, cx| view.show(load.id, shown, window, cx));
    view.update(cx, |view, cx| view.run(cx));
    assert!(seen.borrow().is_empty());
    assert!(!view.read_with(cx, |view, _| view.can_run()));
}

#[gpui::test]
fn steps_show_the_progress_of_the_shown_iteration(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = api_suite(None, vec![Step::new(f.health), Step::new(f.ping)]);
    let SuiteKind::Api(api) = &suite.kind else {
        unreachable!()
    };
    let (first, second) = (api.steps[0].clone(), api.steps[1].clone());
    let (view, _, cx) = open(&f, &suite, cx);
    let seen = record(&view, cx);
    let mut progress = RunProgress::new(api);
    let feed = |event: RunEvent, progress: &mut RunProgress, cx: &mut VisualTestContext| {
        progress.apply(event);
        let shared = Arc::new(progress.clone());
        view.update(cx, |view, cx| view.set_run(Some(shared), cx));
    };
    let states = |cx: &mut VisualTestContext| {
        view.read_with(cx, |view, _| {
            (view.step_progress(first.id), view.step_progress(second.id))
        })
    };

    feed(
        RunEvent::Started {
            steps: 2,
            iterations: 2,
        },
        &mut progress,
        cx,
    );
    feed(
        RunEvent::StepStarted {
            iteration: 0,
            index: 0,
            step_id: first.id,
        },
        &mut progress,
        cx,
    );
    assert_eq!(
        states(cx),
        (Some(StepProgress::Running), Some(StepProgress::Queued))
    );
    assert_eq!(
        view.read_with(cx, |view, _| view.run_button()),
        RunButton::Stop
    );

    feed(finished(0, 0, &first, StepState::Passed), &mut progress, cx);
    feed(
        finished(0, 1, &second, StepState::Failed),
        &mut progress,
        cx,
    );
    feed(
        RunEvent::IterationStarted {
            iteration: 1,
            row: None,
        },
        &mut progress,
        cx,
    );
    feed(finished(1, 0, &first, StepState::Error), &mut progress, cx);
    // The latest iteration is followed.
    assert_eq!(
        states(cx),
        (done(StepState::Error), Some(StepProgress::Queued))
    );

    view.update(cx, |view, cx| view.show_iteration(0, cx));
    assert_eq!(
        states(cx),
        (done(StepState::Passed), done(StepState::Failed))
    );

    view.update(cx, |view, cx| view.stop(cx));
    feed(
        RunEvent::Cancelled(RunSummary::default()),
        &mut progress,
        cx,
    );
    view.update(cx, |view, cx| view.show_iteration(1, cx));
    assert_eq!(
        states(cx),
        (done(StepState::Error), Some(StepProgress::NotRun))
    );
    assert_eq!(
        view.read_with(cx, |view, _| view.run_button()),
        RunButton::Run
    );
    assert_eq!(*seen.borrow(), [Seen::Stop]);

    view.update(cx, |view, cx| view.show_iteration(0, cx));
    let rerun = Arc::new(RunProgress::new(api));
    view.update(cx, |view, cx| view.set_run(Some(rerun), cx));
    assert_eq!(view.read_with(cx, |view, _| view.shown_iteration), None);
}
