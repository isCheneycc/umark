import Foundation

enum QuickLookLimits {
    static let abiVersion: UInt32 = 1
    static let schemaVersion: UInt32 = 1
    static let maximumMarkdownBytes = 10 * 1024 * 1024
    static let maximumHTMLBytes = 16 * 1024 * 1024
    static let maximumAttachmentCount = 32
    static let maximumImageBytes = 16 * 1024 * 1024
    static let maximumTotalImageBytes = 64 * 1024 * 1024
    static let maximumDecodedPixels = 16_777_216
    static let maximumDestinationBytes = 4 * 1024
    static let previewWidth = 900.0
    static let previewHeight = 700.0
}
