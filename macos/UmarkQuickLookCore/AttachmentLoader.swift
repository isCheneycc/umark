import Foundation
import ImageIO
import UniformTypeIdentifiers

enum AttachmentFailureReason: String, Equatable, Sendable {
    case attachmentCountExceeded
    case invalidPath
    case missingOrNotRegular
    case symbolicLink
    case outsideDocumentDirectory
    case imageTooLarge
    case totalBytesExceeded
    case unsupportedImageType
    case animatedImage
    case pixelLimitExceeded
    case fileChanged
    case unreadableImage
    case mainThreadIORejected
}

struct AttachmentFailure: Equatable, Sendable {
    let contentId: String
    let reason: AttachmentFailureReason
}

struct LoadedAttachment: Sendable {
    let contentId: String
    let data: Data
    let contentType: UTType
}

struct AttachmentLoadReport: Sendable {
    let attachments: [String: LoadedAttachment]
    let failures: [AttachmentFailure]
    let uniqueBytesLoaded: Int
}

struct AttachmentByteBudget {
    private(set) var used = 0

    mutating func reserve(_ byteCount: Int) -> Bool {
        guard byteCount >= 0,
              byteCount <= QuickLookLimits.maximumTotalImageBytes - used
        else {
            return false
        }
        used += byteCount
        return true
    }
}

struct AttachmentLoader {
    private struct CachedImage {
        let data: Data
        let contentType: UTType
    }

    func load(
        _ descriptors: [AttachmentDescriptor],
        relativeTo documentURL: URL
    ) -> AttachmentLoadReport {
        guard !Thread.isMainThread else {
            return AttachmentLoadReport(
                attachments: [:],
                failures: descriptors.map {
                    AttachmentFailure(
                        contentId: $0.contentId,
                        reason: .mainThreadIORejected
                    )
                },
                uniqueBytesLoaded: 0
            )
        }

        let boundedDescriptors = descriptors.prefix(QuickLookLimits.maximumAttachmentCount)
        let resolver = AttachmentResolver()
        var budget = AttachmentByteBudget()
        var cache: [AttachmentFileIdentity: CachedImage] = [:]
        var attachments: [String: LoadedAttachment] = [:]
        var failures: [AttachmentFailure] = []

        if descriptors.count > QuickLookLimits.maximumAttachmentCount {
            failures.append(contentsOf: descriptors.dropFirst(
                QuickLookLimits.maximumAttachmentCount
            ).map {
                AttachmentFailure(
                    contentId: $0.contentId,
                    reason: .attachmentCountExceeded
                )
            })
        }

        for descriptor in boundedDescriptors {
            do {
                let resolved = try resolver.resolve(descriptor, relativeTo: documentURL)
                let cached: CachedImage
                if let existing = cache[resolved.identity] {
                    cached = existing
                } else {
                    cached = try loadOne(resolved, resolver: resolver)
                    guard budget.reserve(cached.data.count) else {
                        failures.append(
                            AttachmentFailure(
                                contentId: descriptor.contentId,
                                reason: .totalBytesExceeded
                            )
                        )
                        continue
                    }
                    cache[resolved.identity] = cached
                }
                attachments[descriptor.contentId] = LoadedAttachment(
                    contentId: descriptor.contentId,
                    data: cached.data,
                    contentType: cached.contentType
                )
            } catch let error as AttachmentResolutionError {
                failures.append(
                    AttachmentFailure(
                        contentId: descriptor.contentId,
                        reason: failureReason(for: error)
                    )
                )
            } catch let reason as AttachmentFailureReasonError {
                failures.append(
                    AttachmentFailure(contentId: descriptor.contentId, reason: reason.reason)
                )
            } catch {
                failures.append(
                    AttachmentFailure(contentId: descriptor.contentId, reason: .unreadableImage)
                )
            }
        }

        return AttachmentLoadReport(
            attachments: attachments,
            failures: failures,
            uniqueBytesLoaded: budget.used
        )
    }

    private func loadOne(
        _ resolved: ResolvedAttachment,
        resolver: AttachmentResolver
    ) throws -> CachedImage {
        guard resolved.identity.size <= QuickLookLimits.maximumImageBytes else {
            throw AttachmentFailureReasonError(.imageTooLarge)
        }

        let data: Data
        do {
            data = try Data(contentsOf: resolved.fileURL, options: [.mappedIfSafe])
        } catch {
            throw AttachmentFailureReasonError(.unreadableImage)
        }
        guard data.count == resolved.identity.size,
              data.count <= QuickLookLimits.maximumImageBytes
        else {
            throw AttachmentFailureReasonError(.fileChanged)
        }

        let identityAfterRead: AttachmentFileIdentity
        do {
            identityAfterRead = try resolver.currentIdentity(of: resolved.fileURL)
        } catch {
            throw AttachmentFailureReasonError(.fileChanged)
        }
        guard identityAfterRead == resolved.identity else {
            throw AttachmentFailureReasonError(.fileChanged)
        }

        guard let imageSource = CGImageSourceCreateWithData(data as CFData, nil),
              let sourceType = CGImageSourceGetType(imageSource),
              let contentType = UTType(sourceType as String)
        else {
            throw AttachmentFailureReasonError(.unreadableImage)
        }
        guard allowedContentType(contentType) else {
            throw AttachmentFailureReasonError(.unsupportedImageType)
        }
        guard CGImageSourceGetCount(imageSource) == 1 else {
            throw AttachmentFailureReasonError(.animatedImage)
        }
        guard let properties = CGImageSourceCopyPropertiesAtIndex(imageSource, 0, nil)
            as? [CFString: Any],
            let width = (properties[kCGImagePropertyPixelWidth] as? NSNumber)?.uint64Value,
            let height = (properties[kCGImagePropertyPixelHeight] as? NSNumber)?.uint64Value,
            width > 0,
            height > 0,
            height <= UInt64(QuickLookLimits.maximumDecodedPixels) / width
        else {
            throw AttachmentFailureReasonError(.pixelLimitExceeded)
        }

        return CachedImage(data: data, contentType: contentType)
    }

    private func allowedContentType(_ contentType: UTType) -> Bool {
        contentType == .png || contentType == .jpeg || contentType == .webP
    }

    private func failureReason(for error: AttachmentResolutionError) -> AttachmentFailureReason {
        switch error {
        case .invalidDestination:
            return .invalidPath
        case .documentDirectoryUnavailable, .missing, .notRegularFile, .invalidFileIdentity:
            return .missingOrNotRegular
        case .symbolicLink:
            return .symbolicLink
        case .outsideDocumentDirectory:
            return .outsideDocumentDirectory
        }
    }
}

private struct AttachmentFailureReasonError: Error {
    let reason: AttachmentFailureReason

    init(_ reason: AttachmentFailureReason) {
        self.reason = reason
    }
}
