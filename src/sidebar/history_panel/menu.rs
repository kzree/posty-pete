use domain::history::OpenMode;
use gpui::{Context, WeakEntity, Window};
use gpui_component::{
    list::ListState,
    menu::{PopupMenu, PopupMenuItem},
};

use super::{HistoryPanel, HistoryPanelEvent, delegate::HistoryDelegate};
use crate::{
    actions::{DeleteHistoryEntry, SendHistoryEntryAgain},
    ui::{
        clipboard::copy_with_notification,
        context_menu::{clear_right_click_on_dismiss, emit_item, update_item},
    },
};

/// Entry actions apply to the right-clicked row; a right-click on empty space
/// only offers "Clear history…".
pub(super) fn context_menu(
    panel: &WeakEntity<HistoryPanel>,
    list: &WeakEntity<ListState<HistoryDelegate>>,
    menu: PopupMenu,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(list_state) = list.upgrade() else {
        return menu;
    };
    let state = list_state.read(cx);
    let target = state.right_clicked_index().and_then(|ix| {
        let entry = state.delegate().entry(ix)?;
        Some((entry.id, entry.url.clone()))
    });
    let has_entries = !state.delegate().entries.is_empty();
    clear_right_click_on_dismiss(list, window, cx);
    menu_items(panel, list, target, has_entries)
        .into_iter()
        .fold(menu, PopupMenu::item)
}

fn menu_items(
    panel: &WeakEntity<HistoryPanel>,
    list: &WeakEntity<ListState<HistoryDelegate>>,
    target: Option<(i64, String)>,
    has_entries: bool,
) -> Vec<PopupMenuItem> {
    let mut items = target
        .map(|(id, url)| entry_items(panel, list, id, url))
        .unwrap_or_default();
    items.push(
        update_item("Clear history…", panel, |panel, window, cx| {
            panel.confirm_clear(window, cx)
        })
        .disabled(!has_entries),
    );
    items
}

fn entry_items(
    panel: &WeakEntity<HistoryPanel>,
    list: &WeakEntity<ListState<HistoryDelegate>>,
    id: i64,
    url: String,
) -> Vec<PopupMenuItem> {
    vec![
        open_item("Open", OpenMode::Load, id, panel, list),
        open_item("Send again", OpenMode::Send, id, panel, list),
        PopupMenuItem::new("Copy URL").on_click(move |_, window, cx| {
            copy_with_notification(url.clone(), "URL copied", window, cx);
        }),
        emit_item("Copy as cURL", panel, move || {
            HistoryPanelEvent::CopyAsCurl(id)
        }),
        PopupMenuItem::separator(),
        emit_item("Delete", panel, move || HistoryPanelEvent::Delete(id))
            .action(Box::new(DeleteHistoryEntry)),
    ]
}

fn open_item(
    label: &'static str,
    mode: OpenMode,
    id: i64,
    panel: &WeakEntity<HistoryPanel>,
    list: &WeakEntity<ListState<HistoryDelegate>>,
) -> PopupMenuItem {
    let (panel, list) = (panel.clone(), list.clone());
    let item = PopupMenuItem::new(label);
    let item = match mode {
        OpenMode::Send => item.action(Box::new(SendHistoryEntryAgain)),
        OpenMode::Load => item,
    };
    item.on_click(move |_, window, cx| {
        // Rows may have shifted since the menu opened.
        list.update(cx, |list, cx| {
            let ix = list.delegate().index_of(id);
            list.set_selected_index(ix, window, cx)
        })
        .ok();
        panel
            .update(cx, |_, cx| cx.emit(HistoryPanelEvent::Open { id, mode }))
            .ok();
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::context_menu::describe;

    fn labels(target: Option<(i64, String)>, has_entries: bool) -> Vec<String> {
        let (panel, list) = (WeakEntity::new_invalid(), WeakEntity::new_invalid());
        describe(&menu_items(&panel, &list, target, has_entries))
    }

    #[test]
    fn entry_menu_lists_entry_actions_then_clear() {
        assert_eq!(
            labels(Some((1, "https://example.com".into())), true),
            [
                "Open",
                "Send again [action]",
                "Copy URL",
                "Copy as cURL",
                "---",
                "Delete [action]",
                "Clear history…"
            ]
        );
    }

    #[test]
    fn empty_space_menu_only_offers_clear() {
        assert_eq!(labels(None, true), ["Clear history…"]);
        assert_eq!(labels(None, false), ["Clear history… (disabled)"]);
    }
}
