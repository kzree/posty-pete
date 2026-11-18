use std::sync::Arc;

use domain::{
    collection::Collection,
    request::HttpMethod,
    test_suite::{self, ReferenceProblem, RequestRef, TestSuite},
};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder as _,
};
use gpui_component::{
    ActiveTheme, Disableable, IconName, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex,
    scroll::ScrollableElement,
    v_flex,
};
use uuid::Uuid;

use super::{ApiPage, run::ShownRun};
use crate::test_suite_view::{
    TestSuiteView,
    request_picker::{PickerText, RequestItem, open_request_picker, request_items},
};
use crate::ui::rename_dialog::open_rename_dialog;
pub(super) use row::render_past_row;
use row::render_row;

mod row;

const DELETED_REQUEST: &str = "Deleted request";

/// What a step row shows.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::test_suite_view) struct StepRow {
    pub(in crate::test_suite_view) id: Uuid,
    pub(in crate::test_suite_view) request: RequestRef,
    pub(in crate::test_suite_view) enabled: bool,
    pub(in crate::test_suite_view) name: SharedString,
    /// `None` when the request is gone.
    pub(in crate::test_suite_view) method: Option<HttpMethod>,
    /// The collection and folders holding the request.
    pub(in crate::test_suite_view) location: Option<SharedString>,
    pub(in crate::test_suite_view) checks: usize,
    pub(in crate::test_suite_view) problem: Option<ReferenceProblem>,
}

/// The suite's steps as rows, in order; empty for a load test.
pub(in crate::test_suite_view) fn step_rows(
    suite: &TestSuite,
    collections: &[Arc<Collection>],
) -> Vec<StepRow> {
    let Some(api) = suite.api() else {
        return Vec::new();
    };
    let broken = test_suite::references(suite, collections);
    api.steps
        .iter()
        .map(|step| {
            let found = step.request.find(collections);
            let location = found.and_then(|(collection, saved)| {
                collection
                    .request_paths()
                    .into_iter()
                    .find(|(s, _)| s.id == saved.id)
                    .map(|(_, path)| SharedString::from(path))
            });
            let request_name = found.map(|(_, saved)| saved.name.as_str());
            let name = step
                .name
                .as_deref()
                .or(request_name)
                .unwrap_or(DELETED_REQUEST);
            StepRow {
                id: step.id,
                request: step.request,
                enabled: step.enabled,
                name: SharedString::from(name.to_string()),
                method: found.map(|(_, saved)| saved.request.method),
                location,
                checks: step.checks.len(),
                problem: broken.iter().find(|b| b.id == step.id).map(|b| b.problem),
            }
        })
        .collect()
}

/// The name to store for a step renamed to `input`: `None`, showing the
/// request's name, when it's that name.
pub(in crate::test_suite_view) fn step_name(
    input: &str,
    request_name: Option<&str>,
) -> Option<String> {
    let name = input.trim();
    (!name.is_empty() && Some(name) != request_name).then(|| name.to_string())
}

impl TestSuiteView {
    /// Adds a step and selects it.
    pub fn add_step(&mut self, request: RequestRef, cx: &mut Context<Self>) {
        let mut added = None;
        self.commit(cx, |suite| {
            added = test_suite::add_step(suite, request);
            added.is_some()
        });
        if let Some(page) = self.body.api_mut().filter(|_| added.is_some()) {
            page.selected_step = added;
        }
    }

    pub fn remove_step(&mut self, step_id: Uuid, cx: &mut Context<Self>) {
        self.commit(cx, |suite| test_suite::remove_step(suite, step_id));
    }

    pub fn move_step(&mut self, step_id: Uuid, to: usize, cx: &mut Context<Self>) {
        self.commit(cx, |suite| test_suite::move_step(suite, step_id, to));
    }

    pub fn set_step_enabled(&mut self, step_id: Uuid, enabled: bool, cx: &mut Context<Self>) {
        self.commit(cx, |suite| {
            test_suite::set_step_enabled(suite, step_id, enabled)
        });
    }

    pub fn rename_step(&mut self, step_id: Uuid, name: &str, cx: &mut Context<Self>) {
        let request_name = self.row(step_id).and_then(|row| {
            row.request
                .find(&self.collections)
                .map(|(_, saved)| saved.name.clone())
        });
        let name = step_name(name, request_name.as_deref());
        self.commit(cx, |suite| test_suite::rename_step(suite, step_id, name));
    }

    pub fn duplicate_step(&mut self, step_id: Uuid, cx: &mut Context<Self>) {
        self.commit(cx, |suite| {
            test_suite::duplicate_step(suite, step_id).is_some()
        });
    }

    pub fn set_step_request(&mut self, step_id: Uuid, request: RequestRef, cx: &mut Context<Self>) {
        self.commit(cx, |suite| {
            test_suite::set_step_request(suite, step_id, request)
        });
    }

    fn rows(&self) -> Vec<StepRow> {
        self.draft
            .as_ref()
            .map(|suite| step_rows(suite, &self.collections))
            .unwrap_or_default()
    }

    pub(in crate::test_suite_view) fn row(&self, step_id: Uuid) -> Option<StepRow> {
        self.rows().into_iter().find(|row| row.id == step_id)
    }

    fn step_index(&self, step_id: Uuid) -> Option<usize> {
        self.rows().iter().position(|row| row.id == step_id)
    }

    /// Moves the step up (`-1`) or down (`1`) one place.
    fn nudge_step(&mut self, step_id: Uuid, by: isize, cx: &mut Context<Self>) {
        if let Some(to) = self
            .step_index(step_id)
            .and_then(|index| index.checked_add_signed(by))
        {
            self.move_step(step_id, to, cx);
        }
    }

    /// The requests a step can use: the suite's collection's, or every
    /// collection's for a standalone suite.
    fn pickable_requests(&self) -> Vec<RequestItem> {
        let only = self.draft.as_ref().and_then(|suite| suite.collection_id);
        request_items(&self.collections, only)
    }

    fn pick_new_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        open_request_picker(
            PickerText {
                title: "Add step".into(),
                description: None,
                confirm: "Add",
            },
            self.pickable_requests(),
            None,
            move |request, _, cx| {
                view.update(cx, |view, cx| view.add_step(request, cx)).ok();
            },
            window,
            cx,
        );
    }

    fn pick_step_request(&mut self, step_id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.row(step_id) else {
            return;
        };
        let view = cx.weak_entity();
        open_request_picker(
            PickerText {
                title: "Choose request".into(),
                description: Some(
                    format!("“{}” keeps its checks and extractions.", row.name).into(),
                ),
                confirm: "Use request",
            },
            self.pickable_requests(),
            Some(row.request),
            move |request, _, cx| {
                view.update(cx, |view, cx| view.set_step_request(step_id, request, cx))
                    .ok();
            },
            window,
            cx,
        );
    }

    fn start_rename_step(&mut self, step_id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.row(step_id) else {
            return;
        };
        let view = cx.weak_entity();
        open_rename_dialog(
            "Rename step",
            row.name,
            "Save",
            move |name, _, cx| {
                view.update(cx, |view, cx| view.rename_step(step_id, &name, cx))
                    .ok();
            },
            window,
            cx,
        );
    }

    pub(in crate::test_suite_view) fn render_steps(
        &self,
        suite: &TestSuite,
        page: &ApiPage,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rows = step_rows(suite, &self.collections);
        let can_add = !self.pickable_requests().is_empty();
        let view = cx.weak_entity();
        let count = rows.len();
        let run = page.shown_run();
        let rows = rows
            .into_iter()
            .enumerate()
            .map(|(index, row)| {
                let selected = page.selected_step == Some(row.id);
                let progress = run.progress(row.id);
                render_row(index, count, row, selected, progress, &view, cx)
            })
            .collect();
        let actions = [
            Button::new("test-suite-generate-steps")
                .ghost()
                .small()
                .label("Generate steps…")
                .disabled(!can_add)
                .when(!can_add, |this| this.tooltip(no_requests_hint(suite)))
                .on_click(cx.listener(|this, _, window, cx| this.open_generate_dialog(window, cx))),
            Button::new("test-suite-add-step")
                .outline()
                .small()
                .icon(IconName::Plus)
                .label("Add step")
                .disabled(!can_add)
                .when(!can_add, |this| this.tooltip(no_requests_hint(suite)))
                .on_click(cx.listener(|this, _, window, cx| this.pick_new_step(window, cx))),
        ];
        self.render_steps_list(
            run,
            rows,
            actions.map(IntoElement::into_any_element).into(),
            "No steps yet. Each step sends a saved request and checks its response.",
            cx,
        )
    }

    /// The steps heading with the iteration switcher and `actions`, above
    /// `rows`, or `empty` without any.
    pub(in crate::test_suite_view) fn render_steps_list(
        &self,
        run: ShownRun,
        rows: Vec<AnyElement>,
        actions: Vec<AnyElement>,
        empty: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let list = if rows.is_empty() {
            div()
                .py_2()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(empty)
                .into_any_element()
        } else {
            v_flex()
                .id("test-suite-steps")
                .role(Role::List)
                .aria_label("Steps")
                .children(rows)
                .into_any_element()
        };
        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .px_4()
            .pt_2()
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .id("test-suite-steps-heading")
                            .role(Role::Heading)
                            .aria_level(2)
                            .text_sm()
                            .font_semibold()
                            .child("Steps"),
                    )
                    .children(run.switcher(cx))
                    .child(div().flex_1())
                    .children(actions),
            )
            .child(div().flex_1().min_h_0().overflow_y_scrollbar().child(list))
            .into_any_element()
    }
}

fn no_requests_hint(suite: &TestSuite) -> &'static str {
    match suite.collection_id {
        Some(_) => "This collection has no saved requests",
        None => "There are no saved requests",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_name_is_cleared_when_it_matches_the_request() {
        assert_eq!(
            step_name("  Login ", Some("Get token")),
            Some("Login".into())
        );
        assert_eq!(step_name("Get token", Some("Get token")), None);
        assert_eq!(step_name("   ", Some("Get token")), None);
        assert_eq!(step_name("Login", None), Some("Login".into()));
    }
}
