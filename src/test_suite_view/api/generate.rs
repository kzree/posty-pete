//! Generating steps from the saved requests in a collection or folder.

use std::{cell::Cell, rc::Rc, sync::Arc};

use domain::{
    collection::{Collection, Location},
    test_suite::{self, Step},
    text::count_text,
};
use gpui::{
    App, AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _, Render,
    SharedString, Subscription, Window, px,
};
use gpui_component::{
    Disableable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    dialog::{DialogAction, DialogClose, DialogDescription, DialogFooter},
    form::{field, v_form},
    select::SelectEvent,
};
use uuid::Uuid;

use crate::test_suite_view::TestSuiteView;
use crate::ui::location_select::{
    LocationSelect, confirm_on_enter, folder_locations, location_select, new_location_select,
};

/// The steps generated from `location`; none if it's gone.
pub(in crate::test_suite_view) fn steps_from(
    collections: &[Arc<Collection>],
    location: Location,
) -> Vec<Step> {
    let Location::Folder {
        collection_id,
        folder_id,
    } = location
    else {
        return Vec::new();
    };
    collections
        .iter()
        .find(|c| c.id == collection_id)
        .and_then(|collection| test_suite::generated_steps(collection, folder_id))
        .unwrap_or_default()
}

/// "Add 3 steps", or `None` when there's nothing to add.
pub(in crate::test_suite_view) fn confirm_label(count: usize) -> Option<SharedString> {
    match count {
        0 => None,
        n => Some(format!("Add {}", count_text(n as u64, "step", "steps")).into()),
    }
}

impl TestSuiteView {
    /// Appends a step checking for a 2xx status for each saved request in
    /// the folder, or the whole collection for `None`, in tree order.
    pub fn generate_steps(
        &mut self,
        collection_id: Uuid,
        folder_id: Option<Uuid>,
        cx: &mut Context<Self>,
    ) {
        let location = Location::Folder {
            collection_id,
            folder_id,
        };
        let steps = steps_from(&self.collections, location);
        self.commit(cx, |suite| {
            let id = suite.id;
            test_suite::add_steps(std::slice::from_mut(suite), id, steps)
        });
    }

    /// The collections whose requests the suite can use.
    fn generate_sources(&self) -> Vec<Arc<Collection>> {
        let only = self.draft.as_ref().and_then(|suite| suite.collection_id);
        self.collections
            .iter()
            .filter(|c| only.is_none_or(|id| id == c.id))
            .cloned()
            .collect()
    }

    pub(in crate::test_suite_view) fn open_generate_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let collections = self.generate_sources();
        let locations = folder_locations(&collections, None);
        let Some(first) = collections.first().map(|c| Location::Folder {
            collection_id: c.id,
            folder_id: None,
        }) else {
            return;
        };
        let select = new_location_select(locations, first, window, cx);
        let footer = cx.new(|cx| GenerateFooter::new(select.clone(), collections.clone(), cx));
        let view = cx.weak_entity();
        let confirm = Rc::new({
            let select = select.clone();
            move |_: &mut Window, cx: &mut App| {
                let location = select_location(&select, cx);
                let Location::Folder {
                    collection_id,
                    folder_id,
                } = location
                else {
                    return false;
                };
                if steps_from(&collections, location).is_empty() {
                    return false;
                }
                view.update(cx, |view, cx| {
                    view.generate_steps(collection_id, folder_id, cx)
                })
                .is_ok()
            }
        });
        let initial_focus = Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                select.focus_handle(cx).focus(window, cx);
            }
            let (confirm_on_ok, confirm_on_enter_key) = (confirm.clone(), confirm.clone());
            dialog
                .title("Generate steps")
                .w(px(440.))
                .child(DialogDescription::new().child(
                    "Adds a step for each saved request in the collection or folder, \
                     subfolders included. Each step checks that the status is 2xx.",
                ))
                .child(v_form().child(field().label("From").child(confirm_on_enter(
                    location_select(&select),
                    move |window, cx| {
                        if confirm_on_enter_key(window, cx) {
                            window.close_dialog(cx);
                        }
                    },
                ))))
                .footer(footer.clone())
                .on_ok(move |_, window, cx| confirm_on_ok(window, cx))
        });
    }
}

fn select_location(select: &Entity<LocationSelect>, cx: &App) -> Location {
    select
        .read(cx)
        .selected_value()
        .copied()
        .unwrap_or(Location::NewCollection)
}

/// A view of its own, so the confirm button counts the steps of the
/// selected folder.
struct GenerateFooter {
    select: Entity<LocationSelect>,
    collections: Vec<Arc<Collection>>,
    _subscription: Subscription,
}

impl GenerateFooter {
    fn new(
        select: Entity<LocationSelect>,
        collections: Vec<Arc<Collection>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe(&select, |_, _, _: &SelectEvent<_>, cx| cx.notify());
        Self {
            select,
            collections,
            _subscription: subscription,
        }
    }
}

impl Render for GenerateFooter {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = steps_from(&self.collections, select_location(&self.select, cx)).len();
        let label = confirm_label(count);
        DialogFooter::new()
            .child(DialogClose::new().child(Button::new("generate-steps-cancel").label("Cancel")))
            .child(
                DialogAction::new().child(
                    Button::new("generate-steps-confirm")
                        .primary()
                        .label(label.clone().unwrap_or("No requests here".into()))
                        .disabled(label.is_none()),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirm_label_counts_steps() {
        assert_eq!(confirm_label(0), None);
        assert_eq!(confirm_label(1), Some("Add 1 step".into()));
        assert_eq!(confirm_label(4), Some("Add 4 steps".into()));
    }
}
