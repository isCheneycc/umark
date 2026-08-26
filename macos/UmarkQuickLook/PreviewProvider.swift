import Foundation
import QuickLookUI

private struct SendablePreviewReply: @unchecked Sendable {
    let value: QLPreviewReply
}

final class PreviewProvider: QLPreviewProvider, QLPreviewingController, @unchecked Sendable {
    func providePreview(for request: QLFilePreviewRequest) async throws -> QLPreviewReply {
        let documentURL = request.fileURL
        let reply = await withCheckedContinuation {
            (continuation: CheckedContinuation<SendablePreviewReply, Never>) in
            DispatchQueue.global(qos: .userInitiated).async {
                let product: QuickLookReplyProduct
                do {
                    let markdown = try MarkdownFileReader().read(documentURL)
                    let payload = try RustBridge.render(
                        markdown: markdown,
                        documentURL: documentURL
                    )
                    product = try QuickLookReplyFactory.makeReply(
                        payload: payload,
                        documentURL: documentURL
                    )
                    QuickLookDiagnostics.completed(
                        attachments: product.attachedContentIDs.count,
                        failures: product.attachmentFailures,
                        dispositions: product.attachmentDispositions
                    )
                } catch {
                    QuickLookDiagnostics.failed(error)
                    product = QuickLookReplyFactory.makeErrorReply(
                        documentURL: documentURL,
                        error: error
                    )
                }
                continuation.resume(returning: SendablePreviewReply(value: product.reply))
            }
        }
        return reply.value
    }
}
