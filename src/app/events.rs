use chrono::{DateTime, Utc};
use domain::{
    command::Command,
    history::{self, HistoryRequest, HistorySummary, OpenMode},
    palette::Target,
    recents::Recent,
    request::{Auth, KeyValue},
    settings_index::{Setting, SettingsSection},
};
use gpui::{Context, Window};
use gpui_component::{WindowExt, notification::Notification};
use uuid::Uuid;

use super::{EditorContent, Workspace, routes::AppRoute, show_error};
use crate::{
    collections::{CollectionsEvent, LoadState},
    command_palette::CommandPaletteEvent,
    history::HistoryEvent,
    request_editor::RequestEditorEvent,
    response_view::ResponseViewEvent,
    settings_page::SettingsPageEvent,
    shared_environments::SharedEnvironmentsEvent,
    sidebar::history_panel::HistoryPanelEvent,
    ui::environments_editor::EnvironmentsEditorEvent,
};

impl Workspace {
    pub(super) fn on_history_event(
        &mut self,
        event: &HistoryEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            HistoryEvent::Loaded {
                entries,
                load_failed,
            } => self.show_history_entries(entries.clone(), *load_failed, window, cx),
            HistoryEvent::Recorded(summary) => self.push_history_entry(summary.clone(), window, cx),
            HistoryEvent::Opened { entry, mode } => {
                self.open_history_entry(entry.clone(), *mode, window, cx)
            }
            HistoryEvent::Deleted(id) => self.remove_history_entry(*id, window, cx),
            HistoryEvent::Cleared => self.clear_history_entries(window, cx),
            HistoryEvent::Pruned { cutoff } => {
                self.prune_history_entries(*cutoff, window, cx);
                self.load_test_runs(cx);
            }
            HistoryEvent::TestRunRecorded { suite_id } => {
                if self.test_suite_view.read(cx).runs_shown_for() == Some(*suite_id) {
                    self.load_test_runs(cx);
                }
            }
            HistoryEvent::TestRunsCleared => {
                self.load_test_runs(cx);
                window.push_notification(Notification::success("Test runs cleared"), cx)
            }
            HistoryEvent::Failed { title, error } => show_error(title, error, window, cx),
        }
    }

    fn show_history_entries(
        &mut self,
        entries: Vec<HistorySummary>,
        load_failed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.history_panel.update(cx, |panel, cx| {
            panel.set_entries(entries, load_failed, window, cx)
        });
    }

    fn push_history_entry(
        &mut self,
        summary: HistorySummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.history_panel
            .update(cx, |panel, cx| panel.push(summary, window, cx));
    }

    fn open_history_entry(
        &mut self,
        entry: HistoryRequest,
        mode: OpenMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.refuse_while_pending(window, cx) {
            return;
        }
        self.confirm_discard(
            move |this, window, cx| {
                this.responses.remove(EditorContent::Draft);
                this.load_editor(EditorContent::Draft, &entry.request, window, cx);
                this.navigate(AppRoute::Request, window, cx);
                match (entry.omitted_body_size, mode) {
                    (Some(size), mode) => {
                        let note = history::omitted_body_note(size);
                        this.request_editor
                            .update(cx, |editor, cx| editor.show_body_note(note.clone(), cx));
                        if mode == OpenMode::Send {
                            window.push_notification(
                                Notification::warning(note).title("Request not sent"),
                                cx,
                            );
                        }
                    }
                    (None, OpenMode::Send) => {
                        this.request_editor.update(cx, |editor, cx| editor.send(cx))
                    }
                    (None, OpenMode::Load) => {}
                }
            },
            window,
            cx,
        );
    }

    fn remove_history_entry(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.history_panel
            .update(cx, |panel, cx| panel.remove(id, window, cx));
    }

    fn clear_history_entries(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history_panel
            .update(cx, |panel, cx| panel.clear(window, cx));
    }

    fn prune_history_entries(
        &mut self,
        cutoff: DateTime<Utc>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.history_panel
            .update(cx, |panel, cx| panel.prune(cutoff, window, cx));
    }

    pub(super) fn on_collections_event(
        &mut self,
        event: &CollectionsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            CollectionsEvent::Changed => self.on_collections_changed(window, cx),
            CollectionsEvent::Loaded => {
                self.restore_navigation(window, cx);
                self.detach_orphan_suites(cx);
            }
            CollectionsEvent::Deleted(id) => self.delete_collection_suites(*id, cx),
            CollectionsEvent::Failed { title, error } => show_error(title, error, window, cx),
        }
    }

    fn on_collections_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let collections = self.collections.read(cx);
        let complete = collections.load_state() == LoadState::Loaded;
        let collections = collections.all().to_vec();
        self.library_panel.update(cx, |panel, cx| {
            panel.set_collections(collections, complete, window, cx)
        });
        if !self.route_exists(self.editor_route(), cx) {
            self.keep_deleted_request_as_draft();
        }
        self.drop_deleted_responses(cx);
        self.prune_recents(cx);
        if !self.route_exists(self.current_route(), cx) {
            self.replace_route(self.editor_route(), window, cx);
        } else {
            self.sync_editor_name(window, cx);
        }
        self.refresh_collection_view(window, cx);
        self.refresh_test_suite_view(window, cx);
        self.refresh_shared_environments_view(window, cx);
        self.refresh_library_environments(window, cx);
        self.refresh_tests_panel(window, cx);
        self.refresh_dirty(window, cx);
        self.sync_window_title(window, cx);
        self.schedule_navigation_save(cx);
        cx.notify();
    }

    /// The editor's saved request is gone; what the editor shows stays, as the draft.
    fn keep_deleted_request_as_draft(&mut self) {
        self.responses
            .rekey(self.editor_content, EditorContent::Draft);
        self.editor_content = EditorContent::Draft;
        self.draft = None;
        self.baseline = None;
    }

    pub(super) fn on_shared_environments_event(
        &mut self,
        event: &SharedEnvironmentsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SharedEnvironmentsEvent::Changed => self.shared_environments_changed(window, cx),
            SharedEnvironmentsEvent::Failed { title, error } => {
                show_error(title, error, window, cx)
            }
        }
    }

    pub(super) fn on_shared_environments_view_event(
        &mut self,
        event: &EnvironmentsEditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.clone() {
            EnvironmentsEditorEvent::Add => self.add_shared_environment(window, cx),
            EnvironmentsEditorEvent::Rename { id, name } => {
                self.rename_shared_environment(id, name, cx)
            }
            EnvironmentsEditorEvent::Duplicate(id) => {
                self.duplicate_shared_environment(id, window, cx)
            }
            EnvironmentsEditorEvent::Delete(id) => self.delete_shared_environment(id, cx),
            EnvironmentsEditorEvent::SelectionChanged => self.sync_library_selection(window, cx),
            // The page has no "Use environment" and no bases.
            EnvironmentsEditorEvent::Use(_)
            | EnvironmentsEditorEvent::BaseChanged { .. }
            | EnvironmentsEditorEvent::ManageBases(_) => {}
            EnvironmentsEditorEvent::VariablesChanged { id, variables } => {
                self.set_shared_environment_variables(id, variables, cx)
            }
            EnvironmentsEditorEvent::AuthChanged { id, auth } => {
                self.set_shared_environment_auth(id, auth, cx)
            }
        }
    }

    pub(super) fn rename_shared_environment(
        &mut self,
        id: Uuid,
        name: String,
        cx: &mut Context<Self>,
    ) {
        self.shared_environments
            .update(cx, |environments, cx| environments.rename(id, name, cx));
    }

    fn set_shared_environment_variables(
        &mut self,
        id: Uuid,
        variables: Vec<KeyValue>,
        cx: &mut Context<Self>,
    ) {
        self.shared_environments.update(cx, |environments, cx| {
            environments.set_variables(id, variables, cx)
        });
    }

    fn set_shared_environment_auth(&mut self, id: Uuid, auth: Auth, cx: &mut Context<Self>) {
        self.shared_environments
            .update(cx, |environments, cx| environments.set_auth(id, auth, cx));
    }

    pub(super) fn on_history_panel_event(
        &mut self,
        event: &HistoryPanelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match *event {
            HistoryPanelEvent::Open { id, mode } => self.open_history(id, mode, cx),
            HistoryPanelEvent::CopyAsCurl(id) => self.copy_history_as_curl(id, window, cx),
            HistoryPanelEvent::Delete(id) => self.delete_history(id, cx),
            HistoryPanelEvent::Clear => self.clear_history(cx),
        }
    }

    fn open_history(&mut self, id: i64, mode: OpenMode, cx: &mut Context<Self>) {
        self.history
            .update(cx, |history, cx| history.open(id, mode, cx));
    }

    fn delete_history(&mut self, id: i64, cx: &mut Context<Self>) {
        self.history
            .update(cx, |history, cx| history.delete(id, cx));
    }

    fn clear_history(&mut self, cx: &mut Context<Self>) {
        self.history.update(cx, |history, cx| history.clear(cx));
    }

    pub(super) fn on_settings_page_event(
        &mut self,
        event: &SettingsPageEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SettingsPageEvent::ClearHistory => self.confirm_clear_history(window, cx),
            SettingsPageEvent::ClearTestRuns => self
                .history
                .update(cx, |history, cx| history.clear_test_runs(cx)),
        }
    }

    fn confirm_clear_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history_panel
            .update(cx, |panel, cx| panel.confirm_clear(window, cx));
    }

    pub(super) fn on_editor_event(
        &mut self,
        event: &RequestEditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            RequestEditorEvent::SendRequested(request) => {
                self.send_request(request.clone(), window, cx)
            }
            RequestEditorEvent::CancelRequested => self.cancel_request(window, cx),
            RequestEditorEvent::CopyAsCurl(request) => {
                self.copy_editor_as_curl(request.clone(), window, cx)
            }
            RequestEditorEvent::Save => self.save_request(window, cx),
            RequestEditorEvent::Edited => self.schedule_edit_checks(window, cx),
            RequestEditorEvent::OpenAuthSource(link) => self.open_auth_source(*link, window, cx),
        }
    }

    fn schedule_edit_checks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.schedule_dirty_check(window, cx);
        self.schedule_navigation_save(cx);
    }

    pub(super) fn on_response_view_event(&mut self, event: &ResponseViewEvent) {
        match event {
            ResponseViewEvent::Cleared => self.responses.remove(self.editor_content),
        }
    }

    pub(super) fn on_command_palette_event(
        &mut self,
        event: &CommandPaletteEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.close_dialog(cx);
        match *event {
            CommandPaletteEvent::Open(target) => self.open_palette_target(target, window, cx),
            CommandPaletteEvent::Run(command) => self.run_palette_command(command, window, cx),
        }
    }

    fn run_palette_command(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.record_recent(Recent::Command { command }, cx);
        self.run_command(command, window, cx);
    }

    fn open_palette_target(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        match target {
            Target::Request {
                collection_id,
                request_id,
            } => self.open_saved_request(collection_id, request_id, window, cx),
            Target::Collection(id) => self.open_collection(id, window, cx),
            Target::Folder {
                collection_id,
                folder_id,
            } => self.reveal_folder(collection_id, folder_id, window, cx),
            Target::SharedEnvironment(id) => self.open_shared_environments(Some(id), window, cx),
            Target::CollectionEnvironment {
                collection_id,
                environment_id,
            } => self.open_environments(collection_id, Some(environment_id), window, cx),
            Target::TestSuite(id) => self.open_test_suite(id, window, cx),
            Target::History(id) => self.open_history(id, OpenMode::Load, cx),
            Target::Command(command) => self.run_command(command, window, cx),
            Target::SettingsSection(section) => self.open_settings_section(section, window, cx),
            Target::Setting(setting) => self.reveal_setting(setting, window, cx),
        }
    }

    fn open_settings_section(
        &mut self,
        section: SettingsSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate(AppRoute::Settings, window, cx);
        self.settings_page
            .update(cx, |page, cx| page.show_section(section, window, cx));
        self.record_recent(Recent::SettingsPage { section }, cx);
    }

    fn reveal_setting(&mut self, setting: Setting, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(AppRoute::Settings, window, cx);
        self.settings_page
            .update(cx, |page, cx| page.reveal(setting, cx));
        let section = setting.section();
        self.record_recent(Recent::SettingsPage { section }, cx);
    }
}
