//! Dragging step and endpoint rows to reorder them: the payload, the chip
//! that follows the pointer, and the drop zones that show where it lands.

use domain::request::HttpMethod;
use gpui::{
    AppContext as _, Context, InteractiveElement, IntoElement, ParentElement, Pixels, Point,
    Render, SharedString, StatefulInteractiveElement, Styled, WeakEntity, Window, div, px,
    relative,
};
use gpui_component::{ActiveTheme, h_flex};
use uuid::Uuid;

use super::TestSuiteView;
use crate::ui::method_label::method_label;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::test_suite_view) enum Place {
    Before,
    After,
}

/// Where a row at index `from` ends up when dropped `place` the row at
/// `row`, as the `to` of [`domain::test_suite::move_step`] or
/// [`domain::test_suite::move_endpoint`]; `None` if it stays put.
pub(in crate::test_suite_view) fn drop_index(
    from: usize,
    row: usize,
    place: Place,
) -> Option<usize> {
    let insert = match place {
        Place::Before => row,
        Place::After => row + 1,
    };
    let to = if insert > from { insert - 1 } else { insert };
    (to != from).then_some(to)
}

/// The payload of a step or endpoint row being dragged. Steps and
/// endpoints never share a page, so one type serves both.
#[derive(Clone)]
pub(in crate::test_suite_view) struct DraggedRow {
    pub(in crate::test_suite_view) id: Uuid,
    pub(in crate::test_suite_view) index: usize,
    pub(in crate::test_suite_view) name: SharedString,
    pub(in crate::test_suite_view) method: Option<HttpMethod>,
}

/// Moves the row with this id to an index, saving at once.
pub(in crate::test_suite_view) type MoveRow =
    fn(&mut TestSuiteView, Uuid, usize, &mut Context<TestSuiteView>);

/// Makes dragging `source` carry `dragged`, with a chip under the pointer.
pub(in crate::test_suite_view) fn drag_source<E: StatefulInteractiveElement>(
    source: E,
    dragged: DraggedRow,
) -> E {
    source.on_drag(dragged, |dragged, grab, _, cx| {
        let preview = DragPreview {
            row: dragged.clone(),
            grab,
        };
        cx.new(|_| preview)
    })
}

/// The upper and lower halves of row `row`, for a `relative` row: dropping
/// on one moves the dragged row before or after it, and a line shows there
/// while that would move it.
pub(in crate::test_suite_view) fn drop_zones(
    row: usize,
    view: &WeakEntity<TestSuiteView>,
    move_row: MoveRow,
) -> [impl IntoElement; 2] {
    [Place::Before, Place::After].map(|place| drop_zone(place, row, view.clone(), move_row))
}

fn drop_zone(
    place: Place,
    row: usize,
    view: WeakEntity<TestSuiteView>,
    move_row: MoveRow,
) -> impl IntoElement {
    let zone = div().absolute().left_0().right_0().h(relative(0.5));
    let zone = match place {
        Place::Before => zone.top_0(),
        Place::After => zone.bottom_0(),
    };
    zone.drag_over::<DraggedRow>(move |style, dragged, _, cx| {
        if drop_index(dragged.index, row, place).is_none() {
            return style;
        }
        let style = match place {
            Place::Before => style.border_t_2(),
            Place::After => style.border_b_2(),
        };
        style.border_color(cx.theme().drag_border)
    })
    .on_drop(move |dragged: &DraggedRow, _, cx| {
        if let Some(to) = drop_index(dragged.index, row, place) {
            let id = dragged.id;
            view.update(cx, |view, cx| move_row(view, id, to, cx)).ok();
        }
    })
}

/// The chip that follows the pointer while a row is dragged.
struct DragPreview {
    row: DraggedRow,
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
                    .children(self.row.method.map(|method| method_label(method, cx)))
                    .child(div().min_w_0().truncate().child(self.row.name.clone())),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_index_accounts_for_the_removed_row() {
        assert_eq!(drop_index(0, 2, Place::After), Some(2));
        assert_eq!(drop_index(0, 2, Place::Before), Some(1));
        assert_eq!(drop_index(3, 0, Place::Before), Some(0));
        assert_eq!(drop_index(3, 1, Place::After), Some(2));
        assert_eq!(drop_index(1, 1, Place::Before), None);
        assert_eq!(drop_index(1, 1, Place::After), None);
        assert_eq!(drop_index(1, 0, Place::After), None);
        assert_eq!(drop_index(1, 2, Place::Before), None);
    }
}
