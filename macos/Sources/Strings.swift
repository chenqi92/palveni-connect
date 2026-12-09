import Foundation

enum AppLanguage: String, CaseIterable, Codable, Identifiable {
    case system
    case zh
    case en

    var id: String { rawValue }

    var resolvedIsZh: Bool {
        switch self {
        case .zh:
            return true
        case .en:
            return false
        case .system:
            let preferred = Locale.preferredLanguages.first?.lowercased() ?? "en"
            return preferred.hasPrefix("zh")
        }
    }
}

struct L10n {
    let zh: Bool

    func t(_ zhText: String, _ enText: String) -> String {
        zh ? zhText : enText
    }

    var appName: String { "Palveni Node" }

    // Sidebar
    var navOverview: String { t("概览", "Overview") }
    var navServices: String { t("服务", "Services") }
    var navAccount: String { t("账号", "Account") }
    var navSettings: String { t("设置", "Settings") }
    var navLogs: String { t("日志", "Logs") }

    // States
    var stateOnline: String { t("在线", "Online") }
    var stateConnecting: String { t("连接中", "Connecting") }
    var stateWaitingJoin: String { t("待加入账号", "Not Enrolled") }
    var stateSuspended: String { t("已暂停", "Suspended") }
    var stateStopped: String { t("已停止", "Stopped") }

    // Actions
    var start: String { t("启动", "Start") }
    var stop: String { t("停止", "Stop") }
    var startNode: String { t("启动节点", "Start Node") }
    var stopNode: String { t("停止节点", "Stop Node") }
    var refreshNetwork: String { t("刷新网络", "Refresh Network") }
    var openWindow: String { t("打开主窗口", "Open Palveni Node") }
    var copy: String { t("复制", "Copy") }
    var copied: String { t("已复制", "Copied") }
    var save: String { t("保存", "Save") }
    var apply: String { t("应用", "Apply") }
    var cancel: String { t("取消", "Cancel") }
    var add: String { t("添加", "Add") }
    var edit: String { t("编辑", "Edit") }
    var remove: String { t("移除", "Remove") }
    var quit: String { t("退出 Palveni Node", "Quit Palveni Node") }

    // Metrics & Overview
    var tunnels: String { t("活跃隧道", "Tunnels") }
    var services: String { t("开放服务", "Services") }
    var homeRelay: String { t("主中继", "Home Relay") }
    var network: String { t("网络", "Network") }
    var relays: String { t("中继延迟", "Relays") }
    var nodeKey: String { t("节点公钥", "Node Key") }
    var version: String { t("版本", "Version") }
    var lastSync: String { t("同步", "Sync") }
    var symmetricNat: String { t("对称 NAT", "Symmetric NAT") }
    var coneNat: String { t("锥形 NAT", "Cone NAT") }

    // Services
    var scanLocal: String { t("扫描本机", "Scan Local") }
    var scanLan: String { t("扫描局域网", "Scan Host") }
    var scan: String { t("扫描", "Scan") }
    var hostIpPlaceholder: String { "192.168.0.2" }
    var discovered: String { t("发现服务", "Discovered") }
    var clear: String { t("清除", "Clear") }
    var noServices: String { t("暂无开放服务", "No services") }
    var serviceName: String { t("名称", "Name") }
    var serviceTarget: String { t("目标地址", "Target") }
    var serviceKind: String { t("协议", "Protocol") }
    var fromConfigTag: String { "node.toml" }
    var newServiceTitle: String { t("添加服务", "Add Service") }
    var editServiceTitle: String { t("编辑服务", "Edit Service") }

    // Account
    var owner: String { t("所属账号", "Owner") }
    var deviceId: String { t("设备 ID", "Device ID") }
    var controlServer: String { t("控制服务器", "Control Server") }
    var enrollMethodCode: String { t("配对码", "Pairing Code") }
    var enrollMethodKey: String { t("一次性密钥", "Enrollment Key") }
    var getCode: String { t("获取配对码", "Get Code") }
    var lanCode: String { t("局域网短码", "LAN Code") }
    var fullCode: String { t("完整配对码", "Full Code") }
    var keyPlaceholder: String { t("粘贴一次性密钥", "Paste enrollment key") }
    var join: String { t("加入", "Join") }
    var leaveAccount: String { t("退出账号…", "Leave Account…") }
    var confirmLeaveAccount: String { t("退出账号", "Leave Account") }

    // Settings & Lock
    var sectionNode: String { t("节点", "Node") }
    var sectionSystem: String { t("系统", "System") }
    var sectionLock: String { t("节点锁", "Node Lock") }
    var nodeName: String { t("名称", "Name") }
    var serverKey: String { t("服务器公钥", "Server Key") }
    var fetchKey: String { t("获取公钥", "Fetch Key") }
    var udpPort: String { t("UDP 端口", "UDP Port") }
    var bindIps: String { t("绑定 IP", "Bind IPs") }
    var autoPlaceholder: String { t("自动", "Auto") }
    var autoStartNode: String { t("启动时自动运行节点", "Auto-start Node") }
    var autoUpdate: String { t("空闲时自动更新", "Auto-update When Idle") }
    var startAtLogin: String { t("登录时自动启动", "Start at Login") }
    var preventSleep: String { t("运行时防止系统休眠", "Prevent Idle Sleep") }
    var hideDockWhenClosed: String { t("关闭窗口时隐藏程序坞图标", "Hide Dock Icon When Closed") }
    var checkUpdate: String { t("检查更新", "Check for Updates") }
    var updatingNode: String { t("正在更新…", "Updating…") }
    var language: String { t("语言", "Language") }

    func updateTo(_ ver: String) -> String {
        zh ? "更新到 v\(ver)" : "Update to v\(ver)"
    }

    func downloadVersion(_ ver: String) -> String {
        zh ? "下载 v\(ver)" : "Download v\(ver)"
    }

    func upToDate(_ ver: String) -> String {
        zh ? "已是最新版本 (v\(ver))" : "Up to date (v\(ver))"
    }
    var langSystem: String { t("跟随系统", "System") }
    var lockState: String { t("状态", "Status") }
    var locked: String { t("已锁定", "Locked") }
    var unlocked: String { t("未锁定", "Unlocked") }
    var setLockKeys: String { t("设置锁公钥…", "Set Lock Keys…") }
    var resetLock: String { t("重置锁…", "Reset Lock…") }
    var confirmResetLock: String { t("重置锁", "Reset Lock") }
    var lockKeysInputTitle: String { t("锁公钥（64 位十六进制，多个以逗号或换行分隔）", "Lock Public Keys (64-hex, comma or newline separated)") }

    // Logs
    var filterLogs: String { t("筛选", "Filter") }
    var autoScroll: String { t("自动滚动", "Auto-scroll") }
    var openDataDir: String { t("数据目录", "Data Folder") }
    var noLogs: String { t("暂无日志", "No logs") }

    func menuTunnels(_ count: UInt32) -> String {
        zh ? "\(count) 条隧道" : "\(count) tunnel\(count == 1 ? "" : "s")"
    }
}
