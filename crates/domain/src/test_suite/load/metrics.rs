//! Folding a load run's samples into per-endpoint and overall stats.

use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

use hdrhistogram::Histogram;
use uuid::Uuid;

use super::{Clamped, LoadEnd, LoadNote, LoadPlan, LoadSample, LoadSink, SampleOutcome};

/// The recent window behind "Timing out" and the recent rate, in whole
/// seconds; the current second counts, so it covers 4–5 s.
const WINDOW_SECS: u64 = 5;

/// An endpoint is timing out when more than this share of its recent
/// requests did.
const TIMING_OUT_SHARE: f64 = 0.1;

/// Latencies in microseconds to 3 significant digits (±0.1%).
const SIGNIFICANT_DIGITS: u8 = 3;

/// The run's stats at one moment. Built off the UI thread and sent in an
/// `Arc`.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadSnapshot {
    pub elapsed: Duration,
    pub total: LoadStats,
    /// In the plan's order.
    pub endpoints: Vec<EndpointStats>,
    pub notes: LoadNotes,
    /// Set on the last snapshot only.
    pub end: Option<LoadEnd>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EndpointStats {
    /// The [`LoadEndpoint`](crate::test_suite::LoadEndpoint)'s id.
    pub id: Uuid,
    pub stats: LoadStats,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoadStats {
    /// Every finished request, whatever its outcome.
    pub requests: u64,
    /// Over the whole run.
    pub requests_per_second: f64,
    /// Over the last few seconds.
    pub recent_requests_per_second: f64,
    /// Over responses and timeouts (a timeout counts as its timeout);
    /// `None` until there's one.
    pub latency: Option<Latency>,
    pub timeouts: u64,
    pub connection_errors: u64,
    /// Responses outside 2xx.
    pub non_success: u64,
    /// More than 10% of the last few seconds' requests timed out.
    pub timing_out: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Latency {
    pub average: Duration,
    pub p95: Duration,
    pub p99: Duration,
    pub max: Duration,
}

/// What the engine has said so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LoadNotes {
    pub clamped: Option<Clamped>,
    /// Set while the request rate falls short of the target.
    pub rate_shortfall: Option<RateShortfall>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RateShortfall {
    pub target: u32,
    pub achieved: u32,
}

impl LoadSnapshot {
    /// Before any sample: zero stats for each endpoint.
    pub fn starting(plan: &LoadPlan) -> Self {
        Self {
            elapsed: Duration::ZERO,
            total: LoadStats::default(),
            endpoints: plan
                .endpoints()
                .iter()
                .map(|endpoint| EndpointStats {
                    id: endpoint.id,
                    stats: LoadStats::default(),
                })
                .collect(),
            notes: LoadNotes {
                clamped: plan.clamped(),
                rate_shortfall: None,
            },
            end: None,
        }
    }
}

/// The run's [`LoadSink`]. Each sample locks its endpoint's series, then
/// the total's, one at a time; a snapshot locks them one at a time too, so
/// a live total can be a sample ahead of its endpoints.
pub(super) struct LoadCollector {
    start: Instant,
    endpoints: Vec<(Uuid, Mutex<Series>)>,
    total: Mutex<Series>,
    notes: Mutex<LoadNotes>,
}

impl LoadCollector {
    pub(super) fn new(plan: &LoadPlan) -> Self {
        let ids = plan.endpoints().iter().map(|e| e.id);
        Self::with_endpoints(ids, plan.clamped())
    }

    pub(super) fn with_endpoints(
        ids: impl IntoIterator<Item = Uuid>,
        clamped: Option<Clamped>,
    ) -> Self {
        Self {
            start: Instant::now(),
            endpoints: ids
                .into_iter()
                .map(|id| (id, Mutex::new(Series::new())))
                .collect(),
            total: Mutex::new(Series::new()),
            notes: Mutex::new(LoadNotes {
                clamped,
                rate_shortfall: None,
            }),
        }
    }

    pub(super) fn elapsed(&self) -> Duration {
        self.start.elapsed()
    }

    /// Records `sample` as finishing `at` into the run.
    pub(super) fn record_at(&self, sample: LoadSample, at: Duration) {
        let Some((_, series)) = self.endpoints.get(sample.endpoint) else {
            return;
        };
        series.lock().unwrap().record(&sample, at);
        self.total.lock().unwrap().record(&sample, at);
    }

    pub(super) fn snapshot(&self) -> LoadSnapshot {
        self.snapshot_at(self.elapsed(), None)
    }

    /// The stats `elapsed` into the run.
    pub(super) fn snapshot_at(&self, elapsed: Duration, end: Option<LoadEnd>) -> LoadSnapshot {
        LoadSnapshot {
            elapsed,
            endpoints: self
                .endpoints
                .iter()
                .map(|(id, series)| EndpointStats {
                    id: *id,
                    stats: series.lock().unwrap().stats(elapsed),
                })
                .collect(),
            total: self.total.lock().unwrap().stats(elapsed),
            notes: *self.notes.lock().unwrap(),
            end,
        }
    }
}

impl LoadSink for LoadCollector {
    fn record(&self, sample: LoadSample) {
        self.record_at(sample, self.elapsed());
    }

    fn note(&self, note: LoadNote) {
        let mut notes = self.notes.lock().unwrap();
        match note {
            LoadNote::Clamped(clamped) => notes.clamped = Some(clamped),
            LoadNote::CantReachTargetRate { target, achieved } => {
                notes.rate_shortfall = Some(RateShortfall { target, achieved });
            }
            LoadNote::TargetRateReached => notes.rate_shortfall = None,
        }
    }
}

/// One endpoint's or the total's samples.
struct Series {
    /// Microseconds of responses and timeouts.
    latencies: Histogram<u64>,
    latency_sum: Duration,
    latency_max: Duration,
    requests: u64,
    timeouts: u64,
    connection_errors: u64,
    non_success: u64,
    recent: [Bucket; WINDOW_SECS as usize],
}

/// Requests finished in one second of the run.
#[derive(Clone, Copy, Default)]
struct Bucket {
    second: u64,
    requests: u64,
    timeouts: u64,
}

impl Series {
    fn new() -> Self {
        Self {
            latencies: Histogram::new(SIGNIFICANT_DIGITS).expect("valid histogram settings"),
            latency_sum: Duration::ZERO,
            latency_max: Duration::ZERO,
            requests: 0,
            timeouts: 0,
            connection_errors: 0,
            non_success: 0,
            recent: [Bucket::default(); WINDOW_SECS as usize],
        }
    }

    fn record(&mut self, sample: &LoadSample, at: Duration) {
        self.requests += 1;
        let timeout = match sample.outcome {
            SampleOutcome::Ok => false,
            SampleOutcome::NonSuccess(_) => {
                self.non_success += 1;
                false
            }
            SampleOutcome::Timeout => {
                self.timeouts += 1;
                true
            }
            SampleOutcome::ConnectionError => {
                self.connection_errors += 1;
                false
            }
        };
        if sample.outcome != SampleOutcome::ConnectionError {
            let micros = u64::try_from(sample.elapsed.as_micros()).unwrap_or(u64::MAX);
            if self.latencies.record(micros).is_err() {
                self.latencies.saturating_record(micros);
            }
            self.latency_sum += sample.elapsed;
            self.latency_max = self.latency_max.max(sample.elapsed);
        }
        let second = at.as_secs();
        let bucket = &mut self.recent[(second % WINDOW_SECS) as usize];
        if bucket.second != second {
            *bucket = Bucket {
                second,
                ..Bucket::default()
            };
        }
        bucket.requests += 1;
        bucket.timeouts += u64::from(timeout);
    }

    fn stats(&self, elapsed: Duration) -> LoadStats {
        let now = elapsed.as_secs();
        let first = (now + 1).saturating_sub(WINDOW_SECS);
        let (recent, recent_timeouts) = self
            .recent
            .iter()
            .filter(|b| (first..=now).contains(&b.second))
            .fold((0, 0), |(r, t), b| (r + b.requests, t + b.timeouts));
        let window = elapsed.saturating_sub(Duration::from_secs(first));
        LoadStats {
            requests: self.requests,
            requests_per_second: per_second(self.requests, elapsed),
            recent_requests_per_second: per_second(recent, window),
            latency: self.latency(),
            timeouts: self.timeouts,
            connection_errors: self.connection_errors,
            non_success: self.non_success,
            timing_out: recent_timeouts as f64 > recent as f64 * TIMING_OUT_SHARE,
        }
    }

    fn latency(&self) -> Option<Latency> {
        let count = self.latencies.len();
        if count == 0 {
            return None;
        }
        let max = self.latency_max;
        let mut quantiles = self.latencies.value_at_quantiles([0.95, 0.99]);
        let mut at = || Duration::from_micros(quantiles.next().unwrap_or(0)).min(max);
        Some(Latency {
            average: Duration::from_nanos((self.latency_sum.as_nanos() / u128::from(count)) as u64),
            p95: at(),
            p99: at(),
            max,
        })
    }
}

fn per_second(count: u64, over: Duration) -> f64 {
    if over.is_zero() {
        0.0
    } else {
        count as f64 / over.as_secs_f64()
    }
}
