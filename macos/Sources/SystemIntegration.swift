import AppKit
import Foundation
import IOKit.pwr_mgt
import Network

final class SleepPreventer {
    private var assertionID: IOPMAssertionID = 0
    private var held = false

    func update(active: Bool) {
        if active && !held {
            let reason = "Palveni Node active tunnel service" as CFString
            let type = kIOPMAssertionTypePreventUserIdleSystemSleep as CFString
            let result = IOPMAssertionCreateWithName(
                type,
                IOPMAssertionLevel(kIOPMAssertionLevelOn),
                reason,
                &assertionID
            )
            if result == kIOReturnSuccess {
                held = true
            }
        } else if !active && held {
            IOPMAssertionRelease(assertionID)
            assertionID = 0
            held = false
        }
    }

    deinit {
        update(active: false)
    }
}

enum LoginItemManager {
    static let label = "com.palveni.node.desktop"

    static var plistURL: URL {
        FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/LaunchAgents/\(label).plist")
    }

    static var isEnabled: Bool {
        FileManager.default.fileExists(atPath: plistURL.path)
    }

    static func setEnabled(_ enabled: Bool) throws {
        let fm = FileManager.default
        let url = plistURL
        if !enabled {
            if fm.fileExists(atPath: url.path) {
                try fm.removeItem(at: url)
            }
            return
        }
        guard let executablePath = Bundle.main.executablePath else {
            return
        }
        try fm.createDirectory(
            at: url.deletingLastPathComponent(),
            withIntermediateDirectories: true
        )
        let plist: [String: Any] = [
            "Label": label,
            "ProgramArguments": [executablePath, "--launched-at-login"],
            "RunAtLoad": true,
            "KeepAlive": false,
            "ProcessType": "Interactive",
        ]
        let data = try PropertyListSerialization.data(
            fromPropertyList: plist,
            format: .xml,
            options: 0
        )
        try data.write(to: url, options: .atomic)
    }
}

final class SystemEventMonitor {
    private let monitor = NWPathMonitor()
    private let queue = DispatchQueue(label: "com.palveni.node.netmonitor")
    private var wakeObserver: NSObjectProtocol?
    private var initialized = false
    private var debounceWork: DispatchWorkItem?

    func start(onNetworkChange: @escaping @Sendable () -> Void) {
        monitor.pathUpdateHandler = { [weak self] _ in
            guard let self else { return }
            if !self.initialized {
                self.initialized = true
                return
            }
            self.debounceWork?.cancel()
            let item = DispatchWorkItem {
                onNetworkChange()
            }
            self.debounceWork = item
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.5, execute: item)
        }
        monitor.start(queue: queue)

        wakeObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didWakeNotification,
            object: nil,
            queue: .main
        ) { _ in
            onNetworkChange()
        }
    }

    func stop() {
        debounceWork?.cancel()
        monitor.cancel()
        if let wakeObserver {
            NSWorkspace.shared.notificationCenter.removeObserver(wakeObserver)
            self.wakeObserver = nil
        }
    }

    deinit {
        stop()
    }
}
