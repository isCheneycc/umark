import Foundation

enum QuickLookPayloadError: Error, Equatable {
    case malformedPayload
    case unsupportedSchema(UInt32)
    case htmlIsNotUTF8
    case htmlTooLarge(actual: Int, maximum: Int)
    case tooManyAttachments(actual: Int, maximum: Int)
    case duplicateContentID
    case invalidContentID
    case invalidDestination
}

enum RustBridgeError: Error, Equatable {
    case incompatibleABI(actual: UInt32, expected: UInt32)
    case incompatibleSchema(actual: UInt32, expected: UInt32)
    case markdownTooLarge(actual: Int, maximum: Int)
    case invalidDocumentPath
    case invalidRustBuffer
    case ffi(status: Int32, message: String)
}
