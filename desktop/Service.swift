import Foundation

@MainActor final class Service {
    private struct Settings: Codable {
        let profile: String
        let port: Int
    }

    private let home: URL
    private let helpers: URL
    private let resources: URL
    private let base: URL
    private var child: Process?
    private var activeURL: URL?
    private let files = FileManager.default
    var onExit: () -> Void = {}

    init(home: URL, helpers: URL, resources: URL) {
        self.home = home
        self.helpers = helpers
        self.resources = resources
        base = home.appendingPathComponent("Library/Application Support/Hermes Analytics v2", isDirectory: true)
    }

    var address: URL? { child?.isRunning == true ? activeURL : nil }
    var busy: Bool { child != nil }
    private var preferences: URL { base.appendingPathComponent("desktop.json") }
    private func owned(_ path: URL, directory: Bool) -> Bool {
        guard let attrs = try? files.attributesOfItem(atPath: path.path),
              attrs[.type] as? FileAttributeType == (directory ? .typeDirectory : .typeRegular),
              attrs[.ownerAccountID] as? UInt32 == getuid(), let mode = attrs[.posixPermissions] as? Int
        else { return false }
        return mode & 0o077 == 0
    }
    private var saved: Settings? {
        guard owned(base, directory: true), owned(preferences, directory: false),
              let data = try? Data(contentsOf: preferences),
              let settings = try? JSONDecoder().decode(Settings.self, from: data),
              settings.profile.hasPrefix("/"), allowsDashboardPort(settings.port) else { return nil }
        return settings
    }
    var port: Int { saved?.port ?? 18765 }
    var profile: URL? { saved.map { URL(fileURLWithPath: $0.profile, isDirectory: true) } }

    func identityFile(for origin: URL) throws -> URL {
        guard address == origin, let port = origin.port, owned(base, directory: true) else { throw DesktopError.storage }
        return base.appendingPathComponent("desktop-\(port).sealed")
    }

    private func prepare() throws -> URL {
        let marker = base.appendingPathComponent(".v2")
        if !files.fileExists(atPath: base.path) {
            try files.createDirectory(at: base, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            try Data().write(to: marker, options: .withoutOverwriting)
        }
        guard owned(base, directory: true), owned(marker, directory: false) else { throw DesktopError.storage }
        let prices = base.appendingPathComponent("pricing-routes.json")
        if !files.fileExists(atPath: prices.path) {
            let data = try Data(contentsOf: resources.appendingPathComponent("pricing-routes.json"))
            try data.write(to: prices, options: .withoutOverwriting)
        }
        guard owned(prices, directory: false) else { throw DesktopError.storage }
        return prices
    }

    func start(profile: URL, port: Int) async throws -> URL {
        guard !busy, profile.isFileURL, allowsDashboardPort(port) else { throw DesktopError.service }
        let prices = try prepare()
        let process = Process()
        process.executableURL = helpers.appendingPathComponent("hermes-analytics")
        process.arguments = ["--port", String(port), "--state", base.appendingPathComponent("state").path,
                             "--feeds", prices.path, "--assets", resources.appendingPathComponent("web").path]
        process.environment = ["HOME": home.path, "HERMES_HOME": profile.path, "PATH": "/usr/bin:/bin"]
        let pipe = Pipe()
        process.standardOutput = pipe
        process.standardInput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        process.terminationHandler = { [weak self] ended in
            Task { @MainActor in
                guard let self, self.child === ended else { return }
                self.child = nil
                self.activeURL = nil
                self.onExit()
            }
        }
        try process.run()
        child = process
        let timeout = Task { [weak self] in
            try await Task.sleep(for: .seconds(45))
            if self?.child === process && self?.activeURL == nil { self?.stop() }
        }
        defer { timeout.cancel() }
        do {
            // Доверяем адресу из pipe собственного процесса после bind, а не ответу чужого /health.
            for try await line in pipe.fileHandleForReading.bytes.lines {
                guard child === process, process.isRunning, line == "http://127.0.0.1:\(port)",
                      let url = URL(string: line) else { throw DesktopError.service }
                let data = try JSONEncoder().encode(Settings(profile: profile.path, port: port))
                try data.write(to: preferences, options: .atomic)
                activeURL = url
                return url
            }
            throw DesktopError.service
        } catch {
            if child === process { stop() }
            throw error
        }
    }

    func stop() {
        guard let process = child else { return }
        child = nil
        activeURL = nil
        if process.isRunning {
            process.terminate()
            process.waitUntilExit()
        }
    }
}
