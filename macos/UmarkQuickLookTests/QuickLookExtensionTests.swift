import Darwin
import Foundation
import UniformTypeIdentifiers
import XCTest

private final class ResultBox<Value>: @unchecked Sendable {
    private let lock = NSLock()
    private var value: Value?

    func store(_ newValue: Value) {
        lock.lock()
        precondition(value == nil, "test result stored more than once")
        value = newValue
        lock.unlock()
    }

    func take() -> Value {
        lock.lock()
        defer { lock.unlock() }
        guard let value else {
            preconditionFailure("test result was not stored")
        }
        return value
    }
}

final class QuickLookExtensionTests: XCTestCase {
    func testSystemMarkdownIdentifierIsSpecific() throws {
        let markdown = try XCTUnwrap(UTType(filenameExtension: "md", conformingTo: .plainText))
        XCTAssertEqual(markdown.identifier, "net.daringfireball.markdown")
        XCTAssertNotEqual(markdown, .plainText)
    }

    func testReaderAcceptsExactTenMiBAndRejectsOneByteMore() throws {
        let sandbox = try makeSandbox()
        defer { XCTAssertNoThrow(try FileManager.default.removeItem(at: sandbox)) }
        let exact = sandbox.appendingPathComponent("exact.md")
        let over = sandbox.appendingPathComponent("over.md")
        try Data(count: QuickLookLimits.maximumMarkdownBytes).write(to: exact)
        try Data(count: QuickLookLimits.maximumMarkdownBytes + 1).write(to: over)

        let result = ResultBox<Result<(Int, MarkdownFileReadError), Error>>()
        let completed = expectation(description: "bounded background read")
        DispatchQueue.global(qos: .userInitiated).async {
            do {
                let exactCount = try MarkdownFileReader().read(exact).count
                do {
                    _ = try MarkdownFileReader().read(over)
                    result.store(.failure(MarkdownFileReadError.unreadable))
                } catch let error as MarkdownFileReadError {
                    result.store(.success((exactCount, error)))
                }
            } catch {
                result.store(.failure(error))
            }
            completed.fulfill()
        }
        wait(for: [completed], timeout: 10)

        let value = try result.take().get()
        XCTAssertEqual(value.0, QuickLookLimits.maximumMarkdownBytes)
        XCTAssertEqual(
            value.1,
            .tooLarge(
                actual: QuickLookLimits.maximumMarkdownBytes + 1,
                maximum: QuickLookLimits.maximumMarkdownBytes
            )
        )
    }

    func testReaderRejectsSymlink() throws {
        let sandbox = try makeSandbox()
        defer { XCTAssertNoThrow(try FileManager.default.removeItem(at: sandbox)) }
        let target = sandbox.appendingPathComponent("target.md")
        let link = sandbox.appendingPathComponent("link.md")
        try Data("safe".utf8).write(to: target)
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: target)

        let result = backgroundResult { try MarkdownFileReader().read(link) }
        XCTAssertThrowsError(try result.get()) { error in
            XCTAssertEqual(error as? MarkdownFileReadError, .symbolicLink)
        }
    }

    func testBridgeAndDataReplyRenderOnBackgroundQueue() throws {
        let fixture = repositoryRoot().appendingPathComponent("resources/fixtures/gfm.md")
        let result = backgroundResult {
            let markdown = try MarkdownFileReader().read(fixture)
            let payload = try RustBridge.render(markdown: markdown, documentURL: fixture)
            return try QuickLookReplyFactory.makeReply(payload: payload, documentURL: fixture)
        }
        let product = try result.get()
        XCTAssertTrue(product.htmlData.starts(with: Data("<!doctype html>".utf8)))
        XCTAssertEqual(product.reply.stringEncoding, .utf8)
    }

    func testRemoteImageNeverCreatesAttachment() throws {
        let sandbox = try makeSandbox()
        defer { XCTAssertNoThrow(try FileManager.default.removeItem(at: sandbox)) }
        let document = sandbox.appendingPathComponent("remote.md")
        try Data("![remote](https://invalid.example/image.png)".utf8).write(to: document)

        let result = backgroundResult {
            let markdown = try MarkdownFileReader().read(document)
            let payload = try RustBridge.render(markdown: markdown, documentURL: document)
            return try QuickLookReplyFactory.makeReply(payload: payload, documentURL: document)
        }
        let product = try result.get()
        XCTAssertTrue(product.attachedContentIDs.isEmpty)
        XCTAssertTrue(product.reply.attachments.isEmpty)
    }

    func testFinderSandboxDenialsAreClassifiedWithoutMaskingOtherErrors() {
        let cocoaDenial = NSError(
            domain: NSCocoaErrorDomain,
            code: CocoaError.Code.fileReadNoPermission.rawValue
        )
        let posixDenial = NSError(domain: NSPOSIXErrorDomain, code: Int(EPERM))
        let nestedDenial = NSError(
            domain: NSCocoaErrorDomain,
            code: CocoaError.Code.fileReadUnknown.rawValue,
            userInfo: [NSUnderlyingErrorKey: posixDenial]
        )
        let missing = NSError(
            domain: NSCocoaErrorDomain,
            code: CocoaError.Code.fileNoSuchFile.rawValue
        )

        XCTAssertTrue(AttachmentLoader.isFinderSandboxDenial(cocoaDenial))
        XCTAssertTrue(AttachmentLoader.isFinderSandboxDenial(posixDenial))
        XCTAssertTrue(AttachmentLoader.isFinderSandboxDenial(nestedDenial))
        XCTAssertFalse(AttachmentLoader.isFinderSandboxDenial(missing))
    }

    func testLocalImageSandboxDenialReturnsEscapedSafePlaceholderReply() throws {
        let descriptor = AttachmentDescriptor(
            contentId: "umark-image-1",
            destination: "assets/private-user-file.png",
            altText: "Architecture <& \"图\">",
            mediaTypeHint: "image/png"
        )
        let payload = quickLookPayload(descriptors: [descriptor])
        let document = URL(fileURLWithPath: "/Users/Example/Private/Document.md")
        let result = backgroundResult {
            try QuickLookReplyFactory.makeReply(
                payload: payload,
                documentURL: document,
                loadAttachments: { descriptors, _ in
                    Self.unavailableReport(descriptors)
                }
            )
        }
        let product = try result.get()
        let html = try XCTUnwrap(String(data: product.htmlData, encoding: .utf8))

        XCTAssertTrue(product.reply.attachments.isEmpty)
        XCTAssertEqual(
            product.attachmentDispositions[descriptor.contentId],
            .unavailableInFinderSandbox
        )
        XCTAssertTrue(html.contains("Architecture &lt;&amp; &quot;图&quot;&gt;"))
        XCTAssertTrue(html.contains("Local image unavailable in Finder Quick Look"))
        XCTAssertTrue(html.contains("Open in Umark to view this image"))
        XCTAssertFalse(html.contains("cid:umark-image-1"))
        XCTAssertFalse(html.contains(descriptor.destination))
        XCTAssertFalse(html.contains(document.deletingLastPathComponent().path))
        XCTAssertFalse(html.contains("NSCocoaErrorDomain"))
        XCTAssertFalse(html.contains("Sandbox"))
    }

    func testMultipleUnavailableImagesReturnOneValidBoundedPreview() throws {
        let descriptors = (1...QuickLookLimits.maximumAttachmentCount).map {
            AttachmentDescriptor(
                contentId: "umark-image-\($0)",
                destination: "assets/image-\($0).png",
                altText: "Image \($0)",
                mediaTypeHint: "image/png"
            )
        }
        let payload = quickLookPayload(descriptors: descriptors)
        let result = backgroundResult {
            try QuickLookReplyFactory.makeReply(
                payload: payload,
                documentURL: URL(fileURLWithPath: "/Users/Example/Document.md"),
                loadAttachments: { descriptors, _ in
                    Self.unavailableReport(descriptors)
                }
            )
        }
        let product = try result.get()
        let html = String(decoding: product.htmlData, as: UTF8.self)

        XCTAssertEqual(product.attachmentFailures.count, descriptors.count)
        XCTAssertLessThanOrEqual(
            product.attachmentFailures.count,
            QuickLookLimits.maximumAttachmentCount
        )
        XCTAssertTrue(product.reply.attachments.isEmpty)
        XCTAssertEqual(
            html.components(separatedBy: "umark-local-image-unavailable").count - 1,
            descriptors.count
        )
    }

    func testAttachmentFailureCountIsBounded() throws {
        let descriptors = (1...100).map {
            AttachmentDescriptor(
                contentId: "umark-image-\($0)",
                destination: "assets/image-\($0).gif",
                altText: "Image \($0)",
                mediaTypeHint: "image/gif"
            )
        }
        let sandbox = try makeSandbox()
        defer { XCTAssertNoThrow(try FileManager.default.removeItem(at: sandbox)) }
        let document = sandbox.appendingPathComponent("Document.md")
        let report = try backgroundResult {
            AttachmentLoader().load(descriptors, relativeTo: document)
        }.get()

        XCTAssertEqual(report.failures.count, QuickLookLimits.maximumAttachmentCount)
        XCTAssertLessThanOrEqual(
            report.dispositions.count,
            QuickLookLimits.maximumAttachmentCount
        )
    }

    func testExtensionBundleFixturesLoadAndMatchCIDAttachments() throws {
        let productsDirectory = Bundle(for: QuickLookExtensionTests.self)
            .bundleURL
            .deletingLastPathComponent()
        let extensionBundle = try XCTUnwrap(
            Bundle(url: productsDirectory.appendingPathComponent("UmarkQuickLook.appex"))
        )
        let resourceURL = try XCTUnwrap(extensionBundle.resourceURL)
        let descriptors = [
            ("umark-image-1", "ordinary.png", "image/png"),
            ("umark-image-2", "ordinary.jpg", "image/jpeg"),
            ("umark-image-3", "ordinary.webp", "image/webp"),
        ].map { contentID, destination, mediaType in
            AttachmentDescriptor(
                contentId: contentID,
                destination: destination,
                altText: destination,
                mediaTypeHint: mediaType
            )
        }
        let payload = quickLookPayload(descriptors: descriptors)
        let product = try backgroundResult {
            try QuickLookReplyFactory.makeReply(
                payload: payload,
                documentURL: resourceURL.appendingPathComponent("Fixture.md")
            )
        }.get()

        XCTAssertEqual(product.attachedContentIDs, Set(descriptors.map(\.contentId)))
        XCTAssertEqual(product.reply.attachments.count, 3)
        XCTAssertTrue(product.attachmentFailures.isEmpty)
        XCTAssertTrue(product.attachmentDispositions.values.allSatisfy { $0 == .loaded })
    }

    func testErrorPageEscapesFilenameAndContainsNoScript() throws {
        let data = QuickLookErrorPage.data(
            title: "</style><script>boom</script>",
            message: "failed & safe"
        )
        let html = try XCTUnwrap(String(data: data, encoding: .utf8))
        XCTAssertFalse(html.contains("<script>boom</script>"))
        XCTAssertTrue(html.contains("&lt;/style&gt;&lt;script&gt;"))
        XCTAssertTrue(html.contains("failed &amp; safe"))
        XCTAssertTrue(html.contains("script-src 'none'"))
    }

    private func backgroundResult<Value>(
        _ work: @escaping @Sendable () throws -> Value
    ) -> Result<Value, Error> {
        let box = ResultBox<Result<Value, Error>>()
        let completed = expectation(description: "background result")
        DispatchQueue.global(qos: .userInitiated).async {
            do {
                box.store(.success(try work()))
            } catch {
                box.store(.failure(error))
            }
            completed.fulfill()
        }
        wait(for: [completed], timeout: 10)
        return box.take()
    }

    private func quickLookPayload(
        descriptors: [AttachmentDescriptor]
    ) -> QuickLookPayload {
        let figures = descriptors.map {
            "<figure><img src=\"cid:\($0.contentId)\" alt=\"fixture\"><figcaption>fixture</figcaption></figure>"
        }.joined()
        return QuickLookPayload(
            schemaVersion: 1,
            title: "Fixture",
            html: "<!doctype html><html><body>\(figures)</body></html>",
            attachments: descriptors,
            diagnostics: [],
            truncated: false
        )
    }

    private static func unavailableReport(
        _ descriptors: [AttachmentDescriptor]
    ) -> AttachmentLoadReport {
        let failures = descriptors.map {
            AttachmentFailure(
                contentId: $0.contentId,
                reason: .unavailableInFinderSandbox,
                disposition: .unavailableInFinderSandbox
            )
        }
        var dispositions: [String: AttachmentLoadDisposition] = [:]
        for descriptor in descriptors {
            dispositions[descriptor.contentId] = .unavailableInFinderSandbox
        }
        return AttachmentLoadReport(
            attachments: [:],
            failures: failures,
            dispositions: dispositions,
            uniqueBytesLoaded: 0
        )
    }

    private func makeSandbox() throws -> URL {
        let sandbox = FileManager.default.temporaryDirectory
            .appendingPathComponent("umark-quicklook-tests", isDirectory: true)
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(
            at: sandbox,
            withIntermediateDirectories: true
        )
        return sandbox
    }

    private func repositoryRoot() -> URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
    }
}
