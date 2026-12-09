import SwiftUI

struct MainContentView: View {
    @ObservedObject var store: NodeStore

    var body: some View {
        NavigationSplitView {
            List(SidebarSection.allCases, selection: $store.selectedSection) { section in
                Label(section.title(store.l10n), systemImage: section.symbolName)
                    .tag(section)
            }
            .navigationSplitViewColumnWidth(min: 155, ideal: 175, max: 210)
            .safeAreaInset(edge: .bottom) {
                SidebarStatusFooter(store: store)
            }
        } detail: {
            VStack(spacing: 0) {
                if let err = store.bannerError {
                    HStack(spacing: 8) {
                        Image(systemName: "exclamationmark.triangle.fill")
                            .foregroundStyle(.orange)
                        Text(err)
                            .font(.callout)
                            .lineLimit(2)
                            .textSelection(.enabled)
                        Spacer()
                        Button {
                            store.bannerError = nil
                        } label: {
                            Image(systemName: "xmark")
                                .font(.caption)
                        }
                        .buttonStyle(.plain)
                    }
                    .padding(.horizontal, 16)
                    .padding(.vertical, 8)
                    .background(Color.orange.opacity(0.12))
                    Divider()
                }

                Group {
                    switch store.selectedSection {
                    case .overview:
                        OverviewDetailView(store: store)
                    case .services:
                        ServicesDetailView(store: store)
                    case .account:
                        AccountDetailView(store: store)
                    case .settings:
                        SettingsDetailView(store: store)
                    case .logs:
                        LogsDetailView(store: store)
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            .overlay(alignment: .bottom) {
                if let toast = store.toastMessage {
                    Text(toast)
                        .font(.callout.weight(.medium))
                        .padding(.horizontal, 14)
                        .padding(.vertical, 6)
                        .background(.ultraThickMaterial, in: Capsule())
                        .shadow(radius: 4, y: 2)
                        .padding(.bottom, 14)
                        .transition(.opacity)
                }
            }
        }
        .frame(minWidth: 740, minHeight: 490)
    }
}

private struct SidebarStatusFooter: View {
    @ObservedObject var store: NodeStore

    private var dotColor: Color {
        switch store.badgeState {
        case .online: return .green
        case .connecting, .waitingJoin: return .orange
        case .suspended: return .red
        case .stopped: return .secondary
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            Divider()
            HStack(spacing: 8) {
                Circle()
                    .fill(dotColor)
                    .frame(width: 8, height: 8)
                Text(store.stateLabel)
                    .font(.caption.weight(.medium))
                    .lineLimit(1)
                Spacer()
                if let v = store.status?.version {
                    Text("v\(v)")
                        .font(.caption2.monospaced())
                        .foregroundStyle(.secondary)
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
        }
        .background(.bar)
    }
}

// MARK: - Overview

private struct OverviewDetailView: View {
    @ObservedObject var store: NodeStore

    private var dotColor: Color {
        switch store.badgeState {
        case .online: return .green
        case .connecting, .waitingJoin: return .orange
        case .suspended: return .red
        case .stopped: return .secondary
        }
    }

    var body: some View {
        let l10n = store.l10n
        let snap = store.status
        let running = snap?.serviceRunning == true

        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                HStack(spacing: 14) {
                    Circle()
                        .fill(dotColor)
                        .frame(width: 12, height: 12)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(snap?.name ?? l10n.appName)
                            .font(.title3.weight(.semibold))
                        HStack(spacing: 8) {
                            Text(store.stateLabel)
                                .font(.subheadline)
                                .foregroundStyle(.secondary)
                            if let owner = snap?.account?.ownerName {
                                Text("·")
                                    .foregroundStyle(.tertiary)
                                Text(owner)
                                    .font(.subheadline)
                                    .foregroundStyle(.secondary)
                            }
                        }
                    }
                    Spacer()
                    if running {
                        Button {
                            store.refreshNetwork()
                        } label: {
                            Image(systemName: "arrow.clockwise")
                        }
                        .help(l10n.refreshNetwork)
                    }
                    Button(running ? l10n.stop : l10n.start) {
                        store.toggleNode()
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(running ? .secondary : .accentColor)
                }
                .padding(16)
                .background(.quaternary.opacity(0.45), in: RoundedRectangle(cornerRadius: 10))

                if let upd = snap?.update, upd.updateAvailable, let latest = upd.latestVersion {
                    HStack {
                        Text("v\(upd.currentVersion) → v\(latest)")
                            .font(.callout.monospaced().weight(.medium))
                        Spacer()
                        if store.updating {
                            ProgressView()
                                .controlSize(.small)
                        }
                        Button(upd.canSelfUpdate ? l10n.updateTo(latest) : l10n.downloadVersion(latest)) {
                            Task { await store.checkOrApplyUpdate() }
                        }
                        .buttonStyle(.borderedProminent)
                        .disabled(store.updating)
                    }
                    .padding(12)
                    .background(Color.accentColor.opacity(0.12), in: RoundedRectangle(cornerRadius: 8))
                }

                if snap?.account == nil && running {
                    HStack {
                        Text(l10n.stateWaitingJoin)
                            .font(.callout.weight(.medium))
                        Spacer()
                        Button(l10n.navAccount) {
                            store.selectedSection = .account
                        }
                        .buttonStyle(.bordered)
                    }
                    .padding(12)
                    .background(Color.orange.opacity(0.1), in: RoundedRectangle(cornerRadius: 8))
                }

                LazyVGrid(
                    columns: [
                        GridItem(.flexible(), spacing: 12),
                        GridItem(.flexible(), spacing: 12),
                        GridItem(.flexible(), spacing: 12),
                        GridItem(.flexible(), spacing: 12),
                    ],
                    spacing: 12
                ) {
                    MetricTile(
                        title: l10n.tunnels,
                        value: "\(snap?.tunnels ?? 0)"
                    )
                    MetricTile(
                        title: l10n.services,
                        value: "\(snap?.servicesCount ?? UInt32(store.services.count))"
                    )
                    MetricTile(
                        title: l10n.homeRelay,
                        value: relayHost(snap?.homeRelay),
                        trailing: homeRelayRtt(snap)
                    )
                    MetricTile(
                        title: l10n.network,
                        value: networkSummaryText(snap, l10n: l10n)
                    )
                }

                if let relays = snap?.relays, !relays.isEmpty {
                    VStack(alignment: .leading, spacing: 8) {
                        Text(l10n.relays)
                            .font(.subheadline.weight(.medium))
                            .foregroundStyle(.secondary)
                        VStack(spacing: 0) {
                            ForEach(Array(relays.enumerated()), id: \.element.url) { idx, relay in
                                HStack(spacing: 8) {
                                    Image(systemName: relay.isHome ? "star.fill" : "circle")
                                        .font(.caption2)
                                        .foregroundStyle(relay.isHome ? .orange : .secondary)
                                        .frame(width: 14)
                                    Text(relay.url)
                                        .font(.callout.monospaced())
                                        .lineLimit(1)
                                    Spacer()
                                    Text(relay.rttMs.map { "\($0) ms" } ?? "—")
                                        .font(.callout.monospacedDigit())
                                        .foregroundStyle(.secondary)
                                }
                                .padding(.horizontal, 12)
                                .padding(.vertical, 8)
                                if idx + 1 < relays.count {
                                    Divider()
                                }
                            }
                        }
                        .background(.quaternary.opacity(0.35), in: RoundedRectangle(cornerRadius: 8))
                    }
                }

                if let key = snap?.nodeKey {
                    HStack(spacing: 10) {
                        Text(l10n.nodeKey)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                        Text(key)
                            .font(.caption.monospaced())
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .textSelection(.enabled)
                        Spacer()
                        Button(l10n.copy) {
                            store.copyToPasteboard(key)
                        }
                        .controlSize(.small)
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 9)
                    .background(.quaternary.opacity(0.3), in: RoundedRectangle(cornerRadius: 8))
                }
            }
            .padding(20)
        }
        .navigationTitle(l10n.navOverview)
    }

    private func relayHost(_ url: String?) -> String {
        guard let url, let parsed = URL(string: url), let host = parsed.host else {
            return "—"
        }
        return host
    }

    private func homeRelayRtt(_ snap: NodeStatusSnapshot?) -> String? {
        guard let home = snap?.homeRelay,
              let relay = snap?.relays.first(where: { $0.url == home }),
              let rtt = relay.rttMs
        else { return nil }
        return "\(rtt) ms"
    }

    private func networkSummaryText(_ snap: NodeStatusSnapshot?, l10n: L10n) -> String {
        guard let net = snap?.network else { return "—" }
        var parts: [String] = []
        if net.udpV4 { parts.append("IPv4") }
        if net.udpV6 { parts.append("IPv6") }
        if parts.isEmpty {
            return "—"
        }
        if let varies = net.mappingVaries {
            parts.append(varies ? l10n.symmetricNat : l10n.coneNat)
        }
        return parts.joined(separator: " · ")
    }
}

private struct MetricTile: View {
    let title: String
    let value: String
    var trailing: String? = nil

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(title)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                Spacer()
                if let trailing {
                    Text(trailing)
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
            }
            Text(value)
                .font(.headline.monospacedDigit())
                .lineLimit(1)
                .truncationMode(.middle)
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.quaternary.opacity(0.35), in: RoundedRectangle(cornerRadius: 8))
    }
}

// MARK: - Services

private struct ServicesDetailView: View {
    @ObservedObject var store: NodeStore
    @State private var showAddSheet = false
    @State private var editingItem: NodeServiceItem?
    @State private var showLanPopover = false
    @State private var lanHostInput = ""

    var body: some View {
        let l10n = store.l10n
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Button {
                    showAddSheet = true
                } label: {
                    Label(l10n.add, systemImage: "plus")
                }
                .buttonStyle(.borderedProminent)

                Button {
                    Task { await store.scanLocal() }
                } label: {
                    Label(l10n.scanLocal, systemImage: "magnifyingglass")
                }
                .disabled(store.scanning)

                Button {
                    showLanPopover.toggle()
                } label: {
                    Label(l10n.scanLan, systemImage: "network")
                }
                .disabled(store.scanning)
                .popover(isPresented: $showLanPopover) {
                    HStack(spacing: 8) {
                        TextField(l10n.hostIpPlaceholder, text: $lanHostInput)
                            .textFieldStyle(.roundedBorder)
                            .frame(width: 150)
                            .onSubmit {
                                triggerLanScan()
                            }
                        Button(l10n.scan) {
                            triggerLanScan()
                        }
                        .buttonStyle(.borderedProminent)
                        .disabled(lanHostInput.trimmingCharacters(in: .whitespaces).isEmpty)
                    }
                    .padding(12)
                }

                if store.scanning {
                    ProgressView()
                        .controlSize(.small)
                }
                Spacer()
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 12)

            Divider()

            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    if !store.probedServices.isEmpty {
                        VStack(alignment: .leading, spacing: 8) {
                            HStack {
                                Text(l10n.discovered)
                                    .font(.subheadline.weight(.medium))
                                    .foregroundStyle(.secondary)
                                Spacer()
                                Button(l10n.clear) {
                                    store.probedServices.removeAll()
                                }
                                .buttonStyle(.plain)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                            }
                            ForEach(store.probedServices, id: \.target) { found in
                                HStack(spacing: 10) {
                                    Text(found.name)
                                        .font(.body.weight(.medium))
                                    Text(found.target)
                                        .font(.callout.monospaced())
                                        .foregroundStyle(.secondary)
                                    KindPill(kind: found.kind)
                                    Spacer()
                                    Button(l10n.add) {
                                        _ = store.addService(
                                            name: found.name,
                                            target: found.target,
                                            kind: found.kind
                                        )
                                    }
                                    .controlSize(.small)
                                    .buttonStyle(.borderedProminent)
                                }
                                .padding(.horizontal, 12)
                                .padding(.vertical, 8)
                                .background(
                                    Color.accentColor.opacity(0.08),
                                    in: RoundedRectangle(cornerRadius: 8)
                                )
                            }
                        }
                    }

                    if store.services.isEmpty {
                        Text(l10n.noServices)
                            .foregroundStyle(.secondary)
                            .frame(maxWidth: .infinity, alignment: .center)
                            .padding(.vertical, 48)
                    } else {
                        VStack(spacing: 0) {
                            ForEach(Array(store.services.enumerated()), id: \.element.id) { idx, svc in
                                HStack(spacing: 10) {
                                    VStack(alignment: .leading, spacing: 2) {
                                        HStack(spacing: 6) {
                                            Text(svc.name)
                                                .font(.body.weight(.medium))
                                            KindPill(kind: svc.kind)
                                            if svc.fromConfig {
                                                Text(l10n.fromConfigTag)
                                                    .font(.caption2.monospaced())
                                                    .padding(.horizontal, 5)
                                                    .padding(.vertical, 1)
                                                    .background(.quaternary, in: Capsule())
                                            }
                                        }
                                        Text("\(svc.id) → \(svc.target)")
                                            .font(.caption.monospaced())
                                            .foregroundStyle(.secondary)
                                    }
                                    Spacer()
                                    if !svc.fromConfig {
                                        Button {
                                            editingItem = svc
                                        } label: {
                                            Image(systemName: "pencil")
                                        }
                                        .buttonStyle(.borderless)
                                        .help(l10n.edit)

                                        Button(role: .destructive) {
                                            store.removeService(id: svc.id)
                                        } label: {
                                            Image(systemName: "trash")
                                        }
                                        .buttonStyle(.borderless)
                                        .help(l10n.remove)
                                    }
                                }
                                .padding(.horizontal, 14)
                                .padding(.vertical, 10)
                                if idx + 1 < store.services.count {
                                    Divider()
                                }
                            }
                        }
                        .background(.quaternary.opacity(0.35), in: RoundedRectangle(cornerRadius: 8))
                    }
                }
                .padding(20)
            }
        }
        .navigationTitle(l10n.navServices)
        .sheet(isPresented: $showAddSheet) {
            ServiceEditorSheet(store: store, existing: nil)
        }
        .sheet(item: $editingItem) { item in
            ServiceEditorSheet(store: store, existing: item)
        }
    }

    private func triggerLanScan() {
        let host = lanHostInput
        showLanPopover = false
        Task { await store.scanHost(host) }
    }
}

private struct KindPill: View {
    let kind: String

    var body: some View {
        Text(kind)
            .font(.caption2.monospaced().weight(.medium))
            .padding(.horizontal, 6)
            .padding(.vertical, 2)
            .background(.quaternary, in: Capsule())
    }
}

private struct ServiceEditorSheet: View {
    @ObservedObject var store: NodeStore
    let existing: NodeServiceItem?
    @Environment(\.dismiss) private var dismiss

    @State private var name: String = ""
    @State private var target: String = ""
    @State private var kind: String = "http"

    private let kinds = ["http", "https", "smb", "webdav", "subsonic", "ssh", "tcp"]

    var body: some View {
        let l10n = store.l10n
        VStack(alignment: .leading, spacing: 16) {
            Text(existing == nil ? l10n.newServiceTitle : l10n.editServiceTitle)
                .font(.headline)

            Form {
                TextField(l10n.serviceName, text: $name)
                TextField(l10n.serviceTarget, text: $target, prompt: Text("127.0.0.1:8096"))
                Picker(l10n.serviceKind, selection: $kind) {
                    ForEach(kinds, id: \.self) { k in
                        Text(k).tag(k)
                    }
                }
            }
            .formStyle(.grouped)

            HStack {
                Spacer()
                Button(l10n.cancel) {
                    dismiss()
                }
                .keyboardShortcut(.cancelAction)
                Button(l10n.save) {
                    let ok: Bool
                    if let existing {
                        ok = store.updateService(
                            id: existing.id,
                            name: name,
                            target: target,
                            kind: kind
                        )
                    } else {
                        ok = store.addService(name: name, target: target, kind: kind)
                    }
                    if ok {
                        dismiss()
                    }
                }
                .keyboardShortcut(.defaultAction)
                .buttonStyle(.borderedProminent)
                .disabled(
                    name.trimmingCharacters(in: .whitespaces).isEmpty
                        || target.trimmingCharacters(in: .whitespaces).isEmpty
                )
            }
        }
        .padding(20)
        .frame(width: 400)
        .onAppear {
            if let existing {
                name = existing.name
                target = existing.target
                kind = kinds.contains(existing.kind) ? existing.kind : "tcp"
            }
        }
    }
}

// MARK: - Account

private struct AccountDetailView: View {
    @ObservedObject var store: NodeStore
    @State private var enrollTab = 0
    @State private var enrollKeyInput = ""
    @State private var confirmLeave = false

    var body: some View {
        let l10n = store.l10n
        let snap = store.status

        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                if let account = snap?.account {
                    VStack(spacing: 0) {
                        InfoRow(label: l10n.owner, value: account.ownerName)
                        Divider()
                        InfoRow(
                            label: l10n.deviceId,
                            value: account.deviceId,
                            monospaced: true,
                            onCopy: { store.copyToPasteboard(account.deviceId) },
                            copyLabel: l10n.copy
                        )
                        Divider()
                        InfoRow(label: l10n.controlServer, value: account.controlUrl, monospaced: true)
                    }
                    .background(.quaternary.opacity(0.35), in: RoundedRectangle(cornerRadius: 10))

                    HStack {
                        Spacer()
                        Button(role: .destructive) {
                            confirmLeave = true
                        } label: {
                            Text(l10n.leaveAccount)
                        }
                    }
                } else {
                    Picker("", selection: $enrollTab) {
                        Text(l10n.enrollMethodCode).tag(0)
                        Text(l10n.enrollMethodKey).tag(1)
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                    .frame(maxWidth: 320)

                    if let enrollErr = snap?.enrollError {
                        Text(enrollErr)
                            .font(.callout)
                            .foregroundStyle(.red)
                    }

                    if enrollTab == 0 {
                        if let code = snap?.enrolling {
                            VStack(alignment: .leading, spacing: 14) {
                                if let short = code.shortCode {
                                    CodeDisplayBox(
                                        title: l10n.lanCode,
                                        code: short,
                                        copyLabel: l10n.copy,
                                        onCopy: { store.copyToPasteboard(short) }
                                    )
                                }
                                CodeDisplayBox(
                                    title: l10n.fullCode,
                                    code: code.fullCode,
                                    copyLabel: l10n.copy,
                                    onCopy: { store.copyToPasteboard(code.fullCode) }
                                )
                                HStack {
                                    let remain = Int(code.expiresAt) - Int(snap?.now ?? 0)
                                    if remain > 0 {
                                        Text(String(format: "%02d:%02d", remain / 60, remain % 60))
                                            .font(.callout.monospacedDigit())
                                            .foregroundStyle(.secondary)
                                    }
                                    Spacer()
                                    Button(l10n.cancel) {
                                        store.cancelEnrollCode()
                                    }
                                }
                            }
                            .padding(16)
                            .background(.quaternary.opacity(0.35), in: RoundedRectangle(cornerRadius: 10))
                        } else {
                            Button(l10n.getCode) {
                                store.startEnrollCode()
                            }
                            .buttonStyle(.borderedProminent)
                            .controlSize(.large)
                        }
                    } else {
                        HStack(spacing: 10) {
                            TextField(l10n.keyPlaceholder, text: $enrollKeyInput)
                                .font(.body.monospaced())
                                .textFieldStyle(.roundedBorder)
                            Button(l10n.join) {
                                let k = enrollKeyInput
                                Task {
                                    await store.joinWithKey(k)
                                    if store.status?.account != nil {
                                        enrollKeyInput = ""
                                    }
                                }
                            }
                            .buttonStyle(.borderedProminent)
                            .disabled(
                                store.busy
                                    || enrollKeyInput.trimmingCharacters(in: .whitespaces).isEmpty
                            )
                        }
                    }
                }
            }
            .padding(20)
        }
        .navigationTitle(l10n.navAccount)
        .alert(l10n.confirmLeaveAccount, isPresented: $confirmLeave) {
            Button(l10n.cancel, role: .cancel) {}
            Button(l10n.confirmLeaveAccount, role: .destructive) {
                store.leaveAccount()
            }
        }
    }
}

private struct InfoRow: View {
    let label: String
    let value: String
    var monospaced: Bool = false
    var onCopy: (() -> Void)? = nil
    var copyLabel: String = ""

    var body: some View {
        HStack(spacing: 12) {
            Text(label)
                .foregroundStyle(.secondary)
                .frame(width: 96, alignment: .leading)
            Text(value)
                .font(monospaced ? .callout.monospaced() : .body)
                .lineLimit(1)
                .truncationMode(.middle)
                .textSelection(.enabled)
            Spacer()
            if let onCopy {
                Button(copyLabel, action: onCopy)
                    .controlSize(.small)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 11)
    }
}

private struct CodeDisplayBox: View {
    let title: String
    let code: String
    let copyLabel: String
    let onCopy: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title)
                .font(.caption)
                .foregroundStyle(.secondary)
            HStack {
                Text(code)
                    .font(.system(size: 20, weight: .semibold, design: .monospaced))
                    .textSelection(.enabled)
                Spacer()
                Button(copyLabel, action: onCopy)
            }
        }
    }
}

// MARK: - Settings

private struct SettingsDetailView: View {
    @ObservedObject var store: NodeStore

    @State private var controlUrl: String = ""
    @State private var serverKey: String = ""
    @State private var nodeName: String = ""
    @State private var portText: String = ""
    @State private var bindIpsText: String = ""
    @State private var showLockSheet = false
    @State private var confirmResetLock = false
    @State private var lockKeysText = ""

    var body: some View {
        let l10n = store.l10n
        let lock = store.status?.lock

        Form {
            Section(l10n.sectionNode) {
                TextField(
                    l10n.nodeName,
                    text: $nodeName,
                    prompt: Text(store.status?.name ?? "")
                )
                HStack {
                    TextField(l10n.controlServer, text: $controlUrl)
                    Button(l10n.fetchKey) {
                        let targetUrl = controlUrl
                        Task {
                            if let fetched = await store.fetchServerKey(for: targetUrl) {
                                serverKey = fetched
                            }
                        }
                    }
                    .disabled(store.busy || controlUrl.trimmingCharacters(in: .whitespaces).isEmpty)
                }
                TextField(l10n.serverKey, text: $serverKey)
                    .font(.callout.monospaced())
                TextField(l10n.udpPort, text: $portText, prompt: Text(l10n.autoPlaceholder))
                TextField(l10n.bindIps, text: $bindIpsText, prompt: Text(l10n.autoPlaceholder))
                HStack {
                    Spacer()
                    Button(l10n.apply) {
                        store.applyNodeSettings(
                            controlUrl: controlUrl,
                            serverKey: serverKey,
                            name: nodeName,
                            portText: portText,
                            bindIpsText: bindIpsText
                        )
                    }
                    .buttonStyle(.borderedProminent)
                }
            }

            Section(l10n.sectionSystem) {
                Toggle(
                    l10n.autoStartNode,
                    isOn: Binding(
                        get: { store.prefs.autoStartNode },
                        set: { val in
                            store.prefs.autoStartNode = val
                            store.savePreferences()
                        }
                    )
                )
                Toggle(
                    l10n.autoUpdate,
                    isOn: Binding(
                        get: { store.prefs.autoUpdate },
                        set: { store.setAutoUpdate($0) }
                    )
                )
                Toggle(
                    l10n.startAtLogin,
                    isOn: Binding(
                        get: { store.startAtLogin },
                        set: { store.setLoginItem($0) }
                    )
                )
                Toggle(
                    l10n.preventSleep,
                    isOn: Binding(
                        get: { store.prefs.preventSleep },
                        set: { store.setPreventSleep($0) }
                    )
                )
                Toggle(
                    l10n.hideDockWhenClosed,
                    isOn: Binding(
                        get: { store.prefs.hideDockWhenClosed },
                        set: { val in
                            store.prefs.hideDockWhenClosed = val
                            store.savePreferences()
                        }
                    )
                )
                Picker(
                    l10n.language,
                    selection: Binding(
                        get: { store.prefs.language },
                        set: { lang in
                            store.prefs.language = lang
                            store.savePreferences()
                        }
                    )
                ) {
                    Text(l10n.langSystem).tag(AppLanguage.system)
                    Text("简体中文").tag(AppLanguage.zh)
                    Text("English").tag(AppLanguage.en)
                }
                LabeledContent(l10n.version) {
                    HStack(spacing: 8) {
                        Text("v\(store.status?.version ?? "")")
                            .font(.callout.monospaced())
                            .foregroundStyle(.secondary)
                        if store.updating {
                            ProgressView()
                                .controlSize(.small)
                        }
                        let upd = store.status?.update
                        let label: String = {
                            if store.updating {
                                return l10n.updatingNode
                            }
                            if let upd, upd.updateAvailable, let latest = upd.latestVersion {
                                return upd.canSelfUpdate ? l10n.updateTo(latest) : l10n.downloadVersion(latest)
                            }
                            return l10n.checkUpdate
                        }()
                        Button(label) {
                            Task { await store.checkOrApplyUpdate() }
                        }
                        .controlSize(.small)
                        .disabled(store.updating)
                    }
                }
            }

            Section(l10n.sectionLock) {
                LabeledContent(l10n.lockState) {
                    if lock?.locked == true {
                        Text("\(l10n.locked) (\(lock?.keys.count ?? 0))")
                    } else {
                        Text(l10n.unlocked)
                            .foregroundStyle(.secondary)
                    }
                }
                if let keys = lock?.keys, !keys.isEmpty {
                    Text(keys.joined(separator: ", "))
                        .font(.caption.monospaced())
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                }
                HStack {
                    Button(l10n.setLockKeys) {
                        lockKeysText = ""
                        showLockSheet = true
                    }
                    if lock?.locked == true {
                        Button(l10n.resetLock, role: .destructive) {
                            confirmResetLock = true
                        }
                    }
                }
            }
        }
        .formStyle(.grouped)
        .navigationTitle(l10n.navSettings)
        .onAppear(perform: syncFromStore)
        .sheet(isPresented: $showLockSheet) {
            VStack(alignment: .leading, spacing: 14) {
                Text(l10n.lockKeysInputTitle)
                    .font(.subheadline.weight(.medium))
                TextEditor(text: $lockKeysText)
                    .font(.callout.monospaced())
                    .frame(height: 110)
                    .border(Color.secondary.opacity(0.25))
                HStack {
                    Spacer()
                    Button(l10n.cancel) {
                        showLockSheet = false
                    }
                    Button(l10n.save) {
                        if store.setLockKeys(lockKeysText) {
                            showLockSheet = false
                        }
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(lockKeysText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
            .padding(20)
            .frame(width: 440)
        }
        .alert(l10n.confirmResetLock, isPresented: $confirmResetLock) {
            Button(l10n.cancel, role: .cancel) {}
            Button(l10n.confirmResetLock, role: .destructive) {
                store.resetLock()
            }
        }
    }

    private func syncFromStore() {
        controlUrl = store.prefs.controlUrl
        serverKey = store.prefs.serverKey ?? ""
        nodeName = store.prefs.name ?? ""
        portText = store.prefs.port == 0 ? "" : "\(store.prefs.port)"
        bindIpsText = store.prefs.bindIps.joined(separator: ", ")
    }
}

// MARK: - Logs

private struct LogsDetailView: View {
    @ObservedObject var store: NodeStore
    @State private var filterText = ""
    @State private var autoScroll = true

    private var filteredLogs: [NodeLogLine] {
        let q = filterText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !q.isEmpty else { return store.logs }
        return store.logs.filter { $0.line.localizedCaseInsensitiveContains(q) }
    }

    var body: some View {
        let l10n = store.l10n
        let lines = filteredLogs

        VStack(spacing: 0) {
            HStack(spacing: 12) {
                TextField(l10n.filterLogs, text: $filterText)
                    .textFieldStyle(.roundedBorder)
                    .frame(maxWidth: 240)
                Toggle(l10n.autoScroll, isOn: $autoScroll)
                    .toggleStyle(.checkbox)
                Spacer()
                Button(l10n.copy) {
                    let all = lines.map(\.line).joined(separator: "\n")
                    store.copyToPasteboard(all)
                }
                .disabled(lines.isEmpty)
                Button(l10n.openDataDir) {
                    store.openDataFolder()
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 10)

            Divider()

            if lines.isEmpty {
                Text(l10n.noLogs)
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 3) {
                            ForEach(lines, id: \.seq) { item in
                                Text(item.line)
                                    .font(.system(size: 11.5, design: .monospaced))
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .textSelection(.enabled)
                                    .id(item.seq)
                            }
                        }
                        .padding(14)
                    }
                    .onChange(of: lines.last?.seq) { newLast in
                        if autoScroll, let newLast {
                            proxy.scrollTo(newLast, anchor: .bottom)
                        }
                    }
                    .onAppear {
                        if let last = lines.last?.seq {
                            proxy.scrollTo(last, anchor: .bottom)
                        }
                    }
                }
            }
        }
        .navigationTitle(l10n.navLogs)
    }
}
