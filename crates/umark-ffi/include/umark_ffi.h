#ifndef UMARK_FFI_H
#define UMARK_FFI_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define UMARK_FFI_ABI_VERSION 1U

typedef struct UmarkBuffer {
    uint8_t *ptr;
    size_t len;
} UmarkBuffer;

typedef enum UmarkFfiStatus {
    UMARK_FFI_STATUS_OK = 0,
    UMARK_FFI_STATUS_NULL_INPUT = 1,
    UMARK_FFI_STATUS_INVALID_LENGTH = 2,
    UMARK_FFI_STATUS_INVALID_UTF8 = 3,
    UMARK_FFI_STATUS_NULL_OUT_PAYLOAD = 4,
    UMARK_FFI_STATUS_NULL_OUT_ERROR = 5,
    UMARK_FFI_STATUS_ALIASED_OUTPUTS = 6,
    UMARK_FFI_STATUS_PANIC = 255
} UmarkFfiStatus;

/** Return UMARK_FFI_ABI_VERSION. A zero return indicates a caught panic. */
uint32_t umark_ffi_version(void);

/**
 * Validate UTF-8 input and return an exact Rust-owned copy in out_payload.
 *
 * This API uses pointer + length pairs and does not interpret NUL as a
 * terminator. input_ptr may be NULL only when input_len is zero. For non-empty
 * input it must remain readable for input_len bytes until the call returns,
 * and that byte range must not overlap either output UmarkBuffer object.
 *
 * NULL output pointers and outputs that alias at the exact same address return
 * stable error statuses. Every non-NULL output must point to a writable buffer
 * initialized to { NULL, 0 }; distinct output objects must not overlap in
 * memory. Passing any initial output other than { NULL, 0 } aborts rather than
 * silently leaking or overwriting its allocation.
 * On success, out_payload owns the copied bytes and out_error is empty. On
 * failure, out_payload is empty and out_error contains an owned UTF-8 diagnostic
 * whenever out_error itself is valid. Return values are UmarkFfiStatus codes.
 *
 * Release every non-empty returned buffer with umark_buffer_free.
 */
int32_t umark_ffi_probe_roundtrip(
    const uint8_t *input_ptr,
    size_t input_len,
    UmarkBuffer *out_payload,
    UmarkBuffer *out_error
);

/**
 * Release a Rust-owned buffer and reset it to { NULL, 0 }.
 *
 * buffer may be NULL. Calling this function repeatedly on the same reset
 * UmarkBuffer is safe. Do not pass copied aliases of an allocated UmarkBuffer.
 * A shape-invalid non-empty buffer or an internal unwind aborts the process
 * rather than silently leaking memory or unwinding across the ABI.
 */
void umark_buffer_free(UmarkBuffer *buffer);

#ifdef __cplusplus
}
#endif

#endif
