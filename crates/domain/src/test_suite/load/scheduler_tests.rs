use std::time::Duration;

use super::{
    virtual_time::{VirtualRun, fake_plan, taking},
    *,
};
use crate::test_suite::{LoadModel, test_support::load_limits};

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

fn count(samples: &[LoadSample], endpoint: usize) -> usize {
    samples.iter().filter(|s| s.endpoint == endpoint).count()
}

fn start_times(run: &VirtualRun) -> Vec<u64> {
    run.started()
        .iter()
        .map(|(at, _)| at.as_millis() as u64)
        .collect()
}

/// `plan` with requests per second checked every 200 ms.
fn windowed(mut plan: LoadPlan) -> LoadPlan {
    plan.rate_window = ms(200);
    plan
}

#[test]
fn virtual_users_send_back_to_back_until_the_duration_ends() {
    let mut plan = fake_plan(&[1], LoadModel::VirtualUsers(3), load_limits(10, 100));
    plan.duration = Some(ms(300));
    let mut run = VirtualRun::start(plan, taking(ms(7)));

    let end = run.finish();

    assert_eq!(
        end,
        LoadEnd {
            cancelled: false,
            elapsed: ms(300)
        }
    );
    // 42 rounds of 7 ms each; the 43rd is cut off by the end.
    let samples = run.samples();
    assert_eq!(samples.len(), 3 * 42);
    assert!(samples.iter().all(|s| s.elapsed == ms(7)));
    assert!(samples.iter().all(|s| s.outcome == SampleOutcome::Ok));
    assert_eq!(run.started().len(), 3 * 43);
    assert_eq!(run.max_in_flight(), 3);
    assert_eq!(run.in_flight(), 0);
    assert!(run.notes().is_empty(), "{:?}", run.notes());
}

#[test]
fn endpoints_get_requests_by_weight() {
    let mut plan = fake_plan(&[3, 1], LoadModel::VirtualUsers(2), load_limits(10, 100));
    plan.duration = Some(ms(300));
    let mut run = VirtualRun::start(plan, taking(ms(7)));

    run.finish();

    let samples = run.samples();
    assert_eq!((count(&samples, 0), count(&samples, 1)), (63, 21));
}

#[test]
fn requests_per_second_starts_requests_at_the_target_rate() {
    let mut plan = windowed(fake_plan(
        &[1, 1],
        LoadModel::RequestsPerSecond(50),
        load_limits(10, 100),
    ));
    plan.duration = Some(ms(600));
    let mut run = VirtualRun::start(plan, taking(ms(1)));

    assert!(!run.finish().cancelled);

    let every_20_ms: Vec<u64> = (0..30).map(|i| i * 20).collect();
    assert_eq!(start_times(&run), every_20_ms);
    let samples = run.samples();
    assert_eq!((count(&samples, 0), count(&samples, 1)), (15, 15));
    assert!(run.notes().is_empty(), "{:?}", run.notes());
}

#[test]
fn after_a_stall_the_rate_catches_up_by_at_most_50_ms() {
    let mut plan = fake_plan(&[1], LoadModel::RequestsPerSecond(100), load_limits(1, 100));
    plan.duration = Some(ms(260));
    let mut run = VirtualRun::start(plan, |_, sent| {
        let latency = if sent == 0 { ms(200) } else { ms(1) };
        (latency, SampleOutcome::Ok)
    });

    run.finish();

    // Behind by 190 ms at 200, it bursts through 50 ms of requests, then
    // keeps to every 10 ms.
    assert_eq!(
        start_times(&run),
        [
            0, 200, 201, 202, 203, 204, 205, 206, 210, 220, 230, 240, 250
        ]
    );
}

#[test]
fn a_rate_held_back_by_the_users_cap_is_noted_with_the_achieved_rate() {
    let mut plan = windowed(fake_plan(
        &[1],
        LoadModel::RequestsPerSecond(100),
        load_limits(2, 1000),
    ));
    plan.duration = Some(ms(690));
    let mut run = VirtualRun::start(plan, taking(ms(70)));

    run.finish();

    assert_eq!(run.max_in_flight(), 2);
    assert_eq!(
        start_times(&run),
        [
            0, 10, 70, 80, 140, 150, 210, 220, 280, 290, 350, 360, 420, 430, 490, 500, 560, 570,
            630, 640
        ]
    );
    assert_eq!(run.samples().len(), 18);
    let lagging = LoadNote::CantReachTargetRate {
        target: 100,
        achieved: 30,
    };
    assert_eq!(run.notes(), [lagging; 3]);
}

#[test]
fn a_rate_that_catches_up_is_noted_as_reached() {
    let mut plan = windowed(fake_plan(
        &[1],
        LoadModel::RequestsPerSecond(50),
        load_limits(1, 100),
    ));
    plan.duration = Some(ms(500));
    let mut run = VirtualRun::start(plan, |_, sent| {
        let latency = if sent == 0 { ms(300) } else { ms(1) };
        (latency, SampleOutcome::Ok)
    });

    run.finish();

    assert_eq!(
        run.notes(),
        [
            LoadNote::CantReachTargetRate {
                target: 50,
                achieved: 5
            },
            LoadNote::TargetRateReached
        ]
    );
}

#[test]
fn stopping_from_the_handle_ends_at_once_and_aborts_requests_in_flight() {
    let loads = [LoadModel::VirtualUsers(2), LoadModel::RequestsPerSecond(20)];
    for load in loads {
        for drop_it in [false, true] {
            let plan = fake_plan(&[1], load, load_limits(2, 100));
            let mut run = VirtualRun::start(plan, taking(Duration::from_secs(5)));
            run.run_until(ms(150));
            assert_eq!(run.in_flight(), 2, "{load:?}");

            let handle = run.take_handle();
            if drop_it {
                drop(handle);
            } else {
                handle.cancel();
            }
            let end = run.finish();

            assert_eq!(
                end,
                LoadEnd {
                    cancelled: true,
                    elapsed: ms(150)
                }
            );
            assert_eq!(run.now(), ms(150));
            assert_eq!(run.in_flight(), 0);
            assert!(run.samples().is_empty(), "{:?}", run.samples());
        }
    }
}
