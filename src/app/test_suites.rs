use domain::{recents::Recent, test_suite::SuiteType};
use gpui::{Context, SharedString, Window};
use uuid::Uuid;

use super::{Workspace, routes::AppRoute, show_error};
use crate::{
    collections::LoadState,
    sidebar::tests_panel::TestsPanelEvent,
    test_suite_view::{Shown, TestSuiteViewEvent},
    test_suites::TestSuitesEvent,
};

impl Workspace {
    pub(super) fn on_test_suites_event(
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
            TestSuitesEvent::Failed { title, error } => show_error(title, error, window, cx),
        }
    }

    /// Suites loaded or changed: a deleted suite's page falls back like a
    /// deleted collection's.
    fn test_suites_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_tests_panel(window, cx);
        self.prune_recents(cx);
        if !self.route_exists(self.current_route(), cx) {
            self.replace_route(self.editor_route(), window, cx);
        } else {
            self.refresh_test_suite_view(cx);
            self.sync_library_selection(window, cx);
            self.sync_window_title(window, cx);
        }
        cx.notify();
    }

    pub(super) fn on_tests_panel_event(
        &mut self,
        event: &TestsPanelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TestsPanelEvent::Create {
                suite_type,
                collection_id,
            } => self.create_test_suite(*suite_type, *collection_id, window, cx),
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

    pub(super) fn on_test_suite_view_event(
        &mut self,
        event: &TestSuiteViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TestSuiteViewEvent::Back => self.go_back_or_to_editor(window, cx),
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

    pub(super) fn show_test_suite(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let suites = self.test_suites.read(cx);
        let shown = match suites.shared(id) {
            Some(suite) => {
                let collection = suite
                    .collection_id
                    .and_then(|id| self.collections.read(cx).get(id))
                    .map(|collection| SharedString::from(collection.name.clone()));
                Shown::Suite { suite, collection }
            }
            None if suites.load_state() == LoadState::Loading => Shown::Loading,
            None => Shown::Missing,
        };
        self.test_suite_view
            .update(cx, |view, cx| view.show(id, shown, cx));
    }

    /// Brings the suite page in line with the stored suites and collections.
    pub(super) fn refresh_test_suite_view(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.test_suite_view.read(cx).id() {
            self.show_test_suite(id, cx);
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
