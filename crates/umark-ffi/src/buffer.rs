use std::ptr;

/// An owned byte buffer transferred across the C ABI.
///
/// Buffers returned by this crate must be released with [`crate::umark_buffer_free`].
/// A null pointer with a zero length represents an empty buffer.
#[repr(C)]
#[derive(Debug)]
pub struct UmarkBuffer {
    pub ptr: *mut u8,
    pub len: usize,
}

impl UmarkBuffer {
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            ptr: ptr::null_mut(),
            len: 0,
        }
    }

    pub(crate) fn from_vec(bytes: Vec<u8>) -> Self {
        if bytes.is_empty() {
            return Self::empty();
        }

        let mut bytes = bytes.into_boxed_slice();
        let buffer = Self {
            ptr: bytes.as_mut_ptr(),
            len: bytes.len(),
        };
        std::mem::forget(bytes);
        buffer
    }

    /// Clear an output slot and release the allocation previously placed in it.
    ///
    /// The pointer must either be null or point to a writable [`UmarkBuffer`]. The
    /// contained allocation, when present, must have been created by [`Self::from_vec`].
    pub(crate) unsafe fn clear_and_free(buffer: *mut Self) {
        if buffer.is_null() {
            return;
        }

        // Clear the caller-visible value before releasing the allocation so a
        // subsequent call is a no-op, including during unwinding recovery.
        let owned = unsafe { ptr::replace(buffer, Self::empty()) };
        if owned.ptr.is_null() && owned.len == 0 {
            return;
        }
        if owned.ptr.is_null() || owned.len == 0 || owned.len > isize::MAX as usize {
            std::process::abort();
        }

        let allocation = ptr::slice_from_raw_parts_mut(owned.ptr, owned.len);
        unsafe {
            drop(Box::from_raw(allocation));
        }
    }
}

impl Default for UmarkBuffer {
    fn default() -> Self {
        Self::empty()
    }
}
