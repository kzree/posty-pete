use chrono::{DateTime, Local, TimeZone, Utc};
use domain::{
    history::day_label,
    test_suite::{
        ApiRunRecord, LoadProgress, RunOutcome, RunProgress, RunRecordSummary, SuiteType,
        TestRunListing, TestRunRecord, duration_text,
    },
};
use gpui::{App, Context, Hsla, SharedString};
use gpui_component::{ActiveTheme, IconName};
use uuid::Uuid;

use super::{TestSuiteView, TestSuiteViewEvent};

mod render;

/// What a suite's page shows below its header: the suite (its steps or
/// endpoints) or its runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuiteTab {
    Suite,
    Runs,
}

impl SuiteTab {
    pub(super) const ALL: [Self; 2] = [Self::Suite, Self::Runs];

    pub(super) fn label(self, suite_type: SuiteType) -> &'static str {
        match (self, suite_type) {
            (Self::Suite, SuiteType::Api) => "Steps",
            (Self::Suite, SuiteType::Load) => "Endpoints",
            (Self::Runs, _) => "Runs",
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
    Loaded(Box<LoadedRun>),
    /// No longer in history, or unreadable.
    Missing,
    Failed,
}

/// A saved run, with what the live run view needs to show it.
#[derive(Debug)]
pub(super) struct LoadedRun {
    pub(super) started_at: DateTime<Utc>,
    pub(super) progress: PastProgress,
}

/// A saved run rebuilt as its kind's live view shows it.
#[derive(Debug)]
pub(super) enum PastProgress {
    Api(Box<ApiPast>),
    Load(LoadProgress),
}

#[derive(Debug)]
pub(super) struct ApiPast {
    pub(super) outcome: RunOutcome,
    pub(super) record: ApiRunRecord,
    pub(super) progress: RunProgress,
    /// The iteration (0-based) whose results the steps show.
    pub(super) iteration: usize,
    /// `None` shows the first step that didn't pass.
    pub(super) selected_step: Option<Uuid>,
}

impl LoadedRun {
    fn new(record: TestRunRecord) -> Self {
        let outcome = record.outcome;
        let progress = match record.summary {
            RunRecordSummary::Api(api) => PastProgress::Api(Box::new(ApiPast {
                outcome,
                progress: RunProgress::from_record(outcome, &api),
                record: api,
                iteration: 0,
                selected_step: None,
            })),
            RunRecordSummary::Load(load) => {
                PastProgress::Load(LoadProgress::from_record(outcome, &load))
            }
        };
        Self {
            started_at: record.started_at,
            progress,
        }
    }
}

/// A saved run opened from the Runs list, shown read-only.
#[derive(Debug)]
pub(super) struct OpenedRun {
    pub(super) id: i64,
    pub(super) run: PastRun,
}

impl OpenedRun {
    pub(super) fn api_mut(&mut self) -> Option<&mut ApiPast> {
        match &mut self.run {
            PastRun::Loaded(loaded) => match &mut loaded.progress {
                PastProgress::Api(past) => Some(past),
                PastProgress::Load(_) => None,
            },
            _ => None,
        }
    }
}

pub(super) struct Runs {
    pub(super) tab: SuiteTab,
    pub(super) listing: Listing,
    pub(super) opened: Option<OpenedRun>,
}

impl Default for Runs {
    fn default() -> Self {
        Self {
            tab: SuiteTab::Suite,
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

    fn forget_failed_listing(&mut self) {
        if matches!(self.listing, Listing::Failed) {
            self.listing = Listing::NotLoaded;
        }
    }
}

impl TestSuiteView {
    /// Switching to the Runs tab retries a list that failed to load.
    pub fn show_tab(&mut self, tab: SuiteTab, cx: &mut Context<Self>) {
        if self.runs.tab != tab {
            self.runs.tab = tab;
            self.runs.forget_failed_listing();
            cx.notify();
        }
        self.request_runs(cx);
    }

    /// Asks for the runs list again after it failed to load.
    pub fn retry_runs(&mut self, cx: &mut Context<Self>) {
        self.runs.forget_failed_listing();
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
                PastRun::Loaded(Box::new(LoadedRun::new(record)))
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
        let Some(past) = self.runs.opened.as_mut().and_then(OpenedRun::api_mut) else {
            return;
        };
        if iteration <= past.progress.current_iteration() && iteration != past.iteration {
            past.iteration = iteration;
            cx.notify();
        }
    }

    pub fn select_past_step(&mut self, step_id: Uuid, cx: &mut Context<Self>) {
        if let Some(past) = self.runs.opened.as_mut().and_then(OpenedRun::api_mut)
            && past.selected_step != Some(step_id)
        {
            past.selected_step = Some(step_id);
            cx.notify();
        }
    }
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

pub(super) fn outcome_look(outcome: RunOutcome, cx: &App) -> (IconName, Hsla) {
    let theme = cx.theme();
    match outcome {
        RunOutcome::Passed => (IconName::CircleCheck, theme.success),
        RunOutcome::Failed => (IconName::CircleX, theme.danger),
        RunOutcome::Cancelled => (IconName::Ban, theme.muted_foreground),
        RunOutcome::Finished => (IconName::CircleCheck, theme.success),
        RunOutcome::Error => (IconName::TriangleAlert, theme.danger),
    }
}

pub(super) fn outcome_word(outcome: RunOutcome) -> &'static str {
    match outcome {
        RunOutcome::Passed => "Passed",
        RunOutcome::Failed => "Failed",
        RunOutcome::Cancelled => "Stopped",
        RunOutcome::Finished => "Finished",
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

#[cfg(test)]
mod tests {
    use chrono::FixedOffset;

    use super::*;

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
}
