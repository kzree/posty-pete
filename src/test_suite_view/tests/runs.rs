use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use domain::test_suite::{
    ApiRunRecord, RunKind, RunOutcome, RunRecordSummary, StepProgress, StepState, StoredStepResult,
    StoredStepState, Tally, TestRunListing, TestRunRecord,
};

use super::*;
use crate::test_suite_view::runs::{Listing, PastRun, api_record};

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
        kind: RunKind::Api,
        started_at: started_at(),
        finished_at: started_at() + TimeDelta::seconds(1),
        outcome: RunOutcome::Failed,
        tally: Some(Tally {
            passed: 1,
            failed: 1,
            skipped: 0,
        }),
        duration: None,
    }
}

fn stored(step: &Step, name: &str, state: StoredStepState) -> StoredStepResult {
    StoredStepResult {
        index: 0,
        step_id: step.id,
        name: name.into(),
        state,
        elapsed_ms: 9,
        checks: Vec::new(),
        extracted: Vec::new(),
        error: None,
        status: Some(500),
    }
}

/// Two iterations, of which only the first kept its step results.
fn run_record(suite: &TestSuite) -> TestRunRecord {
    let SuiteKind::Api(api) = &suite.kind else {
        unreachable!()
    };
    let (first, second) = (&api.steps[0], &api.steps[1]);
    TestRunRecord {
        suite_id: suite.id,
        started_at: started_at(),
        finished_at: started_at() + TimeDelta::seconds(1),
        outcome: RunOutcome::Failed,
        summary: RunRecordSummary::Api(ApiRunRecord {
            tally: Tally {
                passed: 1,
                failed: 1,
                skipped: 0,
            },
            duration_ms: 800,
            step_ids: vec![first.id, second.id],
            iterations: 2,
            results: vec![vec![
                stored(first, "Health then", StoredStepState::Passed),
                stored(second, "Ping", StoredStepState::Failed),
            ]],
            data_file_error: None,
        }),
    }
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
    let SuiteKind::Api(api) = &suite.kind else {
        unreachable!()
    };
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
        let Some(PastRun::Loaded(record)) = view.runs.opened.as_ref().map(|o| &o.run) else {
            panic!("the run should be loaded");
        };
        let rows = view.past_step_rows(api_record(record), 0);
        assert_eq!(
            rows.iter().map(|r| r.name.as_ref()).collect::<Vec<_>>(),
            ["Health then", "Ping"]
        );
        assert_eq!(
            rows[1].progress,
            StepProgress::Done {
                state: StepState::Failed,
                elapsed: Duration::from_millis(9),
            }
        );
        assert_eq!(view.shown_past_step(&rows), Some(second));
    });

    view.update(cx, |view, cx| {
        view.select_past_step(first, cx);
        view.show_past_iteration(1, cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        let opened = view.runs.opened.as_ref().unwrap();
        assert_eq!(opened.selected_step, Some(first));
        assert_eq!(opened.iteration, 0, "the second iteration wasn't kept");
    });

    view.update(cx, |view, cx| view.close_run(cx));
    assert_eq!(opened_run(&view, cx), None);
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
