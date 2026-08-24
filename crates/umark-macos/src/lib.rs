pub mod appearance;
pub mod application;
pub mod drag_drop;
pub mod external_url;
pub mod open_panel;
pub mod pasteboard;
pub mod reveal;
pub mod save_panel;
#[cfg(target_os = "macos")]
pub mod termination;
pub mod trash;
pub mod workspace;

pub use application::application_recovery_directory;

#[cfg(target_os = "macos")]
pub use termination::{
    NativeTerminationAlertRequest, NativeTerminationChoice, NativeTerminationReply,
    NativeTerminationState, NativeTerminationStateMachine, TerminationBridgeError,
    TerminationBridgeStatus, TerminationInstallationReport, install_application_termination_bridge,
    present_native_termination_alert, reply_to_application_should_terminate,
    request_native_application_termination, termination_bridge_state, termination_bridge_status,
};
