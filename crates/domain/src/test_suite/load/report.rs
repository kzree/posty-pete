//! Running a load test with its stats sent as snapshots.

use std::{sync::Arc, time::Duration};

use futures::channel::{mpsc, oneshot};
use tokio::time::{Instant, MissedTickBehavior};

use super::{LoadCollector, LoadEnd, LoadPlan, LoadSnapshot, spawn_load_run};
use crate::{http, test_suite::RunHandle};

const SNAPSHOT_INTERVAL: Duration = Duration::from_millis(500);

/// A snapshot every 500 ms while the run lasts, then a last one with
/// [`LoadSnapshot::end`] set, after the last sample; then it closes.
pub type LoadSnapshots = mpsc::UnboundedReceiver<Arc<LoadSnapshot>>;

/// Runs `plan` like [`spawn_load_run`], collecting its stats.
pub fn spawn_load_test(plan: LoadPlan) -> (RunHandle, LoadSnapshots) {
    spawn_load_test_every(plan, SNAPSHOT_INTERVAL)
}

pub(super) fn spawn_load_test_every(plan: LoadPlan, every: Duration) -> (RunHandle, LoadSnapshots) {
    let collector = Arc::new(LoadCollector::new(&plan));
    let (handle, end) = spawn_load_run(plan, collector.clone());
    (handle, report(collector, end, every))
}

/// Snapshots `collector` every `every` on the HTTP runtime until `end`.
pub(super) fn report(
    collector: Arc<LoadCollector>,
    mut end: oneshot::Receiver<LoadEnd>,
    every: Duration,
) -> LoadSnapshots {
    let (snapshots, receiver) = mpsc::unbounded();
    http::runtime().spawn(async move {
        let mut ticks = tokio::time::interval_at(Instant::now() + every, every);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                biased;
                end = &mut end => {
                    let end = end.unwrap_or_else(|_| LoadEnd {
                        cancelled: true,
                        elapsed: collector.elapsed(),
                    });
                    let last = collector.snapshot_at(end.elapsed, Some(end));
                    let _ = snapshots.unbounded_send(Arc::new(last));
                    return;
                }
                _ = ticks.tick() => {
                    if snapshots.unbounded_send(Arc::new(collector.snapshot())).is_err() {
                        return;
                    }
                }
            }
        }
    });
    receiver
}
