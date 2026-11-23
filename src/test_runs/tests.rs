use std::{cell::RefCell, rc::Rc, time::Duration};

use domain::{
    collection::{Collection, Item, SavedRequest},
    request::Request,
    test_suite::{
        LoadEnd, RequestRef, RunOutcome, RunRecordSummary, StepState,
        test_support::{
            api_suite, load_endpoint, load_limits, load_progress, load_stats, load_test,
            request_ref, run_handle, run_summary, step_finished, step_result, steps,
        },
    },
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
fn a_run_whose_events_stop_without_an_end_ends_cancelled(cx: &mut TestAppContext) {
    let (runs, seen) = open(cx);
    let (id, step, sender, _cancelled) = start(&runs, cx);
    sender
        .unbounded_send(RunEvent::Started {
            steps: 1,
            iterations: 1,
        })
        .unwrap();
    sender
        .unbounded_send(step_finished(0, 0, &step, StepState::Passed))
        .unwrap();

    drop(sender);
    cx.run_until_parked();

    assert_eq!(
        seen.borrow().last(),
        Some(&Seen::Ended(id, Some(RunOutcome::Cancelled)))
    );
    runs.read_with(cx, |runs, _| {
        assert!(!runs.is_running(id));
        assert!(!runs.is_stopping(id));
        let progress = runs.state(id).and_then(RunState::api).unwrap();
        assert_eq!(progress.tally().passed, 1);
    });
}

#[gpui::test]
fn a_replaced_runs_events_stopping_leaves_the_new_run_going(cx: &mut TestAppContext) {
    let (runs, seen) = open(cx);
    let (id, step, old_sender, _) = start(&runs, cx);
    let (_new_sender, new_events) = mpsc::unbounded();
    let (handle, _cancelled) = run_handle();
    runs.update(cx, |runs, cx| {
        let api = api_suite(None, vec![step]);
        let state = RunState::Api(Arc::new(RunProgress::new(api.api().unwrap())));
        runs.start(id, state, handle, new_events.map(RunUpdate::Api), cx)
    });

    drop(old_sender);
    cx.run_until_parked();

    assert!(runs.read_with(cx, |runs, _| runs.is_running(id)));
    assert!(
        !seen
            .borrow()
            .iter()
            .any(|seen| matches!(seen, Seen::Ended(..)))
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

/// Starts a load run of a one-endpoint test fed by the returned sender.
fn start_load(
    runs: &Entity<TestRuns>,
    cx: &mut TestAppContext,
) -> (
    Uuid,
    LoadProgress,
    mpsc::UnboundedSender<Arc<LoadSnapshot>>,
    oneshot::Receiver<()>,
) {
    let suite = load_test(None, vec![load_endpoint(request_ref(), 1)]);
    let progress = load_progress(suite.load().unwrap());
    let (sender, snapshots) = mpsc::unbounded();
    let (handle, cancelled) = run_handle();
    let state = RunState::Load(progress.clone());
    runs.update(cx, |runs, cx| {
        runs.start(suite.id, state, handle, snapshots.map(RunUpdate::Load), cx)
    });
    (suite.id, progress, sender, cancelled)
}

fn ended(progress: &LoadProgress, cancelled: bool) -> Arc<LoadSnapshot> {
    let mut snapshot = (*progress.snapshot).clone();
    snapshot.elapsed = Duration::from_secs(2);
    snapshot.end = Some(LoadEnd {
        cancelled,
        elapsed: snapshot.elapsed,
    });
    Arc::new(snapshot)
}

#[gpui::test]
fn a_load_run_shows_its_snapshots_and_ends_with_the_last(cx: &mut TestAppContext) {
    let (runs, seen) = open(cx);
    let (id, progress, sender, mut cancelled) = start_load(&runs, cx);
    runs.read_with(cx, |runs, _| {
        assert!(runs.is_running(id));
        assert_eq!(runs.running(), [id]);
        assert_eq!(runs.running_load(), Some(id));
    });

    let mut snapshot = (*progress.snapshot).clone();
    snapshot.total = load_stats(7, [1, 2, 3, 4]);
    sender.unbounded_send(Arc::new(snapshot)).unwrap();
    cx.run_until_parked();
    runs.read_with(cx, |runs, _| {
        let load = runs.state(id).and_then(RunState::load).unwrap();
        assert_eq!(load.snapshot.total.requests, 7);
        assert!(runs.is_running(id));
    });

    sender.unbounded_send(ended(&progress, false)).unwrap();
    cx.run_until_parked();

    assert_eq!(
        *seen.borrow(),
        [
            Seen::Changed(id),
            Seen::Changed(id),
            Seen::Changed(id),
            Seen::Ended(id, Some(RunOutcome::Finished))
        ]
    );
    runs.read_with(cx, |runs, _| {
        assert!(!runs.is_running(id));
        assert_eq!(runs.running_load(), None);
        let end = runs.state(id).and_then(RunState::load).unwrap().end();
        assert_eq!(end.map(|end| end.cancelled), Some(false));
    });
    assert_eq!(cancelled.try_recv(), Err(Canceled));
}

#[gpui::test]
fn stopping_a_load_run_waits_for_its_last_snapshot(cx: &mut TestAppContext) {
    let (runs, seen) = open(cx);
    let (id, progress, sender, mut cancelled) = start_load(&runs, cx);
    let ended_runs = Rc::new(RefCell::new(Vec::new()));
    let sink = ended_runs.clone();
    cx.update(|cx| {
        cx.subscribe(&runs, move |_, event: &TestRunsEvent, _| {
            if let TestRunsEvent::Ended(run) = event {
                sink.borrow_mut().push(run.clone());
            }
        })
        .detach()
    });

    runs.update(cx, |runs, cx| runs.stop(id, cx));
    assert_eq!(cancelled.try_recv(), Err(Canceled));
    runs.read_with(cx, |runs, _| {
        assert!(runs.is_stopping(id));
        assert_eq!(runs.running_load(), Some(id));
    });

    sender.unbounded_send(ended(&progress, true)).unwrap();
    cx.run_until_parked();
    assert!(!runs.read_with(cx, |runs, _| runs.is_stopping(id)));
    assert_eq!(
        seen.borrow().last(),
        Some(&Seen::Ended(id, Some(RunOutcome::Cancelled)))
    );
    let ended_runs = ended_runs.borrow();
    let RunState::Load(last) = &ended_runs[0].state else {
        panic!("not a load run");
    };
    assert_eq!(last.end().map(|end| end.cancelled), Some(true));
    assert_eq!(last.info, progress.info);
    let record = ended_runs[0]
        .record()
        .expect("an ended load run is recorded");
    assert_eq!(record.suite_id, id);
    let RunRecordSummary::Load(load) = &record.summary else {
        panic!("not a load record");
    };
    assert_eq!(load.duration_ms, 2_000);
    assert_eq!(load.endpoints.len(), 1);
}

#[gpui::test]
fn a_load_run_whose_snapshots_stop_without_an_end_ends_cancelled(cx: &mut TestAppContext) {
    let (runs, seen) = open(cx);
    let (id, progress, sender, _cancelled) = start_load(&runs, cx);
    let mut snapshot = (*progress.snapshot).clone();
    snapshot.total = load_stats(7, [1, 2, 3, 4]);
    sender.unbounded_send(Arc::new(snapshot)).unwrap();

    drop(sender);
    cx.run_until_parked();

    assert_eq!(
        seen.borrow().last(),
        Some(&Seen::Ended(id, Some(RunOutcome::Cancelled)))
    );
    runs.read_with(cx, |runs, _| {
        assert!(!runs.is_running(id));
        assert_eq!(runs.running_load(), None);
        let load = runs.state(id).and_then(RunState::load).unwrap();
        assert_eq!(load.end().map(|end| end.cancelled), Some(true));
        assert_eq!(load.snapshot.total.requests, 7);
    });

    let (other, plan, test) = loopback_plan();
    let started = runs.update(cx, |runs, cx| runs.run_load(other, plan, &test, cx));
    assert!(started);
    runs.update(cx, |runs, cx| runs.stop(other, cx));
}

#[gpui::test]
fn only_one_load_test_runs_at_a_time(cx: &mut TestAppContext) {
    let (runs, _) = open(cx);
    let (running, _, _sender, _cancelled) = start_load(&runs, cx);
    let (other, plan, test) = loopback_plan();

    let started = runs.update(cx, |runs, cx| runs.run_load(other, plan, &test, cx));

    assert!(!started);
    runs.read_with(cx, |runs, _| {
        assert_eq!(runs.running(), [running]);
        assert!(runs.state(other).is_none());
    });
}

/// A plan for a GET to a loopback port nothing is sent to.
fn loopback_plan() -> (Uuid, LoadPlan, LoadTest) {
    let mut collection = Collection::new("API");
    let saved = SavedRequest::new(
        "Health",
        Request {
            url: "http://127.0.0.1:9/health".into(),
            ..Request::default()
        },
    );
    let reference = RequestRef {
        collection_id: collection.id,
        request_id: saved.id,
    };
    collection.items.push(Item::Request(saved));
    let suite = load_test(None, vec![load_endpoint(reference, 1)]);
    let test = suite.load().unwrap().clone();
    let context = RunContext {
        collections: vec![Arc::new(collection)],
        ..RunContext::default()
    };
    let plan = LoadPlan::prepare(Client::new(), &test, &context, load_limits(10, 10)).unwrap();
    (suite.id, plan, test)
}
