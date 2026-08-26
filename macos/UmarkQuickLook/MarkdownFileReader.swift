import Darwin
import Foundation

enum MarkdownFileReadError: Error, Equatable {
    case invalidPath
    case missing
    case symbolicLink
    case notRegularFile
    case invalidFileIdentity
    case tooLarge(actual: Int, maximum: Int)
    case unreadable
    case fileChanged
}

private struct MarkdownFileIdentity: Equatable {
    let device: UInt64
    let inode: UInt64
    let size: Int
    let modifiedSeconds: Int64
    let modifiedNanoseconds: Int64
}

struct MarkdownFileReader {
    func read(_ fileURL: URL) throws -> Data {
        guard !Thread.isMainThread else {
            throw MarkdownFileReadError.unreadable
        }

        let identityBefore = try identity(of: fileURL)
        guard identityBefore.size <= QuickLookLimits.maximumMarkdownBytes else {
            throw MarkdownFileReadError.tooLarge(
                actual: identityBefore.size,
                maximum: QuickLookLimits.maximumMarkdownBytes
            )
        }

        let data: Data
        do {
            data = try Data(contentsOf: fileURL, options: [.mappedIfSafe, .uncached])
        } catch {
            throw MarkdownFileReadError.unreadable
        }
        guard data.count == identityBefore.size,
              data.count <= QuickLookLimits.maximumMarkdownBytes
        else {
            throw MarkdownFileReadError.fileChanged
        }

        let identityAfter = try identity(of: fileURL)
        guard identityAfter == identityBefore else {
            throw MarkdownFileReadError.fileChanged
        }
        return data
    }

    private func identity(of fileURL: URL) throws -> MarkdownFileIdentity {
        try fileURL.withUnsafeFileSystemRepresentation { pathPointer in
            guard let pathPointer else {
                throw MarkdownFileReadError.invalidPath
            }
            var metadata = stat()
            guard lstat(pathPointer, &metadata) == 0 else {
                if errno == ENOENT {
                    throw MarkdownFileReadError.missing
                }
                throw MarkdownFileReadError.invalidFileIdentity
            }

            let fileType = metadata.st_mode & mode_t(S_IFMT)
            if fileType == mode_t(S_IFLNK) {
                throw MarkdownFileReadError.symbolicLink
            }
            guard fileType == mode_t(S_IFREG), metadata.st_size >= 0 else {
                throw MarkdownFileReadError.notRegularFile
            }

            return MarkdownFileIdentity(
                device: UInt64(metadata.st_dev),
                inode: UInt64(metadata.st_ino),
                size: Int(metadata.st_size),
                modifiedSeconds: Int64(metadata.st_mtimespec.tv_sec),
                modifiedNanoseconds: Int64(metadata.st_mtimespec.tv_nsec)
            )
        }
    }
}
