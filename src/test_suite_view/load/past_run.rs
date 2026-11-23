//! A saved load run, shown read-only through the live view once ended.

use domain::test_suite::LoadProgress;
use gpui::{AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement, Styled, div};
use gpui_component::scroll::ScrollableElement as _;

use super::live::{LoadPhase, render_progress};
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
                cx,
            ))
            .into_any_element()
    }
}
