import Foundation

@main struct ServiceChecks {
    @MainActor static func main() async {
        umask(0o077)
        let args = CommandLine.arguments
        let home = URL(fileURLWithPath: args[1], isDirectory: true)
        let profile = home.appendingPathComponent(".hermes", isDirectory: true)
        let helpers = URL(fileURLWithPath: args[2], isDirectory: true)
        let resources = URL(fileURLWithPath: args[3], isDirectory: true)
        let port = Int(args[4])!
        let occupied = Int(args[5])!
        func make() -> Service { Service(home: home, helpers: helpers, resources: resources) }
        let first = make()
        defer { first.stop() }
        do {
            let url = try await first.start(profile: profile, port: port)
            guard first.address == url, url.absoluteString == "http://127.0.0.1:\(port)" else { throw DesktopError.service }
            let (health, _) = try await URLSession.shared.data(from: url.appendingPathComponent("health"))
            let status = try JSONSerialization.jsonObject(with: health) as? [String: Any]
            guard status?["ready"] as? Bool == true else { throw DesktopError.storage }
            let other = make()
            defer { other.stop() }
            do {
                _ = try await other.start(profile: profile, port: port)
                print("FAIL: second service")
                exit(1)
            } catch { }
            guard other.address == nil, first.address == url else { throw DesktopError.service }
            first.stop()
            guard first.address == nil, other.port == port, other.profile?.path == profile.path else { throw DesktopError.storage }
            for invalid in [0, 80, 6667, 10080, 65536, occupied] {
                do {
                    _ = try await other.start(profile: profile, port: invalid)
                    print("FAIL: unexpected listener")
                    exit(1)
                } catch { }
                guard other.address == nil, make().port == port else { throw DesktopError.storage }
            }
            _ = try await other.start(profile: profile, port: port)
            other.stop()
            print("Desktop: Rust child, health, occupied port, saved address, stop and restart: OK")
        } catch {
            first.stop()
            print("FAIL: desktop service \(error)")
            exit(1)
        }
    }
}
