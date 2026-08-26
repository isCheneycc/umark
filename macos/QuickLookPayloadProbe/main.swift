import Foundation
import UmarkBridge

private struct ProbeFailure: Error, CustomStringConvertible {
    let description: String
}

private struct QuickLookPayload: Decodable {
    let schemaVersion: UInt32
    let title: String
    let html: String
    let attachments: [Attachment]
    let diagnostics: [Diagnostic]
    let truncated: Bool

    struct Attachment: Decodable {
        let contentId: String
        let destination: String
        let altText: String
        let mediaTypeHint: String?
    }

    struct Diagnostic: Decodable {
        let code: String
        let message: String
        let nodeId: UInt64?
    }
}

private func require(_ condition: @autoclosure () -> Bool, _ message: String) throws {
    guard condition() else {
        throw ProbeFailure(description: message)
    }
}

private func bufferData(_ buffer: UmarkBuffer) throws -> Data {
    if buffer.len == 0 {
        return Data()
    }
    guard let pointer = buffer.ptr else {
        throw ProbeFailure(description: "buffer has a non-zero length and a null pointer")
    }
    return Data(bytes: pointer, count: buffer.len)
}

private func render(markdown: Data, documentPath: Data) throws -> QuickLookPayload {
    var payload = UmarkBuffer(ptr: nil, len: 0)
    var error = UmarkBuffer(ptr: nil, len: 0)
    defer {
        umark_buffer_free(&payload)
        umark_buffer_free(&error)
    }

    let status = markdown.withUnsafeBytes { markdownBytes in
        documentPath.withUnsafeBytes { pathBytes in
            umark_render_quicklook(
                markdownBytes.baseAddress?.assumingMemoryBound(to: UInt8.self),
                markdownBytes.count,
                pathBytes.baseAddress?.assumingMemoryBound(to: UInt8.self),
                pathBytes.count,
                &payload,
                &error
            )
        }
    }
    let errorData = try bufferData(error)
    let errorText = String(decoding: errorData, as: UTF8.self)
    try require(
        status == Int32(UMARK_FFI_STATUS_OK.rawValue),
        "render status \(status), error: \(errorText)"
    )
    try require(errorData.isEmpty, "successful render returned an error buffer")

    let payloadData = try bufferData(payload)
    try require(String(data: payloadData, encoding: .utf8) != nil, "payload is not UTF-8")
    return try JSONDecoder().decode(QuickLookPayload.self, from: payloadData)
}

private func run() throws {
    let schemaVersion = umark_quicklook_schema_version()
    try require(schemaVersion == 1, "unexpected exported schema version \(schemaVersion)")

    let markdown = Data("# Probe\n\n![image](./assets/image.png)\n".utf8)
    let path = Data("/tmp/Probe.md".utf8)
    let payload = try render(markdown: markdown, documentPath: path)

    try require(payload.schemaVersion == schemaVersion, "JSON/exported schema mismatch")
    try require(payload.title == "Probe", "Markdown heading was not used as title")
    try require(payload.html.hasPrefix("<!doctype html>"), "HTML prefix is invalid")
    try require(payload.attachments.count == 1, "expected one attachment request")
    let attachment = payload.attachments[0]
    try require(attachment.contentId == "umark-image-1", "unexpected attachment CID")
    try require(attachment.destination == "./assets/image.png", "unexpected destination")
    try require(attachment.altText == "image", "unexpected alt text")
    try require(attachment.mediaTypeHint == "image/png", "unexpected media type hint")
    try require(
        payload.html.contains("src=\"cid:\(attachment.contentId)\""),
        "HTML and attachment CID do not match"
    )
    try require(payload.diagnostics.isEmpty, "probe produced unexpected diagnostics")
    try require(!payload.truncated, "probe payload was unexpectedly truncated")

    for iteration in 0..<100 {
        let repeated = try render(
            markdown: Data("# Repeat \(iteration)\n\n中文 😀".utf8),
            documentPath: path
        )
        try require(repeated.schemaVersion == schemaVersion, "repeated schema mismatch")
        try require(repeated.title == "Repeat \(iteration)", "repeated title mismatch")
        try require(repeated.attachments.isEmpty, "repeated payload leaked attachments")
    }
    print("QLPayloadF1")
}

do {
    try run()
} catch {
    FileHandle.standardError.write(Data("Quick Look Payload Probe failed: \(error)\n".utf8))
    exit(EXIT_FAILURE)
}
