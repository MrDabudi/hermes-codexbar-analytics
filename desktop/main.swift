import AppKit

@main struct HermesAnalytics {
    @MainActor static func main() {
        umask(0o077)
        let application = NSApplication.shared
        let content = Bundle.main.bundleURL.appendingPathComponent("Contents", isDirectory: true)
        let service = Service(home: FileManager.default.homeDirectoryForCurrentUser,
                              helpers: content.appendingPathComponent("Helpers", isDirectory: true),
                              resources: content.appendingPathComponent("Resources", isDirectory: true))
        let desktop = Desktop(service: service, configuration: .init())
        application.delegate = desktop
        application.setActivationPolicy(.regular)
        withExtendedLifetime(desktop) { application.run() }
    }
}
