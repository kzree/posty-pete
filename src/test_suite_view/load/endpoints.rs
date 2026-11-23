//! A load test's endpoints: saved requests sent in proportion to their
//! weight, each with an optional threshold override.

use std::{cmp::Reverse, sync::Arc};

use domain::{
    collection::Collection,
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
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit_assets::IconName as LucideIcon;
use uuid::Uuid;

use super::{EndpointField, LoadPage, ORDER_PROBLEM};
use crate::{
    test_suite_view::{
        SuiteBody, TestSuiteView, TestSuiteViewEvent,
        number_field::{NumberField, NumberInput, number_input, value_text},
        request_picker::{PickerText, open_request_picker},
        request_ref::{
            RequestColumns, no_requests_hint, render_request_details, render_request_leading,
        },
        row_drag::{DraggedRow, drag_source, drop_zones},
    },
    ui::context_menu::{emit_item, update_item},
};

const NUMBER_WIDTH: Pixels = px(72.);
const SHARE_WIDTH: Pixels = px(40.);
const HANDLE_WIDTH: Pixels = px(14.);

/// What an endpoint row shows.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::test_suite_view) struct EndpointRow {
    pub(in crate::test_suite_view) id: Uuid,
    /// The endpoint's share of the requests, in whole percent.
    pub(in crate::test_suite_view) share: u32,
    pub(in crate::test_suite_view) overridden: bool,
    /// Whether danger, with the test's thresholds filled in, is below warning.
    pub(in crate::test_suite_view) out_of_order: bool,
    pub(in crate::test_suite_view) columns: RequestColumns,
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
    let weights: Vec<u32> = load.endpoints.iter().map(|e| e.weight).collect();
    load.endpoints
        .iter()
        .zip(share_percents(&weights))
        .map(|(endpoint, share)| EndpointRow {
            id: endpoint.id,
            share,
            overridden: endpoint.thresholds.is_some(),
            out_of_order: !load.thresholds_for(Some(endpoint.id)).is_ordered(),
            columns: RequestColumns::new(endpoint.id, endpoint.request, None, &broken, collections),
        })
        .collect()
}

/// Whole percents for the weights that add up to 100: rounded down, then
/// the largest remainders (earlier first on ties) get the missing points.
fn share_percents(weights: &[u32]) -> Vec<u32> {
    let total: u64 = weights.iter().map(|&w| u64::from(w)).sum();
    if total == 0 {
        return vec![0; weights.len()];
    }
    let scaled = |w: u32| u64::from(w) * 100;
    let mut shares: Vec<u32> = weights
        .iter()
        .map(|&w| (scaled(w) / total) as u32)
        .collect();
    let missing = 100 - shares.iter().sum::<u32>() as usize;
    let mut order: Vec<usize> = (0..weights.len()).collect();
    order.sort_by_key(|&i| Reverse(scaled(weights[i]) % total));
    for i in order.into_iter().take(missing) {
        shares[i] += 1;
    }
    shares
}

/// The weight and threshold fields of an endpoint.
fn endpoint_fields(id: Uuid) -> [NumberField; 3] {
    EndpointField::ALL.map(|field| NumberField::Endpoint(id, field))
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
        page.numbers.retain(|number| {
            fields.contains(&number.field) || matches!(number.field, NumberField::Load(_))
        });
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
            Some(row.columns.request),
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
        .child(div().w(HANDLE_WIDTH).flex_none())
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
    let (danger, hover, radius) = (theme.danger, theme.list_hover, theme.radius);
    let id = row.id;
    let name = row.columns.name.clone();
    let numbers = endpoint_fields(id).map(|field| number_input(&page.numbers, field));
    let problems = row_problems(numbers, row.out_of_order, cx);
    let menu_view = view.clone();
    let context_view = view.clone();
    let menu_row = row.clone();
    let context_row = row.clone();
    let dragged = DraggedRow {
        id,
        index,
        name: name.clone(),
        method: row.columns.method,
    };
    v_flex()
        .id(SharedString::from(format!("load-test-endpoint-{id}")))
        .role(Role::ListItem)
        .aria_label(name.clone())
        .relative()
        .px_2()
        .py_1p5()
        .gap_0p5()
        .rounded(radius)
        .hover(move |style| style.bg(hover))
        .child(
            h_flex()
                .gap_2()
                .text_sm()
                .child(drag_handle(index, dragged, cx))
                .children(render_request_cells(index, &row, cx))
                .children(render_number_cells(&row, numbers, cx))
                .child(
                    Button::new(("load-test-endpoint-menu", index))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Ellipsis)
                        .tooltip("More")
                        .accessibility_label(format!("More for “{name}”"))
                        .dropdown_menu(move |menu, _, cx| {
                            row_menu(menu, &menu_view, &menu_row, index, count, cx)
                        }),
                ),
        )
        .when(!problems.is_empty(), |this| {
            this.child(div().text_xs().text_color(danger).child(problems.join(" ")))
        })
        .children(drop_zones(index, view, TestSuiteView::move_endpoint))
        .context_menu(move |menu, _, cx| {
            row_menu(menu, &context_view, &context_row, index, count, cx)
        })
        .into_any_element()
}

/// The grip that drags the row; the rest of it holds inputs, which drag
/// to select text.
fn drag_handle(index: usize, dragged: DraggedRow, cx: &App) -> impl IntoElement {
    let handle = div()
        .id(("load-test-endpoint-drag", index))
        .w(HANDLE_WIDTH)
        .flex_none()
        .cursor_grab()
        .text_color(cx.theme().muted_foreground)
        .child(Icon::new(LucideIcon::GripVertical).xsmall())
        .tooltip(|window, cx| Tooltip::new("Drag to reorder").build(window, cx));
    drag_source(handle, dragged)
}

/// The row's input problems, each once, then the threshold order.
fn row_problems(
    numbers: [Option<&NumberInput>; 3],
    out_of_order: bool,
    cx: &App,
) -> Vec<&'static str> {
    let mut problems: Vec<&'static str> = numbers
        .into_iter()
        .flatten()
        .filter_map(|number| number.field.problem(&number.input.read(cx).value()))
        .collect();
    problems.dedup();
    if out_of_order {
        problems.push(ORDER_PROBLEM);
    }
    problems
}

/// The request's method, name and details, then a way to repoint it when
/// it's broken.
fn render_request_cells(
    index: usize,
    row: &EndpointRow,
    cx: &mut Context<TestSuiteView>,
) -> Vec<AnyElement> {
    let id = row.id;
    let mut cells = vec![
        render_request_leading(&row.columns, cx).into_any_element(),
        v_flex()
            .flex_1()
            .min_w_0()
            .child(div().min_w_0().truncate().child(row.columns.name.clone()))
            .child(render_request_details(&row.columns, cx))
            .into_any_element(),
    ];
    if row.columns.problem.is_some() {
        cells.push(
            Button::new(("load-test-endpoint-repoint", index))
                .outline()
                .xsmall()
                .label("Choose request…")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.pick_endpoint_request(id, window, cx)
                }))
                .into_any_element(),
        );
    }
    cells
}

/// Weight, share and the two threshold inputs.
fn render_number_cells(
    row: &EndpointRow,
    [weight, warning_ms, danger_ms]: [Option<&NumberInput>; 3],
    cx: &App,
) -> [AnyElement; 4] {
    let name = &row.columns.name;
    let cell = |number: Option<&NumberInput>, label: String| {
        div()
            .w(NUMBER_WIDTH)
            .flex_none()
            .children(number.map(|number| Input::new(&number.input).small().aria_label(label)))
            .into_any_element()
    };
    [
        cell(weight, format!("Weight of “{name}”")),
        div()
            .w(SHARE_WIDTH)
            .flex_none()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(format!("{}%", row.share))
            .into_any_element(),
        cell(warning_ms, format!("Warning ms of “{name}”")),
        cell(danger_ms, format!("Danger ms of “{name}”")),
    ]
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
    let request = row.columns.request;
    let items = [
        update_item("Choose request…", view, move |view, window, cx| {
            view.pick_endpoint_request(id, window, cx)
        }),
        emit_item("Open request", view, move || {
            TestSuiteViewEvent::OpenRequest(request)
        })
        .disabled(row.columns.problem == Some(ReferenceProblem::Missing)),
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
    fn shares_are_whole_percents_adding_up_to_100() {
        assert_eq!(share_percents(&[1, 2]), [33, 67]);
        assert_eq!(share_percents(&[1, 1, 1]), [34, 33, 33]);
        assert_eq!(share_percents(&[1, 2, 1, 4]), [13, 25, 12, 50]);
        assert_eq!(
            share_percents(&[1, 1, 1, 1, 1, 1, 1]),
            [15, 15, 14, 14, 14, 14, 14]
        );
        assert_eq!(share_percents(&[5]), [100]);
        assert_eq!(share_percents(&[u32::MAX, u32::MAX]), [50, 50]);
        assert_eq!(share_percents(&[]), Vec::<u32>::new());
    }
}
