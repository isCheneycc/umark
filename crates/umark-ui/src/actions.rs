//! Application-shell actions and key bindings.
//!
//! Shell shortcuts are registered once from [`crate::init`]. Editing actions
//! remain owned by the Source and Rich editor crates, so keyboard dispatch
//! reaches the focused editor instead of a UI-layer text proxy.

use gpui::{App, KeyBinding, actions};

actions!(
    umark_shell,
    [
        /// Shows or hides the file sidebar without changing its saved width.
        ToggleFileSidebar,
        /// Shows or hides the outline sidebar without changing its saved width.
        ToggleOutlineSidebar,
        /// Opens the in-memory Settings overlay.
        OpenSettings,
        /// Closes the Settings overlay and restores the previous focus.
        CloseSettings,
        /// Opens Settings with the About information visible.
        OpenAbout,
        /// Opens the application-scoped manual update checker.
        CheckForUpdates,
        /// Explicitly cancels the active update download.
        CancelUpdateDownload,
        /// Opens the checked release page in the system browser.
        ViewUpdateRelease,
        /// Downloads the currently checked compatible release.
        DownloadUpdate,
        /// Opens a downloaded and verified DMG through NSWorkspace.
        OpenDownloadedDmg,
        /// Reveals a downloaded and verified DMG in Finder.
        RevealDownloadedDmg,
        /// Returns to the Welcome surface.
        ShowWelcome,
        /// Opens the formal Source Editor development surface.
        ShowSourceEditorDevelopment,
        /// Opens the historical gpui-component IME spike in debug builds.
        ShowImeSpike,
        /// Opens the historical public low-level input spike in debug builds.
        ShowLowLevelInputSpike,
        /// Opens one or more real Markdown files with the system panel.
        OpenFile,
        /// Creates a first-class pathless Markdown document.
        NewDocument,
        /// Creates a Markdown file inside the current Workspace.
        NewWorkspaceMarkdownFile,
        /// Creates a directory inside the current Workspace.
        NewWorkspaceFolder,
        /// Renames the selected Workspace entry without rewriting links.
        RenameWorkspaceEntry,
        /// Moves the selected Workspace entry to another Workspace directory.
        MoveWorkspaceEntry,
        /// Moves the selected Workspace entry to the system Trash.
        MoveWorkspaceEntryToTrash,
        /// Moves the active file-backed document to the system Trash.
        MoveActiveDocumentToTrash,
        /// Replaces the current workspace root using the system folder panel.
        OpenFolder,
        /// Saves the active document through its persistence coordinator.
        SaveDocument,
        /// Chooses a new target and saves the active document there.
        SaveDocumentAs,
        /// Closes the active real document tab.
        CloseCurrentTab,
        /// Closes every real document tab except the active tab.
        CloseOtherTabs,
        /// Closes real document tabs to the right of the active tab.
        CloseTabsToRight,
        /// Activates the next real document tab.
        NextTab,
        /// Activates the previous real document tab.
        PreviousTab,
        /// Starts a new generation of the current workspace scan.
        RefreshWorkspace,
        /// Reveals the active UTF-8 path in Finder when supported.
        RevealInFinder,
        /// Reveals the selected Workspace entry in Finder.
        RevealWorkspaceEntryInFinder,
        /// Opens or toggles the selected real workspace-tree entry.
        OpenSelectedWorkspaceEntry,
        /// Cycles the built-in theme preference in debug builds.
        CycleTheme,
        /// Requests termination through AppKit's cancellable native pipeline.
        QuitUmark,
    ]
);

#[cfg(debug_assertions)]
actions!(
    umark_shell_developer,
    [
        /// Opens the source-driven Rich Editor development surface.
        ShowRichEditorDevelopment,
        /// Opens the deterministic production-pipeline Performance Lab.
        ShowPerformanceLab,
        /// Cancels the Debug Rich Editor's modal link edit surface.
        CancelRichLinkEdit,
        /// Requests the same native AppKit termination path used by Dock Quit.
        RequestNativeTermination,
        /// Shows the no-published-release update fixture.
        UpdateFixtureNoPublishedRelease,
        /// Shows the up-to-date update fixture.
        UpdateFixtureUpToDate,
        /// Shows the update-available update fixture.
        UpdateFixtureAvailable,
        /// Shows the checksum-mismatch update fixture.
        UpdateFixtureChecksumMismatch,
        /// Shows the incompatible-macOS update fixture.
        UpdateFixtureIncompatible,
    ]
);

/// The key context installed by the application shell root.
pub const SHELL_KEY_CONTEXT: &str = "UmarkShell";
/// Key context installed only while the real workspace tree has focus.
pub const WORKSPACE_TREE_KEY_CONTEXT: &str = "UmarkWorkspaceTree";
/// Key context installed only while the Debug Rich Editor link overlay is visible.
#[cfg(debug_assertions)]
pub const RICH_LINK_EDIT_KEY_CONTEXT: &str = "UmarkRichLinkEdit";

/// A testable description of one registered shell shortcut.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ShellKeyBindingSpec {
    /// Keystroke in the locked GPUI grammar.
    pub keystroke: &'static str,
    /// Stable action name used by tests and documentation.
    pub action: &'static str,
}

/// The complete shell shortcut table.
pub const SHELL_KEY_BINDINGS: [ShellKeyBindingSpec; 13] = [
    ShellKeyBindingSpec {
        keystroke: "cmd-n",
        action: "NewDocument",
    },
    ShellKeyBindingSpec {
        keystroke: "cmd-o",
        action: "OpenFile",
    },
    ShellKeyBindingSpec {
        keystroke: "cmd-shift-o",
        action: "OpenFolder",
    },
    ShellKeyBindingSpec {
        keystroke: "cmd-s",
        action: "SaveDocument",
    },
    ShellKeyBindingSpec {
        keystroke: "cmd-shift-s",
        action: "SaveDocumentAs",
    },
    ShellKeyBindingSpec {
        keystroke: "cmd-w",
        action: "CloseCurrentTab",
    },
    ShellKeyBindingSpec {
        keystroke: "cmd-q",
        action: "QuitUmark",
    },
    ShellKeyBindingSpec {
        keystroke: "ctrl-tab",
        action: "NextTab",
    },
    ShellKeyBindingSpec {
        keystroke: "ctrl-shift-tab",
        action: "PreviousTab",
    },
    ShellKeyBindingSpec {
        keystroke: "cmd-,",
        action: "OpenSettings",
    },
    ShellKeyBindingSpec {
        keystroke: "cmd-shift-l",
        action: "ToggleFileSidebar",
    },
    ShellKeyBindingSpec {
        keystroke: "cmd-shift-r",
        action: "ToggleOutlineSidebar",
    },
    ShellKeyBindingSpec {
        keystroke: "escape",
        action: "CloseSettings",
    },
];

/// Registers shell key bindings exactly once during application bootstrap.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-n", NewDocument, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("cmd-o", OpenFile, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("cmd-shift-o", OpenFolder, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("cmd-s", SaveDocument, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("cmd-shift-s", SaveDocumentAs, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("cmd-w", CloseCurrentTab, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("cmd-q", QuitUmark, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("ctrl-tab", NextTab, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("cmd-,", OpenSettings, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("cmd-shift-l", ToggleFileSidebar, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("cmd-shift-r", ToggleOutlineSidebar, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("escape", CloseSettings, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new(
            "enter",
            OpenSelectedWorkspaceEntry,
            Some(WORKSPACE_TREE_KEY_CONTEXT),
        ),
    ]);
    #[cfg(debug_assertions)]
    cx.bind_keys([KeyBinding::new(
        "escape",
        CancelRichLinkEdit,
        Some(RICH_LINK_EDIT_KEY_CONTEXT),
    )]);
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::SHELL_KEY_BINDINGS;

    #[test]
    fn shell_key_bindings_are_registered_once() {
        let unique_pairs = SHELL_KEY_BINDINGS
            .iter()
            .map(|binding| (binding.keystroke, binding.action))
            .collect::<HashSet<_>>();
        let unique_keystrokes = SHELL_KEY_BINDINGS
            .iter()
            .map(|binding| binding.keystroke)
            .collect::<HashSet<_>>();
        let unique_actions = SHELL_KEY_BINDINGS
            .iter()
            .map(|binding| binding.action)
            .collect::<HashSet<_>>();
        assert_eq!(unique_pairs.len(), SHELL_KEY_BINDINGS.len());
        assert_eq!(unique_keystrokes.len(), SHELL_KEY_BINDINGS.len());
        assert_eq!(unique_actions.len(), SHELL_KEY_BINDINGS.len());
    }

    #[test]
    fn shell_claims_open_save_and_tab_shortcuts() {
        assert!(
            SHELL_KEY_BINDINGS
                .iter()
                .any(|binding| binding.keystroke == "cmd-o" && binding.action == "OpenFile")
        );
        assert!(SHELL_KEY_BINDINGS.iter().any(|binding| {
            binding.keystroke == "cmd-shift-o" && binding.action == "OpenFolder"
        }));
        assert!(
            SHELL_KEY_BINDINGS.iter().any(|binding| {
                binding.keystroke == "cmd-s" && binding.action == "SaveDocument"
            })
        );
        assert!(SHELL_KEY_BINDINGS.iter().any(|binding| {
            binding.keystroke == "cmd-shift-s" && binding.action == "SaveDocumentAs"
        }));
        assert!(
            SHELL_KEY_BINDINGS
                .iter()
                .any(|binding| binding.keystroke == "cmd-q" && binding.action == "QuitUmark")
        );
        assert!(
            SHELL_KEY_BINDINGS
                .iter()
                .any(|binding| binding.keystroke == "cmd-n" && binding.action == "NewDocument")
        );
    }
}
