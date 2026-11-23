//! Commands the palette can run: their titles, search keywords and when they apply.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    NewRequest,
    Save,
    SaveAs,
    SendRequest,
    CancelRequest,
    Revert,
    NewCollection,
    NewEnvironment,
    NewSharedEnvironment,
    NewApiTestSuite,
    NewLoadTest,
    RunTestSuite,
    StopTestSuite,
    ImportOpenApi,
    Back,
    Forward,
    FocusUrl,
    ToggleSidebar,
    Library,
    History,
    Tests,
    SharedEnvironments,
    Settings,
    Quit,
}

impl Command {
    /// In palette order.
    pub const ALL: [Self; 24] = [
        Self::NewRequest,
        Self::Save,
        Self::SaveAs,
        Self::SendRequest,
        Self::CancelRequest,
        Self::Revert,
        Self::NewCollection,
        Self::NewEnvironment,
        Self::NewSharedEnvironment,
        Self::NewApiTestSuite,
        Self::NewLoadTest,
        Self::RunTestSuite,
        Self::StopTestSuite,
        Self::ImportOpenApi,
        Self::Back,
        Self::Forward,
        Self::FocusUrl,
        Self::ToggleSidebar,
        Self::Library,
        Self::History,
        Self::Tests,
        Self::SharedEnvironments,
        Self::Settings,
        Self::Quit,
    ];

    /// The label Settings › Shortcuts uses, where it lists the command.
    pub fn title(self) -> &'static str {
        match self {
            Self::NewRequest => "New request",
            Self::Save => "Save",
            Self::SaveAs => "Save as",
            Self::SendRequest => "Send request",
            Self::CancelRequest => "Cancel request",
            Self::Revert => "Revert changes",
            Self::NewCollection => "New collection",
            Self::NewEnvironment => "New environment",
            Self::NewSharedEnvironment => "New shared environment",
            Self::NewApiTestSuite => crate::test_suite::NEW_API_SUITE_NAME,
            Self::NewLoadTest => crate::test_suite::NEW_LOAD_TEST_NAME,
            Self::RunTestSuite => "Run test suite",
            Self::StopTestSuite => "Stop test suite",
            Self::ImportOpenApi => "Import from OpenAPI",
            Self::Back => "Back",
            Self::Forward => "Forward",
            Self::FocusUrl => "Focus URL",
            Self::ToggleSidebar => "Toggle sidebar",
            Self::Library => "Library",
            Self::History => "History",
            Self::Tests => "Tests",
            Self::SharedEnvironments => "Shared environments",
            Self::Settings => "Settings",
            Self::Quit => "Quit",
        }
    }

    /// Other words people search for it by.
    pub fn keywords(self) -> &'static [&'static str] {
        match self {
            Self::NewRequest => &["create", "add", "blank", "draft"],
            Self::Save => &["request", "store"],
            Self::SaveAs => &["copy", "duplicate", "request"],
            Self::SendRequest => &["run", "execute"],
            Self::CancelRequest => &["stop", "abort"],
            Self::Revert => &["discard", "undo", "reset"],
            Self::NewCollection => &["create", "add"],
            Self::NewEnvironment => &["create", "add", "variables"],
            Self::NewSharedEnvironment => &["create", "add", "variables", "global"],
            Self::NewApiTestSuite => &["create", "add", "tests", "steps", "checks"],
            Self::NewLoadTest => &["create", "add", "tests", "performance", "stress"],
            Self::RunTestSuite => &["start", "execute", "api", "steps", "checks"],
            Self::StopTestSuite => &["cancel", "abort", "api", "steps"],
            Self::ImportOpenApi => &[
                "swagger",
                "spec",
                "collection",
                "yaml",
                "json",
                "url",
                "file",
            ],
            Self::Back => &["go", "previous", "navigate"],
            Self::Forward => &["go", "next", "navigate"],
            Self::FocusUrl => &["address", "location"],
            Self::ToggleSidebar => &["panel", "show", "hide"],
            Self::Library => &["collections", "requests", "sidebar", "show"],
            Self::History => &["recent", "sidebar", "show"],
            Self::Tests => &["sidebar", "show"],
            Self::SharedEnvironments => &["variables", "global", "open"],
            Self::Settings => &["preferences", "options", "open"],
            Self::Quit => &["exit", "close"],
        }
    }

    pub fn is_available(self, state: &CommandState) -> bool {
        match self {
            Self::Save => state.editor_shown && (state.draft || state.dirty),
            Self::SaveAs | Self::FocusUrl => state.editor_shown,
            Self::SendRequest => state.editor_shown && state.has_url && !state.sending,
            Self::CancelRequest => state.sending,
            Self::RunTestSuite => state.runnable_suite_shown && !state.suite_running,
            Self::StopTestSuite => state.suite_running,
            Self::Revert => state.editor_shown && state.dirty,
            Self::NewEnvironment => state.in_collection,
            Self::Back => state.can_go_back,
            Self::Forward => state.can_go_forward,
            Self::NewRequest
            | Self::NewCollection
            | Self::NewSharedEnvironment
            | Self::NewApiTestSuite
            | Self::NewLoadTest
            | Self::ImportOpenApi
            | Self::ToggleSidebar
            | Self::Library
            | Self::History
            | Self::Tests
            | Self::SharedEnvironments
            | Self::Settings
            | Self::Quit => true,
        }
    }

    /// Whether its shortcut and menu item work in `state`; the Workspace only
    /// registers the action then. Save, Back and Forward stay registered and
    /// their handlers check for themselves. Send does too on the editor: an
    /// unhandled cmd-enter would reach the focused input and add a newline.
    /// While sending, Send's handler cancels.
    pub fn action_enabled(self, state: &CommandState) -> bool {
        match self {
            Self::Save | Self::Back | Self::Forward => true,
            Self::SendRequest => state.editor_shown,
            _ => self.is_available(state),
        }
    }
}

/// What decides which commands can run, read when the palette opens and on
/// every Workspace render.
#[derive(Clone, Copy, Debug, Default)]
pub struct CommandState {
    /// The main pane shows the request editor.
    pub editor_shown: bool,
    /// The editor holds an unsaved draft rather than a saved request.
    pub draft: bool,
    /// The editor's saved request has unsaved changes.
    pub dirty: bool,
    pub has_url: bool,
    pub sending: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    /// The main pane shows a collection or one of its requests.
    pub in_collection: bool,
    /// The main pane shows a test suite that can start: it has steps or
    /// endpoints, and isn't a load test while another one runs.
    pub runnable_suite_shown: bool,
    /// The suite the main pane shows is running.
    pub suite_running: bool,
}

/// The commands that can run in `state`, in palette order.
pub fn available(state: &CommandState) -> impl Iterator<Item = Command> + '_ {
    Command::ALL
        .into_iter()
        .filter(|command| command.is_available(state))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn titles_are_unique() {
        let titles: HashSet<_> = Command::ALL.iter().map(|c| c.title()).collect();
        assert_eq!(titles.len(), Command::ALL.len());
    }

    #[test]
    fn all_lists_every_command_once() {
        let unique: HashSet<_> = Command::ALL.into_iter().collect();
        assert_eq!(unique.len(), Command::ALL.len());
    }

    #[test]
    fn keywords_are_lowercase_and_not_in_the_title() {
        for command in Command::ALL {
            let title = command.title().to_lowercase();
            for keyword in command.keywords() {
                assert_eq!(*keyword, keyword.to_lowercase(), "{command:?}");
                assert!(!title.contains(keyword), "{command:?} repeats {keyword:?}");
            }
        }
    }

    fn titles(state: &CommandState) -> Vec<&'static str> {
        available(state).map(Command::title).collect()
    }

    #[test]
    fn away_from_the_editor_only_general_commands_apply() {
        let state = CommandState {
            has_url: true,
            dirty: true,
            ..CommandState::default()
        };
        let titles = titles(&state);
        for hidden in [
            "Save",
            "Save as",
            "Send request",
            "Revert changes",
            "Focus URL",
        ] {
            assert!(!titles.contains(&hidden), "{hidden} shown");
        }
        assert!(titles.contains(&"New request"));
        assert!(titles.contains(&"Quit"));
    }

    #[test]
    fn save_needs_a_draft_or_changes() {
        let clean = CommandState {
            editor_shown: true,
            ..CommandState::default()
        };
        assert!(!Command::Save.is_available(&clean));
        assert!(!Command::Revert.is_available(&clean));
        assert!(Command::SaveAs.is_available(&clean));
        let dirty = CommandState {
            dirty: true,
            ..clean
        };
        assert!(Command::Save.is_available(&dirty));
        assert!(Command::Revert.is_available(&dirty));
        let draft = CommandState {
            draft: true,
            ..clean
        };
        assert!(Command::Save.is_available(&draft));
        assert!(!Command::Revert.is_available(&draft));
    }

    #[test]
    fn send_needs_a_url_and_no_request_in_flight() {
        let state = CommandState {
            editor_shown: true,
            ..CommandState::default()
        };
        assert!(!Command::SendRequest.is_available(&state));
        let ready = CommandState {
            has_url: true,
            ..state
        };
        assert!(Command::SendRequest.is_available(&ready));
        let sending = CommandState {
            sending: true,
            ..ready
        };
        assert!(!Command::SendRequest.is_available(&sending));
    }

    #[test]
    fn cancel_is_offered_only_while_sending() {
        for state in every_state() {
            assert_eq!(
                Command::CancelRequest.is_available(&state),
                state.sending,
                "{state:?}"
            );
        }
        let away = CommandState {
            sending: true,
            ..CommandState::default()
        };
        assert!(Command::CancelRequest.action_enabled(&away));
    }

    fn every_state() -> impl Iterator<Item = CommandState> {
        (0u16..1 << 10).map(|bits| {
            let bit = |n: u16| bits & (1 << n) != 0;
            CommandState {
                editor_shown: bit(0),
                draft: bit(1),
                dirty: bit(2),
                has_url: bit(3),
                sending: bit(4),
                can_go_back: bit(5),
                can_go_forward: bit(6),
                in_collection: bit(7),
                runnable_suite_shown: bit(8),
                suite_running: bit(9),
            }
        })
    }

    #[test]
    fn actions_agree_with_the_palette() {
        let checked_by_handler = [
            Command::Save,
            Command::Back,
            Command::Forward,
            Command::SendRequest,
        ];
        for state in every_state() {
            for command in Command::ALL {
                let offered = command.is_available(&state);
                let enabled = command.action_enabled(&state);
                if checked_by_handler.contains(&command) {
                    assert!(!offered || enabled, "{command:?} in {state:?}");
                } else {
                    assert_eq!(offered, enabled, "{command:?} in {state:?}");
                }
            }
        }
    }

    #[test]
    fn editor_actions_only_work_where_the_editor_is_shown() {
        let editor_actions = [
            Command::SaveAs,
            Command::SendRequest,
            Command::Revert,
            Command::FocusUrl,
        ];
        for state in every_state().filter(|state| !state.editor_shown) {
            for command in editor_actions {
                assert!(!command.action_enabled(&state), "{command:?} in {state:?}");
            }
        }
    }

    #[test]
    fn navigation_and_collection_commands_follow_state() {
        let none = CommandState::default();
        assert!(!Command::Back.is_available(&none));
        assert!(!Command::Forward.is_available(&none));
        assert!(!Command::NewEnvironment.is_available(&none));
        let all = CommandState {
            can_go_back: true,
            can_go_forward: true,
            in_collection: true,
            ..none
        };
        assert!(Command::Back.is_available(&all));
        assert!(Command::Forward.is_available(&all));
        assert!(Command::NewEnvironment.is_available(&all));
    }

    #[test]
    fn running_a_suite_needs_a_runnable_suite_page_and_stop_a_run() {
        for state in every_state() {
            assert_eq!(
                Command::RunTestSuite.is_available(&state),
                state.runnable_suite_shown && !state.suite_running,
                "{state:?}"
            );
            assert_eq!(
                Command::StopTestSuite.is_available(&state),
                state.suite_running,
                "{state:?}"
            );
        }
    }
}
