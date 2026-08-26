import Foundation
import QuickLookUI
import UniformTypeIdentifiers

struct QuickLookReplyProduct {
    let reply: QLPreviewReply
    let htmlData: Data
    let attachedContentIDs: Set<String>
    let attachmentFailures: [AttachmentFailure]
    let uniqueAttachmentBytes: Int
}

struct QuickLookReplyFactory {
    static func makeReply(
        payload: QuickLookPayload,
        documentURL: URL
    ) throws -> QuickLookReplyProduct {
        let htmlData = try payload.htmlData()
        let report = AttachmentLoader().load(payload.attachments, relativeTo: documentURL)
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
            uniqueAttachmentBytes: 0
        )
    }
}
