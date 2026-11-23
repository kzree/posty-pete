use domain::{
    test_suite::{ReferenceProblem, StepProgress},
    text::count_text,
};
use gpui::{
    AnyElement, App, Context, Div, ElementId, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, Stateful, StatefulInteractiveElement, Styled, WeakEntity, div,
    prelude::FluentBuilder as _,
};
use gpui_component::{
    ActiveTheme, IconName, Sizable,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    h_flex,
    menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem},
    v_flex,
};
use uuid::Uuid;

use super::StepRow;
use crate::{
    test_suite_view::{
        TestSuiteView, TestSuiteViewEvent,
        request_ref::{render_request_details, render_request_leading},
        row_drag::{DraggedRow, drag_source, drop_zones},
        run::step_status,
    },
    ui::context_menu::{emit_item, update_item},
};

fn check_count(count: usize) -> SharedString {
    match count {
        0 => "No checks".into(),
        n => count_text(n as u64, "check", "checks").into(),
    }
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
    let muted = cx.theme().muted_foreground;
    let id = row.id;
    let leading = render_request_leading(&row.columns, cx);
    let details = render_request_details(&row.columns, cx);
    let name = row.columns.name.clone();
    let menu_view = view.clone();
    let context_view = view.clone();
    let element_id = SharedString::from(format!("test-suite-step-{id}"));
    let menu_row = row.clone();
    let context_row = row.clone();
    let dragged = DraggedRow {
        id,
        index,
        name: name.clone(),
        method: row.columns.method,
    };
    let row_element = row_frame(element_id.clone(), name.clone(), selected, cx).relative();
    drag_source(row_element, dragged)
        .on_click(cx.listener(move |this, _, window, cx| this.select_step(Some(id), window, cx)))
        .child(
            Checkbox::new(("test-suite-step-enabled", index))
                .checked(row.enabled)
                .accessibility_label(format!("Run “{name}”"))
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
                        .child(name.clone()),
                )
                .child(details),
        )
        .when(row.columns.problem.is_some(), |this| {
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
                .accessibility_label(format!("More for “{name}”"))
                .dropdown_menu(move |menu, _, cx| {
                    row_menu(menu, &menu_view, &menu_row, index, count, cx)
                }),
        )
        .children(drop_zones(index, view, TestSuiteView::move_step))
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
    let request = row.columns.request;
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
        .disabled(row.columns.problem == Some(ReferenceProblem::Missing)),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_count_reads_naturally() {
        assert_eq!(check_count(0), "No checks");
        assert_eq!(check_count(1), "1 check");
        assert_eq!(check_count(3), "3 checks");
    }
}
