//! Public Foundation/AppKit boundaries used by the manual update checker.
//!
//! GitHub semantics, version comparison, asset selection, and integrity rules
//! deliberately remain in `umark-app`. This module only translates Rust
//! requests to public NSURLSession and NSWorkspace APIs.

use std::collections::BTreeMap;
use std::ffi::{CStr, OsStr};
use std::fs::File;
use std::io::{Read as _, Write as _};
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{
    NSBundle, NSData, NSError, NSHTTPURLResponse, NSMutableURLRequest, NSProcessInfo, NSString,
    NSURL, NSURLRequestCachePolicy, NSURLResponse, NSURLSession, NSURLSessionConfiguration,
};

const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Exact bundle identity returned by the platform boundary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BundleAppIdentity {
    pub bundle_identifier: String,
    pub version: String,
    pub build: String,
}

/// Exact macOS version returned by NSProcessInfo.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OperatingSystemVersion {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

/// A bounded Foundation data-task request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HttpRequest {
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub timeout: Duration,
    pub max_body_bytes: usize,
}

/// HTTP metadata and bytes returned by NSURLSession.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HttpResponse {
    pub status: u16,
    pub final_url: String,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

/// A bounded Foundation download-task request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DownloadRequest {
    pub url: String,
    pub timeout: Duration,
    pub max_bytes: u64,
}

/// Actual and expected byte counts observed from NSURLSessionTask.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DownloadProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
}

/// HTTP metadata and exact bytes copied from NSURLSession's temporary file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DownloadCompletion {
    pub status: u16,
    pub final_url: String,
    pub content_length: Option<u64>,
    pub written_bytes: u64,
}

/// Typed platform error that never contains response bodies or URL queries.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UpdatePlatformError {
    InvalidUrl,
    InvalidResponse,
    Network {
        domain: String,
        code: isize,
        description: String,
    },
    Timeout,
    Cancelled,
    BodyTooLarge,
    FileIo {
        operation: &'static str,
        kind: std::io::ErrorKind,
        message: String,
    },
    CallbackPanicked,
    BundleValueMissing(&'static str),
    BundleValueInvalid(&'static str),
    CacheDirectoryUnavailable,
    WorkspaceRejected,
}

impl std::fmt::Display for UpdatePlatformError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidUrl => formatter.write_str("the update URL is invalid"),
            Self::InvalidResponse => {
                formatter.write_str("NSURLSession returned an invalid HTTP response")
            }
            Self::Network {
                domain,
                code,
                description,
            } => write!(
                formatter,
                "NSURLSession failed ({domain} {code}): {description}"
            ),
            Self::Timeout => formatter.write_str("the update network request timed out"),
            Self::Cancelled => formatter.write_str("the update download was cancelled"),
            Self::BodyTooLarge => {
                formatter.write_str("the update response exceeded its byte limit")
            }
            Self::FileIo {
                operation,
                kind,
                message,
            } => write!(
                formatter,
                "update download could not {operation} ({kind:?}): {message}"
            ),
            Self::CallbackPanicked => {
                formatter.write_str("the NSURLSession completion callback panicked")
            }
            Self::BundleValueMissing(key) => write!(formatter, "main bundle is missing {key}"),
            Self::BundleValueInvalid(key) => write!(formatter, "main bundle {key} is not a string"),
            Self::CacheDirectoryUnavailable => {
                formatter.write_str("the macOS caches directory is unavailable")
            }
            Self::WorkspaceRejected => {
                formatter.write_str("NSWorkspace rejected the update operation")
            }
        }
    }
}

impl std::error::Error for UpdatePlatformError {}

/// Public NSURLSession data-task adapter.
#[derive(Clone, Copy, Debug, Default)]
pub struct MacHttpClient;

impl MacHttpClient {
    /// Executes one bounded request. Callers must run this on a background
    /// executor because the method waits for NSURLSession completion.
    pub fn execute(
        &self,
        request: HttpRequest,
        cancel: Arc<AtomicBool>,
    ) -> Result<HttpResponse, UpdatePlatformError> {
        let native_request = native_request(&request.url, &request.headers, request.timeout)?;
        let configuration = NSURLSessionConfiguration::ephemeralSessionConfiguration();
        configuration.setTimeoutIntervalForRequest(request.timeout.as_secs_f64());
        configuration.setTimeoutIntervalForResource(request.timeout.as_secs_f64());
        let session = NSURLSession::sessionWithConfiguration(&configuration);
        let (sender, receiver) = mpsc::sync_channel(1);
        let finished = Arc::new(AtomicBool::new(false));
        let callback_finished = Arc::clone(&finished);
        let max_body_bytes = request.max_body_bytes;
        let completion = RcBlock::new(
            move |data: *mut NSData, response: *mut NSURLResponse, error: *mut NSError| {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    // SAFETY: NSURLSession guarantees all non-null callback objects remain valid
                    // for the duration of this completion invocation. We copy all bytes/strings.
                    unsafe { data_task_result(data, response, error, max_body_bytes) }
                }))
                .unwrap_or(Err(UpdatePlatformError::CallbackPanicked));
                if callback_finished
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    let _ignored = sender.send(result);
                }
            },
        );
        // SAFETY: The copied block is 'static, Send, catches all Rust panics,
        // and its raw callback arguments are only accessed during invocation.
        let task =
            unsafe { session.dataTaskWithRequest_completionHandler(&native_request, &completion) };
        task.resume();
        let started = Instant::now();
        let max_body_bytes = u64::try_from(request.max_body_bytes).unwrap_or(u64::MAX);
        let result = loop {
            match receiver.recv_timeout(POLL_INTERVAL) {
                Ok(result) => break result,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    break Err(UpdatePlatformError::InvalidResponse);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if cancel.load(Ordering::Acquire) {
                complete_without_callback(&finished, || task.cancel());
                break Err(UpdatePlatformError::Cancelled);
            }
            if started.elapsed() >= request.timeout {
                complete_without_callback(&finished, || task.cancel());
                break Err(UpdatePlatformError::Timeout);
            }
            let received = nonnegative_u64(task.countOfBytesReceived());
            let expected = optional_nonnegative_u64(task.countOfBytesExpectedToReceive());
            if received > max_body_bytes || expected.is_some_and(|bytes| bytes > max_body_bytes) {
                complete_without_callback(&finished, || task.cancel());
                break Err(UpdatePlatformError::BodyTooLarge);
            }
        };
        session.finishTasksAndInvalidate();
        result
    }
}

/// Public NSURLSession download-task adapter.
#[derive(Clone, Copy, Debug, Default)]
pub struct MacDownloadClient;

impl MacDownloadClient {
    /// Downloads to NSURLSession's temporary file, then copies the exact
    /// bounded bytes into the caller-created staged file.
    pub fn download(
        &self,
        request: DownloadRequest,
        target: File,
        cancel: Arc<AtomicBool>,
        progress: Arc<dyn Fn(DownloadProgress) + Send + Sync>,
    ) -> Result<DownloadCompletion, UpdatePlatformError> {
        let native_request = native_request(&request.url, &BTreeMap::new(), request.timeout)?;
        let configuration = NSURLSessionConfiguration::ephemeralSessionConfiguration();
        configuration.setTimeoutIntervalForRequest(request.timeout.as_secs_f64());
        configuration.setTimeoutIntervalForResource(request.timeout.as_secs_f64());
        let session = NSURLSession::sessionWithConfiguration(&configuration);
        let (sender, receiver) = mpsc::sync_channel(1);
        let finished = Arc::new(AtomicBool::new(false));
        let callback_finished = Arc::clone(&finished);
        let callback_cancel = Arc::clone(&cancel);
        let callback_progress = Arc::clone(&progress);
        let max_bytes = request.max_bytes;
        let target = Arc::new(std::sync::Mutex::new(Some(target)));
        let callback_target = Arc::clone(&target);
        let completion = RcBlock::new(
            move |location: *mut NSURL, response: *mut NSURLResponse, error: *mut NSError| {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    // SAFETY: NSURLSession guarantees all non-null callback objects and the
                    // temporary download URL remain valid during this completion invocation.
                    unsafe {
                        download_task_result(
                            location,
                            response,
                            error,
                            &callback_target,
                            max_bytes,
                            &callback_cancel,
                            &callback_progress,
                        )
                    }
                }))
                .unwrap_or(Err(UpdatePlatformError::CallbackPanicked));
                if callback_finished
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    let _ignored = sender.send(result);
                }
            },
        );
        // SAFETY: The copied block is 'static, Send, catches all Rust panics,
        // and consumes the temporary file only while NSURLSession authorizes it.
        let task = unsafe {
            session.downloadTaskWithRequest_completionHandler(&native_request, &completion)
        };
        task.resume();
        let started = Instant::now();
        let result = loop {
            match receiver.recv_timeout(POLL_INTERVAL) {
                Ok(result) => break result,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    break Err(UpdatePlatformError::InvalidResponse);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if cancel.load(Ordering::Acquire) {
                complete_without_callback(&finished, || task.cancel());
                break Err(UpdatePlatformError::Cancelled);
            }
            if started.elapsed() >= request.timeout {
                complete_without_callback(&finished, || task.cancel());
                break Err(UpdatePlatformError::Timeout);
            }
            let received = nonnegative_u64(task.countOfBytesReceived());
            let expected = optional_nonnegative_u64(task.countOfBytesExpectedToReceive());
            if received > request.max_bytes
                || expected.is_some_and(|bytes| bytes > request.max_bytes)
            {
                complete_without_callback(&finished, || task.cancel());
                break Err(UpdatePlatformError::BodyTooLarge);
            }
            progress(DownloadProgress {
                downloaded_bytes: received,
                total_bytes: expected,
            });
        };
        session.finishTasksAndInvalidate();
        result
    }
}

/// Reads version/build from the process main bundle without interpreting SemVer.
pub fn main_bundle_app_identity() -> Result<BundleAppIdentity, UpdatePlatformError> {
    let bundle = NSBundle::mainBundle();
    Ok(BundleAppIdentity {
        bundle_identifier: bundle_string(&bundle, "CFBundleIdentifier")?,
        version: bundle_string(&bundle, "CFBundleShortVersionString")?,
        build: bundle_string(&bundle, "CFBundleVersion")?,
    })
}

/// Reads the current operating-system version from NSProcessInfo.
pub fn operating_system_version() -> Result<OperatingSystemVersion, UpdatePlatformError> {
    let value = NSProcessInfo::processInfo().operatingSystemVersion();
    Ok(OperatingSystemVersion {
        major: nonnegative_version_component(value.majorVersion)?,
        minor: nonnegative_version_component(value.minorVersion)?,
        patch: nonnegative_version_component(value.patchVersion)?,
    })
}

/// Resolves `~/Library/Caches/Umark/Updates` without creating it.
pub fn update_cache_directory() -> Result<PathBuf, UpdatePlatformError> {
    dirs::cache_dir()
        .map(|directory| directory.join("Umark").join("Updates"))
        .ok_or(UpdatePlatformError::CacheDirectoryUnavailable)
}

/// Opens an approved HTTPS release page using NSWorkspace.
pub fn open_release_page(url: &str) -> Result<(), UpdatePlatformError> {
    let url = native_url(url)?;
    if NSWorkspace::sharedWorkspace().openURL(&url) {
        Ok(())
    } else {
        Err(UpdatePlatformError::WorkspaceRejected)
    }
}

/// Opens a verified DMG with the user's normal macOS handler.
pub fn open_downloaded_dmg(path: &Path) -> Result<(), UpdatePlatformError> {
    let url = file_url(path)?;
    if NSWorkspace::sharedWorkspace().openURL(&url) {
        Ok(())
    } else {
        Err(UpdatePlatformError::WorkspaceRejected)
    }
}

/// Reveals a verified DMG in Finder without executing it.
pub fn reveal_downloaded_dmg(path: &Path) -> Result<(), UpdatePlatformError> {
    let url = file_url(path)?;
    let urls = objc2_foundation::NSArray::from_retained_slice(&[url]);
    NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&urls);
    Ok(())
}

fn native_request(
    url: &str,
    headers: &BTreeMap<String, String>,
    timeout: Duration,
) -> Result<objc2::rc::Retained<NSMutableURLRequest>, UpdatePlatformError> {
    let url = native_url(url)?;
    let request = NSMutableURLRequest::requestWithURL_cachePolicy_timeoutInterval(
        &url,
        NSURLRequestCachePolicy::ReloadIgnoringLocalCacheData,
        timeout.as_secs_f64(),
    );
    for (field, value) in headers {
        request.setValue_forHTTPHeaderField(
            Some(&NSString::from_str(value)),
            &NSString::from_str(field),
        );
    }
    Ok(request)
}

fn native_url(value: &str) -> Result<objc2::rc::Retained<NSURL>, UpdatePlatformError> {
    let url =
        NSURL::URLWithString(&NSString::from_str(value)).ok_or(UpdatePlatformError::InvalidUrl)?;
    let scheme = url.scheme().map(|value| value.to_string());
    if scheme.as_deref() != Some("https") {
        return Err(UpdatePlatformError::InvalidUrl);
    }
    Ok(url)
}

fn file_url(path: &Path) -> Result<objc2::rc::Retained<NSURL>, UpdatePlatformError> {
    let path = path
        .to_str()
        .ok_or(UpdatePlatformError::BundleValueInvalid("filesystem path"))?;
    Ok(NSURL::fileURLWithPath(&NSString::from_str(path)))
}

fn bundle_string(bundle: &NSBundle, key: &'static str) -> Result<String, UpdatePlatformError> {
    let value = bundle
        .objectForInfoDictionaryKey(&NSString::from_str(key))
        .ok_or(UpdatePlatformError::BundleValueMissing(key))?;
    value
        .downcast_ref::<NSString>()
        .map(ToString::to_string)
        .ok_or(UpdatePlatformError::BundleValueInvalid(key))
}

fn nonnegative_version_component(value: isize) -> Result<u64, UpdatePlatformError> {
    u64::try_from(value).map_err(|_| UpdatePlatformError::InvalidResponse)
}

fn nonnegative_u64(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn optional_nonnegative_u64(value: i64) -> Option<u64> {
    u64::try_from(value).ok()
}

fn complete_without_callback(finished: &AtomicBool, cancel: impl FnOnce()) {
    if finished
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        cancel();
    }
}

// SAFETY: Caller guarantees callback pointers are valid for this invocation.
unsafe fn data_task_result(
    data: *mut NSData,
    response: *mut NSURLResponse,
    error: *mut NSError,
    max_body_bytes: usize,
) -> Result<HttpResponse, UpdatePlatformError> {
    if let Some(error) = unsafe { error.as_ref() } {
        return Err(platform_network_error(error));
    }
    let data = unsafe { data.as_ref() }.ok_or(UpdatePlatformError::InvalidResponse)?;
    if data.len() > max_body_bytes {
        return Err(UpdatePlatformError::BodyTooLarge);
    }
    let response = unsafe { response.as_ref() }.ok_or(UpdatePlatformError::InvalidResponse)?;
    let metadata = response_metadata(response)?;
    Ok(HttpResponse {
        status: metadata.status,
        final_url: metadata.final_url,
        headers: metadata.headers,
        body: data.to_vec(),
    })
}

// SAFETY: Caller guarantees callback pointers and location authorization are
// valid for this invocation.
unsafe fn download_task_result(
    location: *mut NSURL,
    response: *mut NSURLResponse,
    error: *mut NSError,
    target: &std::sync::Mutex<Option<File>>,
    max_bytes: u64,
    cancel: &AtomicBool,
    progress: &Arc<dyn Fn(DownloadProgress) + Send + Sync>,
) -> Result<DownloadCompletion, UpdatePlatformError> {
    if let Some(error) = unsafe { error.as_ref() } {
        return Err(platform_network_error(error));
    }
    if cancel.load(Ordering::Acquire) {
        return Err(UpdatePlatformError::Cancelled);
    }
    let location = unsafe { location.as_ref() }.ok_or(UpdatePlatformError::InvalidResponse)?;
    let response = unsafe { response.as_ref() }.ok_or(UpdatePlatformError::InvalidResponse)?;
    let metadata = response_metadata(response)?;
    if metadata
        .content_length
        .is_some_and(|bytes| bytes > max_bytes)
    {
        return Err(UpdatePlatformError::BodyTooLarge);
    }
    let source_path = path_from_file_url(location)?;
    let mut source =
        File::open(&source_path).map_err(|error| file_error("open temporary DMG", error))?;
    let mut guard = target
        .lock()
        .map_err(|_| UpdatePlatformError::InvalidResponse)?;
    let mut target = guard.take().ok_or(UpdatePlatformError::InvalidResponse)?;
    let mut buffer = [0_u8; 64 * 1024];
    let mut written = 0_u64;
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(UpdatePlatformError::Cancelled);
        }
        let read = source
            .read(&mut buffer)
            .map_err(|error| file_error("read temporary DMG", error))?;
        if read == 0 {
            break;
        }
        written = written
            .checked_add(read as u64)
            .ok_or(UpdatePlatformError::BodyTooLarge)?;
        if written > max_bytes {
            return Err(UpdatePlatformError::BodyTooLarge);
        }
        target
            .write_all(&buffer[..read])
            .map_err(|error| file_error("write staged DMG", error))?;
        progress(DownloadProgress {
            downloaded_bytes: written,
            total_bytes: metadata.content_length,
        });
    }
    target
        .sync_all()
        .map_err(|error| file_error("sync staged DMG", error))?;
    Ok(DownloadCompletion {
        status: metadata.status,
        final_url: metadata.final_url,
        content_length: metadata.content_length,
        written_bytes: written,
    })
}

struct ResponseMetadata {
    status: u16,
    final_url: String,
    headers: BTreeMap<String, String>,
    content_length: Option<u64>,
}

fn response_metadata(response: &NSURLResponse) -> Result<ResponseMetadata, UpdatePlatformError> {
    let http = response
        .downcast_ref::<NSHTTPURLResponse>()
        .ok_or(UpdatePlatformError::InvalidResponse)?;
    let status =
        u16::try_from(http.statusCode()).map_err(|_| UpdatePlatformError::InvalidResponse)?;
    let url = response.URL().ok_or(UpdatePlatformError::InvalidResponse)?;
    let final_url = url
        .absoluteString()
        .map(|value| value.to_string())
        .ok_or(UpdatePlatformError::InvalidResponse)?;
    let mut headers = BTreeMap::new();
    for field in ["Retry-After", "X-RateLimit-Reset"] {
        if let Some(value) = http.valueForHTTPHeaderField(&NSString::from_str(field)) {
            headers.insert(field.to_ascii_lowercase(), value.to_string());
        }
    }
    Ok(ResponseMetadata {
        status,
        final_url,
        headers,
        content_length: optional_nonnegative_u64(response.expectedContentLength()),
    })
}

fn platform_network_error(error: &NSError) -> UpdatePlatformError {
    UpdatePlatformError::Network {
        domain: error.domain().to_string(),
        code: error.code(),
        description: error.localizedDescription().to_string(),
    }
}

fn path_from_file_url(url: &NSURL) -> Result<PathBuf, UpdatePlatformError> {
    if !url.isFileURL() {
        return Err(UpdatePlatformError::InvalidResponse);
    }
    // SAFETY: NSURL guarantees this NUL-terminated representation remains
    // valid for the lifetime of `url`; it is copied immediately.
    let bytes = unsafe { CStr::from_ptr(url.fileSystemRepresentation().as_ptr()) }.to_bytes();
    Ok(PathBuf::from(OsStr::from_bytes(bytes)))
}

fn file_error(operation: &'static str, error: std::io::Error) -> UpdatePlatformError {
    UpdatePlatformError::FileIo {
        operation,
        kind: error.kind(),
        message: error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_boundary_is_fixed_below_umark_updates() {
        let directory = match update_cache_directory() {
            Ok(directory) => directory,
            Err(error) => panic!("cache directory unavailable: {error}"),
        };
        assert_eq!(directory.file_name(), Some(OsStr::new("Updates")));
        assert_eq!(
            directory.parent().and_then(Path::file_name),
            Some(OsStr::new("Umark"))
        );
    }

    #[test]
    fn request_model_contains_only_explicit_transport_fields() {
        let request = HttpRequest {
            url: String::from("https://api.github.com/repos/isCheneycc/umark/releases/latest"),
            headers: BTreeMap::from([(String::from("Accept"), String::from("application/json"))]),
            timeout: Duration::from_secs(20),
            max_body_bytes: 1024,
        };
        assert_eq!(request.headers.len(), 1);
        assert!(!request.url.contains("?"));
    }
}
