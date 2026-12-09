import AppKit
import Combine
import Foundation

extension NodeServiceItem: Identifiable {}

struct DesktopPreferences: Codable, Equatable {
    var controlUrl: String
    var serverKey: String?
    var name: String?
    var port: UInt16
    var bindIps: [String]
    var autoStartNode: Bool
    var autoUpdate: Bool
    var preventSleep: Bool
    var hideDockWhenClosed: Bool
    var language: AppLanguage

    enum CodingKeys: String, CodingKey {
        case controlUrl, serverKey, name, port, bindIps
        case autoStartNode, autoUpdate, preventSleep, hideDockWhenClosed, language
    }

    init(
        controlUrl: String,
        serverKey: String?,
        name: String?,
        port: UInt16,
        bindIps: [String],
        autoStartNode: Bool,
        autoUpdate: Bool = false,
        preventSleep: Bool,
        hideDockWhenClosed: Bool,
        language: AppLanguage
    ) {
        self.controlUrl = controlUrl
        self.serverKey = serverKey
        self.name = name
        self.port = port
        self.bindIps = bindIps
        self.autoStartNode = autoStartNode
        self.autoUpdate = autoUpdate
        self.preventSleep = preventSleep
        self.hideDockWhenClosed = hideDockWhenClosed
        self.language = language
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        controlUrl = try c.decode(String.self, forKey: .controlUrl)
        serverKey = try c.decodeIfPresent(String.self, forKey: .serverKey)
        name = try c.decodeIfPresent(String.self, forKey: .name)
        port = try c.decodeIfPresent(UInt16.self, forKey: .port) ?? 0
        bindIps = try c.decodeIfPresent([String].self, forKey: .bindIps) ?? []
        autoStartNode = try c.decodeIfPresent(Bool.self, forKey: .autoStartNode) ?? true
        autoUpdate = try c.decodeIfPresent(Bool.self, forKey: .autoUpdate) ?? false
        preventSleep = try c.decodeIfPresent(Bool.self, forKey: .preventSleep) ?? true
        hideDockWhenClosed = try c.decodeIfPresent(Bool.self, forKey: .hideDockWhenClosed) ?? false
        language = try c.decodeIfPresent(AppLanguage.self, forKey: .language) ?? .system
    }

    static func initial(dataDir: URL) -> DesktopPreferences {
        if let enrolledUrl = loadEnrolledControlUrl(dataDir: dataDir.path) {
            let isDefault = enrolledUrl.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
                == defaultControlUrl().trimmingCharacters(in: CharacterSet(charactersIn: "/"))
            return DesktopPreferences(
                controlUrl: enrolledUrl,
                serverKey: isDefault ? defaultServerKey() : nil,
                name: nil,
                port: 0,
                bindIps: [],
                autoStartNode: true,
                preventSleep: true,
                hideDockWhenClosed: false,
                language: .system
            )
        }
        return DesktopPreferences(
            controlUrl: defaultControlUrl(),
            serverKey: defaultServerKey(),
            name: nil,
            port: 0,
            bindIps: [],
            autoStartNode: true,
            preventSleep: true,
            hideDockWhenClosed: false,
            language: .system
        )
    }

    var ffiSettings: NodeSettingsInput {
        NodeSettingsInput(
            controlUrl: controlUrl,
            serverKey: serverKey?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
                ? serverKey?.trimmingCharacters(in: .whitespacesAndNewlines)
                : nil,
            name: name?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
                ? name?.trimmingCharacters(in: .whitespacesAndNewlines)
                : nil,
            port: port,
            bindIps: bindIps,
            dnsServers: []
        )
    }
}

enum SidebarSection: String, CaseIterable, Identifiable {
    case overview
    case services
    case account
    case settings
    case logs

    var id: String { rawValue }

    var symbolName: String {
        switch self {
        case .overview: return "dot.radiowaves.left.and.right"
        case .services: return "server.rack"
        case .account: return "person.crop.circle"
        case .settings: return "gearshape"
        case .logs: return "text.alignleft"
        }
    }

    func title(_ l10n: L10n) -> String {
        switch self {
        case .overview: return l10n.navOverview
        case .services: return l10n.navServices
        case .account: return l10n.navAccount
        case .settings: return l10n.navSettings
        case .logs: return l10n.navLogs
        }
    }
}

enum NodeBadgeState: Equatable {
    case online
    case connecting
    case waitingJoin
    case suspended
    case stopped
}

@MainActor
final class NodeStore: ObservableObject {
    let baseDir: URL
    let dataDir: URL
    private let prefsURL: URL
    private var controller: PalveniNodeController?
    private let sleepPreventer = SleepPreventer()
    private let eventMonitor = SystemEventMonitor()
    private var pollTimer: Timer?
    private var lastLogSeq: UInt64 = 0

    @Published var selectedSection: SidebarSection = .overview
    @Published var prefs: DesktopPreferences
    @Published var status: NodeStatusSnapshot?
    @Published var services: [NodeServiceItem] = []
    @Published var probedServices: [NodeProbedService] = []
    @Published var logs: [NodeLogLine] = []
    @Published var startAtLogin: Bool = LoginItemManager.isEnabled
    @Published var busy: Bool = false
    @Published var scanning: Bool = false
    @Published var updating: Bool = false
    @Published var bannerError: String?
    @Published var toastMessage: String?
    private var relaunching: Bool = false

    var onMenuStateChanged: (() -> Void)?
    var onDockPolicyChanged: (() -> Void)?

    var l10n: L10n {
        L10n(zh: prefs.language.resolvedIsZh)
    }

    var badgeState: NodeBadgeState {
        guard let status else { return .stopped }
        if !status.serviceRunning {
            return .stopped
        }
        if status.suspended {
            return .suspended
        }
        if status.account == nil {
            return .waitingJoin
        }
        if status.online {
            return .online
        }
        return .connecting
    }

    var stateLabel: String {
        switch badgeState {
        case .online: return l10n.stateOnline
        case .connecting: return l10n.stateConnecting
        case .waitingJoin: return l10n.stateWaitingJoin
        case .suspended: return l10n.stateSuspended
        case .stopped: return l10n.stateStopped
        }
    }

    init() {
        let appSupport = FileManager.default.urls(
            for: .applicationSupportDirectory,
            in: .userDomainMask
        ).first ?? FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Application Support")
        let base = appSupport.appendingPathComponent("Palveni Node", isDirectory: true)
        let data = base.appendingPathComponent("data", isDirectory: true)
        let prefsFile = base.appendingPathComponent("desktop-settings.json")

        try? FileManager.default.createDirectory(at: data, withIntermediateDirectories: true)

        self.baseDir = base
        self.dataDir = data
        self.prefsURL = prefsFile

        if let raw = try? Data(contentsOf: prefsFile),
           let decoded = try? JSONDecoder().decode(DesktopPreferences.self, from: raw)
        {
            self.prefs = decoded
        } else {
            self.prefs = DesktopPreferences.initial(dataDir: data)
        }

        bootstrapController()
    }

    private func bootstrapController() {
        do {
            let ctl = try PalveniNodeController(
                dataDir: dataDir.path,
                settings: prefs.ffiSettings
            )
            ctl.setAutoUpdate(enabled: prefs.autoUpdate)
            self.controller = ctl
            if prefs.autoStartNode {
                try ctl.start()
            }
        } catch {
            let fallback = DesktopPreferences.initial(dataDir: dataDir)
            self.prefs = fallback
            do {
                let ctl = try PalveniNodeController(
                    dataDir: dataDir.path,
                    settings: fallback.ffiSettings
                )
                ctl.setAutoUpdate(enabled: fallback.autoUpdate)
                self.controller = ctl
                if fallback.autoStartNode {
                    try ctl.start()
                }
            } catch {
                self.bannerError = error.localizedDescription
            }
        }

        refreshAll()
        let ctlRef = self.controller
        eventMonitor.start {
            ctlRef?.notifyNetworkChanged()
        }
        pollTimer = Timer.scheduledTimer(withTimeInterval: 1.5, repeats: true) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.tick()
            }
        }
    }

    func shutdown() {
        pollTimer?.invalidate()
        pollTimer = nil
        eventMonitor.stop()
        sleepPreventer.update(active: false)
        controller?.stop()
    }

    func savePreferences() {
        if let encoded = try? JSONEncoder().encode(prefs) {
            try? encoded.write(to: prefsURL, options: .atomic)
        }
        updateSleepAssertion()
        onMenuStateChanged?()
        onDockPolicyChanged?()
    }

    private func updateSleepAssertion() {
        let shouldHold = prefs.preventSleep && (status?.serviceRunning == true)
        sleepPreventer.update(active: shouldHold)
    }

    func tick() {
        guard let controller else { return }
        let snap = controller.status()
        let prevBadge = badgeState
        let prevTunnels = status?.tunnels
        let prevServicesCount = status?.servicesCount
        let prevUpdateAvail = status?.update.updateAvailable
        self.status = snap
        if !relaunching,
           prefs.autoUpdate,
           snap.update.pendingRestartVersion != nil,
           snap.tunnels == 0
        {
            relaunchUpdatedApp()
            return
        }
        if prevServicesCount != snap.servicesCount || services.isEmpty {
            if let list = try? controller.listServices() {
                self.services = list
            }
        }
        let newLines = controller.logsSince(after: lastLogSeq, limit: 300)
        if let last = newLines.last {
            lastLogSeq = last.seq
            logs.append(contentsOf: newLines)
            if logs.count > 1000 {
                logs.removeFirst(logs.count - 1000)
            }
        }
        updateSleepAssertion()
        if prevBadge != badgeState || prevTunnels != snap.tunnels || prevUpdateAvail != snap.update.updateAvailable {
            onMenuStateChanged?()
        }
    }

    func refreshAll() {
        guard let controller else { return }
        self.status = controller.status()
        if let list = try? controller.listServices() {
            self.services = list
        }
        let newLines = controller.logsSince(after: lastLogSeq, limit: 500)
        if let last = newLines.last {
            lastLogSeq = last.seq
            logs.append(contentsOf: newLines)
        }
        updateSleepAssertion()
        onMenuStateChanged?()
    }

    func startNode() {
        guard let controller else { return }
        bannerError = nil
        do {
            try controller.start()
            refreshAll()
        } catch {
            bannerError = error.localizedDescription
        }
    }

    func stopNode() {
        guard let controller else { return }
        controller.stop()
        refreshAll()
    }

    func toggleNode() {
        if status?.serviceRunning == true {
            stopNode()
        } else {
            startNode()
        }
    }

    func refreshNetwork() {
        controller?.notifyNetworkChanged()
        tick()
    }

    func setLoginItem(_ enabled: Bool) {
        do {
            try LoginItemManager.setEnabled(enabled)
            startAtLogin = LoginItemManager.isEnabled
            onMenuStateChanged?()
        } catch {
            bannerError = error.localizedDescription
            startAtLogin = LoginItemManager.isEnabled
        }
    }

    func setPreventSleep(_ enabled: Bool) {
        prefs.preventSleep = enabled
        savePreferences()
    }

    func setAutoUpdate(_ enabled: Bool) {
        prefs.autoUpdate = enabled
        controller?.setAutoUpdate(enabled: enabled)
        savePreferences()
    }

    func checkOrApplyUpdate() async {
        guard let controller, !updating else { return }
        bannerError = nil
        if let upd = status?.update, upd.updateAvailable {
            if upd.canSelfUpdate {
                updating = true
                defer { updating = false }
                do {
                    let applied = try await controller.applyUpdate()
                    refreshAll()
                    if applied.pendingRestartVersion != nil {
                        relaunchUpdatedApp()
                    }
                } catch {
                    bannerError = error.localizedDescription
                }
            } else if let raw = upd.assetUrl ?? upd.releaseUrl,
                      let url = URL(string: raw),
                      url.scheme?.lowercased() == "https"
            {
                NSWorkspace.shared.open(url)
            }
            return
        }

        updating = true
        defer { updating = false }
        do {
            let checked = try await controller.checkUpdate()
            refreshAll()
            if !checked.updateAvailable {
                showToast(l10n.upToDate(checked.currentVersion))
            }
        } catch {
            bannerError = error.localizedDescription
        }
    }

    private func relaunchUpdatedApp() {
        guard !relaunching else { return }
        relaunching = true
        let bundleURL = Bundle.main.bundleURL
        shutdown()
        if bundleURL.pathExtension == "app" {
            let proc = Process()
            proc.executableURL = URL(fileURLWithPath: "/bin/sh")
            proc.arguments = ["-c", "sleep 0.6; /usr/bin/open \"$1\"", "--", bundleURL.path]
            try? proc.run()
        }
        NSApplication.shared.terminate(nil)
    }

    func applyNodeSettings(
        controlUrl: String,
        serverKey: String,
        name: String,
        portText: String,
        bindIpsText: String
    ) {
        guard let controller else { return }
        bannerError = nil
        let trimmedPort = portText.trimmingCharacters(in: .whitespacesAndNewlines)
        let port: UInt16
        if trimmedPort.isEmpty {
            port = 0
        } else if let parsed = UInt16(trimmedPort) {
            port = parsed
        } else {
            bannerError = l10n.t("端口需为 0–65535 的数字", "Port must be 0–65535")
            return
        }
        let binds = bindIpsText
            .split(whereSeparator: { $0 == "," || $0.isWhitespace })
            .map { String($0).trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }

        var updated = prefs
        updated.controlUrl = controlUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        updated.serverKey = serverKey.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? nil : serverKey.trimmingCharacters(in: .whitespacesAndNewlines)
        updated.name = name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? nil : name.trimmingCharacters(in: .whitespacesAndNewlines)
        updated.port = port
        updated.bindIps = binds

        do {
            try validateNodeSettings(settings: updated.ffiSettings)
            let shouldRun = status?.serviceRunning == true || updated.autoStartNode
            try controller.reconfigure(settings: updated.ffiSettings, restart: shouldRun)
            self.prefs = updated
            savePreferences()
            refreshAll()
            showToast(l10n.t("已应用", "Applied"))
        } catch {
            bannerError = error.localizedDescription
        }
    }

    func fetchServerKey(for url: String) async -> String? {
        bannerError = nil
        busy = true
        defer { busy = false }
        do {
            return try await fetchControlServerKey(controlUrl: url)
        } catch {
            bannerError = error.localizedDescription
            return nil
        }
    }

    func startEnrollCode() {
        guard let controller else { return }
        bannerError = nil
        do {
            if status?.serviceRunning != true {
                try controller.start()
            }
            try controller.startEnrollCode()
            refreshAll()
        } catch {
            bannerError = error.localizedDescription
        }
    }

    func cancelEnrollCode() {
        controller?.cancelEnrollCode()
        refreshAll()
    }

    func joinWithKey(_ key: String) async {
        guard let controller else { return }
        let trimmed = key.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        bannerError = nil
        busy = true
        defer { busy = false }
        do {
            _ = try await controller.joinWithKey(key: trimmed)
            try controller.start()
            refreshAll()
        } catch {
            bannerError = error.localizedDescription
        }
    }

    func leaveAccount() {
        guard let controller else { return }
        bannerError = nil
        do {
            try controller.resetAccount()
            if prefs.autoStartNode {
                try controller.start()
            }
            refreshAll()
        } catch {
            bannerError = error.localizedDescription
        }
    }

    func addService(name: String, target: String, kind: String?) -> Bool {
        guard let controller else { return false }
        bannerError = nil
        do {
            _ = try controller.addService(
                name: name.trimmingCharacters(in: .whitespacesAndNewlines),
                target: target.trimmingCharacters(in: .whitespacesAndNewlines),
                kind: kind,
                id: nil
            )
            probedServices.removeAll { $0.target == target.trimmingCharacters(in: .whitespacesAndNewlines) }
            if let list = try? controller.listServices() {
                services = list
            }
            tick()
            return true
        } catch {
            bannerError = error.localizedDescription
            return false
        }
    }

    func updateService(id: String, name: String, target: String, kind: String) -> Bool {
        guard let controller else { return false }
        bannerError = nil
        do {
            _ = try controller.updateService(
                idOrName: id,
                name: name.trimmingCharacters(in: .whitespacesAndNewlines),
                target: target.trimmingCharacters(in: .whitespacesAndNewlines),
                kind: kind
            )
            if let list = try? controller.listServices() {
                services = list
            }
            tick()
            return true
        } catch {
            bannerError = error.localizedDescription
            return false
        }
    }

    func removeService(id: String) {
        guard let controller else { return }
        bannerError = nil
        do {
            _ = try controller.removeService(idOrName: id)
            if let list = try? controller.listServices() {
                services = list
            }
            tick()
        } catch {
            bannerError = error.localizedDescription
        }
    }

    func scanLocal() async {
        guard let controller else { return }
        bannerError = nil
        scanning = true
        defer { scanning = false }
        do {
            probedServices = try await controller.probeLocalServices()
        } catch {
            bannerError = error.localizedDescription
        }
    }

    func scanHost(_ host: String) async {
        guard let controller else { return }
        let trimmed = host.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        bannerError = nil
        scanning = true
        defer { scanning = false }
        do {
            probedServices = try await controller.probeHostServices(targetHost: trimmed)
        } catch {
            bannerError = error.localizedDescription
        }
    }

    func setLockKeys(_ raw: String) -> Bool {
        guard let controller else { return false }
        bannerError = nil
        do {
            _ = try controller.setLockKeys(rawKeys: [raw])
            refreshAll()
            return true
        } catch {
            bannerError = error.localizedDescription
            return false
        }
    }

    func resetLock() {
        guard let controller else { return }
        bannerError = nil
        do {
            _ = try controller.resetLock()
            refreshAll()
        } catch {
            bannerError = error.localizedDescription
        }
    }

    func copyToPasteboard(_ value: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(value, forType: .string)
        showToast(l10n.copied)
    }

    func openDataFolder() {
        NSWorkspace.shared.activateFileViewerSelecting([dataDir])
    }

    private func showToast(_ text: String) {
        toastMessage = text
        Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: 1_600_000_000)
            if self?.toastMessage == text {
                self?.toastMessage = nil
            }
        }
    }
}
