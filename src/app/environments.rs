use domain::{
    auth::AuthSourceLink,
    collection,
    defined_names::DefinedNames,
    environment_menu::{EnvironmentChoice, EnvironmentMenu, MenuScope},
    recents::Recent,
};
use gpui::{App, Context, Window};
use uuid::Uuid;

use super::{Workspace, routes::AppRoute};
use crate::{
    ui::environment_picker::{EnvironmentPicker, EnvironmentPickerAction},
    window_title_bar::TRAILING_MAX_WIDTH,
};

impl Workspace {
    /// `None` = no environment.
    pub(super) fn set_active_environment(
        &mut self,
        collection_id: Uuid,
        environment_id: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.environments
            .set_active_environment(collection_id, environment_id);
        self.environments_changed(window, cx);
    }

    /// Resolves drafts against `collection_id` (`None` = no variables), with
    /// `environment_id` as its active environment.
    pub(super) fn set_draft_collection(
        &mut self,
        collection_id: Option<Uuid>,
        environment_id: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.environments
            .set_draft_collection(collection_id, environment_id);
        self.environments_changed(window, cx);
    }

    /// Resolves drafts against shared environment `id` alone.
    pub(super) fn set_draft_shared_environment(
        &mut self,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.environments.set_draft_shared_environment(id);
        self.environments_changed(window, cx);
    }

    /// Opens the collection's page on the Environments tab, with
    /// `environment_id` selected if given.
    pub(super) fn open_environments(
        &mut self,
        collection_id: Uuid,
        environment_id: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let route = AppRoute::Collection(collection_id);
        if self.current_route() == route {
            // Collections emits `Changed` later; show its current data now.
            self.show_collection(collection_id, window, cx);
        } else {
            self.navigate(route, window, cx);
        }
        if self.collection_view.read(cx).id() == Some(collection_id) {
            self.collection_view.update(cx, |view, cx| {
                view.open_environments(environment_id, window, cx)
            });
        }
        if let Some(environment_id) = environment_id {
            self.record_recent(
                Recent::CollectionEnvironment {
                    collection_id,
                    environment_id,
                },
                cx,
            );
        }
    }

    /// Opens the collection's page on the Authorization tab.
    pub(super) fn open_collection_auth(
        &mut self,
        collection_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let route = AppRoute::Collection(collection_id);
        if self.current_route() == route {
            self.show_collection(collection_id, window, cx);
        } else {
            self.navigate(route, window, cx);
        }
        if self.collection_view.read(cx).id() == Some(collection_id) {
            self.collection_view
                .update(cx, |view, cx| view.open_auth(cx));
        }
        self.record_recent(Recent::Collection { id: collection_id }, cx);
    }

    /// Opens where the editor's inherited auth comes from, on its auth.
    pub(super) fn open_auth_source(
        &mut self,
        link: AuthSourceLink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match link {
            AuthSourceLink::Environment { collection_id, id } => {
                self.open_environments(collection_id, Some(id), window, cx);
                self.collection_view
                    .update(cx, |view, cx| view.show_environment_auth(cx));
            }
            AuthSourceLink::SharedEnvironment { id } => {
                self.open_shared_environments(Some(id), window, cx);
                self.shared_environments_view
                    .update(cx, |view, cx| view.show_auth(cx));
            }
            AuthSourceLink::Collection { id } => self.open_collection_auth(id, window, cx),
        }
    }

    pub(super) fn add_environment(
        &mut self,
        collection_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.collections.update(cx, |collections, cx| {
            collections.add_environment(collection_id, cx)
        });
        if let Some(id) = id {
            self.open_environments(collection_id, Some(id), window, cx);
            self.collection_view
                .update(cx, |view, cx| view.focus_environment_variables(window, cx));
        }
    }

    /// Selects the copy. A variables edit waiting for its save delay is saved
    /// first, so the copy has it.
    pub(super) fn duplicate_environment(
        &mut self,
        collection_id: Uuid,
        environment_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.flush_pending_edits(cx);
        let id = self.collections.update(cx, |collections, cx| {
            collections.duplicate_environment(collection_id, environment_id, cx)
        });
        if let Some(id) = id {
            self.open_environments(collection_id, Some(id), window, cx);
        }
    }

    pub(super) fn delete_environment(
        &mut self,
        collection_id: Uuid,
        environment_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.collections.update(cx, |collections, cx| {
            collections.delete_environment(collection_id, environment_id, cx)
        });
        if self.environments.active_environment_id(collection_id) == Some(environment_id) {
            self.set_active_environment(collection_id, None, window, cx);
        }
    }

    /// Shows collection `id` in the collection view.
    pub(super) fn show_collection(
        &mut self,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let collection = self.collections.read(cx).shared(id);
        let active = collection
            .as_deref()
            .and_then(|collection| self.environments.active_environment(collection));
        let shared = self.shared_environments.read(cx).all().to_vec();
        self.collection_view.update(cx, |view, cx| {
            view.show(id, collection, active, shared, window, cx)
        });
    }

    /// Brings the collection view in line with the stored collections.
    pub(super) fn refresh_collection_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.collection_view.read(cx).id() {
            self.show_collection(id, window, cx);
        }
    }

    /// The title bar's picker; `None` where there's no request context.
    pub(super) fn environment_picker(&self, cx: &mut Context<Self>) -> Option<EnvironmentPicker> {
        let scope = match self.current_route() {
            AppRoute::Request => MenuScope::Draft,
            AppRoute::SavedRequest { collection_id, .. } => MenuScope::Collection(collection_id),
            AppRoute::Collection(id) => MenuScope::Collection(id),
            AppRoute::Settings | AppRoute::SharedEnvironments | AppRoute::TestSuite(_) => {
                return None;
            }
        };
        let menu = self.environment_menu(scope, cx)?;
        Some(EnvironmentPicker::new(
            menu,
            TRAILING_MAX_WIDTH,
            cx.listener(move |this, action, window, cx| {
                this.on_environment_picker_action(scope, *action, window, cx)
            }),
        ))
    }

    fn environment_menu(&self, scope: MenuScope, cx: &App) -> Option<EnvironmentMenu> {
        EnvironmentMenu::new(
            scope,
            &self.environments,
            self.collections.read(cx).all(),
            self.shared_environments.read(cx).all(),
        )
    }

    fn on_environment_picker_action(
        &mut self,
        scope: MenuScope,
        action: EnvironmentPickerAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let choice = match action {
            EnvironmentPickerAction::Manage(id) => {
                return self.open_environments(id, None, window, cx);
            }
            EnvironmentPickerAction::ManageShared(id) => {
                return self.open_shared_environments(id, window, cx);
            }
            EnvironmentPickerAction::Choose(choice) => choice,
        };
        match (scope, choice) {
            (MenuScope::Collection(id), EnvironmentChoice::None) => {
                self.set_active_environment(id, None, window, cx)
            }
            (MenuScope::Collection(id), EnvironmentChoice::Environment { environment_id, .. }) => {
                self.set_active_environment(id, Some(environment_id), window, cx)
            }
            (MenuScope::Draft, EnvironmentChoice::None) => {
                self.set_draft_collection(None, None, window, cx)
            }
            (
                MenuScope::Draft,
                EnvironmentChoice::Environment {
                    collection_id,
                    environment_id,
                },
            ) => self.set_draft_collection(Some(collection_id), Some(environment_id), window, cx),
            (MenuScope::Draft, EnvironmentChoice::Shared(id)) => {
                self.set_draft_shared_environment(id, window, cx)
            }
            (MenuScope::Collection(_), EnvironmentChoice::Shared(_)) => {}
        }
    }

    fn environments_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_collection_view(window, cx);
        self.refresh_dirty(window, cx);
        self.schedule_navigation_save(cx);
        cx.notify();
    }

    /// Opens the shared environments page, with `environment_id` selected if given.
    pub(super) fn open_shared_environments(
        &mut self,
        environment_id: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.current_route() == AppRoute::SharedEnvironments {
            self.refresh_shared_environments_view(window, cx);
        } else {
            self.navigate(AppRoute::SharedEnvironments, window, cx);
        }
        if let Some(id) = environment_id {
            self.shared_environments_view
                .update(cx, |view, cx| view.select(id, window, cx));
            self.record_recent(Recent::SharedEnvironment { id }, cx);
        }
    }

    pub(super) fn add_shared_environment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self
            .shared_environments
            .update(cx, |environments, cx| environments.add(cx));
        self.open_shared_environments(Some(id), window, cx);
        self.shared_environments_view
            .update(cx, |view, cx| view.focus_variables(window, cx));
    }

    /// Selects the copy, which nothing is based on. A variables edit waiting
    /// for its save delay is saved first, so the copy has it.
    pub(super) fn duplicate_shared_environment(
        &mut self,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.flush_pending_edits(cx);
        let copy = self
            .shared_environments
            .update(cx, |environments, cx| environments.duplicate(id, cx));
        if let Some(copy) = copy {
            self.open_shared_environments(Some(copy), window, cx);
        }
    }

    /// Environments based on it keep their own values.
    pub(super) fn delete_shared_environment(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.shared_environments
            .update(cx, |environments, cx| environments.delete(id, cx));
        self.collections
            .update(cx, |collections, cx| collections.unlink_base(id, cx));
    }

    /// Brings the shared environments page in line with the stored
    /// environments and the collections based on them.
    pub(super) fn refresh_shared_environments_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let environments = self.shared_environments.read(cx).all().to_vec();
        let collections = self.collections.read(cx).all();
        let linked = collection::base_counts(collections);
        let defined = DefinedNames::shared_environments(&environments, collections);
        self.shared_environments_view.update(cx, |view, cx| {
            view.show(environments, linked, defined, window, cx)
        });
    }

    /// Brings the library's shared environments in line with the stored ones.
    pub(super) fn refresh_library_environments(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let environments = self.shared_environments.read(cx).all().to_vec();
        let links = collection::base_counts(self.collections.read(cx).all());
        self.library_panel.update(cx, |panel, cx| {
            panel.set_shared_environments(environments, links, window, cx)
        });
    }

    /// Shared environments loaded or changed: the pages, the hint and the
    /// picker may read differently, and a deleted draft source is dropped on
    /// save.
    pub(super) fn shared_environments_changed(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.refresh_shared_environments_view(window, cx);
        self.refresh_library_environments(window, cx);
        self.refresh_collection_view(window, cx);
        let request = self.request_editor.read(cx).build_request(cx);
        self.sync_unresolved_variables(&request, cx);
        self.prune_recents(cx);
        self.schedule_navigation_save(cx);
        cx.notify();
    }
}
