use domain::{
    request::HttpMethod,
    test_suite::{ReferenceProblem, StepProgress},
};
use gpui::{
    AnyElement, App, AppContext as _, Context, Div, ElementId, InteractiveElement, IntoElement,
    ParentElement, Pixels, Point, Render, Role, SharedString, Stateful, StatefulInteractiveElement,
    Styled, WeakEntity, Window, div, prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{
    ActiveTheme, Icon, IconName, Sizable,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    h_flex,
    menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem},
    v_flex,
};
use uuid::Uuid;

use super::StepRow;
use crate::{
    test_suite_view::{TestSuiteView, TestSuiteViewEvent, run::step_status},
    ui::{
        context_menu::{emit_item, update_item},
        method_label::method_label,
    },
};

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
enum Place {
    Before,
    After,
}

/// Where a step at index `from` ends up when dropped `place` the row at
/// `row`, as the `to` of [`test_suite::move_step`]; `None` if it stays put.
fn drop_index(from: usize, row: usize, place: Place) -> Option<usize> {
    let insert = match place {
        Place::Before => row,
        Place::After => row + 1,
    };
    let to = if insert > from { insert - 1 } else { insert };
    (to != from).then_some(to)
}

pub(super) fn render_row(
    index: usize,
    count: usize,
    row: StepRow,
    selected: bool,
    progress: Option<StepProgress>,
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
    row_frame(element_id.clone(), row.name.clone(), selected, cx)
        .relative()
        .on_click(cx.listener(move |this, _, window, cx| this.select_step(Some(id), window, cx)))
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
        .children(progress.map(|progress| step_status(progress, cx)))
        .child(
            Button::new(("test-suite-step-menu", index))
                .ghost()
                .xsmall()
                .icon(IconName::Ellipsis)
                .tooltip("More")
                .accessibility_label(format!("More for “{}”", row.name))
                .dropdown_menu(move |menu, _, cx| {
                    row_menu(menu, &menu_view, &menu_row, index, count, cx)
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
        .context_menu(move |menu, _, cx| {
            row_menu(menu, &context_view, &context_row, index, count, cx)
        })
        .into_any_element()
}

/// A step of a past run: its name as recorded and its state, without
/// edit controls.
pub(in crate::test_suite_view) fn render_past_row(
    index: usize,
    id: Uuid,
    name: SharedString,
    selected: bool,
    progress: Option<StepProgress>,
    cx: &mut Context<TestSuiteView>,
) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let not_run = matches!(progress, Some(StepProgress::NotRun));
    row_frame(("test-suite-past-step", index), name.clone(), selected, cx)
        .on_click(cx.listener(move |this, _, _, cx| this.select_past_step(id, cx)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .when(not_run, |this| this.text_color(muted))
                .child(name),
        )
        .children(progress.map(|progress| step_status(progress, cx)))
        .into_any_element()
}

fn row_frame(
    id: impl Into<ElementId>,
    name: SharedString,
    selected: bool,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let hover = theme.list_hover;
    h_flex()
        .id(id)
        .role(Role::ListItem)
        .aria_label(name)
        .aria_selected(selected)
        .gap_2()
        .px_2()
        .py_1p5()
        .rounded(theme.radius)
        .when(selected, |this| this.bg(theme.list_active))
        .when(!selected, |this| this.hover(move |style| style.bg(hover)))
        .cursor_pointer()
        .text_sm()
}

fn row_menu(
    menu: PopupMenu,
    view: &WeakEntity<TestSuiteView>,
    row: &StepRow,
    index: usize,
    count: usize,
    cx: &App,
) -> PopupMenu {
    let id = row.id;
    let request = row.request;
    let run_disabled = view
        .upgrade()
        .is_none_or(|view| view.read(cx).run_step_disabled(id).is_some());
    let items = [
        update_item("Run step", view, move |view, window, cx| {
            view.run_step(id, window, cx)
        })
        .disabled(run_disabled),
        PopupMenuItem::separator(),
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
    fn check_count_reads_naturally() {
        assert_eq!(check_count(0), "No checks");
        assert_eq!(check_count(1), "1 check");
        assert_eq!(check_count(3), "3 checks");
    }
}
