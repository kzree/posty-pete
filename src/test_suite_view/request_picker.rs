use std::{cell::Cell, rc::Rc, sync::Arc};

use domain::{
    collection::Collection,
    request::HttpMethod,
    test_suite::{ReferenceProblem, RequestRef, TestSuite},
};
use gpui::{
    App, AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Window, div, px,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    dialog::{DialogAction, DialogClose, DialogDescription, DialogFooter},
    form::{field, v_form},
    h_flex,
    searchable_list::SearchableListItem,
    select::{SearchableVec, Select, SelectEvent, SelectState},
};

use super::TestSuiteView;
use crate::ui::{location_select::confirm_on_enter, method_label::method_label};

pub const DELETED_REQUEST: &str = "Deleted request";

/// A step's or endpoint's request as rows show it.
pub struct RequestDetails {
    pub method: HttpMethod,
    pub name: String,
    /// The collection and folders holding it.
    pub location: Option<SharedString>,
}

/// `None` when the request is gone.
pub fn request_details(
    request: RequestRef,
    collections: &[Arc<Collection>],
) -> Option<RequestDetails> {
    let (collection, saved) = request.find(collections)?;
    let location = collection
        .request_paths()
        .into_iter()
        .find(|(s, _)| s.id == saved.id)
        .map(|(_, path)| SharedString::from(path));
    Some(RequestDetails {
        method: saved.request.method,
        name: saved.name.clone(),
        location,
    })
}

pub fn problem_text(problem: ReferenceProblem) -> &'static str {
    match problem {
        ReferenceProblem::Missing => "Request was deleted",
        ReferenceProblem::OtherCollection => "Request is in another collection",
    }
}

/// Why nothing can be added from the picker.
pub fn no_requests_hint(suite: &TestSuite) -> &'static str {
    match suite.collection_id {
        Some(_) => "This collection has no saved requests",
        None => "There are no saved requests",
    }
}

impl TestSuiteView {
    /// The requests a step or endpoint can use: the suite's collection's, or
    /// every collection's for a standalone suite.
    pub(super) fn pickable_requests(&self) -> Vec<RequestItem> {
        let only = self.draft.as_ref().and_then(|suite| suite.collection_id);
        request_items(&self.collections, only)
    }
}

#[derive(Clone)]
pub struct RequestItem {
    request: RequestRef,
    method: HttpMethod,
    name: SharedString,
    location: SharedString,
}

impl RequestItem {
    #[cfg(test)]
    pub fn request(&self) -> RequestRef {
        self.request
    }
}

impl SearchableListItem for RequestItem {
    type Value = RequestRef;

    fn title(&self) -> SharedString {
        format!("{} {} · {}", self.method.as_str(), self.name, self.location).into()
    }

    fn render(&self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        h_flex()
            .min_w_0()
            .gap_2()
            .child(method_label(self.method, cx))
            .child(div().flex_none().child(self.name.clone()))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.location.clone()),
            )
    }

    fn value(&self) -> &RequestRef {
        &self.request
    }
}

type RequestSelect = SelectState<SearchableVec<RequestItem>>;

/// Every saved request in tree order: the collection `only`'s, or every
/// collection's for `None`.
pub fn request_items(
    collections: &[Arc<Collection>],
    only: Option<uuid::Uuid>,
) -> Vec<RequestItem> {
    collections
        .iter()
        .filter(|collection| only.is_none_or(|id| id == collection.id))
        .flat_map(|collection| {
            collection
                .request_paths()
                .into_iter()
                .map(|(saved, location)| RequestItem {
                    request: RequestRef {
                        collection_id: collection.id,
                        request_id: saved.id,
                    },
                    method: saved.request.method,
                    name: saved.name.clone().into(),
                    location: location.into(),
                })
        })
        .collect()
}

pub struct PickerText {
    pub title: SharedString,
    pub description: Option<SharedString>,
    pub confirm: &'static str,
}

/// Asks for one of `items`, with `current` selected if given. `on_pick` gets
/// the chosen request unless it's `current`.
pub fn open_request_picker(
    text: PickerText,
    items: Vec<RequestItem>,
    current: Option<RequestRef>,
    on_pick: impl Fn(RequestRef, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let selected = current
        .and_then(|current| items.iter().position(|item| item.request == current))
        .map(gpui_component::IndexPath::new);
    let select = cx.new(|cx| {
        SelectState::new(SearchableVec::new(items), selected, window, cx).searchable(true)
    });
    let footer = cx.new(|cx| PickerFooter::new(select.clone(), current, text.confirm, cx));
    let confirm = Rc::new({
        let select = select.clone();
        move |window: &mut Window, cx: &mut App| {
            let Some(request) = picked(&select, current, cx) else {
                return false;
            };
            on_pick(request, window, cx);
            true
        }
    });
    let PickerText {
        title, description, ..
    } = text;
    // The builder reruns on every rebuild of the dialog layer.
    let initial_focus = Cell::new(true);

    window.open_dialog(cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            select.focus_handle(cx).focus(window, cx);
        }
        let (confirm_on_ok, confirm_on_enter_key) = (confirm.clone(), confirm.clone());
        let dialog = dialog.title(title.clone()).w(px(480.));
        let dialog = match &description {
            Some(description) => dialog.child(DialogDescription::new().child(description.clone())),
            None => dialog,
        };
        dialog
            .child(
                v_form().child(
                    field().label("Request").child(confirm_on_enter(
                        Select::new(&select)
                            .placeholder("Choose a request")
                            .search_placeholder("Search requests")
                            .empty(|_, cx| {
                                div()
                                    .p_2()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("No matching requests")
                            }),
                        move |window, cx| {
                            if confirm_on_enter_key(window, cx) {
                                window.close_dialog(cx);
                            }
                        },
                    )),
                ),
            )
            .footer(footer.clone())
            .on_ok(move |_, window, cx| confirm_on_ok(window, cx))
    });
}

fn picked(
    select: &Entity<RequestSelect>,
    current: Option<RequestRef>,
    cx: &App,
) -> Option<RequestRef> {
    let selected = select.read(cx).selected_value().copied()?;
    (Some(selected) != current).then_some(selected)
}

/// A view of its own, so the confirm button re-renders as the selection changes.
struct PickerFooter {
    select: Entity<RequestSelect>,
    current: Option<RequestRef>,
    confirm: &'static str,
    _subscription: Subscription,
}

impl PickerFooter {
    fn new(
        select: Entity<RequestSelect>,
        current: Option<RequestRef>,
        confirm: &'static str,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe(&select, |_, _, _: &SelectEvent<_>, cx| cx.notify());
        Self {
            select,
            current,
            confirm,
            _subscription: subscription,
        }
    }
}

impl Render for PickerFooter {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let nothing = picked(&self.select, self.current, cx).is_none();
        DialogFooter::new()
            .child(DialogClose::new().child(Button::new("request-picker-cancel").label("Cancel")))
            .child(
                DialogAction::new().child(
                    Button::new("request-picker-confirm")
                        .primary()
                        .label(self.confirm)
                        .disabled(nothing),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use domain::{
        collection::{Folder, Item, SavedRequest},
        request::Request,
    };

    use super::*;

    #[test]
    fn items_list_requests_in_tree_order_optionally_of_one_collection() {
        let mut api = Collection::new("API");
        let folder = Folder::new("Users");
        let folder_id = folder.id;
        api.add_item(None, Item::Folder(folder));
        api.add_item(
            Some(folder_id),
            Item::Request(SavedRequest::new("Get user", Request::default())),
        );
        api.add_item(
            None,
            Item::Request(SavedRequest::new("Health", Request::default())),
        );
        let mut other = Collection::new("Other");
        other.add_item(
            None,
            Item::Request(SavedRequest::new("Ping", Request::default())),
        );
        let api_id = api.id;
        let collections = vec![Arc::new(api), Arc::new(other)];

        let titles = |only| -> Vec<String> {
            request_items(&collections, only)
                .iter()
                .map(|item| item.title().to_string())
                .collect()
        };
        assert_eq!(
            titles(None),
            [
                "GET Get user · API / Users",
                "GET Health · API",
                "GET Ping · Other"
            ]
        );
        assert_eq!(titles(Some(api_id)).len(), 2);
        assert!(
            request_items(&collections, Some(api_id))
                .iter()
                .all(|item| item.request().collection_id == api_id)
        );
    }
}
