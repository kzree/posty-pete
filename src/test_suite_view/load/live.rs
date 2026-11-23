//! A load run's live view: its time, rate and notes, then a table of each
//! endpoint's stats and the total's.

use std::time::Duration;

use domain::{
    test_suite::{
        LoadModel, LoadProgress, LoadRow, ThresholdLevel, clock_text, load_text, load_unit,
    },
    text::count_text,
};
use gpui::{App, Context, Hsla, ScrollHandle};
use gpui_component::ActiveTheme;

use super::super::{SuiteBody, TestSuiteView};

mod render;

pub(in crate::test_suite_view) use render::render_progress;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::test_suite_view) enum LoadPhase {
    Running,
    /// Stop was pressed and the run hasn't ended yet.
    Stopping,
    Finished,
    Stopped,
}

impl LoadPhase {
    pub(in crate::test_suite_view) fn of(progress: &LoadProgress, stopping: bool) -> Self {
        match progress.end() {
            None if stopping => Self::Stopping,
            None => Self::Running,
            Some(end) if end.cancelled => Self::Stopped,
            Some(_) => Self::Finished,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Stopping => "Stopping…",
            Self::Finished => "Finished",
            Self::Stopped => "Stopped",
        }
    }
}

/// A latency cell: its text and how it rates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::test_suite_view) struct LatencyCell {
    pub(in crate::test_suite_view) text: String,
    pub(in crate::test_suite_view) level: Option<ThresholdLevel>,
}

/// A table row as text, in column order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::test_suite_view) struct RowCells {
    pub(in crate::test_suite_view) requests: String,
    pub(in crate::test_suite_view) rate: String,
    /// Average, p95, p99 and max.
    pub(in crate::test_suite_view) latencies: [LatencyCell; 4],
    pub(in crate::test_suite_view) timeouts: String,
    pub(in crate::test_suite_view) connection_errors: String,
    pub(in crate::test_suite_view) non_success: String,
    pub(in crate::test_suite_view) timing_out: bool,
}

impl RowCells {
    /// While running, rates are over the last few seconds; once ended,
    /// over the whole run.
    pub(in crate::test_suite_view) fn new(row: &LoadRow, running: bool) -> Self {
        let stats = row.stats;
        let levels = row.levels();
        let cell = |value: Option<Duration>, level| LatencyCell {
            text: value.map_or_else(|| "–".into(), latency_text),
            level,
        };
        let latency = stats.latency;
        Self {
            requests: stats.requests.to_string(),
            rate: rate_text(if running {
                stats.recent_requests_per_second
            } else {
                stats.requests_per_second
            }),
            latencies: [
                cell(latency.map(|l| l.average), levels.average),
                cell(latency.map(|l| l.p95), levels.p95),
                cell(latency.map(|l| l.p99), levels.p99),
                cell(latency.map(|l| l.max), levels.max),
            ],
            timeouts: stats.timeouts.to_string(),
            connection_errors: stats.connection_errors.to_string(),
            non_success: stats.non_success.to_string(),
            timing_out: stats.timing_out,
        }
    }
}

/// "0:12 elapsed · 0:18 left", or "Ran for 0:30" once ended.
pub(in crate::test_suite_view) fn time_text(progress: &LoadProgress) -> String {
    let elapsed = clock_text(progress.snapshot.elapsed);
    if !progress.is_running() {
        return format!("Ran for {elapsed}");
    }
    match progress.remaining() {
        Some(remaining) => {
            let left = Duration::from_secs(remaining.as_secs_f64().ceil() as u64);
            format!("{elapsed} elapsed · {} left", clock_text(left))
        }
        None => format!("{elapsed} elapsed · Running until stopped"),
    }
}

/// The achieved rate against the target: "48.2 of 50 req/s", or with
/// virtual users "48.2 req/s from 10 virtual users".
pub(in crate::test_suite_view) fn rate_summary(progress: &LoadProgress) -> String {
    let total = &progress.snapshot.total;
    let achieved = rate_text(if progress.is_running() {
        total.recent_requests_per_second
    } else {
        total.requests_per_second
    });
    match progress.info.load {
        load @ LoadModel::RequestsPerSecond(target) => {
            format!("{achieved} of {target} {}", load_unit(load, false))
        }
        users => format!("{achieved} req/s from {}", load_text(users)),
    }
}

/// "1 request", "1234 requests".
pub(in crate::test_suite_view) fn requests_text(progress: &LoadProgress) -> String {
    count_text(progress.snapshot.total.requests, "request", "requests")
}

/// What the engine said: the load was capped, or the rate falls short.
pub(in crate::test_suite_view) fn notes(progress: &LoadProgress) -> Vec<String> {
    let notes = progress.snapshot.notes;
    let mut texts = Vec::new();
    if let Some(clamped) = notes.clamped {
        let unit = load_unit(progress.info.load, false);
        let (ran, asks) = if progress.is_running() {
            ("Running", "asks")
        } else {
            ("Ran", "asked")
        };
        texts.push(format!(
            "{ran} at the cap of {} {unit} in Settings › Requests; the test {asks} for {}.",
            clamped.cap, clamped.requested
        ));
    }
    if let Some(shortfall) = notes.rate_shortfall
        && progress.is_running()
    {
        texts.push(format!(
            "Can't reach {} req/s: the last second managed {}. The server is too slow or the virtual users cap limits requests in flight.",
            shortfall.target, shortfall.achieved
        ));
    }
    texts
}

/// "48.2" under 100, then whole numbers.
pub(in crate::test_suite_view) fn rate_text(rate: f64) -> String {
    if rate < 100.0 {
        format!("{rate:.1}")
    } else {
        format!("{rate:.0}")
    }
}

/// "8.4 ms", "120 ms", "1.25 s".
fn latency_text(duration: Duration) -> String {
    let ms = duration.as_secs_f64() * 1000.0;
    if ms < 10.0 {
        format!("{ms:.1} ms")
    } else if ms < 1000.0 {
        format!("{ms:.0} ms")
    } else {
        format!("{:.2} s", ms / 1000.0)
    }
}

/// The colour a rated latency shows in; `None` keeps the default text.
pub(in crate::test_suite_view) fn level_color(
    level: Option<ThresholdLevel>,
    cx: &App,
) -> Option<Hsla> {
    let theme = cx.theme();
    level.map(|level| match level {
        ThresholdLevel::Warning => theme.warning,
        ThresholdLevel::Danger => theme.danger,
    })
}

impl TestSuiteView {
    /// The shown load test's current or last run.
    pub fn set_load_run(&mut self, run: Option<LoadProgress>, cx: &mut Context<Self>) {
        if let SuiteBody::Load(page) = &mut self.body {
            page.run = run;
            cx.notify();
        }
    }

    pub(in crate::test_suite_view) fn load_run(&self) -> Option<&LoadProgress> {
        match &self.body {
            SuiteBody::Load(page) => page.run.as_ref(),
            SuiteBody::Api(_) => None,
        }
    }

    pub(in crate::test_suite_view) fn load_results_scroll(&self) -> ScrollHandle {
        match &self.body {
            SuiteBody::Load(page) => page.results_scroll.clone(),
            SuiteBody::Api(_) => ScrollHandle::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use domain::test_suite::{
        Clamped, LoadEnd, RateShortfall, Thresholds,
        test_support::{load_endpoint, load_progress, load_stats, load_test, request_ref},
    };

    use super::*;

    fn progress(load: LoadModel, duration: Option<u64>) -> LoadProgress {
        let suite = load_test(None, vec![load_endpoint(request_ref(), 1)]);
        let mut progress = load_progress(suite.load().unwrap());
        let info = Arc::make_mut(&mut progress.info);
        info.load = load;
        info.duration = duration.map(Duration::from_secs);
        progress
    }

    fn end(progress: &mut LoadProgress, cancelled: bool) {
        let snapshot = Arc::make_mut(&mut progress.snapshot);
        snapshot.end = Some(LoadEnd {
            cancelled,
            elapsed: snapshot.elapsed,
        });
    }

    #[test]
    fn the_status_shows_time_rate_and_requests() {
        let mut run = progress(LoadModel::RequestsPerSecond(50), Some(30));
        let snapshot = Arc::make_mut(&mut run.snapshot);
        snapshot.elapsed = Duration::from_millis(12_400);
        snapshot.total = load_stats(600, [1, 2, 3, 4]);
        snapshot.total.requests_per_second = 48.4;
        snapshot.total.recent_requests_per_second = 49.24;
        assert_eq!(time_text(&run), "0:12 elapsed · 0:18 left");
        assert_eq!(rate_summary(&run), "49.2 of 50 req/s");
        assert_eq!(requests_text(&run), "600 requests");
        assert_eq!(LoadPhase::of(&run, false), LoadPhase::Running);
        assert_eq!(LoadPhase::of(&run, true), LoadPhase::Stopping);

        end(&mut run, false);
        assert_eq!(time_text(&run), "Ran for 0:12");
        assert_eq!(rate_summary(&run), "48.4 of 50 req/s");
        assert_eq!(LoadPhase::of(&run, true), LoadPhase::Finished);
        end(&mut run, true);
        assert_eq!(LoadPhase::of(&run, false), LoadPhase::Stopped);

        let mut users = progress(LoadModel::VirtualUsers(10), None);
        Arc::make_mut(&mut users.snapshot)
            .total
            .recent_requests_per_second = 312.7;
        assert_eq!(time_text(&users), "0:00 elapsed · Running until stopped");
        assert_eq!(rate_summary(&users), "313 req/s from 10 virtual users");
        assert_eq!(requests_text(&users), "0 requests");
    }

    #[test]
    fn notes_tell_of_the_cap_and_a_rate_shortfall_while_running() {
        let mut run = progress(LoadModel::RequestsPerSecond(100), None);
        assert!(notes(&run).is_empty());
        let snapshot = Arc::make_mut(&mut run.snapshot);
        snapshot.notes.clamped = Some(Clamped {
            requested: 900,
            cap: 100,
        });
        snapshot.notes.rate_shortfall = Some(RateShortfall {
            target: 100,
            achieved: 60,
        });
        let texts = notes(&run);
        assert_eq!(texts.len(), 2);
        assert_eq!(
            texts[0],
            "Running at the cap of 100 req/s in Settings › Requests; the test asks for 900."
        );
        assert!(
            texts[1].starts_with("Can't reach 100 req/s: the last second managed 60."),
            "{}",
            texts[1]
        );

        end(&mut run, false);
        assert_eq!(notes(&run).len(), 1);
    }

    #[test]
    fn cells_format_stats_and_carry_threshold_levels() {
        let mut suite = load_test(None, vec![load_endpoint(request_ref(), 1)]);
        suite.load_mut().unwrap().thresholds = Thresholds {
            warning_ms: Some(100),
            danger_ms: Some(1_000),
        };
        let mut run = load_progress(suite.load().unwrap());
        let snapshot = Arc::make_mut(&mut run.snapshot);
        let mut stats = load_stats(1_234, [8, 120, 999, 1_250]);
        stats.requests_per_second = 41.14;
        stats.recent_requests_per_second = 250.0;
        stats.timeouts = 3;
        stats.connection_errors = 2;
        stats.non_success = 1;
        stats.timing_out = true;
        snapshot.endpoints[0].stats = stats;

        let rows = run.rows();
        let cells = RowCells::new(&rows[0], true);
        let cell = |text: &str, level| LatencyCell {
            text: text.into(),
            level,
        };
        use ThresholdLevel::{Danger, Warning};
        assert_eq!(
            cells,
            RowCells {
                requests: "1234".into(),
                rate: "250".into(),
                latencies: [
                    cell("8.0 ms", None),
                    cell("120 ms", Some(Warning)),
                    cell("999 ms", Some(Warning)),
                    cell("1.25 s", Some(Danger)),
                ],
                timeouts: "3".into(),
                connection_errors: "2".into(),
                non_success: "1".into(),
                timing_out: true,
            }
        );
        assert_eq!(RowCells::new(&rows[0], false).rate, "41.1");

        let total = RowCells::new(&rows[1], true);
        assert_eq!(total.latencies[0], cell("–", None));
        assert!(!total.timing_out);
    }
}
