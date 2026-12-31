import AppKit
import Foundation

@MainActor
final class StatusBarController: NSObject {
    private let statusItem: NSStatusItem
    private unowned let store: NodeStore
    private let onOpenWindow: () -> Void
    private let onQuit: () -> Void

    init(
        store: NodeStore,
        onOpenWindow: @escaping () -> Void,
        onQuit: @escaping () -> Void
    ) {
        self.statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        self.store = store
        self.onOpenWindow = onOpenWindow
        self.onQuit = onQuit
        super.init()
        rebuild()
    }

    func rebuild() {
        if let button = statusItem.button {
            button.image = Self.makeMenuBarIcon(state: store.badgeState)
            button.imagePosition = .imageOnly
            button.toolTip = "\(store.l10n.appName) — \(store.stateLabel)"
        }

        let l10n = store.l10n
        let menu = NSMenu()

        let tunnels = store.status?.tunnels ?? 0
        let headerText: String
        if store.badgeState == .online {
            headerText = "\(store.stateLabel) · \(l10n.menuTunnels(tunnels))"
        } else {
            headerText = store.stateLabel
        }
        let headerItem = NSMenuItem(title: headerText, action: nil, keyEquivalent: "")
        headerItem.isEnabled = false
        menu.addItem(headerItem)

        if let name = store.status?.name, !name.isEmpty {
            let nameItem = NSMenuItem(title: name, action: nil, keyEquivalent: "")
            nameItem.isEnabled = false
            menu.addItem(nameItem)
        }

        menu.addItem(.separator())

        let openItem = NSMenuItem(
            title: l10n.openWindow,
            action: #selector(handleOpenWindow),
            keyEquivalent: "o"
        )
        openItem.target = self
        menu.addItem(openItem)

        menu.addItem(.separator())

        let running = store.status?.serviceRunning == true
        let toggleItem = NSMenuItem(
            title: running ? l10n.stopNode : l10n.startNode,
            action: #selector(handleToggleNode),
            keyEquivalent: ""
        )
        toggleItem.target = self
        menu.addItem(toggleItem)

        if running {
            let refreshItem = NSMenuItem(
                title: l10n.refreshNetwork,
                action: #selector(handleRefreshNetwork),
                keyEquivalent: "r"
            )
            refreshItem.target = self
            menu.addItem(refreshItem)
        }

        menu.addItem(.separator())

        let loginItem = NSMenuItem(
            title: l10n.startAtLogin,
            action: #selector(handleToggleLogin),
            keyEquivalent: ""
        )
        loginItem.target = self
        loginItem.state = store.startAtLogin ? .on : .off
        menu.addItem(loginItem)

        let sleepItem = NSMenuItem(
            title: l10n.preventSleep,
            action: #selector(handleToggleSleep),
            keyEquivalent: ""
        )
        sleepItem.target = self
        sleepItem.state = store.prefs.preventSleep ? .on : .off
        menu.addItem(sleepItem)

        menu.addItem(.separator())

        let updateTitle: String
        if let upd = store.status?.update, upd.updateAvailable, let latest = upd.latestVersion {
            updateTitle = upd.canSelfUpdate ? l10n.updateTo(latest) : l10n.downloadVersion(latest)
        } else {
            updateTitle = l10n.checkUpdate
        }
        let updateItem = NSMenuItem(
            title: updateTitle,
            action: #selector(handleCheckUpdate),
            keyEquivalent: "u"
        )
        updateItem.target = self
        menu.addItem(updateItem)

        menu.addItem(.separator())

        let quitItem = NSMenuItem(
            title: l10n.quit,
            action: #selector(handleQuit),
            keyEquivalent: "q"
        )
        quitItem.target = self
        menu.addItem(quitItem)

        statusItem.menu = menu
    }

    @objc private func handleOpenWindow() {
        onOpenWindow()
    }

    @objc private func handleToggleNode() {
        store.toggleNode()
    }

    @objc private func handleRefreshNetwork() {
        store.refreshNetwork()
    }

    @objc private func handleToggleLogin() {
        store.setLoginItem(!store.startAtLogin)
    }

    @objc private func handleToggleSleep() {
        store.setPreventSleep(!store.prefs.preventSleep)
    }

    @objc private func handleCheckUpdate() {
        Task { await store.checkOrApplyUpdate() }
    }

    @objc private func handleQuit() {
        onQuit()
    }

    private static func makeMenuBarIcon(state: NodeBadgeState) -> NSImage {
        let size = NSSize(width: 18, height: 18)
        let appIcon = NSApp.applicationIconImage
        let image = NSImage(size: size, flipped: false) { bounds in
            appIcon?.draw(
                in: bounds, from: .zero, operation: .sourceOver,
                fraction: state == .stopped ? 0.6 : 1
            )

            let statusColor: NSColor
            switch state {
            case .online:
                statusColor = .systemGreen
            case .connecting, .waitingJoin:
                statusColor = .systemOrange
            case .suspended:
                statusColor = .systemRed
            case .stopped:
                statusColor = .systemGray
            }
            let dot = NSRect(x: 11.5, y: 11.5, width: 6, height: 6)
            NSColor(white: 0.06, alpha: 1).setFill()
            NSBezierPath(ovalIn: dot.insetBy(dx: -0.75, dy: -0.75)).fill()
            statusColor.setFill()
            NSBezierPath(ovalIn: dot).fill()
            return true
        }
        image.isTemplate = false
        return image
    }
}
