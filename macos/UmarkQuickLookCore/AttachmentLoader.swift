import Foundation
import ImageIO
import UniformTypeIdentifiers

enum AttachmentLoadDisposition: String, Equatable, Sendable {
    case loaded
    case unavailableInFinderSandbox
    case missing
    case rejected
    case unsupported
}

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
    case unavailableInFinderSandbox
    case unreadableImage
    case mainThreadIORejected
}

struct AttachmentFailure: Equatable, Sendable {
    let contentId: String
    let reason: AttachmentFailureReason
    let disposition: AttachmentLoadDisposition
}

struct LoadedAttachment: Sendable {
    let contentId: String
    let data: Data
    let contentType: UTType
}

struct AttachmentLoadReport: Sendable {
    let attachments: [String: LoadedAttachment]
    let failures: [AttachmentFailure]
    let dispositions: [String: AttachmentLoadDisposition]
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
            let boundedDescriptors = descriptors.prefix(
                QuickLookLimits.maximumAttachmentCount
            )
            var dispositions: [String: AttachmentLoadDisposition] = [:]
            for descriptor in boundedDescriptors {
                dispositions[descriptor.contentId] = .rejected
            }
            return AttachmentLoadReport(
                attachments: [:],
                failures: boundedDescriptors.map {
                    AttachmentFailure(
                        contentId: $0.contentId,
                        reason: .mainThreadIORejected,
                        disposition: .rejected
                    )
                },
                dispositions: dispositions,
                uniqueBytesLoaded: 0
            )
        }

        let boundedDescriptors = descriptors.prefix(QuickLookLimits.maximumAttachmentCount)
        let resolver = AttachmentResolver()
        var budget = AttachmentByteBudget()
        var cache: [AttachmentFileIdentity: CachedImage] = [:]
        var attachments: [String: LoadedAttachment] = [:]
        var failures: [AttachmentFailure] = []
        var dispositions: [String: AttachmentLoadDisposition] = [:]

        if descriptors.count > QuickLookLimits.maximumAttachmentCount {
            appendFailure(
                AttachmentFailure(
                    contentId: descriptors[QuickLookLimits.maximumAttachmentCount].contentId,
                    reason: .attachmentCountExceeded,
                    disposition: .rejected
                ),
                failures: &failures,
                dispositions: &dispositions
            )
        }

        for descriptor in boundedDescriptors {
            do {
                if destinationHasUnsupportedExtension(descriptor.destination) {
                    throw AttachmentFailureReasonError(.unsupportedImageType)
                }
                let resolved = try resolver.resolve(descriptor, relativeTo: documentURL)
                let cached: CachedImage
                if let existing = cache[resolved.identity] {
                    cached = existing
                } else {
                    cached = try loadOne(resolved, resolver: resolver)
                    guard budget.reserve(cached.data.count) else {
                        appendFailure(
                            AttachmentFailure(
                                contentId: descriptor.contentId,
                                reason: .totalBytesExceeded,
                                disposition: .rejected
                            ),
                            failures: &failures,
                            dispositions: &dispositions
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
                dispositions[descriptor.contentId] = .loaded
            } catch let error as AttachmentResolutionError {
                let reason = failureReason(for: error)
                appendFailure(
                    AttachmentFailure(
                        contentId: descriptor.contentId,
                        reason: reason,
                        disposition: disposition(for: reason)
                    ),
                    failures: &failures,
                    dispositions: &dispositions
                )
            } catch let reason as AttachmentFailureReasonError {
                appendFailure(
                    AttachmentFailure(
                        contentId: descriptor.contentId,
                        reason: reason.reason,
                        disposition: disposition(for: reason.reason)
                    ),
                    failures: &failures,
                    dispositions: &dispositions
                )
            } catch {
                appendFailure(
                    AttachmentFailure(
                        contentId: descriptor.contentId,
                        reason: .unreadableImage,
                        disposition: .rejected
                    ),
                    failures: &failures,
                    dispositions: &dispositions
                )
            }
        }

        return AttachmentLoadReport(
            attachments: attachments,
            failures: failures,
            dispositions: dispositions,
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
            if Self.isFinderSandboxDenial(error) {
                throw AttachmentFailureReasonError(.unavailableInFinderSandbox)
            }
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

    private func destinationHasUnsupportedExtension(_ destination: String) -> Bool {
        let pathExtension = (destination as NSString).pathExtension.lowercased()
        guard !pathExtension.isEmpty else {
            return false
        }
        return !["png", "jpg", "jpeg", "webp"].contains(pathExtension)
    }

    static func isFinderSandboxDenial(_ error: Error) -> Bool {
        var currentError: NSError? = error as NSError
        var inspected = 0
        while let candidate = currentError, inspected < 4 {
            if candidate.domain == NSCocoaErrorDomain,
               candidate.code == CocoaError.Code.fileReadNoPermission.rawValue
            {
                return true
            }
            if candidate.domain == NSPOSIXErrorDomain,
               candidate.code == Int(EPERM) || candidate.code == Int(EACCES)
            {
                return true
            }
            currentError = candidate.userInfo[NSUnderlyingErrorKey] as? NSError
            inspected += 1
        }
        return false
    }

    private func failureReason(for error: AttachmentResolutionError) -> AttachmentFailureReason {
        switch error {
        case .invalidDestination:
            return .invalidPath
        case .documentDirectoryUnavailable, .missing, .notRegularFile, .invalidFileIdentity:
            return .missingOrNotRegular
        case .permissionDenied:
            return .unavailableInFinderSandbox
        case .symbolicLink:
            return .symbolicLink
        case .outsideDocumentDirectory:
            return .outsideDocumentDirectory
        }
    }

    private func disposition(
        for reason: AttachmentFailureReason
    ) -> AttachmentLoadDisposition {
        switch reason {
        case .unavailableInFinderSandbox:
            return .unavailableInFinderSandbox
        case .missingOrNotRegular:
            return .missing
        case .unsupportedImageType, .animatedImage:
            return .unsupported
        case .attachmentCountExceeded,
             .invalidPath,
             .symbolicLink,
             .outsideDocumentDirectory,
             .imageTooLarge,
             .totalBytesExceeded,
             .pixelLimitExceeded,
             .fileChanged,
             .unreadableImage,
             .mainThreadIORejected:
            return .rejected
        }
    }

    private func appendFailure(
        _ failure: AttachmentFailure,
        failures: inout [AttachmentFailure],
        dispositions: inout [String: AttachmentLoadDisposition]
    ) {
        guard failures.count < QuickLookLimits.maximumAttachmentCount else {
            return
        }
        failures.append(failure)
        dispositions[failure.contentId] = failure.disposition
    }
}

private struct AttachmentFailureReasonError: Error {
    let reason: AttachmentFailureReason

    init(_ reason: AttachmentFailureReason) {
        self.reason = reason
    }
}
