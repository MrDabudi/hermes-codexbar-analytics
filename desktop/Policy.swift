import Foundation
import CryptoKit

enum DesktopError: Error { case metadata, storage, service }

struct Release: Decodable {
    static let repository = "MrDabudi/hermes-codexbar-analytics"
    struct Asset: Decodable {
        let name: String
        let browser_download_url: String
        let digest: String?
        let size: Int

        func matches(_ bytes: Data) -> Bool {
            guard bytes.count == size else { return false }
            let hash = SHA256.hash(data: bytes).map { String(format: "%02x", $0) }.joined()
            return digest == "sha256:" + hash
        }
    }
    let tag_name: String
    let draft: Bool
    let prerelease: Bool
    let immutable: Bool
    let assets: [Asset]

    private func parts(_ version: String) throws -> [UInt] {
        let fields = version.split(separator: ".", omittingEmptySubsequences: false)
        guard fields.count == 3 else { throw DesktopError.metadata }
        return try fields.map { field in
            guard let n = UInt(field), String(n) == field else { throw DesktopError.metadata }
            return n
        }
    }

    func update(for current: String) throws -> Asset? {
        guard !draft, !prerelease, immutable, tag_name.hasPrefix("v") else { throw DesktopError.metadata }
        let version = String(tag_name.dropFirst())
        let next = try parts(version)
        let file = "Hermes-Analytics-\(version)-macos-arm64.dmg"
        let matches = assets.filter { $0.name == file }
        guard matches.count == 1, let item = matches.first, (1...268_435_456).contains(item.size),
              item.browser_download_url == "https://github.com/\(Self.repository)/releases/download/\(tag_name)/\(file)",
              let digest = item.digest, digest.utf8.count == 71,
              digest.range(of: "^sha256:[0-9a-f]{64}$", options: .regularExpression) != nil
        else { throw DesktopError.metadata }
        return try parts(current).lexicographicallyPrecedes(next) ? item : nil
    }
}

// Порты из WebKit URL.cpp (portAllowed) в пользовательском диапазоне.
// Системный bind может пройти, хотя браузер не откроет панель.
func allowsDashboardPort(_ port: Int) -> Bool {
    switch port {
    case 1719, 1720, 1723, 2049, 3659, 4045, 4190, 5060, 5061, 6000, 6566, 6665...6669, 6679, 6697, 10080:
        return false
    default: return (1024...65535).contains(port)
    }
}

func isLocalDashboard(_ url: URL, port: Int) -> Bool {
    return url.scheme == "http" && url.host == "127.0.0.1" && url.port == port
        && url.user == nil && url.password == nil
}
