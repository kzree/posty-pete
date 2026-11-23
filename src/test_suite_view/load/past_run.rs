//! A saved load run, shown read-only through the live view once ended.

use domain::{test_suite::LoadProgress, text::count_text};
use gpui::{
    AnyElement, App, Context, Div, InteractiveElement as _, IntoElement, ParentElement, Styled, div,
};
use gpui_component::{ActiveTheme, scroll::ScrollableElement as _};

use super::live::{LoadPhase, rate_text, render_progress};
use crate::test_suite_view::TestSuiteView;

impl TestSuiteView {
    pub(in crate::test_suite_view) fn render_load_past_run(
        &self,
        progress: &LoadProgress,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id("load-test-past-run")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .child(render_progress(
                progress,
                LoadPhase::of(progress, false),
                &self.load_results_scroll(),
                cx,
            ))
            .into_any_element()
    }
}

/// A listed load run's requests and rate: "1234 requests · 41.1 req/s".
pub(in crate::test_suite_view) fn run_headline(
    requests: u64,
    requests_per_second: f64,
    cx: &App,
) -> Div {
    div().text_color(cx.theme().muted_foreground).child(format!(
        "{} · {} req/s",
        count_text(requests, "request", "requests"),
        rate_text(requests_per_second)
    ))
}
