package com.palveni.node.data

import android.content.Context
import android.os.Build

enum class ServerMode(val raw: String) {
    DEFAULT("default"),
    CUSTOM("custom");

    companion object {
        fun fromRaw(raw: String?): ServerMode =
            entries.firstOrNull { it.raw == raw } ?: DEFAULT
    }
}

enum class ThemeMode(val raw: String) {
    SYSTEM("system"),
    DARK("dark"),
    LIGHT("light");

    companion object {
        fun fromRaw(raw: String?): ThemeMode =
            entries.firstOrNull { it.raw == raw } ?: SYSTEM
    }
}

enum class LanguageMode(val raw: String) {
    SYSTEM("system"),
    ZH("zh"),
    EN("en");

    companion object {
        fun fromRaw(raw: String?): LanguageMode =
            entries.firstOrNull { it.raw == raw } ?: SYSTEM
    }
}

data class NodeAppConfig(
    val serverMode: ServerMode = ServerMode.DEFAULT,
    val customControlUrl: String = "",
    val customServerKey: String = "",
    val nodeName: String = defaultAndroidNodeName(),
    val udpPort: Int = 0,
    val bindIpsRaw: String = "",
    val themeMode: ThemeMode = ThemeMode.SYSTEM,
    val languageMode: LanguageMode = LanguageMode.SYSTEM,
    val autoStartOnBoot: Boolean = true,
    val keepCpuAwake: Boolean = true,
    val keepWifiLowLatency: Boolean = true,
    val watchdogEnabled: Boolean = true,
    val keepScreenOnWhenCharging: Boolean = false,
    val vpnKeepAliveEnabled: Boolean = false
) {
    fun effectiveControlUrl(defaultUrl: String): String =
        if (serverMode == ServerMode.DEFAULT) defaultUrl else customControlUrl.trim().trimEnd('/')

    fun effectiveServerKey(defaultKey: String): String? =
        if (serverMode == ServerMode.DEFAULT) {
            defaultKey
        } else {
            customServerKey.trim().ifEmpty { null }
        }

    fun parsedBindIps(): List<String> =
        bindIpsRaw
            .split(',', '\n', ' ')
            .map { it.trim() }
            .filter { it.isNotEmpty() }
}

fun defaultAndroidNodeName(): String {
    val model = Build.MODEL?.trim().orEmpty()
    val brand = Build.BRAND?.trim().orEmpty()
    val raw = when {
        model.isEmpty() -> "Android Node"
        brand.isNotEmpty() && !model.startsWith(brand, ignoreCase = true) ->
            "${brand.replaceFirstChar { it.uppercase() }} $model"
        else -> model
    }
    return raw.take(64)
}

class NodePreferences(context: Context) {
    private val prefs = context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    var shouldBeRunning: Boolean
        get() = prefs.getBoolean(KEY_SHOULD_RUN, false)
        set(value) { prefs.edit().putBoolean(KEY_SHOULD_RUN, value).apply() }

    val autoStartOnBoot: Boolean
        get() = prefs.getBoolean(KEY_AUTO_START, true)

    val watchdogEnabled: Boolean
        get() = prefs.getBoolean(KEY_WATCHDOG, true)

    fun load(): NodeAppConfig = NodeAppConfig(
        serverMode = ServerMode.fromRaw(prefs.getString(KEY_SERVER_MODE, ServerMode.DEFAULT.raw)),
        customControlUrl = prefs.getString(KEY_CUSTOM_URL, "") ?: "",
        customServerKey = prefs.getString(KEY_CUSTOM_KEY, "") ?: "",
        nodeName = prefs.getString(KEY_NODE_NAME, null)?.takeIf { it.isNotBlank() } ?: defaultAndroidNodeName(),
        udpPort = prefs.getInt(KEY_UDP_PORT, 0).coerceIn(0, 65535),
        bindIpsRaw = prefs.getString(KEY_BIND_IPS, "") ?: "",
        themeMode = ThemeMode.fromRaw(prefs.getString(KEY_THEME, ThemeMode.SYSTEM.raw)),
        languageMode = LanguageMode.fromRaw(prefs.getString(KEY_LANG, LanguageMode.SYSTEM.raw)),
        autoStartOnBoot = prefs.getBoolean(KEY_AUTO_START, true),
        keepCpuAwake = prefs.getBoolean(KEY_CPU_WAKE, true),
        keepWifiLowLatency = prefs.getBoolean(KEY_WIFI_LOCK, true),
        watchdogEnabled = prefs.getBoolean(KEY_WATCHDOG, true),
        keepScreenOnWhenCharging = prefs.getBoolean(KEY_SCREEN_CHARGING, false),
        vpnKeepAliveEnabled = prefs.getBoolean(KEY_VPN_KEEP_ALIVE, false)
    )

    fun save(config: NodeAppConfig) {
        prefs.edit()
            .putString(KEY_SERVER_MODE, config.serverMode.raw)
            .putString(KEY_CUSTOM_URL, config.customControlUrl.trim())
            .putString(KEY_CUSTOM_KEY, config.customServerKey.trim())
            .putString(KEY_NODE_NAME, config.nodeName.trim().ifEmpty { defaultAndroidNodeName() })
            .putInt(KEY_UDP_PORT, config.udpPort.coerceIn(0, 65535))
            .putString(KEY_BIND_IPS, config.bindIpsRaw.trim())
            .putString(KEY_THEME, config.themeMode.raw)
            .putString(KEY_LANG, config.languageMode.raw)
            .putBoolean(KEY_AUTO_START, config.autoStartOnBoot)
            .putBoolean(KEY_CPU_WAKE, config.keepCpuAwake)
            .putBoolean(KEY_WIFI_LOCK, config.keepWifiLowLatency)
            .putBoolean(KEY_WATCHDOG, config.watchdogEnabled)
            .putBoolean(KEY_SCREEN_CHARGING, config.keepScreenOnWhenCharging)
            .putBoolean(KEY_VPN_KEEP_ALIVE, config.vpnKeepAliveEnabled)
            .apply()
    }

    companion object {
        private const val PREFS_NAME = "palveni_node_prefs"
        private const val KEY_SHOULD_RUN = "should_be_running"
        private const val KEY_SERVER_MODE = "server_mode"
        private const val KEY_CUSTOM_URL = "custom_control_url"
        private const val KEY_CUSTOM_KEY = "custom_server_key"
        private const val KEY_NODE_NAME = "node_name"
        private const val KEY_UDP_PORT = "udp_port"
        private const val KEY_BIND_IPS = "bind_ips"
        private const val KEY_THEME = "theme_mode"
        private const val KEY_LANG = "language_mode"
        private const val KEY_AUTO_START = "auto_start_boot"
        private const val KEY_CPU_WAKE = "keep_cpu_awake"
        private const val KEY_WIFI_LOCK = "keep_wifi_low_latency"
        private const val KEY_WATCHDOG = "watchdog_enabled"
        private const val KEY_SCREEN_CHARGING = "keep_screen_charging"
        private const val KEY_VPN_KEEP_ALIVE = "vpn_keep_alive_enabled"
    }
}
