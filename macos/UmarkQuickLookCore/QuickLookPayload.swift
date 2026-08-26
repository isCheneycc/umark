import Foundation

struct AttachmentDescriptor: Decodable, Equatable, Sendable {
    let contentId: String
    let destination: String
    let altText: String
    let mediaTypeHint: String?
}

struct QuickLookDiagnostic: Decodable, Equatable, Sendable {
    let code: String
    let message: String
    let nodeId: UInt64?
}

struct QuickLookPayload: Decodable, Equatable, Sendable {
    let schemaVersion: UInt32
    let title: String?
    let html: String
    let attachments: [AttachmentDescriptor]
    let diagnostics: [QuickLookDiagnostic]
    let truncated: Bool

    static func decode(_ data: Data, expectedSchema: UInt32) throws -> QuickLookPayload {
        let decoded: QuickLookPayload
        do {
            decoded = try JSONDecoder().decode(QuickLookPayload.self, from: data)
        } catch {
            throw QuickLookPayloadError.malformedPayload
        }

        guard decoded.schemaVersion == expectedSchema else {
            throw QuickLookPayloadError.unsupportedSchema(decoded.schemaVersion)
        }
        guard let htmlData = decoded.html.data(using: .utf8) else {
            throw QuickLookPayloadError.htmlIsNotUTF8
        }
        guard htmlData.count <= QuickLookLimits.maximumHTMLBytes else {
            throw QuickLookPayloadError.htmlTooLarge(
                actual: htmlData.count,
                maximum: QuickLookLimits.maximumHTMLBytes
            )
        }
        guard decoded.attachments.count <= QuickLookLimits.maximumAttachmentCount else {
            throw QuickLookPayloadError.tooManyAttachments(
                actual: decoded.attachments.count,
                maximum: QuickLookLimits.maximumAttachmentCount
            )
        }

        var contentIDs = Set<String>()
        for attachment in decoded.attachments {
            guard isValidContentID(attachment.contentId) else {
                throw QuickLookPayloadError.invalidContentID
            }
            guard contentIDs.insert(attachment.contentId).inserted else {
                throw QuickLookPayloadError.duplicateContentID
            }
            guard !attachment.destination.contains("\0"),
                  attachment.destination.utf8.count <= QuickLookLimits.maximumDestinationBytes
            else {
                throw QuickLookPayloadError.invalidDestination
            }
        }
        return decoded
    }

    func htmlData() throws -> Data {
        guard let data = html.data(using: .utf8) else {
            throw QuickLookPayloadError.htmlIsNotUTF8
        }
        guard data.count <= QuickLookLimits.maximumHTMLBytes else {
            throw QuickLookPayloadError.htmlTooLarge(
                actual: data.count,
                maximum: QuickLookLimits.maximumHTMLBytes
            )
        }
        return data
    }

    private static func isValidContentID(_ contentID: String) -> Bool {
        let prefix = "umark-image-"
        guard contentID.hasPrefix(prefix) else {
            return false
        }
        let suffix = contentID.dropFirst(prefix.count)
        guard
              !suffix.isEmpty,
              suffix.allSatisfy(\.isNumber),
              suffix.allSatisfy(\.isASCII)
        else {
            return false
        }
        return true
    }
}
