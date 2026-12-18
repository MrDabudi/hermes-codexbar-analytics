import AppKit
import WebKit

// Приложение с настоящим Rust, на синтетической базе, без регистрации в LaunchServices и без Touch ID.
@main struct WindowChecks {
    @MainActor static func main() async {
        umask(0o077)
        let args = CommandLine.arguments
        let home = URL(fileURLWithPath: args[1], isDirectory: true)
        let service = Service(home: home, helpers: URL(fileURLWithPath: args[2], isDirectory: true),
                              resources: URL(fileURLWithPath: args[3], isDirectory: true))
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        let ui = Desktop(service: service, persistent: false)
        ui.setup()
        let profile = home.appendingPathComponent(".hermes", isDirectory: true)
        let port = Int(args[4])!
        await ui.begin(profile: profile, port: port)
        guard let web = ui.web, service.address != nil else {
            print("FAIL: no native dashboard")
            ui.stop()
            exit(1)
        }
        var gate = false
        for _ in 0..<120 {
            let result = try? await web.evaluateJavaScript("document.body.innerText.includes('Доверять приложению') && !!crypto.subtle && !!indexedDB")
            if result as? Bool == true { gate = true; break }
            try? await Task.sleep(for: .milliseconds(150))
        }
        guard gate, web.url?.port == port, !web.isHidden, web.window === ui.window else {
            print("FAIL: WebKit did not render the trust screen")
            ui.stop()
            exit(1)
        }
        if args.count == 7 {
            guard let image = try? await web.takeSnapshot(configuration: nil), let tiff = image.tiffRepresentation,
                  let png = NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:]),
                  (try? png.write(to: URL(fileURLWithPath: args[6]), options: .withoutOverwriting)) != nil else {
                ui.stop(); print("FAIL: cannot capture test WebView"); exit(1)
            }
        }
        ui.window.performClose(nil)
        guard service.address != nil else { print("FAIL: closing stopped service"); exit(1) }
        ui.stop()
        guard service.address == nil, ui.web == nil else { print("FAIL: stop did not lock UI"); exit(1) }
        await ui.begin(profile: profile, port: Int(args[5])!)
        guard service.address == nil, ui.web == nil, service.port == port else {
            ui.stop(); print("FAIL: occupied port accepted"); exit(1)
        }
        print("Desktop: native WebKit trust screen, close, stop, address conflict: OK")
    }
}
