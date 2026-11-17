use std::sync::Arc;

use domain::{
    collection::Collection,
    request::HttpMethod,
    test_suite::{self, ReferenceProblem, RequestRef, SuiteKind, TestSuite},
};
use gpui::{
    AnyElement, AppContext as _, Context, InteractiveElement, IntoElement, ParentElement, Pixels,
    Point, Render, Role, SharedString, StatefulInteractiveElement, Styled, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{
    ActiveTheme, Disableable, Icon, IconName, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    h_flex,
    menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem},
    scroll::ScrollableElement,
    v_flex,
};
use uuid::Uuid;

use super::{
    TestSuiteView, TestSuiteViewEvent,
    request_picker::{PickerText, open_request_picker, request_items},
};
use crate::ui::{
    context_menu::{emit_item, update_item},
    method_label::method_label,
    rename_dialog::open_rename_dialog,
};

const DELETED_REQUEST: &str = "Deleted request";

/// What a step row shows.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct StepRow {
    pub(super) id: Uuid,
    pub(super) request: RequestRef,
    pub(super) enabled: bool,
    pub(super) name: SharedString,
    /// `None` when the request is gone.
    pub(super) method: Option<HttpMethod>,
    /// The collection and folders holding the request.
    pub(super) location: Option<SharedString>,
    pub(super) checks: usize,
    pub(super) problem: Option<ReferenceProblem>,
}

/// The suite's steps as rows, in order; empty for a load test.
pub(super) fn step_rows(suite: &TestSuite, collections: &[Arc<Collection>]) -> Vec<StepRow> {
    let SuiteKind::Api(api) = &suite.kind else {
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
pub(super) fn step_name(input: &str, request_name: Option<&str>) -> Option<String> {
    let name = input.trim();
    (!name.is_empty() && Some(name) != request_name).then(|| name.to_string())
}

fn check_count(count: usize) -> SharedString {
    match count {
        0 => "No checks".into(),
        1 => "1 check".into(),
        n => format!("{n} checks").into(),
    }
}

fn problem_text(problem: ReferenceProblem) -> &'static str {
    match problem {
        ReferenceProblem::Missing => "Request was deleted",
        ReferenceProblem::OtherCollection => "Request is in another collection",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Place {
    Before,
    After,
}

/// Where a step at index `from` ends up when dropped `place` the row at
/// `row`, as the `to` of [`test_suite::move_step`]; `None` if it stays put.
pub(super) fn drop_index(from: usize, row: usize, place: Place) -> Option<usize> {
    let insert = match place {
        Place::Before => row,
        Place::After => row + 1,
    };
    let to = if insert > from { insert - 1 } else { insert };
    (to != from).then_some(to)
}

impl TestSuiteView {
    /// Adds a step and selects it.
    pub fn add_step(&mut self, request: RequestRef, cx: &mut Context<Self>) {
        let mut added = None;
        self.commit(cx, |suites, id| {
            added = test_suite::add_step(suites, id, request);
            added.is_some()
        });
        if added.is_some() {
            self.selected_step = added;
        }
    }

    pub fn remove_step(&mut self, step_id: Uuid, cx: &mut Context<Self>) {
        self.commit(cx, |suites, id| {
            test_suite::remove_step(suites, id, step_id)
        });
    }

    pub fn move_step(&mut self, step_id: Uuid, to: usize, cx: &mut Context<Self>) {
        self.commit(cx, |suites, id| {
            test_suite::move_step(suites, id, step_id, to)
        });
    }

    pub fn set_step_enabled(&mut self, step_id: Uuid, enabled: bool, cx: &mut Context<Self>) {
        self.commit(cx, |suites, id| {
            test_suite::set_step_enabled(suites, id, step_id, enabled)
        });
    }

    pub fn rename_step(&mut self, step_id: Uuid, name: &str, cx: &mut Context<Self>) {
        let request_name = self.row(step_id).and_then(|row| {
            row.request
                .find(&self.collections)
                .map(|(_, saved)| saved.name.clone())
        });
        let name = step_name(name, request_name.as_deref());
        self.commit(cx, |suites, id| {
            test_suite::rename_step(suites, id, step_id, name)
        });
    }

    pub fn duplicate_step(&mut self, step_id: Uuid, cx: &mut Context<Self>) {
        self.commit(cx, |suites, id| {
            test_suite::duplicate_step(suites, id, step_id).is_some()
        });
    }

    pub fn set_step_request(&mut self, step_id: Uuid, request: RequestRef, cx: &mut Context<Self>) {
        self.commit(cx, |suites, id| {
            test_suite::set_step_request(suites, id, step_id, request)
        });
    }

    fn rows(&self) -> Vec<StepRow> {
        self.draft
            .as_ref()
            .map(|suite| step_rows(suite, &self.collections))
            .unwrap_or_default()
    }

    pub(super) fn row(&self, step_id: Uuid) -> Option<StepRow> {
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
    fn pickable_requests(&self) -> Vec<super::request_picker::RequestItem> {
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

    pub(super) fn render_steps(
        &self,
        suite: &TestSuite,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rows = step_rows(suite, &self.collections);
        let can_add = !self.pickable_requests().is_empty();
        let muted = cx.theme().muted_foreground;
        let view = cx.weak_entity();
        let count = rows.len();
        let selected = self.selected_step;
        let list = if rows.is_empty() {
            div()
                .py_2()
                .text_sm()
                .text_color(muted)
                .child("No steps yet. Each step sends a saved request and checks its response.")
                .into_any_element()
        } else {
            v_flex()
                .id("test-suite-steps")
                .role(Role::List)
                .aria_label("Steps")
                .children(rows.into_iter().enumerate().map(|(index, row)| {
                    let is_selected = selected == Some(row.id);
                    render_row(index, count, row, is_selected, &view, cx)
                }))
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
                    .child(div().flex_1())
                    .child(
                        Button::new("test-suite-add-step")
                            .outline()
                            .small()
                            .icon(IconName::Plus)
                            .label("Add step")
                            .disabled(!can_add)
                            .when(!can_add, |this| this.tooltip(no_requests_hint(suite)))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.pick_new_step(window, cx)),
                            ),
                    ),
            )
            .child(div().flex_1().min_h_0().overflow_y_scrollbar().child(list))
    }
}

fn no_requests_hint(suite: &TestSuite) -> &'static str {
    match suite.collection_id {
        Some(_) => "This collection has no saved requests",
        None => "There are no saved requests",
    }
}

fn render_row(
    index: usize,
    count: usize,
    row: StepRow,
    selected: bool,
    view: &WeakEntity<TestSuiteView>,
    cx: &mut Context<TestSuiteView>,
) -> AnyElement {
    let theme = cx.theme();
    let (muted, warning) = (theme.muted_foreground, theme.warning);
    let id = row.id;
    let leading = match row.method {
        Some(method) => method_label(method, cx).into_any_element(),
        None => div()
            .w(px(52.))
            .flex_none()
            .child(
                Icon::new(IconName::TriangleAlert)
                    .small()
                    .text_color(warning),
            )
            .into_any_element(),
    };
    let details = match row.problem {
        Some(problem) => h_flex()
            .gap_1()
            .text_color(warning)
            .child(Icon::new(IconName::TriangleAlert).xsmall())
            .child(problem_text(problem))
            .into_any_element(),
        None => div()
            .min_w_0()
            .truncate()
            .child(row.location.clone().unwrap_or_default())
            .into_any_element(),
    };
    let menu_view = view.clone();
    let context_view = view.clone();
    let element_id = SharedString::from(format!("test-suite-step-{id}"));
    let menu_row = row.clone();
    let context_row = row.clone();
    let dragged = DraggedStep {
        id,
        index,
        name: row.name.clone(),
        method: row.method,
    };
    h_flex()
        .id(element_id.clone())
        .role(Role::ListItem)
        .aria_label(row.name.clone())
        .relative()
        .gap_2()
        .px_2()
        .py_1p5()
        .rounded(theme.radius)
        .when(selected, |this| this.bg(theme.list_active))
        .when(!selected, |this| {
            this.hover(|style| style.bg(theme.list_hover))
        })
        .aria_selected(selected)
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, window, cx| this.select_step(Some(id), window, cx)))
        .text_sm()
        .child(
            Checkbox::new(("test-suite-step-enabled", index))
                .checked(row.enabled)
                .accessibility_label(format!("Run “{}”", row.name))
                .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                    this.set_step_enabled(id, *checked, cx)
                })),
        )
        .child(leading)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .when(!row.enabled, |this| this.text_color(muted))
                        .child(row.name.clone()),
                )
                .child(div().text_xs().text_color(muted).child(details)),
        )
        .when(row.problem.is_some(), |this| {
            this.child(
                Button::new(("test-suite-step-repoint", index))
                    .outline()
                    .xsmall()
                    .label("Choose request…")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pick_step_request(id, window, cx)
                    })),
            )
        })
        .child(
            div()
                .flex_none()
                .text_xs()
                .text_color(muted)
                .child(check_count(row.checks)),
        )
        .child(
            Button::new(("test-suite-step-menu", index))
                .ghost()
                .xsmall()
                .icon(IconName::Ellipsis)
                .tooltip("More")
                .accessibility_label(format!("More for “{}”", row.name))
                .dropdown_menu(move |menu, _, _| {
                    row_menu(menu, &menu_view, &menu_row, index, count)
                }),
        )
        .on_drag(dragged, |dragged, grab, _, cx| {
            let preview = DragPreview {
                step: dragged.clone(),
                grab,
            };
            cx.new(|_| preview)
        })
        .child(drop_zone(Place::Before, index, view))
        .child(drop_zone(Place::After, index, view))
        .context_menu(move |menu, _, _| row_menu(menu, &context_view, &context_row, index, count))
        .into_any_element()
}

fn row_menu(
    menu: PopupMenu,
    view: &WeakEntity<TestSuiteView>,
    row: &StepRow,
    index: usize,
    count: usize,
) -> PopupMenu {
    let id = row.id;
    let request = row.request;
    let items = [
        update_item("Rename…", view, move |view, window, cx| {
            view.start_rename_step(id, window, cx)
        }),
        update_item("Duplicate", view, move |view, _, cx| {
            view.duplicate_step(id, cx)
        }),
        update_item("Choose request…", view, move |view, window, cx| {
            view.pick_step_request(id, window, cx)
        }),
        emit_item("Open request", view, move || {
            TestSuiteViewEvent::OpenRequest(request)
        })
        .disabled(row.problem == Some(ReferenceProblem::Missing)),
        PopupMenuItem::separator(),
        update_item("Move up", view, move |view, _, cx| {
            view.nudge_step(id, -1, cx)
        })
        .disabled(index == 0),
        update_item("Move down", view, move |view, _, cx| {
            view.nudge_step(id, 1, cx)
        })
        .disabled(index + 1 >= count),
        PopupMenuItem::separator(),
        update_item("Remove", view, move |view, _, cx| view.remove_step(id, cx)),
    ];
    items.into_iter().fold(menu, PopupMenu::item)
}

/// The payload of a step row being dragged.
#[derive(Clone)]
struct DraggedStep {
    id: Uuid,
    index: usize,
    name: SharedString,
    method: Option<HttpMethod>,
}

/// The upper or lower half of row `row`, which drops a dragged step before
/// or after it and shows a line there while that would move it.
fn drop_zone(place: Place, row: usize, view: &WeakEntity<TestSuiteView>) -> impl IntoElement {
    let zone = div().absolute().left_0().right_0().h(relative(0.5));
    let zone = match place {
        Place::Before => zone.top_0(),
        Place::After => zone.bottom_0(),
    };
    let view = view.clone();
    zone.drag_over::<DraggedStep>(move |style, dragged, _, cx| {
        if drop_index(dragged.index, row, place).is_none() {
            return style;
        }
        let style = match place {
            Place::Before => style.border_t_2(),
            Place::After => style.border_b_2(),
        };
        style.border_color(cx.theme().drag_border)
    })
    .on_drop(move |dragged: &DraggedStep, _, cx| {
        if let Some(to) = drop_index(dragged.index, row, place) {
            let id = dragged.id;
            view.update(cx, |view, cx| view.move_step(id, to, cx)).ok();
        }
    })
}

/// The chip that follows the pointer while a step is dragged.
struct DragPreview {
    step: DraggedStep,
    /// Where the row was grabbed, so the chip sits just below-right of the pointer.
    grab: Point<Pixels>,
}

impl Render for DragPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .pl(self.grab.x + px(8.))
            .pt(self.grab.y + px(8.))
            .child(
                h_flex()
                    .max_w(px(240.))
                    .gap_1()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .bg(theme.popover)
                    .text_color(theme.popover_foreground)
                    .border_1()
                    .border_color(theme.border)
                    .rounded(theme.radius)
                    .shadow_md()
                    .children(self.step.method.map(|method| method_label(method, cx)))
                    .child(div().min_w_0().truncate().child(self.step.name.clone())),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_index_accounts_for_the_removed_step() {
        assert_eq!(drop_index(0, 2, Place::After), Some(2));
        assert_eq!(drop_index(0, 2, Place::Before), Some(1));
        assert_eq!(drop_index(3, 0, Place::Before), Some(0));
        assert_eq!(drop_index(3, 1, Place::After), Some(2));
        assert_eq!(drop_index(1, 1, Place::Before), None);
        assert_eq!(drop_index(1, 1, Place::After), None);
        assert_eq!(drop_index(1, 0, Place::After), None);
        assert_eq!(drop_index(1, 2, Place::Before), None);
    }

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

    #[test]
    fn check_count_reads_naturally() {
        assert_eq!(check_count(0), "No checks");
        assert_eq!(check_count(1), "1 check");
        assert_eq!(check_count(3), "3 checks");
    }
}
