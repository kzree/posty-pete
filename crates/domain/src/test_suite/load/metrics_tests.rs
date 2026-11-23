use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use futures::{StreamExt as _, channel::oneshot, executor::block_on};
use uuid::Uuid;

use super::{metrics::LoadCollector, report::report, *};
use crate::test_suite::{
    LoadEndpoint, LoadTest, Thresholds,
    test_support::{load_endpoint, request_ref},
};

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

fn secs(secs: f64) -> Duration {
    Duration::from_secs_f64(secs)
}

fn sample(endpoint: usize, elapsed: Duration, outcome: SampleOutcome) -> LoadSample {
    LoadSample {
        endpoint,
        elapsed,
        outcome,
        bytes: 0,
    }
}

fn collector(endpoints: usize) -> (LoadCollector, Vec<Uuid>) {
    let ids: Vec<Uuid> = (0..endpoints).map(|_| Uuid::new_v4()).collect();
    (LoadCollector::with_endpoints(ids.clone(), None), ids)
}

fn within(value: Duration, expected: Duration, share: f64) {
    let off = value.abs_diff(expected).as_secs_f64();
    assert!(
        off <= expected.as_secs_f64() * share,
        "{value:?} vs {expected:?}"
    );
}

#[test]
fn latency_percentiles_are_within_the_histograms_precision() {
    let (collector, _) = collector(1);
    for i in 1..=1000 {
        collector.record_at(sample(0, ms(i), SampleOutcome::Ok), secs(0.5));
    }

    let snapshot = collector.snapshot_at(secs(1.0), None);
    let latency = snapshot.endpoints[0].stats.latency.unwrap();

    assert_eq!(latency.average, Duration::from_micros(500_500));
    within(latency.p95, ms(950), 0.001);
    within(latency.p99, ms(990), 0.001);
    assert_eq!(latency.max, ms(1000));
    assert_eq!(snapshot.total.latency, Some(latency));
}

#[test]
fn a_single_sample_is_every_percentile_and_none_has_no_latency() {
    let (collector, _) = collector(2);
    collector.record_at(sample(0, ms(123), SampleOutcome::Ok), secs(0.1));

    let snapshot = collector.snapshot_at(secs(0.2), None);

    let latency = snapshot.endpoints[0].stats.latency.unwrap();
    assert_eq!(
        (latency.average, latency.p95, latency.p99, latency.max),
        (ms(123), ms(123), ms(123), ms(123))
    );
    assert_eq!(snapshot.endpoints[1].stats, LoadStats::default());
}

#[test]
fn outcomes_are_counted_per_endpoint_and_in_total() {
    let (collector, ids) = collector(2);
    let outcomes = [
        (0, SampleOutcome::Ok),
        (0, SampleOutcome::NonSuccess(500)),
        (0, SampleOutcome::NonSuccess(404)),
        (1, SampleOutcome::Timeout),
        (1, SampleOutcome::ConnectionError),
        (1, SampleOutcome::Ok),
    ];
    for (endpoint, outcome) in outcomes {
        collector.record_at(sample(endpoint, ms(100), outcome), secs(0.5));
    }
    collector.record_at(sample(1, ms(1), SampleOutcome::ConnectionError), secs(0.5));
    collector.record_at(sample(7, ms(1), SampleOutcome::Ok), secs(0.5));

    let snapshot = collector.snapshot_at(secs(2.0), None);

    let ids_in_order: Vec<Uuid> = snapshot.endpoints.iter().map(|e| e.id).collect();
    assert_eq!(ids_in_order, ids);
    let counts = |stats: &LoadStats| {
        (
            stats.requests,
            stats.non_success,
            stats.timeouts,
            stats.connection_errors,
        )
    };
    assert_eq!(counts(&snapshot.endpoints[0].stats), (3, 2, 0, 0));
    assert_eq!(counts(&snapshot.endpoints[1].stats), (4, 0, 1, 2));
    assert_eq!(counts(&snapshot.total), (7, 2, 1, 2));
    assert_eq!(snapshot.total.requests_per_second, 3.5);
    // Connection errors have no latency to speak of.
    let endpoint = snapshot.endpoints[1].stats.latency.unwrap();
    assert_eq!((endpoint.average, endpoint.max), (ms(100), ms(100)));
}

#[test]
fn timing_out_follows_the_last_few_seconds() {
    let (collector, _) = collector(2);
    let record = |endpoint, outcome, at| collector.record_at(sample(endpoint, ms(50), outcome), at);
    for tenth in 0..20 {
        record(0, SampleOutcome::Ok, secs(f64::from(tenth) / 10.0));
        record(1, SampleOutcome::Ok, secs(f64::from(tenth) / 10.0));
    }
    for at in [2.5, 2.6, 2.7] {
        record(0, SampleOutcome::Timeout, secs(at));
    }
    for _ in 0..19 {
        record(1, SampleOutcome::Ok, secs(2.5));
    }
    record(1, SampleOutcome::Timeout, secs(2.6));

    let timing_out = |at| {
        let snapshot = collector.snapshot_at(at, None);
        let flags: Vec<bool> = snapshot
            .endpoints
            .iter()
            .map(|e| e.stats.timing_out)
            .collect();
        (flags, snapshot.total.timing_out)
    };

    // 3 of 23 (over 10%); 1 of 40 (not); total 4 of 63 (not).
    assert_eq!(timing_out(secs(3.0)), (vec![true, false], false));
    assert_eq!(timing_out(secs(4.9)), (vec![true, false], false));
    // The first two seconds fall out: 3 of 3, 1 of 20 and 4 of 23.
    assert_eq!(timing_out(secs(6.5)), (vec![true, false], true));
    // Everything falls out.
    assert_eq!(timing_out(secs(8.0)), (vec![false, false], false));

    let overall = collector.snapshot_at(secs(8.0), None).endpoints[0]
        .stats
        .clone();
    assert_eq!((overall.requests, overall.timeouts), (23, 3));
}

#[test]
fn recent_rate_covers_the_window_and_overall_rate_the_run() {
    let (collector, _) = collector(1);
    for tenth in 0..100 {
        let at = secs(f64::from(tenth) / 10.0);
        collector.record_at(sample(0, ms(1), SampleOutcome::Ok), at);
    }
    for _ in 0..40 {
        collector.record_at(sample(0, ms(1), SampleOutcome::Ok), secs(9.5));
    }

    let stats = collector.snapshot_at(secs(10.0), None).total;

    assert_eq!(stats.requests_per_second, 14.0);
    // Seconds 6 to 9: 40 + 40 more in 4 s.
    assert_eq!(stats.recent_requests_per_second, 20.0);
    assert_eq!(
        collector
            .snapshot_at(Duration::ZERO, None)
            .total
            .requests_per_second,
        0.0
    );
}

#[test]
fn notes_keep_the_clamp_and_the_current_shortfall() {
    let clamped = Clamped {
        requested: 9,
        cap: 5,
    };
    let collector = LoadCollector::with_endpoints([], Some(clamped));
    let notes = || collector.snapshot().notes;
    assert_eq!(
        notes(),
        LoadNotes {
            clamped: Some(clamped),
            rate_shortfall: None
        }
    );

    collector.note(LoadNote::CantReachTargetRate {
        target: 100,
        achieved: 40,
    });
    collector.note(LoadNote::CantReachTargetRate {
        target: 100,
        achieved: 60,
    });
    assert_eq!(
        notes().rate_shortfall,
        Some(RateShortfall {
            target: 100,
            achieved: 60
        })
    );
    collector.note(LoadNote::TargetRateReached);
    assert_eq!(notes().rate_shortfall, None);
    assert_eq!(notes().clamped, Some(clamped));
}

#[test]
fn snapshots_come_on_a_timer_then_a_last_one_at_the_end() {
    let (collector, ids) = collector(1);
    let collector = Arc::new(collector);
    let (end_tx, end) = oneshot::channel();
    let every = ms(20);
    let started = Instant::now();
    let mut snapshots = report(collector.clone(), end, every);
    collector.record(sample(0, ms(5), SampleOutcome::Ok));
    let mut live: Vec<_> = (0..2)
        .map(|_| block_on(snapshots.next()).unwrap())
        .collect();
    collector.record(sample(0, ms(5), SampleOutcome::Ok));
    let end = LoadEnd {
        cancelled: false,
        elapsed: secs(0.111),
    };
    end_tx.send(end).unwrap();

    live.extend(block_on(snapshots.collect::<Vec<_>>()));

    let ran = started.elapsed();
    let last = live.pop().unwrap();
    assert!(live.len() >= 2, "{}", live.len());
    assert!(
        live.len() as u128 <= ran.as_millis() / 20 + 1,
        "{} in {ran:?}",
        live.len()
    );
    assert!(live.iter().all(|s| s.end.is_none()));
    assert!(live.windows(2).all(|w| w[0].elapsed < w[1].elapsed));
    assert!(live.iter().all(|s| s.elapsed >= every));
    assert_eq!(last.end, Some(end));
    assert_eq!(last.elapsed, end.elapsed);
    assert_eq!(last.endpoints[0].id, ids[0]);
    assert_eq!(last.total.requests, 2);
}

#[test]
fn a_run_that_ends_without_a_word_ends_as_cancelled() {
    let (collector, _) = collector(1);
    let (end_tx, end) = oneshot::channel::<LoadEnd>();
    let snapshots = report(Arc::new(collector), end, Duration::from_secs(60));
    drop(end_tx);

    let snapshots: Vec<_> = block_on(snapshots.collect());

    assert_eq!(snapshots.len(), 1);
    assert!(snapshots[0].end.unwrap().cancelled);
}

#[test]
fn levels_go_by_the_highest_threshold_exceeded() {
    let thresholds = Thresholds {
        warning_ms: Some(200),
        danger_ms: Some(500),
    };
    let level = |value| thresholds.level(ms(value));
    assert_eq!(level(200), None);
    assert_eq!(level(201), Some(ThresholdLevel::Warning));
    assert_eq!(level(500), Some(ThresholdLevel::Warning));
    assert_eq!(level(501), Some(ThresholdLevel::Danger));
    assert_eq!(Thresholds::default().level(ms(10_000)), None);
    let danger_only = Thresholds {
        warning_ms: None,
        danger_ms: Some(100),
    };
    assert_eq!(danger_only.level(ms(50)), None);
    assert_eq!(danger_only.level(ms(150)), Some(ThresholdLevel::Danger));
}

#[test]
fn an_endpoint_override_falls_back_to_the_test_per_threshold() {
    let mut overridden = load_endpoint(request_ref(), 1);
    overridden.thresholds = Some(Thresholds {
        warning_ms: Some(50),
        danger_ms: None,
    });
    let plain = LoadEndpoint::new(request_ref());
    let test = LoadTest {
        endpoints: vec![overridden.clone(), plain.clone()],
        thresholds: Thresholds {
            warning_ms: Some(200),
            danger_ms: Some(500),
        },
        ..LoadTest::default()
    };

    assert_eq!(
        test.thresholds_for(Some(overridden.id)),
        Thresholds {
            warning_ms: Some(50),
            danger_ms: Some(500)
        }
    );
    assert_eq!(test.thresholds_for(Some(plain.id)), test.thresholds);
    assert_eq!(test.thresholds_for(None), test.thresholds);
    assert_eq!(test.thresholds_for(Some(Uuid::new_v4())), test.thresholds);
}

#[test]
fn danger_below_warning_is_out_of_order() {
    let thresholds = |warning_ms, danger_ms| Thresholds {
        warning_ms,
        danger_ms,
    };
    assert!(thresholds(Some(200), Some(200)).is_ordered());
    assert!(thresholds(Some(200), None).is_ordered());
    assert!(thresholds(None, Some(10)).is_ordered());
    assert!(!thresholds(Some(200), Some(199)).is_ordered());
}
