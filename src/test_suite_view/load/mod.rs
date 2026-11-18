//! A load test's page below the shared header; a placeholder until its
//! editor and live view arrive.

use domain::test_suite::TestSuite;
use gpui::{AnyElement, App, IntoElement, ParentElement, SharedString, Styled, div};
use gpui_component::ActiveTheme;

pub(super) struct LoadPage;

impl LoadPage {
    pub(super) const RUN_DISABLED: &str = "Running load tests comes in a later version";

    pub(super) fn render(&self, suite: &TestSuite, cx: &App) -> AnyElement {
        let count = suite.load().map_or(0, |load| load.endpoints.len());
        div()
            .px_4()
            .pt_4()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(endpoint_count(count))
            .into_any_element()
    }
}

/// What a load test holds, until its editor shows it.
fn endpoint_count(count: usize) -> SharedString {
    match count {
        0 => "No endpoints yet.".into(),
        1 => "1 endpoint".into(),
        n => format!("{n} endpoints").into(),
    }
}
