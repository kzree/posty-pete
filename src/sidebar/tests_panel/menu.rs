use domain::test_suite::SuiteType;
use gpui::{Context, WeakEntity, Window};
use gpui_component::{
    list::ListState,
    menu::{PopupMenu, PopupMenuItem},
};
use uuid::Uuid;

use super::{TestsPanel, TestsPanelEvent, delegate::TestsDelegate, groups::Row};
use crate::{
    collections::LoadState,
    ui::{
        confirm_dialog::open_confirm_dialog,
        context_menu::{clear_right_click_on_dismiss, emit_item, update_item},
        rename_dialog::open_rename_dialog,
        suite_icon::suite_icon,
    },
};

pub(super) fn new_label(suite_type: SuiteType) -> &'static str {
    match suite_type {
        SuiteType::Api => "New API test suite",
        SuiteType::Load => "New load test",
    }
}

impl TestsPanel {
    pub(super) fn rename(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.list.read(cx).delegate().suite_name(id) else {
            return;
        };
        let panel = cx.weak_entity();
        open_rename_dialog(
            "Rename test suite",
            name,
            "Save",
            move |name, _, cx| {
                panel
                    .update(cx, |_, cx| cx.emit(TestsPanelEvent::Rename { id, name }))
                    .ok();
            },
            window,
            cx,
        );
    }

    /// Does nothing while suites are loading.
    pub(super) fn delete(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let delegate = self.list.read(cx).delegate();
        if delegate.load_state == LoadState::Loading {
            return;
        }
        let Some(name) = delegate.suite_name(id) else {
            return;
        };
        let panel = cx.weak_entity();
        open_confirm_dialog(
            "Delete test suite?",
            format!("“{name}” will be deleted. This can't be undone."),
            "Delete",
            move |_, cx| {
                panel
                    .update(cx, |_, cx| cx.emit(TestsPanelEvent::Delete(id)))
                    .ok();
            },
            window,
            cx,
        );
    }
}

pub(super) fn context_menu(
    panel: &WeakEntity<TestsPanel>,
    list: &WeakEntity<ListState<TestsDelegate>>,
    menu: PopupMenu,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(list_state) = list.upgrade() else {
        return menu;
    };
    let state = list_state.read(cx);
    let delegate = state.delegate();
    let Some(row) = state.right_clicked_index().and_then(|ix| delegate.row(ix)) else {
        return menu;
    };
    let items = match row {
        Row::Group { id, .. } => group_items(panel, id.collection_id()),
        Row::Suite { id, .. } => suite_items(panel, *id, delegate.load_state),
    };
    clear_right_click_on_dismiss(list, window, cx);
    items.into_iter().fold(menu, PopupMenu::item)
}

/// "New API test suite" and "New load test", in `collection_id` or standalone.
pub(super) fn create_items(
    panel: &WeakEntity<TestsPanel>,
    collection_id: Option<Uuid>,
) -> Vec<PopupMenuItem> {
    [SuiteType::Api, SuiteType::Load]
        .into_iter()
        .map(|suite_type| {
            update_item(new_label(suite_type), panel, move |panel, _, cx| {
                panel.create(suite_type, collection_id, cx)
            })
            .icon(suite_icon(suite_type))
        })
        .collect()
}

/// A group's items: [`create_items`], and for a collection, generating a
/// suite from its requests.
fn group_items(panel: &WeakEntity<TestsPanel>, collection_id: Option<Uuid>) -> Vec<PopupMenuItem> {
    let mut items = create_items(panel, collection_id);
    if let Some(collection_id) = collection_id {
        items.push(PopupMenuItem::separator());
        items.push(update_item(GENERATE_LABEL, panel, move |panel, _, cx| {
            panel.generate(collection_id, cx)
        }));
    }
    items
}

pub(super) const GENERATE_LABEL: &str = "Generate API test suite";

fn suite_items(
    panel: &WeakEntity<TestsPanel>,
    id: Uuid,
    load_state: LoadState,
) -> Vec<PopupMenuItem> {
    vec![
        update_item("Rename…", panel, move |panel, window, cx| {
            panel.rename(id, window, cx)
        }),
        emit_item("Duplicate", panel, move || TestsPanelEvent::Duplicate(id)),
        update_item("Delete…", panel, move |panel, window, cx| {
            panel.delete(id, window, cx)
        })
        .disabled(load_state == LoadState::Loading),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::context_menu::describe;

    #[test]
    fn group_menu_creates_both_types() {
        let panel = WeakEntity::new_invalid();
        assert_eq!(
            describe(&create_items(&panel, Some(Uuid::new_v4()))),
            ["New API test suite", "New load test"]
        );
    }

    #[test]
    fn collection_groups_also_generate_a_suite() {
        let panel = WeakEntity::new_invalid();
        assert_eq!(
            describe(&group_items(&panel, Some(Uuid::new_v4()))),
            [
                "New API test suite",
                "New load test",
                "---",
                "Generate API test suite"
            ]
        );
        assert_eq!(
            describe(&group_items(&panel, None)),
            ["New API test suite", "New load test"]
        );
    }

    #[test]
    fn delete_is_disabled_while_loading() {
        let (panel, id) = (WeakEntity::new_invalid(), Uuid::new_v4());
        assert_eq!(
            describe(&suite_items(&panel, id, LoadState::Loaded)),
            ["Rename…", "Duplicate", "Delete…"]
        );
        assert_eq!(
            describe(&suite_items(&panel, id, LoadState::Loading)),
            ["Rename…", "Duplicate", "Delete… (disabled)"]
        );
    }
}
