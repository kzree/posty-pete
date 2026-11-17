use gpui::{Context, Window};
use uuid::Uuid;

use super::{Workspace, show_error};
use crate::{collections::LoadState, test_suites::TestSuitesEvent};

impl Workspace {
    pub(super) fn on_test_suites_event(
        &mut self,
        event: &TestSuitesEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TestSuitesEvent::Changed => cx.notify(),
            TestSuitesEvent::Loaded => self.detach_orphan_suites(cx),
            TestSuitesEvent::Failed { title, error } => show_error(title, error, window, cx),
        }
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
