import Foundation
import OSLog

enum QuickLookDiagnostics {
    private static let logger = Logger(
        subsystem: "io.umark.quicklook.devhost.preview",
        category: "PreviewLifecycle"
    )

    static func completed(
        attachments: Int,
        failures: [AttachmentFailure],
        dispositions: [String: AttachmentLoadDisposition]
    ) {
        let failureSummary = Dictionary(grouping: failures, by: \.reason)
            .map { reason, values in "\(reason.rawValue)=\(values.count)" }
            .sorted()
            .joined(separator: ",")
        let dispositionSummary = Dictionary(grouping: dispositions.values, by: { $0 })
            .map { disposition, values in "\(disposition.rawValue)=\(values.count)" }
            .sorted()
            .joined(separator: ",")
        logger.info(
            "Preview completed attachments=\(attachments, privacy: .public) failures=\(failures.count, privacy: .public) categories=\(failureSummary, privacy: .public) dispositions=\(dispositionSummary, privacy: .public)"
        )
    }

    static func failed(_ error: Error) {
        let category = String(describing: type(of: error))
        logger.error("Preview failed category=\(category, privacy: .public)")
    }
}
