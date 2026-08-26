use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use semver::Version;

use super::{
    CurrentAppIdentity, CurrentAppIdentityProvider, DownloadProgress, LatestRelease, MacOsVersion,
    UpdateDownloadCompletion, UpdateDownloadJob, UpdateDownloadTransport, UpdateError,
    UpdateErrorKind, UpdateRelease, UpdateReleaseSource,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UpdateCheckState {
    Idle,
    Checking,
    NoPublishedRelease,
    UpToDate {
        current: Version,
    },
    UpdateAvailable {
        release: UpdateRelease,
    },
    Incompatible {
        release: UpdateRelease,
        required_macos: String,
    },
    Downloading {
        release: UpdateRelease,
        progress: Option<DownloadProgress>,
    },
    Downloaded {
        release: UpdateRelease,
        dmg_path: PathBuf,
    },
    Failed {
        error: UpdateError,
    },
}

#[derive(Clone)]
pub struct UpdateCheckJob {
    generation: u64,
    identity: CurrentAppIdentity,
    current_macos: MacOsVersion,
    source: Arc<dyn UpdateReleaseSource>,
    cancel: Arc<AtomicBool>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpdateCheckCompletion {
    generation: u64,
    result: Result<LatestRelease, UpdateError>,
}

impl UpdateCheckJob {
    pub fn run(self) -> UpdateCheckCompletion {
        UpdateCheckCompletion {
            generation: self.generation,
            result: self
                .source
                .latest_release(&self.identity, self.current_macos, self.cancel),
        }
    }
}

pub struct UpdateCoordinator {
    identity_provider: Arc<dyn CurrentAppIdentityProvider>,
    source: Arc<dyn UpdateReleaseSource>,
    download_transport: Arc<dyn UpdateDownloadTransport>,
    cache_root: PathBuf,
    current_macos: MacOsVersion,
    check_generation: u64,
    download_generation: u64,
    active_check: Option<(u64, Arc<AtomicBool>)>,
    active_download: Option<(u64, Arc<AtomicBool>)>,
    latest_state: UpdateCheckState,
}

impl UpdateCoordinator {
    pub fn new(
        identity_provider: Arc<dyn CurrentAppIdentityProvider>,
        source: Arc<dyn UpdateReleaseSource>,
        download_transport: Arc<dyn UpdateDownloadTransport>,
        cache_root: PathBuf,
        current_macos: MacOsVersion,
    ) -> Self {
        Self {
            identity_provider,
            source,
            download_transport,
            cache_root,
            current_macos,
            check_generation: 0,
            download_generation: 0,
            active_check: None,
            active_download: None,
            latest_state: UpdateCheckState::Idle,
        }
    }

    pub const fn state(&self) -> &UpdateCheckState {
        &self.latest_state
    }

    pub fn prepare_check(&mut self) -> Result<Option<UpdateCheckJob>, UpdateError> {
        if self.active_check.is_some() || self.active_download.is_some() {
            return Ok(None);
        }
        let identity = self.identity_provider.current_identity()?;
        self.check_generation = self.check_generation.checked_add(1).ok_or_else(|| {
            UpdateError::new(
                UpdateErrorKind::Stale,
                "update check generation is exhausted",
            )
        })?;
        let generation = self.check_generation;
        let cancel = Arc::new(AtomicBool::new(false));
        self.active_check = Some((generation, Arc::clone(&cancel)));
        self.latest_state = UpdateCheckState::Checking;
        Ok(Some(UpdateCheckJob {
            generation,
            identity,
            current_macos: self.current_macos,
            source: Arc::clone(&self.source),
            cancel,
        }))
    }

    pub fn accept_check(&mut self, completion: UpdateCheckCompletion) -> Result<bool, UpdateError> {
        if self
            .active_check
            .as_ref()
            .map(|(generation, _)| *generation)
            != Some(completion.generation)
            || completion.generation != self.check_generation
        {
            return Ok(false);
        }
        self.active_check = None;
        let current = self.identity_provider.current_identity()?.version;
        self.latest_state = match completion.result {
            Ok(LatestRelease::NoPublishedRelease) => UpdateCheckState::NoPublishedRelease,
            Ok(LatestRelease::Published(release)) if release.version > current => {
                let release = *release;
                if release.integrity.manifest.minimum_macos > self.current_macos {
                    UpdateCheckState::Incompatible {
                        required_macos: release.integrity.manifest.minimum_macos_text.clone(),
                        release,
                    }
                } else {
                    UpdateCheckState::UpdateAvailable { release }
                }
            }
            Ok(LatestRelease::Published(_)) => UpdateCheckState::UpToDate { current },
            Err(error) => UpdateCheckState::Failed { error },
        };
        Ok(true)
    }

    pub fn prepare_download(
        &mut self,
        progress: Arc<dyn Fn(DownloadProgress) + Send + Sync>,
    ) -> Result<Option<UpdateDownloadJob>, UpdateError> {
        if self.active_check.is_some() || self.active_download.is_some() {
            return Ok(None);
        }
        let release = match &self.latest_state {
            UpdateCheckState::UpdateAvailable { release } => release.clone(),
            _ => {
                return Err(UpdateError::new(
                    UpdateErrorKind::Busy,
                    "no compatible checked update is ready to download",
                ));
            }
        };
        self.download_generation = self.download_generation.checked_add(1).ok_or_else(|| {
            UpdateError::new(
                UpdateErrorKind::Stale,
                "update download generation is exhausted",
            )
        })?;
        let generation = self.download_generation;
        let cancel = Arc::new(AtomicBool::new(false));
        let current_identity = self.identity_provider.current_identity()?;
        self.active_download = Some((generation, Arc::clone(&cancel)));
        self.latest_state = UpdateCheckState::Downloading {
            release: release.clone(),
            progress: None,
        };
        Ok(Some(UpdateDownloadJob {
            generation,
            release,
            current_identity,
            source: Arc::clone(&self.source),
            transport: Arc::clone(&self.download_transport),
            cache_root: self.cache_root.clone(),
            cancel,
            progress,
        }))
    }

    pub fn apply_progress(&mut self, generation: u64, progress: DownloadProgress) -> bool {
        if self.active_download.as_ref().map(|(active, _)| *active) != Some(generation) {
            return false;
        }
        let UpdateCheckState::Downloading { release, .. } = &self.latest_state else {
            return false;
        };
        self.latest_state = UpdateCheckState::Downloading {
            release: release.clone(),
            progress: Some(progress),
        };
        true
    }

    pub fn cancel_download(&mut self) -> bool {
        let Some((_, cancel)) = &self.active_download else {
            return false;
        };
        cancel.store(true, Ordering::Release);
        true
    }

    pub fn accept_download(
        &mut self,
        completion: UpdateDownloadCompletion,
    ) -> Result<bool, UpdateError> {
        if self.active_download.as_ref().map(|(active, _)| *active) != Some(completion.generation)
            || completion.generation != self.download_generation
        {
            return Ok(false);
        }
        self.active_download = None;
        self.latest_state = match completion.result {
            Ok(dmg_path) => UpdateCheckState::Downloaded {
                release: completion.release,
                dmg_path,
            },
            Err(error) if error.kind == UpdateErrorKind::Cancelled => {
                UpdateCheckState::UpdateAvailable {
                    release: completion.release,
                }
            }
            Err(error) => UpdateCheckState::Failed { error },
        };
        Ok(true)
    }

    pub fn application_will_quit(&mut self) {
        if let Some((_, cancel)) = self.active_download.take() {
            cancel.store(true, Ordering::Release);
        }
        if let Some((_, cancel)) = self.active_check.take() {
            cancel.store(true, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::{
        FixtureReleaseSource, ReleaseAssets, ReleaseIntegrity, ReleaseManifest, UpdateAsset,
    };
    use std::fs::File;
    use std::sync::atomic::AtomicBool;

    #[derive(Clone)]
    struct Identity(Version);

    impl CurrentAppIdentityProvider for Identity {
        fn current_identity(&self) -> Result<CurrentAppIdentity, UpdateError> {
            Ok(CurrentAppIdentity {
                version: self.0.clone(),
                build: String::from("test"),
                development: true,
            })
        }
    }

    struct NoDownload;

    impl UpdateDownloadTransport for NoDownload {
        fn download(
            &self,
            _request: crate::update::UpdateDownloadRequest,
            _target: File,
            _cancel: Arc<AtomicBool>,
            _progress: Arc<dyn Fn(DownloadProgress) + Send + Sync>,
        ) -> Result<crate::update::UpdateDownloadResponse, UpdateError> {
            Err(UpdateError::new(UpdateErrorKind::Network, "not used"))
        }
    }

    fn release(version: &str, minimum: &str) -> UpdateRelease {
        let parsed = Version::parse(version).unwrap_or_else(|error| panic!("bad version: {error}"));
        let names = crate::update::expected_asset_names(&parsed);
        let asset = |name: String| UpdateAsset {
            name,
            url: String::from("https://github.com/isCheneycc/umark/releases/download/fixture"),
            size: 1,
        };
        UpdateRelease {
            version: parsed.clone(),
            name: format!("Umark {version}"),
            notes: String::new(),
            notes_truncated: false,
            page_url: String::from("https://github.com/isCheneycc/umark/releases/tag/fixture"),
            published_at: String::new(),
            assets: ReleaseAssets {
                dmg: asset(names[0].clone()),
                sha256: asset(names[1].clone()),
                manifest: asset(names[2].clone()),
            },
            integrity: ReleaseIntegrity {
                manifest: ReleaseManifest {
                    product: String::from("Umark"),
                    version: parsed,
                    commit: "a".repeat(40),
                    architecture: String::from("arm64"),
                    minimum_macos: MacOsVersion::parse(minimum)
                        .unwrap_or_else(|error| panic!("bad macOS fixture: {error}")),
                    minimum_macos_text: String::from(minimum),
                    signing: String::from("ad-hoc"),
                    notarized: false,
                    bundle_identifier: String::from("io.github.ischeneycc.umark"),
                    quick_look_extension_identifier: String::from(
                        "io.github.ischeneycc.umark.quicklook",
                    ),
                    quick_look_uti: String::from("net.daringfireball.markdown"),
                    dmg: names[0].clone(),
                    sha256: "a".repeat(64),
                },
                manifest_bytes: Vec::new(),
                sha_record_bytes: Vec::new(),
                sha256: "a".repeat(64),
            },
        }
    }

    fn coordinator(latest: LatestRelease) -> UpdateCoordinator {
        UpdateCoordinator::new(
            Arc::new(Identity(Version::new(0, 1, 0))),
            Arc::new(FixtureReleaseSource::new(Ok(latest))),
            Arc::new(NoDownload),
            std::env::temp_dir().join("umark-update-coordinator-test"),
            MacOsVersion::parse("14.0").unwrap_or(MacOsVersion {
                major: 14,
                minor: 0,
                patch: 0,
            }),
        )
    }

    #[test]
    fn no_release_equal_newer_ahead_and_incompatible_are_distinct() {
        let mut none = coordinator(LatestRelease::NoPublishedRelease);
        let Some(job) = none.prepare_check().ok().flatten() else {
            panic!("first update check was not prepared");
        };
        assert!(none.prepare_check().ok().flatten().is_none());
        assert!(none.accept_check(job.run()).unwrap_or(false));
        assert_eq!(none.state(), &UpdateCheckState::NoPublishedRelease);

        for (remote, expected) in [
            ("0.1.0", "up-to-date"),
            ("0.1.1", "available"),
            ("0.0.9", "up-to-date"),
        ] {
            let mut coordinator =
                coordinator(LatestRelease::Published(Box::new(release(remote, "14.0"))));
            let completion = coordinator
                .prepare_check()
                .ok()
                .flatten()
                .map(UpdateCheckJob::run);
            let Some(completion) = completion else {
                panic!("fixture check was not prepared");
            };
            coordinator.accept_check(completion).ok();
            match (expected, coordinator.state()) {
                ("up-to-date", UpdateCheckState::UpToDate { .. })
                | ("available", UpdateCheckState::UpdateAvailable { .. }) => {}
                _ => panic!("unexpected state: {:?}", coordinator.state()),
            }
        }

        let mut incompatible =
            coordinator(LatestRelease::Published(Box::new(release("0.1.1", "15.0"))));
        let completion = incompatible
            .prepare_check()
            .ok()
            .flatten()
            .map(UpdateCheckJob::run);
        let Some(completion) = completion else {
            panic!("incompatible fixture check was not prepared");
        };
        incompatible.accept_check(completion).ok();
        assert!(matches!(
            incompatible.state(),
            UpdateCheckState::Incompatible { .. }
        ));
    }

    #[test]
    fn stale_check_and_download_completion_never_replace_current_state() {
        let mut coordinator = coordinator(LatestRelease::NoPublishedRelease);
        let Some(completion) = coordinator
            .prepare_check()
            .ok()
            .flatten()
            .map(UpdateCheckJob::run)
        else {
            panic!("stale fixture check was not prepared");
        };
        coordinator.application_will_quit();
        assert!(!coordinator.accept_check(completion).unwrap_or(true));
    }

    struct CancelAwareSource {
        observed_cancel: Arc<AtomicBool>,
    }

    impl UpdateReleaseSource for CancelAwareSource {
        fn latest_release(
            &self,
            _identity: &CurrentAppIdentity,
            _current_macos: MacOsVersion,
            cancel: Arc<AtomicBool>,
        ) -> Result<LatestRelease, UpdateError> {
            self.observed_cancel
                .store(cancel.load(Ordering::Acquire), Ordering::Release);
            Err(UpdateError::new(UpdateErrorKind::Cancelled, "cancelled"))
        }

        fn refresh_integrity(
            &self,
            _release: &UpdateRelease,
            _identity: &CurrentAppIdentity,
            _cancel: Arc<AtomicBool>,
        ) -> Result<ReleaseIntegrity, UpdateError> {
            Err(UpdateError::new(UpdateErrorKind::Cancelled, "cancelled"))
        }
    }

    #[test]
    fn application_quit_cancels_the_exact_active_check_and_rejects_its_completion() {
        let observed_cancel = Arc::new(AtomicBool::new(false));
        let mut coordinator = UpdateCoordinator::new(
            Arc::new(Identity(Version::new(0, 1, 0))),
            Arc::new(CancelAwareSource {
                observed_cancel: Arc::clone(&observed_cancel),
            }),
            Arc::new(NoDownload),
            std::env::temp_dir().join("umark-update-quit-cancel-test"),
            MacOsVersion {
                major: 14,
                minor: 0,
                patch: 0,
            },
        );
        let Some(job) = coordinator.prepare_check().ok().flatten() else {
            panic!("quit-cancel fixture check was not prepared");
        };
        coordinator.application_will_quit();
        let completion = job.run();
        assert!(observed_cancel.load(Ordering::Acquire));
        assert!(!coordinator.accept_check(completion).unwrap_or(true));
    }
}
