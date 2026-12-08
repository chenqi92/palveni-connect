package com.palveni.node.service

import android.app.Notification
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.VpnService
import android.os.Build
import android.os.ParcelFileDescriptor
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import com.palveni.node.PalveniNodeApp
import com.palveni.node.R
import com.palveni.node.data.NodePreferences
import com.palveni.node.data.NodeRepository
import com.palveni.node.ui.MainActivity

/**
 * Optional zero-interception keep-alive VpnService.
 *
 * Allocates an isolated RFC 2544 host address (`198.18.0.2/32`) with a single
 * dummy host route (`198.18.0.1/32`) and excludes this app via
 * `addDisallowedApplication(packageName)`. Zero real LAN or Internet traffic
 * is routed into the TUN interface, while Android's ConnectivityService binds
 * this process at VPN priority and can auto-restart it via Always-on VPN.
 *
 * Disabled by default; if another VPN app takes the system VPN slot
 * (`onRevoke`), only this VPN wrapper stops and the node seamlessly keeps
 * running in [NodeForegroundService].
 */
class NodeKeepAliveVpnService : VpnService() {
    private var tunInterface: ParcelFileDescriptor? = null

    override fun onCreate() {
        super.onCreate()
        NodeRepository.init(this)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            teardownAndStop()
            return START_NOT_STICKY
        }

        val prefs = NodePreferences(this)
        val startedBySystemAlwaysOn = intent == null || intent.action == SERVICE_INTERFACE
        if (startedBySystemAlwaysOn) {
            prefs.shouldBeRunning = true
            if (!prefs.load().vpnKeepAliveEnabled) {
                prefs.save(prefs.load().copy(vpnKeepAliveEnabled = true))
            }
        }

        promoteToForeground(buildGuardianNotification())

        val established = establishZeroInterceptionTunnel()
        if (!established) {
            isVpnActive = false
            NodeRepository.notifyVpnStateChanged(active = false)
            stopSelf()
            return START_NOT_STICKY
        }

        isVpnActive = true
        NodeRepository.notifyVpnStateChanged(active = true)

        if (prefs.shouldBeRunning && !NodeForegroundService.isAlive) {
            NodeForegroundService.start(this)
        }
        return START_STICKY
    }

    override fun onRevoke() {
        // Another VPN app (e.g. Clash / Tailscale) took the single system VPN slot.
        // Fall back gracefully to standard NodeForegroundService without stopping the node.
        closeTunnel()
        isVpnActive = false
        NodeRepository.notifyVpnStateChanged(active = false)
        stopForeground(STOP_FOREGROUND_DETACH)
        if (NodeForegroundService.isAlive) {
            NodeForegroundService.refreshNotification(this)
        }
        stopSelf()
    }

    override fun onDestroy() {
        closeTunnel()
        isVpnActive = false
        NodeRepository.notifyVpnStateChanged(active = false)
        if (NodeForegroundService.isAlive) {
            NodeForegroundService.refreshNotification(this)
        }
        super.onDestroy()
    }

    private fun teardownAndStop() {
        closeTunnel()
        isVpnActive = false
        NodeRepository.notifyVpnStateChanged(active = false)
        stopForeground(STOP_FOREGROUND_DETACH)
        if (NodeForegroundService.isAlive) {
            NodeForegroundService.refreshNotification(this)
        }
        stopSelf()
    }

    private fun establishZeroInterceptionTunnel(): Boolean {
        if (tunInterface != null) return true
        return try {
            val builder = Builder()
                .setSession("Palveni Node")
                .addAddress(DUMMY_LOCAL_ADDRESS, 32)
                .addRoute(DUMMY_ROUTE_ADDRESS, 32)
                .setMtu(1500)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                builder.setMetered(false)
            }
            // Exclude our own process so Rust iroh sockets & LAN probes always use physical Wi-Fi.
            runCatching { builder.addDisallowedApplication(packageName) }
            val fd = builder.establish() ?: return false
            tunInterface = fd
            true
        } catch (_: Exception) {
            false
        }
    }

    private fun closeTunnel() {
        runCatching { tunInterface?.close() }
        tunInterface = null
    }

    private fun promoteToForeground(notification: Notification) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(
                NodeForegroundService.NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE
            )
        } else {
            startForeground(NodeForegroundService.NOTIFICATION_ID, notification)
        }
    }

    private fun buildGuardianNotification(): Notification {
        val openIntent = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            },
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
        val isZh = NodeRepository.isChineseActive()
        return NotificationCompat.Builder(this, PalveniNodeApp.CHANNEL_NODE_STATUS)
            .setSmallIcon(R.drawable.ic_stat_node)
            .setContentTitle(if (isZh) "Palveni Node · VPN 强保活已开启" else "Palveni Node · VPN Keep-Alive active")
            .setContentText(if (isZh) "仅用于后台保活，不接管设备流量" else "Keep-alive channel only; zero traffic intercepted")
            .setContentIntent(openIntent)
            .setOngoing(true)
            .setSilent(true)
            .setCategory(NotificationCompat.CATEGORY_SERVICE)
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .build()
    }

    companion object {
        const val ACTION_START = "com.palveni.node.vpn.START"
        const val ACTION_STOP = "com.palveni.node.vpn.STOP"
        const val DUMMY_LOCAL_ADDRESS = "198.18.0.2"
        const val DUMMY_ROUTE_ADDRESS = "198.18.0.1"

        @Volatile
        var isVpnActive: Boolean = false
            private set

        fun isPrepared(context: Context): Boolean = prepare(context.applicationContext) == null

        fun start(context: Context): Boolean {
            if (!isPrepared(context)) return false
            val intent = Intent(context.applicationContext, NodeKeepAliveVpnService::class.java)
                .setAction(ACTION_START)
            ContextCompat.startForegroundService(context.applicationContext, intent)
            return true
        }

        fun stop(context: Context) {
            if (!isVpnActive) return
            val intent = Intent(context.applicationContext, NodeKeepAliveVpnService::class.java)
                .setAction(ACTION_STOP)
            runCatching { context.applicationContext.startService(intent) }
        }
    }
}
