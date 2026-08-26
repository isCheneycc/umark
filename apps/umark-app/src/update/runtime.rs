use std::fs::File;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use anyhow::{Context as _, Result, anyhow};
use gpui::{App, AppContext as _, Context, Entity, Global, Subscription};
use gpui_component::WindowExt as _;
use semver::Version;
use umark_macos::update::{
    DownloadRequest as MacDownloadRequest, HttpRequest as MacHttpRequest, MacDownloadClient,
    MacHttpClient, UpdatePlatformError,
};
use umark_ui::shell::UmarkRoot;
use umark_ui::update_dialog::{UpdateUiHandlers, UpdateUiState};

#[cfg(debug_assertions)]
use umark_ui::update_dialog::UpdateFixtureKind;

use super::{
    CurrentAppIdentity, CurrentAppIdentityProvider, DownloadProgress, GitHubLatestReleaseSource,
    MacOsVersion, UpdateCheckState, UpdateCoordinator, UpdateDownloadRequest,
    UpdateDownloadResponse, UpdateDownloadTransport, UpdateError, UpdateErrorKind,
    UpdateHttpRequest, UpdateHttpResponse, UpdateReleaseSource, UpdateTransport,
    verify_downloaded_candidate,
};

#[cfg(debug_assertions)]
use super::{
    FixtureReleaseSource, LatestRelease, ReleaseAssets, ReleaseIntegrity, UpdateAsset,
    UpdateRelease, expected_asset_names, validate_manifest, validate_sha_record,
};

#[derive(Clone, Copy, Debug, Default)]
struct MacUrlSessionTransport;

impl UpdateTransport for MacUrlSessionTransport {
    fn execute(&self, request: UpdateHttpRequest) -> Result<UpdateHttpResponse, UpdateError> {
        MacHttpClient
            .execute(
                MacHttpRequest {
                    url: request.url,
                    headers: request.headers,
                    timeout: request.timeout,
                    max_body_bytes: request.max_body_bytes,
                },
                request.cancel,
            )
            .map(|response| UpdateHttpResponse {
                status: response.status,
                final_url: response.final_url,
                headers: response.headers,
                body: response.body,
            })
            .map_err(map_platform_error)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct MacUrlSessionDownloadTransport;

impl UpdateDownloadTransport for MacUrlSessionDownloadTransport {
    fn download(
        &self,
        request: UpdateDownloadRequest,
        target: File,
        cancel: Arc<AtomicBool>,
        progress: Arc<dyn Fn(DownloadProgress) + Send + Sync>,
    ) -> Result<UpdateDownloadResponse, UpdateError> {
        MacDownloadClient
            .download(
                MacDownloadRequest {
                    url: request.url,
                    timeout: request.timeout,
                    max_bytes: request.max_bytes,
                },
                target,
                cancel,
                Arc::new(move |native| {
                    progress(DownloadProgress {
                        downloaded_bytes: native.downloaded_bytes,
                        total_bytes: native.total_bytes,
                    });
                }),
            )
            .map(|response| UpdateDownloadResponse {
                status: response.status,
                final_url: response.final_url,
                content_length: response.content_length,
                written_bytes: response.written_bytes,
            })
            .map_err(map_platform_error)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct BundleCurrentAppIdentityProvider;

impl CurrentAppIdentityProvider for BundleCurrentAppIdentityProvider {
    fn current_identity(&self) -> Result<CurrentAppIdentity, UpdateError> {
        match umark_macos::update::main_bundle_app_identity() {
            Ok(identity) => {
                if identity.bundle_identifier != "io.github.ischeneycc.umark" {
                    return development_identity_or_error(UpdatePlatformError::BundleValueInvalid(
                        "CFBundleIdentifier",
                    ));
                }
                let version = strict_bundle_version(&identity.version)?;
                if identity.build.is_empty()
                    || identity.build.trim() != identity.build
                    || identity.build.len() > 64
                {
                    return Err(UpdateError::new(
                        UpdateErrorKind::Identity,
                        "CFBundleVersion is missing or invalid",
                    ));
                }
                Ok(CurrentAppIdentity {
                    version,
                    build: identity.build,
                    development: false,
                })
            }
            Err(error) => development_identity_or_error(error),
        }
    }
}

fn strict_bundle_version(value: &str) -> Result<Version, UpdateError> {
    let version = Version::parse(value).map_err(|_| {
        UpdateError::new(
            UpdateErrorKind::Identity,
            "CFBundleShortVersionString is not a semantic version",
        )
    })?;
    if version.pre.is_empty()
        && version.build.is_empty()
        && value.split('.').count() == 3
        && value == version.to_string()
    {
        Ok(version)
    } else {
        Err(UpdateError::new(
            UpdateErrorKind::Identity,
            "CFBundleShortVersionString must be a canonical major.minor.patch version",
        ))
    }
}

#[cfg(debug_assertions)]
fn development_identity_or_error(
    platform_error: UpdatePlatformError,
) -> Result<CurrentAppIdentity, UpdateError> {
    let version = strict_bundle_version(env!("CARGO_PKG_VERSION"))?;
    eprintln!(
        "Umark update: using an explicit Development identity because this Cargo process has no formal bundle identity: {platform_error}"
    );
    Ok(CurrentAppIdentity {
        version,
        build: String::from("cargo-debug"),
        development: true,
    })
}

#[cfg(not(debug_assertions))]
fn development_identity_or_error(
    platform_error: UpdatePlatformError,
) -> Result<CurrentAppIdentity, UpdateError> {
    Err(UpdateError::new(
        UpdateErrorKind::Identity,
        format!("the formal application bundle identity is unavailable: {platform_error}"),
    ))
}

fn map_platform_error(error: UpdatePlatformError) -> UpdateError {
    let kind = match error {
        UpdatePlatformError::Timeout => UpdateErrorKind::Timeout,
        UpdatePlatformError::Cancelled => UpdateErrorKind::Cancelled,
        UpdatePlatformError::BodyTooLarge => UpdateErrorKind::DownloadTooLarge,
        UpdatePlatformError::FileIo { .. } | UpdatePlatformError::CacheDirectoryUnavailable => {
            UpdateErrorKind::Cache
        }
        UpdatePlatformError::BundleValueMissing(_) | UpdatePlatformError::BundleValueInvalid(_) => {
            UpdateErrorKind::Identity
        }
        UpdatePlatformError::InvalidUrl
        | UpdatePlatformError::InvalidResponse
        | UpdatePlatformError::Network { .. }
        | UpdatePlatformError::CallbackPanicked
        | UpdatePlatformError::WorkspaceRejected => UpdateErrorKind::Network,
    };
    UpdateError::new(kind, error.to_string())
}

struct UpdateRuntime {
    coordinator: UpdateCoordinator,
    current_identity: CurrentAppIdentity,
    identity_provider: Arc<dyn CurrentAppIdentityProvider>,
    production_source: Arc<dyn UpdateReleaseSource>,
    production_download_transport: Arc<dyn UpdateDownloadTransport>,
    cache_root: PathBuf,
    current_macos: MacOsVersion,
    root: Entity<UmarkRoot>,
    active_check_finished: Option<async_channel::Receiver<()>>,
    active_download_finished: Option<async_channel::Receiver<()>>,
    _quit_subscription: Subscription,
}

struct UpdateRuntimeGlobal {
    _runtime: Entity<UpdateRuntime>,
}

impl Global for UpdateRuntimeGlobal {}

impl UpdateRuntime {
    #[allow(clippy::too_many_arguments)]
    fn new(
        coordinator: UpdateCoordinator,
        current_identity: CurrentAppIdentity,
        identity_provider: Arc<dyn CurrentAppIdentityProvider>,
        production_source: Arc<dyn UpdateReleaseSource>,
        production_download_transport: Arc<dyn UpdateDownloadTransport>,
        cache_root: PathBuf,
        current_macos: MacOsVersion,
        root: Entity<UmarkRoot>,
        cx: &mut Context<Self>,
    ) -> Self {
        let quit_subscription = cx.on_app_quit(|this, _| {
            this.coordinator.application_will_quit();
            let check_finished = this.active_check_finished.take();
            let finished = this.active_download_finished.take();
            async move {
                if let Some(finished) = check_finished {
                    let _ignored = finished.recv().await;
                }
                if let Some(finished) = finished {
                    let _ignored = finished.recv().await;
                }
            }
        });
        Self {
            coordinator,
            current_identity,
            identity_provider,
            production_source,
            production_download_transport,
            cache_root,
            current_macos,
            root,
            active_check_finished: None,
            active_download_finished: None,
            _quit_subscription: quit_subscription,
        }
    }

    fn start_production_check(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.coordinator.state(),
            UpdateCheckState::Checking | UpdateCheckState::Downloading { .. }
        ) {
            self.publish(cx);
            return;
        }
        self.coordinator = UpdateCoordinator::new(
            Arc::clone(&self.identity_provider),
            Arc::clone(&self.production_source),
            Arc::clone(&self.production_download_transport),
            self.cache_root.clone(),
            self.current_macos,
        );
        self.start_check(cx);
    }

    fn start_check(&mut self, cx: &mut Context<Self>) {
        let prepared = self.coordinator.prepare_check();
        self.publish(cx);
        let job = match prepared {
            Ok(Some(job)) => job,
            Ok(None) => return,
            Err(error) => {
                self.publish_error(error, cx);
                return;
            }
        };
        let (finished_sender, finished_receiver) = async_channel::bounded(1);
        self.active_check_finished = Some(finished_receiver);
        let task = cx.background_executor().spawn(async move {
            let completion = job.run();
            let _ignored = finished_sender.try_send(());
            completion
        });
        cx.spawn(async move |this, cx| {
            let completion = task.await;
            if let Err(error) = this.update(cx, |this, cx| {
                this.active_check_finished = None;
                match this.coordinator.accept_check(completion) {
                    Ok(true) => this.publish(cx),
                    Ok(false) => eprintln!("Umark update: rejected stale check completion"),
                    Err(error) => this.publish_error(error, cx),
                }
            }) {
                eprintln!("Umark update: check completion lost its runtime: {error}");
            }
        })
        .detach();
    }

    fn start_download(&mut self, cx: &mut Context<Self>) {
        let (progress_sender, progress_receiver) = async_channel::bounded(64);
        let progress = Arc::new(move |progress: DownloadProgress| {
            let _ignored = progress_sender.try_send(progress);
        });
        let prepared = self.coordinator.prepare_download(progress);
        self.publish(cx);
        let job = match prepared {
            Ok(Some(job)) => job,
            Ok(None) => return,
            Err(error) => {
                self.publish_error(error, cx);
                return;
            }
        };
        let generation = job.generation();
        cx.spawn(async move |this, cx| {
            while let Ok(progress) = progress_receiver.recv().await {
                if this
                    .update(cx, |this, cx| {
                        if this.coordinator.apply_progress(generation, progress) {
                            this.publish(cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let (finished_sender, finished_receiver) = async_channel::bounded(1);
        self.active_download_finished = Some(finished_receiver);
        let task = cx.background_executor().spawn(async move {
            let completion = job.run();
            let _ignored = finished_sender.try_send(());
            completion
        });
        cx.spawn(async move |this, cx| {
            let completion = task.await;
            if let Err(error) = this.update(cx, |this, cx| {
                this.active_download_finished = None;
                match this.coordinator.accept_download(completion) {
                    Ok(true) => this.publish(cx),
                    Ok(false) => eprintln!("Umark update: rejected stale download completion"),
                    Err(error) => this.publish_error(error, cx),
                }
            }) {
                eprintln!("Umark update: download completion lost its runtime: {error}");
            }
        })
        .detach();
    }

    fn cancel_download(&mut self, cx: &mut Context<Self>) {
        if !self.coordinator.cancel_download() {
            eprintln!("Umark update: ignored cancel because no download is active");
        }
        self.publish(cx);
    }

    fn view_release(&mut self, cx: &mut Context<Self>) {
        let url = match self.coordinator.state() {
            UpdateCheckState::UpdateAvailable { release }
            | UpdateCheckState::Incompatible { release, .. }
            | UpdateCheckState::Downloading { release, .. }
            | UpdateCheckState::Downloaded { release, .. } => Some(release.page_url.as_str()),
            UpdateCheckState::UpToDate { .. } => {
                Some("https://github.com/isCheneycc/umark/releases")
            }
            _ => None,
        };
        let Some(url) = url else {
            self.publish_error(
                UpdateError::new(
                    UpdateErrorKind::InvalidRelease,
                    "no checked release page is available",
                ),
                cx,
            );
            return;
        };
        if let Err(error) = umark_macos::update::open_release_page(url) {
            self.publish_error(map_platform_error(error), cx);
        }
    }

    fn open_dmg(&mut self, cx: &mut Context<Self>) {
        let UpdateCheckState::Downloaded { release, dmg_path } = self.coordinator.state() else {
            self.publish_error(
                UpdateError::new(UpdateErrorKind::Cache, "no verified DMG is ready to open"),
                cx,
            );
            return;
        };
        let release = release.clone();
        let dmg_path = dmg_path.clone();
        if let Err(error) = verify_downloaded_candidate(&dmg_path, &release) {
            self.publish_error(error, cx);
            return;
        }
        if let Err(error) = umark_macos::update::open_downloaded_dmg(&dmg_path) {
            self.publish_error(map_platform_error(error), cx);
        }
    }

    fn reveal_dmg(&mut self, cx: &mut Context<Self>) {
        let UpdateCheckState::Downloaded { release, dmg_path } = self.coordinator.state() else {
            self.publish_error(
                UpdateError::new(UpdateErrorKind::Cache, "no verified DMG is ready to reveal"),
                cx,
            );
            return;
        };
        let release = release.clone();
        let dmg_path = dmg_path.clone();
        if let Err(error) = verify_downloaded_candidate(&dmg_path, &release) {
            self.publish_error(error, cx);
            return;
        }
        if let Err(error) = umark_macos::update::reveal_downloaded_dmg(&dmg_path) {
            self.publish_error(map_platform_error(error), cx);
        }
    }

    fn publish_error(&mut self, error: UpdateError, cx: &mut Context<Self>) {
        eprintln!("Umark update: {}", error.message);
        self.publish_presentation(
            UpdateUiState::Failed {
                message: friendly_error_message(&error),
                retry_after: error.retry_after.clone(),
            },
            cx,
        );
    }

    fn publish(&self, cx: &mut Context<Self>) {
        self.publish_presentation(self.presentation(), cx);
    }

    fn publish_presentation(&self, presentation: UpdateUiState, cx: &mut Context<Self>) {
        crate::bootstrap::set_application_menus(cx, presentation.busy());
        self.root.update(cx, |root, cx| {
            root.set_update_ui_state(presentation, cx);
        });
    }

    fn presentation(&self) -> UpdateUiState {
        match self.coordinator.state() {
            UpdateCheckState::Idle => UpdateUiState::Idle,
            UpdateCheckState::Checking => UpdateUiState::Checking,
            UpdateCheckState::NoPublishedRelease => UpdateUiState::NoPublishedRelease,
            UpdateCheckState::UpToDate { current } => UpdateUiState::UpToDate {
                current: current.to_string(),
            },
            UpdateCheckState::UpdateAvailable { release } => UpdateUiState::UpdateAvailable {
                current: self.current_identity.version.to_string(),
                latest: release.version.to_string(),
                notes: release.notes.clone(),
                notes_truncated: release.notes_truncated,
            },
            UpdateCheckState::Incompatible {
                release,
                required_macos,
            } => UpdateUiState::Incompatible {
                latest: release.version.to_string(),
                required_macos: required_macos.clone(),
            },
            UpdateCheckState::Downloading { release, progress } => UpdateUiState::Downloading {
                latest: release.version.to_string(),
                downloaded_bytes: progress.map_or(0, |value| value.downloaded_bytes),
                total_bytes: progress.and_then(|value| value.total_bytes),
            },
            UpdateCheckState::Downloaded { release, dmg_path } => UpdateUiState::Downloaded {
                latest: release.version.to_string(),
                dmg_path: dmg_path.clone(),
            },
            UpdateCheckState::Failed { error } => UpdateUiState::Failed {
                message: friendly_error_message(error),
                retry_after: error.retry_after.clone(),
            },
        }
    }

    #[cfg(debug_assertions)]
    fn start_fixture(&mut self, fixture: UpdateFixtureKind, cx: &mut Context<Self>) {
        if matches!(
            self.coordinator.state(),
            UpdateCheckState::Checking | UpdateCheckState::Downloading { .. }
        ) {
            self.publish(cx);
            return;
        }
        let (latest, download) = match debug_fixture(fixture) {
            Ok(fixture) => fixture,
            Err(error) => {
                self.publish_error(error, cx);
                return;
            }
        };
        let source: Arc<dyn UpdateReleaseSource> = Arc::new(FixtureReleaseSource::new(latest));
        self.coordinator = UpdateCoordinator::new(
            Arc::clone(&self.identity_provider),
            source,
            download,
            self.cache_root.clone(),
            self.current_macos,
        );
        self.start_check(cx);
    }
}

fn friendly_error_message(error: &UpdateError) -> String {
    match error.kind {
        UpdateErrorKind::Identity => String::from("Umark could not verify its current version."),
        UpdateErrorKind::Network | UpdateErrorKind::Timeout | UpdateErrorKind::Http => {
            String::from(
                "Umark could not reach the update service. Check your connection and try again.",
            )
        }
        UpdateErrorKind::RateLimited => {
            String::from("GitHub is temporarily limiting update checks. Please try again later.")
        }
        UpdateErrorKind::InvalidRelease
        | UpdateErrorKind::InvalidManifest
        | UpdateErrorKind::InvalidChecksum => {
            String::from("The published update did not pass Umark's security checks.")
        }
        UpdateErrorKind::DownloadTooLarge => {
            String::from("The update exceeds Umark's 500 MiB download limit.")
        }
        UpdateErrorKind::Cancelled => String::from("The update download was cancelled."),
        UpdateErrorKind::Cache => {
            String::from("Umark could not safely store the downloaded update.")
        }
        UpdateErrorKind::Stale | UpdateErrorKind::Busy => {
            String::from("The update request is no longer current. Please try again.")
        }
    }
}

pub fn install(root: Entity<UmarkRoot>, cx: &mut App) -> Result<()> {
    let identity_provider: Arc<dyn CurrentAppIdentityProvider> =
        Arc::new(BundleCurrentAppIdentityProvider);
    let current_identity = identity_provider
        .current_identity()
        .context("current Umark identity is unavailable")?;
    let native_macos = umark_macos::update::operating_system_version()
        .map_err(|error| anyhow!("current macOS version is unavailable: {error}"))?;
    let current_macos = MacOsVersion {
        major: native_macos.major,
        minor: native_macos.minor,
        patch: native_macos.patch,
    };
    let cache_root = umark_macos::update::update_cache_directory()
        .map_err(|error| anyhow!("update cache path is unavailable: {error}"))?;
    let transport: Arc<dyn UpdateTransport> = Arc::new(MacUrlSessionTransport);
    let source: Arc<dyn UpdateReleaseSource> = Arc::new(GitHubLatestReleaseSource::new(transport));
    let download_transport: Arc<dyn UpdateDownloadTransport> =
        Arc::new(MacUrlSessionDownloadTransport);
    let coordinator = UpdateCoordinator::new(
        Arc::clone(&identity_provider),
        Arc::clone(&source),
        Arc::clone(&download_transport),
        cache_root.clone(),
        current_macos,
    );
    let runtime_root = root.clone();
    let runtime = cx.new(|cx| {
        UpdateRuntime::new(
            coordinator,
            current_identity,
            identity_provider,
            source,
            download_transport,
            cache_root,
            current_macos,
            runtime_root,
            cx,
        )
    });
    let weak = runtime.downgrade();
    let check = weak.clone();
    let download = weak.clone();
    let cancel = weak.clone();
    let view = weak.clone();
    let open = weak.clone();
    let reveal = weak.clone();
    #[cfg(debug_assertions)]
    let fixture_runtime = weak.clone();
    root.update(cx, |root, cx| {
        root.install_update_ui(
            UpdateUiHandlers {
                check: Rc::new(move |_, cx| {
                    let _ignored = check.update(cx, UpdateRuntime::start_production_check);
                }),
                close: Rc::new(move |window, cx| window.close_dialog(cx)),
                view_release: Rc::new(move |_, cx| {
                    let _ignored = view.update(cx, UpdateRuntime::view_release);
                }),
                download: Rc::new(move |_, cx| {
                    let _ignored = download.update(cx, UpdateRuntime::start_download);
                }),
                cancel_download: Rc::new(move |_, cx| {
                    let _ignored = cancel.update(cx, UpdateRuntime::cancel_download);
                }),
                open_dmg: Rc::new(move |_, cx| {
                    let _ignored = open.update(cx, UpdateRuntime::open_dmg);
                }),
                reveal_dmg: Rc::new(move |_, cx| {
                    let _ignored = reveal.update(cx, UpdateRuntime::reveal_dmg);
                }),
                #[cfg(debug_assertions)]
                fixture: Rc::new(move |fixture, _, cx| {
                    let _ignored = fixture_runtime.update(cx, |runtime, cx| {
                        runtime.start_fixture(fixture, cx);
                    });
                }),
            },
            cx,
        )
        .map_err(anyhow::Error::msg)
    })?;
    cx.set_global(UpdateRuntimeGlobal {
        _runtime: runtime.clone(),
    });
    Ok(())
}

#[cfg(debug_assertions)]
#[derive(Clone)]
struct DebugFixtureDownloadTransport {
    bytes: Vec<u8>,
}

#[cfg(debug_assertions)]
impl UpdateDownloadTransport for DebugFixtureDownloadTransport {
    fn download(
        &self,
        request: UpdateDownloadRequest,
        mut target: File,
        cancel: Arc<AtomicBool>,
        progress: Arc<dyn Fn(DownloadProgress) + Send + Sync>,
    ) -> Result<UpdateDownloadResponse, UpdateError> {
        use std::io::Write as _;
        use std::sync::atomic::Ordering;
        if cancel.load(Ordering::Acquire) {
            return Err(UpdateError::new(
                UpdateErrorKind::Cancelled,
                "fixture cancelled",
            ));
        }
        target.write_all(&self.bytes).map_err(|error| {
            UpdateError::new(
                UpdateErrorKind::Cache,
                format!("fixture write failed: {error}"),
            )
        })?;
        target.sync_all().map_err(|error| {
            UpdateError::new(
                UpdateErrorKind::Cache,
                format!("fixture sync failed: {error}"),
            )
        })?;
        progress(DownloadProgress {
            downloaded_bytes: self.bytes.len() as u64,
            total_bytes: Some(self.bytes.len() as u64),
        });
        Ok(UpdateDownloadResponse {
            status: 200,
            final_url: request.url,
            content_length: Some(self.bytes.len() as u64),
            written_bytes: self.bytes.len() as u64,
        })
    }
}

#[cfg(debug_assertions)]
type DebugFixtureResult = (
    Result<LatestRelease, UpdateError>,
    Arc<dyn UpdateDownloadTransport>,
);

#[cfg(debug_assertions)]
fn debug_fixture(fixture: UpdateFixtureKind) -> Result<DebugFixtureResult, UpdateError> {
    use sha2::{Digest as _, Sha256};
    let bytes = b"Umark Step 15E local fixture DMG".to_vec();
    let download: Arc<dyn UpdateDownloadTransport> = Arc::new(DebugFixtureDownloadTransport {
        bytes: bytes.clone(),
    });
    if fixture == UpdateFixtureKind::NoPublishedRelease {
        return Ok((Ok(LatestRelease::NoPublishedRelease), download));
    }
    if fixture == UpdateFixtureKind::ChecksumMismatch {
        return Ok((
            Err(UpdateError::new(
                UpdateErrorKind::InvalidChecksum,
                "fixture checksum mismatch",
            )),
            download,
        ));
    }
    let version = if fixture == UpdateFixtureKind::UpToDate {
        Version::new(0, 1, 0)
    } else {
        Version::new(0, 1, 1)
    };
    let minimum = if fixture == UpdateFixtureKind::Incompatible {
        "99.0"
    } else {
        "14.0"
    };
    let names = expected_asset_names(&version);
    let sha = format!("{:x}", Sha256::digest(&bytes));
    let manifest_bytes = format!(
        r#"{{"product":"Umark","version":"{version}","commit":"0123456789abcdef0123456789abcdef01234567","architecture":"arm64","minimumMacOS":"{minimum}","signing":"ad-hoc","notarized":false,"bundleIdentifier":"io.github.ischeneycc.umark","quickLookExtensionIdentifier":"io.github.ischeneycc.umark.quicklook","quickLookUTI":"net.daringfireball.markdown","dmg":"{}","sha256":"{sha}"}}"#,
        names[0]
    )
    .into_bytes();
    let sha_bytes = format!("{sha}  {}\n", names[0]).into_bytes();
    let manifest = validate_manifest(&manifest_bytes, &version, &names[0])?;
    let validated_sha = validate_sha_record(&sha_bytes, &names[0])?;
    let asset = |name: String| UpdateAsset {
        url: format!("https://github.com/isCheneycc/umark/releases/download/v{version}/{name}"),
        name,
        size: bytes.len() as u64,
    };
    let release = UpdateRelease {
        version: version.clone(),
        name: format!("Umark {version}"),
        notes: String::from(
            "This is inert plain-text release-note fixture content. <script> is not executed.",
        ),
        notes_truncated: false,
        page_url: format!("https://github.com/isCheneycc/umark/releases/tag/v{version}"),
        published_at: String::from("2026-08-26T00:00:00Z"),
        assets: ReleaseAssets {
            dmg: asset(names[0].clone()),
            sha256: asset(names[1].clone()),
            manifest: asset(names[2].clone()),
        },
        integrity: ReleaseIntegrity {
            manifest,
            manifest_bytes,
            sha_record_bytes: sha_bytes,
            sha256: validated_sha,
        },
    };
    Ok((Ok(LatestRelease::Published(Box::new(release))), download))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_version_parser_is_canonical_and_numeric() {
        assert_eq!(strict_bundle_version("0.1.0"), Ok(Version::new(0, 1, 0)));
        assert!(strict_bundle_version("0.1").is_err());
        assert!(strict_bundle_version("0.1.0-alpha").is_err());
        assert!(strict_bundle_version(" 0.1.0").is_err());
    }

    #[test]
    #[cfg(debug_assertions)]
    fn fixture_available_uses_exact_release_contract_without_network() {
        let fixture = debug_fixture(UpdateFixtureKind::Available);
        let Ok((Ok(LatestRelease::Published(release)), _)) = fixture else {
            panic!("available fixture did not build");
        };
        assert_eq!(release.version, Version::new(0, 1, 1));
        assert_eq!(
            release.assets.dmg.name,
            "Umark-v0.1.1-arm64-unnotarized.dmg"
        );
        assert_eq!(release.integrity.sha256, release.integrity.manifest.sha256);
    }
}
