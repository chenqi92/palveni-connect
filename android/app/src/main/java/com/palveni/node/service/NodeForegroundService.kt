package com.palveni.node.service

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import com.palveni.node.PalveniNodeApp
import com.palveni.node.R
import com.palveni.node.data.NodePreferences
import com.palveni.node.data.NodeRepository
import com.palveni.node.ui.MainActivity
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

class NodeForegroundService : Service() {
    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private var notificationLoopJob: Job? = null
    private var wakeLock: PowerManager.WakeLock? = null
    private var wifiLock: WifiManager.WifiLock? = null
    private var networkCallback: ConnectivityManager.NetworkCallback? = null
    private var dozeReceiverRegistered = false
    private var lastDnsSignature: List<String> = emptyList()

    private val dozeReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            if (intent?.action == PowerManager.ACTION_DEVICE_IDLE_MODE_CHANGED) {
                val pm = getSystemService(PowerManager::class.java)
                if (pm?.isDeviceIdleMode == false) {
                    NodeRepository.notifyNetworkChanged()
                }
            }
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        isAlive = true
        NodeRepository.init(this)
        promoteToForeground(buildNotification("Starting home node…", "Connecting to control server"))
        registerNetworkMonitor()
        registerDozeMonitor()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_STOP -> {
                NodePreferences(this).shouldBeRunning = false
                KeepAliveWatchdogWorker.cancel(this)
                serviceScope.launch {
                    NodeRepository.stopNodeInternal()
                    stopSelf()
                }
                return START_NOT_STICKY
            }
            ACTION_REFRESH_NETWORK -> {
                serviceScope.launch {
                    NodeRepository.notifyNetworkChanged()
                    updateNotificationNow()
                }
                return START_STICKY
            }
            ACTION_RELOAD_LOCKS -> {
                applyPowerLocks()
                return START_STICKY
            }
            ACTION_REFRESH_NOTIFICATION -> {
                serviceScope.launch { updateNotificationNow() }
                return START_STICKY
            }
        }

        val prefs = NodePreferences(this)
        prefs.shouldBeRunning = true
        if (prefs.watchdogEnabled) {
            KeepAliveWatchdogWorker.schedule(this)
        } else {
            KeepAliveWatchdogWorker.cancel(this)
        }
        applyPowerLocks()
        if (prefs.load().vpnKeepAliveEnabled && !NodeKeepAliveVpnService.isVpnActive) {
            NodeKeepAliveVpnService.start(this)
        }

        serviceScope.launch {
            NodeRepository.startNodeInternal()
            updateNotificationNow()
        }
        startNotificationTicker()
        return START_STICKY
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        super.onTaskRemoved(rootIntent)
        val prefs = NodePreferences(this)
        if (prefs.shouldBeRunning) {
            KeepAliveWatchdogWorker.scheduleImmediateRecovery(this)
        }
    }

    override fun onDestroy() {
        isAlive = false
        notificationLoopJob?.cancel()
        unregisterNetworkMonitor()
        unregisterDozeMonitor()
        releasePowerLocks()
        serviceScope.cancel()
        super.onDestroy()
    }

    private fun promoteToForeground(notification: Notification) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(
                NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE
            )
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
    }

    private fun startNotificationTicker() {
        if (notificationLoopJob?.isActive == true) return
        notificationLoopJob = serviceScope.launch {
            while (isActive) {
                updateNotificationNow()
                delay(10_000)
            }
        }
    }

    private fun updateNotificationNow() {
        val snapshot = NodeRepository.refreshSnapshotSync() ?: return
        val isZh = NodeRepository.isChineseActive()
        val (title, detail) = when {
            snapshot.suspended -> if (isZh) {
                "节点被控制端拒绝" to snapshot.controlUrl
            } else {
                "Refused by control server" to snapshot.controlUrl
            }
            snapshot.online -> {
                val relayHost = snapshot.homeRelay
                    ?.removePrefix("https://")
                    ?.removePrefix("http://")
                    ?.trimEnd('/')
                    ?: ""
                if (isZh) {
                    "节点在线 · ${snapshot.tunnels} 条隧道" to
                        listOfNotNull(
                            snapshot.name,
                            if (NodeKeepAliveVpnService.isVpnActive) "VPN 强保活" else null,
                            relayHost.takeIf { it.isNotEmpty() }?.let { "主中转 $it" },
                            "${snapshot.servicesCount} 个服务"
                        ).joinToString(" · ")
                } else {
                    "Node online · ${snapshot.tunnels} tunnel(s)" to
                        listOfNotNull(
                            snapshot.name,
                            if (NodeKeepAliveVpnService.isVpnActive) "VPN Keep-Alive" else null,
                            relayHost.takeIf { it.isNotEmpty() },
                            "${snapshot.servicesCount} services"
                        ).joinToString(" · ")
                }
            }
            snapshot.account == null -> if (isZh) {
                "等待加入账号" to "${snapshot.name} · 打开应用显示加入代码"
            } else {
                "Waiting to join account" to "${snapshot.name} · Open app to view code"
            }
            else -> if (isZh) {
                "正在连接控制端与中转…" to snapshot.controlUrl
            } else {
                "Connecting to control server…" to snapshot.controlUrl
            }
        }
        val manager = getSystemService(NotificationManager::class.java) ?: return
        manager.notify(NOTIFICATION_ID, buildNotification(title, detail))
    }

    private fun buildNotification(title: String, detail: String): Notification {
        val openIntent = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            },
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
        val refreshIntent = PendingIntent.getService(
            this,
            1,
            Intent(this, NodeForegroundService::class.java).setAction(ACTION_REFRESH_NETWORK),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
        val stopIntent = PendingIntent.getService(
            this,
            2,
            Intent(this, NodeForegroundService::class.java).setAction(ACTION_STOP),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
        val isZh = NodeRepository.isChineseActive()
        return NotificationCompat.Builder(this, PalveniNodeApp.CHANNEL_NODE_STATUS)
            .setSmallIcon(R.drawable.ic_stat_node)
            .setContentTitle(title)
            .setContentText(detail)
            .setStyle(NotificationCompat.BigTextStyle().bigText(detail))
            .setContentIntent(openIntent)
            .setOngoing(true)
            .setSilent(true)
            .setCategory(NotificationCompat.CATEGORY_SERVICE)
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .addAction(0, if (isZh) "刷新网络" else "Refresh", refreshIntent)
            .addAction(0, if (isZh) "停止" else "Stop", stopIntent)
            .build()
    }

    private fun applyPowerLocks() {
        val config = NodePreferences(this).load()
        if (config.keepCpuAwake) {
            if (wakeLock?.isHeld != true) {
                val pm = getSystemService(PowerManager::class.java)
                wakeLock = pm?.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "PalveniNode::KeepAlive")?.apply {
                    setReferenceCounted(false)
                    acquire()
                }
            }
        } else {
            wakeLock?.takeIf { it.isHeld }?.release()
            wakeLock = null
        }

        if (config.keepWifiLowLatency) {
            if (wifiLock?.isHeld != true) {
                val wm = applicationContext.getSystemService(WifiManager::class.java)
                val mode = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    WifiManager.WIFI_MODE_FULL_LOW_LATENCY
                } else {
                    @Suppress("DEPRECATION")
                    WifiManager.WIFI_MODE_FULL_HIGH_PERF
                }
                wifiLock = wm?.createWifiLock(mode, "PalveniNode::WifiLock")?.apply {
                    setReferenceCounted(false)
                    acquire()
                }
            }
        } else {
            wifiLock?.takeIf { it.isHeld }?.release()
            wifiLock = null
        }
    }

    private fun releasePowerLocks() {
        runCatching { wakeLock?.takeIf { it.isHeld }?.release() }
        runCatching { wifiLock?.takeIf { it.isHeld }?.release() }
        wakeLock = null
        wifiLock = null
    }

    private fun registerNetworkMonitor() {
        val cm = getSystemService(ConnectivityManager::class.java) ?: return
        lastDnsSignature = NodeRepository.readActiveDnsServers(this)
        val callback = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                handleNetworkTransition()
            }

            override fun onLost(network: Network) {
                handleNetworkTransition()
            }

            override fun onLinkPropertiesChanged(network: Network, linkProperties: LinkProperties) {
                val nextDns = linkProperties.dnsServers
                    .mapNotNull { it.hostAddress?.substringBefore('%') }
                    .distinct()
                if (nextDns.isNotEmpty() && nextDns != lastDnsSignature) {
                    lastDnsSignature = nextDns
                    serviceScope.launch {
                        NodeRepository.refreshDnsIfChanged(nextDns)
                    }
                } else {
                    NodeRepository.notifyNetworkChanged()
                }
            }
        }
        val request = NetworkRequest.Builder()
            .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            .build()
        runCatching {
            cm.registerNetworkCallback(request, callback)
            networkCallback = callback
        }
    }

    private fun handleNetworkTransition() {
        serviceScope.launch {
            delay(500)
            val dns = NodeRepository.readActiveDnsServers(this@NodeForegroundService)
            if (dns.isNotEmpty() && dns != lastDnsSignature) {
                lastDnsSignature = dns
                NodeRepository.refreshDnsIfChanged(dns)
            } else {
                NodeRepository.notifyNetworkChanged()
            }
            updateNotificationNow()
        }
    }

    private fun unregisterNetworkMonitor() {
        val cb = networkCallback ?: return
        val cm = getSystemService(ConnectivityManager::class.java)
        runCatching { cm?.unregisterNetworkCallback(cb) }
        networkCallback = null
    }

    private fun registerDozeMonitor() {
        if (dozeReceiverRegistered) return
        val filter = IntentFilter(PowerManager.ACTION_DEVICE_IDLE_MODE_CHANGED)
        ContextCompat.registerReceiver(this, dozeReceiver, filter, ContextCompat.RECEIVER_NOT_EXPORTED)
        dozeReceiverRegistered = true
    }

    private fun unregisterDozeMonitor() {
        if (!dozeReceiverRegistered) return
        runCatching { unregisterReceiver(dozeReceiver) }
        dozeReceiverRegistered = false
    }

    companion object {
        const val NOTIFICATION_ID = 7272
        const val ACTION_START = "com.palveni.node.action.START"
        const val ACTION_STOP = "com.palveni.node.action.STOP"
        const val ACTION_REFRESH_NETWORK = "com.palveni.node.action.REFRESH_NETWORK"
        const val ACTION_RELOAD_LOCKS = "com.palveni.node.action.RELOAD_LOCKS"
        const val ACTION_REFRESH_NOTIFICATION = "com.palveni.node.action.REFRESH_NOTIFICATION"

        @Volatile
        var isAlive: Boolean = false
            private set

        fun start(context: Context) {
            val intent = Intent(context.applicationContext, NodeForegroundService::class.java)
                .setAction(ACTION_START)
            ContextCompat.startForegroundService(context.applicationContext, intent)
        }

        fun stop(context: Context) {
            NodeKeepAliveVpnService.stop(context)
            val intent = Intent(context.applicationContext, NodeForegroundService::class.java)
                .setAction(ACTION_STOP)
            context.applicationContext.startService(intent)
        }

        fun reloadLocks(context: Context) {
            if (!isAlive) return
            val intent = Intent(context.applicationContext, NodeForegroundService::class.java)
                .setAction(ACTION_RELOAD_LOCKS)
            context.applicationContext.startService(intent)
        }

        fun refreshNotification(context: Context) {
            if (!isAlive) return
            val intent = Intent(context.applicationContext, NodeForegroundService::class.java)
                .setAction(ACTION_REFRESH_NOTIFICATION)
            runCatching { context.applicationContext.startService(intent) }
        }
    }
}
