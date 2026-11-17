use std::{mem, sync::Arc, time::Duration};

use anyhow::{Context as _, anyhow};
use chrono::{DateTime, Local, NaiveDate, Utc};
use domain::{
    history::{self, HistoryRecord, HistoryRequest, HistorySummary, OpenMode},
    store::{self, history::HistoryStore},
    test_suite::{RunProgress, TestRunListing, TestRunRecord},
};
use futures::{
    StreamExt,
    channel::{mpsc, oneshot},
};
use gpui::{App, AppContext, Context, EventEmitter, Subscription, Task};
use uuid::Uuid;

use crate::settings::AppSettings;

const PRUNE_INTERVAL: Duration = Duration::from_secs(60 * 60);

pub enum HistoryEvent {
    /// Sent once at startup. Always emitted before any `Recorded`.
    /// `load_failed` means older entries couldn't be read, though new ones
    /// are still recorded.
    Loaded {
        entries: Vec<HistorySummary>,
        load_failed: bool,
    },
    Recorded(HistorySummary),
    Opened {
        entry: HistoryRequest,
        mode: OpenMode,
    },
    Deleted(i64),
    Cleared,
    /// Entries sent before `cutoff` were removed, or the local day changed.
    Pruned {
        cutoff: DateTime<Utc>,
    },
    /// A finished run of this suite was saved.
    TestRunRecorded {
        suite_id: Uuid,
    },
    TestRunsCleared,
    /// `title` says what didn't happen, e.g. "Couldn't clear history".
    Failed {
        title: &'static str,
        error: anyhow::Error,
    },
}

/// Owns the history database: opens it off the UI thread, prunes and loads it,
/// and saves sent requests and finished test runs.
///
/// Database jobs run one at a time, in the order they were requested, and each
/// job's event is emitted before the next starts. So events always match the
/// database, e.g. a save can't land after a later Clear.
pub struct History {
    state: State,
    retention_days: u32,
    /// The local day of the last prune.
    today: NaiveDate,
    _prune_timer: Task<()>,
    _settings: Subscription,
}

type Job = Box<dyn FnOnce(&HistoryStore) -> Option<HistoryEvent> + Send>;

enum State {
    /// Saves requested before the database is open run once it is.
    Opening {
        queued: Vec<Job>,
    },
    Ready(mpsc::UnboundedSender<Job>),
    Unavailable,
}

impl EventEmitter<HistoryEvent> for History {}

impl History {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let retention_days = retention_days(cx);
        cx.spawn(async move |this, cx| {
            let opened = cx
                .background_spawn(async move { open_and_load(retention_days) })
                .await;
            this.update(cx, |this, cx| this.finish_opening(opened, cx))
                .ok();
        })
        .detach();

        let _prune_timer = cx.spawn(async move |this, cx| {
            loop {
                let delay = history::next_prune_in(&Local::now(), PRUNE_INTERVAL);
                cx.background_executor().timer(delay).await;
                if this.update(cx, |this, cx| this.prune(cx)).is_err() {
                    break;
                }
            }
        });

        Self {
            state: State::Opening { queued: Vec::new() },
            retention_days,
            today: Local::now().date_naive(),
            _prune_timer,
            _settings: cx.observe_global::<AppSettings>(Self::settings_changed),
        }
    }

    fn settings_changed(&mut self, cx: &mut Context<Self>) {
        let days = retention_days(cx);
        if days == self.retention_days {
            return;
        }
        self.retention_days = days;
        self.prune(cx);
    }

    /// Removes entries older than the retention setting allows. Emits
    /// `Pruned` if any were removed or the local day changed.
    fn prune(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.state, State::Ready(_)) {
            return;
        }
        let now = Local::now();
        let rolled_over = history::day_rolled_over(self.today, &now);
        self.today = now.date_naive();
        let cutoff = history::retention_cutoff(&now, retention_days(cx));
        self.enqueue(Box::new(move |store| {
            if let Err(e) = store.prune_test_runs(cutoff) {
                tracing::warn!("failed to prune test runs: {e:#}");
            }
            let removed = store.prune(cutoff).unwrap_or_else(|e| {
                tracing::warn!("failed to prune history: {e:#}");
                0
            });
            (removed > 0 || rolled_over).then_some(HistoryEvent::Pruned { cutoff })
        }));
    }

    pub fn open(&mut self, id: i64, mode: OpenMode, cx: &mut Context<Self>) {
        self.run(
            cx,
            move |store| store.get(id),
            move |result| match result {
                Ok(Some(entry)) => HistoryEvent::Opened { entry, mode },
                Ok(None) => HistoryEvent::Deleted(id),
                Err(error) => HistoryEvent::Failed {
                    title: "Couldn't open request",
                    error,
                },
            },
        );
    }

    /// Loads an entry's full request; `None` if it's no longer in history.
    pub fn request(&self, id: i64, cx: &App) -> Task<anyhow::Result<Option<HistoryRequest>>> {
        let (sender, receiver) = oneshot::channel();
        let queued = self.enqueue(Box::new(move |store| {
            sender.send(store.get(id)).ok();
            None
        }));
        if !queued {
            return Task::ready(Err(unavailable()));
        }
        cx.background_spawn(async move { receiver.await.unwrap_or_else(|_| Err(unavailable())) })
    }

    pub fn delete(&mut self, id: i64, cx: &mut Context<Self>) {
        self.run(
            cx,
            move |store| store.delete(id),
            move |result| match result {
                // Already gone counts as deleted, so the panel drops the row.
                Ok(_) => HistoryEvent::Deleted(id),
                Err(error) => HistoryEvent::Failed {
                    title: "Couldn't delete request",
                    error,
                },
            },
        );
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.run(
            cx,
            |store| store.clear(),
            |result| match result {
                Ok(_) => HistoryEvent::Cleared,
                Err(error) => HistoryEvent::Failed {
                    title: "Couldn't clear history",
                    error,
                },
            },
        );
    }

    /// Records sent while the database opens are saved once it's ready.
    pub fn record(&mut self, record: HistoryRecord) {
        self.save(
            move |store| store.insert(&record),
            |result| match result {
                Ok(summary) => HistoryEvent::Recorded(summary),
                Err(error) => HistoryEvent::Failed {
                    title: "Couldn't save request to history",
                    error,
                },
            },
        );
    }

    /// Saves a finished API run; the record is built off the UI thread.
    /// Does nothing for a run that's still going.
    pub fn record_api_run(
        &mut self,
        suite_id: Uuid,
        started_at: DateTime<Utc>,
        progress: Arc<RunProgress>,
    ) {
        let finished_at = Utc::now();
        let job: Job = Box::new(move |store| {
            let record = TestRunRecord::api(suite_id, started_at, finished_at, &progress)?;
            Some(match store.insert_test_run(&record) {
                Ok(listing) => HistoryEvent::TestRunRecorded {
                    suite_id: listing.suite_id,
                },
                Err(error) => HistoryEvent::Failed {
                    title: "Couldn't save the test run",
                    error,
                },
            })
        });
        self.queue_save(job);
    }

    /// The suite's saved runs, newest first. Waits for the database to open.
    pub fn test_runs(
        &mut self,
        suite_id: Uuid,
        cx: &App,
    ) -> Task<anyhow::Result<Vec<TestRunListing>>> {
        self.query(move |store| store.test_runs(suite_id), cx)
    }

    /// A saved run; `None` if it's no longer in history.
    pub fn test_run(&mut self, id: i64, cx: &App) -> Task<anyhow::Result<Option<TestRunRecord>>> {
        self.query(move |store| store.test_run(id), cx)
    }

    /// Runs `work` on the worker once the database is open and hands back
    /// its result.
    fn query<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(&HistoryStore) -> anyhow::Result<T> + Send + 'static,
        cx: &App,
    ) -> Task<anyhow::Result<T>> {
        let (sender, receiver) = oneshot::channel();
        self.queue_save(Box::new(move |store| {
            sender.send(work(store)).ok();
            None
        }));
        cx.background_spawn(async move { receiver.await.unwrap_or_else(|_| Err(unavailable())) })
    }

    /// Deletes the runs of deleted suites. Rows left behind when the
    /// database is unavailable are pruned with history.
    pub fn delete_test_runs(&mut self, suite_ids: Vec<Uuid>) {
        self.save(
            move |store| store.delete_test_runs(&suite_ids),
            |result| match result {
                Ok(_) => None,
                Err(error) => Some(HistoryEvent::Failed {
                    title: "Couldn't delete the suite's test runs",
                    error,
                }),
            },
        );
    }

    pub fn clear_test_runs(&mut self, cx: &mut Context<Self>) {
        self.run(
            cx,
            |store| store.clear_test_runs(),
            |result| match result {
                Ok(_) => HistoryEvent::TestRunsCleared,
                Err(error) => HistoryEvent::Failed {
                    title: "Couldn't clear test runs",
                    error,
                },
            },
        );
    }

    /// Like [`Self::run`], but waits for the database to open and does
    /// nothing if it couldn't be.
    fn save<T: 'static, E: Into<Option<HistoryEvent>>>(
        &mut self,
        work: impl FnOnce(&HistoryStore) -> anyhow::Result<T> + Send + 'static,
        to_event: impl FnOnce(anyhow::Result<T>) -> E + Send + 'static,
    ) {
        self.queue_save(Box::new(move |store| to_event(work(store)).into()));
    }

    fn queue_save(&mut self, job: Job) {
        match &mut self.state {
            State::Opening { queued } => queued.push(job),
            // Already reported once when opening failed.
            State::Unavailable => {}
            State::Ready(_) => {
                self.enqueue(job);
            }
        }
    }

    /// Queues `work` and emits the event `to_event` makes from its result.
    fn run<T: 'static>(
        &self,
        cx: &mut Context<Self>,
        work: impl FnOnce(&HistoryStore) -> anyhow::Result<T> + Send + 'static,
        to_event: impl FnOnce(anyhow::Result<T>) -> HistoryEvent + Send + 'static,
    ) {
        if matches!(self.state, State::Ready(_)) {
            self.enqueue(Box::new(move |store| Some(to_event(work(store)))));
        } else {
            cx.emit(to_event(Err(unavailable())));
        }
    }

    /// Returns `false` if the database isn't open.
    fn enqueue(&self, job: Job) -> bool {
        let State::Ready(jobs) = &self.state else {
            return false;
        };
        jobs.unbounded_send(job).is_ok()
    }

    fn start_worker(store: HistoryStore, cx: &mut Context<Self>) -> mpsc::UnboundedSender<Job> {
        let (sender, mut jobs) = mpsc::unbounded::<Job>();
        cx.spawn(async move |this, cx| {
            let mut store = store;
            while let Some(job) = jobs.next().await {
                let (returned, event) = cx
                    .background_spawn(async move {
                        let event = job(&store);
                        (store, event)
                    })
                    .await;
                store = returned;
                if let Some(event) = event
                    && this.update(cx, |_, cx| cx.emit(event)).is_err()
                {
                    break;
                }
            }
        })
        .detach();
        sender
    }

    fn finish_opening(
        &mut self,
        opened: anyhow::Result<(HistoryStore, anyhow::Result<Vec<HistorySummary>>)>,
        cx: &mut Context<Self>,
    ) {
        let queued = match &mut self.state {
            State::Opening { queued } => mem::take(queued),
            State::Ready(_) | State::Unavailable => Vec::new(),
        };

        match opened {
            Ok((store, loaded)) => {
                self.state = State::Ready(Self::start_worker(store, cx));
                let load_failed = loaded.is_err();
                let entries = loaded.unwrap_or_else(|e| {
                    tracing::error!("failed to load history: {e:#}");
                    Vec::new()
                });
                cx.emit(HistoryEvent::Loaded {
                    entries,
                    load_failed,
                });
                for job in queued {
                    self.enqueue(job);
                }
            }
            Err(error) => {
                self.state = State::Unavailable;
                cx.emit(HistoryEvent::Failed {
                    title: "History is unavailable",
                    error,
                });
            }
        }
    }
}

/// Fails only if the database can't be opened; a failed load still returns the store.
fn open_and_load(
    retention_days: u32,
) -> anyhow::Result<(HistoryStore, anyhow::Result<Vec<HistorySummary>>)> {
    let path = store::data_dir()?.join("history.db");
    let store =
        HistoryStore::open(&path).with_context(|| format!("failed to open {}", path.display()))?;

    let entries = store.prune_and_load(history::retention_cutoff(&Local::now(), retention_days));
    Ok((store, entries))
}

fn retention_days(cx: &App) -> u32 {
    AppSettings::get(cx).history.retention_days()
}

fn unavailable() -> anyhow::Error {
    anyhow!("history is unavailable")
}
