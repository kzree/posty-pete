//! How steps and endpoints show the saved request they point at.

use std::sync::Arc;

use domain::{
    collection::Collection,
    request::HttpMethod,
    test_suite::{BrokenReference, ReferenceProblem, RequestRef, TestSuite},
};
use gpui::{AnyElement, App, IntoElement, ParentElement as _, SharedString, Styled as _, div, px};
use gpui_component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex};
use uuid::Uuid;

use super::{
    TestSuiteView,
    request_picker::{RequestItem, request_items},
};
use crate::ui::method_label::method_label;

const DELETED_REQUEST: &str = "Deleted request";

/// The request part of a step or endpoint row.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::test_suite_view) struct RequestColumns {
    pub(in crate::test_suite_view) request: RequestRef,
    pub(in crate::test_suite_view) name: SharedString,
    /// `None` when the request is gone.
    pub(in crate::test_suite_view) method: Option<HttpMethod>,
    /// The collection and folders holding the request.
    pub(in crate::test_suite_view) location: Option<SharedString>,
    pub(in crate::test_suite_view) problem: Option<ReferenceProblem>,
}

impl RequestColumns {
    /// The columns of the step or endpoint `id`, named `name` if given, else
    /// after its request. `broken` is the suite's [`domain::test_suite::references`].
    pub(in crate::test_suite_view) fn new(
        id: Uuid,
        request: RequestRef,
        name: Option<&str>,
        broken: &[BrokenReference],
        collections: &[Arc<Collection>],
    ) -> Self {
        let found = request_details(request, collections);
        let name = name
            .or(found.as_ref().map(|found| found.name.as_str()))
            .unwrap_or(DELETED_REQUEST);
        Self {
            request,
            name: SharedString::from(name.to_string()),
            method: found.as_ref().map(|found| found.method),
            location: found.and_then(|found| found.location),
            problem: broken.iter().find(|b| b.id == id).map(|b| b.problem),
        }
    }
}

/// A step's or endpoint's request as rows show it.
struct RequestDetails {
    method: HttpMethod,
    name: String,
    location: Option<SharedString>,
}

/// `None` when the request is gone.
fn request_details(request: RequestRef, collections: &[Arc<Collection>]) -> Option<RequestDetails> {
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

fn problem_text(problem: ReferenceProblem) -> &'static str {
    match problem {
        ReferenceProblem::Missing => "Request was deleted",
        ReferenceProblem::OtherCollection => "Request is in another collection",
    }
}

/// The method, or a warning when the request is gone.
pub(in crate::test_suite_view) fn render_request_leading(
    columns: &RequestColumns,
    cx: &App,
) -> AnyElement {
    match columns.method {
        Some(method) => method_label(method, cx).into_any_element(),
        None => div()
            .w(px(52.))
            .flex_none()
            .child(
                Icon::new(IconName::TriangleAlert)
                    .small()
                    .text_color(cx.theme().warning),
            )
            .into_any_element(),
    }
}

/// The line under the name: the problem, or else the request's location.
pub(in crate::test_suite_view) fn render_request_details(
    columns: &RequestColumns,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let details = match columns.problem {
        Some(problem) => h_flex()
            .gap_1()
            .text_color(theme.warning)
            .child(Icon::new(IconName::TriangleAlert).xsmall())
            .child(problem_text(problem))
            .into_any_element(),
        None => div()
            .min_w_0()
            .truncate()
            .child(columns.location.clone().unwrap_or_default())
            .into_any_element(),
    };
    div()
        .text_xs()
        .text_color(theme.muted_foreground)
        .child(details)
        .into_any_element()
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
