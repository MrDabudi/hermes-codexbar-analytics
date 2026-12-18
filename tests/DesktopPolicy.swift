import Foundation
import CryptoKit

// Без сетевых запросов, личного профиля и исполнения файлов обновления.
@main struct DesktopPolicyTests {
    static func main() throws {
        var failures = [String]()
        func expect(_ ok: Bool, _ why: String) { if !ok { failures.append(why) } }
        let file = "Hermes-Analytics-2.10.0-macos-arm64.dmg"
        let link = "https://github.com/MrDabudi/hermes-codexbar-analytics/releases/download/v2.10.0/" + file
        let asset: [String: Any] = ["name": file, "browser_download_url": link,
                                    "digest": "sha256:" + String(repeating: "9", count: 64), "size": 1400]
        func release(_ overrides: [String: Any] = [:]) throws -> Release {
            var sample: [String: Any] = ["tag_name": "v2.10.0", "draft": false, "prerelease": false,
                                         "immutable": true, "assets": [asset]]
            sample.merge(overrides) { _, rhs in rhs }
            return try JSONDecoder().decode(Release.self, from: JSONSerialization.data(withJSONObject: sample))
        }
        let newer = try release().update(for: "2.9.9")
        expect(newer?.browser_download_url == link, "numeric version order")
        let original = Data("example".utf8)
        let digest = "sha256:" + SHA256.hash(data: original).map { String(format: "%02x", $0) }.joined()
        let binary = Release.Asset(name: file, browser_download_url: link, digest: digest, size: original.count)
        expect(binary.matches(original), "valid bytes")
        expect(!binary.matches(Data("exampLe".utf8)), "wrong digest")
        expect(!binary.matches(Data("example!".utf8)), "unexpected size")
        expect(try release().update(for: "2.10.0") == nil, "no update")
        expect(try release().update(for: "2.11.0") == nil, "no downgrade")
        let bad: [[String: Any]] = [["draft": true], ["prerelease": true], ["immutable": false],
                                    ["tag_name": "v02.10.0"], ["tag_name": "v2.10.0-beta"],
                                    ["assets": []], ["assets": [asset, asset]],
                                    ["assets": [asset.merging(["digest": "sha256:00"]) { _, rhs in rhs }]],
                                    ["assets": [asset.merging(["size": -1]) { _, rhs in rhs }]],
                                    ["assets": [asset.merging(["browser_download_url": "https://example.invalid"]) { _, rhs in rhs }]]]
        for (index, item) in bad.enumerated() {
            do { _ = try release(item).update(for: "2.9.9"); failures.append("accepted invalid metadata \(index)") }
            catch { }
        }
        for (address, allowed) in [("http://127.0.0.1:18765/", true), ("http://127.0.0.1:18765/api", true),
                                   ("http://127.0.0.1:18766/", false), ("http://localhost:18765/", false),
                                   ("http://user@127.0.0.1:18765/", false), ("https://example.org", false),
                                   ("file:///tmp/other", false), ("https://127.0.0.1:18765/", false)] {
            expect(isLocalDashboard(URL(string: address)!, port: 18765) == allowed, "origin: \(address)")
        }
        guard failures.isEmpty else {
            for item in failures { print("FAIL: \(item)") }
            exit(1)
        }
        print("Desktop: version order, origin, drafts, asset URL, digest, size, duplicates: OK")
    }
}
