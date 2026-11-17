use domain::request::{Auth, KeyValue};
use gpui::{Context, Window};
use uuid::Uuid;

use super::Workspace;
use crate::collection_view::{CollectionViewEvent, EditTarget};

impl Workspace {
    pub(super) fn on_collection_view_event(
        &mut self,
        event: &CollectionViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            CollectionViewEvent::Rename { id, name } => {
                self.rename_collection(*id, name.clone(), cx)
            }
            CollectionViewEvent::VariablesChanged { set, variables } => {
                self.save_variables(*set, variables.clone(), cx)
            }
            CollectionViewEvent::AuthChanged { target, auth } => {
                self.save_auth(*target, auth.clone(), cx)
            }
            CollectionViewEvent::AddEnvironment { collection_id } => {
                self.add_environment(*collection_id, window, cx)
            }
            CollectionViewEvent::RenameEnvironment {
                collection_id,
                environment_id,
                name,
            } => self.rename_environment(*collection_id, *environment_id, name.clone(), cx),
            CollectionViewEvent::DuplicateEnvironment {
                collection_id,
                environment_id,
            } => self.duplicate_environment(*collection_id, *environment_id, window, cx),
            CollectionViewEvent::DeleteEnvironment {
                collection_id,
                environment_id,
            } => self.delete_environment(*collection_id, *environment_id, window, cx),
            CollectionViewEvent::UseEnvironment {
                collection_id,
                environment_id,
            } => self.set_active_environment(*collection_id, *environment_id, window, cx),
            CollectionViewEvent::SetEnvironmentBase {
                collection_id,
                environment_id,
                base,
            } => self.set_environment_base(*collection_id, *environment_id, *base, cx),
            CollectionViewEvent::ManageSharedEnvironments(id) => {
                self.open_shared_environments(*id, window, cx)
            }
            CollectionViewEvent::UpdateFromSpec(id) => self.update_from_spec(*id, window, cx),
            CollectionViewEvent::ChangeSource(id) => self.change_source(*id, window, cx),
            CollectionViewEvent::StopSyncing(id) => self.stop_syncing(*id, cx),
            CollectionViewEvent::Back => self.go_back_or_to_editor(window, cx),
        }
    }

    fn rename_collection(&mut self, id: Uuid, name: String, cx: &mut Context<Self>) {
        self.collections
            .update(cx, |collections, cx| collections.rename(id, id, name, cx));
    }

    fn rename_environment(
        &mut self,
        collection_id: Uuid,
        environment_id: Uuid,
        name: String,
        cx: &mut Context<Self>,
    ) {
        self.collections.update(cx, |collections, cx| {
            collections.rename_environment(collection_id, environment_id, name, cx)
        });
    }

    fn set_environment_base(
        &mut self,
        collection_id: Uuid,
        environment_id: Uuid,
        base: Option<Uuid>,
        cx: &mut Context<Self>,
    ) {
        self.collections.update(cx, |collections, cx| {
            collections.set_environment_base(collection_id, environment_id, base, cx)
        });
    }

    fn save_variables(
        &mut self,
        set: EditTarget,
        variables: Vec<KeyValue>,
        cx: &mut Context<Self>,
    ) {
        self.collections.update(cx, |collections, cx| match set {
            EditTarget::Collection(id) => collections.set_variables(id, variables, cx),
            EditTarget::Environment {
                collection_id,
                environment_id,
            } => {
                collections.set_environment_variables(collection_id, environment_id, variables, cx)
            }
        });
    }

    fn save_auth(&mut self, target: EditTarget, auth: Auth, cx: &mut Context<Self>) {
        self.collections.update(cx, |collections, cx| match target {
            EditTarget::Collection(id) => collections.set_auth(id, auth, cx),
            EditTarget::Environment {
                collection_id,
                environment_id,
            } => collections.set_environment_auth(collection_id, environment_id, auth, cx),
        });
    }

    /// Saves the collection and shared environment variables and auth edits
    /// and test suite edits still waiting for their save delay. Returns
    /// whether there were any.
    pub(super) fn flush_pending_edits(&mut self, cx: &mut Context<Self>) -> bool {
        let suite = self
            .test_suite_view
            .update(cx, |view, _| view.take_pending());
        let (pending, auth) = self.collection_view.update(cx, |view, cx| {
            (view.take_pending_variables(cx), view.take_pending_auth(cx))
        });
        let (shared, shared_auth) = self.shared_environments_view.update(cx, |view, cx| {
            (view.take_pending_variables(cx), view.take_pending_auth(cx))
        });
        let flushed = !pending.is_empty()
            || !auth.is_empty()
            || shared.is_some()
            || shared_auth.is_some()
            || suite.is_some();
        if let Some(suite) = suite {
            self.test_suites
                .update(cx, |suites, cx| suites.replace(suite, cx));
        }
        for (target, variables) in pending {
            self.save_variables(target, variables, cx);
        }
        for (target, auth) in auth {
            self.save_auth(target, auth, cx);
        }
        if let Some((id, variables)) = shared {
            self.shared_environments.update(cx, |environments, cx| {
                environments.set_variables(id, variables, cx)
            });
        }
        if let Some((id, auth)) = shared_auth {
            self.shared_environments
                .update(cx, |environments, cx| environments.set_auth(id, auth, cx));
        }
        flushed
    }
}
