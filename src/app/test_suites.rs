use gpui::{Context, Window};
use uuid::Uuid;

use super::{Workspace, show_error};
use crate::{
    collections::LoadState, sidebar::tests_panel::TestsPanelEvent, test_suites::TestSuitesEvent,
};

impl Workspace {
    pub(super) fn on_test_suites_event(
        &mut self,
        event: &TestSuitesEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TestSuitesEvent::Changed => {
                self.refresh_tests_panel(window, cx);
                cx.notify();
            }
            TestSuitesEvent::Loaded => {
                self.refresh_tests_panel(window, cx);
                self.detach_orphan_suites(cx);
            }
            TestSuitesEvent::Failed { title, error } => show_error(title, error, window, cx),
        }
    }

    pub(super) fn on_tests_panel_event(
        &mut self,
        event: &TestsPanelEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TestsPanelEvent::Create {
                suite_type,
                collection_id,
            } => {
                self.test_suites.update(cx, |suites, cx| {
                    suites.create(*suite_type, *collection_id, cx)
                });
            }
            // The suite page comes with task 139.
            TestsPanelEvent::Open(_) => {}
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
