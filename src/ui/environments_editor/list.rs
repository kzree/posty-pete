use std::sync::Arc;

use gpui::{
    AnyElement, Context, IntoElement, ParentElement, Styled, WeakEntity, Window, div, prelude::*,
    px,
};
use gpui_component::{
    ActiveTheme, IconName, Sizable,
    button::{Button, ButtonVariants},
    list::ListItem,
    menu::{ContextMenuExt, PopupMenu, PopupMenuItem},
    scroll::ScrollableElement,
    tooltip::Tooltip,
    v_flex,
};
use uuid::Uuid;

use domain::{collection::Collection, environment::Environment};

use super::{EnvironmentsEditor, EnvironmentsEditorEvent, delete_message};
use crate::ui::{confirm_dialog::open_confirm_dialog, rename_dialog::open_rename_dialog};

/// The environments an [`EnvironmentsEditor`] shows, shared with their owner
/// rather than copied.
#[derive(Clone)]
pub enum EnvironmentList {
    None,
    /// A collection's environments.
    Collection(Arc<Collection>),
    Shared(Vec<Arc<Environment>>),
}

impl EnvironmentList {
    pub(super) fn iter(&self) -> impl Iterator<Item = &Environment> {
        let (owned, shared): (&[Environment], &[Arc<Environment>]) = match self {
            Self::None => (&[], &[]),
            Self::Collection(collection) => (&collection.environments, &[]),
            Self::Shared(environments) => (&[], environments),
        };
        owned.iter().chain(shared.iter().map(|env| &**env))
    }

    pub(super) fn find(&self, id: Uuid) -> Option<&Environment> {
        self.iter().find(|env| env.id == id)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.iter().next().is_none()
    }

    /// Whether both hold the same environments. Shared environments are
    /// compared by pointer: while one is held here, a change copies it.
    /// A collection's are compared by value unless it's the same snapshot.
    pub(super) fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::None, Self::None) => true,
            (Self::Collection(a), Self::Collection(b)) => {
                Arc::ptr_eq(a, b) || a.environments == b.environments
            }
            (Self::Shared(a), Self::Shared(b)) => same_arcs(a, b),
            _ => self.is_empty() && other.is_empty(),
        }
    }
}

pub(super) fn same_arcs(a: &[Arc<Environment>], b: &[Arc<Environment>]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Arc::ptr_eq(a, b))
}

impl EnvironmentsEditor {
    fn rename(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(environment) = self.environments.find(id) else {
            return;
        };
        let view = cx.weak_entity();
        open_rename_dialog(
            "Rename environment",
            environment.name.clone(),
            "Save",
            move |name, _, cx| {
                view.update(cx, |_, cx| {
                    cx.emit(EnvironmentsEditorEvent::Rename { id, name })
                })
                .ok();
            },
            window,
            cx,
        );
    }

    fn delete(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(environment) = self.environments.find(id) else {
            return;
        };
        let linked = self.linked.get(&id).copied().unwrap_or(0);
        let view = cx.weak_entity();
        open_confirm_dialog(
            "Delete environment?",
            delete_message(&environment.name, linked),
            "Delete",
            move |_, cx| {
                view.update(cx, |_, cx| cx.emit(EnvironmentsEditorEvent::Delete(id)))
                    .ok();
            },
            window,
            cx,
        );
    }

    pub(super) fn render_empty(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .max_w(px(480.))
            .items_start()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.options.empty_text),
            )
            .child(
                Button::new("environment-add")
                    .outline()
                    .small()
                    .icon(IconName::Plus)
                    .label("Add environment")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(EnvironmentsEditorEvent::Add))),
            )
    }

    pub(super) fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        let rows: Vec<_> = self
            .environments
            .iter()
            .map(|environment| self.render_row(environment, view.clone(), cx))
            .collect();
        v_flex()
            .w(px(200.))
            .flex_none()
            .h_full()
            .gap_1()
            .child(
                Button::new("environment-new")
                    .ghost()
                    .small()
                    .icon(IconName::Plus)
                    .label("New environment")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(EnvironmentsEditorEvent::Add))),
            )
            .child(
                v_flex()
                    .id("environment-list")
                    .role(gpui::Role::List)
                    .aria_label("Environments")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .children(rows),
            )
    }

    fn render_row(
        &self,
        environment: &Environment,
        view: WeakEntity<Self>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = environment.id;
        let usable = self.options.usable;
        let active = usable && self.active == Some(id);
        let name = environment.name.clone();
        let base = self
            .base_of(environment)
            .map(|(options, base)| format!("{} › {}", options.group, base.name));
        let mut label = name.clone();
        if active {
            label.push_str(", active");
        }
        if let Some(base) = &base {
            label.push_str(&format!(", based on {base}"));
        }
        ListItem::new(id)
            .rounded(cx.theme().radius)
            .text_sm()
            .selected(self.selected == Some(id))
            .when(usable, |item| item.check_icon(IconName::Check))
            .confirmed(active)
            .accessibility_label(label)
            .child(row_label(name, base, cx))
            .on_click(cx.listener(move |this, _, window, cx| this.select(id, window, cx)))
            .context_menu(move |menu, _, _| {
                let menu = if usable {
                    use_items(&view, id, active, menu)
                } else {
                    menu
                };
                edit_items(&view, id, menu)
            })
            .into_any_element()
    }
}

fn use_items(
    view: &WeakEntity<EnvironmentsEditor>,
    id: Uuid,
    active: bool,
    menu: PopupMenu,
) -> PopupMenu {
    let (label, use_id) = if active {
        ("Stop using environment", None)
    } else {
        ("Use environment", Some(id))
    };
    let view = view.clone();
    menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
        view.update(cx, |_, cx| cx.emit(EnvironmentsEditorEvent::Use(use_id)))
            .ok();
    }))
    .separator()
}

fn edit_items(view: &WeakEntity<EnvironmentsEditor>, id: Uuid, menu: PopupMenu) -> PopupMenu {
    let (rename_view, duplicate_view, delete_view) = (view.clone(), view.clone(), view.clone());
    menu.item(
        PopupMenuItem::new("Rename…").on_click(move |_, window, cx| {
            rename_view
                .update(cx, |this, cx| this.rename(id, window, cx))
                .ok();
        }),
    )
    .item(PopupMenuItem::new("Duplicate").on_click(move |_, _, cx| {
        duplicate_view
            .update(cx, |_, cx| cx.emit(EnvironmentsEditorEvent::Duplicate(id)))
            .ok();
    }))
    .item(
        PopupMenuItem::new("Delete…").on_click(move |_, window, cx| {
            delete_view
                .update(cx, |this, cx| this.delete(id, window, cx))
                .ok();
        }),
    )
}

/// The list row's name, with what it's based on, if anything, below it.
fn row_label(
    name: String,
    base: Option<String>,
    cx: &mut Context<EnvironmentsEditor>,
) -> impl IntoElement {
    let base = base.map(|base| {
        let tooltip = format!("Based on {base}");
        div()
            .id("environment-base-marker")
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .truncate()
            .child(base)
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
    });
    v_flex()
        .min_w_0()
        .child(div().truncate().child(name))
        .children(base)
}

#[cfg(test)]
mod tests {
    use super::*;

    use domain::{collection, environment};

    use crate::ui::environments_editor::tests::{collections, current, environments, variable};

    #[test]
    fn editing_an_unrelated_request_keeps_the_environments() {
        let (mut collections, shown, id, _) = collections();
        assert!(collection::modify(&mut collections, id, |collection| {
            collection.items.clear();
            true
        }));
        assert!(shown.same(&current(&collections)));
    }

    #[test]
    fn an_environment_change_is_a_change() {
        let (mut collections, shown, id, environment_id) = collections();
        assert!(collection::set_environment_variables(
            &mut collections,
            id,
            environment_id,
            vec![variable("host", "example.com")],
        ));
        assert!(!shown.same(&current(&collections)));
    }

    #[test]
    fn shared_environments_compare_by_pointer() {
        let (shown, first, _) = environments();
        let EnvironmentList::Shared(mut stored) = shown.clone() else {
            unreachable!()
        };
        assert!(shown.same(&EnvironmentList::Shared(stored.clone())));
        assert!(environment::set_variables(
            &mut stored,
            first,
            vec![variable("host", "example.com")],
        ));
        assert!(!shown.same(&EnvironmentList::Shared(stored.clone())));
        stored.pop();
        assert!(!shown.same(&EnvironmentList::Shared(stored)));
    }

    #[test]
    fn no_environments_are_the_same_wherever_they_come_from() {
        assert!(EnvironmentList::None.same(&EnvironmentList::Shared(Vec::new())));
        let (_, shown, ..) = collections();
        assert!(!EnvironmentList::None.same(&shown));
    }
}
