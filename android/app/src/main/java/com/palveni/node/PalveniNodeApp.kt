package com.palveni.node

import android.app.Application
import android.app.NotificationChannel
import android.app.NotificationManager
import com.palveni.node.data.NodePreferences
import com.palveni.node.data.NodeRepository
import com.palveni.node.service.KeepAliveWatchdogWorker

class PalveniNodeApp : Application() {
    override fun onCreate() {
        super.onCreate()
        createNotificationChannels()
        NodeRepository.init(this)
        val prefs = NodePreferences(this)
        if (prefs.watchdogEnabled && prefs.shouldBeRunning) {
            KeepAliveWatchdogWorker.schedule(this)
        }
    }

    private fun createNotificationChannels() {
        val manager = getSystemService(NotificationManager::class.java) ?: return
        val statusChannel = NotificationChannel(
            CHANNEL_NODE_STATUS,
            "Node Status",
            NotificationManager.IMPORTANCE_LOW
        ).apply {
            description = "Persistent status notification while Palveni Node runs in the background"
            setShowBadge(false)
        }
        manager.createNotificationChannel(statusChannel)
    }

    companion object {
        const val CHANNEL_NODE_STATUS = "palveni_node_status"
    }
}
