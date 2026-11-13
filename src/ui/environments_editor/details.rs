use gpui::{Context, IntoElement, ParentElement, Styled, WeakEntity, div, prelude::*, px};
use gpui_component::{
    ActiveTheme, Sizable,
    button::Button,
    h_flex,
    menu::{DropdownMenu, PopupMenu, PopupMenuItem},
    scroll::ScrollableElement,
    tab::TabBar,
    v_flex,
};
use uuid::Uuid;

use domain::environment::{self, Environment};

use super::{BaseOptions, EnvironmentList, EnvironmentsEditor, EnvironmentsEditorEvent};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Pane {
    Variables,
    Authorization,
}

impl Pane {
    const ALL: [Pane; 2] = [Self::Variables, Self::Authorization];

    fn label(self) -> &'static str {
        match self {
            Self::Variables => "Variables",
            Self::Authorization => "Authorization",
        }
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|pane| *pane == self).unwrap_or(0)
    }
}

impl EnvironmentsEditor {
    pub(super) fn render_details(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.selected.and_then(|id| self.environments.find(id));
        let base_select = selected
            .zip(self.options.bases)
            .map(|(environment, options)| {
                self.render_base_select(environment, options, cx)
                    .into_any_element()
            });
        let tabs = TabBar::new("environment-pane")
            .segmented()
            .small()
            .selected_index(self.pane.index())
            .on_click(cx.listener(|this, ix: &usize, _, cx| this.select_pane(Pane::ALL[*ix], cx)))
            .children(Pane::ALL.map(Pane::label));
        let (hint, content) = match self.pane {
            Pane::Variables => (
                self.options.hint,
                self.render_variables(selected, cx).into_any_element(),
            ),
            Pane::Authorization => (
                self.options.auth_hint,
                self.render_auth(selected, cx).into_any_element(),
            ),
        };
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .gap_2()
            .child(h_flex().child(tabs))
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(hint),
            )
            .children(base_select)
            .child(content)
    }

    fn render_variables(
        &self,
        selected: Option<&Environment>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let inherited = selected
            .and(self.inherited.as_ref())
            .map(|inherited| self.render_inherited(inherited, cx).into_any_element());
        v_flex()
            .id("environment-variables")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .child(self.variables.editor().clone())
            .children(inherited)
    }

    fn render_auth(
        &self,
        selected: Option<&Environment>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let own = self.auth.editor().read(cx).auth(cx);
        let overridden = selected
            .and_then(|environment| self.base_of(environment))
            .filter(|_| !own.is_inherit())
            .and_then(|(_, base)| environment::base_auth_note(&own, base));
        v_flex()
            .id("environment-auth")
            .flex_1()
            .min_h_0()
            .gap_3()
            .overflow_y_scrollbar()
            .children(overridden.map(|note| {
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(note)
            }))
            .child(self.auth.editor().clone())
    }

    fn render_base_select(
        &self,
        environment: &Environment,
        options: BaseOptions,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = environment.id;
        let base = self.base_of(environment).map(|(_, base)| base);
        let label = base.map_or("None".to_string(), |base| base.name.clone());
        let base = base.map(|base| base.id);
        let choices: Vec<_> = self
            .bases
            .iter()
            .map(|env| (env.id, env.name.clone()))
            .collect();
        let view = cx.weak_entity();
        h_flex().gap_2().text_sm().child("Based on").child(
            Button::new("environment-base")
                .outline()
                .small()
                .label(label.clone())
                .dropdown_caret(true)
                .max_w(px(240.))
                .accessibility_label(format!("Based on: {label}"))
                .dropdown_menu(move |menu: PopupMenu, _, _| {
                    base_items(&view, id, base, &choices, options, menu)
                }),
        )
    }
}

fn base_items(
    view: &WeakEntity<EnvironmentsEditor>,
    id: Uuid,
    current: Option<Uuid>,
    choices: &[(Uuid, String)],
    options: BaseOptions,
    menu: PopupMenu,
) -> PopupMenu {
    let choose = |label: String, base: Option<Uuid>| {
        let view = view.clone();
        PopupMenuItem::new(label)
            .checked(current == base)
            .on_click(move |_, _, cx| {
                view.update(cx, |_, cx| {
                    cx.emit(EnvironmentsEditorEvent::BaseChanged { id, base })
                })
                .ok();
            })
    };
    let menu = menu
        .max_w(px(360.))
        .scrollable(true)
        .item(choose("None".to_string(), None));
    let menu = choices.iter().fold(menu, |menu, (base, name)| {
        menu.item(choose(name.clone(), Some(*base)))
    });
    let view = view.clone();
    menu.separator().item(
        PopupMenuItem::new(options.manage_label).on_click(move |_, _, cx| {
            view.update(cx, |_, cx| {
                cx.emit(EnvironmentsEditorEvent::ManageBases(current))
            })
            .ok();
        }),
    )
}

/// The environment to show: `current` if it still exists, else the active
/// one, else the first.
pub(super) fn environment_to_select(
    environments: &EnvironmentList,
    current: Option<Uuid>,
    active: Option<Uuid>,
) -> Option<Uuid> {
    let exists = |id: &Uuid| environments.find(*id).is_some();
    current
        .filter(exists)
        .or(active.filter(exists))
        .or_else(|| environments.iter().next().map(|env| env.id))
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::ui::environments_editor::tests::{environments, variable};

    #[test]
    fn the_selection_survives_an_environment_change() {
        let (shown, first, second) = environments();
        let EnvironmentList::Shared(mut stored) = shown else {
            unreachable!()
        };
        assert!(environment::set_variables(
            &mut stored,
            second,
            vec![variable("host", "example.com")],
        ));
        let next = EnvironmentList::Shared(stored);
        assert_eq!(
            environment_to_select(&next, Some(second), Some(first)),
            Some(second)
        );
    }

    #[test]
    fn keeps_the_current_environment() {
        let (environments, first, second) = environments();
        assert_eq!(
            environment_to_select(&environments, Some(second), Some(first)),
            Some(second)
        );
    }

    #[test]
    fn falls_back_to_the_active_then_the_first_environment() {
        let (environments, first, second) = environments();
        let gone = Some(Uuid::new_v4());
        assert_eq!(
            environment_to_select(&environments, gone, Some(second)),
            Some(second)
        );
        assert_eq!(
            environment_to_select(&environments, gone, gone),
            Some(first)
        );
        assert_eq!(
            environment_to_select(&environments, None, None),
            Some(first)
        );
    }

    #[test]
    fn selects_nothing_without_environments() {
        assert_eq!(
            environment_to_select(&EnvironmentList::None, None, None),
            None
        );
    }
}
