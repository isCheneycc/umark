#![deny(unsafe_op_in_unsafe_fn)]

use std::error::Error;
use std::time::Duration;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSApplication, NSApplicationDelegate, NSApplicationTerminateReply};
use objc2_foundation::{NSNotification, NSObject};
use umark_macos::termination::{
    NativeTerminationState, TerminationBridgeError, TerminationMethodEncodingSource,
    install_application_termination_bridge, reply_to_application_should_terminate,
    termination_bridge_state,
};

define_class!(
    // SAFETY: `RuntimeTestDelegate` adds no ivars, has no `Drop`
    // implementation, and `NSObject` has no additional subclass contract.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    struct RuntimeTestDelegate;

    // SAFETY: `NSObjectProtocol` has no additional implementation contract.
    unsafe impl NSObjectProtocol for RuntimeTestDelegate {}

    // SAFETY: The method below uses AppKit's generated typed signature.
    unsafe impl NSApplicationDelegate for RuntimeTestDelegate {
        #[unsafe(method(applicationWillTerminate:))]
        fn application_will_terminate(&self, _notification: &NSNotification) {}
    }

    impl RuntimeTestDelegate {
        #[unsafe(method(requestNativeTermination:))]
        fn request_native_termination(&self, _sender: Option<&AnyObject>) {
            if let Some(main_thread) = MainThreadMarker::new() {
                NSApplication::sharedApplication(main_thread).terminate(None);
            }
        }
    }
);

impl RuntimeTestDelegate {
    fn new(main_thread: MainThreadMarker) -> Retained<Self> {
        let allocated = Self::alloc(main_thread).set_ivars(());
        // SAFETY: `NSObject`'s `init` signature and ownership convention are
        // stable, and this class adds no initialization requirements.
        unsafe { msg_send![super(allocated), init] }
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let main_thread = MainThreadMarker::new().ok_or("runtime test must execute on main thread")?;
    let application = NSApplication::sharedApplication(main_thread);
    let delegate = RuntimeTestDelegate::new(main_thread);
    let delegate_protocol = ProtocolObject::from_ref(&*delegate);
    let delegate_identity = (&*delegate as *const RuntimeTestDelegate).cast::<AnyObject>() as usize;
    application.setDelegate(Some(delegate_protocol));

    if delegate_protocol.respondsToSelector(sel!(applicationShouldTerminate:)) {
        return Err("test delegate unexpectedly implements applicationShouldTerminate:".into());
    }

    let mut handler_invocations = 0_usize;
    let report = install_application_termination_bridge(move || {
        handler_invocations += 1;
        if handler_invocations == 1 {
            panic!("intentional runtime panic-barrier probe");
        }
        if termination_bridge_state() != Ok(NativeTerminationState::Reviewing) {
            eprintln!("native callback did not enter Reviewing before dispatch");
            std::process::exit(11);
        }
        let Some(main_thread) = MainThreadMarker::new() else {
            eprintln!("reentrant runtime probe left the process main thread");
            std::process::exit(14);
        };
        let application = NSApplication::sharedApplication(main_thread);
        let Some(delegate) = application.delegate() else {
            eprintln!("reentrant runtime probe lost the application delegate");
            std::process::exit(15);
        };
        let delegate_protocol: &ProtocolObject<dyn NSApplicationDelegate> = delegate.as_ref();
        // SAFETY: Installation verified this exact selector and its typed
        // `NSApplicationDelegate` protocol encoding before the editing gate
        // became available. This call intentionally simulates repeated Quit
        // while the application handler is active.
        let repeated_reply: NSApplicationTerminateReply = unsafe {
            msg_send![
                delegate_protocol,
                applicationShouldTerminate: &*application
            ]
        };
        if repeated_reply != NSApplicationTerminateReply::TerminateLater
            || termination_bridge_state() != Ok(NativeTerminationState::Reviewing)
        {
            eprintln!("reentrant Quit did not remain Later/Reviewing");
            std::process::exit(16);
        }
        if let Err(error) = reply_to_application_should_terminate(false) {
            eprintln!("runtime bridge cancel reply failed: {error}");
            std::process::exit(12);
        }
        if termination_bridge_state() != Ok(NativeTerminationState::Idle) {
            eprintln!("runtime bridge cancel did not return to Idle");
            std::process::exit(13);
        }
        std::process::exit(0);
    })?;

    if !report.delegate_class.contains("RuntimeTestDelegate")
        || report.delegate_identity != delegate_identity
        || report.method_encoding != "Q24@0:8@16"
        || !matches!(
            report.method_encoding_source,
            TerminationMethodEncodingSource::ProtocolDescription
                | TerminationMethodEncodingSource::ValidatedAppleSiliconAbi
        )
        || !report.selector_was_absent
        || !report.selector_installed
        || !report.application_will_terminate_preserved
        || report.return_size != std::mem::size_of::<usize>()
        || report.pointer_width != 64
    {
        return Err(format!("invalid installation report: {report:?}").into());
    }
    if !delegate_protocol.respondsToSelector(sel!(applicationShouldTerminate:)) {
        return Err("injected selector is not observable on the original delegate".into());
    }
    if !delegate_protocol.respondsToSelector(sel!(applicationWillTerminate:)) {
        return Err("original applicationWillTerminate: disappeared after injection".into());
    }
    if !matches!(
        install_application_termination_bridge(|| {}),
        Err(TerminationBridgeError::AlreadyInstalled)
    ) {
        return Err("a repeated bridge installation was not explicitly rejected".into());
    }

    application.finishLaunching();
    // SAFETY: The selector is implemented above with one nullable object
    // argument, matching `performSelector:withObject:afterDelay:` exactly.
    unsafe {
        let _: () = msg_send![
            &*delegate,
            performSelector: sel!(requestNativeTermination:),
            withObject: Option::<&AnyObject>::None,
            afterDelay: 0.0_f64
        ];
        let _: () = msg_send![
            &*delegate,
            performSelector: sel!(requestNativeTermination:),
            withObject: Option::<&AnyObject>::None,
            afterDelay: 0.25_f64
        ];
    }
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(5));
        eprintln!("bounded runtime probe timed out before the native callback completed");
        std::process::exit(20);
    });

    application.run();
    Err("NSApplication event loop exited before the bridge completed".into())
}
