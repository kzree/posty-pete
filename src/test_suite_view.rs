use std::sync::Arc;

use domain::test_suite::{STANDALONE, SuiteKind, SuiteType, TestSuite};
use gpui::{
    Context, EventEmitter, InteractiveElement, IntoElement, ParentElement, Render, Role,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder as _,
};
use gpui_component::{
    ActiveTheme, IconName, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex, v_flex,
};
use uuid::Uuid;

use crate::ui::suite_icon::suite_icon;

pub enum TestSuiteViewEvent {
    Back,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    /// Test suites are still loading.
    Loading,
    Missing,
    Suite {
        suite: Arc<TestSuite>,
        /// `None` for a standalone suite.
        collection: Option<SharedString>,
    },
}

/// The `/tests/:id` page: one test suite.
pub struct TestSuiteView {
    id: Option<Uuid>,
    shown: Shown,
}

impl EventEmitter<TestSuiteViewEvent> for TestSuiteView {}

impl TestSuiteView {
    pub fn new() -> Self {
        Self {
            id: None,
            shown: Shown::Missing,
        }
    }

    pub fn show(&mut self, id: Uuid, shown: Shown, cx: &mut Context<Self>) {
        if self.id != Some(id) || self.shown != shown {
            self.id = Some(id);
            self.shown = shown;
            cx.notify();
        }
    }

    /// The suite shown, or last shown.
    pub fn id(&self) -> Option<Uuid> {
        self.id
    }

    fn render_message(
        &self,
        text: &'static str,
        back: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .id("test-suite-message")
            .role(Role::Group)
            .aria_label(text)
            .size_full()
            .items_start()
            .gap_2()
            .p_4()
            .when(back, |this| {
                this.child(
                    Button::new("test-suite-back")
                        .ghost()
                        .small()
                        .icon(IconName::ChevronLeft)
                        .label("Back")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(TestSuiteViewEvent::Back))),
                )
            })
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(text),
            )
    }

    fn render_suite(
        &self,
        suite: &TestSuite,
        collection: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let suite_type = suite.suite_type();
        let muted = cx.theme().muted_foreground;
        let location = match collection {
            Some(name) => SharedString::from(format!("Collection: {name}")),
            None => STANDALONE.into(),
        };
        v_flex()
            .id("test-suite-view")
            .role(Role::Group)
            .aria_label("Test suite")
            .size_full()
            .child(
                div()
                    .id("test-suite-heading")
                    .role(Role::Heading)
                    .aria_level(1)
                    .px_4()
                    .pt_4()
                    .pb_1()
                    .text_lg()
                    .font_semibold()
                    .truncate()
                    .child(suite.name.clone()),
            )
            .child(
                h_flex()
                    .px_4()
                    .gap_1p5()
                    .text_sm()
                    .text_color(muted)
                    .child(suite_icon(suite_type).small().text_color(muted))
                    .child(type_label(suite_type))
                    .child("·")
                    .child(div().min_w_0().truncate().child(location)),
            )
            .child(
                div()
                    .px_4()
                    .pt_4()
                    .text_sm()
                    .text_color(muted)
                    .child(contents(&suite.kind)),
            )
    }
}

fn type_label(suite_type: SuiteType) -> &'static str {
    match suite_type {
        SuiteType::Api => "API test suite",
        SuiteType::Load => "Load test",
    }
}

/// What the suite holds, until its editor shows it.
fn contents(kind: &SuiteKind) -> SharedString {
    let (count, one, many) = match kind {
        SuiteKind::Api(api) => (api.steps.len(), "step", "steps"),
        SuiteKind::Load(load) => (load.endpoints.len(), "endpoint", "endpoints"),
    };
    match count {
        0 => format!("No {many} yet."),
        1 => format!("1 {one}"),
        n => format!("{n} {many}"),
    }
    .into()
}

impl Render for TestSuiteView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.shown.clone() {
            Shown::Loading => self
                .render_message("Loading test suite…", false, cx)
                .into_any_element(),
            Shown::Missing => self
                .render_message("Test suite not found.", true, cx)
                .into_any_element(),
            Shown::Suite { suite, collection } => {
                self.render_suite(&suite, collection, cx).into_any_element()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use domain::test_suite::{ApiSuite, LoadEndpoint, LoadTest, RequestRef, Step};

    use super::*;

    fn request() -> RequestRef {
        RequestRef {
            collection_id: Uuid::new_v4(),
            request_id: Uuid::new_v4(),
        }
    }

    #[test]
    fn contents_count_steps_or_endpoints() {
        assert_eq!(contents(&SuiteKind::new(SuiteType::Api)), "No steps yet.");
        assert_eq!(
            contents(&SuiteKind::new(SuiteType::Load)),
            "No endpoints yet."
        );
        let api = SuiteKind::Api(ApiSuite {
            steps: vec![Step::new(request()), Step::new(request())],
            ..ApiSuite::default()
        });
        assert_eq!(contents(&api), "2 steps");
        let load = SuiteKind::Load(LoadTest {
            endpoints: vec![LoadEndpoint::new(request())],
            ..LoadTest::default()
        });
        assert_eq!(contents(&load), "1 endpoint");
    }
}
