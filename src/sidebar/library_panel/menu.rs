use gpui::{Context, WeakEntity, Window};
use gpui_component::{
    list::ListState,
    menu::{PopupMenu, PopupMenuItem},
};
use uuid::Uuid;

use super::{LibraryPanel, LibraryPanelEvent, delegate::LibraryDelegate};
use crate::ui::{
    confirm_dialog::open_confirm_dialog,
    context_menu::{clear_right_click_on_dismiss, emit_item, update_item},
    environments_editor::delete_message,
    rename_dialog::open_rename_dialog,
};

impl LibraryPanel {
    fn rename(&mut self, target: MenuTarget, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.list.read(cx).delegate().target_name(target) else {
            return;
        };
        let title = match target {
            MenuTarget::Collection(_) => "Rename collection",
            MenuTarget::Folder { .. } => "Rename folder",
            MenuTarget::Request { .. } => "Rename request",
        };
        let panel = cx.weak_entity();
        open_rename_dialog(
            title,
            name,
            "Save",
            move |name, _, cx| {
                panel
                    .update(cx, |_, cx| {
                        cx.emit(LibraryPanelEvent::Rename {
                            collection_id: target.collection_id(),
                            item_id: target.id(),
                            name,
                        })
                    })
                    .ok();
            },
            window,
            cx,
        );
    }

    fn delete(&mut self, target: MenuTarget, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.list.read(cx).delegate().target_name(target) else {
            return;
        };
        let (title, message) = match target {
            MenuTarget::Collection(_) => (
                "Delete collection?",
                format!(
                    "“{name}” and all of its folders and requests will be deleted. This can't be undone."
                ),
            ),
            MenuTarget::Folder { .. } => (
                "Delete folder?",
                format!("“{name}” and everything in it will be deleted. This can't be undone."),
            ),
            MenuTarget::Request { .. } => (
                "Delete request?",
                format!("“{name}” will be deleted. This can't be undone."),
            ),
        };
        let panel = cx.weak_entity();
        open_confirm_dialog(
            title,
            message,
            "Delete",
            move |_, cx| {
                let event = match target {
                    MenuTarget::Collection(id) => LibraryPanelEvent::DeleteCollection(id),
                    MenuTarget::Folder { .. } | MenuTarget::Request { .. } => {
                        LibraryPanelEvent::DeleteItem {
                            collection_id: target.collection_id(),
                            item_id: target.id(),
                        }
                    }
                };
                panel.update(cx, |_, cx| cx.emit(event)).ok();
            },
            window,
            cx,
        );
    }

    fn rename_environment(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.list.read(cx).delegate().environment_name(id) else {
            return;
        };
        let panel = cx.weak_entity();
        open_rename_dialog(
            "Rename environment",
            name,
            "Save",
            move |name, _, cx| {
                panel
                    .update(cx, |_, cx| {
                        cx.emit(LibraryPanelEvent::RenameSharedEnvironment { id, name })
                    })
                    .ok();
            },
            window,
            cx,
        );
    }

    fn delete_environment(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.list.read(cx).delegate().environment_name(id) else {
            return;
        };
        let links = self.environment_links.get(&id).copied().unwrap_or(0);
        let panel = cx.weak_entity();
        open_confirm_dialog(
            "Delete environment?",
            delete_message(&name, links),
            "Delete",
            move |_, cx| {
                panel
                    .update(cx, |_, cx| {
                        cx.emit(LibraryPanelEvent::DeleteSharedEnvironment(id))
                    })
                    .ok();
            },
            window,
            cx,
        );
    }

    fn add_folder(&mut self, parent: Container, window: &mut Window, cx: &mut Context<Self>) {
        let panel = cx.weak_entity();
        open_rename_dialog(
            "New folder",
            "New Folder",
            "Create",
            move |name, _, cx| {
                panel
                    .update(cx, |this, cx| {
                        this.update_rows(cx, |delegate| delegate.expand(parent.id()));
                        cx.emit(LibraryPanelEvent::AddFolder {
                            collection_id: parent.collection_id,
                            parent: parent.folder_id,
                            name,
                        })
                    })
                    .ok();
            },
            window,
            cx,
        );
    }

    fn add_request(&mut self, parent: Container, cx: &mut Context<Self>) {
        self.update_rows(cx, |delegate| delegate.expand(parent.id()));
        cx.emit(LibraryPanelEvent::AddRequest {
            collection_id: parent.collection_id,
            parent: parent.folder_id,
        });
    }
}

pub(super) fn context_menu(
    panel: &WeakEntity<LibraryPanel>,
    list: &WeakEntity<ListState<LibraryDelegate>>,
    menu: PopupMenu,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(list_state) = list.upgrade() else {
        return menu;
    };
    let state = list_state.read(cx);
    let Some(row) = state.right_clicked_index().map(|ix| ix.row) else {
        return menu;
    };
    let (target, environment) = (
        state.delegate().menu_target_at(row),
        state.delegate().environment_at(row),
    );
    if target.is_none() && environment.is_none() {
        return menu;
    }
    clear_right_click_on_dismiss(list, window, cx);
    let items = match (target, environment) {
        (Some(target), _) => library_items(panel, target, cx),
        (None, Some(id)) => environment_items(panel, id),
        (None, None) => Vec::new(),
    };
    items.into_iter().fold(menu, PopupMenu::item)
}

fn environment_items(panel: &WeakEntity<LibraryPanel>, id: Uuid) -> Vec<PopupMenuItem> {
    vec![
        update_item("Rename…", panel, move |panel, window, cx| {
            panel.rename_environment(id, window, cx)
        }),
        emit_item("Duplicate", panel, move || {
            LibraryPanelEvent::DuplicateSharedEnvironment(id)
        }),
        update_item("Delete…", panel, move |panel, window, cx| {
            panel.delete_environment(id, window, cx)
        }),
    ]
}

fn library_items(
    panel: &WeakEntity<LibraryPanel>,
    target: MenuTarget,
    cx: &Context<PopupMenu>,
) -> Vec<PopupMenuItem> {
    let state = panel.upgrade();
    let state = state.as_ref().map(|panel| panel.read(cx));
    let dirty = matches!(target, MenuTarget::Request { request_id, .. }
        if state.is_some_and(|panel| panel.dirty_request == Some(request_id)));
    let imported = matches!(target, MenuTarget::Collection(id)
        if state.is_some_and(|panel| panel.list.read(cx).delegate().is_imported(id)));
    group_items(panel, target, dirty, imported)
}

/// The groups that apply to `target`, each followed by a separator, then the
/// item actions.
fn group_items(
    panel: &WeakEntity<LibraryPanel>,
    target: MenuTarget,
    dirty: bool,
    imported: bool,
) -> Vec<PopupMenuItem> {
    let groups = [
        revert_items(panel, target, dirty),
        add_items(panel, target),
        spec_items(panel, target, imported),
    ];
    groups
        .into_iter()
        .filter(|group| !group.is_empty())
        .flat_map(|group| group.into_iter().chain([PopupMenuItem::separator()]))
        .chain(item_actions(panel, target))
        .collect()
}

fn revert_items(
    panel: &WeakEntity<LibraryPanel>,
    target: MenuTarget,
    dirty: bool,
) -> Vec<PopupMenuItem> {
    match target {
        MenuTarget::Request {
            collection_id,
            request_id,
        } if dirty => vec![emit_item("Revert changes…", panel, move || {
            LibraryPanelEvent::RevertRequest {
                collection_id,
                request_id,
            }
        })],
        _ => Vec::new(),
    }
}

fn add_items(panel: &WeakEntity<LibraryPanel>, target: MenuTarget) -> Vec<PopupMenuItem> {
    let Some(parent) = target.container() else {
        return Vec::new();
    };
    vec![
        update_item("Add request", panel, move |panel, _, cx| {
            panel.add_request(parent, cx)
        }),
        update_item("Add folder", panel, move |panel, window, cx| {
            panel.add_folder(parent, window, cx)
        }),
    ]
}

fn spec_items(
    panel: &WeakEntity<LibraryPanel>,
    target: MenuTarget,
    imported: bool,
) -> Vec<PopupMenuItem> {
    match target {
        MenuTarget::Collection(id) if imported => {
            vec![emit_item("Update from spec…", panel, move || {
                LibraryPanelEvent::UpdateFromSpec(id)
            })]
        }
        _ => Vec::new(),
    }
}

/// Rename, duplicate, move to and delete.
fn item_actions(panel: &WeakEntity<LibraryPanel>, target: MenuTarget) -> Vec<PopupMenuItem> {
    let mut items = vec![update_item("Rename…", panel, move |panel, window, cx| {
        panel.rename(target, window, cx)
    })];
    if let MenuTarget::Request {
        collection_id,
        request_id,
    } = target
    {
        items.push(emit_item("Duplicate request", panel, move || {
            LibraryPanelEvent::DuplicateRequest {
                collection_id,
                request_id,
            }
        }));
    }
    if !matches!(target, MenuTarget::Collection(_)) {
        items.push(update_item(
            "Move to…",
            panel,
            move |panel, window, cx| panel.move_to(target, window, cx),
        ));
    }
    items.push(update_item("Delete…", panel, move |panel, window, cx| {
        panel.delete(target, window, cx)
    }));
    items
}

/// A collection, folder or request row that has a context menu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum MenuTarget {
    Collection(Uuid),
    Folder {
        collection_id: Uuid,
        folder_id: Uuid,
    },
    Request {
        collection_id: Uuid,
        request_id: Uuid,
    },
}

impl MenuTarget {
    pub(super) fn id(self) -> Uuid {
        match self {
            Self::Collection(id) => id,
            Self::Folder { folder_id, .. } => folder_id,
            Self::Request { request_id, .. } => request_id,
        }
    }

    pub(super) fn collection_id(self) -> Uuid {
        match self {
            Self::Collection(id)
            | Self::Folder {
                collection_id: id, ..
            }
            | Self::Request {
                collection_id: id, ..
            } => id,
        }
    }

    /// `None` for requests, which can't hold anything.
    fn container(self) -> Option<Container> {
        match self {
            Self::Collection(collection_id) => Some(Container {
                collection_id,
                folder_id: None,
            }),
            Self::Folder {
                collection_id,
                folder_id,
            } => Some(Container {
                collection_id,
                folder_id: Some(folder_id),
            }),
            Self::Request { .. } => None,
        }
    }
}

/// Where new folders and requests go; `folder_id` is `None` for the collection root.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Container {
    collection_id: Uuid,
    folder_id: Option<Uuid>,
}

impl Container {
    fn id(self) -> Uuid {
        self.folder_id.unwrap_or(self.collection_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{sidebar::library_panel::test_support::fixture, ui::context_menu::describe};

    #[test]
    fn menu_targets_are_collections_folders_and_requests() {
        let (collections, ids) = fixture();
        let mut delegate = LibraryDelegate::default();
        delegate.set_collections(collections, true);
        delegate.toggle_at(1);
        delegate.toggle_at(3);
        assert_eq!(delegate.menu_target_at(0), None);
        let collection = delegate.menu_target_at(1).unwrap();
        assert_eq!(collection, MenuTarget::Collection(ids.collection));
        assert_eq!(
            collection.container(),
            Some(Container {
                collection_id: ids.collection,
                folder_id: None
            })
        );
        assert_eq!(collection.container().unwrap().id(), ids.collection);

        let request = delegate.menu_target_at(2).unwrap();
        assert_eq!(
            request,
            MenuTarget::Request {
                collection_id: ids.collection,
                request_id: ids.root
            }
        );
        assert_eq!(request.id(), ids.root);
        assert_eq!(request.collection_id(), ids.collection);
        assert_eq!(request.container(), None);

        let folder = delegate.menu_target_at(3).unwrap();
        assert_eq!(
            folder,
            MenuTarget::Folder {
                collection_id: ids.collection,
                folder_id: ids.outer
            }
        );
        assert_eq!(folder.id(), ids.outer);
        assert_eq!(folder.collection_id(), ids.collection);
        assert_eq!(
            folder.container(),
            Some(Container {
                collection_id: ids.collection,
                folder_id: Some(ids.outer)
            })
        );
        assert_eq!(folder.container().unwrap().id(), ids.outer);
        assert_eq!(delegate.menu_target_at(99), None);
    }

    fn library_labels(target: MenuTarget, dirty: bool, imported: bool) -> Vec<String> {
        describe(&group_items(
            &WeakEntity::new_invalid(),
            target,
            dirty,
            imported,
        ))
    }

    #[test]
    fn menu_items_for_each_target() {
        let (collection_id, item_id) = (Uuid::new_v4(), Uuid::new_v4());
        let request = MenuTarget::Request {
            collection_id,
            request_id: item_id,
        };
        let folder = MenuTarget::Folder {
            collection_id,
            folder_id: item_id,
        };
        let collection = MenuTarget::Collection(collection_id);

        assert_eq!(
            library_labels(request, false, false),
            ["Rename…", "Duplicate request", "Move to…", "Delete…"]
        );
        assert_eq!(
            library_labels(request, true, false),
            [
                "Revert changes…",
                "---",
                "Rename…",
                "Duplicate request",
                "Move to…",
                "Delete…"
            ]
        );
        assert_eq!(
            library_labels(folder, false, false),
            [
                "Add request",
                "Add folder",
                "---",
                "Rename…",
                "Move to…",
                "Delete…"
            ]
        );
        assert_eq!(
            library_labels(collection, false, false),
            ["Add request", "Add folder", "---", "Rename…", "Delete…"]
        );
        assert_eq!(
            library_labels(collection, false, true),
            [
                "Add request",
                "Add folder",
                "---",
                "Update from spec…",
                "---",
                "Rename…",
                "Delete…"
            ]
        );
        assert_eq!(
            describe(&environment_items(
                &WeakEntity::new_invalid(),
                Uuid::new_v4()
            )),
            ["Rename…", "Duplicate", "Delete…"]
        );
    }

    #[test]
    fn dirty_and_imported_only_apply_to_their_targets() {
        let folder = MenuTarget::Folder {
            collection_id: Uuid::new_v4(),
            folder_id: Uuid::new_v4(),
        };
        assert_eq!(
            library_labels(folder, true, true),
            library_labels(folder, false, false)
        );
        let request = MenuTarget::Request {
            collection_id: Uuid::new_v4(),
            request_id: Uuid::new_v4(),
        };
        assert_eq!(
            library_labels(request, false, true),
            library_labels(request, false, false)
        );
        let collection = MenuTarget::Collection(Uuid::new_v4());
        assert_eq!(
            library_labels(collection, true, false),
            library_labels(collection, false, false)
        );
    }
}
