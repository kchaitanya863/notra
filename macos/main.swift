import Cocoa
import Darwin
import WebKit

final class AppDelegate: NSObject,
    NSApplicationDelegate,
    NSWindowDelegate,
    WKNavigationDelegate,
    WKUIDelegate,
    WKScriptMessageHandler,
    WKDownloadDelegate
{
    private static let preferredPort: UInt16 = 47291

    private var window: NSWindow!
    private var webView: WKWebView!
    private var loadingOverlay: NSView?

    private var serverProcess: Process?
    private var stdoutPipe: Pipe?
    private var logFileHandle: FileHandle?
    private let ioLock = NSLock()
    private var stdoutLineBuffer = Data()

    private var serverURL: URL?
    private var serverReady = false
    private var isTerminating = false
    private var startupTimeoutWorkItem: DispatchWorkItem?
    private var activeDownloads: [ObjectIdentifier: WKDownload] = [:]

    private lazy var appSupportDir: URL = {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent("Library/Application Support", isDirectory: true)
        return base.appendingPathComponent("Notra", isDirectory: true)
    }()

    private lazy var dbFileURL: URL = {
        appSupportDir.appendingPathComponent("notra.db")
    }()

    private lazy var logsDir: URL = {
        let base = FileManager.default.urls(for: .libraryDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent("Library", isDirectory: true)
        return base.appendingPathComponent("Logs/Notra", isDirectory: true)
    }()

    private lazy var logFileURL: URL = {
        logsDir.appendingPathComponent("server.log")
    }()

    // MARK: - App Lifecycle

    func applicationDidFinishLaunching(_ notification: Notification) {
        buildMenuBar()
        setupWindowAndWebView()
        startEmbeddedServer()
        NSApp.activate(ignoringOtherApps: true)
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        false
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if !flag {
            window.makeKeyAndOrderFront(nil)
            NSApp.activate(ignoringOtherApps: true)
        }
        return true
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        sender.orderOut(nil)
        return false
    }

    func applicationWillTerminate(_ notification: Notification) {
        ioLock.lock()
        isTerminating = true
        ioLock.unlock()

        startupTimeoutWorkItem?.cancel()
        startupTimeoutWorkItem = nil

        stdoutPipe?.fileHandleForReading.readabilityHandler = nil

        if let proc = serverProcess, proc.isRunning {
            proc.terminate()
            let deadline = Date().addingTimeInterval(1.5)
            while proc.isRunning && Date() < deadline {
                Thread.sleep(forTimeInterval: 0.05)
            }
            if proc.isRunning {
                Darwin.kill(proc.processIdentifier, SIGKILL)
                proc.waitUntilExit()
            }
        }
        serverProcess = nil

        ioLock.lock()
        try? logFileHandle?.close()
        logFileHandle = nil
        ioLock.unlock()
    }

    // MARK: - Window & WebView Setup

    private func setupWindowAndWebView() {
        let contentRect = NSRect(x: 0, y: 0, width: 1360, height: 860)
        window = NSWindow(
            contentRect: contentRect,
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        window.minSize = NSSize(width: 900, height: 600)
        window.center()
        window.setFrameAutosaveName("NotraMainWindow")
        window.title = "Notra"
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = true
        window.isReleasedWhenClosed = false
        window.delegate = self

        let initialDark = NSApp.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        applyWindowTheme(initialDark ? "dark" : "light")

        let config = WKWebViewConfiguration()
        config.websiteDataStore = WKWebsiteDataStore.default()
        config.preferences.setValue(true, forKey: "developerExtrasEnabled")

        let bridgeScript = WKUserScript(
            source: """
            window.__NOTRA_MACOS__ = true;
            document.documentElement.classList.add('notra-macos');
            """,
            injectionTime: .atDocumentStart,
            forMainFrameOnly: true
        )
        config.userContentController.addUserScript(bridgeScript)
        config.userContentController.add(self, name: "notraNative")

        guard let container = window.contentView else { return }

        webView = WKWebView(frame: container.bounds, configuration: config)
        webView.autoresizingMask = [.width, .height]
        webView.navigationDelegate = self
        webView.uiDelegate = self
        webView.allowsMagnification = true
        webView.setValue(false, forKey: "drawsBackground")
        container.addSubview(webView)

        let overlay = buildLoadingOverlay(frame: container.bounds)
        overlay.autoresizingMask = [.width, .height]
        container.addSubview(overlay)
        loadingOverlay = overlay

        window.makeKeyAndOrderFront(nil)
    }

    private func buildLoadingOverlay(frame: NSRect) -> NSView {
        let overlay = NSView(frame: frame)
        let spinner = NSProgressIndicator()
        spinner.style = .spinning
        spinner.controlSize = .regular
        spinner.startAnimation(nil)

        let label = NSTextField(labelWithString: "Starting Notra…")
        label.font = NSFont.systemFont(ofSize: 13, weight: .medium)
        label.textColor = .secondaryLabelColor

        let stack = NSStackView(views: [spinner, label])
        stack.orientation = .vertical
        stack.alignment = .centerX
        stack.spacing = 10
        stack.translatesAutoresizingMaskIntoConstraints = false

        overlay.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.centerXAnchor.constraint(equalTo: overlay.centerXAnchor),
            stack.centerYAnchor.constraint(equalTo: overlay.centerYAnchor),
        ])
        return overlay
    }

    private func applyWindowTheme(_ theme: String) {
        let isDark = (theme == "dark")
        window.appearance = NSAppearance(named: isDark ? .darkAqua : .aqua)
        window.backgroundColor = isDark
            ? NSColor(srgbRed: 0x19 / 255.0, green: 0x19 / 255.0, blue: 0x19 / 255.0, alpha: 1.0)
            : NSColor.white
    }

    // MARK: - Embedded notra-server Process

    private func startEmbeddedServer() {
        do {
            try FileManager.default.createDirectory(at: appSupportDir, withIntermediateDirectories: true)
            try FileManager.default.createDirectory(at: logsDir, withIntermediateDirectories: true)
            if !FileManager.default.fileExists(atPath: logFileURL.path) {
                FileManager.default.createFile(atPath: logFileURL.path, contents: nil)
            }
            let handle = try FileHandle(forWritingTo: logFileURL)
            try handle.truncate(atOffset: 0)
            logFileHandle = handle
        } catch {
            showFatalAlert(
                title: "Failed to Initialize Storage",
                message: "Could not create Notra data or log directories:\n\(error.localizedDescription)"
            )
            return
        }

        guard let execDir = Bundle.main.executableURL?.deletingLastPathComponent(),
              let resDir = Bundle.main.resourceURL else {
            showFatalAlert(
                title: "Corrupted Application Bundle",
                message: "Could not resolve Notra.app bundle paths."
            )
            return
        }

        let serverBin = execDir.appendingPathComponent("notra-server")
        let webDir = resDir.appendingPathComponent("web")

        guard FileManager.default.isExecutableFile(atPath: serverBin.path) else {
            showFatalAlert(
                title: "Missing Embedded Server",
                message: "Expected executable at:\n\(serverBin.path)"
            )
            return
        }

        guard FileManager.default.fileExists(atPath: webDir.appendingPathComponent("index.html").path) else {
            showFatalAlert(
                title: "Missing Web Assets",
                message: "Expected Notra UI resources at:\n\(webDir.path)"
            )
            return
        }

        let proc = Process()
        proc.executableURL = serverBin
        proc.arguments = [
            "--host", "127.0.0.1",
            "--port", String(Self.preferredPort),
            "--fallback-random-port",
            "--db-path", dbFileURL.path,
            "--web-dir", webDir.path,
        ]
        var env = ProcessInfo.processInfo.environment
        if env["RUST_LOG"] == nil {
            env["RUST_LOG"] = "info"
        }
        proc.environment = env

        let pipe = Pipe()
        stdoutPipe = pipe
        proc.standardOutput = pipe
        proc.standardError = logFileHandle ?? FileHandle.nullDevice

        pipe.fileHandleForReading.readabilityHandler = { [weak self] handle in
            let data = handle.availableData
            if data.isEmpty {
                handle.readabilityHandler = nil
                return
            }
            self?.handleServerStdout(data)
        }

        proc.terminationHandler = { [weak self] finished in
            guard let self = self else { return }
            self.ioLock.lock()
            let terminating = self.isTerminating
            self.ioLock.unlock()
            if terminating { return }

            DispatchQueue.main.async {
                self.startupTimeoutWorkItem?.cancel()
                self.startupTimeoutWorkItem = nil
                self.showFatalAlert(
                    title: "Notra Server Stopped Unexpectedly",
                    message: "The local Notra backend exited with status \(finished.terminationStatus).\n\nLog file:\n\(self.logFileURL.path)"
                )
            }
        }

        let timeoutItem = DispatchWorkItem { [weak self] in
            guard let self = self else { return }
            self.ioLock.lock()
            let ready = self.serverReady
            let terminating = self.isTerminating
            self.ioLock.unlock()
            if !ready && !terminating {
                self.showFatalAlert(
                    title: "Notra Timed Out Starting",
                    message: "The embedded Notra backend did not become ready within 15 seconds.\n\nCheck log file:\n\(self.logFileURL.path)"
                )
            }
        }
        startupTimeoutWorkItem = timeoutItem
        DispatchQueue.main.asyncAfter(deadline: .now() + 15.0, execute: timeoutItem)

        do {
            try proc.run()
            serverProcess = proc
        } catch {
            timeoutItem.cancel()
            startupTimeoutWorkItem = nil
            showFatalAlert(
                title: "Failed to Start Notra Backend",
                message: "\(error.localizedDescription)\n\nLog file:\n\(logFileURL.path)"
            )
        }
    }

    private func handleServerStdout(_ data: Data) {
        var detectedURL: URL?

        ioLock.lock()
        try? logFileHandle?.write(contentsOf: data)
        if !serverReady {
            stdoutLineBuffer.append(data)
            while let idx = stdoutLineBuffer.firstIndex(of: 0x0A) {
                let lineData = Data(stdoutLineBuffer[stdoutLineBuffer.startIndex..<idx])
                stdoutLineBuffer.removeSubrange(stdoutLineBuffer.startIndex...idx)
                if let line = String(data: lineData, encoding: .utf8)?
                    .trimmingCharacters(in: .whitespacesAndNewlines),
                   line.hasPrefix("NOTRA_READY_URL=") {
                    let rawURL = String(line.dropFirst("NOTRA_READY_URL=".count))
                        .trimmingCharacters(in: .whitespacesAndNewlines)
                    if let parsed = URL(string: rawURL) {
                        detectedURL = parsed
                        serverReady = true
                        stdoutLineBuffer.removeAll(keepingCapacity: false)
                        break
                    }
                }
            }
        }
        ioLock.unlock()

        if let url = detectedURL {
            DispatchQueue.main.async { [weak self] in
                self?.onServerReady(url: url)
            }
        }
    }

    private func onServerReady(url: URL) {
        startupTimeoutWorkItem?.cancel()
        startupTimeoutWorkItem = nil
        serverURL = url
        webView.load(URLRequest(url: url))
    }

    // MARK: - WKScriptMessageHandler

    func userContentController(
        _ userContentController: WKUserContentController,
        didReceive message: WKScriptMessage
    ) {
        guard message.name == "notraNative",
              let body = message.body as? [String: Any],
              let type = body["type"] as? String else {
            return
        }

        switch type {
        case "themeChanged":
            if let theme = body["theme"] as? String {
                applyWindowTheme(theme)
            }
        case "dragWindow":
            if let event = NSApp.currentEvent,
               event.type == .leftMouseDown || event.type == .leftMouseDragged {
                window.performDrag(with: event)
            }
        case "toggleZoom":
            window.performZoom(nil)
        case "saveFile":
            let filename = (body["filename"] as? String) ?? "notra-workspace.json"
            let content = (body["content"] as? String) ?? ""
            let panel = NSSavePanel()
            panel.nameFieldStringValue = filename
            panel.canCreateDirectories = true
            if let downloads = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first {
                panel.directoryURL = downloads
            }
            panel.beginSheetModal(for: window) { [weak self] response in
                guard response == .OK, let destURL = panel.url else { return }
                do {
                    try content.write(to: destURL, atomically: true, encoding: .utf8)
                } catch {
                    self?.showInfoAlert(title: "Export Failed", message: error.localizedDescription)
                }
            }
        default:
            break
        }
    }

    // MARK: - WKNavigationDelegate

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        loadingOverlay?.isHidden = true
        loadingOverlay?.removeFromSuperview()
        loadingOverlay = nil
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        let nsErr = error as NSError
        if nsErr.domain == NSURLErrorDomain && nsErr.code == NSURLErrorCancelled { return }
        loadingOverlay?.isHidden = true
    }

    func webView(
        _ webView: WKWebView,
        didFailProvisionalNavigation navigation: WKNavigation!,
        withError error: Error
    ) {
        let nsErr = error as NSError
        if nsErr.domain == NSURLErrorDomain && nsErr.code == NSURLErrorCancelled { return }
        showInfoAlert(title: "Failed to Load Notra", message: error.localizedDescription)
    }

    func webView(
        _ webView: WKWebView,
        decidePolicyFor navigationAction: WKNavigationAction,
        decisionHandler: @escaping (WKNavigationActionPolicy) -> Void
    ) {
        if navigationAction.shouldPerformDownload {
            decisionHandler(.download)
            return
        }

        guard let url = navigationAction.request.url else {
            decisionHandler(.allow)
            return
        }

        let scheme = url.scheme?.lowercased() ?? ""
        if scheme == "about" || scheme == "blob" || scheme == "data" {
            decisionHandler(.allow)
            return
        }

        if scheme == "http" || scheme == "https" {
            if isLocalServerURL(url) {
                decisionHandler(.allow)
            } else {
                NSWorkspace.shared.open(url)
                decisionHandler(.cancel)
            }
            return
        }

        NSWorkspace.shared.open(url)
        decisionHandler(.cancel)
    }

    func webView(
        _ webView: WKWebView,
        decidePolicyFor navigationResponse: WKNavigationResponse,
        decisionHandler: @escaping (WKNavigationResponsePolicy) -> Void
    ) {
        if !navigationResponse.canShowMIMEType {
            decisionHandler(.download)
            return
        }
        if let httpResp = navigationResponse.response as? HTTPURLResponse,
           let disp = httpResp.value(forHTTPHeaderField: "Content-Disposition"),
           disp.lowercased().contains("attachment") {
            decisionHandler(.download)
            return
        }
        decisionHandler(.allow)
    }

    func webView(
        _ webView: WKWebView,
        navigationAction: WKNavigationAction,
        didBecome download: WKDownload
    ) {
        download.delegate = self
        activeDownloads[ObjectIdentifier(download)] = download
    }

    func webView(
        _ webView: WKWebView,
        navigationResponse: WKNavigationResponse,
        didBecome download: WKDownload
    ) {
        download.delegate = self
        activeDownloads[ObjectIdentifier(download)] = download
    }

    // MARK: - WKUIDelegate

    func webView(
        _ webView: WKWebView,
        createWebViewWith configuration: WKWebViewConfiguration,
        for navigationAction: WKNavigationAction,
        windowFeatures: WKWindowFeatures
    ) -> WKWebView? {
        if let url = navigationAction.request.url {
            if isLocalServerURL(url) {
                if url.path.hasPrefix("/api/v1/export/") || navigationAction.shouldPerformDownload {
                    webView.startDownload(using: navigationAction.request) { [weak self] download in
                        guard let self = self else { return }
                        download.delegate = self
                        self.activeDownloads[ObjectIdentifier(download)] = download
                    }
                } else {
                    webView.load(navigationAction.request)
                }
            } else if let scheme = url.scheme?.lowercased(), scheme == "http" || scheme == "https" {
                NSWorkspace.shared.open(url)
            }
        }
        return nil
    }

    func webView(
        _ webView: WKWebView,
        runJavaScriptAlertPanelWithMessage message: String,
        initiatedByFrame frame: WKFrameInfo,
        completionHandler: @escaping () -> Void
    ) {
        let alert = NSAlert()
        alert.messageText = "Notra"
        alert.informativeText = message
        alert.alertStyle = .informational
        alert.addButton(withTitle: "OK")
        if window.isVisible {
            alert.beginSheetModal(for: window) { _ in
                completionHandler()
            }
        } else {
            alert.runModal()
            completionHandler()
        }
    }

    func webView(
        _ webView: WKWebView,
        runJavaScriptConfirmPanelWithMessage message: String,
        initiatedByFrame frame: WKFrameInfo,
        completionHandler: @escaping (Bool) -> Void
    ) {
        let alert = NSAlert()
        alert.messageText = "Notra"
        alert.informativeText = message
        alert.alertStyle = .informational
        alert.addButton(withTitle: "OK")
        alert.addButton(withTitle: "Cancel")
        if window.isVisible {
            alert.beginSheetModal(for: window) { response in
                completionHandler(response == .alertFirstButtonReturn)
            }
        } else {
            let response = alert.runModal()
            completionHandler(response == .alertFirstButtonReturn)
        }
    }

    func webView(
        _ webView: WKWebView,
        runJavaScriptTextInputPanelWithPrompt prompt: String,
        defaultText: String?,
        initiatedByFrame frame: WKFrameInfo,
        completionHandler: @escaping (String?) -> Void
    ) {
        let alert = NSAlert()
        alert.messageText = "Notra"
        alert.informativeText = prompt
        alert.alertStyle = .informational
        let input = NSTextField(frame: NSRect(x: 0, y: 0, width: 300, height: 24))
        input.stringValue = defaultText ?? ""
        alert.accessoryView = input
        alert.addButton(withTitle: "OK")
        alert.addButton(withTitle: "Cancel")
        alert.window.initialFirstResponder = input

        if window.isVisible {
            alert.beginSheetModal(for: window) { response in
                completionHandler(response == .alertFirstButtonReturn ? input.stringValue : nil)
            }
        } else {
            alert.layout()
            alert.window.makeFirstResponder(input)
            let response = alert.runModal()
            completionHandler(response == .alertFirstButtonReturn ? input.stringValue : nil)
        }
    }

    func webView(
        _ webView: WKWebView,
        runOpenPanelWith parameters: WKOpenPanelParameters,
        initiatedByFrame frame: WKFrameInfo,
        completionHandler: @escaping ([URL]?) -> Void
    ) {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = parameters.allowsMultipleSelection
        panel.canChooseDirectories = parameters.allowsDirectories
        panel.canChooseFiles = true
        if window.isVisible {
            panel.beginSheetModal(for: window) { response in
                completionHandler(response == .OK ? panel.urls : nil)
            }
        } else {
            let response = panel.runModal()
            completionHandler(response == .OK ? panel.urls : nil)
        }
    }

    // MARK: - WKDownloadDelegate

    func download(
        _ download: WKDownload,
        decideDestinationUsing response: URLResponse,
        suggestedFilename: String,
        completionHandler: @escaping (URL?) -> Void
    ) {
        DispatchQueue.main.async { [weak self] in
            guard let self = self else {
                completionHandler(nil)
                return
            }
            let panel = NSSavePanel()
            panel.nameFieldStringValue = suggestedFilename.isEmpty ? "notra-export" : suggestedFilename
            panel.canCreateDirectories = true
            if let downloads = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first {
                panel.directoryURL = downloads
            }
            let handleResult: (NSApplication.ModalResponse) -> Void = { res in
                if res == .OK, let destURL = panel.url {
                    try? FileManager.default.removeItem(at: destURL)
                    completionHandler(destURL)
                } else {
                    completionHandler(nil)
                }
            }
            if let win = self.window, win.isVisible {
                panel.beginSheetModal(for: win, completionHandler: handleResult)
            } else {
                handleResult(panel.runModal())
            }
        }
    }

    func downloadDidFinish(_ download: WKDownload) {
        activeDownloads.removeValue(forKey: ObjectIdentifier(download))
    }

    func download(_ download: WKDownload, didFailWithError error: Error, resumeData: Data?) {
        activeDownloads.removeValue(forKey: ObjectIdentifier(download))
        let nsErr = error as NSError
        if nsErr.domain == NSURLErrorDomain && nsErr.code == NSURLErrorCancelled {
            return
        }
        DispatchQueue.main.async { [weak self] in
            self?.showInfoAlert(title: "Download Failed", message: error.localizedDescription)
        }
    }

    // MARK: - Helpers

    private func isLocalServerURL(_ url: URL) -> Bool {
        guard let base = serverURL,
              let scheme = url.scheme?.lowercased(),
              scheme == "http" || scheme == "https" else {
            return false
        }
        let host = url.host?.lowercased() ?? ""
        let baseHost = base.host?.lowercased() ?? "127.0.0.1"
        let isLocalHost = (host == baseHost || host == "127.0.0.1" || host == "localhost")
        return isLocalHost && url.port == base.port
    }

    private func evalDesktop(_ call: String) {
        window.makeKeyAndOrderFront(nil)
        webView.evaluateJavaScript("window.__notraDesktop?.\(call);", completionHandler: nil)
    }

    private func showInfoAlert(title: String, message: String) {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = message
        alert.alertStyle = .warning
        alert.addButton(withTitle: "OK")
        if window != nil && window.isVisible {
            alert.beginSheetModal(for: window, completionHandler: nil)
        } else {
            alert.runModal()
        }
    }

    private func showFatalAlert(title: String, message: String) {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = message
        alert.alertStyle = .critical
        alert.addButton(withTitle: "Quit")
        alert.runModal()
        NSApp.terminate(nil)
    }

    // MARK: - Native Menu Bar

    private func makeMenuItem(
        title: String,
        action: Selector?,
        keyEquivalent: String,
        modifiers: NSEvent.ModifierFlags = [.command],
        target: AnyObject?
    ) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: action, keyEquivalent: keyEquivalent)
        item.keyEquivalentModifierMask = keyEquivalent.isEmpty ? [] : modifiers
        item.target = target
        return item
    }

    private func buildMenuBar() {
        let mainMenu = NSMenu()

        // App menu
        let appMenuItem = NSMenuItem()
        mainMenu.addItem(appMenuItem)
        let appMenu = NSMenu()
        appMenuItem.submenu = appMenu

        appMenu.addItem(makeMenuItem(
            title: "About Notra",
            action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)),
            keyEquivalent: "",
            target: NSApp
        ))
        appMenu.addItem(NSMenuItem.separator())
        appMenu.addItem(makeMenuItem(
            title: "Storage & Backups…",
            action: #selector(menuOpenSync),
            keyEquivalent: ",",
            target: self
        ))
        appMenu.addItem(makeMenuItem(
            title: "Toggle Dark / Light Mode",
            action: #selector(menuToggleTheme),
            keyEquivalent: "l",
            modifiers: [.command, .shift],
            target: self
        ))
        appMenu.addItem(NSMenuItem.separator())
        appMenu.addItem(makeMenuItem(
            title: "Hide Notra",
            action: #selector(NSApplication.hide(_:)),
            keyEquivalent: "h",
            target: NSApp
        ))
        appMenu.addItem(makeMenuItem(
            title: "Hide Others",
            action: #selector(NSApplication.hideOtherApplications(_:)),
            keyEquivalent: "h",
            modifiers: [.command, .option],
            target: NSApp
        ))
        appMenu.addItem(makeMenuItem(
            title: "Show All",
            action: #selector(NSApplication.unhideAllApplications(_:)),
            keyEquivalent: "",
            target: NSApp
        ))
        appMenu.addItem(NSMenuItem.separator())
        appMenu.addItem(makeMenuItem(
            title: "Quit Notra",
            action: #selector(NSApplication.terminate(_:)),
            keyEquivalent: "q",
            target: NSApp
        ))

        // File menu
        let fileMenuItem = NSMenuItem()
        mainMenu.addItem(fileMenuItem)
        let fileMenu = NSMenu(title: "File")
        fileMenuItem.submenu = fileMenu

        fileMenu.addItem(makeMenuItem(
            title: "New Page",
            action: #selector(menuNewPage),
            keyEquivalent: "n",
            target: self
        ))
        fileMenu.addItem(makeMenuItem(
            title: "Quick Search…",
            action: #selector(menuOpenSearch),
            keyEquivalent: "k",
            target: self
        ))
        fileMenu.addItem(makeMenuItem(
            title: "Templates…",
            action: #selector(menuOpenTemplates),
            keyEquivalent: "",
            target: self
        ))
        fileMenu.addItem(makeMenuItem(
            title: "Knowledge Graph",
            action: #selector(menuOpenGraph),
            keyEquivalent: "g",
            modifiers: [.command, .shift],
            target: self
        ))
        fileMenu.addItem(makeMenuItem(
            title: "Import Markdown…",
            action: #selector(menuOpenImport),
            keyEquivalent: "",
            target: self
        ))
        fileMenu.addItem(NSMenuItem.separator())
        fileMenu.addItem(makeMenuItem(
            title: "Open Data Folder in Finder",
            action: #selector(menuOpenDataFolder),
            keyEquivalent: "o",
            modifiers: [.command, .shift],
            target: self
        ))
        fileMenu.addItem(NSMenuItem.separator())
        fileMenu.addItem(makeMenuItem(
            title: "Close Window",
            action: #selector(NSWindow.performClose(_:)),
            keyEquivalent: "w",
            target: nil
        ))

        // Edit menu (responder chain targets WKWebView)
        let editMenuItem = NSMenuItem()
        mainMenu.addItem(editMenuItem)
        let editMenu = NSMenu(title: "Edit")
        editMenuItem.submenu = editMenu

        editMenu.addItem(makeMenuItem(
            title: "Undo",
            action: Selector(("undo:")),
            keyEquivalent: "z",
            target: nil
        ))
        editMenu.addItem(makeMenuItem(
            title: "Redo",
            action: Selector(("redo:")),
            keyEquivalent: "z",
            modifiers: [.command, .shift],
            target: nil
        ))
        editMenu.addItem(NSMenuItem.separator())
        editMenu.addItem(makeMenuItem(
            title: "Cut",
            action: #selector(NSText.cut(_:)),
            keyEquivalent: "x",
            target: nil
        ))
        editMenu.addItem(makeMenuItem(
            title: "Copy",
            action: #selector(NSText.copy(_:)),
            keyEquivalent: "c",
            target: nil
        ))
        editMenu.addItem(makeMenuItem(
            title: "Paste",
            action: #selector(NSText.paste(_:)),
            keyEquivalent: "v",
            target: nil
        ))
        editMenu.addItem(makeMenuItem(
            title: "Paste and Match Style",
            action: Selector(("pasteAsPlainText:")),
            keyEquivalent: "v",
            modifiers: [.command, .option, .shift],
            target: nil
        ))
        editMenu.addItem(makeMenuItem(
            title: "Select All",
            action: #selector(NSText.selectAll(_:)),
            keyEquivalent: "a",
            target: nil
        ))

        // View menu
        let viewMenuItem = NSMenuItem()
        mainMenu.addItem(viewMenuItem)
        let viewMenu = NSMenu(title: "View")
        viewMenuItem.submenu = viewMenu

        viewMenu.addItem(makeMenuItem(
            title: "Toggle Sidebar",
            action: #selector(menuToggleSidebar),
            keyEquivalent: "\\",
            target: self
        ))
        viewMenu.addItem(NSMenuItem.separator())
        viewMenu.addItem(makeMenuItem(
            title: "Actual Size",
            action: #selector(menuZoomReset),
            keyEquivalent: "0",
            target: self
        ))
        viewMenu.addItem(makeMenuItem(
            title: "Zoom In",
            action: #selector(menuZoomIn),
            keyEquivalent: "=",
            target: self
        ))
        viewMenu.addItem(makeMenuItem(
            title: "Zoom Out",
            action: #selector(menuZoomOut),
            keyEquivalent: "-",
            target: self
        ))
        viewMenu.addItem(NSMenuItem.separator())
        viewMenu.addItem(makeMenuItem(
            title: "Reload",
            action: #selector(menuReload),
            keyEquivalent: "r",
            target: self
        ))
        viewMenu.addItem(makeMenuItem(
            title: "Enter Full Screen",
            action: #selector(NSWindow.toggleFullScreen(_:)),
            keyEquivalent: "f",
            modifiers: [.command, .control],
            target: nil
        ))

        // Window menu
        let windowMenuItem = NSMenuItem()
        mainMenu.addItem(windowMenuItem)
        let windowMenu = NSMenu(title: "Window")
        windowMenuItem.submenu = windowMenu
        NSApp.windowsMenu = windowMenu

        windowMenu.addItem(makeMenuItem(
            title: "Minimize",
            action: #selector(NSWindow.performMiniaturize(_:)),
            keyEquivalent: "m",
            target: nil
        ))
        windowMenu.addItem(makeMenuItem(
            title: "Zoom",
            action: #selector(NSWindow.performZoom(_:)),
            keyEquivalent: "",
            target: nil
        ))
        windowMenu.addItem(NSMenuItem.separator())
        windowMenu.addItem(makeMenuItem(
            title: "Bring All to Front",
            action: #selector(NSApplication.arrangeInFront(_:)),
            keyEquivalent: "",
            target: NSApp
        ))

        // Help menu
        let helpMenuItem = NSMenuItem()
        mainMenu.addItem(helpMenuItem)
        let helpMenu = NSMenu(title: "Help")
        helpMenuItem.submenu = helpMenu
        NSApp.helpMenu = helpMenu

        helpMenu.addItem(makeMenuItem(
            title: "Notra on GitHub",
            action: #selector(menuOpenGitHub),
            keyEquivalent: "",
            target: self
        ))

        NSApp.mainMenu = mainMenu
    }

    // MARK: - Menu Actions

    @objc private func menuNewPage() { evalDesktop("newPage()") }
    @objc private func menuOpenSearch() { evalDesktop("openSearch()") }
    @objc private func menuOpenTemplates() { evalDesktop("openTemplates()") }
    @objc private func menuOpenGraph() { evalDesktop("openGraph()") }
    @objc private func menuOpenSync() { evalDesktop("openSync()") }
    @objc private func menuOpenImport() { evalDesktop("openImport()") }
    @objc private func menuToggleTheme() { evalDesktop("toggleTheme()") }
    @objc private func menuToggleSidebar() { evalDesktop("toggleSidebar()") }

    @objc private func menuZoomReset() { webView.magnification = 1.0 }
    @objc private func menuZoomIn() { webView.magnification = min(webView.magnification + 0.1, 2.5) }
    @objc private func menuZoomOut() { webView.magnification = max(webView.magnification - 0.1, 0.5) }
    @objc private func menuReload() { webView.reload() }

    @objc private func menuOpenDataFolder() {
        try? FileManager.default.createDirectory(at: appSupportDir, withIntermediateDirectories: true)
        if FileManager.default.fileExists(atPath: dbFileURL.path) {
            NSWorkspace.shared.activateFileViewerSelecting([dbFileURL])
        } else {
            NSWorkspace.shared.open(appSupportDir)
        }
    }

    @objc private func menuOpenGitHub() {
        if let url = URL(string: "https://github.com/kchaitanya863/notra") {
            NSWorkspace.shared.open(url)
        }
    }
}

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let appDelegate = AppDelegate()
app.delegate = appDelegate
app.run()
