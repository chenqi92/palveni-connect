package com.palveni.node.service

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import com.palveni.node.data.NodePreferences
import com.palveni.node.data.NodeRepository
import java.util.concurrent.TimeUnit

class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent?) {
        val action = intent?.action ?: return
        if (action == Intent.ACTION_BOOT_COMPLETED ||
            action == Intent.ACTION_LOCKED_BOOT_COMPLETED ||
            action == Intent.ACTION_MY_PACKAGE_REPLACED ||
            action == "android.intent.action.QUICKBOOT_POWERON"
        ) {
            val prefs = NodePreferences(context)
            if (prefs.autoStartOnBoot && prefs.shouldBeRunning) {
                NodeForegroundService.start(context)
                if (prefs.load().vpnKeepAliveEnabled) {
                    NodeKeepAliveVpnService.start(context)
                }
                if (prefs.watchdogEnabled) {
                    KeepAliveWatchdogWorker.schedule(context)
                }
            }
        }
    }
}

class KeepAliveWatchdogWorker(
    appContext: Context,
    params: WorkerParameters
) : CoroutineWorker(appContext, params) {

    override suspend fun doWork(): Result {
        val prefs = NodePreferences(applicationContext)
        if (!prefs.shouldBeRunning) {
            return Result.success()
        }
        if (!NodeForegroundService.isAlive || !NodeRepository.isRunning()) {
            NodeForegroundService.start(applicationContext)
        } else {
            NodeRepository.notifyNetworkChanged()
        }
        if (prefs.load().vpnKeepAliveEnabled && !NodeKeepAliveVpnService.isVpnActive) {
            NodeKeepAliveVpnService.start(applicationContext)
        }
        return Result.success()
    }

    companion object {
        private const val PERIODIC_WORK_NAME = "palveni_node_keepalive_watchdog"

        fun schedule(context: Context) {
            val request = PeriodicWorkRequestBuilder<KeepAliveWatchdogWorker>(
                15, TimeUnit.MINUTES
            ).build()
            WorkManager.getInstance(context.applicationContext).enqueueUniquePeriodicWork(
                PERIODIC_WORK_NAME,
                ExistingPeriodicWorkPolicy.KEEP,
                request
            )
        }

        fun scheduleImmediateRecovery(context: Context) {
            val request = OneTimeWorkRequestBuilder<KeepAliveWatchdogWorker>()
                .setInitialDelay(2, TimeUnit.SECONDS)
                .build()
            WorkManager.getInstance(context.applicationContext).enqueue(request)
        }

        fun cancel(context: Context) {
            WorkManager.getInstance(context.applicationContext).cancelUniqueWork(PERIODIC_WORK_NAME)
        }
    }
}
