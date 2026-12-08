package com.palveni.node.data

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import com.palveni.node.service.KeepAliveDiagnostics
import com.palveni.node.service.KeepAliveHealth
import com.palveni.node.service.KeepAliveWatchdogWorker
import com.palveni.node.service.NodeForegroundService
import com.palveni.node.service.NodeKeepAliveVpnService
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.withContext
import uniffi.palveni_node_ffi.NodeAccountInfo
import uniffi.palveni_node_ffi.NodeFfiException
import uniffi.palveni_node_ffi.NodeLockInfo
import uniffi.palveni_node_ffi.NodeLogLine
import uniffi.palveni_node_ffi.NodeProbedService
import uniffi.palveni_node_ffi.NodeServiceItem
import uniffi.palveni_node_ffi.NodeSettingsInput
import uniffi.palveni_node_ffi.NodeStatusSnapshot
import uniffi.palveni_node_ffi.PalveniNodeController
import uniffi.palveni_node_ffi.defaultControlUrl
import uniffi.palveni_node_ffi.defaultServerKey
import uniffi.palveni_node_ffi.fetchControlServerKey
import uniffi.palveni_node_ffi.validateNodeSettings
import java.io.File
import java.net.Inet4Address
import java.util.Locale

data class NodeUiState(
    val initialized: Boolean = false,
    val defaultUrl: String = "https://connect.palveni.com",
    val defaultKey: String = "",
    val config: NodeAppConfig = NodeAppConfig(),
    val status: NodeStatusSnapshot? = null,
    val services: List<NodeServiceItem> = emptyList(),
    val logs: List<NodeLogLine> = emptyList(),
    val keepAliveHealth: KeepAliveHealth? = null,
    val vpnKeepAliveActive: Boolean = false,
    val lanSubnetPrefix: String = "192.168.1.",
    val initError: String? = null
)

object NodeRepository {
    private val lock = Any()
    private lateinit var appContext: Context
    private lateinit var prefs: NodePreferences
    private lateinit var dataDir: File
    @Volatile
    private var controller: PalveniNodeController? = null
    @Volatile
    private var lastLogSeq: ULong = 0uL
    @Volatile
    private var currentDnsServers: List<String> = emptyList()

    private val _state = MutableStateFlow(NodeUiState())
    val state: StateFlow<NodeUiState> = _state.asStateFlow()

    fun init(context: Context) {
        synchronized(lock) {
            if (controller != null) return
            appContext = context.applicationContext
            prefs = NodePreferences(appContext)
            dataDir = File(appContext.filesDir, "palveni-node").apply { mkdirs() }
            val cfg = prefs.load()
            val defUrl = runCatching { defaultControlUrl() }.getOrDefault("https://connect.palveni.com")
            val defKey = runCatching { defaultServerKey() }.getOrDefault("")
            currentDnsServers = readActiveDnsServers(appContext)
            val input = buildSettingsInput(cfg, defUrl, defKey, currentDnsServers)
            val created = runCatching {
                PalveniNodeController(dataDir.absolutePath, input)
            }
            created.onSuccess { ctrl ->
                controller = ctrl
                val snap = ctrl.status()
                val svcs = runCatching { ctrl.listServices() }.getOrDefault(emptyList())
                val initialLogs = ctrl.logsSince(0uL, 400u)
                lastLogSeq = initialLogs.lastOrNull()?.seq ?: 0uL
                _state.value = NodeUiState(
                    initialized = true,
                    defaultUrl = defUrl,
                    defaultKey = defKey,
                    config = cfg,
                    status = snap,
                    services = svcs,
                    logs = initialLogs,
                    keepAliveHealth = KeepAliveDiagnostics.inspect(appContext),
                    lanSubnetPrefix = detectLanSubnetPrefix(appContext),
                    initError = null
                )
            }.onFailure { err ->
                _state.value = NodeUiState(
                    initialized = false,
                    defaultUrl = defUrl,
                    defaultKey = defKey,
                    config = cfg,
                    keepAliveHealth = KeepAliveDiagnostics.inspect(appContext),
                    lanSubnetPrefix = detectLanSubnetPrefix(appContext),
                    initError = err.message ?: err.toString()
                )
            }
        }
    }

    fun isChineseActive(): Boolean {
        return when (_state.value.config.languageMode) {
            LanguageMode.ZH -> true
            LanguageMode.EN -> false
            LanguageMode.SYSTEM -> Locale.getDefault().language.lowercase().startsWith("zh")
        }
    }

    fun isRunning(): Boolean = controller?.isServiceRunning() == true

    fun startNodeInternal() {
        val ctrl = controller ?: return
        runCatching { ctrl.start() }
        refreshAllSync()
    }

    fun stopNodeInternal() {
        val ctrl = controller ?: return
        runCatching { ctrl.stop() }
        refreshAllSync()
    }

    fun requestStart() {
        prefs.shouldBeRunning = true
        NodeForegroundService.start(appContext)
        if (_state.value.config.vpnKeepAliveEnabled) {
            NodeKeepAliveVpnService.start(appContext)
        }
    }

    fun requestStop() {
        prefs.shouldBeRunning = false
        KeepAliveWatchdogWorker.cancel(appContext)
        NodeKeepAliveVpnService.stop(appContext)
        NodeForegroundService.stop(appContext)
    }

    fun notifyVpnStateChanged(active: Boolean) {
        _state.update { it.copy(vpnKeepAliveActive = active) }
    }

    fun notifyNetworkChanged() {
        controller?.notifyNetworkChanged()
    }

    suspend fun refreshDnsIfChanged(nextDns: List<String>) = withContext(Dispatchers.IO) {
        if (nextDns == currentDnsServers) return@withContext
        currentDnsServers = nextDns
        val ctrl = controller ?: return@withContext
        if (ctrl.isServiceRunning()) {
            val st = _state.value
            val input = buildSettingsInput(st.config, st.defaultUrl, st.defaultKey, nextDns)
            runCatching { ctrl.reconfigure(input, true) }
            refreshAllSync()
        }
    }

    fun refreshSnapshotSync(): NodeStatusSnapshot? {
        val ctrl = controller ?: return null
        val snap = ctrl.status()
        _state.update { it.copy(status = snap) }
        return snap
    }

    fun refreshAllSync() {
        val ctrl = controller ?: return
        val snap = ctrl.status()
        val svcs = runCatching { ctrl.listServices() }.getOrDefault(_state.value.services)
        val newLogs = ctrl.logsSince(lastLogSeq, 300u)
        val mergedLogs = if (newLogs.isEmpty()) {
            _state.value.logs
        } else {
            lastLogSeq = newLogs.last().seq
            (_state.value.logs + newLogs).takeLast(1200)
        }
        _state.update {
            it.copy(
                status = snap,
                services = svcs,
                logs = mergedLogs,
                keepAliveHealth = KeepAliveDiagnostics.inspect(appContext),
                vpnKeepAliveActive = NodeKeepAliveVpnService.isVpnActive,
                lanSubnetPrefix = detectLanSubnetPrefix(appContext)
            )
        }
    }

    suspend fun pollOnce() = withContext(Dispatchers.IO) {
        refreshAllSync()
    }

    fun refreshKeepAliveHealth() {
        if (!::appContext.isInitialized) return
        _state.update { it.copy(keepAliveHealth = KeepAliveDiagnostics.inspect(appContext)) }
    }

    suspend fun updateAppConfig(
        nextConfig: NodeAppConfig,
        applyToNode: Boolean
    ): Result<Unit> = withContext(Dispatchers.IO) {
        val st = _state.value
        val dns = readActiveDnsServers(appContext).also { currentDnsServers = it }
        val input = buildSettingsInput(nextConfig, st.defaultUrl, st.defaultKey, dns)
        if (applyToNode) {
            val validation = runCatching { validateNodeSettings(input) }
            if (validation.isFailure) {
                return@withContext Result.failure(validation.exceptionOrNull()!!)
            }
        }
        prefs.save(nextConfig)
        _state.update { it.copy(config = nextConfig) }

        if (nextConfig.watchdogEnabled && prefs.shouldBeRunning) {
            KeepAliveWatchdogWorker.schedule(appContext)
        } else if (!nextConfig.watchdogEnabled) {
            KeepAliveWatchdogWorker.cancel(appContext)
        }
        NodeForegroundService.reloadLocks(appContext)

        if (nextConfig.vpnKeepAliveEnabled) {
            if (prefs.shouldBeRunning && !NodeKeepAliveVpnService.isVpnActive) {
                NodeKeepAliveVpnService.start(appContext)
            }
        } else if (NodeKeepAliveVpnService.isVpnActive) {
            NodeKeepAliveVpnService.stop(appContext)
        }

        if (applyToNode) {
            val ctrl = controller
            if (ctrl != null) {
                val wasRunning = ctrl.isServiceRunning()
                val reconfigured = runCatching { ctrl.reconfigure(input, wasRunning) }
                if (reconfigured.isFailure) {
                    return@withContext Result.failure(reconfigured.exceptionOrNull()!!)
                }
                refreshAllSync()
            } else {
                // Retry initialization if initial settings were invalid.
                synchronized(lock) {
                    controller = runCatching { PalveniNodeController(dataDir.absolutePath, input) }.getOrNull()
                }
                refreshAllSync()
            }
        }
        Result.success(Unit)
    }

    suspend fun fetchServerKey(url: String): Result<String> = withContext(Dispatchers.IO) {
        runCatching { fetchControlServerKey(url) }
    }

    suspend fun startEnrollCode(): Result<Unit> = withContext(Dispatchers.IO) {
        val ctrl = controller ?: return@withContext Result.failure(IllegalStateException("Node not initialized"))
        runCatching {
            if (!ctrl.isServiceRunning()) {
                prefs.shouldBeRunning = true
                NodeForegroundService.start(appContext)
            }
            ctrl.startEnrollCode()
            refreshAllSync()
        }
    }

    suspend fun cancelEnrollCode() = withContext(Dispatchers.IO) {
        controller?.cancelEnrollCode()
        refreshAllSync()
    }

    suspend fun joinWithKey(key: String): Result<NodeAccountInfo> = withContext(Dispatchers.IO) {
        val ctrl = controller ?: return@withContext Result.failure(IllegalStateException("Node not initialized"))
        runCatching {
            val account = ctrl.joinWithKey(key.trim())
            if (!ctrl.isServiceRunning()) {
                prefs.shouldBeRunning = true
                NodeForegroundService.start(appContext)
            }
            refreshAllSync()
            account
        }
    }

    suspend fun resetAccount(): Result<Unit> = withContext(Dispatchers.IO) {
        val ctrl = controller ?: return@withContext Result.failure(IllegalStateException("Node not initialized"))
        runCatching {
            val wasRunning = ctrl.isServiceRunning()
            ctrl.resetAccount()
            if (wasRunning) {
                ctrl.start()
            }
            refreshAllSync()
        }
    }

    suspend fun addService(
        name: String,
        target: String,
        kind: String?,
        id: String?
    ): Result<NodeServiceItem> = withContext(Dispatchers.IO) {
        val ctrl = controller ?: return@withContext Result.failure(IllegalStateException("Node not initialized"))
        runCatching {
            val item = ctrl.addService(name, target, kind, id)
            refreshAllSync()
            item
        }
    }

    suspend fun updateService(
        idOrName: String,
        name: String?,
        target: String?,
        kind: String?
    ): Result<NodeServiceItem> = withContext(Dispatchers.IO) {
        val ctrl = controller ?: return@withContext Result.failure(IllegalStateException("Node not initialized"))
        runCatching {
            val item = ctrl.updateService(idOrName, name, target, kind)
            refreshAllSync()
            item
        }
    }

    suspend fun removeService(idOrName: String): Result<NodeServiceItem> = withContext(Dispatchers.IO) {
        val ctrl = controller ?: return@withContext Result.failure(IllegalStateException("Node not initialized"))
        runCatching {
            val item = ctrl.removeService(idOrName)
            refreshAllSync()
            item
        }
    }

    suspend fun probeLocalServices(): Result<List<NodeProbedService>> = withContext(Dispatchers.IO) {
        val ctrl = controller ?: return@withContext Result.failure(IllegalStateException("Node not initialized"))
        runCatching { ctrl.probeLocalServices() }
    }

    suspend fun probeHostServices(host: String): Result<List<NodeProbedService>> = withContext(Dispatchers.IO) {
        val ctrl = controller ?: return@withContext Result.failure(IllegalStateException("Node not initialized"))
        runCatching { ctrl.probeHostServices(host) }
    }

    suspend fun setLockKeys(rawKeys: List<String>): Result<NodeLockInfo> = withContext(Dispatchers.IO) {
        val ctrl = controller ?: return@withContext Result.failure(IllegalStateException("Node not initialized"))
        runCatching {
            val info = ctrl.setLockKeys(rawKeys)
            refreshAllSync()
            info
        }
    }

    suspend fun resetLock(): Result<NodeLockInfo> = withContext(Dispatchers.IO) {
        val ctrl = controller ?: return@withContext Result.failure(IllegalStateException("Node not initialized"))
        runCatching {
            val info = ctrl.resetLock()
            refreshAllSync()
            info
        }
    }

    fun readableError(error: Throwable): String {
        return when (error) {
            is NodeFfiException.Invalid -> error.reason
            is NodeFfiException.Conflict -> error.reason
            is NodeFfiException.NotFound -> error.reason
            is NodeFfiException.Enroll -> error.reason
            is NodeFfiException.Internal -> error.reason
            else -> error.message ?: error.toString()
        }
    }

    private fun buildSettingsInput(
        config: NodeAppConfig,
        defaultUrl: String,
        defaultKey: String,
        dnsServers: List<String>
    ): NodeSettingsInput {
        return NodeSettingsInput(
            controlUrl = config.effectiveControlUrl(defaultUrl),
            serverKey = config.effectiveServerKey(defaultKey),
            name = config.nodeName.trim().ifEmpty { defaultAndroidNodeName() },
            port = config.udpPort.coerceIn(0, 65535).toUShort(),
            bindIps = config.parsedBindIps(),
            dnsServers = dnsServers
        )
    }

    fun readActiveDnsServers(context: Context): List<String> {
        val cm = context.getSystemService(ConnectivityManager::class.java) ?: return emptyList()
        val active = cm.activeNetwork ?: return emptyList()
        val props = cm.getLinkProperties(active) ?: return emptyList()
        return props.dnsServers
            .mapNotNull { it.hostAddress?.substringBefore('%') }
            .distinct()
    }

    fun extractIpv4SubnetPrefix(ipv4: String?): String? {
        if (ipv4.isNullOrBlank()) return null
        val parts = ipv4.trim().split('.')
        if (parts.size != 4) return null
        val octets = parts.mapNotNull { it.toIntOrNull() }
        if (octets.size != 4 || octets.any { it !in 0..255 }) return null
        if (octets[0] == 127) return null
        return "${octets[0]}.${octets[1]}.${octets[2]}."
    }

    private fun detectLanSubnetPrefix(context: Context): String {
        val cm = context.getSystemService(ConnectivityManager::class.java) ?: return "192.168.1."
        val active = cm.activeNetwork ?: return "192.168.1."
        val caps = cm.getNetworkCapabilities(active)
        if (caps != null && !caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) &&
            !caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)
        ) {
            return "192.168.1."
        }
        val props = cm.getLinkProperties(active) ?: return "192.168.1."
        val ipv4 = props.linkAddresses
            .mapNotNull { it.address as? Inet4Address }
            .firstOrNull { !it.isLoopbackAddress && it.isSiteLocalAddress }
            ?.hostAddress
        return extractIpv4SubnetPrefix(ipv4) ?: "192.168.1."
    }
}
