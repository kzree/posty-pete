//! A load test's endpoints: saved requests sent in proportion to their
//! weight, each with an optional threshold override.

use std::sync::Arc;

use domain::{
    collection::Collection,
    request::HttpMethod,
    test_suite::{self, ReferenceProblem, RequestRef, TestSuite},
};
use gpui::{
    AnyElement, App, Context, InteractiveElement, IntoElement, ParentElement, Pixels, Role,
    SharedString, StatefulInteractiveElement, Styled, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme, Disableable, Icon, IconName, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex,
    input::Input,
    menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem},
    scroll::ScrollableElement,
    v_flex,
};
use uuid::Uuid;

use super::{LoadPage, ORDER_PROBLEM, options::TEST_FIELDS};
use crate::{
    test_suite_view::{
        SuiteBody, TestSuiteView, TestSuiteViewEvent,
        number_field::{NumberField, NumberInput, number_input, value_text},
        request_picker::{
            DELETED_REQUEST, PickerText, no_requests_hint, open_request_picker, problem_text,
            request_details,
        },
    },
    ui::{
        context_menu::{emit_item, update_item},
        method_label::method_label,
    },
};

const NUMBER_WIDTH: Pixels = px(72.);
const SHARE_WIDTH: Pixels = px(40.);

/// What an endpoint row shows.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::test_suite_view) struct EndpointRow {
    pub(in crate::test_suite_view) id: Uuid,
    pub(in crate::test_suite_view) request: RequestRef,
    pub(in crate::test_suite_view) name: SharedString,
    /// `None` when the request is gone.
    pub(in crate::test_suite_view) method: Option<HttpMethod>,
    pub(in crate::test_suite_view) location: Option<SharedString>,
    /// The endpoint's share of the requests, in whole percent.
    pub(in crate::test_suite_view) share: u32,
    pub(in crate::test_suite_view) overridden: bool,
    /// Whether danger, with the test's thresholds filled in, is below warning.
    pub(in crate::test_suite_view) out_of_order: bool,
    pub(in crate::test_suite_view) problem: Option<ReferenceProblem>,
}

/// The load test's endpoints as rows, in order; empty for an API suite.
pub(in crate::test_suite_view) fn endpoint_rows(
    suite: &TestSuite,
    collections: &[Arc<Collection>],
) -> Vec<EndpointRow> {
    let Some(load) = suite.load() else {
        return Vec::new();
    };
    let broken = test_suite::references(suite, collections);
    let total = load.endpoints.iter().map(|e| u64::from(e.weight)).sum();
    load.endpoints
        .iter()
        .map(|endpoint| {
            let found = request_details(endpoint.request, collections);
            let name = found.as_ref().map_or(DELETED_REQUEST, |f| f.name.as_str());
            EndpointRow {
                id: endpoint.id,
                request: endpoint.request,
                name: SharedString::from(name.to_string()),
                method: found.as_ref().map(|found| found.method),
                location: found.and_then(|found| found.location),
                share: share_percent(endpoint.weight, total),
                overridden: endpoint.thresholds.is_some(),
                out_of_order: !load.thresholds_for(Some(endpoint.id)).is_ordered(),
                problem: broken
                    .iter()
                    .find(|b| b.id == endpoint.id)
                    .map(|b| b.problem),
            }
        })
        .collect()
}

fn share_percent(weight: u32, total: u64) -> u32 {
    if total == 0 {
        return 0;
    }
    ((u64::from(weight) * 100 + total / 2) / total) as u32
}

/// The weight and threshold fields of an endpoint.
fn endpoint_fields(id: Uuid) -> [NumberField; 3] {
    [
        NumberField::EndpointWeight(id),
        NumberField::EndpointWarningMs(id),
        NumberField::EndpointDangerMs(id),
    ]
}

impl TestSuiteView {
    pub fn add_endpoint(
        &mut self,
        request: RequestRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit(cx, |suite| {
            test_suite::add_endpoint(suite, request).is_some()
        });
        self.sync_endpoint_inputs(window, cx);
    }

    pub fn remove_endpoint(&mut self, endpoint_id: Uuid, cx: &mut Context<Self>) {
        self.commit(cx, |suite| test_suite::remove_endpoint(suite, endpoint_id));
    }

    pub fn move_endpoint(&mut self, endpoint_id: Uuid, to: usize, cx: &mut Context<Self>) {
        self.commit(cx, |suite| {
            test_suite::move_endpoint(suite, endpoint_id, to)
        });
    }

    pub fn set_endpoint_request(
        &mut self,
        endpoint_id: Uuid,
        request: RequestRef,
        cx: &mut Context<Self>,
    ) {
        self.commit(cx, |suite| {
            test_suite::set_endpoint_request(suite, endpoint_id, request)
        });
    }

    /// Makes the endpoint use the test's thresholds again.
    pub fn clear_endpoint_thresholds(
        &mut self,
        endpoint_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit(cx, |suite| {
            test_suite::set_endpoint_thresholds(suite, endpoint_id, None)
        });
        self.sync_number_inputs(true, window, cx);
    }

    /// Gives each endpoint of the draft its inputs, showing its values, and
    /// drops those of removed endpoints, keeping the test's own.
    pub(in crate::test_suite_view) fn sync_endpoint_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(draft), SuiteBody::Load(page)) = (self.draft.clone(), &mut self.body) else {
            return;
        };
        let Some(load) = draft.load() else {
            return;
        };
        let fields: Vec<_> = load
            .endpoints
            .iter()
            .flat_map(|e| endpoint_fields(e.id))
            .collect();
        page.numbers
            .retain(|number| fields.contains(&number.field) || TEST_FIELDS.contains(&number.field));
        for field in fields {
            if number_input(&page.numbers, field).is_some() {
                continue;
            }
            let number = NumberInput::new(field, window, cx);
            let text = value_text(field.value(&draft).flatten());
            number
                .input
                .update(cx, |input, cx| input.set_value(text, window, cx));
            page.numbers.push(number);
        }
    }

    fn endpoint_row(&self, endpoint_id: Uuid) -> Option<EndpointRow> {
        let suite = self.draft.as_ref()?;
        endpoint_rows(suite, &self.collections)
            .into_iter()
            .find(|row| row.id == endpoint_id)
    }

    /// Moves the endpoint up (`-1`) or down (`1`) one place.
    fn nudge_endpoint(&mut self, endpoint_id: Uuid, by: isize, cx: &mut Context<Self>) {
        let index = self.draft.as_ref().and_then(|suite| {
            let endpoints = &suite.load()?.endpoints;
            endpoints.iter().position(|e| e.id == endpoint_id)
        });
        if let Some(to) = index.and_then(|index| index.checked_add_signed(by)) {
            self.move_endpoint(endpoint_id, to, cx);
        }
    }

    fn pick_new_endpoint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        open_request_picker(
            PickerText {
                title: "Add endpoint".into(),
                description: None,
                confirm: "Add",
            },
            self.pickable_requests(),
            None,
            move |request, window, cx| {
                view.update(cx, |view, cx| view.add_endpoint(request, window, cx))
                    .ok();
            },
            window,
            cx,
        );
    }

    fn pick_endpoint_request(
        &mut self,
        endpoint_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.endpoint_row(endpoint_id) else {
            return;
        };
        let view = cx.weak_entity();
        open_request_picker(
            PickerText {
                title: "Choose request".into(),
                description: Some("The endpoint keeps its weight and thresholds.".into()),
                confirm: "Use request",
            },
            self.pickable_requests(),
            Some(row.request),
            move |request, _, cx| {
                view.update(cx, |view, cx| {
                    view.set_endpoint_request(endpoint_id, request, cx)
                })
                .ok();
            },
            window,
            cx,
        );
    }

    pub(super) fn render_endpoints(
        &self,
        suite: &TestSuite,
        page: &LoadPage,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rows = endpoint_rows(suite, &self.collections);
        let can_add = !self.pickable_requests().is_empty();
        let view = cx.weak_entity();
        let count = rows.len();
        let list = if rows.is_empty() {
            div()
                .py_2()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child("No endpoints yet. Each endpoint is a saved request, sent in proportion to its weight.")
                .into_any_element()
        } else {
            let rows: Vec<_> = rows
                .into_iter()
                .enumerate()
                .map(|(index, row)| render_row(index, count, row, page, &view, cx))
                .collect();
            v_flex()
                .child(column_labels(cx))
                .child(
                    v_flex()
                        .id("load-test-endpoints")
                        .role(Role::List)
                        .aria_label("Endpoints")
                        .children(rows),
                )
                .into_any_element()
        };
        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .px_4()
            .pt_2()
            .gap_1()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .id("load-test-endpoints-heading")
                            .role(Role::Heading)
                            .aria_level(2)
                            .text_sm()
                            .font_semibold()
                            .child("Endpoints"),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("load-test-add-endpoint")
                            .outline()
                            .small()
                            .icon(IconName::Plus)
                            .label("Add endpoint")
                            .disabled(!can_add)
                            .when(!can_add, |this| this.tooltip(no_requests_hint(suite)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.pick_new_endpoint(window, cx)
                            })),
                    ),
            )
            .child(div().flex_1().min_h_0().overflow_y_scrollbar().child(list))
    }
}

/// The headings above the rows' fields, lined up with them.
fn column_labels(cx: &App) -> impl IntoElement {
    let label = |text: &'static str, width: Pixels| div().w(width).flex_none().child(text);
    h_flex()
        .gap_2()
        .px_2()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(div().flex_1().child("Request"))
        .child(label("Weight", NUMBER_WIDTH))
        .child(label("Share", SHARE_WIDTH))
        .child(label("Warning ms", NUMBER_WIDTH))
        .child(label("Danger ms", NUMBER_WIDTH))
        .child(div().w(px(24.)).flex_none())
}

fn render_row(
    index: usize,
    count: usize,
    row: EndpointRow,
    page: &LoadPage,
    view: &WeakEntity<TestSuiteView>,
    cx: &mut Context<TestSuiteView>,
) -> AnyElement {
    let theme = cx.theme();
    let (muted, warning, danger, hover) = (
        theme.muted_foreground,
        theme.warning,
        theme.danger,
        theme.list_hover,
    );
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
    let [weight, warning_ms, danger_ms] =
        endpoint_fields(id).map(|field| number_input(&page.numbers, field));
    let mut problems: Vec<&'static str> = [weight, warning_ms, danger_ms]
        .into_iter()
        .flatten()
        .filter_map(|number| number.field.problem(&number.input.read(cx).value()))
        .collect();
    problems.dedup();
    if row.out_of_order {
        problems.push(ORDER_PROBLEM);
    }
    let cell = |number: Option<&NumberInput>, label: String| {
        div()
            .w(NUMBER_WIDTH)
            .flex_none()
            .children(number.map(|number| Input::new(&number.input).small().aria_label(label)))
    };
    let menu_view = view.clone();
    let context_view = view.clone();
    let menu_row = row.clone();
    let context_row = row.clone();
    v_flex()
        .id(SharedString::from(format!("load-test-endpoint-{id}")))
        .role(Role::ListItem)
        .aria_label(row.name.clone())
        .px_2()
        .py_1p5()
        .gap_0p5()
        .rounded(theme.radius)
        .hover(move |style| style.bg(hover))
        .child(
            h_flex()
                .gap_2()
                .text_sm()
                .child(leading)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().min_w_0().truncate().child(row.name.clone()))
                        .child(div().text_xs().text_color(muted).child(details)),
                )
                .when(row.problem.is_some(), |this| {
                    this.child(
                        Button::new(("load-test-endpoint-repoint", index))
                            .outline()
                            .xsmall()
                            .label("Choose request…")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.pick_endpoint_request(id, window, cx)
                            })),
                    )
                })
                .child(cell(weight, format!("Weight of “{}”", row.name)))
                .child(
                    div()
                        .w(SHARE_WIDTH)
                        .flex_none()
                        .text_xs()
                        .text_color(muted)
                        .child(format!("{}%", row.share)),
                )
                .child(cell(warning_ms, format!("Warning ms of “{}”", row.name)))
                .child(cell(danger_ms, format!("Danger ms of “{}”", row.name)))
                .child(
                    Button::new(("load-test-endpoint-menu", index))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Ellipsis)
                        .tooltip("More")
                        .accessibility_label(format!("More for “{}”", row.name))
                        .dropdown_menu(move |menu, _, cx| {
                            row_menu(menu, &menu_view, &menu_row, index, count, cx)
                        }),
                ),
        )
        .when(!problems.is_empty(), |this| {
            this.child(div().text_xs().text_color(danger).child(problems.join(" ")))
        })
        .context_menu(move |menu, _, cx| {
            row_menu(menu, &context_view, &context_row, index, count, cx)
        })
        .into_any_element()
}

fn row_menu(
    menu: PopupMenu,
    view: &WeakEntity<TestSuiteView>,
    row: &EndpointRow,
    index: usize,
    count: usize,
    _: &App,
) -> PopupMenu {
    let id = row.id;
    let request = row.request;
    let items = [
        update_item("Choose request…", view, move |view, window, cx| {
            view.pick_endpoint_request(id, window, cx)
        }),
        emit_item("Open request", view, move || {
            TestSuiteViewEvent::OpenRequest(request)
        })
        .disabled(row.problem == Some(ReferenceProblem::Missing)),
        update_item("Use test thresholds", view, move |view, window, cx| {
            view.clear_endpoint_thresholds(id, window, cx)
        })
        .disabled(!row.overridden),
        PopupMenuItem::separator(),
        update_item("Move up", view, move |view, _, cx| {
            view.nudge_endpoint(id, -1, cx)
        })
        .disabled(index == 0),
        update_item("Move down", view, move |view, _, cx| {
            view.nudge_endpoint(id, 1, cx)
        })
        .disabled(index + 1 >= count),
        PopupMenuItem::separator(),
        update_item("Remove", view, move |view, _, cx| {
            view.remove_endpoint(id, cx)
        }),
    ];
    items.into_iter().fold(menu, PopupMenu::item)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_round_to_whole_percent() {
        assert_eq!(share_percent(1, 3), 33);
        assert_eq!(share_percent(2, 3), 67);
        assert_eq!(share_percent(5, 5), 100);
        assert_eq!(share_percent(u32::MAX, u64::from(u32::MAX) * 2), 50);
        assert_eq!(share_percent(1, 0), 0);
    }
}
