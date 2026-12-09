import AppKit
import SwiftUI

@main
enum PalveniNodeMain {
    static func main() {
        if CommandLine.arguments.contains("--smoke-test") {
            exit(runSmokeTest())
        }
        let app = NSApplication.shared
        let delegate = AppDelegate()
        app.delegate = delegate
        app.run()
    }

    private static func runSmokeTest() -> Int32 {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("palveni-macos-smoke-\(ProcessInfo.processInfo.processIdentifier)")
        defer { try? FileManager.default.removeItem(at: tempDir) }
        do {
            try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
            let settings = NodeSettingsInput(
                controlUrl: defaultControlUrl(),
                serverKey: defaultServerKey(),
                name: "MacSmokeNode",
                port: 0,
                bindIps: [],
                dnsServers: []
            )
            try validateNodeSettings(settings: settings)
            let ctl = try PalveniNodeController(dataDir: tempDir.path, settings: settings)
            let snap = ctl.status()
            guard snap.name == "MacSmokeNode", !snap.nodeKey.isEmpty else {
                return 2
            }
            let added = try ctl.addService(
                name: "SmokeWeb",
                target: "127.0.0.1:18080",
                kind: "http",
                id: nil
            )
            let list = try ctl.listServices()
            guard list.contains(where: { $0.id == added.id }) else {
                return 3
            }
            ctl.stop()
            return 0
        } catch {
            fputs("smoke-test error: \(error)\n", stderr)
            return 1
        }
    }
}

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
    private var store: NodeStore!
    private var statusBar: StatusBarController!
    private var window: NSWindow?
    private var isQuitting = false

    func applicationDidFinishLaunching(_ notification: Notification) {
        let launchedSilently = CommandLine.arguments.contains("--launched-at-login")
            || CommandLine.arguments.contains("--minimized")

        store = NodeStore()
        statusBar = StatusBarController(
            store: store,
            onOpenWindow: { [weak self] in
                self?.showMainWindow()
            },
            onQuit: { [weak self] in
                self?.quitApp()
            }
        )
        store.onMenuStateChanged = { [weak self] in
            self?.statusBar.rebuild()
        }
        store.onDockPolicyChanged = { [weak self] in
            self?.applyActivationPolicy()
        }

        installMainMenu()

        if launchedSilently {
            applyActivationPolicy()
        } else {
            showMainWindow()
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        false
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if !flag {
            showMainWindow()
        }
        return true
    }

    func applicationWillTerminate(_ notification: Notification) {
        store?.shutdown()
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        if isQuitting {
            return true
        }
        sender.orderOut(nil)
        applyActivationPolicy()
        return false
    }

    private func showMainWindow() {
        NSApp.setActivationPolicy(.regular)
        if window == nil {
            let hosting = NSHostingController(rootView: MainContentView(store: store))
            let win = NSWindow(contentViewController: hosting)
            win.title = "Palveni Node"
            win.styleMask = [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView]
            win.toolbarStyle = .unified
            win.setContentSize(NSSize(width: 820, height: 540))
            win.center()
            win.setFrameAutosaveName("PalveniNodeMainWindow")
            win.isReleasedWhenClosed = false
            win.delegate = self
            self.window = win
        }
        window?.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    private func applyActivationPolicy() {
        let windowVisible = window?.isVisible == true
        if windowVisible {
            NSApp.setActivationPolicy(.regular)
        } else if store.prefs.hideDockWhenClosed {
            NSApp.setActivationPolicy(.accessory)
        } else {
            NSApp.setActivationPolicy(.regular)
        }
    }

    private func quitApp() {
        isQuitting = true
        store?.shutdown()
        NSApp.terminate(nil)
    }

    private func installMainMenu() {
        let mainMenu = NSMenu()

        let appMenuItem = NSMenuItem()
        mainMenu.addItem(appMenuItem)
        let appMenu = NSMenu()
        appMenuItem.submenu = appMenu
        appMenu.addItem(
            withTitle: store.l10n.openWindow,
            action: #selector(menuOpenWindow),
            keyEquivalent: "o"
        ).target = self
        appMenu.addItem(.separator())
        appMenu.addItem(
            withTitle: "Hide Palveni Node",
            action: #selector(NSApplication.hide(_:)),
            keyEquivalent: "h"
        )
        appMenu.addItem(.separator())
        appMenu.addItem(
            withTitle: store.l10n.quit,
            action: #selector(menuQuit),
            keyEquivalent: "q"
        ).target = self

        let editMenuItem = NSMenuItem()
        mainMenu.addItem(editMenuItem)
        let editMenu = NSMenu(title: "Edit")
        editMenuItem.submenu = editMenu
        editMenu.addItem(withTitle: "Undo", action: Selector(("undo:")), keyEquivalent: "z")
        editMenu.addItem(withTitle: "Redo", action: Selector(("redo:")), keyEquivalent: "Z")
        editMenu.addItem(.separator())
        editMenu.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        editMenu.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        editMenu.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        editMenu.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")

        let windowMenuItem = NSMenuItem()
        mainMenu.addItem(windowMenuItem)
        let windowMenu = NSMenu(title: "Window")
        windowMenuItem.submenu = windowMenu
        windowMenu.addItem(
            withTitle: "Close",
            action: #selector(NSWindow.performClose(_:)),
            keyEquivalent: "w"
        )
        windowMenu.addItem(
            withTitle: "Minimize",
            action: #selector(NSWindow.performMiniaturize(_:)),
            keyEquivalent: "m"
        )

        NSApp.mainMenu = mainMenu
    }

    @objc private func menuOpenWindow() {
        showMainWindow()
    }

    @objc private func menuQuit() {
        quitApp()
    }
}
