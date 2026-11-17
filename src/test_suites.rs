use std::{path::PathBuf, sync::Arc};

use anyhow::anyhow;
use gpui::{AppContext, Context, EventEmitter};
use uuid::Uuid;

use domain::{
    collection::Collection,
    store::{
        self,
        jobs::{self, SaveQueue},
        test_suite::TestSuiteStore,
    },
    test_suite::{self, Step, SuiteType, TestSuite},
};

use crate::{collections::LoadState, save_queue};

pub enum TestSuitesEvent {
    Changed,
    /// Sent with `Changed` when suites are deleted.
    Deleted(Vec<Uuid>),
    /// Sent once, after the initial load finished or failed.
    Loaded,
    /// `title` says what didn't happen, e.g. "Couldn't save test suite".
    Failed {
        title: &'static str,
        error: anyhow::Error,
    },
}

/// Owns the test suites: loads them off the UI thread and saves every change
/// in the background, one store job at a time, keeping only the newest
/// pending save or delete of each suite.
pub struct TestSuites {
    /// Sorted by name, case-insensitively.
    suites: Vec<Arc<TestSuite>>,
    load_state: LoadState,
    /// Collections deleted while loading, whose suites are deleted once loaded.
    deleted_collections: Vec<Uuid>,
    jobs: SaveQueue<TestSuiteStore>,
}

impl EventEmitter<TestSuitesEvent> for TestSuites {}

impl TestSuites {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self::in_dir(|| Ok(store::data_dir()?.join("test_suites")), cx)
    }

    fn in_dir(
        dir: impl FnOnce() -> anyhow::Result<PathBuf> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        let (jobs, queued) = jobs::save_queue();
        cx.spawn(async move |this, cx| {
            let opened = cx.background_spawn(async { open_and_load(dir()?) }).await;
            let Ok(store) = this.update(cx, |this, cx| this.finish_loading(opened, cx)) else {
                return;
            };
            save_queue::run(this, cx, store, queued, |failure, cx| {
                cx.emit(TestSuitesEvent::Failed {
                    title: failure.title,
                    error: failure.error,
                })
            })
            .await;
        })
        .detach();

        Self {
            suites: Vec::new(),
            load_state: LoadState::Loading,
            deleted_collections: Vec::new(),
            jobs,
        }
    }

    pub fn load_state(&self) -> LoadState {
        self.load_state
    }

    pub fn get(&self, id: Uuid) -> Option<&TestSuite> {
        test_suite::find(&self.suites, id)
    }

    pub fn shared(&self, id: Uuid) -> Option<Arc<TestSuite>> {
        self.suites.iter().find(|suite| suite.id == id).cloned()
    }

    /// Resolves once every save requested so far has finished or failed, with
    /// the suites whose last save or delete failed.
    pub fn flushed(&self) -> impl Future<Output = Vec<Uuid>> + use<> {
        let flushed = self.jobs.flush();
        async move { flushed.await.unwrap_or_default() }
    }

    /// Saves each of `ids` again, or deletes it again if it's gone.
    pub fn retry(&self, ids: &[Uuid], cx: &mut Context<Self>) {
        for &id in ids {
            if self.get(id).is_some() {
                self.enqueue_save(id, cx);
            } else {
                self.enqueue_delete(id, cx);
            }
        }
    }

    /// Deletes the collection's suites, for when the collection is deleted.
    pub fn delete_for_collection(&mut self, collection_id: Uuid, cx: &mut Context<Self>) {
        if self.load_state == LoadState::Loading {
            self.deleted_collections.push(collection_id);
        }
        let deleted = test_suite::delete_for_collection(&mut self.suites, collection_id);
        self.deleted(&deleted, cx);
    }

    /// Makes the suites whose collection isn't in `collections` standalone,
    /// without saving them, so a collection that failed to load can still
    /// claim its suites on the next launch.
    pub fn detach_orphans(&mut self, collections: &[Arc<Collection>], cx: &mut Context<Self>) {
        let detached = test_suite::detach_orphans(&mut self.suites, collections);
        if detached.is_empty() {
            return;
        }
        for id in &detached {
            tracing::warn!(
                "test suite {id} belongs to a missing collection; showing it standalone"
            );
        }
        cx.emit(TestSuitesEvent::Changed);
        cx.notify();
    }

    pub fn all(&self) -> &[Arc<TestSuite>] {
        &self.suites
    }

    pub fn create(
        &mut self,
        suite_type: SuiteType,
        collection_id: Option<Uuid>,
        cx: &mut Context<Self>,
    ) -> Uuid {
        let id = test_suite::create(&mut self.suites, suite_type, collection_id);
        self.sort();
        self.changed(id, cx);
        id
    }

    pub fn rename(&mut self, id: Uuid, name: impl Into<String>, cx: &mut Context<Self>) {
        if test_suite::rename(&mut self.suites, id, name) {
            self.sort();
            self.changed(id, cx);
        }
    }

    pub fn duplicate(&mut self, id: Uuid, cx: &mut Context<Self>) -> Option<Uuid> {
        let copy = test_suite::duplicate(&mut self.suites, id)?;
        self.sort();
        self.changed(copy, cx);
        Some(copy)
    }

    /// Appends steps to an API suite; see [`test_suite::add_steps`].
    pub fn add_steps(&mut self, id: Uuid, steps: Vec<Step>, cx: &mut Context<Self>) {
        if test_suite::add_steps(&mut self.suites, id, steps) {
            self.changed(id, cx);
        }
    }

    /// Stores an edited copy of a suite in place of the one with its id.
    /// Does nothing if that suite is gone or unchanged.
    pub fn replace(&mut self, suite: Arc<TestSuite>, cx: &mut Context<Self>) {
        let Some(stored) = self.suites.iter_mut().find(|s| s.id == suite.id) else {
            return;
        };
        if **stored == *suite {
            return;
        }
        let renamed = stored.name != suite.name;
        let id = suite.id;
        *stored = suite;
        if renamed {
            self.sort();
        }
        self.changed(id, cx);
    }

    pub fn delete(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if test_suite::delete(&mut self.suites, id) {
            self.deleted(&[id], cx);
        }
    }
}

impl TestSuites {
    fn changed(&mut self, id: Uuid, cx: &mut Context<Self>) {
        cx.emit(TestSuitesEvent::Changed);
        cx.notify();
        self.enqueue_save(id, cx);
    }

    fn deleted(&mut self, ids: &[Uuid], cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        cx.emit(TestSuitesEvent::Changed);
        cx.emit(TestSuitesEvent::Deleted(ids.to_vec()));
        cx.notify();
        for &id in ids {
            self.enqueue_delete(id, cx);
        }
    }

    fn enqueue_save(&self, id: Uuid, cx: &mut Context<Self>) {
        let Some(suite) = self.suites.iter().find(|suite| suite.id == id).cloned() else {
            return;
        };
        self.enqueue(id, "Couldn't save test suite", cx, move |store| {
            store.save(&suite)
        });
    }

    fn enqueue_delete(&self, id: Uuid, cx: &mut Context<Self>) {
        self.enqueue(id, "Couldn't delete test suite", cx, move |store| {
            store.delete(id)
        });
    }

    fn enqueue(
        &self,
        id: Uuid,
        title: &'static str,
        cx: &mut Context<Self>,
        work: impl FnOnce(&TestSuiteStore) -> anyhow::Result<()> + Send + 'static,
    ) {
        if !self.jobs.write(id, title, work) {
            cx.emit(TestSuitesEvent::Failed {
                title,
                error: anyhow!("test suites are unavailable"),
            });
        }
    }

    fn sort(&mut self) {
        self.suites
            .sort_by_cached_key(|suite| suite.name.to_lowercase());
    }

    /// Returns the store if it opened. Suites created while loading are kept,
    /// and those of collections deleted while loading are deleted.
    fn finish_loading(
        &mut self,
        opened: anyhow::Result<(TestSuiteStore, anyhow::Result<Vec<TestSuite>>)>,
        cx: &mut Context<Self>,
    ) -> Option<TestSuiteStore> {
        let (store, loaded) = match opened {
            Ok(opened) => opened,
            Err(error) => {
                self.load_state = LoadState::Failed;
                cx.emit(TestSuitesEvent::Failed {
                    title: "Test suites are unavailable",
                    error,
                });
                cx.emit(TestSuitesEvent::Loaded);
                return None;
            }
        };
        match loaded {
            Ok(loaded) => {
                self.load_state = LoadState::Loaded;
                self.suites.extend(loaded.into_iter().map(Arc::new));
                self.sort();
                cx.emit(TestSuitesEvent::Changed);
                cx.notify();
            }
            Err(error) => {
                self.load_state = LoadState::Failed;
                cx.emit(TestSuitesEvent::Failed {
                    title: "Couldn't load test suites",
                    error,
                });
            }
        }
        for collection_id in std::mem::take(&mut self.deleted_collections) {
            let deleted = test_suite::delete_for_collection(&mut self.suites, collection_id);
            self.deleted(&deleted, cx);
        }
        cx.emit(TestSuitesEvent::Loaded);
        Some(store)
    }
}

fn open_and_load(dir: PathBuf) -> anyhow::Result<(TestSuiteStore, anyhow::Result<Vec<TestSuite>>)> {
    let store = TestSuiteStore::new(dir)?;
    let loaded = store.load_all();
    Ok((store, loaded))
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use domain::store::test_support::{TempDir, file_names};
    use gpui::{Entity, TestAppContext};

    use super::*;

    fn open(dir: &Path, cx: &mut TestAppContext) -> Entity<TestSuites> {
        let dir = dir.to_path_buf();
        cx.new(|cx| TestSuites::in_dir(move || Ok(dir), cx))
    }

    fn store(dir: &Path) -> TestSuiteStore {
        TestSuiteStore::new(dir.to_path_buf()).unwrap()
    }

    fn suite(name: &str, collection_id: Option<Uuid>) -> TestSuite {
        TestSuite::new(
            name,
            collection_id,
            test_suite::SuiteKind::new(SuiteType::Api),
        )
    }

    fn names(suites: &Entity<TestSuites>, cx: &mut TestAppContext) -> Vec<String> {
        suites.read_with(cx, |suites, _| {
            suites.all().iter().map(|s| s.name.clone()).collect()
        })
    }

    fn json_file(id: Uuid) -> String {
        format!("{id}.json")
    }

    #[gpui::test]
    fn loads_sorted_and_skips_a_corrupt_file(cx: &mut TestAppContext) {
        let dir = TempDir::new();
        let (smoke, auth) = (suite("smoke", None), suite("Auth", Some(Uuid::new_v4())));
        store(dir.path()).save(&smoke).unwrap();
        store(dir.path()).save(&auth).unwrap();
        fs::write(dir.path().join(json_file(Uuid::new_v4())), "{ not json").unwrap();

        let suites = open(dir.path(), cx);
        assert_eq!(
            suites.read_with(cx, |s, _| s.load_state()),
            LoadState::Loading
        );
        cx.run_until_parked();

        suites.read_with(cx, |suites, _| {
            assert_eq!(suites.load_state(), LoadState::Loaded);
            assert_eq!(suites.all(), [Arc::new(auth), Arc::new(smoke)]);
        });
    }

    #[gpui::test]
    fn an_unopenable_folder_fails_the_load(cx: &mut TestAppContext) {
        let dir = TempDir::new();
        fs::write(dir.path(), "a file, not a folder").unwrap();
        let suites = open(dir.path(), cx);
        cx.run_until_parked();
        fs::remove_file(dir.path()).unwrap();

        assert_eq!(
            suites.read_with(cx, |s, _| s.load_state()),
            LoadState::Failed
        );
    }

    #[gpui::test]
    fn edits_are_saved_and_survive_a_reload(cx: &mut TestAppContext) {
        let dir = TempDir::new();
        let suites = open(dir.path(), cx);
        cx.run_until_parked();

        let collection_id = Uuid::new_v4();
        let id = suites.update(cx, |suites, cx| {
            let id = suites.create(SuiteType::Load, Some(collection_id), cx);
            suites.rename(id, "Checkout", cx);
            id
        });
        let copy = suites.update(cx, |suites, cx| suites.duplicate(id, cx).unwrap());
        let flushed = suites.read_with(cx, |suites, _| suites.flushed());
        cx.run_until_parked();
        assert!(cx.foreground_executor().block_on(flushed).is_empty());

        let mut expected = vec![json_file(id), json_file(copy)];
        expected.sort();
        assert_eq!(file_names(dir.path()), expected);
        let reloaded = open(dir.path(), cx);
        cx.run_until_parked();
        assert_eq!(names(&reloaded, cx), ["Checkout", "Checkout (Copy)"]);
        assert_eq!(
            reloaded.read_with(cx, |s, _| s.get(id).unwrap().collection_id),
            Some(collection_id)
        );
    }

    #[gpui::test]
    fn replace_saves_an_edited_suite_and_ignores_missing_ones(cx: &mut TestAppContext) {
        let dir = TempDir::new();
        let (first, second) = (suite("A", None), suite("B", None));
        store(dir.path()).save(&first).unwrap();
        store(dir.path()).save(&second).unwrap();
        let suites = open(dir.path(), cx);
        cx.run_until_parked();

        let renamed = TestSuite {
            name: "C".into(),
            ..first.clone()
        };
        suites.update(cx, |suites, cx| {
            suites.replace(Arc::new(renamed.clone()), cx);
            suites.replace(Arc::new(suite("Gone", None)), cx);
        });
        cx.run_until_parked();

        assert_eq!(names(&suites, cx), ["B", "C"]);
        assert!(store(dir.path()).load_all().unwrap().contains(&renamed));
        assert_eq!(file_names(dir.path()).len(), 2);
    }

    #[gpui::test]
    fn delete_removes_the_file(cx: &mut TestAppContext) {
        let dir = TempDir::new();
        let (kept, deleted) = (suite("Kept", None), suite("Deleted", None));
        store(dir.path()).save(&kept).unwrap();
        store(dir.path()).save(&deleted).unwrap();
        let suites = open(dir.path(), cx);
        cx.run_until_parked();

        suites.update(cx, |suites, cx| suites.delete(deleted.id, cx));
        cx.run_until_parked();

        assert_eq!(names(&suites, cx), ["Kept"]);
        assert_eq!(file_names(dir.path()), [json_file(kept.id)]);
    }

    #[gpui::test]
    fn deleting_a_collection_deletes_its_suites(cx: &mut TestAppContext) {
        let dir = TempDir::new();
        let (collection, other) = (Uuid::new_v4(), Uuid::new_v4());
        let ours = suite("Ours", Some(collection));
        let theirs = suite("Theirs", Some(other));
        let standalone = suite("Standalone", None);
        for suite in [&ours, &theirs, &standalone] {
            store(dir.path()).save(suite).unwrap();
        }
        let suites = open(dir.path(), cx);
        cx.run_until_parked();

        suites.update(cx, |suites, cx| {
            suites.delete_for_collection(collection, cx)
        });
        cx.run_until_parked();

        assert_eq!(names(&suites, cx), ["Standalone", "Theirs"]);
        let mut expected = vec![json_file(theirs.id), json_file(standalone.id)];
        expected.sort();
        assert_eq!(file_names(dir.path()), expected);
    }

    #[gpui::test]
    fn deleting_suites_reports_their_ids(cx: &mut TestAppContext) {
        let dir = TempDir::new();
        let collection = Uuid::new_v4();
        let (single, ours) = (suite("Single", None), suite("Ours", Some(collection)));
        store(dir.path()).save(&single).unwrap();
        store(dir.path()).save(&ours).unwrap();
        let suites = open(dir.path(), cx);
        cx.run_until_parked();
        let deleted = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = deleted.clone();
        cx.update(|cx| {
            cx.subscribe(&suites, move |_, event: &TestSuitesEvent, _| {
                if let TestSuitesEvent::Deleted(ids) = event {
                    sink.borrow_mut().push(ids.clone());
                }
            })
            .detach()
        });

        suites.update(cx, |suites, cx| {
            suites.delete(single.id, cx);
            suites.delete(single.id, cx);
            suites.delete_for_collection(collection, cx);
        });

        assert_eq!(*deleted.borrow(), [vec![single.id], vec![ours.id]]);
    }

    #[gpui::test]
    fn a_collection_deleted_while_loading_loses_its_suites(cx: &mut TestAppContext) {
        let dir = TempDir::new();
        let collection = Uuid::new_v4();
        let ours = suite("Ours", Some(collection));
        let standalone = suite("Standalone", None);
        store(dir.path()).save(&ours).unwrap();
        store(dir.path()).save(&standalone).unwrap();

        let suites = open(dir.path(), cx);
        suites.update(cx, |suites, cx| {
            suites.delete_for_collection(collection, cx)
        });
        cx.run_until_parked();

        assert_eq!(names(&suites, cx), ["Standalone"]);
        assert_eq!(file_names(dir.path()), [json_file(standalone.id)]);
    }

    #[gpui::test]
    fn orphans_become_standalone_without_saving(cx: &mut TestAppContext) {
        let dir = TempDir::new();
        let collection = Arc::new(Collection::new("Pets"));
        let kept = suite("Kept", Some(collection.id));
        let orphan = suite("Orphan", Some(Uuid::new_v4()));
        store(dir.path()).save(&kept).unwrap();
        store(dir.path()).save(&orphan).unwrap();
        let suites = open(dir.path(), cx);
        cx.run_until_parked();

        suites.update(cx, |suites, cx| {
            suites.detach_orphans(std::slice::from_ref(&collection), cx)
        });
        cx.run_until_parked();

        suites.read_with(cx, |suites, _| {
            assert_eq!(suites.get(orphan.id).unwrap().collection_id, None);
            assert_eq!(
                suites.get(kept.id).unwrap().collection_id,
                Some(collection.id)
            );
        });
        assert!(store(dir.path()).load_all().unwrap().contains(&orphan));
    }
}
