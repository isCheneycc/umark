//! Stable macOS application-storage locations.
//!
//! This module resolves platform paths only. Directory creation and file I/O
//! remain the responsibility of the application persistence layer so callers
//! can keep those blocking operations off the UI thread.

use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::path::PathBuf;

const APPLICATION_DIRECTORY_NAME: &str = "Umark";
const APPLICATION_STATE_FILE_NAME: &str = "state.json";

/// Failure to resolve a stable per-user application data directory.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ApplicationPathError {
    /// The operating-system directory provider did not expose a data path.
    DataDirectoryUnavailable,
}

impl Display for ApplicationPathError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::DataDirectoryUnavailable => {
                formatter.write_str("the per-user application data directory is unavailable")
            }
        }
    }
}

impl Error for ApplicationPathError {}

/// Returns Umark's per-user application support directory.
///
/// On macOS, `dirs::data_dir()` resolves to
/// `~/Library/Application Support`, so this returns
/// `~/Library/Application Support/Umark` without relying on a Homebrew- or
/// shell-specific home-directory expansion.
pub fn application_support_directory() -> Result<PathBuf, ApplicationPathError> {
    let data_directory = dirs::data_dir().ok_or(ApplicationPathError::DataDirectoryUnavailable)?;
    Ok(data_directory.join(APPLICATION_DIRECTORY_NAME))
}

/// Returns the versioned application-state file location.
///
/// Resolving the path does not create directories or touch the filesystem.
pub fn application_state_path() -> Result<PathBuf, ApplicationPathError> {
    Ok(application_support_directory()?.join(APPLICATION_STATE_FILE_NAME))
}

#[cfg(test)]
mod tests {
    use super::{application_state_path, application_support_directory};

    #[test]
    fn state_path_is_below_umark_application_support() -> Result<(), Box<dyn std::error::Error>> {
        let directory = application_support_directory()?;
        let state_path = application_state_path()?;

        assert_eq!(directory.file_name(), Some(std::ffi::OsStr::new("Umark")));
        assert_eq!(state_path.parent(), Some(directory.as_path()));
        assert_eq!(
            state_path.file_name(),
            Some(std::ffi::OsStr::new("state.json"))
        );
        Ok(())
    }
}
