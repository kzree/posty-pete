use domain::openapi::ImportResult;
use domain::{collection::NEW_COLLECTION_NAME, library_expansion::LibraryExpansion};
use gpui::{Context, SharedString, Window};
use gpui_component::WindowExt;
use uuid::Uuid;

use super::{EditorContent, Workspace};
use crate::{
    import_dialog::{ImportDialogOptions, open_import_dialog},
    settings::AppSettings,
    sidebar::{SidebarTab, library_panel::LibraryPanelEvent},
};

impl Workspace {
    pub(super) fn on_library_panel_event(
        &mut self,
        event: &LibraryPanelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            LibraryPanelEvent::CreateCollection => self.create_collection(window, cx),
            LibraryPanelEvent::ImportOpenApi => self.open_import(window, cx),
            LibraryPanelEvent::OpenCollection(id) => self.open_collection(*id, window, cx),
            LibraryPanelEvent::OpenRequest {
                collection_id,
                request_id,
            } => self.open_saved_request(*collection_id, *request_id, window, cx),
            LibraryPanelEvent::Rename {
                collection_id,
                item_id,
                name,
            } => self.rename_item(*collection_id, *item_id, name.clone(), cx),
            LibraryPanelEvent::UpdateFromSpec(id) => self.update_from_spec(*id, window, cx),
            LibraryPanelEvent::DeleteCollection(id) => self.delete_collection(*id, cx),
            LibraryPanelEvent::DeleteItem {
                collection_id,
                item_id,
            } => self.delete_item(*collection_id, *item_id, cx),
            LibraryPanelEvent::DuplicateRequest {
                collection_id,
                request_id,
            } => self.duplicate_request(*collection_id, *request_id, window, cx),
            LibraryPanelEvent::MoveRequest {
                collection_id,
                request_id,
                to,
            } => self.move_request(*collection_id, *request_id, *to, window, cx),
            LibraryPanelEvent::MoveFolder {
                collection_id,
                folder_id,
                to,
            } => self.move_folder(*collection_id, *folder_id, *to, window, cx),
            LibraryPanelEvent::AddFolder {
                collection_id,
                parent,
                name,
            } => self.add_folder(*collection_id, *parent, name.clone(), cx),
            LibraryPanelEvent::AddRequest {
                collection_id,
                parent,
            } => self.add_saved_request(*collection_id, *parent, window, cx),
            LibraryPanelEvent::CreateSharedEnvironment => self.add_shared_environment(window, cx),
            LibraryPanelEvent::OpenSharedEnvironment(id) => {
                self.open_shared_environments(Some(*id), window, cx)
            }
            LibraryPanelEvent::RenameSharedEnvironment { id, name } => {
                self.rename_shared_environment(*id, name.clone(), cx)
            }
            LibraryPanelEvent::DuplicateSharedEnvironment(id) => {
                self.duplicate_shared_environment(*id, window, cx)
            }
            LibraryPanelEvent::DeleteSharedEnvironment(id) => {
                self.delete_shared_environment(*id, cx)
            }
            LibraryPanelEvent::RevertRequest {
                collection_id,
                request_id,
            } => self.revert_request_if_open(*collection_id, *request_id, window, cx),
            LibraryPanelEvent::ExpansionChanged(expansion) => {
                self.set_library_expansion(expansion.clone(), cx)
            }
        }
    }

    pub(super) fn create_collection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.collections.update(cx, |collections, cx| {
            collections.create(NEW_COLLECTION_NAME, cx)
        });
        self.open_collection(id, window, cx);
        self.collection_view
            .update(cx, |view, cx| view.focus_name(window, cx));
    }

    pub(super) fn open_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        let client = self
            .client
            .get()
            .map_err(|error| SharedString::from(error.to_string()));
        let workspace = cx.weak_entity();
        open_import_dialog(
            ImportDialogOptions::import(),
            client,
            move |result, window, cx| {
                workspace
                    .update(cx, |this, cx| this.add_imported(result, window, cx))
                    .ok();
            },
            window,
            cx,
        );
    }

    fn add_imported(&mut self, result: ImportResult, window: &mut Window, cx: &mut Context<Self>) {
        let id = self
            .collections
            .update(cx, |collections, cx| collections.add(result.collection, cx));
        self.open_sidebar_tab(SidebarTab::Library, cx);
        self.library_panel
            .update(cx, |panel, cx| panel.reveal([id], cx));
        self.open_collection(id, window, cx);
    }

    fn rename_item(
        &mut self,
        collection_id: Uuid,
        item_id: Uuid,
        name: String,
        cx: &mut Context<Self>,
    ) {
        self.collections.update(cx, |collections, cx| {
            collections.rename(collection_id, item_id, name, cx)
        });
    }

    fn delete_collection(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.collections
            .update(cx, |collections, cx| collections.delete(id, cx));
    }

    fn delete_item(&mut self, collection_id: Uuid, item_id: Uuid, cx: &mut Context<Self>) {
        self.collections.update(cx, |collections, cx| {
            collections.remove_item(collection_id, item_id, cx)
        });
    }

    fn duplicate_request(
        &mut self,
        collection_id: Uuid,
        request_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let copy = self.collections.update(cx, |collections, cx| {
            collections.duplicate_request(collection_id, request_id, cx)
        });
        if let Some(copy) = copy
            && AppSettings::get(cx).general.open_duplicated_request
        {
            self.open_saved_request(collection_id, copy, window, cx);
        }
    }

    fn add_folder(
        &mut self,
        collection_id: Uuid,
        parent: Option<Uuid>,
        name: String,
        cx: &mut Context<Self>,
    ) {
        self.collections.update(cx, |collections, cx| {
            collections.add_folder(collection_id, parent, name, cx)
        });
    }

    fn revert_request_if_open(
        &mut self,
        collection_id: Uuid,
        request_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let content = EditorContent::Saved {
            collection_id,
            request_id,
        };
        if self.editor_content == content {
            self.revert_request(window, cx);
        }
    }

    fn set_library_expansion(&mut self, expansion: LibraryExpansion, cx: &mut Context<Self>) {
        self.library_expansion = expansion;
        self.schedule_navigation_save(cx);
    }
}
