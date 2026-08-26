import Darwin
import Foundation

enum AttachmentResolutionError: Error, Equatable {
    case invalidDestination
    case documentDirectoryUnavailable
    case missing
    case permissionDenied
    case symbolicLink
    case outsideDocumentDirectory
    case notRegularFile
    case invalidFileIdentity
}

struct AttachmentFileIdentity: Hashable, Sendable {
    let device: UInt64
    let inode: UInt64
    let size: Int
    let modifiedSeconds: Int64
    let modifiedNanoseconds: Int64
}

struct ResolvedAttachment: Sendable {
    let descriptor: AttachmentDescriptor
    let fileURL: URL
    let canonicalURL: URL
    let identity: AttachmentFileIdentity
}

struct AttachmentResolver {
    func resolve(
        _ descriptor: AttachmentDescriptor,
        relativeTo documentURL: URL
    ) throws -> ResolvedAttachment {
        let components = try lexicalComponents(descriptor.destination)
        let fileManager = FileManager.default
        let rawRoot = documentURL.deletingLastPathComponent().standardizedFileURL
        let root = rawRoot.resolvingSymlinksInPath().standardizedFileURL

        var rootIsDirectory: ObjCBool = false
        guard fileManager.fileExists(atPath: root.path, isDirectory: &rootIsDirectory),
              rootIsDirectory.boolValue
        else {
            throw AttachmentResolutionError.documentDirectoryUnavailable
        }

        let candidate = components.reduce(root) { partialURL, component in
            partialURL.appendingPathComponent(component, isDirectory: false)
        }.standardizedFileURL
        let candidateIdentity = try fileIdentity(at: candidate)
        let canonicalTarget = candidate.resolvingSymlinksInPath().standardizedFileURL
        let canonicalIdentity = try fileIdentity(at: canonicalTarget)
        guard candidateIdentity == canonicalIdentity else {
            throw AttachmentResolutionError.invalidFileIdentity
        }

        var relationship = FileManager.URLRelationship.other
        do {
            try fileManager.getRelationship(
                &relationship,
                ofDirectoryAt: root,
                toItemAt: canonicalTarget
            )
        } catch {
            throw AttachmentResolutionError.outsideDocumentDirectory
        }
        guard relationship == .contains else {
            throw AttachmentResolutionError.outsideDocumentDirectory
        }

        return ResolvedAttachment(
            descriptor: descriptor,
            fileURL: candidate,
            canonicalURL: canonicalTarget,
            identity: canonicalIdentity
        )
    }

    func currentIdentity(of fileURL: URL) throws -> AttachmentFileIdentity {
        try fileIdentity(at: fileURL)
    }

    private func lexicalComponents(_ destination: String) throws -> [String] {
        guard !destination.isEmpty,
              destination.utf8.count <= QuickLookLimits.maximumDestinationBytes,
              !destination.contains("\0"),
              !destination.contains("?"),
              !destination.contains("#"),
              !destination.contains("\\"),
              !destination.hasPrefix("/"),
              !containsEncodedSeparator(destination),
              let decoded = destination.removingPercentEncoding,
              !decoded.isEmpty,
              !decoded.contains("\0"),
              !decoded.contains("?"),
              !decoded.contains("#"),
              !decoded.contains("\\"),
              !decoded.hasPrefix("/")
        else {
            throw AttachmentResolutionError.invalidDestination
        }

        let pieces = decoded.split(separator: "/", omittingEmptySubsequences: false)
        guard !pieces.isEmpty,
              !pieces[0].contains(":"),
              pieces.allSatisfy({ !$0.isEmpty && $0 != ".." })
        else {
            throw AttachmentResolutionError.invalidDestination
        }

        return pieces.filter { $0 != "." }.map(String.init)
    }

    private func containsEncodedSeparator(_ destination: String) -> Bool {
        let lowercase = destination.lowercased()
        return lowercase.contains("%00")
            || lowercase.contains("%2f")
            || lowercase.contains("%5c")
    }

    private func fileIdentity(at url: URL) throws -> AttachmentFileIdentity {
        try url.withUnsafeFileSystemRepresentation { pathPointer in
            guard let pathPointer else {
                throw AttachmentResolutionError.invalidFileIdentity
            }
            var metadata = stat()
            guard lstat(pathPointer, &metadata) == 0 else {
                if errno == ENOENT {
                    throw AttachmentResolutionError.missing
                }
                if errno == EACCES || errno == EPERM {
                    throw AttachmentResolutionError.permissionDenied
                }
                throw AttachmentResolutionError.invalidFileIdentity
            }

            let fileType = metadata.st_mode & mode_t(S_IFMT)
            if fileType == mode_t(S_IFLNK) {
                throw AttachmentResolutionError.symbolicLink
            }
            guard fileType == mode_t(S_IFREG), metadata.st_size >= 0 else {
                throw AttachmentResolutionError.notRegularFile
            }

            return AttachmentFileIdentity(
                device: UInt64(metadata.st_dev),
                inode: UInt64(metadata.st_ino),
                size: Int(metadata.st_size),
                modifiedSeconds: Int64(metadata.st_mtimespec.tv_sec),
                modifiedNanoseconds: Int64(metadata.st_mtimespec.tv_nsec)
            )
        }
    }
}
