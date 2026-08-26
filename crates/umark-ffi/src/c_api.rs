use std::panic::{AssertUnwindSafe, catch_unwind};
use std::{ptr, slice, str};

use crate::buffer::UmarkBuffer;
use crate::error::{FfiError, UmarkFfiStatus};
use crate::quicklook_payload::{UMARK_QUICKLOOK_SCHEMA_VERSION, render_payload};
use umark_render_html::quicklook::MAX_QUICKLOOK_MARKDOWN_BYTES;

pub const UMARK_FFI_VERSION: u32 = 1;

/// Return the version of the Umark C ABI.
#[unsafe(no_mangle)]
pub extern "C" fn umark_ffi_version() -> u32 {
    catch_unwind(|| UMARK_FFI_VERSION).map_or(0, std::convert::identity)
}

/// Return the schema version emitted by [`umark_render_quicklook`].
#[unsafe(no_mangle)]
pub extern "C" fn umark_quicklook_schema_version() -> u32 {
    catch_unwind(|| UMARK_QUICKLOOK_SCHEMA_VERSION).map_or(0, std::convert::identity)
}

/// Validate UTF-8 input and return an exact owned copy of its bytes.
///
/// # Safety
///
/// When `input_len` is non-zero, `input_ptr` must point to `input_len` readable
/// bytes for the duration of the call, and that byte range must not overlap
/// either output object's storage. Null output pointers and outputs that alias
/// at the exact same address return stable error statuses. Every non-null
/// output must point to a writable `UmarkBuffer` initialized to
/// [`UmarkBuffer::empty`]; any other initial state aborts rather than leaking or
/// overwriting an allocation. Distinct output objects must not overlap in
/// memory.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn umark_ffi_probe_roundtrip(
    input_ptr: *const u8,
    input_len: usize,
    out_payload: *mut UmarkBuffer,
    out_error: *mut UmarkBuffer,
) -> i32 {
    run_ffi_boundary(out_payload, out_error, || unsafe {
        probe_roundtrip_impl(input_ptr, input_len, out_payload, out_error)
    })
}

/// Parse Markdown and return a versioned Quick Look JSON payload.
///
/// The document path is used only to derive a bounded display title when the
/// Markdown has no heading. This function never opens that path or reads image
/// attachments.
///
/// # Safety
///
/// Pointer/length pairs must describe readable storage for the duration of the
/// call. `markdown_ptr` may be null only when `markdown_len` is zero;
/// `document_path_ptr` must be non-null and `document_path_len` non-zero.
/// Neither byte range may overlap either output object. Both output objects
/// must be distinct, writable, and initialized to [`UmarkBuffer::empty`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn umark_render_quicklook(
    markdown_ptr: *const u8,
    markdown_len: usize,
    document_path_ptr: *const u8,
    document_path_len: usize,
    out_payload: *mut UmarkBuffer,
    out_error: *mut UmarkBuffer,
) -> i32 {
    run_ffi_boundary(out_payload, out_error, || unsafe {
        render_quicklook_impl(
            markdown_ptr,
            markdown_len,
            document_path_ptr,
            document_path_len,
            out_payload,
            out_error,
        )
    })
}

/// Release a buffer returned by the Umark C ABI and reset it to `{ NULL, 0 }`.
///
/// Passing null or a buffer already reset by this function is safe.
///
/// # Safety
///
/// `buffer` must be null or point to a writable `UmarkBuffer`. Any non-empty
/// allocation stored in it must have been returned by this crate and not freed
/// by another owner.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn umark_buffer_free(buffer: *mut UmarkBuffer) {
    if catch_unwind(AssertUnwindSafe(|| unsafe {
        UmarkBuffer::clear_and_free(buffer);
    }))
    .is_err()
    {
        std::process::abort();
    }
}

fn run_ffi_boundary(
    out_payload: *mut UmarkBuffer,
    out_error: *mut UmarkBuffer,
    operation: impl FnOnce() -> i32,
) -> i32 {
    match catch_unwind(AssertUnwindSafe(operation)) {
        Ok(status) => status,
        Err(_) => {
            // Recovery is also guarded so no unwind can cross the C ABI. If
            // recovery itself is broken, abort instead of reporting a false
            // successful recovery or silently dropping the second panic.
            if catch_unwind(AssertUnwindSafe(|| unsafe {
                write_panic_outputs(out_payload, out_error);
            }))
            .is_err()
            {
                std::process::abort();
            }
            UmarkFfiStatus::Panic.code()
        }
    }
}

unsafe fn probe_roundtrip_impl(
    input_ptr: *const u8,
    input_len: usize,
    out_payload: *mut UmarkBuffer,
    out_error: *mut UmarkBuffer,
) -> i32 {
    if let Err(status) = unsafe { prepare_outputs(out_payload, out_error) } {
        return status;
    }

    let input = match unsafe { validated_input(input_ptr, input_len) } {
        Ok(input) => input,
        Err(error) => return unsafe { write_error(out_error, error) },
    };

    unsafe {
        out_payload.write(UmarkBuffer::from_vec(input.to_vec()));
    }
    UmarkFfiStatus::Ok.code()
}

#[allow(
    clippy::too_many_arguments,
    reason = "the C ABI supplies two pointer/length pairs and two owned outputs"
)]
unsafe fn render_quicklook_impl(
    markdown_ptr: *const u8,
    markdown_len: usize,
    document_path_ptr: *const u8,
    document_path_len: usize,
    out_payload: *mut UmarkBuffer,
    out_error: *mut UmarkBuffer,
) -> i32 {
    if let Err(status) = unsafe { prepare_outputs(out_payload, out_error) } {
        return status;
    }

    let markdown = match unsafe { validated_quicklook_markdown(markdown_ptr, markdown_len) } {
        Ok(markdown) => markdown,
        Err(error) => return unsafe { write_error(out_error, error) },
    };
    let document_path =
        match unsafe { validated_document_path(document_path_ptr, document_path_len) } {
            Ok(document_path) => document_path,
            Err(error) => return unsafe { write_error(out_error, error) },
        };

    let payload = match render_payload(markdown, document_path) {
        Ok(payload) => payload,
        Err(error) => return unsafe { write_error(out_error, error) },
    };
    unsafe {
        out_payload.write(UmarkBuffer::from_vec(payload));
    }
    UmarkFfiStatus::Ok.code()
}

unsafe fn prepare_outputs(
    out_payload: *mut UmarkBuffer,
    out_error: *mut UmarkBuffer,
) -> Result<(), i32> {
    if out_payload.is_null() {
        if !out_error.is_null() {
            unsafe {
                require_empty_output(out_error);
                write_error(out_error, FfiError::null_out_payload());
            }
        }
        return Err(UmarkFfiStatus::NullOutPayload.code());
    }

    unsafe {
        require_empty_output(out_payload);
    }

    if out_error.is_null() {
        return Err(UmarkFfiStatus::NullOutError.code());
    }
    if ptr::eq(out_payload, out_error) {
        return Err(unsafe { write_error(out_error, FfiError::aliased_outputs()) });
    }

    unsafe {
        require_empty_output(out_error);
    }
    Ok(())
}

unsafe fn require_empty_output(output: *const UmarkBuffer) {
    let output = unsafe { &*output };
    if !output.ptr.is_null() || output.len != 0 {
        std::process::abort();
    }
}

unsafe fn validated_input<'a>(
    input_ptr: *const u8,
    input_len: usize,
) -> Result<&'a [u8], FfiError> {
    if input_len == 0 {
        return Ok(&[]);
    }
    if input_ptr.is_null() {
        return Err(FfiError::null_input());
    }
    if input_len > isize::MAX as usize {
        return Err(FfiError::invalid_length(input_len));
    }

    let input = unsafe { slice::from_raw_parts(input_ptr, input_len) };
    if let Err(error) = str::from_utf8(input) {
        return Err(FfiError::invalid_utf8(error));
    }
    Ok(input)
}

unsafe fn validated_quicklook_markdown<'a>(
    markdown_ptr: *const u8,
    markdown_len: usize,
) -> Result<&'a str, FfiError> {
    if markdown_len != 0 && markdown_ptr.is_null() {
        return Err(FfiError::null_input());
    }
    if markdown_len > MAX_QUICKLOOK_MARKDOWN_BYTES {
        return Err(FfiError::quicklook_input_too_large(
            markdown_len,
            MAX_QUICKLOOK_MARKDOWN_BYTES,
        ));
    }
    if markdown_len == 0 {
        return Ok("");
    }
    if markdown_len > isize::MAX as usize {
        return Err(FfiError::invalid_length(markdown_len));
    }

    let markdown = unsafe { slice::from_raw_parts(markdown_ptr, markdown_len) };
    str::from_utf8(markdown).map_err(FfiError::invalid_utf8)
}

unsafe fn validated_document_path<'a>(
    document_path_ptr: *const u8,
    document_path_len: usize,
) -> Result<&'a [u8], FfiError> {
    if document_path_len == 0 {
        return Err(FfiError::invalid_document_path(
            "document path must not be empty",
        ));
    }
    if document_path_ptr.is_null() {
        return Err(FfiError::invalid_document_path(
            "document_path_ptr must not be null",
        ));
    }
    if document_path_len > isize::MAX as usize {
        return Err(FfiError::invalid_length(document_path_len));
    }

    let document_path = unsafe { slice::from_raw_parts(document_path_ptr, document_path_len) };
    if document_path.contains(&0) {
        return Err(FfiError::invalid_document_path(
            "document path must not contain NUL bytes",
        ));
    }
    Ok(document_path)
}

unsafe fn write_error(out_error: *mut UmarkBuffer, error: FfiError) -> i32 {
    let status = error.status.code();
    unsafe {
        out_error.write(UmarkBuffer::from_vec(error.message.into_bytes()));
    }
    status
}

unsafe fn write_panic_outputs(out_payload: *mut UmarkBuffer, out_error: *mut UmarkBuffer) {
    if !out_payload.is_null() {
        unsafe {
            UmarkBuffer::clear_and_free(out_payload);
        }
    }

    if out_error.is_null() || ptr::eq(out_payload, out_error) {
        return;
    }

    unsafe {
        UmarkBuffer::clear_and_free(out_error);
        out_error.write(UmarkBuffer::from_vec(
            b"panic caught at the Umark Rust FFI boundary".to_vec(),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::NonNull;

    fn probe(input: &[u8]) -> (i32, UmarkBuffer, UmarkBuffer) {
        let mut payload = UmarkBuffer::empty();
        let mut error = UmarkBuffer::empty();
        let status = unsafe {
            umark_ffi_probe_roundtrip(input.as_ptr(), input.len(), &mut payload, &mut error)
        };
        (status, payload, error)
    }

    fn buffer_bytes(buffer: &UmarkBuffer) -> &[u8] {
        if buffer.len == 0 {
            assert!(buffer.ptr.is_null());
            return &[];
        }
        assert!(!buffer.ptr.is_null());
        unsafe { slice::from_raw_parts(buffer.ptr, buffer.len) }
    }

    fn free(buffer: &mut UmarkBuffer) {
        unsafe {
            umark_buffer_free(buffer);
        }
    }

    fn assert_roundtrip(input: &[u8]) {
        let (status, mut payload, mut error) = probe(input);
        assert_eq!(status, UmarkFfiStatus::Ok.code());
        assert_eq!(buffer_bytes(&payload), input);
        assert!(buffer_bytes(&error).is_empty());
        free(&mut payload);
        free(&mut error);
    }

    #[test]
    fn exposes_version_one() {
        assert_eq!(umark_ffi_version(), UMARK_FFI_VERSION);
        assert_eq!(UMARK_FFI_VERSION, 1);
    }

    #[test]
    fn buffer_has_the_expected_c_layout() {
        assert_eq!(
            std::mem::size_of::<UmarkBuffer>(),
            std::mem::size_of::<*mut u8>() + std::mem::size_of::<usize>()
        );
        assert_eq!(
            std::mem::align_of::<UmarkBuffer>(),
            std::mem::align_of::<usize>()
        );
        assert_eq!(std::mem::offset_of!(UmarkBuffer, ptr), 0);
        assert_eq!(
            std::mem::offset_of!(UmarkBuffer, len),
            std::mem::size_of::<*mut u8>()
        );
    }

    #[test]
    fn roundtrips_ascii() {
        assert_roundtrip(b"Umark FFI");
    }

    #[test]
    fn roundtrips_chinese() {
        assert_roundtrip("你好，Umark".as_bytes());
    }

    #[test]
    fn roundtrips_emoji() {
        assert_roundtrip("Rust 🦀 Swift 🚀".as_bytes());
    }

    #[test]
    fn roundtrips_embedded_nul() {
        assert_roundtrip(b"a\0b");
    }

    #[test]
    fn accepts_null_pointer_for_empty_input() {
        let mut payload = UmarkBuffer::empty();
        let mut error = UmarkBuffer::empty();
        let status = unsafe { umark_ffi_probe_roundtrip(ptr::null(), 0, &mut payload, &mut error) };

        assert_eq!(status, UmarkFfiStatus::Ok.code());
        assert!(payload.ptr.is_null());
        assert_eq!(payload.len, 0);
        assert!(error.ptr.is_null());
        assert_eq!(error.len, 0);
        free(&mut payload);
        free(&mut error);
    }

    #[test]
    fn rejects_null_pointer_for_non_empty_input() {
        let mut payload = UmarkBuffer::empty();
        let mut error = UmarkBuffer::empty();
        let status = unsafe { umark_ffi_probe_roundtrip(ptr::null(), 1, &mut payload, &mut error) };

        assert_eq!(status, UmarkFfiStatus::NullInput.code());
        assert!(buffer_bytes(&payload).is_empty());
        assert_eq!(
            buffer_bytes(&error),
            b"input_ptr must not be null when input_len is non-zero"
        );
        free(&mut payload);
        free(&mut error);
    }

    #[test]
    fn rejects_lengths_that_cannot_form_a_rust_slice() {
        let mut payload = UmarkBuffer::empty();
        let mut error = UmarkBuffer::empty();
        let invalid_length = (isize::MAX as usize).saturating_add(1);
        let status = unsafe {
            umark_ffi_probe_roundtrip(
                NonNull::<u8>::dangling().as_ptr(),
                invalid_length,
                &mut payload,
                &mut error,
            )
        };

        assert_eq!(status, UmarkFfiStatus::InvalidLength.code());
        assert!(buffer_bytes(&payload).is_empty());
        assert!(buffer_bytes(&error).starts_with(b"input_len "));
        free(&mut payload);
        free(&mut error);
    }

    #[test]
    fn rejects_invalid_utf8_with_byte_offset() {
        let input = [b'a', 0xff, b'b'];
        let (status, mut payload, mut error) = probe(&input);

        assert_eq!(status, UmarkFfiStatus::InvalidUtf8.code());
        assert!(buffer_bytes(&payload).is_empty());
        assert_eq!(
            buffer_bytes(&error),
            b"input is not valid UTF-8 at byte 1 (invalid sequence length 1)"
        );
        free(&mut payload);
        free(&mut error);
    }

    #[test]
    fn rejects_null_payload_output_and_populates_error() {
        let mut error = UmarkBuffer::empty();
        let status =
            unsafe { umark_ffi_probe_roundtrip(b"input".as_ptr(), 5, ptr::null_mut(), &mut error) };

        assert_eq!(status, UmarkFfiStatus::NullOutPayload.code());
        assert_eq!(buffer_bytes(&error), b"out_payload must not be null");
        free(&mut error);
    }

    #[test]
    fn rejects_null_error_output_and_leaves_payload_empty() {
        let mut payload = UmarkBuffer::empty();
        let status = unsafe {
            umark_ffi_probe_roundtrip(b"input".as_ptr(), 5, &mut payload, ptr::null_mut())
        };

        assert_eq!(status, UmarkFfiStatus::NullOutError.code());
        assert!(payload.ptr.is_null());
        assert_eq!(payload.len, 0);
        free(&mut payload);
    }

    #[test]
    fn rejects_aliased_outputs() {
        let mut output = UmarkBuffer::empty();
        let status =
            unsafe { umark_ffi_probe_roundtrip(b"input".as_ptr(), 5, &mut output, &mut output) };

        assert_eq!(status, UmarkFfiStatus::AliasedOutputs.code());
        assert_eq!(
            buffer_bytes(&output),
            b"out_payload and out_error must point to distinct UmarkBuffer values"
        );
        free(&mut output);
    }

    #[test]
    fn both_null_outputs_return_a_stable_status() {
        let status = unsafe {
            umark_ffi_probe_roundtrip(b"input".as_ptr(), 5, ptr::null_mut(), ptr::null_mut())
        };
        assert_eq!(status, UmarkFfiStatus::NullOutPayload.code());
    }

    #[test]
    fn free_clears_buffer_and_is_repeatable() {
        let (status, mut payload, mut error) = probe(b"owned bytes");
        assert_eq!(status, UmarkFfiStatus::Ok.code());
        assert!(!payload.ptr.is_null());

        free(&mut payload);
        assert!(payload.ptr.is_null());
        assert_eq!(payload.len, 0);
        free(&mut payload);
        assert!(payload.ptr.is_null());
        assert_eq!(payload.len, 0);
        free(&mut error);
    }

    #[test]
    fn free_accepts_null_buffer_pointer() {
        unsafe {
            umark_buffer_free(ptr::null_mut());
        }
    }

    #[test]
    fn catches_panics_and_returns_an_owned_diagnostic() {
        let mut payload = UmarkBuffer::from_vec(b"partial payload".to_vec());
        let mut error = UmarkBuffer::from_vec(b"partial error".to_vec());
        let status = run_ffi_boundary(&mut payload, &mut error, || {
            panic!("simulated panic inside FFI operation");
        });

        assert_eq!(status, UmarkFfiStatus::Panic.code());
        assert!(buffer_bytes(&payload).is_empty());
        assert_eq!(
            buffer_bytes(&error),
            b"panic caught at the Umark Rust FFI boundary"
        );
        free(&mut payload);
        free(&mut error);
    }
}
