//! What run history keeps of a load run: what it ran with, its thresholds,
//! and the last snapshot's totals and per-endpoint stats.

use std::{sync::Arc, time::Duration};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    Clamped, EndpointStats, Latency, LoadEnd, LoadNotes, LoadProgress, LoadRunInfo, LoadSnapshot,
    LoadStats, RunEndpoint,
};
use crate::{
    request::HttpMethod,
    test_suite::{
        LoadEndpoint, LoadModel, LoadTest, RequestRef, RunDuration, RunOutcome, RunRecordSummary,
        TestRunRecord, Thresholds, api::response_query::cap,
    },
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoadRunRecord {
    /// How long it ran.
    pub duration_ms: u64,
    /// After clamping to the caps.
    pub load: LoadModel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clamped: Option<Clamped>,
    /// `None`: until stopped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planned_duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// The test's; endpoints keep their own overrides.
    #[serde(default)]
    pub thresholds: Thresholds,
    pub total: StoredLoadStats,
    /// In the plan's order.
    pub endpoints: Vec<StoredEndpoint>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StoredEndpoint {
    pub id: Uuid,
    pub name: String,
    pub method: HttpMethod,
    pub host: String,
    pub request: RequestRef,
    pub weight: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thresholds: Option<Thresholds>,
    pub stats: StoredLoadStats,
}

/// [`LoadStats`] at the end of a run; the recent rate isn't kept.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StoredLoadStats {
    pub requests: u64,
    pub requests_per_second: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_us: Option<StoredLatency>,
    pub timeouts: u64,
    pub connection_errors: u64,
    pub non_success: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub timing_out: bool,
}

/// In microseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredLatency {
    pub average: u64,
    pub p95: u64,
    pub p99: u64,
    pub max: u64,
}

impl TestRunRecord {
    /// `None` while the run is still going.
    pub fn load(
        suite_id: Uuid,
        started_at: DateTime<Utc>,
        finished_at: DateTime<Utc>,
        progress: &LoadProgress,
    ) -> Option<Self> {
        let end = progress.end()?;
        let outcome = if end.cancelled {
            RunOutcome::Cancelled
        } else {
            RunOutcome::Finished
        };
        Some(Self {
            suite_id,
            started_at,
            finished_at,
            outcome,
            summary: RunRecordSummary::Load(LoadRunRecord::new(progress)),
        })
    }
}

impl LoadRunRecord {
    fn new(progress: &LoadProgress) -> Self {
        let (info, snapshot) = (&progress.info, &progress.snapshot);
        let endpoints = snapshot
            .endpoints
            .iter()
            .filter_map(|stats| {
                let shown = info.endpoints.iter().find(|e| e.id == stats.id)?;
                let endpoint = info.test.endpoints.iter().find(|e| e.id == stats.id)?;
                Some(StoredEndpoint {
                    id: stats.id,
                    name: cap(&shown.name),
                    method: shown.method,
                    host: cap(&shown.host),
                    request: endpoint.request,
                    weight: endpoint.weight,
                    thresholds: endpoint.thresholds,
                    stats: StoredLoadStats::new(&stats.stats),
                })
            })
            .collect();
        Self {
            duration_ms: millis(snapshot.elapsed),
            load: info.load,
            clamped: snapshot.notes.clamped,
            planned_duration_ms: info.duration.map(millis),
            timeout_ms: info.timeout.map(millis),
            thresholds: info.test.thresholds,
            total: StoredLoadStats::new(&snapshot.total),
            endpoints,
        }
    }
}

impl StoredLoadStats {
    fn new(stats: &LoadStats) -> Self {
        let micros = |d: Duration| u64::try_from(d.as_micros()).unwrap_or(u64::MAX);
        Self {
            requests: stats.requests,
            requests_per_second: stats.requests_per_second,
            latency_us: stats.latency.map(|latency| StoredLatency {
                average: micros(latency.average),
                p95: micros(latency.p95),
                p99: micros(latency.p99),
                max: micros(latency.max),
            }),
            timeouts: stats.timeouts,
            connection_errors: stats.connection_errors,
            non_success: stats.non_success,
            timing_out: stats.timing_out,
        }
    }

    /// Rates over the whole run stand in for the recent rate.
    fn to_stats(&self) -> LoadStats {
        LoadStats {
            requests: self.requests,
            requests_per_second: self.requests_per_second,
            recent_requests_per_second: self.requests_per_second,
            latency: self.latency_us.map(|latency| Latency {
                average: Duration::from_micros(latency.average),
                p95: Duration::from_micros(latency.p95),
                p99: Duration::from_micros(latency.p99),
                max: Duration::from_micros(latency.max),
            }),
            timeouts: self.timeouts,
            connection_errors: self.connection_errors,
            non_success: self.non_success,
            timing_out: self.timing_out,
        }
    }
}

impl LoadProgress {
    /// A saved run as the live view shows it once ended; `outcome` tells a
    /// stopped run from a finished one.
    pub fn from_record(outcome: RunOutcome, record: &LoadRunRecord) -> Self {
        Self {
            info: Arc::new(LoadRunInfo::from_record(record)),
            snapshot: Arc::new(LoadSnapshot::from_record(outcome, record)),
        }
    }
}

impl LoadRunInfo {
    /// The test is rebuilt from what the run kept, enough to rate its
    /// latencies.
    pub fn from_record(record: &LoadRunRecord) -> Self {
        let duration = record.planned_duration_ms.map(Duration::from_millis);
        let test = LoadTest {
            endpoints: record
                .endpoints
                .iter()
                .map(|endpoint| LoadEndpoint {
                    id: endpoint.id,
                    request: endpoint.request,
                    weight: endpoint.weight,
                    thresholds: endpoint.thresholds,
                })
                .collect(),
            load: record.load,
            duration: duration.map_or(RunDuration::Indefinite, |d| {
                RunDuration::Fixed(u32::try_from(d.as_secs()).unwrap_or(u32::MAX))
            }),
            timeout_ms: record
                .timeout_ms
                .map(|ms| u32::try_from(ms).unwrap_or(u32::MAX)),
            thresholds: record.thresholds,
        };
        Self {
            test,
            load: record.load,
            duration,
            timeout: record.timeout_ms.map(Duration::from_millis),
            endpoints: record
                .endpoints
                .iter()
                .map(|endpoint| RunEndpoint {
                    id: endpoint.id,
                    name: endpoint.name.clone(),
                    method: endpoint.method,
                    host: endpoint.host.clone(),
                })
                .collect(),
        }
    }
}

impl LoadSnapshot {
    /// The last snapshot of a saved run.
    pub fn from_record(outcome: RunOutcome, record: &LoadRunRecord) -> Self {
        let elapsed = Duration::from_millis(record.duration_ms);
        Self {
            elapsed,
            total: record.total.to_stats(),
            endpoints: record
                .endpoints
                .iter()
                .map(|endpoint| EndpointStats {
                    id: endpoint.id,
                    stats: endpoint.stats.to_stats(),
                })
                .collect(),
            notes: LoadNotes {
                clamped: record.clamped,
                rate_shortfall: None,
            },
            end: Some(LoadEnd {
                cancelled: outcome == RunOutcome::Cancelled,
                elapsed,
            }),
        }
    }
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_suite::{
        ThresholdLevel,
        test_support::{
            LOAD_RUN_RECORD_V1, load_endpoint, load_progress, load_stats, load_test, request_ref,
        },
    };

    /// Two endpoints, the second with its own warning time, after 30 s.
    fn ended(cancelled: bool) -> LoadProgress {
        let mut slow = load_endpoint(request_ref(), 3);
        slow.thresholds = Some(Thresholds {
            warning_ms: Some(800),
            danger_ms: None,
        });
        let mut suite = load_test(None, vec![load_endpoint(request_ref(), 1), slow]);
        suite.load_mut().unwrap().thresholds = Thresholds {
            warning_ms: Some(100),
            danger_ms: Some(500),
        };
        let mut progress = load_progress(suite.load().unwrap());
        let info = Arc::make_mut(&mut progress.info);
        info.duration = Some(Duration::from_secs(30));
        info.timeout = Some(Duration::from_secs(10));
        let snapshot = Arc::make_mut(&mut progress.snapshot);
        snapshot.elapsed = Duration::from_millis(30_012);
        snapshot.endpoints[0].stats = load_stats(300, [40, 120, 400, 600]);
        let mut slow_stats = load_stats(100, [700, 900, 900, 950]);
        slow_stats.timeouts = 4;
        slow_stats.timing_out = true;
        slow_stats.recent_requests_per_second = 1.5;
        snapshot.endpoints[1].stats = slow_stats;
        snapshot.total = load_stats(400, [205, 600, 900, 950]);
        snapshot.total.latency.as_mut().unwrap().average = Duration::from_micros(205_400);
        snapshot.notes.clamped = Some(Clamped {
            requested: 900,
            cap: 500,
        });
        snapshot.end = Some(LoadEnd {
            cancelled,
            elapsed: snapshot.elapsed,
        });
        progress
    }

    fn record_of(progress: &LoadProgress) -> TestRunRecord {
        let at = DateTime::UNIX_EPOCH;
        TestRunRecord::load(Uuid::nil(), at, at, progress).unwrap()
    }

    fn load_record(record: &TestRunRecord) -> &LoadRunRecord {
        match &record.summary {
            RunRecordSummary::Load(load) => load,
            RunRecordSummary::Api(_) => panic!("not a load run"),
        }
    }

    #[test]
    fn a_running_load_run_has_no_record_and_an_ended_one_has_its_outcome() {
        let mut running = ended(false);
        Arc::make_mut(&mut running.snapshot).end = None;
        let at = DateTime::UNIX_EPOCH;
        assert!(TestRunRecord::load(Uuid::nil(), at, at, &running).is_none());

        assert_eq!(record_of(&ended(false)).outcome, RunOutcome::Finished);
        let stopped = record_of(&ended(true));
        assert_eq!(stopped.outcome, RunOutcome::Cancelled);
        assert_eq!(stopped.summary.kind(), crate::test_suite::SuiteType::Load);
        assert_eq!(load_record(&stopped).duration_ms, 30_012);
    }

    #[test]
    fn a_saved_load_run_shows_the_same_numbers_and_levels() {
        for cancelled in [false, true] {
            let live = ended(cancelled);
            let record = record_of(&live);
            let json = serde_json::to_string(load_record(&record)).unwrap();
            let decoded: LoadRunRecord = serde_json::from_str(&json).unwrap();
            assert_eq!(&decoded, load_record(&record));

            let past = LoadProgress::from_record(record.outcome, &decoded);
            assert_eq!(past.end(), live.end());
            assert_eq!(past.snapshot.elapsed, live.snapshot.elapsed);
            assert_eq!(past.snapshot.notes.clamped, live.snapshot.notes.clamped);
            assert_eq!(past.info.endpoints, live.info.endpoints);
            assert_eq!(past.info.duration, live.info.duration);
            assert_eq!(past.info.timeout, live.info.timeout);
            let summary = |progress: &LoadProgress| {
                progress
                    .rows()
                    .iter()
                    .map(|row| {
                        let mut stats = row.stats.clone();
                        stats.recent_requests_per_second = stats.requests_per_second;
                        (
                            row.endpoint.map(|e| e.id),
                            stats,
                            row.thresholds,
                            row.levels(),
                        )
                    })
                    .collect::<Vec<_>>()
            };
            assert_eq!(summary(&past), summary(&live));
        }
        let past =
            LoadProgress::from_record(RunOutcome::Finished, load_record(&record_of(&ended(false))));
        let rows = past.rows();
        assert_eq!(rows[1].levels().average, Some(ThresholdLevel::Danger));
        assert!(rows[1].stats.timing_out);
    }

    #[test]
    fn load_records_in_the_first_format_still_decode() {
        let old: serde_json::Value = serde_json::from_str(LOAD_RUN_RECORD_V1).unwrap();
        let record: LoadRunRecord = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(serde_json::to_value(&record).unwrap(), old);

        assert_eq!(record.duration_ms, 30_012);
        assert_eq!(record.load, LoadModel::RequestsPerSecond(500));
        assert_eq!(record.planned_duration_ms, Some(30_000));
        assert_eq!(record.total.requests, 400);
        let (fast, slow) = (&record.endpoints[0], &record.endpoints[1]);
        assert_eq!(fast.method, HttpMethod::Get);
        assert_eq!(fast.stats.latency_us.unwrap().average, 8_400);
        assert_eq!(slow.thresholds.unwrap().warning_ms, Some(800));
        assert!(slow.stats.timing_out && !fast.stats.timing_out);

        let past = LoadProgress::from_record(RunOutcome::Cancelled, &record);
        assert_eq!(past.end().map(|end| end.cancelled), Some(true));
        assert_eq!(past.rows().len(), 3);
    }
}
