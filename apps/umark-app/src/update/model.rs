use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use semver::Version;
use serde::Deserialize;
use sha2::{Digest as _, Sha256};
use url::Url;

pub const GITHUB_LATEST_RELEASE_ENDPOINT: &str =
    "https://api.github.com/repos/isCheneycc/umark/releases/latest";
pub const GITHUB_API_VERSION: &str = "2026-03-10";
pub const MAX_RELEASE_JSON_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_MANIFEST_BYTES: usize = 256 * 1024;
pub const MAX_SHA_RECORD_BYTES: usize = 4 * 1024;
pub const MAX_RELEASE_NOTES_BYTES: usize = 64 * 1024;
pub const MAX_DMG_BYTES: u64 = 500 * 1024 * 1024;
const MAX_TAG_BYTES: usize = 64;
const HTTP_TIMEOUT: Duration = Duration::from_secs(20);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CurrentAppIdentity {
    pub version: Version,
    pub build: String,
    pub development: bool,
}

pub trait CurrentAppIdentityProvider: Send + Sync {
    fn current_identity(&self) -> Result<CurrentAppIdentity, UpdateError>;
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct MacOsVersion {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl MacOsVersion {
    pub fn parse(value: &str) -> Result<Self, UpdateError> {
        if value.is_empty() || value.trim() != value || value.len() > 32 {
            return Err(UpdateError::security("invalid minimum macOS version"));
        }
        let parts = value.split('.').collect::<Vec<_>>();
        if !(2..=3).contains(&parts.len())
            || parts
                .iter()
                .any(|part| part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()))
        {
            return Err(UpdateError::security("invalid minimum macOS version"));
        }
        let parse = |part: &str| {
            part.parse::<u64>()
                .map_err(|_| UpdateError::security("invalid minimum macOS version"))
        };
        Ok(Self {
            major: parse(parts[0])?,
            minor: parse(parts[1])?,
            patch: parts.get(2).map_or(Ok(0), |part| parse(part))?,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpdateErrorKind {
    Identity,
    Network,
    Timeout,
    RateLimited,
    Http,
    InvalidRelease,
    InvalidManifest,
    InvalidChecksum,
    DownloadTooLarge,
    Cancelled,
    Cache,
    Stale,
    Busy,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpdateError {
    pub kind: UpdateErrorKind,
    pub message: String,
    pub retry_after: Option<String>,
}

impl UpdateError {
    pub fn new(kind: UpdateErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            retry_after: None,
        }
    }

    fn security(message: impl Into<String>) -> Self {
        Self::new(UpdateErrorKind::InvalidRelease, message)
    }

    fn cache(operation: &'static str, path: &Path, source: impl std::fmt::Display) -> Self {
        Self::new(
            UpdateErrorKind::Cache,
            format!(
                "update cache could not {operation} {}: {source}",
                path.display()
            ),
        )
    }
}

impl std::fmt::Display for UpdateError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for UpdateError {}

#[derive(Clone, Debug)]
pub struct UpdateHttpRequest {
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub timeout: Duration,
    pub max_body_bytes: usize,
    pub cancel: Arc<AtomicBool>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpdateHttpResponse {
    pub status: u16,
    pub final_url: String,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpdateDownloadRequest {
    pub url: String,
    pub timeout: Duration,
    pub max_bytes: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DownloadProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpdateDownloadResponse {
    pub status: u16,
    pub final_url: String,
    pub content_length: Option<u64>,
    pub written_bytes: u64,
}

pub trait UpdateTransport: Send + Sync {
    fn execute(&self, request: UpdateHttpRequest) -> Result<UpdateHttpResponse, UpdateError>;
}

pub trait UpdateDownloadTransport: Send + Sync {
    fn download(
        &self,
        request: UpdateDownloadRequest,
        target: File,
        cancel: Arc<AtomicBool>,
        progress: Arc<dyn Fn(DownloadProgress) + Send + Sync>,
    ) -> Result<UpdateDownloadResponse, UpdateError>;
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReleaseAssets {
    pub dmg: UpdateAsset,
    pub sha256: UpdateAsset,
    pub manifest: UpdateAsset,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpdateAsset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReleaseManifest {
    pub product: String,
    pub version: Version,
    pub commit: String,
    pub architecture: String,
    pub minimum_macos: MacOsVersion,
    pub minimum_macos_text: String,
    pub signing: String,
    pub notarized: bool,
    pub bundle_identifier: String,
    pub quick_look_extension_identifier: String,
    pub quick_look_uti: String,
    pub dmg: String,
    pub sha256: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReleaseIntegrity {
    pub manifest: ReleaseManifest,
    pub manifest_bytes: Vec<u8>,
    pub sha_record_bytes: Vec<u8>,
    pub sha256: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpdateRelease {
    pub version: Version,
    pub name: String,
    pub notes: String,
    pub notes_truncated: bool,
    pub page_url: String,
    pub published_at: String,
    pub assets: ReleaseAssets,
    pub integrity: ReleaseIntegrity,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LatestRelease {
    NoPublishedRelease,
    Published(Box<UpdateRelease>),
}

pub trait UpdateReleaseSource: Send + Sync {
    fn latest_release(
        &self,
        identity: &CurrentAppIdentity,
        current_macos: MacOsVersion,
        cancel: Arc<AtomicBool>,
    ) -> Result<LatestRelease, UpdateError>;

    fn refresh_integrity(
        &self,
        release: &UpdateRelease,
        identity: &CurrentAppIdentity,
        cancel: Arc<AtomicBool>,
    ) -> Result<ReleaseIntegrity, UpdateError>;
}

pub struct GitHubLatestReleaseSource {
    transport: Arc<dyn UpdateTransport>,
}

impl GitHubLatestReleaseSource {
    pub fn new(transport: Arc<dyn UpdateTransport>) -> Self {
        Self { transport }
    }

    fn request(
        &self,
        url: String,
        user_agent: String,
        max_bytes: usize,
        cancel: Arc<AtomicBool>,
    ) -> UpdateHttpRequest {
        UpdateHttpRequest {
            url,
            headers: BTreeMap::from([
                (
                    String::from("Accept"),
                    String::from("application/vnd.github+json"),
                ),
                (
                    String::from("X-GitHub-Api-Version"),
                    String::from(GITHUB_API_VERSION),
                ),
                (String::from("User-Agent"), user_agent),
            ]),
            timeout: HTTP_TIMEOUT,
            max_body_bytes: max_bytes,
            cancel,
        }
    }

    fn fetch_integrity(
        &self,
        release_version: &Version,
        assets: &ReleaseAssets,
        user_agent: String,
        cancel: Arc<AtomicBool>,
    ) -> Result<ReleaseIntegrity, UpdateError> {
        require_not_cancelled(&cancel)?;
        let manifest_response = self.transport.execute(self.request(
            assets.manifest.url.clone(),
            user_agent.clone(),
            MAX_MANIFEST_BYTES,
            Arc::clone(&cancel),
        ))?;
        require_success_response(&manifest_response, "release manifest")?;
        require_https_final_url(&manifest_response.final_url)?;
        let manifest = validate_manifest(
            &manifest_response.body,
            release_version,
            assets.dmg.name.as_str(),
        )?;

        require_not_cancelled(&cancel)?;
        let sha_response = self.transport.execute(self.request(
            assets.sha256.url.clone(),
            user_agent,
            MAX_SHA_RECORD_BYTES,
            cancel,
        ))?;
        require_success_response(&sha_response, "release checksum")?;
        require_https_final_url(&sha_response.final_url)?;
        let sha256 = validate_sha_record(&sha_response.body, &assets.dmg.name)?;
        if manifest.sha256 != sha256 {
            return Err(UpdateError::new(
                UpdateErrorKind::InvalidChecksum,
                "release manifest and checksum asset disagree",
            ));
        }
        Ok(ReleaseIntegrity {
            manifest,
            manifest_bytes: manifest_response.body,
            sha_record_bytes: sha_response.body,
            sha256,
        })
    }
}

impl UpdateReleaseSource for GitHubLatestReleaseSource {
    fn latest_release(
        &self,
        identity: &CurrentAppIdentity,
        _current_macos: MacOsVersion,
        cancel: Arc<AtomicBool>,
    ) -> Result<LatestRelease, UpdateError> {
        require_not_cancelled(&cancel)?;
        let user_agent = format!("Umark/{}", identity.version);
        let response = self.transport.execute(self.request(
            String::from(GITHUB_LATEST_RELEASE_ENDPOINT),
            user_agent.clone(),
            MAX_RELEASE_JSON_BYTES,
            Arc::clone(&cancel),
        ))?;
        if response.body.len() > MAX_RELEASE_JSON_BYTES {
            return Err(UpdateError::new(
                UpdateErrorKind::InvalidRelease,
                "GitHub latest release JSON exceeds its byte limit",
            ));
        }
        require_https_final_url(&response.final_url)?;
        if response.status == 404 {
            return Ok(LatestRelease::NoPublishedRelease);
        }
        require_success_response(&response, "GitHub latest release")?;
        let wire: GitHubReleaseWire = serde_json::from_slice(&response.body).map_err(|error| {
            UpdateError::new(
                UpdateErrorKind::InvalidRelease,
                format!("GitHub latest release JSON is invalid: {error}"),
            )
        })?;
        let version = parse_release_tag(&wire.tag_name)?;
        if wire.draft || wire.prerelease {
            return Err(UpdateError::new(
                UpdateErrorKind::InvalidRelease,
                "draft and prerelease GitHub releases are not accepted",
            ));
        }
        validate_release_page_url(&wire.html_url, &version)?;
        let assets = select_release_assets(&version, wire.assets)?;
        let integrity = self.fetch_integrity(&version, &assets, user_agent, cancel)?;
        let (notes, notes_truncated) = truncate_release_notes(&wire.body);
        Ok(LatestRelease::Published(Box::new(UpdateRelease {
            version,
            name: bounded_release_name(wire.name)?,
            notes,
            notes_truncated,
            page_url: wire.html_url,
            published_at: wire.published_at,
            assets,
            integrity,
        })))
    }

    fn refresh_integrity(
        &self,
        release: &UpdateRelease,
        identity: &CurrentAppIdentity,
        cancel: Arc<AtomicBool>,
    ) -> Result<ReleaseIntegrity, UpdateError> {
        self.fetch_integrity(
            &release.version,
            &release.assets,
            format!("Umark/{}", identity.version),
            cancel,
        )
    }
}

#[derive(Deserialize)]
struct GitHubReleaseWire {
    tag_name: String,
    name: String,
    body: String,
    html_url: String,
    draft: bool,
    prerelease: bool,
    published_at: String,
    assets: Vec<GitHubAssetWire>,
}

#[derive(Deserialize)]
struct GitHubAssetWire {
    name: String,
    browser_download_url: String,
    state: String,
    size: u64,
}

#[derive(Deserialize)]
struct ManifestWire {
    product: String,
    version: String,
    commit: String,
    architecture: String,
    #[serde(rename = "minimumMacOS")]
    minimum_mac_os: String,
    signing: String,
    notarized: bool,
    #[serde(rename = "bundleIdentifier")]
    bundle_identifier: String,
    #[serde(rename = "quickLookExtensionIdentifier")]
    quick_look_extension_identifier: String,
    #[serde(rename = "quickLookUTI")]
    quick_look_uti: String,
    dmg: String,
    sha256: String,
}

pub fn parse_release_tag(tag: &str) -> Result<Version, UpdateError> {
    if tag.is_empty() || tag.len() > MAX_TAG_BYTES || tag.trim() != tag || !tag.starts_with('v') {
        return Err(UpdateError::new(
            UpdateErrorKind::InvalidRelease,
            "GitHub release tag must be v<major>.<minor>.<patch>",
        ));
    }
    let value = &tag[1..];
    let version = Version::parse(value).map_err(|_| {
        UpdateError::new(
            UpdateErrorKind::InvalidRelease,
            "GitHub release tag is not a strict semantic version",
        )
    })?;
    if !version.pre.is_empty()
        || !version.build.is_empty()
        || value.split('.').count() != 3
        || tag != format!("v{version}")
    {
        return Err(UpdateError::new(
            UpdateErrorKind::InvalidRelease,
            "prerelease, build metadata, partial, and non-canonical tags are rejected",
        ));
    }
    Ok(version)
}

pub fn expected_asset_names(version: &Version) -> [String; 3] {
    let base = format!("Umark-v{version}-arm64-unnotarized");
    [
        format!("{base}.dmg"),
        format!("{base}.dmg.sha256"),
        format!("{base}.json"),
    ]
}

fn select_release_assets(
    version: &Version,
    assets: Vec<GitHubAssetWire>,
) -> Result<ReleaseAssets, UpdateError> {
    let expected = expected_asset_names(version);
    if assets.len() != expected.len() {
        return Err(UpdateError::new(
            UpdateErrorKind::InvalidRelease,
            "the GitHub release must contain exactly the DMG, checksum, and manifest assets",
        ));
    }
    let mut selected = HashMap::new();
    for asset in assets {
        if asset.state != "uploaded" || !expected.contains(&asset.name) {
            return Err(UpdateError::new(
                UpdateErrorKind::InvalidRelease,
                "the GitHub release contains an unexpected or incomplete asset",
            ));
        }
        validate_asset_url(version, &asset.name, &asset.browser_download_url)?;
        if selected.insert(asset.name.clone(), asset).is_some() {
            return Err(UpdateError::new(
                UpdateErrorKind::InvalidRelease,
                "the GitHub release contains duplicate asset names",
            ));
        }
    }
    let mut take = |name: &str| {
        selected
            .remove(name)
            .map(|asset| UpdateAsset {
                name: asset.name,
                url: asset.browser_download_url,
                size: asset.size,
            })
            .ok_or_else(|| {
                UpdateError::new(
                    UpdateErrorKind::InvalidRelease,
                    format!("required release asset is missing: {name}"),
                )
            })
    };
    let selected = ReleaseAssets {
        dmg: take(&expected[0])?,
        sha256: take(&expected[1])?,
        manifest: take(&expected[2])?,
    };
    if selected.dmg.size > MAX_DMG_BYTES {
        return Err(UpdateError::new(
            UpdateErrorKind::DownloadTooLarge,
            "the published DMG exceeds the 500 MiB limit",
        ));
    }
    if selected.manifest.size > MAX_MANIFEST_BYTES as u64
        || selected.sha256.size > MAX_SHA_RECORD_BYTES as u64
    {
        return Err(UpdateError::new(
            UpdateErrorKind::InvalidRelease,
            "the published update metadata exceeds its byte limit",
        ));
    }
    Ok(selected)
}

fn parse_https_url(value: &str) -> Result<Url, UpdateError> {
    let url = Url::parse(value)
        .map_err(|_| UpdateError::security("release URL is not a valid absolute URL"))?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(UpdateError::security(
            "release URLs must use plain HTTPS without credentials, ports, query, or fragment",
        ));
    }
    Ok(url)
}

fn validate_release_page_url(value: &str, version: &Version) -> Result<(), UpdateError> {
    let url = parse_https_url(value)?;
    let expected_path = format!("/isCheneycc/umark/releases/tag/v{version}");
    if url.host_str() != Some("github.com") || url.path() != expected_path {
        return Err(UpdateError::security(
            "release page does not belong to isCheneycc/umark",
        ));
    }
    Ok(())
}

fn validate_asset_url(version: &Version, name: &str, value: &str) -> Result<(), UpdateError> {
    let url = parse_https_url(value)?;
    let expected_path = format!("/isCheneycc/umark/releases/download/v{version}/{name}");
    if url.host_str() != Some("github.com") || url.path() != expected_path {
        return Err(UpdateError::security(
            "release asset URL does not match the fixed repository, tag, and basename",
        ));
    }
    Ok(())
}

fn require_https_final_url(value: &str) -> Result<(), UpdateError> {
    let url = Url::parse(value).map_err(|_| {
        UpdateError::new(UpdateErrorKind::Network, "network response URL is invalid")
    })?;
    if url.scheme() != "https" {
        return Err(UpdateError::new(
            UpdateErrorKind::Network,
            "an HTTPS request redirected to a non-HTTPS response",
        ));
    }
    Ok(())
}

fn require_not_cancelled(cancel: &AtomicBool) -> Result<(), UpdateError> {
    if cancel.load(Ordering::Acquire) {
        Err(UpdateError::new(
            UpdateErrorKind::Cancelled,
            "update network request was cancelled",
        ))
    } else {
        Ok(())
    }
}

fn require_success_response(
    response: &UpdateHttpResponse,
    operation: &'static str,
) -> Result<(), UpdateError> {
    if (200..=299).contains(&response.status) {
        return Ok(());
    }
    if matches!(response.status, 403 | 429) {
        let retry_after = response
            .headers
            .get("retry-after")
            .or_else(|| response.headers.get("x-ratelimit-reset"))
            .cloned();
        return Err(UpdateError {
            kind: UpdateErrorKind::RateLimited,
            message: format!("{operation} is rate limited; try again later"),
            retry_after,
        });
    }
    Err(UpdateError::new(
        UpdateErrorKind::Http,
        format!("{operation} returned HTTP {}", response.status),
    ))
}

pub fn validate_manifest(
    bytes: &[u8],
    expected_version: &Version,
    expected_dmg: &str,
) -> Result<ReleaseManifest, UpdateError> {
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(UpdateError::new(
            UpdateErrorKind::InvalidManifest,
            "release manifest exceeds its byte limit",
        ));
    }
    let wire: ManifestWire = serde_json::from_slice(bytes).map_err(|error| {
        UpdateError::new(
            UpdateErrorKind::InvalidManifest,
            format!("release manifest JSON is invalid: {error}"),
        )
    })?;
    let version = Version::parse(&wire.version).map_err(|_| {
        UpdateError::new(
            UpdateErrorKind::InvalidManifest,
            "release manifest version is invalid",
        )
    })?;
    let minimum_macos = MacOsVersion::parse(&wire.minimum_mac_os).map_err(|_| {
        UpdateError::new(
            UpdateErrorKind::InvalidManifest,
            "release manifest minimumMacOS is invalid",
        )
    })?;
    let exact = wire.product == "Umark"
        && version == *expected_version
        && version.pre.is_empty()
        && version.build.is_empty()
        && wire.architecture == "arm64"
        && wire.signing == "ad-hoc"
        && !wire.notarized
        && wire.bundle_identifier == "io.github.ischeneycc.umark"
        && wire.quick_look_extension_identifier == "io.github.ischeneycc.umark.quicklook"
        && wire.quick_look_uti == "net.daringfireball.markdown"
        && wire.dmg == expected_dmg
        && is_lower_hex(&wire.sha256, 64)
        && is_lower_hex(&wire.commit, 40);
    if !exact
        || Path::new(&wire.dmg).is_absolute()
        || Path::new(&wire.dmg).components().count() != 1
    {
        return Err(UpdateError::new(
            UpdateErrorKind::InvalidManifest,
            "release manifest identity does not match the Umark update contract",
        ));
    }
    Ok(ReleaseManifest {
        product: wire.product,
        version,
        commit: wire.commit,
        architecture: wire.architecture,
        minimum_macos,
        minimum_macos_text: wire.minimum_mac_os,
        signing: wire.signing,
        notarized: wire.notarized,
        bundle_identifier: wire.bundle_identifier,
        quick_look_extension_identifier: wire.quick_look_extension_identifier,
        quick_look_uti: wire.quick_look_uti,
        dmg: wire.dmg,
        sha256: wire.sha256,
    })
}

pub fn validate_sha_record(bytes: &[u8], expected_dmg: &str) -> Result<String, UpdateError> {
    if bytes.len() > MAX_SHA_RECORD_BYTES {
        return Err(UpdateError::new(
            UpdateErrorKind::InvalidChecksum,
            "checksum record exceeds its byte limit",
        ));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| {
        UpdateError::new(
            UpdateErrorKind::InvalidChecksum,
            "checksum record is not UTF-8",
        )
    })?;
    let Some((hash, basename)) = text
        .strip_suffix('\n')
        .and_then(|line| line.split_once("  "))
    else {
        return Err(UpdateError::new(
            UpdateErrorKind::InvalidChecksum,
            "checksum record must contain one hash, two spaces, one basename, and a newline",
        ));
    };
    if !is_lower_hex(hash, 64)
        || basename != expected_dmg
        || basename.contains('\n')
        || Path::new(basename).is_absolute()
        || Path::new(basename).components().count() != 1
    {
        return Err(UpdateError::new(
            UpdateErrorKind::InvalidChecksum,
            "checksum record does not match the exact DMG basename",
        ));
    }
    Ok(hash.to_owned())
}

fn is_lower_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn truncate_release_notes(value: &str) -> (String, bool) {
    if value.len() <= MAX_RELEASE_NOTES_BYTES {
        return (value.to_owned(), false);
    }
    let mut end = MAX_RELEASE_NOTES_BYTES;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    let mut notes = value[..end].to_owned();
    notes.push_str("\n\n… Release notes were truncated. Use View Release for the complete text.");
    (notes, true)
}

fn bounded_release_name(value: String) -> Result<String, UpdateError> {
    if value.len() > 1024 {
        return Err(UpdateError::new(
            UpdateErrorKind::InvalidRelease,
            "release name exceeds its byte limit",
        ));
    }
    Ok(value)
}

#[derive(Clone)]
pub struct UpdateDownloadJob {
    pub generation: u64,
    pub release: UpdateRelease,
    pub current_identity: CurrentAppIdentity,
    pub source: Arc<dyn UpdateReleaseSource>,
    pub transport: Arc<dyn UpdateDownloadTransport>,
    pub cache_root: PathBuf,
    pub cancel: Arc<AtomicBool>,
    pub progress: Arc<dyn Fn(DownloadProgress) + Send + Sync>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpdateDownloadCompletion {
    pub generation: u64,
    pub release: UpdateRelease,
    pub result: Result<PathBuf, UpdateError>,
}

impl UpdateDownloadJob {
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    pub fn run(self) -> UpdateDownloadCompletion {
        let result = self.run_inner();
        UpdateDownloadCompletion {
            generation: self.generation,
            release: self.release,
            result,
        }
    }

    fn run_inner(&self) -> Result<PathBuf, UpdateError> {
        if self.cancel.load(Ordering::Acquire) {
            return Err(UpdateError::new(
                UpdateErrorKind::Cancelled,
                "update download was cancelled",
            ));
        }
        let integrity = self.source.refresh_integrity(
            &self.release,
            &self.current_identity,
            Arc::clone(&self.cancel),
        )?;
        if integrity.sha256 != self.release.integrity.sha256
            || integrity.manifest != self.release.integrity.manifest
        {
            return Err(UpdateError::new(
                UpdateErrorKind::InvalidChecksum,
                "release integrity changed after the update check",
            ));
        }
        let version_dir = prepare_version_cache_directory(&self.cache_root, &self.release.version)?;
        let manifest_path = version_dir.join("release.json");
        let sha_path = version_dir.join("release.sha256");
        ensure_identity_file(
            &manifest_path,
            &integrity.manifest_bytes,
            MAX_MANIFEST_BYTES,
        )?;
        ensure_identity_file(&sha_path, &integrity.sha_record_bytes, MAX_SHA_RECORD_BYTES)?;

        let final_path = version_dir.join(&self.release.assets.dmg.name);
        if final_path.exists() {
            validate_existing_regular_file(&final_path)?;
            let actual = sha256_file(&final_path, MAX_DMG_BYTES)?;
            if actual == integrity.sha256 {
                return Ok(final_path);
            }
            return Err(UpdateError::new(
                UpdateErrorKind::Cache,
                "an unverified file already occupies the update DMG cache path",
            ));
        }

        let partial_path = version_dir.join(format!("{}.partial", self.release.assets.dmg.name));
        let partial = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&partial_path)
            .map_err(|source| UpdateError::cache("reserve partial file", &partial_path, source))?;
        let partial_identity = ExactFileIdentity::from_file(&partial, &partial_path)?;
        let response = self.transport.download(
            UpdateDownloadRequest {
                url: self.release.assets.dmg.url.clone(),
                timeout: DOWNLOAD_TIMEOUT,
                max_bytes: MAX_DMG_BYTES,
            },
            partial,
            Arc::clone(&self.cancel),
            Arc::clone(&self.progress),
        );
        let response = match response {
            Ok(response) => response,
            Err(error) => {
                return cleanup_partial_failure(&partial_path, partial_identity, error);
            }
        };
        if self.cancel.load(Ordering::Acquire) {
            return cleanup_partial_failure(
                &partial_path,
                partial_identity,
                UpdateError::new(UpdateErrorKind::Cancelled, "update download was cancelled"),
            );
        }
        if !(200..=299).contains(&response.status) {
            return cleanup_partial_failure(
                &partial_path,
                partial_identity,
                UpdateError::new(
                    UpdateErrorKind::Http,
                    format!("DMG download returned HTTP {}", response.status),
                ),
            );
        }
        require_https_final_url(&response.final_url)
            .or_else(|error| cleanup_partial_failure(&partial_path, partial_identity, error))?;
        if response
            .content_length
            .is_some_and(|length| length > MAX_DMG_BYTES)
            || response.written_bytes > MAX_DMG_BYTES
        {
            return cleanup_partial_failure(
                &partial_path,
                partial_identity,
                UpdateError::new(
                    UpdateErrorKind::DownloadTooLarge,
                    "DMG download exceeds the 500 MiB limit",
                ),
            );
        }
        validate_exact_file_identity(&partial_path, partial_identity)
            .or_else(|error| cleanup_partial_failure(&partial_path, partial_identity, error))?;
        let actual = sha256_file(&partial_path, MAX_DMG_BYTES)
            .or_else(|error| cleanup_partial_failure(&partial_path, partial_identity, error))?;
        if actual != integrity.sha256 {
            return cleanup_partial_failure(
                &partial_path,
                partial_identity,
                UpdateError::new(
                    UpdateErrorKind::InvalidChecksum,
                    "downloaded DMG does not match the manifest and checksum asset",
                ),
            );
        }
        File::open(&partial_path)
            .and_then(|file| file.sync_all())
            .map_err(|source| UpdateError::cache("sync partial DMG", &partial_path, source))
            .or_else(|error| cleanup_partial_failure(&partial_path, partial_identity, error))?;
        if let Err(source) = fs::hard_link(&partial_path, &final_path) {
            return cleanup_partial_failure(
                &partial_path,
                partial_identity,
                UpdateError::cache(
                    "publish verified DMG without overwrite",
                    &final_path,
                    source,
                ),
            );
        }
        if let Err(error) = validate_exact_file_identity(&final_path, partial_identity) {
            let _ignored = remove_exact_file(&partial_path, partial_identity);
            return Err(error);
        }
        if let Err(error) = remove_exact_file(&partial_path, partial_identity) {
            let _ignored = remove_exact_file(&final_path, partial_identity);
            return Err(error);
        }
        File::open(&version_dir)
            .and_then(|directory| directory.sync_all())
            .map_err(|source| UpdateError::cache("sync version directory", &version_dir, source))?;
        Ok(final_path)
    }
}

fn cleanup_partial_failure<T>(
    partial_path: &Path,
    identity: ExactFileIdentity,
    error: UpdateError,
) -> Result<T, UpdateError> {
    remove_exact_file(partial_path, identity)?;
    Err(error)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ExactFileIdentity {
    device: u64,
    inode: u64,
}

impl ExactFileIdentity {
    fn from_file(file: &File, path: &Path) -> Result<Self, UpdateError> {
        let metadata = file
            .metadata()
            .map_err(|source| UpdateError::cache("inspect reserved file", path, source))?;
        if !metadata.file_type().is_file() {
            return Err(UpdateError::new(
                UpdateErrorKind::Cache,
                "reserved update cache entry is not a regular file",
            ));
        }
        Ok(Self {
            device: metadata.dev(),
            inode: metadata.ino(),
        })
    }
}

fn validate_exact_file_identity(
    path: &Path,
    identity: ExactFileIdentity,
) -> Result<(), UpdateError> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|source| UpdateError::cache("inspect exact file", path, source))?;
    let observed = ExactFileIdentity {
        device: metadata.dev(),
        inode: metadata.ino(),
    };
    if !metadata.file_type().is_file() || observed != identity {
        return Err(UpdateError::new(
            UpdateErrorKind::Cache,
            format!("update cache identity changed at {}", path.display()),
        ));
    }
    Ok(())
}

fn remove_exact_file(path: &Path, identity: ExactFileIdentity) -> Result<(), UpdateError> {
    match fs::symlink_metadata(path) {
        Ok(_) => {
            validate_exact_file_identity(path, identity)?;
            fs::remove_file(path)
                .map_err(|source| UpdateError::cache("remove exact file", path, source))
        }
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(UpdateError::cache("inspect exact file", path, source)),
    }
}

fn prepare_version_cache_directory(root: &Path, version: &Version) -> Result<PathBuf, UpdateError> {
    if !root.is_absolute() {
        return Err(UpdateError::new(
            UpdateErrorKind::Cache,
            "update cache root must be absolute",
        ));
    }
    ensure_directory_path_without_symlinks(root)?;
    let version_dir = root.join(version.to_string());
    ensure_directory_path_without_symlinks(&version_dir)?;
    Ok(version_dir)
}

fn ensure_directory_path_without_symlinks(path: &Path) -> Result<(), UpdateError> {
    let mut current = PathBuf::new();
    for component in path.components() {
        match component {
            Component::RootDir => current.push(Path::new("/")),
            Component::Normal(value) => current.push(value),
            _ => {
                return Err(UpdateError::new(
                    UpdateErrorKind::Cache,
                    "update cache path contains unsupported components",
                ));
            }
        }
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err(UpdateError::new(
                    UpdateErrorKind::Cache,
                    format!("update cache directory is unsafe: {}", current.display()),
                ));
            }
            Ok(_) => {}
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&current)
                    .map_err(|source| UpdateError::cache("create directory", &current, source))?;
                fs::set_permissions(&current, fs::Permissions::from_mode(0o700)).map_err(
                    |source| UpdateError::cache("set directory permissions", &current, source),
                )?;
            }
            Err(source) => {
                return Err(UpdateError::cache("inspect directory", &current, source));
            }
        }
    }
    Ok(())
}

fn ensure_identity_file(path: &Path, bytes: &[u8], max_bytes: usize) -> Result<(), UpdateError> {
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => {
            use std::io::Write as _;
            let identity = ExactFileIdentity::from_file(&file, path)?;
            if let Err(source) = file.write_all(bytes).and_then(|()| file.sync_all()) {
                let error = UpdateError::cache("write identity file", path, source);
                return cleanup_partial_failure(path, identity, error);
            }
            Ok(())
        }
        Err(source) if source.kind() == std::io::ErrorKind::AlreadyExists => {
            validate_existing_regular_file(path)?;
            let existing = read_bounded(path, max_bytes)?;
            if existing == bytes {
                Ok(())
            } else {
                Err(UpdateError::new(
                    UpdateErrorKind::Cache,
                    format!("unknown bytes already occupy {}", path.display()),
                ))
            }
        }
        Err(source) => Err(UpdateError::cache("reserve identity file", path, source)),
    }
}

fn validate_existing_regular_file(path: &Path) -> Result<(), UpdateError> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|source| UpdateError::cache("inspect file", path, source))?;
    if !metadata.file_type().is_file() || metadata.file_type().is_symlink() {
        return Err(UpdateError::new(
            UpdateErrorKind::Cache,
            format!(
                "update cache path is not a regular non-symlink file: {}",
                path.display()
            ),
        ));
    }
    Ok(())
}

fn read_bounded(path: &Path, max_bytes: usize) -> Result<Vec<u8>, UpdateError> {
    let mut file =
        File::open(path).map_err(|source| UpdateError::cache("open file", path, source))?;
    let mut bytes = Vec::new();
    file.by_ref()
        .take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|source| UpdateError::cache("read file", path, source))?;
    if bytes.len() > max_bytes {
        return Err(UpdateError::new(
            UpdateErrorKind::Cache,
            "update cache identity file exceeds its byte limit",
        ));
    }
    Ok(bytes)
}

fn sha256_file(path: &Path, max_bytes: u64) -> Result<String, UpdateError> {
    let mut file =
        File::open(path).map_err(|source| UpdateError::cache("open DMG", path, source))?;
    let metadata = file
        .metadata()
        .map_err(|source| UpdateError::cache("inspect DMG", path, source))?;
    if metadata.len() > max_bytes {
        return Err(UpdateError::new(
            UpdateErrorKind::DownloadTooLarge,
            "cached DMG exceeds the 500 MiB limit",
        ));
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|source| UpdateError::cache("rewind DMG", path, source))?;
    let mut digest = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    let mut total = 0_u64;
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|source| UpdateError::cache("hash DMG", path, source))?;
        if read == 0 {
            break;
        }
        total = total.checked_add(read as u64).ok_or_else(|| {
            UpdateError::new(
                UpdateErrorKind::DownloadTooLarge,
                "DMG byte count overflowed",
            )
        })?;
        if total > max_bytes {
            return Err(UpdateError::new(
                UpdateErrorKind::DownloadTooLarge,
                "DMG exceeds the 500 MiB limit while hashing",
            ));
        }
        digest.update(&buffer[..read]);
    }
    Ok(format!("{:x}", digest.finalize()))
}

pub fn verify_downloaded_candidate(
    path: &Path,
    release: &UpdateRelease,
) -> Result<(), UpdateError> {
    validate_existing_regular_file(path)?;
    let actual = sha256_file(path, MAX_DMG_BYTES)?;
    if actual == release.integrity.sha256 {
        Ok(())
    } else {
        Err(UpdateError::new(
            UpdateErrorKind::InvalidChecksum,
            "the cached DMG changed after it was verified",
        ))
    }
}

#[cfg(any(test, debug_assertions))]
#[derive(Clone)]
pub struct FixtureReleaseSource {
    latest: Result<LatestRelease, UpdateError>,
    integrity: Option<ReleaseIntegrity>,
}

#[cfg(any(test, debug_assertions))]
impl FixtureReleaseSource {
    pub fn new(latest: Result<LatestRelease, UpdateError>) -> Self {
        let integrity = latest.as_ref().ok().and_then(|latest| match latest {
            LatestRelease::NoPublishedRelease => None,
            LatestRelease::Published(release) => Some(release.integrity.clone()),
        });
        Self { latest, integrity }
    }
}

#[cfg(any(test, debug_assertions))]
impl UpdateReleaseSource for FixtureReleaseSource {
    fn latest_release(
        &self,
        _identity: &CurrentAppIdentity,
        _current_macos: MacOsVersion,
        _cancel: Arc<AtomicBool>,
    ) -> Result<LatestRelease, UpdateError> {
        self.latest.clone()
    }

    fn refresh_integrity(
        &self,
        _release: &UpdateRelease,
        _identity: &CurrentAppIdentity,
        _cancel: Arc<AtomicBool>,
    ) -> Result<ReleaseIntegrity, UpdateError> {
        self.integrity.clone().ok_or_else(|| {
            UpdateError::new(
                UpdateErrorKind::InvalidManifest,
                "fixture has no release integrity",
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::io::Write as _;
    use std::sync::Mutex;

    fn version(value: &str) -> Version {
        match Version::parse(value) {
            Ok(version) => version,
            Err(error) => panic!("invalid test version {value}: {error}"),
        }
    }

    fn sha(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }

    fn manifest_bytes(version: &str, dmg: &str, hash: &str, minimum: &str) -> Vec<u8> {
        format!(
            r#"{{"product":"Umark","version":"{version}","commit":"0123456789abcdef0123456789abcdef01234567","architecture":"arm64","minimumMacOS":"{minimum}","signing":"ad-hoc","notarized":false,"bundleIdentifier":"io.github.ischeneycc.umark","quickLookExtensionIdentifier":"io.github.ischeneycc.umark.quicklook","quickLookUTI":"net.daringfireball.markdown","dmg":"{dmg}","sha256":"{hash}"}}"#
        )
        .into_bytes()
    }

    fn release_for(bytes: &[u8]) -> UpdateRelease {
        let release_version = version("0.1.1");
        let names = expected_asset_names(&release_version);
        let hash = sha(bytes);
        let manifest_bytes = manifest_bytes("0.1.1", &names[0], &hash, "14.0");
        let sha_record_bytes = format!("{hash}  {}\n", names[0]).into_bytes();
        let asset = |name: String| UpdateAsset {
            url: format!("https://github.com/isCheneycc/umark/releases/download/v0.1.1/{name}"),
            name,
            size: bytes.len() as u64,
        };
        UpdateRelease {
            version: release_version.clone(),
            name: String::from("Umark 0.1.1"),
            notes: String::from("Fixture release"),
            notes_truncated: false,
            page_url: String::from("https://github.com/isCheneycc/umark/releases/tag/v0.1.1"),
            published_at: String::from("2026-08-26T00:00:00Z"),
            assets: ReleaseAssets {
                dmg: asset(names[0].clone()),
                sha256: asset(names[1].clone()),
                manifest: asset(names[2].clone()),
            },
            integrity: ReleaseIntegrity {
                manifest: match validate_manifest(&manifest_bytes, &release_version, &names[0]) {
                    Ok(manifest) => manifest,
                    Err(error) => panic!("fixture manifest invalid: {error}"),
                },
                manifest_bytes,
                sha_record_bytes,
                sha256: hash,
            },
        }
    }

    type FixtureRequestRecord = (String, BTreeMap<String, String>, usize);

    struct FixtureHttpTransport {
        responses: Mutex<VecDeque<Result<UpdateHttpResponse, UpdateError>>>,
        requests: Mutex<Vec<FixtureRequestRecord>>,
    }

    impl FixtureHttpTransport {
        fn new(responses: Vec<UpdateHttpResponse>) -> Arc<Self> {
            Arc::new(Self {
                responses: Mutex::new(responses.into_iter().map(Ok).collect()),
                requests: Mutex::new(Vec::new()),
            })
        }
    }

    impl UpdateTransport for FixtureHttpTransport {
        fn execute(&self, request: UpdateHttpRequest) -> Result<UpdateHttpResponse, UpdateError> {
            if request.cancel.load(Ordering::Acquire) {
                return Err(UpdateError::new(
                    UpdateErrorKind::Cancelled,
                    "fixture request cancelled",
                ));
            }
            match self.requests.lock() {
                Ok(mut requests) => {
                    requests.push((request.url, request.headers, request.max_body_bytes))
                }
                Err(error) => {
                    return Err(UpdateError::new(
                        UpdateErrorKind::Network,
                        format!("fixture request log poisoned: {error}"),
                    ));
                }
            }
            match self.responses.lock() {
                Ok(mut responses) => responses.pop_front().unwrap_or_else(|| {
                    Err(UpdateError::new(
                        UpdateErrorKind::Network,
                        "fixture response queue exhausted",
                    ))
                }),
                Err(error) => Err(UpdateError::new(
                    UpdateErrorKind::Network,
                    format!("fixture response queue poisoned: {error}"),
                )),
            }
        }
    }

    fn http_response(status: u16, final_url: &str, body: Vec<u8>) -> UpdateHttpResponse {
        UpdateHttpResponse {
            status,
            final_url: String::from(final_url),
            headers: BTreeMap::new(),
            body,
        }
    }

    fn release_json(version: &str) -> serde_json::Value {
        let parsed = Version::parse(version)
            .unwrap_or_else(|error| panic!("invalid fixture version: {error}"));
        let names = expected_asset_names(&parsed);
        let assets = names
            .into_iter()
            .map(|name| {
                serde_json::json!({
                    "name": name,
                    "browser_download_url": format!(
                        "https://github.com/isCheneycc/umark/releases/download/v{version}/{name}"
                    ),
                    "state": "uploaded",
                    "size": 1024
                })
            })
            .collect::<Vec<_>>();
        serde_json::json!({
            "tag_name": format!("v{version}"),
            "name": format!("Umark {version}"),
            "body": "Plain release notes <script>inert</script>",
            "html_url": format!("https://github.com/isCheneycc/umark/releases/tag/v{version}"),
            "draft": false,
            "prerelease": false,
            "published_at": "2026-08-26T00:00:00Z",
            "assets": assets
        })
    }

    fn valid_release_responses(release_json: serde_json::Value) -> Vec<UpdateHttpResponse> {
        let version = release_json["tag_name"]
            .as_str()
            .and_then(|tag| tag.strip_prefix('v'))
            .unwrap_or_else(|| panic!("fixture tag missing"));
        let parsed = Version::parse(version)
            .unwrap_or_else(|error| panic!("invalid fixture version: {error}"));
        let names = expected_asset_names(&parsed);
        let hash = "a".repeat(64);
        vec![
            http_response(
                200,
                GITHUB_LATEST_RELEASE_ENDPOINT,
                serde_json::to_vec(&release_json)
                    .unwrap_or_else(|error| panic!("fixture JSON failed: {error}")),
            ),
            http_response(
                200,
                &format!(
                    "https://github.com/isCheneycc/umark/releases/download/v{version}/{}",
                    names[2]
                ),
                manifest_bytes(version, &names[0], &hash, "14.0"),
            ),
            http_response(
                200,
                &format!(
                    "https://github.com/isCheneycc/umark/releases/download/v{version}/{}",
                    names[1]
                ),
                format!("{hash}  {}\n", names[0]).into_bytes(),
            ),
        ]
    }

    fn fixture_identity() -> CurrentAppIdentity {
        CurrentAppIdentity {
            version: Version::new(0, 1, 0),
            build: String::from("fixture"),
            development: true,
        }
    }

    #[test]
    fn github_404_is_no_published_release_and_request_is_private_and_fixed() {
        let transport = FixtureHttpTransport::new(vec![http_response(
            404,
            GITHUB_LATEST_RELEASE_ENDPOINT,
            Vec::new(),
        )]);
        let source = GitHubLatestReleaseSource::new(transport.clone());
        let latest = source.latest_release(
            &fixture_identity(),
            MacOsVersion {
                major: 14,
                minor: 0,
                patch: 0,
            },
            Arc::new(AtomicBool::new(false)),
        );
        assert_eq!(latest, Ok(LatestRelease::NoPublishedRelease));
        let requests = transport
            .requests
            .lock()
            .unwrap_or_else(|error| panic!("fixture requests poisoned: {error}"));
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].0, GITHUB_LATEST_RELEASE_ENDPOINT);
        assert_eq!(
            requests[0].1.get("Accept").map(String::as_str),
            Some("application/vnd.github+json")
        );
        assert_eq!(
            requests[0]
                .1
                .get("X-GitHub-Api-Version")
                .map(String::as_str),
            Some(GITHUB_API_VERSION)
        );
        assert_eq!(
            requests[0].1.get("User-Agent").map(String::as_str),
            Some("Umark/0.1.0")
        );
        let request_debug = format!("{:?}", requests[0]);
        for private in [
            "Workspace",
            "Recovery",
            "Clipboard",
            "/Users/",
            "document text",
        ] {
            assert!(!request_debug.contains(private));
        }
    }

    #[test]
    fn github_release_selects_exact_assets_and_validates_manifest_and_checksum() {
        let mut responses = valid_release_responses(release_json("0.1.1"));
        responses.extend(responses[1..].to_vec());
        let transport = FixtureHttpTransport::new(responses);
        let source = GitHubLatestReleaseSource::new(transport.clone());
        let latest = source.latest_release(
            &fixture_identity(),
            MacOsVersion {
                major: 14,
                minor: 0,
                patch: 0,
            },
            Arc::new(AtomicBool::new(false)),
        );
        let Ok(LatestRelease::Published(release)) = latest else {
            panic!("valid fixture release was rejected");
        };
        assert_eq!(release.version, Version::new(0, 1, 1));
        assert_eq!(
            release.assets.dmg.name,
            "Umark-v0.1.1-arm64-unnotarized.dmg"
        );
        assert_eq!(release.integrity.sha256, release.integrity.manifest.sha256);
        let refreshed = source.refresh_integrity(
            &release,
            &fixture_identity(),
            Arc::new(AtomicBool::new(false)),
        );
        assert_eq!(refreshed, Ok(release.integrity.clone()));
        let requests = transport
            .requests
            .lock()
            .unwrap_or_else(|error| panic!("fixture requests poisoned: {error}"));
        assert_eq!(requests.len(), 5);
        assert_eq!(requests[0].2, MAX_RELEASE_JSON_BYTES);
        assert_eq!(requests[1].2, MAX_MANIFEST_BYTES);
        assert_eq!(requests[2].2, MAX_SHA_RECORD_BYTES);
        assert!(requests.iter().all(|(_, headers, _)| {
            headers.get("User-Agent").map(String::as_str) == Some("Umark/0.1.0")
        }));
    }

    #[test]
    fn github_release_fail_closed_variants_are_rejected_before_download() {
        let mut fixtures = Vec::new();
        let mut draft = release_json("0.1.1");
        draft["draft"] = serde_json::Value::Bool(true);
        fixtures.push(draft);
        let mut prerelease = release_json("0.1.1");
        prerelease["prerelease"] = serde_json::Value::Bool(true);
        fixtures.push(prerelease);
        let mut wrong_page = release_json("0.1.1");
        wrong_page["html_url"] = serde_json::Value::String(String::from(
            "https://github.com/other/repository/releases/tag/v0.1.1",
        ));
        fixtures.push(wrong_page);
        let mut missing = release_json("0.1.1");
        let _removed = missing["assets"].as_array_mut().and_then(Vec::pop);
        fixtures.push(missing);
        let mut duplicate = release_json("0.1.1");
        if let Some(assets) = duplicate["assets"].as_array_mut() {
            assets[2] = assets[0].clone();
        }
        fixtures.push(duplicate);
        let mut wrong_state = release_json("0.1.1");
        wrong_state["assets"][0]["state"] = serde_json::Value::String(String::from("new"));
        fixtures.push(wrong_state);

        for fixture in fixtures {
            let transport = FixtureHttpTransport::new(vec![http_response(
                200,
                GITHUB_LATEST_RELEASE_ENDPOINT,
                serde_json::to_vec(&fixture)
                    .unwrap_or_else(|error| panic!("fixture JSON failed: {error}")),
            )]);
            let source = GitHubLatestReleaseSource::new(transport);
            assert!(
                source
                    .latest_release(
                        &fixture_identity(),
                        MacOsVersion {
                            major: 14,
                            minor: 0,
                            patch: 0
                        },
                        Arc::new(AtomicBool::new(false)),
                    )
                    .is_err()
            );
        }
    }

    #[test]
    fn github_rate_limit_and_cancel_are_typed_without_retry_loops() {
        let mut rate_limited = http_response(
            429,
            GITHUB_LATEST_RELEASE_ENDPOINT,
            b"not logged or parsed".to_vec(),
        );
        rate_limited
            .headers
            .insert(String::from("retry-after"), String::from("60"));
        let transport = FixtureHttpTransport::new(vec![rate_limited]);
        let source = GitHubLatestReleaseSource::new(transport.clone());
        let error = source
            .latest_release(
                &fixture_identity(),
                MacOsVersion {
                    major: 14,
                    minor: 0,
                    patch: 0,
                },
                Arc::new(AtomicBool::new(false)),
            )
            .err();
        assert_eq!(
            error.as_ref().map(|error| error.kind),
            Some(UpdateErrorKind::RateLimited)
        );
        assert_eq!(
            error.and_then(|error| error.retry_after),
            Some(String::from("60"))
        );
        let requests = transport
            .requests
            .lock()
            .unwrap_or_else(|error| panic!("fixture requests poisoned: {error}"));
        assert_eq!(requests.len(), 1);

        let cancelled_transport = FixtureHttpTransport::new(Vec::new());
        let cancelled_source = GitHubLatestReleaseSource::new(cancelled_transport.clone());
        let cancelled = Arc::new(AtomicBool::new(true));
        let result = cancelled_source.latest_release(
            &fixture_identity(),
            MacOsVersion {
                major: 14,
                minor: 0,
                patch: 0,
            },
            cancelled,
        );
        assert_eq!(
            result.err().map(|error| error.kind),
            Some(UpdateErrorKind::Cancelled)
        );
        assert!(
            cancelled_transport
                .requests
                .lock()
                .unwrap_or_else(|error| panic!("fixture requests poisoned: {error}"))
                .is_empty()
        );
    }

    #[test]
    fn strict_semver_comparison_and_tag_policy() {
        assert_eq!(parse_release_tag("v0.1.0"), Ok(version("0.1.0")));
        assert!(version("0.1.1") > version("0.1.0"));
        assert!(version("0.10.0") > version("0.9.0"));
        assert!(version("1.0.0") > version("0.99.99"));
        for rejected in [
            "0.1.0",
            "v0.1",
            "v0.1.0-alpha.1",
            "v0.1.0+build",
            " v0.1.0",
            "v01.1.0",
        ] {
            assert!(parse_release_tag(rejected).is_err(), "accepted {rejected}");
        }
    }

    #[test]
    fn manifest_validates_every_release_identity_and_rejects_paths() {
        let release_version = version("0.1.1");
        let dmg = expected_asset_names(&release_version)[0].clone();
        let hash = "a".repeat(64);
        let valid = manifest_bytes("0.1.1", &dmg, &hash, "14.0");
        let manifest = validate_manifest(&valid, &release_version, &dmg);
        assert!(manifest.is_ok());
        for invalid in [
            manifest_bytes("0.1.2", &dmg, &hash, "14.0"),
            manifest_bytes("0.1.1", "/tmp/Umark.dmg", &hash, "14.0"),
            manifest_bytes("0.1.1", &dmg, &"A".repeat(64), "14.0"),
            manifest_bytes("0.1.1", &dmg, &hash, "bad"),
        ] {
            assert!(validate_manifest(&invalid, &release_version, &dmg).is_err());
        }
        let wrong_product = String::from_utf8(valid)
            .map(|value| value.replace("\"Umark\"", "\"Other\""))
            .unwrap_or_default();
        assert!(validate_manifest(wrong_product.as_bytes(), &release_version, &dmg).is_err());
        for (from, to) in [
            ("\"architecture\":\"arm64\"", "\"architecture\":\"x86_64\""),
            ("\"signing\":\"ad-hoc\"", "\"signing\":\"Developer ID\""),
            ("\"notarized\":false", "\"notarized\":true"),
            (
                "\"bundleIdentifier\":\"io.github.ischeneycc.umark\"",
                "\"bundleIdentifier\":\"example.other\"",
            ),
            (
                "\"quickLookExtensionIdentifier\":\"io.github.ischeneycc.umark.quicklook\"",
                "\"quickLookExtensionIdentifier\":\"example.other.quicklook\"",
            ),
            (
                "\"quickLookUTI\":\"net.daringfireball.markdown\"",
                "\"quickLookUTI\":\"public.text\"",
            ),
            ("0123456789abcdef0123456789abcdef01234567", "not-a-commit"),
        ] {
            let changed = String::from_utf8(manifest_bytes("0.1.1", &dmg, &hash, "14.0"))
                .map(|value| value.replace(from, to))
                .unwrap_or_default();
            assert!(validate_manifest(changed.as_bytes(), &release_version, &dmg).is_err());
        }
    }

    #[test]
    fn checksum_record_is_one_exact_lowercase_entry() {
        let dmg = "Umark-v0.1.1-arm64-unnotarized.dmg";
        let hash = "a".repeat(64);
        assert_eq!(
            validate_sha_record(format!("{hash}  {dmg}\n").as_bytes(), dmg),
            Ok(hash.clone())
        );
        for invalid in [
            format!("{}  {dmg}\n", "A".repeat(64)),
            format!("{hash} {dmg}\n"),
            format!("{hash}  /tmp/{dmg}\n"),
            format!("{hash}  other.dmg\n"),
            format!("{hash}  {dmg}\nextra\n"),
            format!("{hash}  {dmg}"),
        ] {
            assert!(validate_sha_record(invalid.as_bytes(), dmg).is_err());
        }
    }

    #[derive(Clone, Copy)]
    enum FixtureDownloadMode {
        Normal,
        ContentLengthOverflow,
        StreamedOverflow,
        HttpFailure,
        RedirectDowngrade,
        Timeout,
        CancelAfterWrite,
    }

    struct FixtureDownloadTransport {
        bytes: Vec<u8>,
        mode: FixtureDownloadMode,
        calls: Mutex<usize>,
    }

    impl FixtureDownloadTransport {
        fn new(bytes: Vec<u8>, mode: FixtureDownloadMode) -> Self {
            Self {
                bytes,
                mode,
                calls: Mutex::new(0),
            }
        }
    }

    impl UpdateDownloadTransport for FixtureDownloadTransport {
        fn download(
            &self,
            request: UpdateDownloadRequest,
            mut target: File,
            cancel: Arc<AtomicBool>,
            progress: Arc<dyn Fn(DownloadProgress) + Send + Sync>,
        ) -> Result<UpdateDownloadResponse, UpdateError> {
            if cancel.load(Ordering::Acquire) {
                return Err(UpdateError::new(UpdateErrorKind::Cancelled, "cancelled"));
            }
            if let Ok(mut calls) = self.calls.lock() {
                *calls += 1;
            }
            if matches!(self.mode, FixtureDownloadMode::Timeout) {
                return Err(UpdateError::new(
                    UpdateErrorKind::Timeout,
                    "fixture timeout",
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
            if matches!(self.mode, FixtureDownloadMode::CancelAfterWrite) {
                cancel.store(true, Ordering::Release);
            }
            Ok(UpdateDownloadResponse {
                status: if matches!(self.mode, FixtureDownloadMode::HttpFailure) {
                    503
                } else {
                    200
                },
                final_url: if matches!(self.mode, FixtureDownloadMode::RedirectDowngrade) {
                    String::from("http://objects.example.invalid/Umark.dmg")
                } else {
                    request.url
                },
                content_length: matches!(self.mode, FixtureDownloadMode::ContentLengthOverflow)
                    .then_some(request.max_bytes.saturating_add(1))
                    .or(Some(self.bytes.len() as u64)),
                written_bytes: if matches!(self.mode, FixtureDownloadMode::StreamedOverflow) {
                    request.max_bytes.saturating_add(1)
                } else {
                    self.bytes.len() as u64
                },
            })
        }
    }

    fn temporary_root(label: &str) -> PathBuf {
        let base = match fs::canonicalize(std::env::temp_dir()) {
            Ok(base) => base,
            Err(error) => panic!("temporary directory unavailable: {error}"),
        };
        base.join(format!(
            "umark-update-{label}-{}-{}",
            std::process::id(),
            std::thread::current().name().unwrap_or("test")
        ))
    }

    #[test]
    fn verified_download_publishes_atomically_reuses_cache_and_keeps_no_partial() {
        let bytes = b"fixture dmg bytes".to_vec();
        let release = release_for(&bytes);
        let root = temporary_root("success");
        let _ = fs::remove_dir_all(&root);
        let source: Arc<dyn UpdateReleaseSource> = Arc::new(FixtureReleaseSource::new(Ok(
            LatestRelease::Published(Box::new(release.clone())),
        )));
        let concrete = Arc::new(FixtureDownloadTransport::new(
            bytes,
            FixtureDownloadMode::Normal,
        ));
        let transport: Arc<dyn UpdateDownloadTransport> = concrete.clone();
        let job = UpdateDownloadJob {
            generation: 1,
            release: release.clone(),
            current_identity: fixture_identity(),
            source,
            transport,
            cache_root: root.clone(),
            cancel: Arc::new(AtomicBool::new(false)),
            progress: Arc::new(|_| {}),
        };
        let first = job.clone().run();
        assert!(first.result.is_ok(), "{:?}", first.result);
        if let Ok(path) = &first.result {
            assert_eq!(verify_downloaded_candidate(path, &release), Ok(()));
        }
        let second = job.run();
        assert_eq!(second.result, first.result);
        let calls = match concrete.calls.lock() {
            Ok(calls) => *calls,
            Err(error) => panic!("fixture call counter was poisoned: {error}"),
        };
        assert_eq!(calls, 1);
        let version_dir = root.join("0.1.1");
        assert!(
            !version_dir
                .join(format!("{}.partial", release.assets.dmg.name))
                .exists()
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn all_download_failures_clean_only_the_exact_partial() {
        for (label, bytes, mode, cancelled, expected) in [
            (
                "cancel",
                b"fixture dmg bytes".to_vec(),
                FixtureDownloadMode::Normal,
                true,
                UpdateErrorKind::Cancelled,
            ),
            (
                "cancel-after-write",
                b"fixture dmg bytes".to_vec(),
                FixtureDownloadMode::CancelAfterWrite,
                false,
                UpdateErrorKind::Cancelled,
            ),
            (
                "content-length-overflow",
                b"fixture dmg bytes".to_vec(),
                FixtureDownloadMode::ContentLengthOverflow,
                false,
                UpdateErrorKind::DownloadTooLarge,
            ),
            (
                "streamed-overflow",
                b"fixture dmg bytes".to_vec(),
                FixtureDownloadMode::StreamedOverflow,
                false,
                UpdateErrorKind::DownloadTooLarge,
            ),
            (
                "http-failure",
                b"fixture dmg bytes".to_vec(),
                FixtureDownloadMode::HttpFailure,
                false,
                UpdateErrorKind::Http,
            ),
            (
                "redirect-downgrade",
                b"fixture dmg bytes".to_vec(),
                FixtureDownloadMode::RedirectDowngrade,
                false,
                UpdateErrorKind::Network,
            ),
            (
                "timeout",
                b"fixture dmg bytes".to_vec(),
                FixtureDownloadMode::Timeout,
                false,
                UpdateErrorKind::Timeout,
            ),
            (
                "mismatch",
                b"wrong bytes".to_vec(),
                FixtureDownloadMode::Normal,
                false,
                UpdateErrorKind::InvalidChecksum,
            ),
        ] {
            let expected_bytes = b"fixture dmg bytes".to_vec();
            let release = release_for(&expected_bytes);
            let root = temporary_root(label);
            let _ = fs::remove_dir_all(&root);
            let source: Arc<dyn UpdateReleaseSource> = Arc::new(FixtureReleaseSource::new(Ok(
                LatestRelease::Published(Box::new(release.clone())),
            )));
            let job = UpdateDownloadJob {
                generation: 1,
                release: release.clone(),
                current_identity: fixture_identity(),
                source,
                transport: Arc::new(FixtureDownloadTransport::new(bytes, mode)),
                cache_root: root.clone(),
                cancel: Arc::new(AtomicBool::new(cancelled)),
                progress: Arc::new(|_| {}),
            };
            let result = job.run().result;
            assert_eq!(
                result.as_ref().err().map(|error| error.kind),
                Some(expected)
            );
            if root.exists() {
                let partial = root
                    .join("0.1.1")
                    .join(format!("{}.partial", release.assets.dmg.name));
                assert!(!partial.exists());
            }
            let _ = fs::remove_dir_all(root);
        }
    }

    #[test]
    fn cache_rejects_symlink_and_unknown_final_identity() {
        let bytes = b"fixture dmg bytes".to_vec();
        let release = release_for(&bytes);
        let root = temporary_root("symlink");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.parent().unwrap_or(Path::new("/tmp"))).ok();
        let target = temporary_root("symlink-target");
        let _ = fs::remove_dir_all(&target);
        fs::create_dir_all(&target).ok();
        std::os::unix::fs::symlink(&target, &root).ok();
        assert!(prepare_version_cache_directory(&root, &release.version).is_err());
        let _ = fs::remove_file(&root);
        let _ = fs::remove_dir_all(&target);
    }

    #[test]
    fn macos_version_orders_compatibility_without_string_comparison() {
        assert!(MacOsVersion::parse("14.10").ok() > MacOsVersion::parse("14.9").ok());
        assert!(MacOsVersion::parse("14").is_err());
        assert!(MacOsVersion::parse(" 14.0").is_err());
    }
}
