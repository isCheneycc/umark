import Foundation
import UmarkBridge

private struct ProbeFailure: Error, CustomStringConvertible {
    let description: String
}

private func statusCode(_ status: UmarkFfiStatus) -> Int32 {
    Int32(status.rawValue)
}

private func bufferBytes(_ buffer: UmarkBuffer) throws -> [UInt8] {
    if buffer.len == 0 {
        return []
    }

    guard let pointer = buffer.ptr else {
        throw ProbeFailure(description: "buffer has a non-zero length and a null pointer")
    }

    return Array(UnsafeBufferPointer(start: pointer, count: buffer.len))
}

private func callProbe(_ input: [UInt8]) throws -> (status: Int32, payload: [UInt8], error: [UInt8]) {
    var payload = UmarkBuffer(ptr: nil, len: 0)
    var error = UmarkBuffer(ptr: nil, len: 0)

    defer {
        umark_buffer_free(&payload)
        umark_buffer_free(&error)
    }

    let status = input.withUnsafeBytes { rawBuffer in
        umark_ffi_probe_roundtrip(
            rawBuffer.baseAddress?.assumingMemoryBound(to: UInt8.self),
            rawBuffer.count,
            &payload,
            &error
        )
    }

    return try (status, bufferBytes(payload), bufferBytes(error))
}

private func require(_ condition: @autoclosure () -> Bool, _ message: String) throws {
    guard condition() else {
        throw ProbeFailure(description: message)
    }
}

private func verifyRoundtrip(name: String, bytes: [UInt8]) throws {
    let result = try callProbe(bytes)
    let errorText = String(decoding: result.error, as: UTF8.self)

    try require(
        result.status == statusCode(UMARK_FFI_STATUS_OK),
        "\(name): status \(result.status), error: \(errorText)"
    )
    try require(result.payload == bytes, "\(name): payload did not round-trip byte-for-byte")
    try require(result.error.isEmpty, "\(name): success unexpectedly returned an error payload")
}

private func verifyInvalidUTF8() throws {
    let result = try callProbe([0xF0, 0x28, 0x8C, 0x28])

    try require(
        result.status == statusCode(UMARK_FFI_STATUS_INVALID_UTF8),
        "invalid UTF-8: unexpected status \(result.status)"
    )
    try require(result.payload.isEmpty, "invalid UTF-8: payload must remain empty")
    try require(!result.error.isEmpty, "invalid UTF-8: expected an error payload")
    try require(
        String(bytes: result.error, encoding: .utf8) != nil,
        "invalid UTF-8: error payload was not valid UTF-8"
    )
}

private func verifyNullInput() throws {
    var payload = UmarkBuffer(ptr: nil, len: 0)
    var error = UmarkBuffer(ptr: nil, len: 0)

    defer {
        umark_buffer_free(&payload)
        umark_buffer_free(&error)
    }

    let status = umark_ffi_probe_roundtrip(nil, 1, &payload, &error)
    let errorBytes = try bufferBytes(error)

    try require(
        status == statusCode(UMARK_FFI_STATUS_NULL_INPUT),
        "null input: unexpected status \(status)"
    )
    try require(payload.ptr == nil && payload.len == 0, "null input: payload must remain empty")
    try require(!errorBytes.isEmpty, "null input: expected an error payload")
    try require(
        String(bytes: errorBytes, encoding: .utf8) != nil,
        "null input: error payload was not valid UTF-8"
    )
}

private func verifyRepeatedFree() throws {
    var payload = UmarkBuffer(ptr: nil, len: 0)
    var error = UmarkBuffer(ptr: nil, len: 0)
    let input = Array("free me".utf8)
    let status = input.withUnsafeBytes { rawBuffer in
        umark_ffi_probe_roundtrip(
            rawBuffer.baseAddress?.assumingMemoryBound(to: UInt8.self),
            rawBuffer.count,
            &payload,
            &error
        )
    }

    defer {
        umark_buffer_free(&payload)
        umark_buffer_free(&error)
    }

    try require(status == statusCode(UMARK_FFI_STATUS_OK), "repeated free setup failed")
    umark_buffer_free(&payload)
    try require(payload.ptr == nil && payload.len == 0, "first free did not clear the buffer")
    umark_buffer_free(&payload)
    try require(payload.ptr == nil && payload.len == 0, "second free changed the cleared buffer")
}

private func run() throws {
    try require(umark_ffi_version() == UMARK_FFI_ABI_VERSION, "unexpected FFI version")
    try verifyRoundtrip(name: "ASCII", bytes: Array("Umark".utf8))
    try verifyRoundtrip(name: "Chinese", bytes: Array("中文".utf8))
    try verifyRoundtrip(name: "Emoji", bytes: Array("😀👨‍👩‍👧‍👦".utf8))
    try verifyRoundtrip(name: "embedded NUL", bytes: [0x61, 0x00, 0x62])
    try verifyRoundtrip(name: "empty input", bytes: [])
    try verifyInvalidUTF8()
    try verifyNullInput()
    try verifyRepeatedFree()
    print("F1")
}

do {
    try run()
} catch {
    let message = Data("FFI Spike failed: \(error)\n".utf8)
    FileHandle.standardError.write(message)
    exit(EXIT_FAILURE)
}
