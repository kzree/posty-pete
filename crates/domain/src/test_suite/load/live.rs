//! A load run as it's shown: what it started with and its latest snapshot.

use std::{sync::Arc, time::Duration};

use uuid::Uuid;

use super::{LoadEnd, LoadPlan, LoadSnapshot, LoadStats, ThresholdLevel};
use crate::{
    request::HttpMethod,
    test_suite::{LoadModel, RequestRef, Thresholds},
};

/// What a load run started with, for showing and recording it.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadRunInfo {
    /// After clamping to the caps.
    pub load: LoadModel,
    /// `None`: until stopped.
    pub duration: Option<Duration>,
    pub timeout: Option<Duration>,
    /// The test's, for the total and endpoints without overrides.
    pub thresholds: Thresholds,
    /// In the plan's order.
    pub endpoints: Vec<RunEndpoint>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunEndpoint {
    pub id: Uuid,
    pub name: String,
    pub method: HttpMethod,
    /// `host` or `host:port`.
    pub host: String,
    pub request: RequestRef,
    pub weight: u32,
    /// Overrides on top of the test's.
    pub thresholds: Option<Thresholds>,
}

impl RunEndpoint {
    /// Its overrides on top of `test`'s thresholds.
    pub fn thresholds(&self, test: Thresholds) -> Thresholds {
        self.thresholds.map_or(test, |own| own.or(test))
    }
}

impl LoadRunInfo {
    pub fn new(plan: &LoadPlan) -> Self {
        Self {
            load: plan.load(),
            duration: plan.duration(),
            timeout: plan.timeout(),
            thresholds: plan.thresholds(),
            endpoints: plan
                .endpoints()
                .iter()
                .map(|endpoint| RunEndpoint {
                    id: endpoint.id,
                    name: endpoint.name.clone(),
                    method: endpoint.method,
                    host: endpoint.host.clone(),
                    request: endpoint.request,
                    weight: endpoint.weight,
                    thresholds: endpoint.thresholds,
                })
                .collect(),
        }
    }

    /// Where requests go, each host once, in endpoint order.
    pub fn hosts(&self) -> Vec<&str> {
        let mut hosts: Vec<&str> = Vec::new();
        for endpoint in &self.endpoints {
            if !hosts.contains(&endpoint.host.as_str()) {
                hosts.push(&endpoint.host);
            }
        }
        hosts
    }
}

/// A load run's latest snapshot, with what it started with.
#[derive(Clone, Debug)]
pub struct LoadProgress {
    pub info: Arc<LoadRunInfo>,
    pub snapshot: Arc<LoadSnapshot>,
}

/// A table row: an endpoint's stats, or the total's.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadRow<'a> {
    /// `None` for the total.
    pub endpoint: Option<&'a RunEndpoint>,
    pub stats: &'a LoadStats,
    /// The endpoint's overrides on top of the test's; the test's for the total.
    pub thresholds: Thresholds,
}

/// How each latency rates against its row's thresholds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LatencyLevels {
    pub average: Option<ThresholdLevel>,
    pub p95: Option<ThresholdLevel>,
    pub p99: Option<ThresholdLevel>,
    pub max: Option<ThresholdLevel>,
}

impl LoadProgress {
    /// Before any request was sent.
    pub fn starting(plan: &LoadPlan) -> Self {
        Self {
            info: Arc::new(LoadRunInfo::new(plan)),
            snapshot: Arc::new(LoadSnapshot::starting(plan)),
        }
    }

    pub fn is_running(&self) -> bool {
        self.snapshot.end.is_none()
    }

    /// Set once the run ended.
    pub fn end(&self) -> Option<LoadEnd> {
        self.snapshot.end
    }

    pub fn apply(&mut self, snapshot: Arc<LoadSnapshot>) {
        self.snapshot = snapshot;
    }

    /// Ends a run whose snapshots stopped before the last one, as cancelled
    /// `elapsed` in, with the stats it last had.
    pub fn abandon(&mut self, elapsed: Duration) {
        if !self.is_running() {
            return;
        }
        self.snapshot = Arc::new(LoadSnapshot {
            elapsed,
            end: Some(LoadEnd {
                cancelled: true,
                elapsed,
            }),
            ..(*self.snapshot).clone()
        });
    }

    /// What's left of a fixed duration; `None` until stopped.
    pub fn remaining(&self) -> Option<Duration> {
        let duration = self.info.duration?;
        Some(duration.saturating_sub(self.snapshot.elapsed))
    }

    /// One row per endpoint in the plan's order, then the total.
    pub fn rows(&self) -> Vec<LoadRow<'_>> {
        let test = self.info.thresholds;
        self.snapshot
            .endpoints
            .iter()
            .filter_map(|stats| {
                let endpoint = self.info.endpoints.iter().find(|e| e.id == stats.id)?;
                Some(LoadRow {
                    endpoint: Some(endpoint),
                    stats: &stats.stats,
                    thresholds: endpoint.thresholds(test),
                })
            })
            .chain([LoadRow {
                endpoint: None,
                stats: &self.snapshot.total,
                thresholds: test,
            }])
            .collect()
    }
}

impl LoadRow<'_> {
    /// All `None` until there's a latency.
    pub fn levels(&self) -> LatencyLevels {
        let Some(latency) = self.stats.latency else {
            return LatencyLevels::default();
        };
        let level = |value| self.thresholds.level(value);
        LatencyLevels {
            average: level(latency.average),
            p95: level(latency.p95),
            p99: level(latency.p99),
            max: level(latency.max),
        }
    }
}

/// "50 virtual users", "1 request per second".
pub fn load_text(load: LoadModel) -> String {
    let (count, one, many) = match load {
        LoadModel::VirtualUsers(n) => (n, "virtual user", "virtual users"),
        LoadModel::RequestsPerSecond(n) => (n, "request per second", "requests per second"),
    };
    format!("{count} {}", if count == 1 { one } else { many })
}

/// "virtual users" or "req/s"; with `short`, "users" for virtual users.
pub fn load_unit(load: LoadModel, short: bool) -> &'static str {
    match load {
        LoadModel::VirtualUsers(_) if short => "users",
        LoadModel::VirtualUsers(_) => "virtual users",
        LoadModel::RequestsPerSecond(_) => "req/s",
    }
}

/// A run's length: "45 s", "2 min", "1 min 30 s".
pub fn length_text(duration: Duration) -> String {
    let secs = duration.as_secs();
    match (secs / 60, secs % 60) {
        (0, s) => format!("{s} s"),
        (m, 0) => format!("{m} min"),
        (m, s) => format!("{m} min {s} s"),
    }
}

/// A running clock: "0:05", "12:30", "1:02:03".
pub fn clock_text(duration: Duration) -> String {
    let secs = duration.as_secs();
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_suite::{
        Latency,
        test_support::{load_endpoint, load_progress, load_stats, load_test, request_ref},
    };

    fn thresholds(warning_ms: Option<u32>, danger_ms: Option<u32>) -> Thresholds {
        Thresholds {
            warning_ms,
            danger_ms,
        }
    }

    #[test]
    fn rows_follow_the_endpoints_then_the_total_with_their_thresholds() {
        let fast = load_endpoint(request_ref(), 1);
        let mut slow = load_endpoint(request_ref(), 1);
        slow.thresholds = Some(thresholds(Some(800), None));
        let mut suite = load_test(None, vec![fast.clone(), slow.clone()]);
        suite.load_mut().unwrap().thresholds = thresholds(Some(100), Some(500));
        let mut progress = load_progress(suite.load().unwrap());
        let mut snapshot = (*progress.snapshot).clone();
        snapshot.endpoints[0].stats = load_stats(10, [50, 120, 400, 600]);
        snapshot.endpoints[1].stats = load_stats(5, [700, 900, 900, 900]);
        snapshot.total = load_stats(15, [90, 600, 900, 900]);
        progress.apply(Arc::new(snapshot));

        let rows = progress.rows();
        let summary: Vec<_> = rows
            .iter()
            .map(|row| {
                (
                    row.endpoint.map(|e| e.id),
                    row.stats.requests,
                    row.thresholds,
                    row.levels(),
                )
            })
            .collect();
        use ThresholdLevel::{Danger, Warning};
        assert_eq!(
            summary,
            [
                (
                    Some(fast.id),
                    10,
                    thresholds(Some(100), Some(500)),
                    LatencyLevels {
                        average: None,
                        p95: Some(Warning),
                        p99: Some(Warning),
                        max: Some(Danger),
                    }
                ),
                (
                    Some(slow.id),
                    5,
                    thresholds(Some(800), Some(500)),
                    LatencyLevels {
                        average: Some(Danger),
                        p95: Some(Danger),
                        p99: Some(Danger),
                        max: Some(Danger),
                    }
                ),
                (
                    None,
                    15,
                    thresholds(Some(100), Some(500)),
                    LatencyLevels {
                        average: None,
                        p95: Some(Danger),
                        p99: Some(Danger),
                        max: Some(Danger),
                    }
                ),
            ]
        );
    }

    #[test]
    fn no_latency_or_thresholds_rates_nothing() {
        let suite = load_test(None, vec![load_endpoint(request_ref(), 1)]);
        let progress = load_progress(suite.load().unwrap());
        assert!(
            progress
                .rows()
                .iter()
                .all(|row| row.levels() == LatencyLevels::default())
        );
        let row = LoadRow {
            endpoint: None,
            stats: &LoadStats {
                latency: Some(Latency {
                    average: Duration::from_secs(5),
                    p95: Duration::from_secs(5),
                    p99: Duration::from_secs(5),
                    max: Duration::from_secs(5),
                }),
                ..LoadStats::default()
            },
            thresholds: Thresholds::default(),
        };
        assert_eq!(row.levels(), LatencyLevels::default());
    }

    #[test]
    fn remaining_time_counts_down_a_fixed_duration_and_running_ends_with_the_end() {
        let suite = load_test(None, vec![load_endpoint(request_ref(), 1)]);
        let mut progress = load_progress(suite.load().unwrap());
        Arc::make_mut(&mut progress.info).duration = Some(Duration::from_secs(10));
        let mut snapshot = (*progress.snapshot).clone();
        snapshot.elapsed = Duration::from_millis(2_500);
        progress.apply(Arc::new(snapshot.clone()));
        assert_eq!(progress.remaining(), Some(Duration::from_millis(7_500)));
        assert!(progress.is_running());

        snapshot.elapsed = Duration::from_secs(11);
        snapshot.end = Some(LoadEnd {
            cancelled: false,
            elapsed: snapshot.elapsed,
        });
        progress.apply(Arc::new(snapshot));
        assert_eq!(progress.remaining(), Some(Duration::ZERO));
        assert!(!progress.is_running());

        Arc::make_mut(&mut progress.info).duration = None;
        assert_eq!(progress.remaining(), None);
    }

    #[test]
    fn an_abandoned_run_ends_cancelled_with_its_last_stats() {
        let suite = load_test(None, vec![load_endpoint(request_ref(), 1)]);
        let mut progress = load_progress(suite.load().unwrap());
        let mut snapshot = (*progress.snapshot).clone();
        snapshot.elapsed = Duration::from_secs(2);
        snapshot.total = load_stats(7, [1, 2, 3, 4]);
        progress.apply(Arc::new(snapshot));

        progress.abandon(Duration::from_secs(3));

        let end = LoadEnd {
            cancelled: true,
            elapsed: Duration::from_secs(3),
        };
        assert_eq!(progress.end(), Some(end));
        assert_eq!(progress.snapshot.elapsed, Duration::from_secs(3));
        assert_eq!(progress.snapshot.total.requests, 7);

        progress.abandon(Duration::from_secs(9));
        assert_eq!(progress.end(), Some(end));
    }

    #[test]
    fn texts_read_naturally() {
        assert_eq!(load_text(LoadModel::VirtualUsers(1)), "1 virtual user");
        assert_eq!(load_text(LoadModel::VirtualUsers(50)), "50 virtual users");
        assert_eq!(
            load_text(LoadModel::RequestsPerSecond(1)),
            "1 request per second"
        );
        assert_eq!(
            load_text(LoadModel::RequestsPerSecond(200)),
            "200 requests per second"
        );
        assert_eq!(
            load_unit(LoadModel::VirtualUsers(5), false),
            "virtual users"
        );
        assert_eq!(load_unit(LoadModel::VirtualUsers(5), true), "users");
        assert_eq!(load_unit(LoadModel::RequestsPerSecond(5), true), "req/s");
        let secs = Duration::from_secs;
        assert_eq!(length_text(secs(45)), "45 s");
        assert_eq!(length_text(secs(120)), "2 min");
        assert_eq!(length_text(secs(90)), "1 min 30 s");
        assert_eq!(clock_text(Duration::from_millis(5_900)), "0:05");
        assert_eq!(clock_text(secs(750)), "12:30");
        assert_eq!(clock_text(secs(3_723)), "1:02:03");
    }

    #[test]
    fn hosts_are_listed_once_in_endpoint_order() {
        let suite = load_test(
            None,
            vec![
                load_endpoint(request_ref(), 1),
                load_endpoint(request_ref(), 1),
                load_endpoint(request_ref(), 1),
            ],
        );
        let mut progress = load_progress(suite.load().unwrap());
        let info = Arc::make_mut(&mut progress.info);
        for (endpoint, host) in info.endpoints.iter_mut().zip(["b:1", "a", "b:1"]) {
            endpoint.host = host.into();
        }
        assert_eq!(progress.info.hosts(), ["b:1", "a"]);
    }
}
