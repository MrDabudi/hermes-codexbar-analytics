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
            let result = try? await web.evaluateJavaScript("!!document.querySelector('.gate button') && !!crypto.subtle && !!indexedDB")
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
        func waitFor(_ predicate: String) async -> Bool {
            for _ in 0..<60 {
                if (try? await web.evaluateJavaScript(predicate)) as? Bool == true { return true }
                try? await Task.sleep(for: .milliseconds(100))
            }
            return false
        }
        guard await waitFor("document.body.innerText.includes('Touch ID') && document.body.innerText.includes('пароль')") else {
            ui.stop(); print("FAIL: no first sign-in instructions"); exit(1)
        }
        let click = "document.querySelector('.gate button').click()"
        _ = try? await web.evaluateJavaScript("""
            window.statuses = [];
            const original = window.fetch.bind(window);
            window.fetch = async (...args) => {
                const response = await original(...args);
                const path = new URL(response.url).pathname;
                if (['/api/v2/access/challenge', '/api/v2/access/finish'].includes(path)) {
                    window.statuses.push(response.status);
                }
                if (path === '/api/v1/overview') window.overviewStatus = response.status;
                return response;
            };
            \(click)
            """)
        guard await waitFor("window.statuses.join(',') === '200,403' && document.querySelector('[role=alert]')?.innerText.includes('macOS') && !document.querySelector('nav')") else {
            let codes = try? await web.evaluateJavaScript("window.statuses.join(',')")
            print("FAIL: first trust attempt did not reach test prompt, HTTP: \(codes as? String ?? "none")")
            ui.stop(); exit(1)
        }
        _ = try? await web.evaluateJavaScript(click)
        guard await waitFor("/[A-F0-9]{4}-[A-F0-9]{4}-[A-F0-9]{4}/.test(document.body.innerText)"),
              await waitFor("window.statuses.join(',') === '200,403,200,200' && window.overviewStatus === 200 && !!document.querySelector('nav') && !document.querySelector('.gate')") else {
            ui.stop(); print("FAIL: native trust retry"); exit(1)
        }
        ui.window.performClose(nil)
        guard service.address != nil else { print("FAIL: closing stopped service"); exit(1) }
        ui.stop()
        guard service.address == nil, ui.web == nil else { print("FAIL: stop did not lock UI"); exit(1) }
        await ui.begin(profile: profile, port: Int(args[5])!)
        guard service.address == nil, ui.web == nil, service.port == port else {
            ui.stop(); print("FAIL: occupied port accepted"); exit(1)
        }
        print("Desktop: WebKit sign-in, test refusal, retry, code, protected overview, close, stop, address conflict: OK")
    }
}
