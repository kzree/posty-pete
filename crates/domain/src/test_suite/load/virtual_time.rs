//! Driving the engine on virtual time with fake requests, on a
//! single-threaded runtime the test steps by hand.

use std::{
    collections::BTreeMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
    time::Duration,
};

use futures::channel::oneshot;
use tokio::{runtime::Runtime, time::Instant};

use super::{
    LoadEnd, LoadLimits, LoadNote, LoadPlan, LoadSample, LoadSink, SampleOutcome,
    engine::{LoadIo, Shared, run},
    tests::{collection, load_test, plan},
};
use crate::test_suite::{LoadModel, RunHandle};

/// Keeps every sample and note it gets.
#[derive(Default)]
pub(super) struct RecordingSink {
    samples: Mutex<Vec<LoadSample>>,
    notes: Mutex<Vec<LoadNote>>,
}

impl RecordingSink {
    pub(super) fn samples(&self) -> Vec<LoadSample> {
        self.samples.lock().unwrap().clone()
    }

    pub(super) fn notes(&self) -> Vec<LoadNote> {
        self.notes.lock().unwrap().clone()
    }
}

impl LoadSink for RecordingSink {
    fn record(&self, sample: LoadSample) {
        self.samples.lock().unwrap().push(sample);
    }

    fn note(&self, note: LoadNote) {
        self.notes.lock().unwrap().push(note);
    }
}

/// How a fake request goes, by endpoint and the number of requests sent
/// before it.
type Replies = dyn Fn(usize, usize) -> (Duration, SampleOutcome) + Send + Sync;

/// A clock that only moves when the test moves it, and requests that take
/// a set time on it.
#[derive(Clone)]
pub(super) struct FakeIo(Arc<Inner>);

struct Inner {
    base: Instant,
    replies: Box<Replies>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    now: Duration,
    sleepers: BTreeMap<(Duration, u64), Waker>,
    next_sleeper: u64,
    /// Bumped on every clock poll and request, to tell when tasks are idle.
    progress: u64,
    started: Vec<(Duration, usize)>,
    in_flight: usize,
    max_in_flight: usize,
}

impl FakeIo {
    fn new(
        replies: impl Fn(usize, usize) -> (Duration, SampleOutcome) + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(Inner {
            base: Instant::now(),
            replies: Box::new(replies),
            state: Mutex::default(),
        }))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.state.lock().unwrap()
    }
}

impl LoadIo for FakeIo {
    fn now(&self) -> Instant {
        self.0.base + self.state().now
    }

    fn sleep_until(&self, deadline: Instant) -> impl Future<Output = ()> + Send {
        Sleep {
            io: self,
            deadline: deadline.saturating_duration_since(self.0.base),
            key: None,
        }
    }

    async fn exchange(&self, _: &LoadPlan, endpoint: usize) -> (SampleOutcome, u64) {
        let (latency, outcome) = {
            let mut state = self.state();
            state.progress += 1;
            let sent = state.started.len();
            let now = state.now;
            state.started.push((now, endpoint));
            state.in_flight += 1;
            state.max_in_flight = state.max_in_flight.max(state.in_flight);
            (self.0.replies)(endpoint, sent)
        };
        let _in_flight = InFlight(self);
        self.sleep_until(self.now() + latency).await;
        (outcome, 0)
    }
}

struct InFlight<'a>(&'a FakeIo);

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.0.state().in_flight -= 1;
    }
}

struct Sleep<'a> {
    io: &'a FakeIo,
    deadline: Duration,
    key: Option<(Duration, u64)>,
}

impl Future for Sleep<'_> {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let mut state = self.io.state();
        state.progress += 1;
        if state.now >= self.deadline {
            drop(state);
            self.key = None;
            return Poll::Ready(());
        }
        let key = match self.key {
            Some(key) => key,
            None => {
                state.next_sleeper += 1;
                (self.deadline, state.next_sleeper)
            }
        };
        state.sleepers.insert(key, cx.waker().clone());
        drop(state);
        self.key = Some(key);
        Poll::Pending
    }
}

impl Drop for Sleep<'_> {
    fn drop(&mut self) {
        if let Some(key) = self.key {
            self.io.state().sleepers.remove(&key);
        }
    }
}

/// A run on virtual time, starting at zero.
pub(super) struct VirtualRun {
    runtime: Runtime,
    io: FakeIo,
    sink: Arc<RecordingSink>,
    handle: Option<RunHandle>,
    end: oneshot::Receiver<LoadEnd>,
    ended: Option<LoadEnd>,
}

impl VirtualRun {
    /// Starts `plan` with each request going as `replies` says.
    pub(super) fn start(
        plan: LoadPlan,
        replies: impl Fn(usize, usize) -> (Duration, SampleOutcome) + Send + Sync + 'static,
    ) -> Self {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let io = FakeIo::new(replies);
        let sink = Arc::new(RecordingSink::default());
        let (handle, cancel) = RunHandle::new();
        let (end_tx, end) = oneshot::channel();
        let shared = Shared::new(plan, sink.clone(), io.clone());
        runtime.spawn(run(shared, cancel, end_tx));
        Self {
            runtime,
            io,
            sink,
            handle: Some(handle),
            end,
            ended: None,
        }
    }

    pub(super) fn now(&self) -> Duration {
        self.io.state().now
    }

    /// Runs every task that can until all wait on the clock or each other.
    fn settle(&mut self) {
        let io = self.io.clone();
        self.runtime.block_on(async move {
            let mut quiet = 0;
            let mut yields = 0;
            while quiet < 3 {
                yields += 1;
                assert!(yields < 100_000, "tasks never go quiet");
                let before = io.state().progress;
                tokio::task::yield_now().await;
                quiet = if io.state().progress == before {
                    quiet + 1
                } else {
                    0
                };
            }
        });
        if self.ended.is_none() {
            self.ended = self.end.try_recv().ok().flatten();
        }
    }

    /// Moves the clock to the next sleeper's deadline, but not past
    /// `limit`, and wakes everyone due. False if nobody's due by `limit`.
    fn step(&mut self, limit: Duration) -> bool {
        let woken: Vec<Waker> = {
            let mut state = self.io.state();
            let Some(&(deadline, _)) = state.sleepers.keys().next() else {
                return false;
            };
            if deadline > limit {
                return false;
            }
            state.now = deadline;
            let later = state.sleepers.split_off(&(deadline, u64::MAX));
            std::mem::replace(&mut state.sleepers, later)
                .into_values()
                .collect()
        };
        woken.into_iter().for_each(Waker::wake);
        true
    }

    /// Runs until the clock reads `at`, or the run ends.
    pub(super) fn run_until(&mut self, at: Duration) {
        self.settle();
        while self.ended.is_none() && self.step(at) {
            self.settle();
        }
        let mut state = self.io.state();
        state.now = state.now.max(at);
    }

    /// Runs until the run ends.
    pub(super) fn finish(&mut self) -> LoadEnd {
        self.settle();
        while self.ended.is_none() {
            assert!(self.step(Duration::MAX), "the run waits on nothing");
            self.settle();
        }
        self.ended.unwrap()
    }

    pub(super) fn take_handle(&mut self) -> RunHandle {
        self.handle.take().unwrap()
    }

    pub(super) fn samples(&self) -> Vec<LoadSample> {
        self.sink.samples()
    }

    pub(super) fn notes(&self) -> Vec<LoadNote> {
        self.sink.notes()
    }

    /// When each request started, and to which endpoint.
    pub(super) fn started(&self) -> Vec<(Duration, usize)> {
        self.io.state().started.clone()
    }

    pub(super) fn in_flight(&self) -> usize {
        self.io.state().in_flight
    }

    pub(super) fn max_in_flight(&self) -> usize {
        self.io.state().max_in_flight
    }
}

/// Every request taking `latency` and succeeding.
pub(super) fn taking(
    latency: Duration,
) -> impl Fn(usize, usize) -> (Duration, SampleOutcome) + Send + Sync + 'static {
    move |_, _| (latency, SampleOutcome::Ok)
}

/// A plan of endpoints with `weights` under `load` that never runs out
/// of time on its own, its requests never sent anywhere.
pub(super) fn fake_plan(weights: &[u32], load: LoadModel, limits: LoadLimits) -> LoadPlan {
    let addr = "127.0.0.1:9".parse().unwrap();
    let paths: Vec<String> = (0..weights.len()).map(|i| format!("/{i}")).collect();
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    let (context, refs) = collection(addr, &paths);
    plan(&load_test(&refs, weights, load), &context, limits)
}
