import Foundation
import UmarkBridge

struct RustBridge {
    static func render(markdown: Data, documentURL: URL) throws -> QuickLookPayload {
        let abiVersion = umark_ffi_version()
        guard abiVersion == QuickLookLimits.abiVersion else {
            throw RustBridgeError.incompatibleABI(
                actual: abiVersion,
                expected: QuickLookLimits.abiVersion
            )
        }
        let schemaVersion = umark_quicklook_schema_version()
        guard schemaVersion == QuickLookLimits.schemaVersion else {
            throw RustBridgeError.incompatibleSchema(
                actual: schemaVersion,
                expected: QuickLookLimits.schemaVersion
            )
        }
        guard markdown.count <= QuickLookLimits.maximumMarkdownBytes else {
            throw RustBridgeError.markdownTooLarge(
                actual: markdown.count,
                maximum: QuickLookLimits.maximumMarkdownBytes
            )
        }

        var payload = UmarkBuffer(ptr: nil, len: 0)
        var error = UmarkBuffer(ptr: nil, len: 0)
        defer {
            umark_buffer_free(&payload)
            umark_buffer_free(&error)
        }

        let status: Int32 = try documentURL.withUnsafeFileSystemRepresentation { pathPointer in
            guard let pathPointer else {
                throw RustBridgeError.invalidDocumentPath
            }
            let pathLength = fileSystemRepresentationLength(pathPointer)
            guard pathLength > 0 else {
                throw RustBridgeError.invalidDocumentPath
            }

            return markdown.withUnsafeBytes { markdownBytes in
                umark_render_quicklook(
                    markdownBytes.baseAddress?.assumingMemoryBound(to: UInt8.self),
                    markdownBytes.count,
                    UnsafeRawPointer(pathPointer).assumingMemoryBound(to: UInt8.self),
                    pathLength,
                    &payload,
                    &error
                )
            }
        }

        let errorData = try copyRustBuffer(error)
        guard status == Int32(UMARK_FFI_STATUS_OK.rawValue) else {
            throw RustBridgeError.ffi(
                status: status,
                message: String(decoding: errorData, as: UTF8.self)
            )
        }
        guard errorData.isEmpty else {
            throw RustBridgeError.invalidRustBuffer
        }

        let payloadData = try copyRustBuffer(payload)
        return try QuickLookPayload.decode(payloadData, expectedSchema: schemaVersion)
    }

    private static func fileSystemRepresentationLength(_ pointer: UnsafePointer<CChar>) -> Int {
        var length = 0
        while pointer[length] != 0 {
            length += 1
        }
        return length
    }

    private static func copyRustBuffer(_ buffer: UmarkBuffer) throws -> Data {
        if buffer.len == 0 {
            guard buffer.ptr == nil else {
                throw RustBridgeError.invalidRustBuffer
            }
            return Data()
        }
        guard let pointer = buffer.ptr else {
            throw RustBridgeError.invalidRustBuffer
        }
        return Data(bytes: pointer, count: buffer.len)
    }
}
