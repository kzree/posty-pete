use std::{collections::HashSet, sync::Arc};

use domain::{
    collection::Collection,
    test_suite::{SuiteType, TestSuite},
    text::count_text,
};
use gpui::{
    App, Context, ElementId, IntoElement, ParentElement, SharedString, Styled, Window, div, px,
};
use gpui_component::{
    ActiveTheme, IndexPath, Sizable, StyledExt, h_flex,
    list::{ListDelegate, ListItem, ListState},
};
use uuid::Uuid;

use super::groups::{GroupId, Row, RowKey, group, rows};
use crate::{load_state::LoadState, sidebar::chevron, ui::suite_icon::suite_icon};

pub(super) struct TestsDelegate {
    suites: Vec<Arc<TestSuite>>,
    pub(super) collections: Vec<Arc<Collection>>,
    pub(super) load_state: LoadState,
    collapsed: HashSet<GroupId>,
    rows: Vec<Row>,
}

impl Default for TestsDelegate {
    fn default() -> Self {
        Self {
            suites: Vec::new(),
            collections: Vec::new(),
            load_state: LoadState::Loading,
            collapsed: HashSet::new(),
            rows: Vec::new(),
        }
    }
}

impl TestsDelegate {
    pub(super) fn set_suites(
        &mut self,
        suites: Vec<Arc<TestSuite>>,
        collections: Vec<Arc<Collection>>,
        load_state: LoadState,
    ) {
        self.suites = suites;
        self.collections = collections;
        self.load_state = load_state;
        self.rebuild_rows();
    }

    pub(super) fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub(super) fn row(&self, ix: IndexPath) -> Option<&Row> {
        self.rows.get(ix.row)
    }

    pub(super) fn index_of(&self, key: RowKey) -> Option<IndexPath> {
        self.rows
            .iter()
            .position(|row| row.key() == key)
            .map(IndexPath::new)
    }

    pub(super) fn suite_name(&self, id: Uuid) -> Option<String> {
        self.suites
            .iter()
            .find(|suite| suite.id == id)
            .map(|suite| suite.name.clone())
    }

    pub(super) fn toggle(&mut self, id: GroupId) {
        if !self.collapsed.remove(&id) {
            self.collapsed.insert(id);
        }
        self.rebuild_rows();
    }

    /// The group suite `id` is listed in.
    pub(super) fn group_of(&self, id: Uuid) -> Option<GroupId> {
        let suite = self.suites.iter().find(|suite| suite.id == id)?;
        let collection = suite.collection_id.filter(|id| {
            self.collections
                .iter()
                .any(|collection| collection.id == *id)
        });
        Some(collection.map_or(GroupId::Standalone, GroupId::Collection))
    }

    pub(super) fn expand(&mut self, id: GroupId) {
        if self.collapsed.remove(&id) {
            self.rebuild_rows();
        }
    }

    fn rebuild_rows(&mut self) {
        self.rows = rows(&group(&self.suites, &self.collections), &self.collapsed);
    }
}

impl ListDelegate for TestsDelegate {
    type Item = ListItem;

    fn items_count(&self, _section: usize, _cx: &App) -> usize {
        self.rows.len()
    }

    fn render_item(
        &mut self,
        ix: IndexPath,
        _window: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<ListItem> {
        Some(match self.rows.get(ix.row)? {
            Row::Group {
                id,
                name,
                count,
                expanded,
            } => render_group(*id, name.clone(), *count, *expanded, cx),
            Row::Suite {
                id,
                name,
                suite_type,
                ..
            } => render_suite(*id, name.clone(), *suite_type, cx),
        })
    }

    /// The panel shows its own empty and failed states.
    fn render_empty(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        div()
    }

    fn set_selected_index(
        &mut self,
        _ix: Option<IndexPath>,
        _window: &mut Window,
        _cx: &mut Context<ListState<Self>>,
    ) {
    }
}

/// Every row's height, so the list's single measured height fits any row.
const ROW_HEIGHT: f32 = 24.;
/// Chevron slot width plus the gap after it, so a suite's icon sits under
/// its group's name.
const INDENT: f32 = 16.;

fn row_item(id: impl Into<ElementId>) -> ListItem {
    ListItem::new(id).h(px(ROW_HEIGHT)).text_xs()
}

fn type_label(suite_type: SuiteType) -> &'static str {
    match suite_type {
        SuiteType::Api => "API test suite",
        SuiteType::Load => "load test",
    }
}

fn group_label(name: &str, count: usize, expanded: bool) -> String {
    let state = if expanded { "expanded" } else { "collapsed" };
    let suites = count_text(count as u64, "suite", "suites");
    format!("{name}, {suites}, {state}")
}

fn render_group(
    id: GroupId,
    name: SharedString,
    count: usize,
    expanded: bool,
    cx: &App,
) -> ListItem {
    let element_id: SharedString = match id {
        GroupId::Collection(id) => format!("tests-group-{id}").into(),
        GroupId::Standalone => "tests-group-standalone".into(),
    };
    row_item(element_id)
        .accessibility_label(group_label(&name, count, expanded))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .gap_1()
                .font_medium()
                .text_color(cx.theme().muted_foreground)
                .child(chevron(expanded))
                .child(div().flex_1().min_w_0().truncate().child(name))
                .child(count.to_string()),
        )
}

fn render_suite(id: Uuid, name: SharedString, suite_type: SuiteType, cx: &App) -> ListItem {
    row_item(id)
        .accessibility_label(format!("{name}, {}", type_label(suite_type)))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .gap_1p5()
                .pl(px(INDENT))
                .child(
                    suite_icon(suite_type)
                        .xsmall()
                        .text_color(cx.theme().muted_foreground),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(cx.theme().foreground)
                        .child(name),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_label_counts_suites() {
        assert_eq!(group_label("Shop", 1, true), "Shop, 1 suite, expanded");
        assert_eq!(group_label("Shop", 3, false), "Shop, 3 suites, collapsed");
    }
}
