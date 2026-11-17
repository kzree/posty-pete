mod delegate;
mod groups;
mod menu;

use std::sync::Arc;

use domain::{
    collection::Collection,
    test_suite::{SuiteType, TestSuite},
};
use gpui::{
    Anchor, AppContext, Context, Entity, EventEmitter, InteractiveElement, IntoElement,
    ParentElement, Render, Styled, Subscription, Window, div,
};
use gpui_component::{
    ActiveTheme, IconName, Sizable,
    button::{Button, ButtonVariants},
    list::{List, ListEvent, ListState},
    menu::{ContextMenuExt, DropdownMenu, PopupMenu},
    v_flex,
};
use uuid::Uuid;

use super::{panel_header, placeholder};
use crate::{
    collections::LoadState,
    ui::{context_menu::update_item, suite_icon::suite_icon},
};
use delegate::TestsDelegate;
use groups::{GroupId, Row, RowKey};
use menu::{GENERATE_LABEL, context_menu, create_items, new_label};

pub enum TestsPanelEvent {
    /// `collection_id` is `None` for a standalone suite.
    Create {
        suite_type: SuiteType,
        collection_id: Option<Uuid>,
    },
    /// A new API test suite in the collection, with a step for each of its
    /// saved requests.
    Generate {
        collection_id: Uuid,
    },
    Open(Uuid),
    Rename {
        id: Uuid,
        name: String,
    },
    Duplicate(Uuid),
    Delete(Uuid),
}

/// The sidebar's Tests tab: test suites grouped by collection.
pub struct TestsPanel {
    list: Entity<ListState<TestsDelegate>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<TestsPanelEvent> for TestsPanel {}

impl TestsPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let list = cx.new(|cx| ListState::new(TestsDelegate::default(), window, cx));
        let list_sub = cx.subscribe_in(&list, window, |this, list, event, window, cx| {
            if let ListEvent::Confirm(ix) = event {
                match list.read(cx).delegate().row(*ix).cloned() {
                    Some(Row::Group { id, .. }) => {
                        this.update_rows(window, cx, |delegate| delegate.toggle(id))
                    }
                    Some(Row::Suite { id, .. }) => cx.emit(TestsPanelEvent::Open(id)),
                    None => {}
                }
            }
        });
        Self {
            list,
            _subscriptions: vec![list_sub],
        }
    }

    /// `suites` sorted by name, `collections` in library order.
    pub fn set_suites(
        &mut self,
        suites: Vec<Arc<TestSuite>>,
        collections: Vec<Arc<Collection>>,
        load_state: LoadState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_rows(window, cx, |delegate| {
            delegate.set_suites(suites, collections, load_state)
        });
        self.list.update(cx, |list, cx| {
            list.set_right_clicked_index(None, window, cx)
        });
    }

    /// Expands the group holding suite `id`.
    pub fn reveal(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.list.update(cx, |list, cx| {
            let delegate = list.delegate_mut();
            if let Some(group) = delegate.group_of(id) {
                delegate.expand(group);
            }
            cx.notify();
        });
    }

    /// Selects suite `id`'s row if it's shown. `None` clears a selected
    /// suite, but keeps a selected group.
    pub fn set_selected(&mut self, id: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        self.list.update(cx, |list, cx| {
            let delegate = list.delegate();
            let ix = match id {
                Some(id) => delegate.index_of(RowKey::Suite(id)),
                None => list
                    .selected_index()
                    .filter(|ix| matches!(delegate.row(*ix), Some(Row::Group { .. }))),
            };
            if list.selected_index() != ix {
                list.set_selected_index(ix, window, cx);
                cx.notify();
            }
        });
    }

    /// Expands the group the suite goes in, then asks for it.
    pub fn create(
        &mut self,
        suite_type: SuiteType,
        collection_id: Option<Uuid>,
        cx: &mut Context<Self>,
    ) {
        let group = collection_id.map_or(GroupId::Standalone, GroupId::Collection);
        self.list.update(cx, |list, cx| {
            list.delegate_mut().expand(group);
            cx.notify();
        });
        cx.emit(TestsPanelEvent::Create {
            suite_type,
            collection_id,
        });
    }

    /// Expands the collection's group, then asks for a suite generated from
    /// its requests.
    pub fn generate(&mut self, collection_id: Uuid, cx: &mut Context<Self>) {
        self.list.update(cx, |list, cx| {
            list.delegate_mut()
                .expand(GroupId::Collection(collection_id));
            cx.notify();
        });
        cx.emit(TestsPanelEvent::Generate { collection_id });
    }

    /// Keeps the selected suite or group selected as rows come and go.
    fn update_rows(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut TestsDelegate),
    ) {
        self.list.update(cx, |list, cx| {
            let selected = list
                .selected_index()
                .and_then(|ix| list.delegate().row(ix))
                .map(Row::key);
            f(list.delegate_mut());
            let ix = selected.and_then(|key| list.delegate().index_of(key));
            list.set_selected_index(ix, window, cx);
            cx.notify();
        });
        cx.notify();
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = cx.weak_entity();
        let collections: Vec<(Uuid, String)> = self
            .list
            .read(cx)
            .delegate()
            .collections
            .iter()
            .map(|collection| (collection.id, collection.name.clone()))
            .collect();
        let new_button = Button::new("tests-new")
            .ghost()
            .xsmall()
            .icon(IconName::Plus)
            .tooltip("New")
            .accessibility_label("New")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, cx| {
                let menu = create_items(&panel, None)
                    .into_iter()
                    .fold(menu, PopupMenu::item);
                if collections.is_empty() {
                    return menu;
                }
                let menu = [SuiteType::Api, SuiteType::Load].into_iter().fold(
                    menu.separator(),
                    |menu, suite_type| {
                        let (panel, collections) = (panel.clone(), collections.clone());
                        menu.submenu_with_icon(
                            Some(suite_icon(suite_type)),
                            format!("{} in", new_label(suite_type)),
                            window,
                            cx,
                            move |menu, _, _| {
                                collections.iter().fold(menu, |menu, (id, name)| {
                                    let id = *id;
                                    menu.item(update_item(
                                        name.clone(),
                                        &panel,
                                        move |panel, _, cx| panel.create(suite_type, Some(id), cx),
                                    ))
                                })
                            },
                        )
                    },
                );
                let (panel, collections) = (panel.clone(), collections.clone());
                menu.separator().submenu(
                    format!("{GENERATE_LABEL} from"),
                    window,
                    cx,
                    move |menu, _, _| {
                        collections.iter().fold(menu, |menu, (id, name)| {
                            let id = *id;
                            menu.item(update_item(name.clone(), &panel, move |panel, _, cx| {
                                panel.generate(id, cx)
                            }))
                        })
                    },
                )
            });
        panel_header("Tests", new_button, cx)
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let button = |suite_type: SuiteType, id: &'static str, cx: &mut Context<Self>| {
            Button::new(id)
                .outline()
                .small()
                .icon(suite_icon(suite_type))
                .label(new_label(suite_type))
                .on_click(cx.listener(move |this, _, _, cx| this.create(suite_type, None, cx)))
        };
        v_flex()
            .p_3()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("Check responses step by step, or put your endpoints under load."),
            )
            .child(
                v_flex()
                    .items_start()
                    .gap_2()
                    .child(button(SuiteType::Api, "tests-empty-new-api", cx))
                    .child(button(SuiteType::Load, "tests-empty-new-load", cx)),
            )
    }
}

impl Render for TestsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let delegate = self.list.read(cx).delegate();
        let (load_state, empty) = (delegate.load_state, delegate.rows().is_empty());
        let panel = cx.weak_entity();
        let list = self.list.downgrade();
        let content = if empty && load_state == LoadState::Loaded {
            self.render_empty(cx).into_any_element()
        } else {
            div()
                .id("tests-list")
                .flex_1()
                .min_h_0()
                .child(List::new(&self.list).size_full())
                .context_menu(move |menu, window, cx| context_menu(&panel, &list, menu, window, cx))
                .into_any_element()
        };
        v_flex()
            .size_full()
            .child(self.render_header(cx))
            .children(
                (load_state == LoadState::Failed)
                    .then(|| placeholder("Couldn't load test suites.", cx)),
            )
            .child(content)
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use domain::test_suite::SuiteKind;
    use gpui::{TestAppContext, VisualTestContext};
    use gpui_component::IndexPath;

    use super::*;
    use crate::test_support::open_view;

    #[derive(Debug, PartialEq)]
    enum Emitted {
        Create(SuiteType, Option<Uuid>),
        Open(Uuid),
    }

    fn open_panel(
        cx: &mut TestAppContext,
    ) -> (
        Entity<TestsPanel>,
        Rc<RefCell<Vec<Emitted>>>,
        &mut VisualTestContext,
    ) {
        let (panel, cx) = open_view(cx, TestsPanel::new);
        let emitted = Rc::new(RefCell::new(Vec::new()));
        let sink = emitted.clone();
        cx.update(|_, cx| {
            cx.subscribe(&panel, move |_, event: &TestsPanelEvent, _| match event {
                TestsPanelEvent::Create {
                    suite_type,
                    collection_id,
                } => sink
                    .borrow_mut()
                    .push(Emitted::Create(*suite_type, *collection_id)),
                TestsPanelEvent::Open(id) => sink.borrow_mut().push(Emitted::Open(*id)),
                _ => {}
            })
            .detach()
        });
        (panel, emitted, cx)
    }

    fn row_count(panel: &Entity<TestsPanel>, cx: &mut VisualTestContext) -> usize {
        panel.read_with(cx, |panel, cx| panel.list.read(cx).delegate().rows().len())
    }

    fn confirm(panel: &Entity<TestsPanel>, row: usize, cx: &mut VisualTestContext) {
        panel.update_in(cx, |panel, window, cx| {
            panel.list.update(cx, |list, cx| {
                list.set_selected_index(Some(IndexPath::new(row)), window, cx);
                cx.emit(ListEvent::Confirm(IndexPath::new(row)));
            })
        });
        cx.run_until_parked();
    }

    #[gpui::test]
    fn create_expands_its_group_and_emits(cx: &mut TestAppContext) {
        let (panel, emitted, cx) = open_panel(cx);
        let collection = Arc::new(Collection::new("Pets"));
        let suite = Arc::new(TestSuite::new(
            "Smoke",
            Some(collection.id),
            SuiteKind::new(SuiteType::Api),
        ));
        panel.update_in(cx, |panel, window, cx| {
            panel.set_suites(
                vec![suite.clone()],
                vec![collection.clone()],
                LoadState::Loaded,
                window,
                cx,
            )
        });
        assert_eq!(row_count(&panel, cx), 2);

        confirm(&panel, 0, cx);
        assert_eq!(row_count(&panel, cx), 1);

        panel.update_in(cx, |panel, _, cx| {
            panel.create(SuiteType::Load, Some(collection.id), cx)
        });
        cx.run_until_parked();
        assert_eq!(row_count(&panel, cx), 2);

        confirm(&panel, 1, cx);
        assert_eq!(
            *emitted.borrow(),
            [
                Emitted::Create(SuiteType::Load, Some(collection.id)),
                Emitted::Open(suite.id)
            ]
        );
    }

    #[gpui::test]
    fn selection_follows_the_suite_when_rows_change(cx: &mut TestAppContext) {
        let (panel, _, cx) = open_panel(cx);
        let suite = |name| Arc::new(TestSuite::new(name, None, SuiteKind::new(SuiteType::Api)));
        let (beta, gamma) = (suite("Beta"), suite("Gamma"));
        let set = |suites: Vec<Arc<TestSuite>>, cx: &mut VisualTestContext| {
            panel.update_in(cx, |panel, window, cx| {
                panel.set_suites(suites, Vec::new(), LoadState::Loaded, window, cx)
            })
        };
        set(vec![beta.clone(), gamma.clone()], cx);
        confirm(&panel, 2, cx);

        set(vec![suite("Alpha"), beta, gamma.clone()], cx);
        let selected = panel.read_with(cx, |panel, cx| {
            let list = panel.list.read(cx);
            list.selected_index()
                .and_then(|ix| list.delegate().row(ix))
                .map(Row::key)
        });
        assert_eq!(selected, Some(groups::RowKey::Suite(gamma.id)));
    }

    fn selected_key(panel: &Entity<TestsPanel>, cx: &mut VisualTestContext) -> Option<RowKey> {
        panel.read_with(cx, |panel, cx| {
            let list = panel.list.read(cx);
            list.selected_index()
                .and_then(|ix| list.delegate().row(ix))
                .map(Row::key)
        })
    }

    #[gpui::test]
    fn reveal_and_set_selected_follow_the_open_suite(cx: &mut TestAppContext) {
        let (panel, _, cx) = open_panel(cx);
        let collection = Arc::new(Collection::new("Pets"));
        let suite = Arc::new(TestSuite::new(
            "Smoke",
            Some(collection.id),
            SuiteKind::new(SuiteType::Api),
        ));
        panel.update_in(cx, |panel, window, cx| {
            panel.set_suites(
                vec![suite.clone()],
                vec![collection.clone()],
                LoadState::Loaded,
                window,
                cx,
            )
        });
        confirm(&panel, 0, cx);
        assert_eq!(row_count(&panel, cx), 1);

        panel.update_in(cx, |panel, window, cx| panel.set_selected(None, window, cx));
        assert_eq!(
            selected_key(&panel, cx),
            Some(RowKey::Group(GroupId::Collection(collection.id)))
        );

        panel.update_in(cx, |panel, window, cx| {
            panel.reveal(suite.id, cx);
            panel.set_selected(Some(suite.id), window, cx);
        });
        assert_eq!(row_count(&panel, cx), 2);
        assert_eq!(selected_key(&panel, cx), Some(RowKey::Suite(suite.id)));

        panel.update_in(cx, |panel, window, cx| panel.set_selected(None, window, cx));
        assert_eq!(selected_key(&panel, cx), None);
    }
}
