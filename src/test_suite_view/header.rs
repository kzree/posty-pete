use std::collections::HashMap;

use domain::{
    environment_menu::{EnvironmentChoice, EnvironmentMenu, MenuScope},
    environment_selection::{DraftSource, EnvironmentSelection},
    test_suite::{STANDALONE, TestSuite},
};
use gpui::{Context, IntoElement, ParentElement, Rems, SharedString, Styled, div, px, rems};
use gpui_component::{
    ActiveTheme, Disableable, IconName, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    input::Input,
    v_flex,
};

use super::{TestSuiteView, TestSuiteViewEvent, type_label};
use crate::ui::{
    environment_picker::{EnvironmentPicker, EnvironmentPickerAction},
    suite_icon::suite_icon,
};

const PICKER_MAX_WIDTH: Rems = rems(11.);

impl TestSuiteView {
    pub(super) fn render_header(
        &self,
        suite: &TestSuite,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let suite_type = suite.suite_type();
        let muted = cx.theme().muted_foreground;
        let location = match self.suite_collection() {
            Some(collection) => SharedString::from(format!("Collection: {}", collection.name)),
            None => STANDALONE.into(),
        };
        v_flex()
            .px_4()
            .pt_4()
            .pb_2()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .max_w(px(480.))
                            .child(Input::new(&self.name).aria_label("Name")),
                    )
                    .child(div().flex_1())
                    .children(self.environment_picker(cx))
                    .child(
                        Button::new("test-suite-run")
                            .primary()
                            .small()
                            .icon(IconName::Play)
                            .label("Run")
                            .tooltip("Running suites comes in a later version")
                            .disabled(true),
                    ),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .text_sm()
                    .text_color(muted)
                    .child(suite_icon(suite_type).small().text_color(muted))
                    .child(type_label(suite_type))
                    .child("·")
                    .child(div().min_w_0().truncate().child(location)),
            )
    }

    /// Only collection suites pick an environment; standalone steps use
    /// their own collections' active environments.
    fn environment_picker(&self, cx: &mut Context<Self>) -> Option<EnvironmentPicker> {
        let collection = self.suite_collection()?;
        let chosen = self.chosen_environment(collection);
        let active = chosen
            .map(|id| (collection.id, id))
            .into_iter()
            .collect::<HashMap<_, _>>();
        let selection = EnvironmentSelection::new(active, DraftSource::None);
        let menu = EnvironmentMenu::new(
            MenuScope::Collection(collection.id),
            &selection,
            &self.collections,
            &self.shared,
        )?;
        let view = cx.weak_entity();
        Some(EnvironmentPicker::new(
            menu,
            PICKER_MAX_WIDTH,
            move |action, _, cx| {
                let action = *action;
                view.update(cx, |view, cx| view.on_environment_action(action, cx))
                    .ok();
            },
        ))
    }

    fn on_environment_action(&mut self, action: EnvironmentPickerAction, cx: &mut Context<Self>) {
        match action {
            EnvironmentPickerAction::Choose(EnvironmentChoice::None) => {
                self.choose_environment(None, cx)
            }
            EnvironmentPickerAction::Choose(EnvironmentChoice::Environment {
                environment_id,
                ..
            }) => self.choose_environment(Some(environment_id), cx),
            EnvironmentPickerAction::Choose(EnvironmentChoice::Shared(_)) => {}
            EnvironmentPickerAction::Manage(id) => {
                cx.emit(TestSuiteViewEvent::ManageEnvironments(id))
            }
            EnvironmentPickerAction::ManageShared(id) => {
                cx.emit(TestSuiteViewEvent::ManageSharedEnvironments(id))
            }
        }
    }
}
