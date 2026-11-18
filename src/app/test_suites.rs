use domain::{
    recents::Recent,
    test_suite::{self, SuiteType},
};
use gpui::{Context, Subscription, Window};
use uuid::Uuid;

use super::{Workspace, routes::AppRoute, show_error};
use crate::{
    collections::LoadState,
    sidebar::tests_panel::TestsPanelEvent,
    test_suite_view::{Shown, ShownSuite, TestSuiteViewEvent},
    test_suites::TestSuitesEvent,
};

impl Workspace {
    pub(super) fn subscribe_tests(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        vec![
            cx.subscribe_in(&self.test_suites, window, |this, _, event, window, cx| {
                this.on_test_suites_event(event, window, cx)
            }),
            cx.subscribe(&self.test_runs, |this, _, event, cx| {
                this.on_test_runs_event(event, cx)
            }),
            cx.subscribe_in(&self.tests_panel, window, |this, _, event, window, cx| {
                this.on_tests_panel_event(event, window, cx)
            }),
            cx.subscribe_in(
                &self.test_suite_view,
                window,
                |this, _, event, window, cx| this.on_test_suite_view_event(event, window, cx),
            ),
        ]
    }

    fn on_test_suites_event(
        &mut self,
        event: &TestSuitesEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TestSuitesEvent::Changed => self.test_suites_changed(window, cx),
            TestSuitesEvent::Loaded => {
                self.test_suites_changed(window, cx);
                self.detach_orphan_suites(cx);
            }
            TestSuitesEvent::Deleted(ids) => {
                let ids = ids.clone();
                self.history
                    .update(cx, |history, _| history.delete_test_runs(ids));
            }
            TestSuitesEvent::Failed { title, error } => show_error(title, error, window, cx),
        }
    }

    /// Suites loaded or changed: a deleted suite's page falls back like a
    /// deleted collection's.
    fn test_suites_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_tests_panel(window, cx);
        self.prune_recents(cx);
        self.prune_test_runs(cx);
        if !self.route_exists(self.current_route(), cx) {
            self.replace_route(self.editor_route(), window, cx);
        } else {
            self.refresh_test_suite_view(window, cx);
            self.sync_library_selection(window, cx);
            self.sync_window_title(window, cx);
        }
        cx.notify();
    }

    fn on_tests_panel_event(
        &mut self,
        event: &TestsPanelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The page's unsaved edits would otherwise overwrite the panel's.
        self.flush_pending_edits(cx);
        match event {
            TestsPanelEvent::Create {
                suite_type,
                collection_id,
            } => self.create_test_suite(*suite_type, *collection_id, window, cx),
            TestsPanelEvent::Generate { collection_id } => {
                self.generate_test_suite(*collection_id, window, cx)
            }
            TestsPanelEvent::Open(id) => self.open_test_suite(*id, window, cx),
            TestsPanelEvent::Rename { id, name } => self
                .test_suites
                .update(cx, |suites, cx| suites.rename(*id, name.clone(), cx)),
            TestsPanelEvent::Duplicate(id) => {
                self.test_suites
                    .update(cx, |suites, cx| suites.duplicate(*id, cx));
            }
            TestsPanelEvent::Delete(id) => self.delete_test_suite(*id, cx),
        }
    }

    fn on_test_suite_view_event(
        &mut self,
        event: &TestSuiteViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TestSuiteViewEvent::Back => self.go_back_or_to_editor(window, cx),
            TestSuiteViewEvent::Changed(suite) => self
                .test_suites
                .update(cx, |suites, cx| suites.replace(suite.clone(), cx)),
            TestSuiteViewEvent::OpenRequest(request) => {
                self.open_saved_request(request.collection_id, request.request_id, window, cx)
            }
            TestSuiteViewEvent::ManageEnvironments(collection_id) => {
                self.open_environments(*collection_id, None, window, cx)
            }
            TestSuiteViewEvent::ManageSharedEnvironments(id) => {
                self.open_shared_environments(*id, window, cx)
            }
            TestSuiteViewEvent::Run => self.run_shown_suite(window, cx),
            TestSuiteViewEvent::Stop => self.stop_shown_suite(cx),
            TestSuiteViewEvent::RunStep(step_id) => self.run_single_step(*step_id, window, cx),
            TestSuiteViewEvent::ShowIteration(iteration) => {
                self.keep_shown_iteration_previews(*iteration, cx)
            }
            TestSuiteViewEvent::LoadRuns => self.load_test_runs(cx),
            TestSuiteViewEvent::OpenRun(id) => self.open_test_run(*id, cx),
        }
    }

    /// Creates a suite and opens it.
    pub(super) fn create_test_suite(
        &mut self,
        suite_type: SuiteType,
        collection_id: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.test_suites.update(cx, |suites, cx| {
            suites.create(suite_type, collection_id, cx)
        });
        self.refresh_tests_panel(window, cx);
        self.open_test_suite(id, window, cx);
    }

    /// Creates an API suite in the collection with a step for each of its
    /// saved requests, and opens it.
    fn generate_test_suite(
        &mut self,
        collection_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let steps = self
            .collections
            .read(cx)
            .all()
            .iter()
            .find(|c| c.id == collection_id)
            .and_then(|collection| test_suite::generated_steps(collection, None));
        let Some(steps) = steps else {
            return;
        };
        let id = self.test_suites.update(cx, |suites, cx| {
            let id = suites.create(SuiteType::Api, Some(collection_id), cx);
            suites.add_steps(id, steps, cx);
            id
        });
        self.refresh_tests_panel(window, cx);
        self.open_test_suite(id, window, cx);
    }

    pub(super) fn open_test_suite(
        &mut self,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tests_panel
            .update(cx, |panel, cx| panel.reveal(id, cx));
        self.navigate(AppRoute::TestSuite(id), window, cx);
        self.record_recent(Recent::TestSuite { id }, cx);
    }

    pub(super) fn show_test_suite(
        &mut self,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = self.test_suite_view.read(cx).id();
        let suites = self.test_suites.read(cx);
        let shown = match suites.shared(id) {
            Some(suite) => {
                let collections = self.collections.read(cx).all().to_vec();
                let active_environment = suite
                    .collection_id
                    .and_then(|id| collections.iter().find(|c| c.id == id))
                    .and_then(|collection| self.environments.active_environment(collection));
                Shown::Suite(ShownSuite {
                    suite,
                    collections,
                    shared: self.shared_environments.read(cx).all().to_vec(),
                    active_environment,
                })
            }
            None if suites.load_state() == LoadState::Loading => Shown::Loading,
            None => Shown::Missing,
        };
        self.test_suite_view
            .update(cx, |view, cx| view.show(id, shown, window, cx));
        if let Some(previous) = previous.filter(|&previous| previous != id) {
            self.test_runs
                .update(cx, |runs, cx| runs.keep_previews_of(previous, None, cx));
        }
        self.sync_test_run(cx);
    }

    /// Brings the suite page in line with the stored suites and collections.
    pub(super) fn refresh_test_suite_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.test_suite_view.read(cx).id() {
            self.show_test_suite(id, window, cx);
        }
    }

    /// The suite the main pane shows.
    pub(super) fn current_test_suite(&self) -> Option<Uuid> {
        match self.current_route() {
            AppRoute::TestSuite(id) => Some(id),
            _ => None,
        }
    }

    /// Ignored while suites are loading, as the panel's Delete is disabled then.
    fn delete_test_suite(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if self.test_suites.read(cx).load_state() == LoadState::Loading {
            return;
        }
        self.test_suites
            .update(cx, |suites, cx| suites.delete(id, cx));
    }

    pub(super) fn refresh_tests_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let suites = self.test_suites.read(cx);
        let (all, load_state) = (suites.all().to_vec(), suites.load_state());
        let collections = self.collections.read(cx).all().to_vec();
        self.tests_panel.update(cx, |panel, cx| {
            panel.set_suites(all, collections, load_state, window, cx)
        });
    }

    pub(super) fn delete_collection_suites(&mut self, collection_id: Uuid, cx: &mut Context<Self>) {
        self.test_suites.update(cx, |suites, cx| {
            suites.delete_for_collection(collection_id, cx)
        });
    }

    /// Once both have loaded, shows suites of missing collections as standalone.
    /// Skipped if the collections failed to load, as every suite would look orphaned.
    pub(super) fn detach_orphan_suites(&mut self, cx: &mut Context<Self>) {
        let collections = self.collections.read(cx);
        if collections.load_state() != LoadState::Loaded
            || self.test_suites.read(cx).load_state() != LoadState::Loaded
        {
            return;
        }
        let collections = collections.all().to_vec();
        self.test_suites
            .update(cx, |suites, cx| suites.detach_orphans(&collections, cx));
    }
}
