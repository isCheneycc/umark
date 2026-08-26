import CoreGraphics
import CoreFoundation
import Darwin
import Foundation
import ImageIO
import QuickLookUI
import UmarkBridge
import UniformTypeIdentifiers

private struct ProbeFailure: Error, CustomStringConvertible {
    let description: String
}

private struct ProbeSummary: Sendable {
    let markdownFixtures: Int
    let loadedImageTypes: Int
    let isolatedAttachmentFailures: Int
    let repeatedBridgeCalls: Int
}

private func require(_ condition: @autoclosure () -> Bool, _ message: String) throws {
    guard condition() else {
        throw ProbeFailure(description: message)
    }
}

private func payloadData(
    schemaVersion: UInt32 = 1,
    html: String = "<!doctype html><html><body>ok</body></html>",
    attachments: [[String: Any]] = []
) throws -> Data {
    try JSONSerialization.data(withJSONObject: [
        "schemaVersion": schemaVersion,
        "title": "Probe",
        "html": html,
        "attachments": attachments,
        "diagnostics": [],
        "truncated": false,
    ])
}

private func attachmentJSON(_ contentID: String, _ destination: String) -> [String: Any] {
    [
        "contentId": contentID,
        "destination": destination,
        "altText": "image",
        "mediaTypeHint": "image/png",
    ]
}

private func descriptor(_ contentID: String, _ destination: String) -> AttachmentDescriptor {
    AttachmentDescriptor(
        contentId: contentID,
        destination: destination,
        altText: "image",
        mediaTypeHint: nil
    )
}

private func verifyPayloadDecoder() throws {
    let valid = try QuickLookPayload.decode(
        payloadData(attachments: [attachmentJSON("umark-image-1", "assets/image.png")]),
        expectedSchema: 1
    )
    let validHTMLData = try valid.htmlData()
    try require(validHTMLData == Data(valid.html.utf8), "HTML Data was not exact UTF-8")

    do {
        _ = try QuickLookPayload.decode(payloadData(schemaVersion: 2), expectedSchema: 1)
        throw ProbeFailure(description: "unknown schema was accepted")
    } catch let error as QuickLookPayloadError {
        try require(error == .unsupportedSchema(2), "unknown schema returned the wrong error")
    }

    let duplicate = [
        attachmentJSON("umark-image-1", "assets/one.png"),
        attachmentJSON("umark-image-1", "assets/two.png"),
    ]
    do {
        _ = try QuickLookPayload.decode(payloadData(attachments: duplicate), expectedSchema: 1)
        throw ProbeFailure(description: "duplicate CID was accepted")
    } catch let error as QuickLookPayloadError {
        try require(error == .duplicateContentID, "duplicate CID returned the wrong error")
    }

    let oversizedHTML = String(
        repeating: "x",
        count: QuickLookLimits.maximumHTMLBytes + 1
    )
    do {
        _ = try QuickLookPayload.decode(payloadData(html: oversizedHTML), expectedSchema: 1)
        throw ProbeFailure(description: "oversized HTML was accepted")
    } catch let error as QuickLookPayloadError {
        guard case .htmlTooLarge = error else {
            throw ProbeFailure(description: "oversized HTML returned the wrong error")
        }
    }

    let tooMany = (1...QuickLookLimits.maximumAttachmentCount + 1).map {
        attachmentJSON("umark-image-\($0)", "assets/\($0).png")
    }
    do {
        _ = try QuickLookPayload.decode(payloadData(attachments: tooMany), expectedSchema: 1)
        throw ProbeFailure(description: "attachment count limit was not enforced")
    } catch let error as QuickLookPayloadError {
        guard case .tooManyAttachments = error else {
            throw ProbeFailure(description: "attachment count returned the wrong error")
        }
    }

    do {
        _ = try QuickLookPayload.decode(
            payloadData(attachments: [attachmentJSON("umark-image-1", "a\0b.png")]),
            expectedSchema: 1
        )
        throw ProbeFailure(description: "NUL destination was accepted")
    } catch let error as QuickLookPayloadError {
        try require(error == .invalidDestination, "NUL destination returned the wrong error")
    }
}

private func generateJPEG(from pngData: Data, destination: URL) throws {
    guard let source = CGImageSourceCreateWithData(pngData as CFData, nil),
          let image = CGImageSourceCreateImageAtIndex(source, 0, nil),
          let encoder = CGImageDestinationCreateWithURL(
              destination as CFURL,
              UTType.jpeg.identifier as CFString,
              1,
              nil
          )
    else {
        throw ProbeFailure(description: "could not prepare JPEG fixture")
    }
    CGImageDestinationAddImage(encoder, image, nil)
    try require(CGImageDestinationFinalize(encoder), "could not encode JPEG fixture")
}

private func appendUInt32(_ value: UInt32, to data: inout Data) {
    var bigEndian = value.bigEndian
    Swift.withUnsafeBytes(of: &bigEndian) { bytes in
        data.append(contentsOf: bytes)
    }
}

private func crc32(_ bytes: Data) -> UInt32 {
    var crc = UInt32.max
    for byte in bytes {
        crc ^= UInt32(byte)
        for _ in 0..<8 {
            let mask = UInt32.zero &- (crc & 1)
            crc = (crc >> 1) ^ (0xedb8_8320 & mask)
        }
    }
    return crc ^ UInt32.max
}

private func appendPNGChunk(type: String, body: Data, to data: inout Data) {
    appendUInt32(UInt32(body.count), to: &data)
    let typeData = Data(type.utf8)
    data.append(typeData)
    data.append(body)
    var crcInput = typeData
    crcInput.append(body)
    appendUInt32(crc32(crcInput), to: &data)
}

private func oversizedPixelPNG() -> Data {
    var data = Data([137, 80, 78, 71, 13, 10, 26, 10])
    var header = Data()
    appendUInt32(5_000, to: &header)
    appendUInt32(4_000, to: &header)
    header.append(contentsOf: [8, 6, 0, 0, 0])
    appendPNGChunk(type: "IHDR", body: header, to: &data)
    appendPNGChunk(type: "IEND", body: Data(), to: &data)
    return data
}

private func createAttachmentFixtures(repoRoot: URL, documentDirectory: URL) throws {
    let fileManager = FileManager.default
    let assets = documentDirectory.appendingPathComponent("assets", isDirectory: true)
    try fileManager.createDirectory(at: assets, withIntermediateDirectories: true)

    let sourcePNG = repoRoot
        .appendingPathComponent("resources/icons/umark/Umark.iconset/icon_16x16.png")
    let pngData = try Data(contentsOf: sourcePNG)
    try pngData.write(to: assets.appendingPathComponent("ordinary.png"), options: .atomic)
    try generateJPEG(from: pngData, destination: assets.appendingPathComponent("ordinary.jpg"))

    let staticWebP = "UklGRiIAAABXRUJQVlA4IBYAAAAwAQCdASoBAAEADsD+JaQAA3AAAAAA"
    let animatedWebP = "UklGRrIAAABXRUJQVlA4WAoAAAASAAAAAQAAAQAAQU5JTQYAAAD/////AABBTk1GNAAAAAAAAAAAAAEAAAEAAGQAAAJWUDhMGwAAAC8BQAAQD3Dr/Gfnvzz/nfoBD4UAAqCgieh/MABBTk1GSgAAAAAAAAAAAAEAAAEAAGQAAAJWUDhMMgAAAC8BQAAQHyAQSPwllwhgDYFA4k84SAALCYj/U2U6sWAyf5EY+6LohxOQDVCmCpuI/scO"
    guard let webPData = Data(base64Encoded: staticWebP),
          let animatedData = Data(base64Encoded: animatedWebP)
    else {
        throw ProbeFailure(description: "embedded WebP fixtures are invalid")
    }
    try webPData.write(to: assets.appendingPathComponent("ordinary.webp"), options: .atomic)
    try animatedData.write(to: assets.appendingPathComponent("animated.webp"), options: .atomic)
    try oversizedPixelPNG().write(
        to: assets.appendingPathComponent("too-many-pixels.png"),
        options: .atomic
    )
    let oversizedFile = assets.appendingPathComponent("too-large.png")
    try require(
        fileManager.createFile(atPath: oversizedFile.path, contents: Data()),
        "could not create oversized image fixture"
    )
    let oversizedHandle = try FileHandle(forWritingTo: oversizedFile)
    try oversizedHandle.truncate(
        atOffset: UInt64(QuickLookLimits.maximumImageBytes + 1)
    )
    try oversizedHandle.close()
    try fileManager.createDirectory(
        at: assets.appendingPathComponent("directory.png", isDirectory: true),
        withIntermediateDirectories: false
    )
}

private func verifyResolver(documentURL: URL, sandbox: URL) throws {
    let resolver = AttachmentResolver()
    _ = try resolver.resolve(
        descriptor("umark-image-1", "assets/ordinary.png"),
        relativeTo: documentURL
    )

    let rejected = [
        "../outside.png",
        "/tmp/absolute.png",
        "file:///tmp/image.png",
        "http://example.com/image.png",
        "https://example.com/image.png",
        "data:image/png;base64,AAAA",
        "umark-temp-asset://session/image",
    ]
    for destination in rejected {
        do {
            _ = try resolver.resolve(
                descriptor("umark-image-2", destination),
                relativeTo: documentURL
            )
            throw ProbeFailure(description: "unsafe destination was resolved")
        } catch is AttachmentResolutionError {
            // Expected fail-closed resolution.
        }
    }

    do {
        _ = try resolver.resolve(
            descriptor("umark-image-3", "assets/directory.png"),
            relativeTo: documentURL
        )
        throw ProbeFailure(description: "directory attachment was accepted")
    } catch let error as AttachmentResolutionError {
        try require(error == .notRegularFile, "directory returned the wrong resolution error")
    }

    let outsideDirectory = sandbox.appendingPathComponent("outside", isDirectory: true)
    try FileManager.default.createDirectory(at: outsideDirectory, withIntermediateDirectories: true)
    let outsideFile = outsideDirectory.appendingPathComponent("outside.png")
    try Data([1, 2, 3]).write(to: outsideFile)
    let finalLink = documentURL.deletingLastPathComponent()
        .appendingPathComponent("assets/final-link.png")
    try FileManager.default.createSymbolicLink(at: finalLink, withDestinationURL: outsideFile)
    do {
        _ = try resolver.resolve(
            descriptor("umark-image-4", "assets/final-link.png"),
            relativeTo: documentURL
        )
        throw ProbeFailure(description: "final attachment symlink was accepted")
    } catch let error as AttachmentResolutionError {
        try require(error == .symbolicLink, "final symlink returned the wrong error")
    }

    let directoryLink = documentURL.deletingLastPathComponent()
        .appendingPathComponent("assets/outside-link")
    try FileManager.default.createSymbolicLink(
        at: directoryLink,
        withDestinationURL: outsideDirectory
    )
    do {
        _ = try resolver.resolve(
            descriptor("umark-image-5", "assets/outside-link/outside.png"),
            relativeTo: documentURL
        )
        throw ProbeFailure(description: "intermediate symlink escape was accepted")
    } catch let error as AttachmentResolutionError {
        try require(
            error == .outsideDocumentDirectory,
            "intermediate symlink escape returned the wrong error"
        )
    }
}

private func verifyLoader(documentURL: URL) throws -> (types: Int, failures: Int) {
    let loader = AttachmentLoader()
    let ordinary = [
        descriptor("umark-image-1", "assets/ordinary.png"),
        descriptor("umark-image-2", "assets/ordinary.jpg"),
        descriptor("umark-image-3", "assets/ordinary.webp"),
    ]
    let ordinaryReport = loader.load(ordinary, relativeTo: documentURL)
    try require(ordinaryReport.attachments.count == 3, "PNG/JPEG/WebP did not all load")
    try require(ordinaryReport.failures.isEmpty, "ordinary images produced failures")
    try require(
        ordinaryReport.dispositions.values.allSatisfy { $0 == .loaded },
        "ordinary images did not receive loaded dispositions"
    )
    try require(
        ordinaryReport.attachments["umark-image-1"]?.contentType == .png,
        "PNG type was not detected"
    )
    try require(
        ordinaryReport.attachments["umark-image-2"]?.contentType == .jpeg,
        "JPEG type was not detected"
    )
    try require(
        ordinaryReport.attachments["umark-image-3"]?.contentType == .webP,
        "WebP type was not detected"
    )

    let duplicateFileReport = loader.load(
        [
            descriptor("umark-image-4", "assets/ordinary.png"),
            descriptor("umark-image-5", "assets/ordinary.png"),
        ],
        relativeTo: documentURL
    )
    let pngBytes = duplicateFileReport.attachments["umark-image-4"]?.data.count
    try require(
        duplicateFileReport.uniqueBytesLoaded == pngBytes,
        "canonical file data was not reused"
    )

    let isolated = loader.load(
        [
            descriptor("umark-image-6", "assets/ordinary.png"),
            descriptor("umark-image-7", "assets/missing.png"),
            descriptor("umark-image-8", "assets/animated.webp"),
            descriptor("umark-image-9", "assets/too-many-pixels.png"),
            descriptor("umark-image-10", "assets/too-large.png"),
        ],
        relativeTo: documentURL
    )
    try require(isolated.attachments.count == 1, "one failure discarded a successful image")
    try require(isolated.failures.count == 4, "isolated failure count was incorrect")
    try require(
        isolated.failures.contains { $0.reason == .animatedImage },
        "animated WebP was not rejected"
    )
    try require(
        isolated.failures.contains { $0.reason == .pixelLimitExceeded },
        "decoded pixel limit was not enforced"
    )
    try require(
        isolated.failures.contains { $0.reason == .missingOrNotRegular },
        "missing image was not isolated"
    )
    try require(
        isolated.failures.contains { $0.reason == .imageTooLarge },
        "single-image byte limit was not enforced"
    )

    var budget = AttachmentByteBudget()
    for _ in 0..<4 {
        try require(
            budget.reserve(QuickLookLimits.maximumImageBytes),
            "valid total byte reservation failed"
        )
    }
    try require(!budget.reserve(1), "total attachment byte limit was exceeded")
    return (ordinaryReport.attachments.count, isolated.failures.count)
}

private func verifyRustFixtures(repoRoot: URL, documentURL: URL) throws -> Int {
    let fixtureNames = [
        "commonmark.md",
        "gfm.md",
        "cjk.md",
        "emoji.md",
        "raw-html.md",
        "front-matter.md",
        "tables.md",
    ]
    for fixtureName in fixtureNames {
        let data = try Data(
            contentsOf: repoRoot.appendingPathComponent("resources/fixtures/\(fixtureName)")
        )
        let payload = try RustBridge.render(markdown: data, documentURL: documentURL)
        try require(payload.html.hasPrefix("<!doctype html>"), "fixture HTML prefix is invalid")
    }

    let localMarkdown = Data(
        "![png](assets/ordinary.png)\n![missing](assets/missing.png)".utf8
    )
    let localPayload = try RustBridge.render(markdown: localMarkdown, documentURL: documentURL)
    try require(localPayload.attachments.count == 2, "local/missing manifest count is wrong")
    let replyProduct = try QuickLookReplyFactory.makeReply(
        payload: localPayload,
        documentURL: documentURL
    )
    let replyHTML = String(decoding: replyProduct.htmlData, as: UTF8.self)
    try require(
        replyHTML.contains("src=\"cid:umark-image-1\""),
        "loaded image CID was removed from reply HTML"
    )
    try require(
        replyHTML.contains("Missing image")
            && !replyHTML.contains("src=\"cid:umark-image-2\""),
        "missing image did not become a safe placeholder"
    )
    try require(
        replyProduct.attachedContentIDs == ["umark-image-1"],
        "reply attachment CID dictionary is incorrect"
    )
    try require(replyProduct.attachmentFailures.count == 1, "missing image was not isolated")
    try require(
        replyProduct.attachmentDispositions["umark-image-1"] == .loaded
            && replyProduct.attachmentDispositions["umark-image-2"] == .missing,
        "reply attachment dispositions are incorrect"
    )
    try require(replyProduct.reply.stringEncoding == .utf8, "reply encoding is not UTF-8")
    try require(
        Set(replyProduct.reply.attachments.keys) == replyProduct.attachedContentIDs,
        "reply attachment keys differ from loaded CIDs"
    )

    let traversalPayload = try RustBridge.render(
        markdown: Data("![blocked](../outside.png)".utf8),
        documentURL: documentURL
    )
    try require(traversalPayload.attachments.isEmpty, "traversal entered Rust manifest")
    try require(!traversalPayload.diagnostics.isEmpty, "traversal fallback was silent")

    let tenMiB = Data(repeating: 0x61, count: 10 * 1024 * 1024)
    let largePayload = try RustBridge.render(markdown: tenMiB, documentURL: documentURL)
    try require(largePayload.truncated, "10 MiB preview did not report renderer truncation")

    do {
        _ = try RustBridge.render(markdown: Data([0xff]), documentURL: documentURL)
        throw ProbeFailure(description: "invalid UTF-8 reached the parser")
    } catch let error as RustBridgeError {
        guard case .ffi(let status, _) = error else {
            throw ProbeFailure(description: "invalid UTF-8 returned a non-FFI error")
        }
        try require(
            status == Int32(UMARK_FFI_STATUS_INVALID_UTF8.rawValue),
            "invalid UTF-8 returned the wrong status"
        )
    }
    return fixtureNames.count
}

private func verifyNonUTF8PathAndBufferLifetime() throws -> Int {
    var pathBytes = Array("/tmp/Umark-".utf8)
    pathBytes.append(0xff)
    pathBytes.append(contentsOf: Array(".md".utf8))
    let rawDocumentURL = pathBytes.withUnsafeBufferPointer { bytes -> CFURL? in
        guard let baseAddress = bytes.baseAddress else {
            return nil
        }
        return CFURLCreateFromFileSystemRepresentation(
            nil,
            baseAddress,
            bytes.count,
            false
        )
    }
    guard let documentURL = rawDocumentURL as URL? else {
        throw ProbeFailure(description: "could not construct non-UTF8 file URL")
    }
    let payload = try RustBridge.render(markdown: Data("body".utf8), documentURL: documentURL)
    try require(payload.title == "Document", "non-UTF8 path was decoded lossily")

    for _ in 0..<100 {
        _ = try RustBridge.render(markdown: Data("# Lifetime".utf8), documentURL: documentURL)
    }
    return 101
}

private func verifyErrorPage(sandbox: URL) throws {
    let data = QuickLookErrorPage.data(
        title: "</h1><script>alert(1)</script>",
        message: "unsafe & \"quoted\""
    )
    let html = String(decoding: data, as: UTF8.self)
    try require(!html.contains("<script>"), "error page did not escape a script tag")
    try require(html.contains("&lt;script&gt;"), "error page lost escaped text")
    try require(html.contains("unsafe &amp; &quot;quoted&quot;"), "error text escaping failed")
    try require(!html.contains("http://") && !html.contains("https://"), "error page has network URLs")

    let documentURL = sandbox.appendingPathComponent("private/folder/Document.md")
    let safePage = QuickLookErrorPage.data(
        documentURL: documentURL,
        error: RustBridgeError.ffi(status: 9, message: sandbox.path)
    )
    try require(
        !String(decoding: safePage, as: UTF8.self).contains(sandbox.path),
        "error page disclosed the full user directory"
    )
}

private func runProbe(repoRoot: URL) throws -> ProbeSummary {
    try require(!Thread.isMainThread, "Quick Look Core Probe I/O must run off the main thread")
    try verifyPayloadDecoder()

    let sandbox = FileManager.default.temporaryDirectory
        .appendingPathComponent("UmarkQuickLookCoreProbe-\(UUID().uuidString)", isDirectory: true)
    try FileManager.default.createDirectory(at: sandbox, withIntermediateDirectories: false)
    let documentDirectory = sandbox.appendingPathComponent("document", isDirectory: true)
    try FileManager.default.createDirectory(
        at: documentDirectory,
        withIntermediateDirectories: false
    )
    let documentURL = documentDirectory.appendingPathComponent("Document.md")
    try Data("# Probe".utf8).write(to: documentURL)
    try createAttachmentFixtures(repoRoot: repoRoot, documentDirectory: documentDirectory)

    try verifyResolver(documentURL: documentURL, sandbox: sandbox)
    let loader = try verifyLoader(documentURL: documentURL)
    let markdownFixtureCount = try verifyRustFixtures(
        repoRoot: repoRoot,
        documentURL: documentURL
    )
    let repeatedBridgeCalls = try verifyNonUTF8PathAndBufferLifetime()
    try verifyErrorPage(sandbox: sandbox)

    let summary = ProbeSummary(
        markdownFixtures: markdownFixtureCount,
        loadedImageTypes: loader.types,
        isolatedAttachmentFailures: loader.failures,
        repeatedBridgeCalls: repeatedBridgeCalls
    )
    try FileManager.default.removeItem(at: sandbox)
    return summary
}

@main
private struct QuickLookCoreProbeMain {
    static func main() async {
        do {
            guard CommandLine.arguments.count == 2 else {
                throw ProbeFailure(description: "expected repository root argument")
            }
            let repoRoot = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
            let summary = try await Task.detached {
                try runProbe(repoRoot: repoRoot)
            }.value
            print(
                "QLCoreF1 fixtures=\(summary.markdownFixtures) "
                    + "imageTypes=\(summary.loadedImageTypes) "
                    + "isolatedFailures=\(summary.isolatedAttachmentFailures) "
                    + "bridgeCalls=\(summary.repeatedBridgeCalls)"
            )
        } catch {
            FileHandle.standardError.write(Data("Quick Look Core Probe failed: \(error)\n".utf8))
            exit(EXIT_FAILURE)
        }
    }
}
