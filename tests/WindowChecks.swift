import AppKit
import CryptoKit
import WebKit

// Приложение с настоящим Rust, на синтетической базе, без регистрации в LaunchServices и без Touch ID.
@main struct WindowChecks {
    @MainActor static func checkSigningScope() throws {
        let origin = URL(string: "http://127.0.0.1:18765")!
        let nonce = String(repeating: "A", count: 43)
        let key = String(repeating: "B", count: 87)
        let now = Int(Date().timeIntervalSince1970)
        let login: [Any] = ["HA2", nonce, origin.absoluteString, "login", nonce, key, now + 30, NSNull()]
        func check(_ fields: [Any]) throws -> Bool {
            let bytes = try JSONSerialization.data(withJSONObject: fields, options: .withoutEscapingSlashes)
            let text = bytes.base64EncodedString().replacingOccurrences(of: "=", with: "")
                .replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_")
            let request = ["challenge": text, "purpose": "login", "id": nonce, "phrase": ""]
            do {
                return try DesktopIdentity.checkedChallenge(request, origin: origin, purpose: "login", publicKey: key) == bytes
            } catch DesktopError.service { return false }
        }
        guard try check(login) else { throw DesktopError.service }
        let invalid: [(Int, Any)] = [(0, "other"), (1, String(repeating: "B", count: 43)),
                                     (2, "http://127.0.0.1:18766"), (3, "enroll"), (4, "bad id"),
                                     (5, "other key"), (6, now - 1), (6, now + 500), (7, "extra")]
        for (position, value) in invalid {
            var changed = login
            changed[position] = value
            if try check(changed) {
                print("FAIL: signing scope accepted invalid field \(position)")
                throw DesktopError.service
            }
        }
        if try check(login + ["extra"]) { throw DesktopError.service }
    }

    @MainActor static func main() async {
        umask(0o077)
        do { try checkSigningScope() }
        catch { print("FAIL: signature scope"); exit(1) }
        let args = CommandLine.arguments
        let home = URL(fileURLWithPath: args[1], isDirectory: true)
        let service = Service(home: home, helpers: URL(fileURLWithPath: args[2], isDirectory: true),
                              resources: URL(fileURLWithPath: args[3], isDirectory: true))
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        let observe = """
            window.statuses = [];
            window.keyReads = 0;
            indexedDB.open = () => { window.keyReads++; throw new Error('Unexpected browser identity'); };
            const original = window.fetch.bind(window);
            window.fetch = async (...args) => {
                const response = await original(...args);
                const path = new URL(response.url).pathname;
                if (['/api/v2/access/challenge', '/api/v2/access/finish'].includes(path)) {
                    window.statuses.push(response.status);
                }
                if (path === '/api/v1/overview') window.overviewStatus = response.status;
                if (path === '/api/v2/access/revoke') window.revokeStatus = response.status;
                return response;
            };
            """
        config.userContentController.addUserScript(WKUserScript(source: observe, injectionTime: .atDocumentStart, forMainFrameOnly: true))
        let ui = Desktop(service: service, configuration: config)
        ui.setup()
        let profile = home.appendingPathComponent(".hermes", isDirectory: true)
        let port = Int(args[4])!
        await ui.begin(profile: profile, port: port)
        guard let web = ui.web, service.address != nil else {
            print("FAIL: no native dashboard")
            ui.stop()
            exit(1)
        }
        let phase = args[6]
        let watchdog = Task { @MainActor in
            try await Task.sleep(for: .seconds(45))
            print("FAIL: timeout at \(phase)")
            ui.stop()
            exit(1)
        }
        defer { watchdog.cancel() }
        func waitFor(_ predicate: String) async -> Bool {
            for _ in 0..<120 {
                if (try? await web.evaluateJavaScript(predicate)) as? Bool == true { return true }
                try? await Task.sleep(for: .milliseconds(100))
            }
            return false
        }
        let gate = "!!document.querySelector('.gate button') && !document.querySelector('nav')"
        if phase == "unsafe" {
            guard await waitFor("\(gate) && !!document.querySelector('.gate [role=alert]') && window.statuses.length === 0 && window.keyReads === 0") else {
                ui.stop(); print("FAIL: unsafe native credential not rejected"); exit(1)
            }
            ui.stop(); print("Desktop: unsafe reference blocked before authentication: OK")
            return
        }
        if phase == "reopen" {
            if SecureEnclave.isAvailable {
                guard await waitFor("window.statuses.join(',') === '200,200' && window.overviewStatus === 200 && window.keyReads === 0 && !!document.querySelector('nav')") else {
                    ui.stop(); print("FAIL: no automatic sign-in after cold restart"); exit(1)
                }
                for label in ["Настройки", "Отозвать", "Подтвердить отзыв"] {
                    guard await waitFor("""
                        (() => {
                            const item = [...document.querySelectorAll('button')].find(x =>
                                (x.getAttribute('aria-label') || x.innerText.trim()) === '\(label)');
                            if (!item || item.disabled) return false;
                            item.click(); return true;
                        })()
                        """) else {
                        ui.stop(); print("FAIL: cannot select \(label)"); exit(1)
                    }
                }
                guard await waitFor("window.revokeStatus === 200 && window.keyReads === 0") else {
                    ui.stop(); print("FAIL: no confirmed self-revocation"); exit(1)
                }
            }
            guard await waitFor(gate) else { ui.stop(); print("FAIL: unlocked after revoke or missing hardware"); exit(1) }
            ui.stop()
            print(SecureEnclave.isAvailable ? "Desktop: secure restart without prompt and self-revoke: OK" : "Desktop: temporary identity did not persist: OK")
            return
        }
        guard await waitFor(gate), web.url?.port == port, !web.isHidden, web.window === ui.window else {
            ui.stop(); print("FAIL: WebKit did not render the trust screen"); exit(1)
        }
        if args.count == 8 {
            guard let image = try? await web.takeSnapshot(configuration: nil), let tiff = image.tiffRepresentation,
                  let png = NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:]),
                  (try? png.write(to: URL(fileURLWithPath: args[7]), options: .withoutOverwriting)) != nil else {
                ui.stop(); print("FAIL: cannot capture test WebView"); exit(1)
            }
        }
        guard await waitFor("document.body.innerText.includes('Touch ID') && document.body.innerText.includes('пароль') && document.body.innerText.includes('автоматически')") else {
            ui.stop(); print("FAIL: no first sign-in instructions"); exit(1)
        }
        let click = "document.querySelector('.gate button').click()"
        _ = try? await web.evaluateJavaScript(click)
        guard await waitFor("window.keyReads > 0 || window.statuses.length > 0"),
              (try? await web.evaluateJavaScript("window.keyReads === 0")) as? Bool == true else {
            ui.stop(); print("FAIL: desktop still opens the WebCrypto key store before the challenge"); exit(1)
        }
        if phase == "retry" {
            guard await waitFor("window.statuses.join(',') === '200,403' && document.querySelector('[role=alert]')?.innerText.includes('macOS') && !document.querySelector('nav')") else {
                ui.stop(); print("FAIL: denial did not lock UI"); exit(1)
            }
            _ = try? await web.evaluateJavaScript(click)
        }
        let codes = phase == "retry" ? "200,403,200,200" : "200,200"
        guard await waitFor("/[A-F0-9]{4}-[A-F0-9]{4}-[A-F0-9]{4}/.test(document.body.innerText)"),
              await waitFor("window.statuses.join(',') === '\(codes)' && window.overviewStatus === 200 && !!document.querySelector('nav') && !document.querySelector('.gate')") else {
            let statuses = try? await web.evaluateJavaScript("window.statuses.join(',')")
            ui.stop(); print("FAIL: native \(phase), HTTP: \(statuses as? String ?? "none")"); exit(1)
        }
        guard (try? await web.evaluateJavaScript("window.keyReads === 0")) as? Bool == true else {
            ui.stop(); print("FAIL: desktop still opens the WebCrypto key store"); exit(1)
        }
        ui.window.performClose(nil)
        guard service.address != nil else { print("FAIL: closing stopped service"); exit(1) }
        ui.stop()
        guard service.address == nil, ui.web == nil else { print("FAIL: stop did not lock UI"); exit(1) }
        await ui.begin(profile: profile, port: Int(args[5])!)
        guard service.address == nil, ui.web == nil, service.port == port else {
            ui.stop(); print("FAIL: occupied port accepted"); exit(1)
        }
        print("Desktop: WebKit \(phase), code, protected overview, no IndexedDB sign-in, close, stop, address conflict: OK")
    }
}
