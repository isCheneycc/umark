//! Stable macOS application-storage locations.
//!
//! This module resolves platform paths only. Directory creation and file I/O
//! remain the responsibility of the caller-owned persistence or Recovery
//! coordinator so blocking operations stay off the UI thread.

use std::error::Error;
use std::ffi::OsString;
use std::fmt::{self, Display, Formatter};
use std::path::{Path, PathBuf};

const APPLICATION_DIRECTORY_NAME: &str = "Umark";
const APPLICATION_STATE_FILE_NAME: &str = "state.json";
const RECOVERY_DIRECTORY_NAME: &str = "Recovery";
const TEMPORARY_ATTACHMENTS_DIRECTORY_NAME: &str = "TemporaryAttachments";
const APPLICATION_SUPPORT_OVERRIDE: &str = "UMARK_APPLICATION_SUPPORT_DIRECTORY";

/// Failure to resolve a stable per-user application data directory.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ApplicationPathError {
    /// The operating-system directory provider did not expose a data path.
    DataDirectoryUnavailable,
    /// The explicit packaging-test storage override was not absolute.
    ApplicationSupportOverrideNotAbsolute,
}

impl Display for ApplicationPathError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::DataDirectoryUnavailable => {
                formatter.write_str("the per-user application data directory is unavailable")
            }
            Self::ApplicationSupportOverrideNotAbsolute => {
                formatter.write_str("UMARK_APPLICATION_SUPPORT_DIRECTORY must be an absolute path")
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
    if let Some(directory) =
        application_support_override(std::env::var_os(APPLICATION_SUPPORT_OVERRIDE))?
    {
        return Ok(directory);
    }
    let data_directory = dirs::data_dir().ok_or(ApplicationPathError::DataDirectoryUnavailable)?;
    Ok(data_directory.join(APPLICATION_DIRECTORY_NAME))
}

fn application_support_override(
    configured: Option<OsString>,
) -> Result<Option<PathBuf>, ApplicationPathError> {
    let Some(configured) = configured else {
        return Ok(None);
    };
    let path = Path::new(&configured);
    if !path.is_absolute() {
        return Err(ApplicationPathError::ApplicationSupportOverrideNotAbsolute);
    }
    Ok(Some(path.to_path_buf()))
}

/// Returns the versioned application-state file location.
///
/// Resolving the path does not create directories or touch the filesystem.
pub fn application_state_path() -> Result<PathBuf, ApplicationPathError> {
    Ok(application_support_directory()?.join(APPLICATION_STATE_FILE_NAME))
}

/// Returns the directory reserved for versioned document Recovery records.
///
/// Resolving the path does not create the directory or perform file I/O. The
/// application passes this path to the UI-owned Recovery coordinator, which
/// keeps every blocking Recovery-store operation off the main thread without
/// coupling this platform crate to the document model.
pub fn application_recovery_directory() -> Result<PathBuf, ApplicationPathError> {
    Ok(application_support_directory()?.join(RECOVERY_DIRECTORY_NAME))
}

/// Returns the directory reserved for Recovery-bound Untitled attachments.
///
/// The path is deliberately a sibling of `Recovery` and `state.json`: session
/// resources remain discoverable after restart without becoming application
/// state or being serialized into the ordinary state file.
pub fn application_temporary_attachments_directory() -> Result<PathBuf, ApplicationPathError> {
    Ok(application_support_directory()?.join(TEMPORARY_ATTACHMENTS_DIRECTORY_NAME))
}

#[cfg(test)]
mod tests {
    use super::{
        application_recovery_directory, application_state_path, application_support_directory,
        application_support_override, application_temporary_attachments_directory,
    };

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

    #[test]
    fn recovery_directory_is_below_umark_application_support()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = application_support_directory()?;
        let recovery = application_recovery_directory()?;

        assert_eq!(recovery.parent(), Some(directory.as_path()));
        assert_eq!(recovery.file_name(), Some(std::ffi::OsStr::new("Recovery")));
        assert_ne!(recovery, application_state_path()?);
        Ok(())
    }

    #[test]
    fn temporary_attachments_are_a_dedicated_application_support_sibling()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = application_support_directory()?;
        let temporary = application_temporary_attachments_directory()?;

        assert_eq!(temporary.parent(), Some(directory.as_path()));
        assert_eq!(
            temporary.file_name(),
            Some(std::ffi::OsStr::new("TemporaryAttachments"))
        );
        assert_ne!(temporary, application_recovery_directory()?);
        assert_ne!(temporary, application_state_path()?);
        Ok(())
    }

    #[test]
    fn packaging_test_support_override_is_explicit_and_absolute() {
        assert_eq!(application_support_override(None), Ok(None));
        assert_eq!(
            application_support_override(Some(std::ffi::OsString::from(
                "/tmp/umark-packaging-support"
            ))),
            Ok(Some(std::path::PathBuf::from(
                "/tmp/umark-packaging-support"
            )))
        );
        assert_eq!(
            application_support_override(Some(std::ffi::OsString::from("relative/support"))),
            Err(super::ApplicationPathError::ApplicationSupportOverrideNotAbsolute)
        );
    }
}
