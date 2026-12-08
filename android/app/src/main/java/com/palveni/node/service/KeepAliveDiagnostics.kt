package com.palveni.node.service

import android.Manifest
import android.annotation.SuppressLint
import android.app.ActivityManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.ConnectivityManager
import android.net.Uri
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import androidx.core.content.ContextCompat

enum class OemFamily {
    XIAOMI,
    HUAWEI,
    HONOR,
    OPPO,
    VIVO,
    SAMSUNG,
    GENERIC
}

data class KeepAliveHealth(
    val notificationsAllowed: Boolean,
    val ignoringBatteryOptimizations: Boolean,
    val backgroundUnrestricted: Boolean,
    val unrestrictedBackgroundData: Boolean,
    val oemFamily: OemFamily,
    val manufacturerLabel: String
) {
    val coreReady: Boolean
        get() = notificationsAllowed && ignoringBatteryOptimizations && backgroundUnrestricted

    val readyCount: Int
        get() = listOf(
            notificationsAllowed,
            ignoringBatteryOptimizations,
            backgroundUnrestricted,
            unrestrictedBackgroundData
        ).count { it }
}

object KeepAliveDiagnostics {
    fun detectOem(manufacturer: String = Build.MANUFACTURER.orEmpty(), brand: String = Build.BRAND.orEmpty()): OemFamily {
        val combined = "$manufacturer $brand".lowercase()
        return when {
            combined.contains("xiaomi") || combined.contains("redmi") || combined.contains("poco") -> OemFamily.XIAOMI
            combined.contains("honor") -> OemFamily.HONOR
            combined.contains("huawei") -> OemFamily.HUAWEI
            combined.contains("oppo") || combined.contains("oneplus") || combined.contains("realme") -> OemFamily.OPPO
            combined.contains("vivo") || combined.contains("iqoo") -> OemFamily.VIVO
            combined.contains("samsung") -> OemFamily.SAMSUNG
            else -> OemFamily.GENERIC
        }
    }

    fun inspect(context: Context): KeepAliveHealth {
        val notificationsAllowed = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            ContextCompat.checkSelfPermission(
                context,
                Manifest.permission.POST_NOTIFICATIONS
            ) == PackageManager.PERMISSION_GRANTED
        } else {
            true
        }
        val powerManager = context.getSystemService(PowerManager::class.java)
        val ignoringBattery = powerManager?.isIgnoringBatteryOptimizations(context.packageName) ?: false

        val activityManager = context.getSystemService(ActivityManager::class.java)
        val backgroundUnrestricted = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            !(activityManager?.isBackgroundRestricted ?: false)
        } else {
            true
        }

        val connectivityManager = context.getSystemService(ConnectivityManager::class.java)
        val unrestrictedData = connectivityManager?.restrictBackgroundStatus !=
            ConnectivityManager.RESTRICT_BACKGROUND_STATUS_ENABLED

        val oem = detectOem()
        val label = Build.MANUFACTURER?.trim().takeUnless { it.isNullOrEmpty() } ?: "Android"
        return KeepAliveHealth(
            notificationsAllowed = notificationsAllowed,
            ignoringBatteryOptimizations = ignoringBattery,
            backgroundUnrestricted = backgroundUnrestricted,
            unrestrictedBackgroundData = unrestrictedData,
            oemFamily = oem,
            manufacturerLabel = label
        )
    }

    @SuppressLint("BatteryLife")
    fun openIgnoreBatteryOptimizations(context: Context) {
        val direct = Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS).apply {
            data = Uri.parse("package:${context.packageName}")
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        if (!tryStart(context, direct)) {
            val listIntent = Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            if (!tryStart(context, listIntent)) {
                openAppDetails(context)
            }
        }
    }

    fun openNotificationSettings(context: Context) {
        val intent = Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).apply {
            putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        if (!tryStart(context, intent)) {
            openAppDetails(context)
        }
    }

    fun openUnrestrictedDataSettings(context: Context) {
        val intent = Intent(Settings.ACTION_IGNORE_BACKGROUND_DATA_RESTRICTIONS_SETTINGS).apply {
            data = Uri.parse("package:${context.packageName}")
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        if (!tryStart(context, intent)) {
            openAppDetails(context)
        }
    }

    fun openVpnSettings(context: Context) {
        val intent = Intent(Settings.ACTION_VPN_SETTINGS).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        if (!tryStart(context, intent)) {
            val wireless = Intent(Settings.ACTION_WIRELESS_SETTINGS).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            if (!tryStart(context, wireless)) {
                openAppDetails(context)
            }
        }
    }

    fun openOemAutoStartSettings(context: Context) {
        val candidates = when (detectOem()) {
            OemFamily.XIAOMI -> listOf(
                ComponentName("com.miui.securitycenter", "com.miui.permcenter.autostart.AutoStartManagementActivity"),
                ComponentName("com.miui.powerkeeper", "com.miui.powerkeeper.ui.HiddenAppsConfigActivity")
            )
            OemFamily.HUAWEI -> listOf(
                ComponentName("com.huawei.systemmanager", "com.huawei.systemmanager.startupmgr.ui.StartupNormalAppListActivity"),
                ComponentName("com.huawei.systemmanager", "com.huawei.systemmanager.optimize.process.ProtectActivity"),
                ComponentName("com.huawei.systemmanager", "com.huawei.systemmanager.appcontrol.activity.StartupAppControlActivity")
            )
            OemFamily.HONOR -> listOf(
                ComponentName("com.hihonor.systemmanager", "com.hihonor.systemmanager.startupmgr.ui.StartupNormalAppListActivity"),
                ComponentName("com.huawei.systemmanager", "com.huawei.systemmanager.startupmgr.ui.StartupNormalAppListActivity")
            )
            OemFamily.OPPO -> listOf(
                ComponentName("com.coloros.safecenter", "com.coloros.safecenter.permission.startup.StartupAppListActivity"),
                ComponentName("com.oplus.safecenter", "com.oplus.safecenter.permission.startup.StartupAppListActivity"),
                ComponentName("com.oppo.safe", "com.oppo.safe.permission.startup.StartupAppListActivity")
            )
            OemFamily.VIVO -> listOf(
                ComponentName("com.iqoo.secure", "com.iqoo.secure.ui.phoneoptimize.BgStartUpManager"),
                ComponentName("com.vivo.permissionmanager", "com.vivo.permissionmanager.activity.BgStartUpManagerActivity"),
                ComponentName("com.iqoo.secure", "com.iqoo.secure.ui.phoneoptimize.AddWhiteListActivity")
            )
            OemFamily.SAMSUNG -> listOf(
                ComponentName("com.samsung.android.lool", "com.samsung.android.sm.battery.ui.BatteryActivity"),
                ComponentName("com.samsung.android.sm", "com.samsung.android.sm.battery.ui.BatteryActivity")
            )
            OemFamily.GENERIC -> emptyList()
        }
        for (component in candidates) {
            val intent = Intent().apply {
                this.component = component
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            if (tryStart(context, intent)) return
        }
        openAppDetails(context)
    }

    fun openAppDetails(context: Context) {
        val intent = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS).apply {
            data = Uri.parse("package:${context.packageName}")
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        tryStart(context, intent)
    }

    private fun tryStart(context: Context, intent: Intent): Boolean {
        return try {
            if (intent.resolveActivity(context.packageManager) != null) {
                context.startActivity(intent)
                true
            } else {
                false
            }
        } catch (_: Exception) {
            false
        }
    }
}
