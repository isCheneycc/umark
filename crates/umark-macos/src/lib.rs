pub mod appearance;
pub mod application;
pub mod drag_drop;
pub mod external_url;
#[cfg(target_os = "macos")]
pub mod finder;
pub mod open_panel;
pub mod pasteboard;
pub mod reveal;
pub mod save_panel;
#[cfg(target_os = "macos")]
pub mod termination;
pub mod trash;
#[cfg(target_os = "macos")]
pub mod update;
pub mod workspace;

pub use application::{
    application_recovery_directory, application_temporary_attachments_directory,
};

#[cfg(target_os = "macos")]
pub use finder::{
    FileSystemItemIdentity, FileSystemItemKind, FinderIntegrationError, FinderRevealOutcome,
    TrashIdentityStage, TrashItemOutcome, inspect_file_system_item_identity, move_item_to_trash,
    move_item_to_trash_if_identity, reveal_item_in_finder,
};

#[cfg(target_os = "macos")]
pub use termination::{
    NativeTerminationAlertRequest, NativeTerminationChoice, NativeTerminationReply,
    NativeTerminationState, NativeTerminationStateMachine, TerminationBridgeError,
    TerminationBridgeStatus, TerminationInstallationReport, install_application_termination_bridge,
    present_native_termination_alert, reply_to_application_should_terminate,
    request_native_application_termination, termination_bridge_state, termination_bridge_status,
};
