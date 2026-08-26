import Foundation

struct QuickLookErrorPage {
    static func data(documentURL: URL, error: Error) -> Data {
        let title = documentURL.lastPathComponent.isEmpty
            ? "Markdown Preview"
            : documentURL.lastPathComponent
        return data(title: title, message: safeMessage(for: error))
    }

    static func data(title: String, message: String) -> Data {
        let safeTitle = escapeHTML(title)
        let safeMessage = escapeHTML(message)
        let html = """
        <!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'none'; connect-src 'none'; object-src 'none'; frame-src 'none'; media-src 'none'; font-src 'none'; form-action 'none'; base-uri 'none'; style-src 'unsafe-inline'"><style>:root{color-scheme:light dark}body{margin:0;padding:48px;background:#f5f5f7;color:#1d1d1f;font:15px -apple-system,BlinkMacSystemFont,sans-serif}.card{max-width:720px;margin:0 auto;padding:32px;border:1px solid #d2d2d7;border-radius:16px;background:#fff}h1{margin:0 0 12px;font-size:22px}p{margin:0;color:#6e6e73;line-height:1.5}@media(prefers-color-scheme:dark){body{background:#24273a;color:#cad3f5}.card{background:#1e2030;border-color:#494d64}p{color:#a5adcb}}</style></head><body><main class="card"><h1>\(safeTitle)</h1><p>\(safeMessage)</p></main></body></html>
        """
        return Data(html.utf8)
    }

    private static func safeMessage(for error: Error) -> String {
        switch error {
        case is RustBridgeError:
            return "The Markdown renderer could not create a safe preview."
        case is QuickLookPayloadError:
            return "The preview payload did not pass validation."
        default:
            return "Umark could not create a preview for this document."
        }
    }

    private static func escapeHTML(_ value: String) -> String {
        var escaped = String()
        escaped.reserveCapacity(value.utf8.count)
        for character in value {
            switch character {
            case "&":
                escaped.append("&amp;")
            case "<":
                escaped.append("&lt;")
            case ">":
                escaped.append("&gt;")
            case "\"":
                escaped.append("&quot;")
            case "'":
                escaped.append("&#39;")
            case "\0":
                escaped.append("␀")
            default:
                escaped.append(character)
            }
        }
        return escaped
    }
}
