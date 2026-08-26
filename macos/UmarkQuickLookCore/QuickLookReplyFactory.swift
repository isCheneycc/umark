import Foundation
import QuickLookUI
import UniformTypeIdentifiers

struct QuickLookReplyProduct {
    let reply: QLPreviewReply
    let htmlData: Data
    let attachedContentIDs: Set<String>
    let attachmentFailures: [AttachmentFailure]
    let attachmentDispositions: [String: AttachmentLoadDisposition]
    let uniqueAttachmentBytes: Int
}

enum QuickLookReplyError: Error, Equatable {
    case attachmentMarkupMissing
    case rewrittenHTMLTooLarge(actual: Int, maximum: Int)
}

struct QuickLookReplyFactory {
    typealias AttachmentLoadFunction = (
        [AttachmentDescriptor],
        URL
    ) -> AttachmentLoadReport

    static func makeReply(
        payload: QuickLookPayload,
        documentURL: URL,
        loadAttachments: AttachmentLoadFunction? = nil
    ) throws -> QuickLookReplyProduct {
        _ = try payload.htmlData()
        let report = if let loadAttachments {
            loadAttachments(payload.attachments, documentURL)
        } else {
            AttachmentLoader().load(payload.attachments, relativeTo: documentURL)
        }
        let rewrittenHTML = try AttachmentPlaceholderRenderer.rewrite(
            html: payload.html,
            descriptors: payload.attachments,
            failures: report.failures
        )
        let htmlData = Data(rewrittenHTML.utf8)
        guard htmlData.count <= QuickLookLimits.maximumHTMLBytes else {
            throw QuickLookReplyError.rewrittenHTMLTooLarge(
                actual: htmlData.count,
                maximum: QuickLookLimits.maximumHTMLBytes
            )
        }
        let replyAttachments = report.attachments.mapValues { loaded in
            QLPreviewReplyAttachment(data: loaded.data, contentType: loaded.contentType)
        }
        let title = payload.title ?? documentURL.deletingPathExtension().lastPathComponent
        let reply = QLPreviewReply(
            dataOfContentType: .html,
            contentSize: CGSize(
                width: QuickLookLimits.previewWidth,
                height: QuickLookLimits.previewHeight
            )
        ) { callbackReply in
            callbackReply.stringEncoding = .utf8
            callbackReply.title = title
            callbackReply.attachments = replyAttachments
            return htmlData
        }
        reply.stringEncoding = .utf8
        reply.title = title
        reply.attachments = replyAttachments

        return QuickLookReplyProduct(
            reply: reply,
            htmlData: htmlData,
            attachedContentIDs: Set(replyAttachments.keys),
            attachmentFailures: report.failures,
            attachmentDispositions: report.dispositions,
            uniqueAttachmentBytes: report.uniqueBytesLoaded
        )
    }

    static func makeErrorReply(documentURL: URL, error: Error) -> QuickLookReplyProduct {
        let htmlData = QuickLookErrorPage.data(documentURL: documentURL, error: error)
        let title = documentURL.lastPathComponent
        let reply = QLPreviewReply(
            dataOfContentType: .html,
            contentSize: CGSize(
                width: QuickLookLimits.previewWidth,
                height: QuickLookLimits.previewHeight
            )
        ) { callbackReply in
            callbackReply.stringEncoding = .utf8
            callbackReply.title = title
            callbackReply.attachments = [:]
            return htmlData
        }
        reply.stringEncoding = .utf8
        reply.title = title
        reply.attachments = [:]
        return QuickLookReplyProduct(
            reply: reply,
            htmlData: htmlData,
            attachedContentIDs: [],
            attachmentFailures: [],
            attachmentDispositions: [:],
            uniqueAttachmentBytes: 0
        )
    }
}

enum AttachmentPlaceholderRenderer {
    static func rewrite(
        html: String,
        descriptors: [AttachmentDescriptor],
        failures: [AttachmentFailure]
    ) throws -> String {
        var descriptorsByContentID: [String: AttachmentDescriptor] = [:]
        for descriptor in descriptors {
            guard descriptorsByContentID.updateValue(
                descriptor,
                forKey: descriptor.contentId
            ) == nil else {
                throw QuickLookReplyError.attachmentMarkupMissing
            }
        }
        var rewritten = html
        for failure in failures {
            guard let descriptor = descriptorsByContentID[failure.contentId] else {
                throw QuickLookReplyError.attachmentMarkupMissing
            }
            rewritten = try replaceFigure(
                in: rewritten,
                descriptor: descriptor,
                failure: failure
            )
        }
        return rewritten
    }

    private static func replaceFigure(
        in html: String,
        descriptor: AttachmentDescriptor,
        failure: AttachmentFailure
    ) throws -> String {
        let sourceNeedle = "src=\"cid:\(descriptor.contentId)\""
        guard let sourceRange = html.range(of: sourceNeedle),
              let figureStart = html[..<sourceRange.lowerBound].range(
                  of: "<figure>",
                  options: .backwards
              )?.lowerBound,
              let figureClose = html[sourceRange.upperBound...].range(of: "</figure>")
        else {
            throw QuickLookReplyError.attachmentMarkupMissing
        }
        let figureRange = figureStart..<figureClose.upperBound
        return html.replacingCharacters(
            in: figureRange,
            with: placeholder(descriptor: descriptor, failure: failure)
        )
    }

    private static func placeholder(
        descriptor: AttachmentDescriptor,
        failure: AttachmentFailure
    ) -> String {
        let visibleAlt = descriptor.altText.isEmpty ? "Image" : descriptor.altText
        let escapedAlt = escapeHTML(visibleAlt)
        let message: String
        let guidance: String?
        switch failure.disposition {
        case .unavailableInFinderSandbox:
            message = "Local image unavailable in Finder Quick Look"
            guidance = "Open in Umark to view this image"
        case .missing:
            message = "Missing image"
            guidance = nil
        case .unsupported:
            message = "Unsupported image format"
            guidance = nil
        case .rejected:
            message = "Image rejected by Quick Look safety policy"
            guidance = nil
        case .loaded:
            message = "Image unavailable"
            guidance = nil
        }
        let escapedMessage = escapeHTML(message)
        let escapedLabel = escapeHTML("\(visibleAlt) — \(message)")
        let guidanceHTML = guidance.map {
            "<span class=\"umark-image-placeholder-guidance\">\(escapeHTML($0))</span>"
        } ?? ""
        return "<span class=\"umark-image-placeholder umark-local-image-unavailable\" role=\"img\" aria-label=\"\(escapedLabel)\"><span class=\"umark-image-placeholder-icon\" aria-hidden=\"true\">▧</span><span class=\"umark-image-placeholder-copy\"><strong>\(escapedAlt)</strong><span>\(escapedMessage)</span>\(guidanceHTML)</span></span>"
    }

    private static func escapeHTML(_ value: String) -> String {
        var escaped = ""
        escaped.reserveCapacity(value.utf8.count)
        for character in value {
            switch character {
            case "&":
                escaped += "&amp;"
            case "<":
                escaped += "&lt;"
            case ">":
                escaped += "&gt;"
            case "\"":
                escaped += "&quot;"
            case "'":
                escaped += "&#39;"
            default:
                escaped.append(character)
            }
        }
        return escaped
    }
}
