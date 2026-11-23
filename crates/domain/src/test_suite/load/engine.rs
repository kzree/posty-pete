//! Generating load on the HTTP runtime and reporting each finished request
//! to a sink.

use std::{
    future::{Future, pending},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use futures::{channel::oneshot, future::join};
use tokio::{task::JoinSet, time::Instant};

use super::{LoadPlan, lock, weights::WeightedPicker};
use crate::{
    http,
    test_suite::{LoadModel, RunHandle},
};

/// How far the requests-per-second scheduler may fall behind before it
/// stops catching up, so a stall doesn't end in a burst.
const CATCH_UP: Duration = Duration::from_millis(50);

/// Below this share of the target rate the scheduler is lagging.
const LAGGING_SHARE: f64 = 0.9;

/// Where a run reports its requests and notes. Called from the runtime's
/// worker threads, so keep it quick.
pub(crate) trait LoadSink: Send + Sync + 'static {
    fn record(&self, sample: LoadSample);
    fn note(&self, note: LoadNote);
}

/// One finished request. Requests cut off by the end or a stop aren't
/// reported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LoadSample {
    /// The endpoint's index in [`LoadPlan::endpoints`].
    pub endpoint: usize,
    /// From sending until the body was read, or until the error.
    pub elapsed: Duration,
    pub outcome: SampleOutcome,
    /// Body bytes read.
    pub bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SampleOutcome {
    /// A 2xx response.
    Ok,
    NonSuccess(u16),
    Timeout,
    ConnectionError,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LoadNote {
    /// Requests per second only: the last window's rate fell short of the
    /// target. Sent for every window that does.
    CantReachTargetRate { target: u32, achieved: u32 },
    /// The rate caught up after falling short.
    TargetRateReached,
}

/// Sent once, after the last sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadEnd {
    /// Stopped from the handle rather than running its full duration.
    pub cancelled: bool,
    pub elapsed: Duration,
}

/// Runs `plan` until its duration ends or the handle is cancelled or
/// dropped; either way requests in flight are aborted.
pub(crate) fn spawn_load_run(
    plan: LoadPlan,
    sink: Arc<dyn LoadSink>,
) -> (RunHandle, oneshot::Receiver<LoadEnd>) {
    let (end_tx, end) = oneshot::channel();
    let (handle, cancel) = RunHandle::new();
    let shared = Shared::new(plan, sink, Network);
    http::runtime().spawn(run(shared, cancel, end_tx));
    (handle, end)
}

/// What a run waits on: the clock and the requests. Tests swap in a fake
/// one to drive the scheduler on virtual time.
pub(super) trait LoadIo: Send + Sync + 'static {
    fn now(&self) -> Instant;
    fn sleep_until(&self, deadline: Instant) -> impl Future<Output = ()> + Send;
    /// Sends one request to `endpoint` and reads its body.
    fn exchange(
        &self,
        plan: &LoadPlan,
        endpoint: usize,
    ) -> impl Future<Output = (SampleOutcome, u64)> + Send;
}

/// Tokio's clock and the plan's HTTP client.
struct Network;

impl LoadIo for Network {
    fn now(&self) -> Instant {
        Instant::now()
    }

    async fn sleep_until(&self, deadline: Instant) {
        tokio::time::sleep_until(deadline).await;
    }

    async fn exchange(&self, plan: &LoadPlan, endpoint: usize) -> (SampleOutcome, u64) {
        match plan.endpoints[endpoint].request(&plan.client, plan.timeout) {
            Ok(request) => match exchange(&plan.client, request).await {
                Ok(status_and_bytes) => status_and_bytes,
                Err(error) if error.is_timeout() => (SampleOutcome::Timeout, 0),
                Err(_) => (SampleOutcome::ConnectionError, 0),
            },
            Err(_) => (SampleOutcome::ConnectionError, 0),
        }
    }
}

pub(super) struct Shared<Io> {
    plan: LoadPlan,
    sink: Arc<dyn LoadSink>,
    picker: Mutex<WeightedPicker>,
    io: Io,
}

impl<Io: LoadIo> Shared<Io> {
    pub(super) fn new(plan: LoadPlan, sink: Arc<dyn LoadSink>, io: Io) -> Arc<Self> {
        Arc::new(Self {
            picker: Mutex::new(WeightedPicker::new(plan.endpoints.iter().map(|e| e.weight))),
            plan,
            sink,
            io,
        })
    }
}

pub(super) async fn run<Io: LoadIo>(
    shared: Arc<Shared<Io>>,
    mut cancel: oneshot::Receiver<()>,
    end: oneshot::Sender<LoadEnd>,
) {
    let io = &shared.io;
    let start = io.now();
    let mut tasks = JoinSet::new();
    let cancelled = {
        let generate = async {
            match shared.plan.load {
                LoadModel::VirtualUsers(users) => {
                    for _ in 0..users {
                        tasks.spawn(virtual_user(shared.clone()));
                    }
                    pending::<()>().await;
                }
                LoadModel::RequestsPerSecond(rate) => {
                    let issued = AtomicU64::new(0);
                    join(
                        schedule(&shared, &mut tasks, rate, &issued),
                        watch_rate(&shared, rate, &issued),
                    )
                    .await;
                }
            }
        };
        let duration = shared.plan.duration;
        let ends = async {
            match duration {
                Some(duration) => io.sleep_until(start + duration).await,
                None => pending().await,
            }
        };
        tokio::select! {
            biased;
            _ = &mut cancel => true,
            () = ends => false,
            () = generate => false,
        }
    };
    tasks.shutdown().await;
    let _ = end.send(LoadEnd {
        cancelled,
        elapsed: io.now() - start,
    });
}

/// Sends back to back, picking an endpoint by weight each time.
async fn virtual_user<Io: LoadIo>(shared: Arc<Shared<Io>>) {
    loop {
        send(&shared).await;
        tokio::task::coop::consume_budget().await;
    }
}

/// Starts requests at `rate` with at most the users cap in flight.
async fn schedule<Io: LoadIo>(
    shared: &Arc<Shared<Io>>,
    tasks: &mut JoinSet<()>,
    rate: u32,
    issued: &AtomicU64,
) {
    let io = &shared.io;
    let interval = Duration::from_secs(1) / rate;
    let max_in_flight = shared.plan.max_in_flight as usize;
    let mut next = io.now();
    loop {
        while tasks.try_join_next().is_some() {}
        while tasks.len() >= max_in_flight {
            tasks.join_next().await;
        }
        io.sleep_until(next).await;
        let shared = shared.clone();
        tasks.spawn(async move { send(&shared).await });
        issued.fetch_add(1, Ordering::Relaxed);
        next += interval;
        if let Some(floor) = io.now().checked_sub(CATCH_UP) {
            next = next.max(floor);
        }
    }
}

/// Notes when the requests started in a window fall short of the target.
async fn watch_rate<Io: LoadIo>(shared: &Shared<Io>, target: u32, issued: &AtomicU64) {
    let io = &shared.io;
    let window = shared.plan.rate_window;
    let (mut since, mut counted) = (io.now(), 0);
    let mut lagging = false;
    loop {
        io.sleep_until(io.now() + window).await;
        let (now, count) = (io.now(), issued.load(Ordering::Relaxed));
        let secs = (now - since).as_secs_f64();
        let started = (count - counted) as f64;
        let expected = f64::from(target) * secs;
        if started < expected * LAGGING_SHARE && expected - started >= 2.0 {
            let achieved = (started / secs).round() as u32;
            shared
                .sink
                .note(LoadNote::CantReachTargetRate { target, achieved });
            lagging = true;
        } else if lagging {
            shared.sink.note(LoadNote::TargetRateReached);
            lagging = false;
        }
        (since, counted) = (now, count);
    }
}

/// Sends one request to the next endpoint by weight and reports it.
async fn send<Io: LoadIo>(shared: &Shared<Io>) {
    let endpoint = lock(&shared.picker).pick();
    let io = &shared.io;
    let start = io.now();
    let (outcome, bytes) = io.exchange(&shared.plan, endpoint).await;
    shared.sink.record(LoadSample {
        endpoint,
        elapsed: io.now() - start,
        outcome,
        bytes,
    });
}

/// Reads the body only to count it.
async fn exchange(
    client: &reqwest::Client,
    request: reqwest::Request,
) -> reqwest::Result<(SampleOutcome, u64)> {
    let mut response = client.execute(request).await?;
    let status = response.status();
    let mut bytes = 0;
    while let Some(chunk) = response.chunk().await? {
        bytes += chunk.len() as u64;
    }
    let outcome = if status.is_success() {
        SampleOutcome::Ok
    } else {
        SampleOutcome::NonSuccess(status.as_u16())
    };
    Ok((outcome, bytes))
}
