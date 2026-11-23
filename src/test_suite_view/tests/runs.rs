use chrono::{DateTime, TimeDelta, Utc};
use domain::test_suite::{
    RunHeadline, RunOutcome, RunRecordSummary, StepProgress, StepState, SuiteType, TestRunListing,
    TestRunRecord, ThresholdLevel,
    test_support::{
        STEP_ELAPSED, api_run_record, load_endpoint, load_run_record, load_test, stored_result,
        tally,
    },
};

use super::*;
use crate::test_suite_view::{
    api::past_run::PastStep,
    load::live::{LoadPhase, RowCells},
    runs::{ApiPast, Listing, PastProgress, PastRun},
};

#[derive(Debug, PartialEq)]
enum Seen {
    LoadRuns,
    OpenRun(i64),
}

fn record_loads(
    view: &Entity<TestSuiteView>,
    cx: &mut VisualTestContext,
) -> Rc<RefCell<Vec<Seen>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    cx.update(|_, cx| {
        cx.subscribe(view, move |_, event: &TestSuiteViewEvent, _| {
            let seen = match event {
                TestSuiteViewEvent::LoadRuns => Seen::LoadRuns,
                TestSuiteViewEvent::OpenRun(id) => Seen::OpenRun(*id),
                _ => return,
            };
            sink.borrow_mut().push(seen);
        })
        .detach()
    });
    seen
}

fn started_at() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-11-17T12:00:00Z")
        .unwrap()
        .to_utc()
}

fn listing(id: i64, suite_id: Uuid) -> TestRunListing {
    TestRunListing {
        id,
        suite_id,
        kind: SuiteType::Api,
        started_at: started_at(),
        finished_at: started_at() + TimeDelta::seconds(1),
        outcome: RunOutcome::Failed,
        headline: Some(RunHeadline::Api(tally(1, 1, 0))),
        duration: None,
    }
}

/// Two iterations, of which only the first kept its step results.
fn run_record(suite: &TestSuite) -> TestRunRecord {
    let api = suite.api().unwrap();
    let (first, second) = (api.steps[0].id, api.steps[1].id);
    let results = vec![
        stored_result(first, "Health then", StepState::Passed),
        stored_result(second, "Ping", StepState::Failed),
    ];
    api_run_record(suite.id, started_at(), vec![first, second], vec![results])
}

fn past_progress(view: &TestSuiteView) -> &PastProgress {
    let opened = view.runs.opened.as_ref().expect("a run should be open");
    let PastRun::Loaded(loaded) = &opened.run else {
        panic!("the run should be loaded");
    };
    &loaded.progress
}

fn api_past(view: &TestSuiteView) -> &ApiPast {
    let PastProgress::Api(past) = past_progress(view) else {
        panic!("not an API run");
    };
    past
}

/// The opened run's steps and the one whose result shows.
fn past_steps(view: &TestSuiteView) -> (Vec<PastStep>, Option<Uuid>) {
    view.past_steps(api_past(view))
}

fn opened_run(view: &Entity<TestSuiteView>, cx: &mut VisualTestContext) -> Option<i64> {
    view.read_with(cx, |view, _| view.runs.opened.as_ref().map(|o| o.id))
}

#[gpui::test]
fn runs_load_once_the_tab_shows_them(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = api_suite(None, vec![Step::new(f.health)]);
    let (view, _, cx) = open(&f, &suite, cx);
    let seen = record_loads(&view, cx);
    assert_eq!(view.read_with(cx, |view, _| view.runs_shown_for()), None);

    view.update(cx, |view, cx| view.show_tab(SuiteTab::Runs, cx));
    view.update(cx, |view, cx| view.show_tab(SuiteTab::Runs, cx));
    assert_eq!(*seen.borrow(), [Seen::LoadRuns]);
    assert_eq!(
        view.read_with(cx, |view, _| view.runs_shown_for()),
        Some(suite.id)
    );

    view.update(cx, |view, cx| {
        view.set_runs(suite.id, Ok(vec![listing(1, suite.id)]), cx)
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert!(matches!(&view.runs.listing, Listing::Loaded(runs) if runs.len() == 1));
    });

    let other = api_suite(None, vec![Step::new(f.ping)]);
    let shown = shown(&f, &other, None);
    view.update_in(cx, |view, window, cx| {
        view.show(other.id, shown, window, cx)
    });
    assert_eq!(*seen.borrow(), [Seen::LoadRuns, Seen::LoadRuns]);
    view.update(cx, |view, cx| {
        view.set_runs(suite.id, Ok(vec![listing(1, suite.id)]), cx)
    });
    view.read_with(cx, |view, _| {
        assert_eq!(view.tab(), SuiteTab::Runs);
        assert!(matches!(view.runs.listing, Listing::Loading));
    });
}

#[gpui::test]
fn a_past_run_shows_its_steps_and_results(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = api_suite(None, vec![Step::new(f.health), Step::new(f.ping)]);
    let api = suite.api().unwrap();
    let (first, second) = (api.steps[0].id, api.steps[1].id);
    let (view, _, cx) = open(&f, &suite, cx);
    let seen = record_loads(&view, cx);
    view.update(cx, |view, cx| {
        view.show_tab(SuiteTab::Runs, cx);
        view.set_runs(suite.id, Ok(vec![listing(7, suite.id)]), cx);
        view.open_run(7, cx);
    });
    assert_eq!(*seen.borrow(), [Seen::LoadRuns, Seen::OpenRun(7)]);

    view.update(cx, |view, cx| {
        view.set_past_run(7, Ok(Some(run_record(&suite))), cx)
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        let (steps, shown) = past_steps(view);
        assert_eq!(
            steps.iter().map(|s| s.name.as_ref()).collect::<Vec<_>>(),
            ["Health then", "Ping"]
        );
        assert_eq!(steps[1].progress, Some(done(StepState::Failed)));
        assert_eq!(shown, Some(second));
    });

    view.update(cx, |view, cx| {
        view.select_past_step(first, cx);
        view.show_past_iteration(1, cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(
            api_past(view).iteration,
            0,
            "the second iteration wasn't kept"
        );
        assert_eq!(past_steps(view).1, Some(first));
    });

    view.update(cx, |view, cx| view.close_run(cx));
    assert_eq!(opened_run(&view, cx), None);
}

#[gpui::test]
fn a_past_run_lists_its_steps_as_recorded(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = api_suite(None, vec![Step::new(f.health), Step::new(f.ping)]);
    let api = suite.api().unwrap();
    let (kept, not_reached, removed) = (api.steps[0].id, api.steps[1].id, Uuid::new_v4());
    let results = vec![
        stored_result(removed, "Login", StepState::Passed),
        stored_result(kept, "Health", StepState::Error),
    ];
    let mut record = api_run_record(
        suite.id,
        started_at(),
        vec![removed, kept, not_reached],
        vec![results],
    );
    record.outcome = RunOutcome::Cancelled;
    let (view, _, cx) = open(&f, &suite, cx);
    view.update(cx, |view, cx| {
        view.show_tab(SuiteTab::Runs, cx);
        view.open_run(3, cx);
        view.set_past_run(3, Ok(Some(record)), cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        let (steps, shown) = past_steps(view);
        assert_eq!(
            steps
                .iter()
                .map(|s| (s.name.as_ref(), s.progress))
                .collect::<Vec<_>>(),
            [
                ("Login", Some(done(StepState::Passed))),
                ("Health", Some(done(StepState::Error))),
                ("Ping", Some(StepProgress::NotRun)),
            ]
        );
        assert_eq!(shown, Some(kept));
    });
}

fn done(state: StepState) -> StepProgress {
    StepProgress::Done {
        state,
        elapsed: STEP_ELAPSED,
    }
}

#[gpui::test]
fn runs_gone_from_history_close_or_read_as_missing(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = api_suite(None, vec![Step::new(f.health), Step::new(f.ping)]);
    let (view, _, cx) = open(&f, &suite, cx);
    view.update(cx, |view, cx| {
        view.show_tab(SuiteTab::Runs, cx);
        view.set_runs(suite.id, Ok(vec![listing(7, suite.id)]), cx);
        view.open_run(7, cx);
        view.set_past_run(7, Ok(None), cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert!(matches!(
            view.runs.opened.as_ref().map(|o| &o.run),
            Some(PastRun::Missing)
        ));
    });

    view.update(cx, |view, cx| view.set_runs(suite.id, Ok(Vec::new()), cx));
    assert_eq!(opened_run(&view, cx), None);

    view.update(cx, |view, cx| {
        view.set_runs(suite.id, Err(anyhow::anyhow!("disk on fire")), cx)
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert!(matches!(view.runs.listing, Listing::Failed));
    });
}

#[gpui::test]
fn a_failed_runs_list_retries(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = api_suite(None, vec![Step::new(f.health)]);
    let (view, _, cx) = open(&f, &suite, cx);
    let seen = record_loads(&view, cx);
    let fail = |cx: &mut VisualTestContext| {
        view.update(cx, |view, cx| {
            view.set_runs(suite.id, Err(anyhow::anyhow!("disk")), cx)
        });
        assert!(view.read_with(cx, |view, _| matches!(view.runs.listing, Listing::Failed)));
    };

    view.update(cx, |view, cx| view.show_tab(SuiteTab::Runs, cx));
    fail(cx);
    view.update(cx, |view, cx| view.retry_runs(cx));
    assert_eq!(*seen.borrow(), [Seen::LoadRuns, Seen::LoadRuns]);

    fail(cx);
    view.update(cx, |view, cx| view.show_tab(SuiteTab::Suite, cx));
    view.update(cx, |view, cx| view.show_tab(SuiteTab::Runs, cx));
    assert_eq!(
        *seen.borrow(),
        [Seen::LoadRuns, Seen::LoadRuns, Seen::LoadRuns]
    );
    assert!(view.read_with(cx, |view, _| matches!(view.runs.listing, Listing::Loading)));
}

#[gpui::test]
fn a_load_test_lists_its_runs_and_shows_one_read_only(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = load_test(None, vec![load_endpoint(f.health, 1)]);
    let (view, _, cx) = open(&f, &suite, cx);
    let seen = record_loads(&view, cx);
    assert_eq!(
        SuiteTab::ALL.map(|tab| tab.label(SuiteType::Load)),
        ["Endpoints", "Runs"]
    );

    let mut record = load_run_record(suite.id, started_at());
    record.outcome = RunOutcome::Cancelled;
    let RunRecordSummary::Load(load) = &record.summary else {
        unreachable!();
    };
    let listed = TestRunListing {
        kind: SuiteType::Load,
        outcome: RunOutcome::Cancelled,
        headline: Some(record.summary.headline()),
        ..listing(4, suite.id)
    };
    let endpoint_ids: Vec<Uuid> = load.endpoints.iter().map(|e| e.id).collect();
    view.update(cx, |view, cx| {
        view.show_tab(SuiteTab::Runs, cx);
        view.set_runs(suite.id, Ok(vec![listed]), cx);
        view.open_run(4, cx);
        view.set_past_run(4, Ok(Some(record.clone())), cx);
    });
    cx.run_until_parked();
    assert_eq!(*seen.borrow(), [Seen::LoadRuns, Seen::OpenRun(4)]);
    view.read_with(cx, |view, _| {
        let PastProgress::Load(progress) = past_progress(view) else {
            panic!("not a load run");
        };
        assert_eq!(LoadPhase::of(progress, false), LoadPhase::Stopped);
        let rows = progress.rows();
        assert_eq!(
            rows.iter()
                .filter_map(|row| row.endpoint.map(|e| e.id))
                .collect::<Vec<_>>(),
            endpoint_ids
        );
        let slow = RowCells::new(&rows[1], progress.is_running());
        assert_eq!(slow.requests, "100");
        assert_eq!(slow.rate, "3.3");
        assert_eq!(slow.latencies[0].level, Some(ThresholdLevel::Danger));
        assert!(slow.timing_out);
        assert_eq!(rows[2].stats.requests, 400);
    });

    view.update(cx, |view, cx| {
        view.show_past_iteration(1, cx);
        view.close_run(cx);
    });
    assert_eq!(opened_run(&view, cx), None);
}
