use std::sync::Arc;

use chrono::{DateTime, Local, TimeZone, Utc};
use domain::{
    history::day_label,
    test_suite::{
        ApiRunRecord, RunOutcome, RunRecordSummary, StepProgress, StepState, TestRunListing,
        TestRunRecord, duration_text,
    },
};
use gpui::{Context, SharedString};
use uuid::Uuid;

use super::{TestSuiteView, TestSuiteViewEvent};

mod render;

/// What an API suite's page shows below its header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuiteTab {
    Steps,
    Runs,
}

impl SuiteTab {
    pub(super) const ALL: [Self; 2] = [Self::Steps, Self::Runs];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Steps => "Steps",
            Self::Runs => "Runs",
        }
    }
}

/// The shown suite's saved runs.
#[derive(Debug)]
pub(super) enum Listing {
    /// Not asked for, as the Runs tab hasn't been shown.
    NotLoaded,
    Loading,
    Loaded(Vec<TestRunListing>),
    Failed,
}

#[derive(Debug)]
pub(super) enum PastRun {
    Loading,
    Loaded(Arc<TestRunRecord>),
    /// No longer in history, or unreadable.
    Missing,
    Failed,
}

/// A saved run opened from the Runs list, shown read-only.
#[derive(Debug)]
pub(super) struct OpenedRun {
    pub(super) id: i64,
    pub(super) run: PastRun,
    /// The iteration (0-based) whose results the steps show.
    pub(super) iteration: usize,
    /// `None` shows the first step that didn't pass.
    pub(super) selected_step: Option<Uuid>,
}

pub(super) struct Runs {
    pub(super) tab: SuiteTab,
    pub(super) listing: Listing,
    pub(super) opened: Option<OpenedRun>,
}

impl Default for Runs {
    fn default() -> Self {
        Self {
            tab: SuiteTab::Steps,
            listing: Listing::NotLoaded,
            opened: None,
        }
    }
}

impl Runs {
    /// Forgets the runs of the suite shown before, keeping the tab.
    pub(super) fn reset(&mut self) {
        self.listing = Listing::NotLoaded;
        self.opened = None;
    }
}

/// A step of a past run's iteration, as its steps list shows it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PastStepRow {
    pub step_id: Uuid,
    pub name: SharedString,
    pub progress: StepProgress,
}

impl TestSuiteView {
    pub fn show_tab(&mut self, tab: SuiteTab, cx: &mut Context<Self>) {
        if self.runs.tab != tab {
            self.runs.tab = tab;
            cx.notify();
        }
        self.request_runs(cx);
    }

    #[cfg(test)]
    pub(super) fn tab(&self) -> SuiteTab {
        self.runs.tab
    }

    /// Asks for the runs list once the Runs tab shows it.
    pub(super) fn request_runs(&mut self, cx: &mut Context<Self>) {
        if self.runs.tab == SuiteTab::Runs
            && matches!(self.runs.listing, Listing::NotLoaded)
            && self.id.is_some()
        {
            self.runs.listing = Listing::Loading;
            cx.emit(TestSuiteViewEvent::LoadRuns);
            cx.notify();
        }
    }

    /// The suite whose runs list should be reloaded when history changes:
    /// the one shown, once its list was asked for.
    pub fn runs_shown_for(&self) -> Option<Uuid> {
        match self.runs.listing {
            Listing::NotLoaded => None,
            Listing::Loading | Listing::Loaded(_) | Listing::Failed => self.id,
        }
    }

    /// Hands the view the saved runs of `suite_id`. Closes the opened run
    /// if it's no longer listed.
    pub fn set_runs(
        &mut self,
        suite_id: Uuid,
        runs: anyhow::Result<Vec<TestRunListing>>,
        cx: &mut Context<Self>,
    ) {
        if self.id != Some(suite_id) || matches!(self.runs.listing, Listing::NotLoaded) {
            return;
        }
        self.runs.listing = match runs {
            Ok(runs) => {
                if let Some(opened) = &self.runs.opened
                    && !runs.iter().any(|run| run.id == opened.id)
                {
                    self.runs.opened = None;
                }
                Listing::Loaded(runs)
            }
            Err(error) => {
                tracing::warn!("failed to load test runs: {error:#}");
                Listing::Failed
            }
        };
        cx.notify();
    }

    /// Opens a saved run read-only; the Workspace loads it.
    pub fn open_run(&mut self, id: i64, cx: &mut Context<Self>) {
        self.runs.opened = Some(OpenedRun {
            id,
            run: PastRun::Loading,
            iteration: 0,
            selected_step: None,
        });
        cx.emit(TestSuiteViewEvent::OpenRun(id));
        cx.notify();
    }

    /// Back to the runs list.
    pub fn close_run(&mut self, cx: &mut Context<Self>) {
        if self.runs.opened.take().is_some() {
            cx.notify();
        }
    }

    /// The opened run, if it's still the one with this id.
    pub fn set_past_run(
        &mut self,
        id: i64,
        record: anyhow::Result<Option<TestRunRecord>>,
        cx: &mut Context<Self>,
    ) {
        let suite_id = self.id;
        let Some(opened) = self.runs.opened.as_mut().filter(|o| o.id == id) else {
            return;
        };
        opened.run = match record {
            Ok(Some(record)) if Some(record.suite_id) == suite_id => {
                PastRun::Loaded(Arc::new(record))
            }
            Ok(_) => PastRun::Missing,
            Err(error) => {
                tracing::warn!("failed to load test run {id}: {error:#}");
                PastRun::Failed
            }
        };
        cx.notify();
    }

    /// Shows the opened run's results of `iteration` (0-based), if they
    /// were kept.
    pub fn show_past_iteration(&mut self, iteration: usize, cx: &mut Context<Self>) {
        let Some(opened) = self.runs.opened.as_mut() else {
            return;
        };
        let kept = match &opened.run {
            PastRun::Loaded(record) => api_record(record).results.len(),
            _ => 0,
        };
        if iteration < kept && iteration != opened.iteration {
            opened.iteration = iteration;
            cx.notify();
        }
    }

    pub fn select_past_step(&mut self, step_id: Uuid, cx: &mut Context<Self>) {
        if let Some(opened) = self.runs.opened.as_mut()
            && opened.selected_step != Some(step_id)
        {
            opened.selected_step = Some(step_id);
            cx.notify();
        }
    }

    /// The opened run's steps in its shown iteration. Steps it didn't get
    /// to are named after the step as it is now, if it's still there.
    pub(super) fn past_step_rows(
        &self,
        record: &ApiRunRecord,
        iteration: usize,
    ) -> Vec<PastStepRow> {
        past_step_rows(record, iteration, |id| self.row(id).map(|row| row.name))
    }

    /// The step whose result the opened run shows.
    pub(super) fn shown_past_step(&self, rows: &[PastStepRow]) -> Option<Uuid> {
        let selected = self.runs.opened.as_ref()?.selected_step;
        selected
            .filter(|id| rows.iter().any(|row| row.step_id == *id))
            .or_else(|| {
                rows.iter()
                    .find(|row| {
                        !matches!(
                            row.progress,
                            StepProgress::Done {
                                state: StepState::Passed | StepState::Skipped,
                                ..
                            }
                        )
                    })
                    .or(rows.first())
                    .map(|row| row.step_id)
            })
    }
}

pub(super) fn api_record(record: &TestRunRecord) -> &ApiRunRecord {
    match &record.summary {
        RunRecordSummary::Api(api) => api,
    }
}

pub(super) fn past_step_rows(
    record: &ApiRunRecord,
    iteration: usize,
    current_name: impl Fn(Uuid) -> Option<SharedString>,
) -> Vec<PastStepRow> {
    let results = record.results.get(iteration).map_or(&[][..], Vec::as_slice);
    record
        .step_ids
        .iter()
        .filter_map(|id| match results.iter().find(|r| r.step_id == *id) {
            Some(result) => Some(PastStepRow {
                step_id: *id,
                name: result.name.clone().into(),
                progress: StepProgress::Done {
                    state: result.state.into(),
                    elapsed: std::time::Duration::from_millis(result.elapsed_ms),
                },
            }),
            None => current_name(*id).map(|name| PastStepRow {
                step_id: *id,
                name,
                progress: StepProgress::NotRun,
            }),
        })
        .collect()
}

/// When a run started, relative to `now`'s day: "Today 14:32:05".
pub(super) fn started_label<Tz: TimeZone>(started_at: DateTime<Utc>, now: &DateTime<Tz>) -> String {
    let local = started_at.with_timezone(&now.timezone());
    format!(
        "{} {}",
        day_label(local.date_naive(), now.date_naive()),
        local.time().format("%H:%M:%S")
    )
}

pub(super) fn started_label_now(started_at: DateTime<Utc>) -> SharedString {
    started_label(started_at, &Local::now()).into()
}

pub(super) fn outcome_word(outcome: RunOutcome) -> &'static str {
    match outcome {
        RunOutcome::Passed => "Passed",
        RunOutcome::Failed => "Failed",
        RunOutcome::Cancelled => "Stopped",
        RunOutcome::Error => "Didn't start",
    }
}

/// How long a listed run took, as the run measured it if known.
pub(super) fn listing_duration(run: &TestRunListing) -> String {
    let duration = run
        .duration
        .or_else(|| (run.finished_at - run.started_at).to_std().ok())
        .unwrap_or_default();
    duration_text(duration)
}

/// Why some iterations of a run have no step details, if some don't.
pub(super) fn kept_iterations_note(record: &ApiRunRecord) -> Option<String> {
    (record.iterations > record.results.len()).then(|| {
        format!(
            "Step results are kept for the first {} of {} iterations.",
            record.results.len(),
            record.iterations
        )
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use chrono::FixedOffset;
    use domain::test_suite::{MAX_STORED_ITERATIONS, StoredStepResult, StoredStepState, Tally};

    use super::*;

    fn stored(step_id: Uuid, name: &str, state: StoredStepState) -> StoredStepResult {
        StoredStepResult {
            index: 0,
            step_id,
            name: name.into(),
            state,
            elapsed_ms: 12,
            checks: Vec::new(),
            extracted: Vec::new(),
            error: None,
            status: Some(200),
        }
    }

    #[test]
    fn past_rows_follow_the_runs_steps() {
        let (a, b, gone) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let record = ApiRunRecord {
            tally: Tally::default(),
            duration_ms: 30,
            step_ids: vec![a, b, gone],
            iterations: 1,
            results: vec![vec![stored(a, "Login", StoredStepState::Failed)]],
            data_file_error: None,
        };
        let rows = past_step_rows(&record, 0, |id| (id == b).then(|| "Get user".into()));
        assert_eq!(
            rows,
            [
                PastStepRow {
                    step_id: a,
                    name: "Login".into(),
                    progress: StepProgress::Done {
                        state: StepState::Failed,
                        elapsed: Duration::from_millis(12),
                    },
                },
                PastStepRow {
                    step_id: b,
                    name: "Get user".into(),
                    progress: StepProgress::NotRun,
                },
            ]
        );
        assert!(past_step_rows(&record, 3, |_| None).is_empty());
    }

    #[test]
    fn started_labels_carry_seconds() {
        let tz = FixedOffset::east_opt(2 * 3600).unwrap();
        let now = DateTime::parse_from_rfc3339("2026-11-17T18:00:00+02:00")
            .unwrap()
            .with_timezone(&tz);
        let at = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().to_utc();
        assert_eq!(
            started_label(at("2026-11-17T12:32:05Z"), &now),
            "Today 14:32:05"
        );
        assert_eq!(
            started_label(at("2026-11-16T12:32:05Z"), &now),
            "Yesterday 14:32:05"
        );
    }

    #[test]
    fn runs_past_the_kept_iterations_say_so() {
        let mut record = ApiRunRecord {
            iterations: 250,
            results: vec![Vec::new(); MAX_STORED_ITERATIONS],
            ..ApiRunRecord::default()
        };
        assert_eq!(
            kept_iterations_note(&record).as_deref(),
            Some("Step results are kept for the first 100 of 250 iterations.")
        );
        record.iterations = 100;
        assert_eq!(kept_iterations_note(&record), None);
    }
}
