//! Cancellable native macOS application termination.
//!
//! AppKit owns the termination request. This adapter adds the optional
//! `applicationShouldTerminate:` method to GPUI's existing application
//! delegate class without replacing the delegate object. The callback returns
//! `NSTerminateLater`, schedules product policy on the next main-queue turn,
//! and only resumes or cancels termination after the application coordinator
//! replies.

use std::cell::RefCell;
use std::error::Error;
use std::ffi::CStr;
use std::fmt::{self, Display, Formatter};
use std::mem::{align_of, size_of};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, MutexGuard, OnceLock};

use dispatch2::DispatchQueue;
use objc2::ffi;
use objc2::runtime::{
    AnyClass, AnyObject, AnyProtocol, Bool, Imp, NSObjectProtocol, ProtocolObject, Sel,
};
use objc2::{MainThreadMarker, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSAlertStyle,
    NSAlertThirdButtonReturn, NSApplication, NSApplicationDelegate, NSApplicationTerminateReply,
};
use objc2_foundation::NSString;

type TerminationHandler = Box<dyn FnMut() + 'static>;

std::thread_local! {
    static TERMINATION_HANDLER: RefCell<Option<TerminationHandler>> = RefCell::new(None);
}

static BRIDGE_RUNTIME: OnceLock<Mutex<BridgeRuntime>> = OnceLock::new();

/// AppKit's three possible synchronous replies to a termination request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTerminationReply {
    /// Refuse this termination request.
    Cancel,
    /// Terminate immediately.
    Now,
    /// Defer the decision until `replyToApplicationShouldTerminate:`.
    Later,
}

impl NativeTerminationReply {
    fn into_app_kit(self) -> NSApplicationTerminateReply {
        match self {
            Self::Cancel => NSApplicationTerminateReply::TerminateCancel,
            Self::Now => NSApplicationTerminateReply::TerminateNow,
            Self::Later => NSApplicationTerminateReply::TerminateLater,
        }
    }
}

/// Observable state of the native termination protocol.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum NativeTerminationState {
    /// No native request is pending.
    #[default]
    Idle,
    /// A request was accepted and application policy is queued.
    RequestQueued,
    /// The application coordinator is reviewing dirty sessions.
    Reviewing,
    /// AppKit is being told to continue termination.
    ReplyingAllow,
    /// AppKit is being told to cancel termination.
    ReplyingCancel,
    /// AppKit accepted the allow reply and is terminating.
    Terminating,
}

/// The result of receiving an AppKit termination request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TerminationRequestDecision {
    reply: NativeTerminationReply,
    schedule_handler: bool,
}

impl TerminationRequestDecision {
    /// The synchronous reply returned to AppKit.
    pub const fn reply(self) -> NativeTerminationReply {
        self.reply
    }

    /// Whether the application handler must be dispatched exactly once.
    pub const fn should_schedule_handler(self) -> bool {
        self.schedule_handler
    }
}

/// Renderer-neutral state machine for `NSTerminateLater` coordination.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct NativeTerminationStateMachine {
    state: NativeTerminationState,
}

impl NativeTerminationStateMachine {
    /// Creates an idle state machine.
    pub const fn new() -> Self {
        Self {
            state: NativeTerminationState::Idle,
        }
    }

    /// Returns the current protocol state.
    pub const fn state(&self) -> NativeTerminationState {
        self.state
    }

    /// Accepts a native request or fails closed when no handler exists.
    pub fn request(&mut self, handler_registered: bool) -> TerminationRequestDecision {
        match self.state {
            NativeTerminationState::Idle if handler_registered => {
                self.state = NativeTerminationState::RequestQueued;
                TerminationRequestDecision {
                    reply: NativeTerminationReply::Later,
                    schedule_handler: true,
                }
            }
            NativeTerminationState::Idle => TerminationRequestDecision {
                reply: NativeTerminationReply::Cancel,
                schedule_handler: false,
            },
            NativeTerminationState::RequestQueued
            | NativeTerminationState::Reviewing
            | NativeTerminationState::ReplyingAllow
            | NativeTerminationState::ReplyingCancel => TerminationRequestDecision {
                reply: NativeTerminationReply::Later,
                schedule_handler: false,
            },
            NativeTerminationState::Terminating => TerminationRequestDecision {
                reply: NativeTerminationReply::Now,
                schedule_handler: false,
            },
        }
    }

    /// Marks the queued request as being reviewed by application policy.
    pub fn begin_reviewing(&mut self) -> Result<(), TerminationBridgeError> {
        if self.state != NativeTerminationState::RequestQueued {
            return Err(TerminationBridgeError::InvalidStateTransition {
                state: self.state,
                operation: "begin termination review",
            });
        }
        self.state = NativeTerminationState::Reviewing;
        Ok(())
    }

    /// Begins the single reply allowed for a pending native request.
    pub fn begin_reply(&mut self, allow: bool) -> Result<(), TerminationBridgeError> {
        match self.state {
            NativeTerminationState::RequestQueued | NativeTerminationState::Reviewing => {
                self.state = if allow {
                    NativeTerminationState::ReplyingAllow
                } else {
                    NativeTerminationState::ReplyingCancel
                };
                Ok(())
            }
            NativeTerminationState::ReplyingAllow | NativeTerminationState::ReplyingCancel => {
                Err(TerminationBridgeError::DuplicateTerminationReply)
            }
            NativeTerminationState::Idle | NativeTerminationState::Terminating => {
                Err(TerminationBridgeError::NoPendingTerminationRequest)
            }
        }
    }

    /// Completes the AppKit reply and establishes the next valid state.
    pub fn finish_reply(&mut self, allow: bool) -> Result<(), TerminationBridgeError> {
        let expected = if allow {
            NativeTerminationState::ReplyingAllow
        } else {
            NativeTerminationState::ReplyingCancel
        };
        if self.state != expected {
            return Err(TerminationBridgeError::InvalidStateTransition {
                state: self.state,
                operation: "finish termination reply",
            });
        }
        self.state = if allow {
            NativeTerminationState::Terminating
        } else {
            NativeTerminationState::Idle
        };
        Ok(())
    }

    fn rollback_queued_request(&mut self) {
        if self.state == NativeTerminationState::RequestQueued {
            self.state = NativeTerminationState::Idle;
        }
    }
}

/// Evidence captured when the bridge is installed into the current delegate.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminationInstallationReport {
    /// Objective-C name of the actual delegate class.
    pub delegate_class: String,
    /// Stable address of the delegate object before and after installation.
    pub delegate_identity: usize,
    /// Objective-C method encoding used for the installed selector.
    pub method_encoding: String,
    /// Auditable source of the method encoding.
    pub method_encoding_source: TerminationMethodEncodingSource,
    /// Whether the selector was absent before injection.
    pub selector_was_absent: bool,
    /// Whether the same delegate responds to the selector after injection.
    pub selector_installed: bool,
    /// Whether GPUI's original `applicationWillTerminate:` IMP is unchanged.
    pub application_will_terminate_preserved: bool,
    /// Size of the typed AppKit termination reply on this architecture.
    pub return_size: usize,
    /// Native pointer width verified during installation.
    pub pointer_width: u32,
}

/// Source used to obtain the `applicationShouldTerminate:` method encoding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminationMethodEncodingSource {
    /// The current runtime exposed the optional protocol method description.
    ProtocolDescription,
    /// The runtime omitted the protocol object, so the validated Apple Silicon
    /// 64-bit AppKit ABI encoding was used and then verified on the class.
    ValidatedAppleSiliconAbi,
}

/// Installation status used by the fail-closed real-file editing gate.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminationBridgeStatus {
    /// Installation has not been attempted.
    NotInstalled,
    /// Runtime mutation is currently in progress.
    Installing,
    /// Installation and all postconditions passed.
    Installed(TerminationInstallationReport),
    /// Installation failed; real-file editing must remain disabled.
    Failed(TerminationBridgeError),
}

/// A native confirmation request containing metadata only, never document text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeTerminationAlertRequest {
    /// Number of dirty documents included in the application review.
    pub dirty_document_count: usize,
    /// A bounded list of display-only file names.
    pub document_names: Vec<String>,
}

/// Explicit user choice returned by the native termination alert.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTerminationChoice {
    /// Save the document, or all documents, before quitting.
    Save,
    /// Quit without writing dirty document contents.
    DontSave,
    /// Cancel termination and keep the application running.
    Cancel,
}

/// Typed failures from the AppKit bridge.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminationBridgeError {
    /// An AppKit operation was attempted away from the process main thread.
    MainThreadRequired,
    /// The bridge installation was requested more than once.
    AlreadyInstalled,
    /// A previous installation attempt failed and runtime mutation is not retried.
    PreviousInstallationFailed,
    /// `NSApplication` did not have an application delegate.
    ApplicationDelegateMissing,
    /// The locked delegate already implemented the optional termination selector.
    SelectorAlreadyImplemented { class_name: String },
    /// The protocol did not expose the optional instance method description.
    ProtocolMethodDescriptionMissing,
    /// The protocol method encoding was not valid UTF-8.
    InvalidProtocolMethodEncoding,
    /// The build is not the supported Apple Silicon 64-bit ABI.
    UnsupportedTerminationAbi,
    /// GPUI's existing non-cancellable termination callback was absent.
    ApplicationWillTerminateMissing,
    /// The Objective-C runtime rejected `class_addMethod`.
    RuntimeMethodInstallationFailed,
    /// The injected selector was not observable on the existing delegate.
    SelectorInstallationNotObservable,
    /// Resetting the same delegate unexpectedly changed object identity.
    DelegateIdentityChanged,
    /// Injection changed GPUI's existing `applicationWillTerminate:` implementation.
    ApplicationWillTerminateChanged,
    /// The installed method did not retain the protocol-provided encoding.
    InstalledMethodEncodingMismatch,
    /// The installed method signature did not match the typed AppKit ABI.
    InstalledMethodSignatureMismatch(String),
    /// A Rust panic occurred while installing the runtime bridge.
    InstallationPanicked,
    /// The global state lock was poisoned by an earlier failure.
    BridgeStatePoisoned,
    /// The application handler is missing or temporarily unavailable.
    TerminationHandlerUnavailable,
    /// The application handler is already mutably borrowed.
    TerminationHandlerBusy,
    /// A Rust panic was caught at the application-handler boundary.
    TerminationHandlerPanicked,
    /// No `NSTerminateLater` request exists for the attempted reply.
    NoPendingTerminationRequest,
    /// A pending native request was replied to more than once.
    DuplicateTerminationReply,
    /// A state-machine operation was attempted from the wrong state.
    InvalidStateTransition {
        state: NativeTerminationState,
        operation: &'static str,
    },
    /// The native alert requires at least one dirty document.
    EmptyTerminationAlert,
    /// AppKit returned an undocumented alert response.
    UnexpectedAlertResponse(isize),
    /// A Rust panic occurred while constructing or presenting the alert.
    AlertPresentationPanicked,
}

impl Display for TerminationBridgeError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::MainThreadRequired => {
                formatter.write_str("the macOS termination bridge must run on the main thread")
            }
            Self::AlreadyInstalled => {
                formatter.write_str("the macOS termination bridge is already installed")
            }
            Self::PreviousInstallationFailed => formatter.write_str(
                "a previous macOS termination bridge installation failed; restart before retrying",
            ),
            Self::ApplicationDelegateMissing => {
                formatter.write_str("NSApplication has no delegate to extend")
            }
            Self::SelectorAlreadyImplemented { class_name } => write!(
                formatter,
                "applicationShouldTerminate: is already implemented by {class_name}"
            ),
            Self::ProtocolMethodDescriptionMissing => formatter.write_str(
                "NSApplicationDelegate has no optional applicationShouldTerminate: description",
            ),
            Self::InvalidProtocolMethodEncoding => formatter.write_str(
                "applicationShouldTerminate: protocol method encoding is invalid",
            ),
            Self::UnsupportedTerminationAbi => formatter.write_str(
                "applicationShouldTerminate: requires the Apple Silicon 64-bit ABI",
            ),
            Self::ApplicationWillTerminateMissing => formatter.write_str(
                "the existing delegate does not implement applicationWillTerminate:",
            ),
            Self::RuntimeMethodInstallationFailed => formatter.write_str(
                "Objective-C class_addMethod rejected applicationShouldTerminate:",
            ),
            Self::SelectorInstallationNotObservable => formatter.write_str(
                "the existing delegate does not respond to applicationShouldTerminate: after injection",
            ),
            Self::DelegateIdentityChanged => {
                formatter.write_str("NSApplication delegate identity changed during installation")
            }
            Self::ApplicationWillTerminateChanged => formatter.write_str(
                "applicationWillTerminate: changed during termination bridge installation",
            ),
            Self::InstalledMethodEncodingMismatch => formatter.write_str(
                "the injected method encoding differs from the protocol description",
            ),
            Self::InstalledMethodSignatureMismatch(error) => write!(
                formatter,
                "the injected applicationShouldTerminate: ABI is invalid: {error}"
            ),
            Self::InstallationPanicked => {
                formatter.write_str("termination bridge installation panicked")
            }
            Self::BridgeStatePoisoned => {
                formatter.write_str("the macOS termination bridge state is poisoned")
            }
            Self::TerminationHandlerUnavailable => {
                formatter.write_str("the application termination handler is unavailable")
            }
            Self::TerminationHandlerBusy => {
                formatter.write_str("the application termination handler is already running")
            }
            Self::TerminationHandlerPanicked => {
                formatter.write_str("the application termination handler panicked")
            }
            Self::NoPendingTerminationRequest => {
                formatter.write_str("there is no pending native termination request")
            }
            Self::DuplicateTerminationReply => {
                formatter.write_str("the pending native termination request was already replied to")
            }
            Self::InvalidStateTransition { state, operation } => {
                write!(formatter, "cannot {operation} while termination state is {state:?}")
            }
            Self::EmptyTerminationAlert => {
                formatter.write_str("a termination alert requires at least one dirty document")
            }
            Self::UnexpectedAlertResponse(response) => {
                write!(formatter, "NSAlert returned unexpected response {response}")
            }
            Self::AlertPresentationPanicked => {
                formatter.write_str("native termination alert presentation panicked")
            }
        }
    }
}

impl Error for TerminationBridgeError {}

#[derive(Debug)]
struct BridgeRuntime {
    machine: NativeTerminationStateMachine,
    status: TerminationBridgeStatus,
}

impl Default for BridgeRuntime {
    fn default() -> Self {
        Self {
            machine: NativeTerminationStateMachine::new(),
            status: TerminationBridgeStatus::NotInstalled,
        }
    }
}

fn runtime() -> &'static Mutex<BridgeRuntime> {
    BRIDGE_RUNTIME.get_or_init(|| Mutex::new(BridgeRuntime::default()))
}

fn lock_runtime() -> Result<MutexGuard<'static, BridgeRuntime>, TerminationBridgeError> {
    runtime()
        .lock()
        .map_err(|_| TerminationBridgeError::BridgeStatePoisoned)
}

fn require_main_thread() -> Result<MainThreadMarker, TerminationBridgeError> {
    MainThreadMarker::new().ok_or(TerminationBridgeError::MainThreadRequired)
}

/// Installs `applicationShouldTerminate:` on the actual `NSApplication` delegate class.
///
/// The existing delegate object remains installed. GPUI's other delegate
/// methods and ivars are therefore untouched. Installation is process-global
/// and may only be attempted once.
pub fn install_application_termination_bridge(
    handler: impl FnMut() + 'static,
) -> Result<TerminationInstallationReport, TerminationBridgeError> {
    require_main_thread()?;
    {
        let mut bridge = lock_runtime()?;
        match bridge.status {
            TerminationBridgeStatus::NotInstalled => {
                bridge.status = TerminationBridgeStatus::Installing;
            }
            TerminationBridgeStatus::Failed(_) => {
                return Err(TerminationBridgeError::PreviousInstallationFailed);
            }
            TerminationBridgeStatus::Installing | TerminationBridgeStatus::Installed(_) => {
                return Err(TerminationBridgeError::AlreadyInstalled);
            }
        }
    }

    let result = catch_unwind(AssertUnwindSafe(|| {
        install_runtime_method(Box::new(handler))
    }))
    .map_err(|_| TerminationBridgeError::InstallationPanicked)
    .and_then(|result| result);

    match result {
        Ok(report) => {
            let mut bridge = lock_runtime()?;
            bridge.status = TerminationBridgeStatus::Installed(report.clone());
            Ok(report)
        }
        Err(error) => {
            clear_termination_handler();
            if let Ok(mut bridge) = lock_runtime() {
                bridge.machine.rollback_queued_request();
                bridge.status = TerminationBridgeStatus::Failed(error.clone());
            }
            Err(error)
        }
    }
}

fn install_runtime_method(
    handler: TerminationHandler,
) -> Result<TerminationInstallationReport, TerminationBridgeError> {
    let main_thread = require_main_thread()?;
    verify_supported_abi()?;

    let application = NSApplication::sharedApplication(main_thread);
    let delegate = application
        .delegate()
        .ok_or(TerminationBridgeError::ApplicationDelegateMissing)?;
    let delegate_protocol: &ProtocolObject<dyn NSApplicationDelegate> = delegate.as_ref();
    let delegate_object: &AnyObject = delegate_protocol.as_ref();
    let delegate_class = delegate_object.class();
    let class_name = delegate_class.name().to_string_lossy().into_owned();
    let selector = sel!(applicationShouldTerminate:);

    if delegate_protocol.respondsToSelector(selector) {
        return Err(TerminationBridgeError::SelectorAlreadyImplemented { class_name });
    }

    let will_terminate = delegate_class
        .instance_method(sel!(applicationWillTerminate:))
        .ok_or(TerminationBridgeError::ApplicationWillTerminateMissing)?;
    let will_terminate_imp = will_terminate.implementation() as usize;
    let delegate_identity = delegate_object as *const AnyObject as usize;
    let method_encoding = application_should_terminate_method_encoding(selector)?;

    TERMINATION_HANDLER.with(|slot| {
        let mut slot = slot
            .try_borrow_mut()
            .map_err(|_| TerminationBridgeError::TerminationHandlerBusy)?;
        if slot.is_some() {
            return Err(TerminationBridgeError::AlreadyInstalled);
        }
        *slot = Some(handler);
        Ok(())
    })?;

    let implementation = termination_method_implementation();
    // SAFETY: `delegate_class` is the registered class of the live delegate;
    // the selector and its encoding come from `NSApplicationDelegate`'s
    // optional instance method description; `implementation` has the exact
    // receiver, selector, argument, and typed return ABI validated below.
    let added = unsafe {
        ffi::class_addMethod(
            delegate_class as *const AnyClass as *mut AnyClass,
            selector,
            implementation,
            method_encoding.encoding.as_ptr(),
        )
        .as_bool()
    };
    if !added {
        return Err(TerminationBridgeError::RuntimeMethodInstallationFailed);
    }

    application.setDelegate(Some(delegate_protocol));
    let delegate_after = application
        .delegate()
        .ok_or(TerminationBridgeError::ApplicationDelegateMissing)?;
    let delegate_after_protocol: &ProtocolObject<dyn NSApplicationDelegate> =
        delegate_after.as_ref();
    let delegate_after_object: &AnyObject = delegate_after_protocol.as_ref();
    if delegate_after_object as *const AnyObject as usize != delegate_identity {
        return Err(TerminationBridgeError::DelegateIdentityChanged);
    }
    if !delegate_after_protocol.respondsToSelector(selector) {
        return Err(TerminationBridgeError::SelectorInstallationNotObservable);
    }

    let installed_method = delegate_class
        .instance_method(selector)
        .ok_or(TerminationBridgeError::SelectorInstallationNotObservable)?;
    // SAFETY: `installed_method` is a valid Objective-C runtime method and
    // `method_getTypeEncoding` returns a process-lifetime C string for it.
    let installed_encoding_ptr = unsafe { ffi::method_getTypeEncoding(installed_method) };
    if installed_encoding_ptr.is_null() {
        return Err(TerminationBridgeError::InstalledMethodEncodingMismatch);
    }
    // SAFETY: The pointer was checked for null and Objective-C runtime method
    // encodings are NUL-terminated strings owned by the runtime.
    let installed_encoding = unsafe { CStr::from_ptr(installed_encoding_ptr) };
    if installed_encoding.to_bytes() != method_encoding.encoding.to_bytes() {
        return Err(TerminationBridgeError::InstalledMethodEncodingMismatch);
    }
    delegate_class
        .verify_sel::<(&NSApplication,), NSApplicationTerminateReply>(selector)
        .map_err(|error| {
            TerminationBridgeError::InstalledMethodSignatureMismatch(error.to_string())
        })?;

    let will_terminate_after = delegate_class
        .instance_method(sel!(applicationWillTerminate:))
        .ok_or(TerminationBridgeError::ApplicationWillTerminateMissing)?;
    if will_terminate_after.implementation() as usize != will_terminate_imp {
        return Err(TerminationBridgeError::ApplicationWillTerminateChanged);
    }

    let method_encoding_string = method_encoding
        .encoding
        .to_str()
        .map_err(|_| TerminationBridgeError::InvalidProtocolMethodEncoding)?
        .to_owned();
    Ok(TerminationInstallationReport {
        delegate_class: class_name,
        delegate_identity,
        method_encoding: method_encoding_string,
        method_encoding_source: method_encoding.source,
        selector_was_absent: true,
        selector_installed: true,
        application_will_terminate_preserved: true,
        return_size: size_of::<NSApplicationTerminateReply>(),
        pointer_width: usize::BITS,
    })
}

struct TerminationMethodEncoding {
    encoding: &'static CStr,
    source: TerminationMethodEncodingSource,
}

fn application_should_terminate_method_encoding(
    selector: Sel,
) -> Result<TerminationMethodEncoding, TerminationBridgeError> {
    select_application_should_terminate_method_encoding(
        application_should_terminate_protocol_encoding(selector)?,
    )
}

fn select_application_should_terminate_method_encoding(
    protocol_encoding: Option<&'static CStr>,
) -> Result<TerminationMethodEncoding, TerminationBridgeError> {
    if let Some(encoding) = protocol_encoding {
        return Ok(TerminationMethodEncoding {
            encoding,
            source: TerminationMethodEncodingSource::ProtocolDescription,
        });
    }

    // Objective-C protocol objects are not guaranteed to be registered when
    // they are only declared by a linked framework. AppKit's public method is
    // `- (NSApplicationTerminateReply)applicationShouldTerminate:(NSApplication *)sender`.
    // The bridge already rejects every ABI except 64-bit Apple Silicon, where
    // NSUInteger, object pointers, and selectors are all eight bytes. The
    // installed method is subsequently checked through objc2's typed
    // `verify_sel`, so this explicit fallback cannot silently widen support.
    Ok(TerminationMethodEncoding {
        encoding: c"Q24@0:8@16",
        source: TerminationMethodEncodingSource::ValidatedAppleSiliconAbi,
    })
}

fn application_should_terminate_protocol_encoding(
    selector: Sel,
) -> Result<Option<&'static CStr>, TerminationBridgeError> {
    let Some(protocol) = AnyProtocol::get(c"NSApplicationDelegate") else {
        return Ok(None);
    };
    // SAFETY: `protocol` is registered for the process lifetime, `selector`
    // is valid, and we request the optional instance-method description that
    // AppKit documents for `applicationShouldTerminate:`.
    let description =
        unsafe { ffi::protocol_getMethodDescription(protocol, selector, Bool::NO, Bool::YES) };
    if description.name != Some(selector) || description.types.is_null() {
        return Err(TerminationBridgeError::ProtocolMethodDescriptionMissing);
    }
    // SAFETY: Objective-C protocol method descriptions expose a runtime-owned,
    // NUL-terminated type encoding that lives as long as the protocol.
    let encoding = unsafe { CStr::from_ptr(description.types) };
    encoding
        .to_str()
        .map_err(|_| TerminationBridgeError::InvalidProtocolMethodEncoding)?;
    Ok(Some(encoding))
}

fn verify_supported_abi() -> Result<(), TerminationBridgeError> {
    let supported = cfg!(target_arch = "aarch64")
        && cfg!(target_pointer_width = "64")
        && size_of::<NSApplicationTerminateReply>() == size_of::<usize>()
        && align_of::<NSApplicationTerminateReply>() == align_of::<usize>();
    if supported {
        Ok(())
    } else {
        Err(TerminationBridgeError::UnsupportedTerminationAbi)
    }
}

fn termination_method_implementation() -> Imp {
    type TerminationCallback = unsafe extern "C-unwind" fn(
        *mut AnyObject,
        Sel,
        *mut NSApplication,
    ) -> NSApplicationTerminateReply;
    let callback: TerminationCallback = application_should_terminate_callback;
    // SAFETY: Objective-C IMP is a type-erased function pointer. Installation
    // supplies the protocol-derived encoding and validates the typed method
    // signature before the editing gate can report success.
    unsafe { std::mem::transmute::<TerminationCallback, Imp>(callback) }
}

// SAFETY: The runtime installs this function only for the protocol-validated
// `applicationShouldTerminate:` selector. Its raw arguments are not
// dereferenced, and the complete body is protected from Rust unwinding.
unsafe extern "C-unwind" fn application_should_terminate_callback(
    _delegate: *mut AnyObject,
    _selector: Sel,
    _application: *mut NSApplication,
) -> NSApplicationTerminateReply {
    // This outermost barrier covers the complete IMP body, including error
    // reporting and request-ownership cleanup. The callback-local rollback
    // guard has already run while unwinding; this ultimate fallback performs
    // no allocation, locking, or logging and therefore cannot unwind through
    // the Objective-C ABI.
    match catch_unwind(AssertUnwindSafe(application_should_terminate_callback_body)) {
        Ok(reply) => reply,
        Err(_) => NSApplicationTerminateReply::TerminateCancel,
    }
}

fn application_should_terminate_callback_body() -> NSApplicationTerminateReply {
    let mut rollback = SynchronousRequestRollback::default();
    let result = catch_unwind(AssertUnwindSafe(|| {
        handle_application_should_terminate(&mut rollback)
    }));
    match result {
        Ok(Ok(reply)) => {
            rollback.commit();
            reply.into_app_kit()
        }
        Ok(Err(error)) => {
            eprintln!("Umark macOS termination callback failed closed: {error}");
            NativeTerminationReply::Cancel.into_app_kit()
        }
        Err(_) => {
            eprintln!("Umark macOS termination callback panicked; cancelling termination");
            NativeTerminationReply::Cancel.into_app_kit()
        }
    }
}

#[derive(Default)]
struct SynchronousRequestRollback {
    owns_queued_request: bool,
}

impl SynchronousRequestRollback {
    fn arm(&mut self) {
        self.owns_queued_request = true;
    }

    fn commit(&mut self) {
        self.owns_queued_request = false;
    }
}

impl Drop for SynchronousRequestRollback {
    fn drop(&mut self) {
        if self.owns_queued_request {
            // This is the only callback that moved Idle -> RequestQueued.
            // A repeated callback never arms the guard, so its failure cannot
            // erase the original coordinator's pending request. Isolate the
            // best-effort lock path so Drop itself cannot unwind across the
            // Objective-C ABI.
            let _ = catch_unwind(AssertUnwindSafe(rollback_queued_request));
        }
    }
}

fn handle_application_should_terminate(
    rollback: &mut SynchronousRequestRollback,
) -> Result<NativeTerminationReply, TerminationBridgeError> {
    require_main_thread()?;
    let decision = {
        let mut bridge = lock_runtime()?;
        if bridge.machine.state() != NativeTerminationState::Idle {
            // A repeated native request must be answered from protocol state
            // alone. The application handler may currently be presenting a
            // modal alert, so borrowing its thread-local slot here would turn
            // a harmless repeated Quit into cancellation of the original
            // pending request.
            bridge.machine.request(true)
        } else {
            drop(bridge);
            let handler_registered = termination_handler_registered()?;
            let mut bridge = lock_runtime()?;
            bridge.machine.request(handler_registered)
        }
    };
    if decision.should_schedule_handler() {
        rollback.arm();
        DispatchQueue::main().exec_async(dispatch_termination_handler);
    }
    Ok(decision.reply())
}

fn dispatch_termination_handler() {
    let result = catch_unwind(AssertUnwindSafe(dispatch_termination_handler_body));
    if result.is_err() {
        // The fallback itself is isolated so no Rust unwind can cross
        // dispatch2's C trampoline. It intentionally avoids logging and only
        // attempts the one fail-closed AppKit reply.
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let _ = reply_to_application_should_terminate(false);
        }));
    }
}

fn dispatch_termination_handler_body() {
    let result = catch_unwind(AssertUnwindSafe(run_dispatched_termination_handler));
    match result {
        Ok(Ok(())) => {}
        Ok(Err(error)) => fail_closed_after_dispatch(&error),
        Err(_) => fail_closed_after_dispatch(&TerminationBridgeError::TerminationHandlerPanicked),
    }
}

fn run_dispatched_termination_handler() -> Result<(), TerminationBridgeError> {
    require_main_thread()?;
    {
        let mut bridge = lock_runtime()?;
        bridge.machine.begin_reviewing()?;
    }
    let mut handler = TERMINATION_HANDLER.with(|slot| {
        let mut slot = slot
            .try_borrow_mut()
            .map_err(|_| TerminationBridgeError::TerminationHandlerBusy)?;
        slot.take()
            .ok_or(TerminationBridgeError::TerminationHandlerUnavailable)
    })?;

    // Do not retain the RefCell borrow across application policy. The handler
    // may synchronously present NSAlert, which runs a nested AppKit event loop
    // and can receive another Quit request before returning.
    let handler_result = catch_unwind(AssertUnwindSafe(&mut handler));
    let restore_result = TERMINATION_HANDLER.with(|slot| {
        let mut slot = slot
            .try_borrow_mut()
            .map_err(|_| TerminationBridgeError::TerminationHandlerBusy)?;
        if slot.is_some() {
            return Err(TerminationBridgeError::AlreadyInstalled);
        }
        *slot = Some(handler);
        Ok(())
    });
    restore_result?;
    handler_result.map_err(|_| TerminationBridgeError::TerminationHandlerPanicked)
}

fn fail_closed_after_dispatch(error: &TerminationBridgeError) {
    eprintln!("Umark termination handler failed closed: {error}");
    if let Err(reply_error) = reply_to_application_should_terminate(false) {
        eprintln!("Umark could not send the fail-closed AppKit reply: {reply_error}");
    }
}

fn termination_handler_registered() -> Result<bool, TerminationBridgeError> {
    TERMINATION_HANDLER.with(|slot| {
        slot.try_borrow()
            .map(|slot| slot.is_some())
            .map_err(|_| TerminationBridgeError::TerminationHandlerBusy)
    })
}

fn clear_termination_handler() {
    TERMINATION_HANDLER.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            *slot = None;
        }
    });
}

fn rollback_queued_request() {
    if let Ok(mut bridge) = lock_runtime() {
        bridge.machine.rollback_queued_request();
    }
}

/// Requests termination through `-[NSApplication terminate:]` on the next
/// AppKit run-loop turn.
///
/// Menu, keyboard, Dock, Apple Event, and developer probes should all use
/// this entry point instead of bypassing AppKit with a direct event-loop quit.
/// Deferring the selector is required when the caller is inside a GPUI action
/// or window callback: AppKit may run the `NSTerminateLater` modal loop before
/// a synchronous `terminate:` call returns, while GPUI still has its App
/// mutably borrowed. `performSelector:withObject:afterDelay:0` releases that
/// originating stack without placing the termination request behind the
/// native handler on the main dispatch queue.
/// If installation failed before method injection, real-file editing remains
/// fail-closed and AppKit may terminate normally. If injection partially
/// succeeded, the callback's missing-handler path cancels termination.
pub fn request_native_application_termination() -> Result<(), TerminationBridgeError> {
    let main_thread = require_main_thread()?;
    let application = NSApplication::sharedApplication(main_thread);
    // SAFETY: `NSApplication` inherits the public NSObject delayed-selector
    // API. `terminate:` takes one nullable object sender and returns void;
    // `performSelector:withObject:afterDelay:` takes exactly that selector,
    // nullable object, and an NSTimeInterval (`f64`). The main-thread guard
    // above satisfies AppKit's thread confinement.
    unsafe {
        let _: () = msg_send![
            &*application,
            performSelector: sel!(terminate:),
            withObject: Option::<&AnyObject>::None,
            afterDelay: 0.0_f64
        ];
    }
    Ok(())
}

/// Completes the one pending `NSTerminateLater` request.
///
/// `true` lets AppKit continue into `applicationWillTerminate:`. `false`
/// returns the bridge to idle so a later Quit request can be reviewed again.
pub fn reply_to_application_should_terminate(allow: bool) -> Result<(), TerminationBridgeError> {
    let main_thread = require_main_thread()?;
    {
        let mut bridge = lock_runtime()?;
        bridge.machine.begin_reply(allow)?;
    }

    NSApplication::sharedApplication(main_thread).replyToApplicationShouldTerminate(allow);

    let mut bridge = lock_runtime()?;
    bridge.machine.finish_reply(allow)
}

/// Returns the current native termination state.
pub fn termination_bridge_state() -> Result<NativeTerminationState, TerminationBridgeError> {
    Ok(lock_runtime()?.machine.state())
}

/// Returns installation evidence for the fail-closed editing gate.
pub fn termination_bridge_status() -> Result<TerminationBridgeStatus, TerminationBridgeError> {
    Ok(lock_runtime()?.status.clone())
}

/// Presents the reliable native Save / Don't Save / Cancel termination alert.
///
/// The presenter receives file metadata only and never reads buffers or saves
/// files. Save policy remains owned by the application coordinator.
pub fn present_native_termination_alert(
    request: &NativeTerminationAlertRequest,
) -> Result<NativeTerminationChoice, TerminationBridgeError> {
    if request.dirty_document_count == 0 {
        return Err(TerminationBridgeError::EmptyTerminationAlert);
    }
    require_main_thread()?;
    catch_unwind(AssertUnwindSafe(|| {
        present_native_termination_alert_inner(request)
    }))
    .map_err(|_| TerminationBridgeError::AlertPresentationPanicked)?
}

fn present_native_termination_alert_inner(
    request: &NativeTerminationAlertRequest,
) -> Result<NativeTerminationChoice, TerminationBridgeError> {
    let main_thread = require_main_thread()?;
    let multiple = request.dirty_document_count > 1;
    let message = if multiple {
        format!(
            "Do you want to save changes to {} documents?",
            request.dirty_document_count
        )
    } else if let Some(name) = request.document_names.first() {
        format!("Do you want to save the changes made to “{name}”?")
    } else {
        "Do you want to save the changes to this document?".to_owned()
    };
    let informative = alert_informative_text(request);
    let save_title = if multiple { "Save All" } else { "Save" };

    let alert = NSAlert::new(main_thread);
    alert.setAlertStyle(NSAlertStyle::Warning);
    alert.setMessageText(&NSString::from_str(&message));
    alert.setInformativeText(&NSString::from_str(&informative));
    alert.addButtonWithTitle(&NSString::from_str(save_title));
    alert.addButtonWithTitle(&NSString::from_str("Don't Save"));
    alert.addButtonWithTitle(&NSString::from_str("Cancel"));

    let response = alert.runModal();
    if response == NSAlertFirstButtonReturn {
        Ok(NativeTerminationChoice::Save)
    } else if response == NSAlertSecondButtonReturn {
        Ok(NativeTerminationChoice::DontSave)
    } else if response == NSAlertThirdButtonReturn {
        Ok(NativeTerminationChoice::Cancel)
    } else {
        Err(TerminationBridgeError::UnexpectedAlertResponse(response))
    }
}

fn alert_informative_text(request: &NativeTerminationAlertRequest) -> String {
    let mut text = "Your changes will be lost if you don’t save them.".to_owned();
    if !request.document_names.is_empty() {
        text.push_str("\n\n");
        let displayed_name_count = request.document_names.len().min(5);
        for (index, name) in request
            .document_names
            .iter()
            .take(displayed_name_count)
            .enumerate()
        {
            if index > 0 {
                text.push('\n');
            }
            text.push_str("• ");
            text.push_str(name);
        }
        if request.dirty_document_count > displayed_name_count {
            text.push_str("\n• …");
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::{
        NativeTerminationAlertRequest, NativeTerminationReply, NativeTerminationState,
        NativeTerminationStateMachine, TerminationBridgeError, TerminationMethodEncodingSource,
        alert_informative_text, request_native_application_termination,
        select_application_should_terminate_method_encoding,
    };

    #[test]
    fn protocol_absence_uses_the_auditable_supported_abi_encoding()
    -> Result<(), TerminationBridgeError> {
        let selected = select_application_should_terminate_method_encoding(None)?;
        assert_eq!(selected.encoding.to_bytes(), b"Q24@0:8@16");
        assert_eq!(
            selected.source,
            TerminationMethodEncodingSource::ValidatedAppleSiliconAbi
        );
        Ok(())
    }

    #[test]
    fn first_request_returns_later_and_schedules_once() {
        let mut machine = NativeTerminationStateMachine::new();
        let decision = machine.request(true);
        assert_eq!(decision.reply(), NativeTerminationReply::Later);
        assert!(decision.should_schedule_handler());
        assert_eq!(machine.state(), NativeTerminationState::RequestQueued);
    }

    #[test]
    fn repeated_queued_request_does_not_schedule_again() {
        let mut machine = NativeTerminationStateMachine::new();
        let _ = machine.request(true);
        let decision = machine.request(true);
        assert_eq!(decision.reply(), NativeTerminationReply::Later);
        assert!(!decision.should_schedule_handler());
    }

    #[test]
    fn repeated_reviewing_request_does_not_schedule_again() -> Result<(), TerminationBridgeError> {
        let mut machine = NativeTerminationStateMachine::new();
        let _ = machine.request(true);
        machine.begin_reviewing()?;
        // Handler availability is deliberately false: repeated Quit while a
        // modal review is active must be governed by state, not by a
        // potentially borrowed handler slot.
        let decision = machine.request(false);
        assert_eq!(decision.reply(), NativeTerminationReply::Later);
        assert!(!decision.should_schedule_handler());
        assert_eq!(machine.state(), NativeTerminationState::Reviewing);
        Ok(())
    }

    #[test]
    fn missing_handler_fails_closed_without_pending_state() {
        let mut machine = NativeTerminationStateMachine::new();
        let decision = machine.request(false);
        assert_eq!(decision.reply(), NativeTerminationReply::Cancel);
        assert!(!decision.should_schedule_handler());
        assert_eq!(machine.state(), NativeTerminationState::Idle);
    }

    #[test]
    fn synchronous_rollback_releases_only_the_owned_queued_request()
    -> Result<(), TerminationBridgeError> {
        let mut machine = NativeTerminationStateMachine::new();
        let _ = machine.request(true);
        assert_eq!(machine.state(), NativeTerminationState::RequestQueued);

        machine.rollback_queued_request();

        assert_eq!(machine.state(), NativeTerminationState::Idle);
        assert!(machine.request(true).should_schedule_handler());
        machine.begin_reviewing()?;
        machine.rollback_queued_request();
        assert_eq!(machine.state(), NativeTerminationState::Reviewing);
        Ok(())
    }

    #[test]
    fn allow_reply_terminates() -> Result<(), TerminationBridgeError> {
        let mut machine = NativeTerminationStateMachine::new();
        let _ = machine.request(true);
        machine.begin_reviewing()?;
        machine.begin_reply(true)?;
        assert_eq!(machine.state(), NativeTerminationState::ReplyingAllow);
        machine.finish_reply(true)?;
        assert_eq!(machine.state(), NativeTerminationState::Terminating);
        Ok(())
    }

    #[test]
    fn cancel_reply_returns_to_idle_and_allows_another_request()
    -> Result<(), TerminationBridgeError> {
        let mut machine = NativeTerminationStateMachine::new();
        let _ = machine.request(true);
        machine.begin_reviewing()?;
        machine.begin_reply(false)?;
        assert_eq!(machine.state(), NativeTerminationState::ReplyingCancel);
        machine.finish_reply(false)?;
        assert_eq!(machine.state(), NativeTerminationState::Idle);
        assert!(machine.request(true).should_schedule_handler());
        Ok(())
    }

    #[test]
    fn reply_without_pending_is_rejected() {
        let mut machine = NativeTerminationStateMachine::new();
        assert_eq!(
            machine.begin_reply(true),
            Err(TerminationBridgeError::NoPendingTerminationRequest)
        );
    }

    #[test]
    fn duplicate_reply_is_rejected() -> Result<(), TerminationBridgeError> {
        let mut machine = NativeTerminationStateMachine::new();
        let _ = machine.request(true);
        machine.begin_reply(true)?;
        assert_eq!(
            machine.begin_reply(true),
            Err(TerminationBridgeError::DuplicateTerminationReply)
        );
        Ok(())
    }

    #[test]
    fn terminating_request_returns_now_without_dispatch() -> Result<(), TerminationBridgeError> {
        let mut machine = NativeTerminationStateMachine::new();
        let _ = machine.request(true);
        machine.begin_reply(true)?;
        machine.finish_reply(true)?;
        let decision = machine.request(true);
        assert_eq!(decision.reply(), NativeTerminationReply::Now);
        assert!(!decision.should_schedule_handler());
        Ok(())
    }

    #[test]
    fn mismatched_finish_reply_is_rejected() -> Result<(), TerminationBridgeError> {
        let mut machine = NativeTerminationStateMachine::new();
        let _ = machine.request(true);
        machine.begin_reply(true)?;
        assert!(matches!(
            machine.finish_reply(false),
            Err(TerminationBridgeError::InvalidStateTransition { .. })
        ));
        Ok(())
    }

    #[test]
    fn alert_reports_dirty_documents_omitted_from_a_prebounded_name_list() {
        let request = NativeTerminationAlertRequest {
            dirty_document_count: 7,
            document_names: (0..5).map(|index| format!("file-{index}.md")).collect(),
        };
        let text = alert_informative_text(&request);
        assert!(text.contains("file-4.md"));
        assert!(!text.contains("file-5.md"));
        assert!(text.ends_with("• …"));
    }

    #[test]
    fn alert_does_not_claim_omitted_documents_when_every_dirty_name_is_shown() {
        let request = NativeTerminationAlertRequest {
            dirty_document_count: 2,
            document_names: vec![String::from("first.md"), String::from("second.md")],
        };

        assert!(!alert_informative_text(&request).ends_with("• …"));
    }

    #[test]
    fn native_request_rejects_a_non_main_thread() -> Result<(), Box<dyn std::error::Error>> {
        let result = std::thread::spawn(request_native_application_termination)
            .join()
            .map_err(|_| "main-thread guard test thread panicked")?;
        assert_eq!(result, Err(TerminationBridgeError::MainThreadRequired));
        Ok(())
    }
}
