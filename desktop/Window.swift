import AppKit
import WebKit

@MainActor final class Desktop: NSObject, NSApplicationDelegate, WKNavigationDelegate, WKDownloadDelegate {
    let service: Service
    let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1100, height: 720),
                          styleMask: [.titled, .closable, .resizable, .miniaturizable], backing: .buffered, defer: false)
    private(set) var web: WKWebView?
    private let config: WKWebViewConfiguration
    private let content = NSView()
    private let status = NSTextField(labelWithString: "Служба остановлена")
    private let message = NSTextField(wrappingLabelWithString: "")
    private let toggle = NSButton(title: "Запустить", target: nil, action: nil)
    private let preferences = NSButton(title: "Подключение…", target: nil, action: nil)
    private let updates = NSButton(title: "Обновления", target: nil, action: nil)
    private let indicator = NSImageView()
    private var starting = false

    init(service: Service, configuration: WKWebViewConfiguration) {
        self.service = service
        self.config = configuration
    }

    func applicationDidFinishLaunching(_ note: Notification) {
        setup()
        window.makeKeyAndOrderFront(nil)
        if let source = service.profile {
            Task { await begin(profile: source, port: service.port) }
        } else {
            configure()
        }
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows visible: Bool) -> Bool {
        window.makeKeyAndOrderFront(nil)
        return true
    }

    func applicationWillTerminate(_ note: Notification) { stop() }

    func setup() {
        window.title = "Hermes Analytics"
        window.isReleasedWhenClosed = false
        window.contentMinSize = NSSize(width: 720, height: 480)
        window.center()
        guard let view = window.contentView else { return }
        let line = NSBox()
        line.boxType = .separator
        status.font = .monospacedDigitSystemFont(ofSize: 12, weight: .medium)
        status.isSelectable = true
        message.alignment = .center
        message.font = .systemFont(ofSize: 16, weight: .medium)
        message.textColor = .secondaryLabelColor
        toggle.target = self
        toggle.action = #selector(toggleService)
        preferences.target = self
        preferences.action = #selector(configure)
        updates.target = self
        updates.action = #selector(checkUpdates)
        let row = NSStackView(views: [indicator, status, NSView(), updates, preferences, toggle])
        row.spacing = 10
        row.alignment = .centerY
        for item in [content, line, row] as [NSView] {
            item.translatesAutoresizingMaskIntoConstraints = false
            view.addSubview(item)
        }
        message.translatesAutoresizingMaskIntoConstraints = false
        content.addSubview(message)
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 16),
            row.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -16),
            row.bottomAnchor.constraint(equalTo: view.bottomAnchor, constant: -10),
            row.heightAnchor.constraint(equalToConstant: 28),
            line.bottomAnchor.constraint(equalTo: row.topAnchor, constant: -9),
            line.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            line.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            content.topAnchor.constraint(equalTo: view.topAnchor),
            content.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            content.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            content.bottomAnchor.constraint(equalTo: line.topAnchor),
            message.widthAnchor.constraint(equalToConstant: 510),
            message.centerXAnchor.constraint(equalTo: content.centerXAnchor),
            message.centerYAnchor.constraint(equalTo: content.centerYAnchor),
        ])
        view.layoutSubtreeIfNeeded()
        service.onExit = { [weak self] in
            self?.idle("Служба завершилась. Запустите её снова или проверьте параметры подключения.")
        }
        idle("Укажите папку Hermes и порт в разделе «Подключение».")
        let menu = NSMenu()
        let app = NSMenu(title: "Hermes Analytics")
        menu.addItem(withTitle: app.title, action: nil, keyEquivalent: "").submenu = app
        app.addItem(withTitle: "Об этом приложении", action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)), keyEquivalent: "")
        app.addItem(withTitle: "Проверить обновления…", action: #selector(checkUpdates), keyEquivalent: "").target = self
        app.addItem(withTitle: "Подключение…", action: #selector(configure), keyEquivalent: ",").target = self
        app.addItem(.separator())
        app.addItem(withTitle: "Закрыть окно", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        app.addItem(withTitle: "Завершить Hermes Analytics", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        let edit = NSMenu(title: "Правка")
        menu.addItem(withTitle: edit.title, action: nil, keyEquivalent: "").submenu = edit
        for (label, command, key) in [("Отменить", "undo:", "z"), ("Вырезать", "cut:", "x"),
                                      ("Скопировать", "copy:", "c"), ("Вставить", "paste:", "v"),
                                      ("Выбрать всё", "selectAll:", "a")] {
            edit.addItem(withTitle: label, action: NSSelectorFromString(command), keyEquivalent: key)
        }
        NSApp.mainMenu = menu
    }

    private func idle(_ detail: String) {
        config.userContentController.removeScriptMessageHandler(forName: DesktopIdentity.name, contentWorld: .page)
        web?.stopLoading()
        web?.navigationDelegate = nil
        web?.removeFromSuperview()
        web = nil
        indicator.image = NSImage(systemSymbolName: "pause.circle", accessibilityDescription: "Остановлено")
        indicator.contentTintColor = .secondaryLabelColor
        message.isHidden = false
        message.stringValue = detail
        status.stringValue = "Служба остановлена"
        toggle.title = "Запустить"
        toggle.isEnabled = !starting
        preferences.isEnabled = !starting
    }

    @objc private func toggleService() {
        if service.busy { stop() }
        else if let source = service.profile { Task { await begin(profile: source, port: service.port) } }
        else { configure() }
    }

    @objc private func configure() {
        guard !starting else { return }
        let dialog = NSAlert()
        dialog.messageText = "Локальная аналитика"
        dialog.informativeText = "Выберите папку Hermes с state.db или профилями. Источники читаются без записи. При смене порта подтвердите вход заново и обновите адрес в CodexBar."
        let field = NSTextField(string: String(service.port))
        let source = NSTextField(labelWithString: (service.profile ?? FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".hermes")).path)
        source.lineBreakMode = .byTruncatingMiddle
        let form = NSStackView(views: [source, NSTextField(labelWithString: "Порт · 1024–65535"), field])
        form.orientation = .vertical
        form.alignment = .leading
        form.frame = NSRect(x: 0, y: 0, width: 340, height: 85)
        field.widthAnchor.constraint(equalToConstant: 120).isActive = true
        source.widthAnchor.constraint(equalToConstant: 340).isActive = true
        dialog.accessoryView = form
        dialog.addButton(withTitle: service.busy ? "Перезапустить" : "Запустить")
        dialog.addButton(withTitle: "Другая папка…")
        dialog.addButton(withTitle: "Отмена").keyEquivalent = "\u{1b}"
        while true {
            switch dialog.runModal() {
            case .alertSecondButtonReturn:
                let panel = NSOpenPanel()
                panel.canChooseDirectories = true
                panel.canChooseFiles = false
                panel.showsHiddenFiles = true
                panel.prompt = "Выбрать"
                if panel.runModal() == .OK, let url = panel.url { source.stringValue = url.path }
            case .alertFirstButtonReturn:
                guard let port = Int(field.stringValue), allowsDashboardPort(port) else {
                    notice("Проверьте порт", "Укажите разрешённый WebKit порт от 1024 до 65535, например 18765."); continue
                }
                let profile = URL(fileURLWithPath: source.stringValue, isDirectory: true)
                let fm = FileManager.default
                guard fm.fileExists(atPath: profile.appendingPathComponent("state.db").path) ||
                      fm.fileExists(atPath: profile.appendingPathComponent("profiles").path) else {
                    notice("Нет источника Hermes", "В выбранной папке нет state.db или profiles. Укажите другую папку.")
                    continue
                }
                let old = service.address == nil ? nil : service.profile
                let previousPort = service.port
                stop()
                Task {
                    await begin(profile: profile, port: port)
                    if service.address == nil, let old {
                        await begin(profile: old, port: previousPort)
                        notice("Подключение не изменено", service.address == nil ? "Проверьте адрес и права доступа." : "Восстановлен предыдущий адрес.")
                    }
                }
                return
            default: return
            }
        }
    }

    func begin(profile: URL, port: Int) async {
        guard !starting, !service.busy else { return }
        starting = true
        toggle.isEnabled = false
        preferences.isEnabled = false
        status.stringValue = "Запуск…"
        message.stringValue = "Подготовка локальной истории…"
        defer { starting = false; toggle.isEnabled = true; preferences.isEnabled = true }
        do {
            let url = try await service.start(profile: profile, port: port)
            guard service.address == url else { throw DesktopError.service }
            let identity = try DesktopIdentity(service: service, origin: url)
            config.userContentController.addScriptMessageHandler(identity, contentWorld: .page, name: DesktopIdentity.name)
            let page = WKWebView(frame: content.bounds, configuration: config)
            identity.web = page
            page.autoresizingMask = [.width, .height]
            page.navigationDelegate = self
            web = page
            content.addSubview(page)
            message.isHidden = true
            status.stringValue = url.absoluteString
            toggle.title = "Остановить"
            indicator.image = NSImage(systemSymbolName: "checkmark.circle.fill", accessibilityDescription: "Работает")
            indicator.contentTintColor = .systemGreen
            page.load(URLRequest(url: url))
        } catch {
            stop()
            idle("Не удалось запустить службу на порту \(port). Проверьте права на папку данных. Если история занята другой службой, остановите её. Для смены порта выберите «Подключение».")
        }
    }

    func stop() {
        idle("Служба остановлена. История сохранена на этом Mac.")
        service.stop()
    }

    // У страницы есть только протокол входа. Она не выбирает файлы и не управляет службой.
    func webView(_ view: WKWebView, decidePolicyFor action: WKNavigationAction,
                 decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
        guard view === web, let port = service.address?.port, let url = action.request.url else {
            decisionHandler(.cancel); return
        }
        if action.shouldPerformDownload, url.scheme == "blob", let origin = view.url,
           isLocalDashboard(origin, port: port), url.absoluteString.hasPrefix("blob:http://127.0.0.1:\(port)/") {
            decisionHandler(.download)
        } else { decisionHandler(isLocalDashboard(url, port: port) ? .allow : .cancel) }
    }

    func webView(_ webView: WKWebView, navigationAction: WKNavigationAction, didBecome download: WKDownload) {
        download.delegate = self
    }

    func download(_ download: WKDownload, decideDestinationUsing response: URLResponse,
                  suggestedFilename: String, completionHandler: @escaping (URL?) -> Void) {
        guard service.address != nil, ["csv", "json"].contains((suggestedFilename as NSString).pathExtension) else {
            completionHandler(nil); return
        }
        let panel = NSSavePanel()
        panel.nameFieldStringValue = (suggestedFilename as NSString).lastPathComponent
        completionHandler(panel.runModal() == .OK ? panel.url : nil)
    }

    func webView(_ view: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        guard view === web, (error as NSError).code != NSURLErrorCancelled else { return }
        idle("Не удалось открыть панель. Проверьте порт в разделе «Подключение» или повторите запуск.")
        service.stop()
    }

    func webViewWebContentProcessDidTerminate(_ view: WKWebView) {
        if view === web, service.address != nil { view.reload() }
    }

    private func notice(_ title: String, _ detail: String) {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = detail
        alert.runModal()
    }

    @objc private func checkUpdates() {
        guard updates.isEnabled, let current = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String else { return }
        updates.isEnabled = false
        updates.title = "Проверяю…"
        Task {
            defer { updates.isEnabled = true; updates.title = "Обновления" }
            let session = URLSession(configuration: .ephemeral)
            defer { session.invalidateAndCancel() }
            do {
                let api = URL(string: "https://api.github.com/repos/\(Release.repository)/releases/latest")!
                var request = URLRequest(url: api, timeoutInterval: 15)
                request.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
                let (data, response) = try await session.data(for: request)
                guard let http = response as? HTTPURLResponse, http.url == api else { throw DesktopError.metadata }
                if http.statusCode == 404 {
                    notice("Выпуск не найден", "Установлена версия \(current). Проверьте доступность проекта на GitHub."); return
                }
                guard http.statusCode == 200, data.count <= 1_048_576 else { throw DesktopError.metadata }
                let release = try JSONDecoder().decode(Release.self, from: data)
                guard let asset = try release.update(for: current) else {
                    notice("Новых версий нет", "Установлена версия \(current)."); return
                }
                let confirm = NSAlert()
                confirm.messageText = "Доступна версия \(release.tag_name)"
                confirm.informativeText = "Скачать и проверить образ? Подпись локальная, нотариализации Apple нет. Приложение не заменяется автоматически."
                confirm.addButton(withTitle: "Скачать…")
                confirm.addButton(withTitle: "Позже")
                guard confirm.runModal() == .alertFirstButtonReturn, let url = URL(string: asset.browser_download_url) else { return }
                let save = NSSavePanel()
                save.nameFieldStringValue = asset.name
                guard save.runModal() == .OK, let file = save.url else { return }
                updates.title = "Загрузка…"
                let (temp, result) = try await session.download(from: url)
                defer { try? FileManager.default.removeItem(at: temp) }
                guard (result as? HTTPURLResponse)?.statusCode == 200, result.url?.scheme == "https" else { throw DesktopError.metadata }
                let bytes = try Data(contentsOf: temp, options: .mappedIfSafe)
                guard asset.matches(bytes) else { throw DesktopError.metadata }
                try FileManager.default.copyItem(at: temp, to: file)
                NSWorkspace.shared.activateFileViewerSelecting([file])
                notice("Образ проверен", "Завершите приложение через ⌘Q и замените его в «Программах». История хранится отдельно.")
            } catch {
                notice("Обновление не применено", "Не удалось получить или проверить выпуск. Проверьте сеть и выберите новое имя файла при сохранении. Текущая установка не менялась.")
            }
        }
    }
}
