use std::{cell::RefCell, rc::Rc};

use domain::test_suite::{
    RunOutcome, StepState,
    test_support::{api_suite, run_handle, run_summary, step_finished, step_result, steps},
};
use futures::channel::{mpsc, oneshot::Canceled};
use gpui::{AppContext as _, Entity, TestAppContext};

use super::*;

#[derive(Debug, PartialEq)]
enum Seen {
    Changed(Uuid),
    Ended(Uuid, Option<RunOutcome>),
}

fn open(cx: &mut TestAppContext) -> (Entity<TestRuns>, Rc<RefCell<Vec<Seen>>>) {
    let runs = cx.new(|_| TestRuns::default());
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    cx.update(|cx| {
        cx.subscribe(&runs, move |_, event: &TestRunsEvent, _| {
            sink.borrow_mut().push(match event {
                TestRunsEvent::Changed(id) => Seen::Changed(*id),
                TestRunsEvent::Ended(run) => {
                    Seen::Ended(run.suite_id, run.record().map(|r| r.outcome))
                }
            })
        })
        .detach()
    });
    (runs, seen)
}

/// Starts a run of a one-step suite fed by the returned sender, and the
/// receiver that resolves once the run's handle is dropped.
fn start(
    runs: &Entity<TestRuns>,
    cx: &mut TestAppContext,
) -> (
    Uuid,
    Step,
    mpsc::UnboundedSender<RunEvent>,
    oneshot::Receiver<()>,
) {
    let suite = api_suite(None, steps(1));
    let api = suite.api().unwrap().clone();
    let (sender, events) = mpsc::unbounded();
    let (handle, cancelled) = run_handle();
    runs.update(cx, |runs, cx| {
        let state = RunState::Api(Arc::new(RunProgress::new(&api)));
        runs.start(suite.id, state, handle, events.map(RunUpdate::Api), cx)
    });
    (suite.id, api.steps[0].clone(), sender, cancelled)
}

fn send_run(sender: &mpsc::UnboundedSender<RunEvent>, step: &Step, end: RunEvent) {
    for event in [
        RunEvent::Started {
            steps: 1,
            iterations: 1,
        },
        RunEvent::IterationStarted {
            iteration: 0,
            row: None,
        },
        step_finished(0, 0, step, StepState::Passed),
        end,
    ] {
        sender.unbounded_send(event).unwrap();
    }
}

#[gpui::test]
fn a_run_reports_its_progress_and_ends_with_a_record(cx: &mut TestAppContext) {
    let (runs, seen) = open(cx);
    let (id, step, sender, mut cancelled) = start(&runs, cx);
    assert!(runs.read_with(cx, |runs, _| runs.is_running(id)));
    assert_eq!(runs.read_with(cx, |runs, _| runs.running()), [id]);

    send_run(&sender, &step, RunEvent::Finished(run_summary(1, 0, 0)));
    cx.run_until_parked();

    let seen = seen.borrow();
    assert_eq!(seen.len(), 6);
    assert!(seen[..5].iter().all(|seen| *seen == Seen::Changed(id)));
    assert_eq!(seen[5], Seen::Ended(id, Some(RunOutcome::Passed)));
    runs.read_with(cx, |runs, _| {
        assert!(!runs.is_running(id));
        assert!(runs.running().is_empty());
        let progress = runs.state(id).and_then(RunState::api).unwrap();
        assert_eq!(progress.tally(), run_summary(1, 0, 0).tally);
    });
    assert_eq!(cancelled.try_recv(), Err(Canceled));
}

#[gpui::test]
fn stopping_cancels_the_run_until_its_last_update(cx: &mut TestAppContext) {
    let (runs, seen) = open(cx);
    let (id, step, sender, mut cancelled) = start(&runs, cx);

    assert!(!runs.read_with(cx, |runs, _| runs.is_stopping(id)));
    runs.update(cx, |runs, cx| runs.stop(id, cx));
    assert_eq!(cancelled.try_recv(), Err(Canceled));
    assert_eq!(seen.borrow().last(), Some(&Seen::Changed(id)));
    runs.read_with(cx, |runs, _| {
        assert!(runs.is_running(id));
        assert!(runs.is_stopping(id));
    });

    send_run(&sender, &step, RunEvent::Cancelled(run_summary(1, 0, 0)));
    cx.run_until_parked();
    runs.read_with(cx, |runs, _| {
        assert!(!runs.is_running(id));
        assert!(!runs.is_stopping(id));
    });
    assert_eq!(
        seen.borrow().last(),
        Some(&Seen::Ended(id, Some(RunOutcome::Cancelled)))
    );
}

#[gpui::test]
fn a_step_run_on_its_own_shows_running_then_its_result(cx: &mut TestAppContext) {
    let (runs, seen) = open(cx);
    let (suite_id, step) = (Uuid::new_v4(), domain::test_suite::test_support::step());
    let (handle, _cancelled) = run_handle();
    let (sender, result) = oneshot::channel();
    runs.update(cx, |runs, cx| {
        runs.start_step(suite_id, step.id, handle, result, cx)
    });
    runs.read_with(cx, |runs, _| {
        assert!(runs.is_step_running(suite_id, step.id));
        assert!(matches!(
            runs.step_runs(suite_id).get(&step.id),
            Some(StepRun::Running)
        ));
    });

    sender.send(step_result(&step, StepState::Passed)).unwrap();
    cx.run_until_parked();

    runs.read_with(cx, |runs, _| {
        assert!(!runs.is_step_running(suite_id, step.id));
        let Some(StepRun::Done(result)) = runs.step_runs(suite_id).remove(&step.id) else {
            panic!("no result");
        };
        assert_eq!(result.state, StepState::Passed);
    });
    assert_eq!(
        *seen.borrow(),
        [Seen::Changed(suite_id), Seen::Changed(suite_id)]
    );
}

#[gpui::test]
fn starting_a_run_forgets_the_suites_steps_and_single_steps_use_its_variables(
    cx: &mut TestAppContext,
) {
    let (runs, _) = open(cx);
    let (id, step, sender, _cancelled) = start(&runs, cx);
    let mut summary = run_summary(1, 0, 0);
    summary.variables.insert("token".into(), "abc".into());
    send_run(&sender, &step, RunEvent::Finished(summary));
    cx.run_until_parked();
    let variables = runs.read_with(cx, |runs, _| runs.step_variables(id));
    assert_eq!(variables.get("token").map(String::as_str), Some("abc"));

    let (handle, mut step_cancelled) = run_handle();
    let (_sender, result) = oneshot::channel();
    runs.update(cx, |runs, cx| {
        runs.start_step(id, step.id, handle, result, cx)
    });
    let (handle, _) = run_handle();
    runs.update(cx, |runs, cx| {
        let api = api_suite(None, vec![step.clone()]);
        let state = RunState::Api(Arc::new(RunProgress::new(api.api().unwrap())));
        runs.start(
            id,
            state,
            handle,
            mpsc::unbounded().1.map(RunUpdate::Api),
            cx,
        )
    });

    assert_eq!(step_cancelled.try_recv(), Err(Canceled));
    runs.read_with(cx, |runs, _| {
        assert!(runs.step_runs(id).is_empty());
        assert!(runs.step_variables(id).is_empty());
    });
}

#[gpui::test]
fn retaining_suites_stops_and_forgets_the_others(cx: &mut TestAppContext) {
    let (runs, _) = open(cx);
    let (kept, _, _kept_sender, mut kept_cancelled) = start(&runs, cx);
    let (dropped, step, _sender, mut cancelled) = start(&runs, cx);
    let (handle, mut step_cancelled) = run_handle();
    let (_step_sender, result) = oneshot::channel();
    runs.update(cx, |runs, cx| {
        runs.start_step(dropped, step.id, handle, result, cx)
    });

    runs.update(cx, |runs, _| runs.retain_suites(|id| id == kept));

    assert_eq!(cancelled.try_recv(), Err(Canceled));
    assert_eq!(step_cancelled.try_recv(), Err(Canceled));
    assert_eq!(kept_cancelled.try_recv(), Ok(None));
    runs.read_with(cx, |runs, _| {
        assert_eq!(runs.running(), [kept]);
        assert!(runs.state(dropped).is_none());
        assert!(runs.step_runs(dropped).is_empty());
    });
}

#[gpui::test]
fn keeping_previews_reports_a_change_only_for_a_run(cx: &mut TestAppContext) {
    let (runs, seen) = open(cx);
    let (id, _, _sender, _cancelled) = start(&runs, cx);
    seen.borrow_mut().clear();

    runs.update(cx, |runs, cx| {
        runs.keep_previews_of(id, Some(0), cx);
        runs.keep_previews_of(Uuid::new_v4(), Some(0), cx);
    });
    cx.run_until_parked();

    assert_eq!(*seen.borrow(), [Seen::Changed(id)]);
}
