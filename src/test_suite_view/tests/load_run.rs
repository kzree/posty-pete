use std::time::Duration;

use domain::test_suite::{
    LoadEnd, LoadProgress,
    test_support::{load_endpoint, load_progress, load_stats, load_test},
};

use super::*;
use crate::test_suite_view::{load::live::LoadPhase, run::RunButton};

fn button(view: &Entity<TestSuiteView>, cx: &mut VisualTestContext) -> RunButton {
    view.read_with(cx, |view, _| view.run_button())
}

fn ended(progress: &LoadProgress, cancelled: bool) -> LoadProgress {
    let mut progress = progress.clone();
    let snapshot = Arc::make_mut(&mut progress.snapshot);
    snapshot.elapsed = Duration::from_secs(3);
    snapshot.end = Some(LoadEnd {
        cancelled,
        elapsed: snapshot.elapsed,
    });
    progress
}

#[gpui::test]
fn a_load_test_with_endpoints_runs_and_shows_its_run(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = load_test(Some(f.collection.id), vec![load_endpoint(f.health, 1)]);
    let (view, _, cx) = open(&f, &suite, cx);
    let runs = Rc::new(RefCell::new(0));
    let sink = runs.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, event: &TestSuiteViewEvent, _| {
            if matches!(event, TestSuiteViewEvent::Run | TestSuiteViewEvent::Stop) {
                *sink.borrow_mut() += 1;
            }
        })
        .detach()
    });
    assert!(view.read_with(cx, |view, _| view.can_run()));
    assert_eq!(button(&view, cx), RunButton::Run);
    view.update(cx, |view, cx| view.run(cx));
    assert_eq!(*runs.borrow(), 1);

    let mut progress = load_progress(suite.load().unwrap());
    Arc::make_mut(&mut progress.snapshot).total = load_stats(10, [1, 2, 3, 4]);
    let live = progress.clone();
    view.update(cx, |view, cx| view.set_load_run(Some(live), cx));
    cx.run_until_parked();
    assert_eq!(button(&view, cx), RunButton::Stop);
    view.read_with(cx, |view, _| {
        assert!(view.is_running());
        let run = view.load_run().unwrap();
        assert_eq!(run.snapshot.total.requests, 10);
        assert_eq!(LoadPhase::of(run, view.stopping), LoadPhase::Running);
    });

    view.update(cx, |view, cx| view.stop(cx));
    assert_eq!(*runs.borrow(), 2);
    view.update(cx, |view, cx| view.set_stopping(true, cx));
    assert_eq!(button(&view, cx), RunButton::Stopping);

    let last = ended(&progress, true);
    view.update(cx, |view, cx| {
        view.set_stopping(false, cx);
        view.set_load_run(Some(last), cx);
    });
    cx.run_until_parked();
    assert_eq!(button(&view, cx), RunButton::Run);
    view.read_with(cx, |view, _| {
        let run = view.load_run().unwrap();
        assert_eq!(LoadPhase::of(run, false), LoadPhase::Stopped);
    });
}

#[gpui::test]
fn switching_suites_forgets_the_load_run(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = load_test(None, vec![load_endpoint(f.health, 1)]);
    let (view, _, cx) = open(&f, &suite, cx);
    let progress = load_progress(suite.load().unwrap());
    view.update(cx, |view, cx| view.set_load_run(Some(progress), cx));

    let other = load_test(None, vec![load_endpoint(f.ping, 1)]);
    let shown = shown(&f, &other, None);
    view.update_in(cx, |view, window, cx| {
        view.show(other.id, shown, window, cx)
    });

    view.read_with(cx, |view, _| {
        assert!(view.load_run().is_none());
        assert!(!view.is_running());
    });
}

#[gpui::test]
fn api_suites_ignore_load_runs(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = api_suite(None, vec![Step::new(f.health)]);
    let (view, _, cx) = open(&f, &suite, cx);
    let load = load_test(None, vec![load_endpoint(f.health, 1)]);
    let progress = load_progress(load.load().unwrap());
    view.update(cx, |view, cx| view.set_load_run(Some(progress), cx));
    view.read_with(cx, |view, _| {
        assert!(view.load_run().is_none());
        assert!(!view.is_running());
    });
}

#[gpui::test]
fn a_narrow_window_scrolls_the_results_numbers_sideways(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = load_test(None, vec![load_endpoint(f.health, 1)]);
    let (view, _, cx) = open(&f, &suite, cx);
    let progress = load_progress(suite.load().unwrap());
    view.update(cx, |view, cx| view.set_load_run(Some(progress), cx));
    let max_offset = |width: f32, cx: &mut VisualTestContext| {
        cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(800.)));
        cx.run_until_parked();
        view.read_with(cx, |view, _| view.load_results_scroll().max_offset().x)
    };
    assert!(max_offset(600., cx) > gpui::px(0.));
    assert_eq!(max_offset(1600., cx), gpui::px(0.));
}

#[gpui::test]
fn another_load_run_disables_run_until_it_ends(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = load_test(None, vec![load_endpoint(f.health, 1)]);
    let (view, _, cx) = open(&f, &suite, cx);
    let other = |name: Option<&str>, cx: &mut VisualTestContext| {
        let name = name.map(SharedString::from);
        view.update(cx, |view, cx| view.set_other_load_run(name, cx));
    };

    other(Some("Checkout load"), cx);
    assert_eq!(
        button(&view, cx),
        RunButton::Disabled(
            "“Checkout load” is running. Only one load test runs at a time.".into()
        )
    );
    view.read_with(cx, |view, _| {
        assert!(view.can_run());
        assert!(!view.can_start());
    });

    other(Some("Checkout spike"), cx);
    assert_eq!(
        button(&view, cx),
        RunButton::Disabled(
            "“Checkout spike” is running. Only one load test runs at a time.".into()
        )
    );

    other(None, cx);
    assert_eq!(button(&view, cx), RunButton::Run);
    assert!(view.read_with(cx, |view, _| view.can_start()));
}

#[gpui::test]
fn api_suites_run_while_a_load_test_runs(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = api_suite(None, vec![Step::new(f.health)]);
    let (view, _, cx) = open(&f, &suite, cx);
    view.update(cx, |view, cx| {
        view.set_other_load_run(Some("Checkout load".into()), cx)
    });
    assert_eq!(button(&view, cx), RunButton::Run);
    assert!(view.read_with(cx, |view, _| view.can_start()));
}
