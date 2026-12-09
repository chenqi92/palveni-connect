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
        let image = NSImage(size: size, flipped: false) { _ in
            let fg = NSColor.labelColor
            let top = NSPoint(x: 9.0, y: 14.2)
            let left = NSPoint(x: 4.0, y: 5.2)
            let right = NSPoint(x: 14.0, y: 5.2)

            let edges = NSBezierPath()
            edges.move(to: left)
            edges.line(to: top)
            edges.line(to: right)
            edges.lineWidth = 1.6
            edges.lineCapStyle = .round
            edges.lineJoinStyle = .round
            fg.withAlphaComponent(state == .stopped ? 0.45 : 0.92).setStroke()
            edges.stroke()

            let base = NSBezierPath()
            base.move(to: left)
            base.line(to: right)
            base.lineWidth = 1.4
            base.setLineDash([2.0, 2.2], count: 2, phase: 0)
            fg.withAlphaComponent(state == .stopped ? 0.35 : 0.75).setStroke()
            base.stroke()

            for pt in [top, left] {
                let r: CGFloat = 2.1
                let dot = NSBezierPath(
                    ovalIn: NSRect(x: pt.x - r, y: pt.y - r, width: r * 2, height: r * 2)
                )
                fg.withAlphaComponent(state == .stopped ? 0.45 : 0.95).setFill()
                dot.fill()
            }

            let statusColor: NSColor
            switch state {
            case .online:
                statusColor = .systemGreen
            case .connecting, .waitingJoin:
                statusColor = .systemOrange
            case .suspended:
                statusColor = .systemRed
            case .stopped:
                statusColor = fg.withAlphaComponent(0.45)
            }
            let sr: CGFloat = 2.6
            let ring = NSBezierPath(
                ovalIn: NSRect(x: right.x - sr, y: right.y - sr, width: sr * 2, height: sr * 2)
            )
            statusColor.setFill()
            ring.fill()
            return true
        }
        image.isTemplate = false
        return image
    }
}
