use gpui::{Context, DismissEvent, EventEmitter, SharedString, WeakEntity, Window};
use gpui_component::{
    list::{ListDelegate, ListState},
    menu::{PopupMenu, PopupMenuItem},
};

/// A menu item that makes `entity` emit `event()` when clicked.
pub fn emit_item<T, E>(
    label: impl Into<SharedString>,
    entity: &WeakEntity<T>,
    event: impl Fn() -> E + 'static,
) -> PopupMenuItem
where
    T: EventEmitter<E>,
    E: 'static,
{
    let entity = entity.clone();
    PopupMenuItem::new(label).on_click(move |_, _, cx| {
        entity.update(cx, |_, cx| cx.emit(event())).ok();
    })
}

/// A menu item that calls `f` on `entity` when clicked.
pub fn update_item<T: 'static>(
    label: impl Into<SharedString>,
    entity: &WeakEntity<T>,
    f: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
) -> PopupMenuItem {
    let entity = entity.clone();
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        entity.update(cx, |this, cx| f(this, window, cx)).ok();
    })
}

/// The list outlines the right-clicked row until this is reset.
pub fn clear_right_click_on_dismiss<D: ListDelegate>(
    list: &WeakEntity<ListState<D>>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) {
    let menu_entity = cx.entity();
    window
        .subscribe(&menu_entity, cx, {
            let list = list.clone();
            move |_, _: &DismissEvent, window, cx| {
                list.update(cx, |list, cx| {
                    list.set_right_clicked_index(None, window, cx)
                })
                .ok();
            }
        })
        .detach();
}

/// One line per item: its label, " (disabled)" and " [action]" when set, and
/// "---" for separators.
#[cfg(test)]
pub fn describe(items: &[PopupMenuItem]) -> Vec<String> {
    items
        .iter()
        .map(|item| match item {
            PopupMenuItem::Separator => "---".to_string(),
            PopupMenuItem::Item {
                label,
                disabled,
                action,
                ..
            } => format!(
                "{label}{}{}",
                if *disabled { " (disabled)" } else { "" },
                if action.is_some() { " [action]" } else { "" }
            ),
            _ => "<other>".to_string(),
        })
        .collect()
}
