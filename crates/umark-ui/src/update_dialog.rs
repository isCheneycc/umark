//! Renderer-only presentation for the application-scoped update checker.

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{AnyElement, App, IntoElement as _, ParentElement as _, Styled as _, Window, div, px};
use gpui_component::{
    StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    scroll::ScrollableElement as _,
    v_flex,
};

use crate::theme_adapter::ShellPalette;

/// Renderer-neutral state projected from the application coordinator.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UpdateUiState {
    Idle,
    Checking,
    NoPublishedRelease,
    UpToDate {
        current: String,
    },
    UpdateAvailable {
        current: String,
        latest: String,
        notes: String,
        notes_truncated: bool,
    },
    Incompatible {
        latest: String,
        required_macos: String,
    },
    Downloading {
        latest: String,
        downloaded_bytes: u64,
        total_bytes: Option<u64>,
    },
    Downloaded {
        latest: String,
        dmg_path: PathBuf,
    },
    Failed {
        message: String,
        retry_after: Option<String>,
    },
}

impl UpdateUiState {
    /// Whether a second manual check must be disabled.
    #[must_use]
    pub const fn busy(&self) -> bool {
        matches!(self, Self::Checking | Self::Downloading { .. })
    }

    /// Primary non-technical status text.
    #[must_use]
    pub fn primary_message(&self) -> String {
        match self {
            Self::Idle => String::from("Check for a published Umark update when you are ready."),
            Self::Checking => String::from("Checking for updates…"),
            Self::NoPublishedRelease => {
                String::from("No published Umark release is available yet.")
            }
            Self::UpToDate { current } => {
                format!("Umark {current} is the latest available version.")
            }
            Self::UpdateAvailable { latest, .. } => format!("Umark {latest} is available"),
            Self::Incompatible {
                latest,
                required_macos,
            } => format!("Umark {latest} requires macOS {required_macos} or later."),
            Self::Downloading { latest, .. } => format!("Downloading Umark {latest}…"),
            Self::Downloaded { latest, .. } => {
                format!("Umark {latest} has been downloaded and verified.")
            }
            Self::Failed { message, .. } => message.clone(),
        }
    }
}

pub type UpdateUiHandler = Rc<dyn Fn(&mut Window, &mut App) + 'static>;

/// Deterministic developer-only scenarios routed to application fixtures.
#[cfg(debug_assertions)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpdateFixtureKind {
    NoPublishedRelease,
    UpToDate,
    Available,
    ChecksumMismatch,
    Incompatible,
}

#[cfg(debug_assertions)]
pub type UpdateFixtureHandler = Rc<dyn Fn(UpdateFixtureKind, &mut Window, &mut App) + 'static>;

/// Application callbacks; no update policy is implemented in the renderer.
#[derive(Clone)]
pub struct UpdateUiHandlers {
    pub check: UpdateUiHandler,
    pub close: UpdateUiHandler,
    pub view_release: UpdateUiHandler,
    pub download: UpdateUiHandler,
    pub cancel_download: UpdateUiHandler,
    pub open_dmg: UpdateUiHandler,
    pub reveal_dmg: UpdateUiHandler,
    #[cfg(debug_assertions)]
    pub fixture: UpdateFixtureHandler,
}

/// Renders inert release notes and state-appropriate explicit actions.
#[must_use]
pub fn render_update_dialog_content(
    state: UpdateUiState,
    palette: &ShellPalette,
    handlers: UpdateUiHandlers,
) -> AnyElement {
    let message = state.primary_message();
    let close = handlers.close.clone();
    let mut content = v_flex()
        .w_full()
        .gap_4()
        .text_color(palette.text_primary)
        .child(div().text_base().font_semibold().child(message));

    content = match &state {
        UpdateUiState::UpdateAvailable {
            current,
            latest,
            notes,
            notes_truncated,
        } => content
            .child(
                v_flex()
                    .gap_1()
                    .text_sm()
                    .text_color(palette.text_secondary)
                    .child(format!("Current version: {current}"))
                    .child(format!("Latest version: {latest}")),
            )
            .child(
                div()
                    .max_h(px(220.0))
                    .overflow_y_scrollbar()
                    .p_3()
                    .rounded_md()
                    .bg(palette.surface)
                    .text_sm()
                    .child(notes.clone()),
            )
            .children(notes_truncated.then(|| {
                div()
                    .text_xs()
                    .text_color(palette.text_muted)
                    .child("Release notes were truncated. View the release for the complete text.")
            })),
        UpdateUiState::Downloading {
            downloaded_bytes,
            total_bytes,
            ..
        } => {
            let progress = total_bytes.and_then(|total| {
                (total > 0).then(|| {
                    let percent = downloaded_bytes.saturating_mul(100) / total;
                    format!("{} of {} bytes ({percent}%)", downloaded_bytes, total)
                })
            });
            content.child(div().text_sm().text_color(palette.text_secondary).child(
                progress.unwrap_or_else(|| format!("{} bytes downloaded", downloaded_bytes)),
            ))
        }
        UpdateUiState::Downloaded { .. } => content.child(
            div()
                .text_sm()
                .text_color(palette.text_secondary)
                .child("The DMG was verified but has not been opened or installed."),
        ),
        UpdateUiState::Failed { retry_after, .. } => {
            content.children(retry_after.as_ref().map(|value| {
                div()
                    .text_sm()
                    .text_color(palette.text_secondary)
                    .child(format!("Try again after: {value}"))
            }))
        }
        _ => content,
    };

    let actions = h_flex()
        .w_full()
        .justify_end()
        .gap_2()
        .children(matches!(state, UpdateUiState::UpToDate { .. }).then(|| {
            let view = handlers.view_release.clone();
            Button::new("update-view-releases")
                .label("View Releases")
                .on_click(move |_, window, cx| view(window, cx))
        }))
        .children(
            matches!(state, UpdateUiState::UpdateAvailable { .. }).then(|| {
                let view = handlers.view_release.clone();
                Button::new("update-view-release")
                    .label("View Release")
                    .on_click(move |_, window, cx| view(window, cx))
            }),
        )
        .children(
            matches!(state, UpdateUiState::UpdateAvailable { .. }).then(|| {
                let download = handlers.download.clone();
                Button::new("update-download")
                    .label("Download Update")
                    .primary()
                    .on_click(move |_, window, cx| download(window, cx))
            }),
        )
        .children(matches!(state, UpdateUiState::Downloading { .. }).then(|| {
            let cancel = handlers.cancel_download.clone();
            Button::new("update-cancel-download")
                .label("Cancel Download")
                .on_click(move |_, window, cx| cancel(window, cx))
        }))
        .children(matches!(state, UpdateUiState::Downloaded { .. }).then(|| {
            let reveal = handlers.reveal_dmg.clone();
            Button::new("update-reveal-dmg")
                .label("Reveal in Finder")
                .on_click(move |_, window, cx| reveal(window, cx))
        }))
        .children(matches!(state, UpdateUiState::Downloaded { .. }).then(|| {
            let open = handlers.open_dmg.clone();
            Button::new("update-open-dmg")
                .label("Open DMG")
                .primary()
                .on_click(move |_, window, cx| open(window, cx))
        }))
        .children(
            (!matches!(
                state,
                UpdateUiState::Checking | UpdateUiState::Downloading { .. }
            ))
            .then(|| {
                Button::new("update-close")
                    .label(
                        if matches!(
                            state,
                            UpdateUiState::UpdateAvailable { .. }
                                | UpdateUiState::Downloaded { .. }
                        ) {
                            "Later"
                        } else {
                            "Close"
                        },
                    )
                    .on_click(move |_, window, cx| close(window, cx))
            }),
        );

    content.child(actions).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_has_honest_primary_copy_and_only_network_states_are_busy() {
        let states = [
            UpdateUiState::Idle,
            UpdateUiState::Checking,
            UpdateUiState::NoPublishedRelease,
            UpdateUiState::UpToDate {
                current: String::from("0.1.0"),
            },
            UpdateUiState::UpdateAvailable {
                current: String::from("0.1.0"),
                latest: String::from("0.1.1"),
                notes: String::from("plain <script> text"),
                notes_truncated: false,
            },
            UpdateUiState::Incompatible {
                latest: String::from("0.1.1"),
                required_macos: String::from("15.0"),
            },
            UpdateUiState::Downloading {
                latest: String::from("0.1.1"),
                downloaded_bytes: 4,
                total_bytes: None,
            },
            UpdateUiState::Downloaded {
                latest: String::from("0.1.1"),
                dmg_path: PathBuf::from("/tmp/Umark.dmg"),
            },
            UpdateUiState::Failed {
                message: String::from("The update check failed."),
                retry_after: None,
            },
        ];
        assert!(
            states
                .iter()
                .all(|state| !state.primary_message().is_empty())
        );
        assert_eq!(states.iter().filter(|state| state.busy()).count(), 2);
        assert!(states[4].primary_message().contains("0.1.1"));
        assert!(!states[4].primary_message().contains("<script>"));
    }
}
