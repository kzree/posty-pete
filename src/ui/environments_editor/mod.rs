mod details;
mod inherited;
mod list;

use std::{collections::HashMap, sync::Arc};

use gpui::{
    AppContext, Context, EventEmitter, IntoElement, ParentElement, Render, Styled, Subscription,
    Task, Window, div,
};
use gpui_component::h_flex;
use uuid::Uuid;

use domain::{
    auth::InheritNote,
    defined_names::DefinedNames,
    environment::{self, Environment},
    request::{Auth, KeyValue},
};

use crate::ui::{
    auth_editor::{AuthEditor, AuthEditorEvent, AuthEditorOptions},
    auto_saved::{AutoSavedAuth, AutoSavedVariables, SAVE_DELAY},
    key_value_editor::{KeyValueEditor, KeyValueEditorEvent},
};
use details::{Pane, environment_to_select};
use inherited::InheritedRows;
pub use list::EnvironmentList;
use list::same_arcs;

#[derive(Clone, Debug)]
pub enum EnvironmentsEditorEvent {
    Add,
    Rename {
        id: Uuid,
        name: String,
    },
    Duplicate(Uuid),
    Delete(Uuid),
    /// `None` = no environment.
    Use(Option<Uuid>),
    VariablesChanged {
        id: Uuid,
        variables: Vec<KeyValue>,
    },
    AuthChanged {
        id: Uuid,
        auth: Auth,
    },
    /// `base: None` unlinks the environment.
    BaseChanged {
        id: Uuid,
        base: Option<Uuid>,
    },
    /// Open the bases' editor, with `Uuid` selected if given.
    ManageBases(Option<Uuid>),
    /// The environment shown changed; see [`EnvironmentsEditor::selected`].
    SelectionChanged,
}

/// What differs between the places environments are edited.
#[derive(Clone, Copy)]
pub struct EnvironmentsEditorOptions {
    /// Whether an environment can be made active: the active one is checked
    /// and the row menu has "Use environment".
    pub usable: bool,
    /// Shown with "Add environment" when there are none.
    pub empty_text: &'static str,
    /// Shown above the selected environment's variables.
    pub hint: &'static str,
    /// Shown above the selected environment's auth.
    pub auth_hint: &'static str,
    pub auth: AuthEditorOptions,
    /// Whether environments can be based on others; `None` hides it.
    pub bases: Option<BaseOptions>,
}

/// How environments based on others are labelled.
#[derive(Clone, Copy)]
pub struct BaseOptions {
    /// What the bases are, as in "Shared › Staging".
    pub group: &'static str,
    /// The menu item emitting [`EnvironmentsEditorEvent::ManageBases`].
    pub manage_label: &'static str,
}

/// A list of environments with the selected one's variables or auth next to
/// it. Variables and auth auto-save; everything else is emitted for the
/// parent to apply.
pub struct EnvironmentsEditor {
    options: EnvironmentsEditorOptions,
    environments: EnvironmentList,
    active: Option<Uuid>,
    /// How many environments are based on each one, by id.
    linked: HashMap<Uuid, usize>,
    /// The environments others can be based on.
    bases: Vec<Arc<Environment>>,
    /// What each environment's auth can reference, by id.
    defined: HashMap<Uuid, DefinedNames>,
    selected: Option<Uuid>,
    pane: Pane,
    variables: AutoSavedVariables<Uuid>,
    /// The selected environment's base variables, while it has a base.
    inherited: Option<InheritedRows>,
    auth: AutoSavedAuth<Uuid>,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<EnvironmentsEditorEvent> for EnvironmentsEditor {}

impl EnvironmentsEditor {
    pub fn new(
        options: EnvironmentsEditorOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = cx.new(|cx| {
            KeyValueEditor::with_column_labels("variable", "Variable", "Value", window, cx)
        });
        let variables_sub = cx.subscribe(&editor, |this, _, event, cx| match event {
            KeyValueEditorEvent::Changed => {
                let save = this.save_after_delay(cx);
                this.variables.schedule(save);
                // The inherited list marks what the rows override.
                cx.notify();
            }
        });
        let auth = cx.new(|cx| AuthEditor::new(options.auth, window, cx));
        let auth_sub = cx.subscribe(&auth, |this, _, event, cx| match event {
            AuthEditorEvent::Changed => {
                let save = this.save_after_delay(cx);
                this.auth.schedule(save);
                // The base's auth reads as inherited or overridden.
                cx.notify();
            }
            AuthEditorEvent::OpenSource(_) => {}
        });
        Self {
            options,
            environments: EnvironmentList::None,
            active: None,
            linked: HashMap::new(),
            bases: Vec::new(),
            defined: HashMap::new(),
            selected: None,
            pane: Pane::Variables,
            variables: AutoSavedVariables::new(editor),
            inherited: None,
            auth: AutoSavedAuth::new(auth),
            _subscriptions: [variables_sub, auth_sub],
        }
    }

    /// Shows `environments`, keeping the selection if it still exists.
    /// Variables being edited are kept; a pending edit of an environment no
    /// longer shown is emitted. `bases` are what environments can be based on;
    /// `defined` is what each one's auth can reference, for the unresolved warning.
    /// Nothing is reloaded if none of it changed.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        environments: EnvironmentList,
        active: Option<Uuid>,
        linked: HashMap<Uuid, usize>,
        bases: Vec<Arc<Environment>>,
        defined: HashMap<Uuid, DefinedNames>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // No selection: shown for the first time or after `clear_selection`.
        let unchanged = self.selected.is_some()
            && self.environments.same(&environments)
            && self.active == active
            && same_arcs(&self.bases, &bases)
            && self.linked == linked
            && self.defined == defined;
        // Keeps the newest snapshot, so older ones can be freed.
        self.environments = environments;
        self.bases = bases;
        if unchanged {
            return;
        }
        let previous = self.selected;
        self.active = active;
        self.linked = linked;
        self.defined = defined;
        self.sync_selection(window, cx);
        self.emit_selected_if_changed(previous, cx);
        cx.notify();
    }

    /// Forgets the selection, so the next [`Self::show`] starts from the
    /// active or first environment. Take the pending edit first.
    pub fn clear_selection(&mut self) {
        self.selected = None;
    }

    pub fn select(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let previous = self.selected;
        if previous != Some(id) {
            self.selected = Some(id);
            self.sync_selection(window, cx);
            self.emit_selected_if_changed(previous, cx);
            cx.notify();
        }
    }

    /// The environment shown.
    pub fn selected(&self) -> Option<Uuid> {
        self.selected
    }

    /// Shows the variables and focuses the first one.
    pub fn focus_variables(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.select_pane(Pane::Variables, cx);
        self.variables
            .editor()
            .update(cx, |editor, cx| editor.focus_first_key(window, cx));
    }

    pub fn show_auth(&mut self, cx: &mut Context<Self>) {
        self.select_pane(Pane::Authorization, cx);
    }

    /// Takes the variables edit waiting for its save delay, as the
    /// environment id and its variables.
    pub fn take_pending_variables(&mut self, cx: &gpui::App) -> Option<(Uuid, Vec<KeyValue>)> {
        self.variables.take_pending(cx)
    }

    /// Takes the auth edit waiting for its save delay, as the environment id
    /// and its auth.
    pub fn take_pending_auth(&mut self, cx: &gpui::App) -> Option<(Uuid, Auth)> {
        self.auth.take_pending(cx)
    }

    fn save_after_delay(&mut self, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            this.update(cx, |this, cx| this.emit_pending(cx)).ok();
        })
    }

    fn select_pane(&mut self, pane: Pane, cx: &mut Context<Self>) {
        if self.pane != pane {
            self.emit_pending(cx);
            self.pane = pane;
            cx.notify();
        }
    }

    fn emit_selected_if_changed(&self, previous: Option<Uuid>, cx: &mut Context<Self>) {
        if self.selected != previous {
            cx.emit(EnvironmentsEditorEvent::SelectionChanged);
        }
    }

    fn emit_pending(&mut self, cx: &mut Context<Self>) {
        if let Some((id, variables)) = self.take_pending_variables(cx) {
            cx.emit(EnvironmentsEditorEvent::VariablesChanged { id, variables });
        }
        if let Some((id, auth)) = self.take_pending_auth(cx) {
            cx.emit(EnvironmentsEditorEvent::AuthChanged { id, auth });
        }
    }

    /// Keeps the selection on an existing environment and loads its
    /// variables and auth, emitting pending edits of the one shown before.
    fn sync_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = environment_to_select(&self.environments, self.selected, self.active);
        self.selected = id;
        if id != self.variables.set() || id != self.auth.set() {
            self.emit_pending(cx);
        }
        let inherit_note = id
            .and_then(|id| self.environments.find(id))
            .and_then(|env| self.base_of(env))
            .and_then(|(_, base)| environment::base_auth_note(&Auth::Inherit, base))
            .map(InheritNote::plain);
        let environment = id.and_then(|id| self.environments.find(id));
        let empty = Vec::new();
        let stored = environment.map_or(&empty, |env| &env.variables);
        self.variables.load(id, stored, window, cx);
        let inherit = Auth::Inherit;
        let stored = environment.map_or(&inherit, |env| &env.auth);
        self.auth.load(id, stored, window, cx);
        let defined = id.and_then(|id| self.defined.get(&id).cloned());
        self.auth.editor().update(cx, |editor, cx| {
            editor.set_inherit_note(inherit_note, cx);
            editor.set_defined_names(defined, cx);
        });
    }

    /// The existing base of `environment`, when bases are shown.
    fn base_of(&self, environment: &Environment) -> Option<(BaseOptions, &Environment)> {
        self.base_snapshot(environment)
            .map(|(options, base)| (options, &**base))
    }

    fn base_snapshot(&self, environment: &Environment) -> Option<(BaseOptions, &Arc<Environment>)> {
        let options = self.options.bases?;
        let id = environment.base?;
        let base = self.bases.iter().find(|base| base.id == id)?;
        Some((options, base))
    }
}

impl Render for EnvironmentsEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_inherited();
        if self.environments.is_empty() {
            return div()
                .size_full()
                .child(self.render_empty(cx))
                .into_any_element();
        }
        h_flex()
            .size_full()
            .items_start()
            .gap_4()
            .child(self.render_list(cx))
            .child(self.render_details(cx))
            .into_any_element()
    }
}

/// The delete confirmation's message. `linked` environments are based on it.
pub fn delete_message(name: &str, linked: usize) -> String {
    let linked = match linked {
        0 => String::new(),
        1 => " It's used by 1 environment, which keeps its own values.".to_string(),
        n => format!(" It's used by {n} environments, which keep their own values."),
    };
    format!("“{name}” and its variables will be deleted.{linked} This can't be undone.")
}

#[cfg(test)]
mod tests {
    use super::*;

    use domain::{
        collection::{self, Collection},
        request::Request,
    };

    pub(super) fn environments() -> (EnvironmentList, Uuid, Uuid) {
        let environments = vec![
            Arc::new(Environment::new("Staging")),
            Arc::new(Environment::new("Production")),
        ];
        let (first, second) = (environments[0].id, environments[1].id);
        (EnvironmentList::Shared(environments), first, second)
    }

    pub(super) fn variable(key: &str, value: &str) -> KeyValue {
        KeyValue {
            enabled: true,
            key: key.into(),
            value: value.into(),
        }
    }

    /// Stored collections, and what the editor shows: the same snapshot.
    pub(super) fn collections() -> (Vec<Arc<Collection>>, EnvironmentList, Uuid, Uuid) {
        let mut collection = Collection::new("API");
        collection.environments = vec![Environment::new("Staging")];
        let environment_id = collection.environments[0].id;
        collection
            .items
            .push(collection::Item::Request(collection::SavedRequest::new(
                "List",
                Request::default(),
            )));
        let collection = Arc::new(collection);
        let shown = EnvironmentList::Collection(collection.clone());
        let collection_id = collection.id;
        (vec![collection], shown, collection_id, environment_id)
    }

    pub(super) fn current(collections: &[Arc<Collection>]) -> EnvironmentList {
        EnvironmentList::Collection(collections[0].clone())
    }

    pub(super) const BASES: BaseOptions = BaseOptions {
        group: "Shared",
        manage_label: "Manage shared environments…",
    };

    #[test]
    fn delete_message_mentions_linked_environments() {
        assert_eq!(
            delete_message("Staging", 0),
            "“Staging” and its variables will be deleted. This can't be undone."
        );
        assert_eq!(
            delete_message("Staging", 1),
            "“Staging” and its variables will be deleted. It's used by 1 environment, \
             which keeps its own values. This can't be undone."
        );
        assert_eq!(
            delete_message("Staging", 3),
            "“Staging” and its variables will be deleted. It's used by 3 environments, \
             which keep their own values. This can't be undone."
        );
    }

    pub(super) mod views {
        use std::{cell::Cell, rc::Rc};

        use gpui::{Entity, TestAppContext, VisualTestContext};
        use gpui_component::input::InputState;

        use super::*;
        use crate::{
            test_support::{open_view, type_into},
            ui::auth_editor::AuthEditorOptions,
        };

        const OPTIONS: EnvironmentsEditorOptions = EnvironmentsEditorOptions {
            usable: true,
            empty_text: "No environments.",
            hint: "",
            auth_hint: "",
            auth: AuthEditorOptions {
                inherit: Some("Inherits."),
                none: "No auth.",
            },
            bases: Some(BASES),
        };

        pub(in crate::ui::environments_editor) struct Harness<'a> {
            pub(in crate::ui::environments_editor) editor: Entity<EnvironmentsEditor>,
            pub(in crate::ui::environments_editor) cx: &'a mut VisualTestContext,
            notified: Rc<Cell<usize>>,
        }

        impl<'a> Harness<'a> {
            pub(in crate::ui::environments_editor) fn open(cx: &'a mut TestAppContext) -> Self {
                let (editor, cx) = open_view(cx, |window, cx| {
                    EnvironmentsEditor::new(OPTIONS, window, cx)
                });
                let notified = Rc::new(Cell::new(0));
                let counter = notified.clone();
                cx.update(|_, cx| {
                    cx.observe(&editor, move |_, _| counter.set(counter.get() + 1))
                        .detach()
                });
                Self {
                    editor,
                    cx,
                    notified,
                }
            }

            pub(in crate::ui::environments_editor) fn show(
                &mut self,
                environments: EnvironmentList,
                bases: Vec<Arc<Environment>>,
            ) {
                self.editor.update_in(self.cx, |editor, window, cx| {
                    editor.show(
                        environments,
                        None,
                        HashMap::new(),
                        bases,
                        HashMap::new(),
                        window,
                        cx,
                    )
                });
            }

            fn select(&mut self, id: Uuid) {
                self.editor
                    .update_in(self.cx, |editor, window, cx| editor.select(id, window, cx));
            }

            fn selected(&mut self) -> Option<Uuid> {
                self.editor
                    .read_with(self.cx, |editor, _| editor.selected())
            }

            /// Takes the count of notifications since the last call.
            pub(in crate::ui::environments_editor) fn notifications(&mut self) -> usize {
                self.notified.replace(0)
            }

            pub(in crate::ui::environments_editor) fn variables(
                &mut self,
            ) -> Entity<KeyValueEditor> {
                self.editor
                    .read_with(self.cx, |editor, _| editor.variables.editor().clone())
            }

            pub(in crate::ui::environments_editor) fn variable_inputs(
                &mut self,
                ix: usize,
            ) -> (Entity<InputState>, Entity<InputState>) {
                let variables = self.variables();
                variables.read_with(self.cx, |variables, _| variables.row_inputs(ix))
            }

            fn shown_variables(&mut self) -> Vec<KeyValue> {
                let variables = self.variables();
                variables.read_with(self.cx, |variables, cx| variables.values(cx))
            }

            pub(in crate::ui::environments_editor) fn type_into(
                &mut self,
                input: &Entity<InputState>,
                text: &str,
            ) {
                type_into(input, text, self.cx);
            }
        }

        fn two_environments() -> (Vec<Arc<Collection>>, Uuid, Uuid, Uuid) {
            let (mut collections, _, collection_id, staging) = collections();
            let production = Environment::new("Production");
            let production_id = production.id;
            assert!(collection::modify(&mut collections, collection_id, |c| {
                c.environments.push(production);
                true
            }));
            (collections, collection_id, staging, production_id)
        }

        #[gpui::test]
        fn an_unrelated_change_keeps_the_selection_and_the_edit(cx: &mut TestAppContext) {
            let mut h = Harness::open(cx);
            let (mut collections, id, staging, production) = two_environments();
            h.show(current(&collections), Vec::new());
            assert_eq!(h.selected(), Some(staging));
            h.select(production);
            let (key, _) = h.variable_inputs(0);
            h.type_into(&key, "host");
            h.notifications();

            assert!(collection::modify(&mut collections, id, |c| {
                c.items.clear();
                true
            }));
            h.show(current(&collections), Vec::new());
            assert_eq!(h.notifications(), 0, "the editor reloaded");
            assert_eq!(h.selected(), Some(production));
            assert_eq!(key.read_with(h.cx, |key, _| key.value()), "host");
            let pending = h
                .editor
                .update(h.cx, |editor, cx| editor.take_pending_variables(cx));
            assert_eq!(pending, Some((production, vec![variable("host", "")])));
        }

        #[gpui::test]
        fn a_changed_environment_reloads_keeping_the_selection(cx: &mut TestAppContext) {
            let mut h = Harness::open(cx);
            let (mut collections, id, _, production) = two_environments();
            h.show(current(&collections), Vec::new());
            h.select(production);
            h.notifications();

            let variables = vec![variable("host", "example.com")];
            assert!(collection::set_environment_variables(
                &mut collections,
                id,
                production,
                variables.clone(),
            ));
            h.show(current(&collections), Vec::new());
            assert!(h.notifications() > 0);
            assert_eq!(h.selected(), Some(production));
            assert_eq!(h.shown_variables(), variables);
        }

        #[gpui::test]
        fn an_edited_shared_environment_reloads(cx: &mut TestAppContext) {
            let mut h = Harness::open(cx);
            let (shown, _, second) = environments();
            let EnvironmentList::Shared(mut stored) = shown.clone() else {
                unreachable!()
            };
            h.show(shown, Vec::new());
            h.select(second);
            h.notifications();

            h.show(EnvironmentList::Shared(stored.clone()), Vec::new());
            assert_eq!(h.notifications(), 0);

            let variables = vec![variable("host", "example.com")];
            assert!(environment::set_variables(
                &mut stored,
                second,
                variables.clone()
            ));
            h.show(EnvironmentList::Shared(stored), Vec::new());
            assert!(h.notifications() > 0);
            assert_eq!(h.selected(), Some(second));
            assert_eq!(h.shown_variables(), variables);
        }
    }
}
