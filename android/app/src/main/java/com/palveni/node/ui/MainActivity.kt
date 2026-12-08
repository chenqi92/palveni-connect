package com.palveni.node.ui

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.net.VpnService
import android.os.BatteryManager
import android.os.Build
import android.os.Bundle
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Dashboard
import androidx.compose.material.icons.outlined.Dns
import androidx.compose.material.icons.outlined.Person
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material.icons.outlined.Terminal
import androidx.compose.material3.Icon
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.palveni.node.data.LanguageMode
import com.palveni.node.data.NodeRepository
import com.palveni.node.data.NodeUiState
import com.palveni.node.service.NodeKeepAliveVpnService
import com.palveni.node.ui.components.BrandMark
import com.palveni.node.ui.components.StatusPill
import com.palveni.node.ui.i18n.EnStrings
import com.palveni.node.ui.i18n.ZhStrings
import com.palveni.node.ui.screens.AccountScreen
import com.palveni.node.ui.screens.LogsScreen
import com.palveni.node.ui.screens.OverviewScreen
import com.palveni.node.ui.screens.ServicesScreen
import com.palveni.node.ui.screens.SettingsScreen
import com.palveni.node.ui.theme.LocalPalveniPalette
import com.palveni.node.ui.theme.PalveniAmbientBackground
import com.palveni.node.ui.theme.PalveniTheme
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import java.util.Locale

class MainActivity : ComponentActivity() {
    private var onVpnPermissionResult: ((Boolean) -> Unit)? = null

    private val notificationPermissionLauncher =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) {
            NodeRepository.refreshKeepAliveHealth()
        }

    private val vpnPermissionLauncher =
        registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
            val granted = result.resultCode == Activity.RESULT_OK
            val callback = onVpnPermissionResult
            onVpnPermissionResult = null
            callback?.invoke(granted)
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        NodeRepository.init(this)

        setContent {
            val uiState by NodeRepository.state.collectAsStateWithLifecycle()
            var selectedTab by remember { mutableIntStateOf(0) }
            var standbyMode by remember { mutableStateOf(false) }
            val snackbarHost = remember { SnackbarHostState() }
            val scope = rememberCoroutineScope()

            val isZh = when (uiState.config.languageMode) {
                LanguageMode.ZH -> true
                LanguageMode.EN -> false
                LanguageMode.SYSTEM -> Locale.getDefault().language.lowercase().startsWith("zh")
            }
            val strings = if (isZh) ZhStrings else EnStrings

            // Foreground live polling (1.5s while visible)
            LaunchedEffect(Unit) {
                while (isActive) {
                    NodeRepository.pollOnce()
                    delay(1_500)
                }
            }

            // Optional keep-screen-on while charging or in dimmed standby mode
            val keepScreen = standbyMode ||
                (uiState.config.keepScreenOnWhenCharging && isDeviceCharging())
            DisposableEffect(keepScreen, standbyMode) {
                if (keepScreen) {
                    window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                } else {
                    window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                }
                val lp = window.attributes
                lp.screenBrightness = if (standbyMode) 0.02f else WindowManager.LayoutParams.BRIGHTNESS_OVERRIDE_NONE
                window.attributes = lp
                onDispose {
                    window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                }
            }

            fun showToast(msg: String) {
                scope.launch {
                    snackbarHost.currentSnackbarData?.dismiss()
                    snackbarHost.showSnackbar(msg)
                }
            }

            PalveniTheme(themeMode = uiState.config.themeMode) {
                if (standbyMode) {
                    StandbyOverlay(
                        uiState = uiState,
                        strings = strings,
                        onExit = { standbyMode = false }
                    )
                } else {
                    PalveniAmbientBackground {
                        val palette = LocalPalveniPalette.current
                        Scaffold(
                            containerColor = Color.Transparent,
                            snackbarHost = { SnackbarHost(snackbarHost) },
                            topBar = {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .statusBarsPadding()
                                        .padding(horizontal = 16.dp, vertical = 12.dp),
                                    verticalAlignment = Alignment.CenterVertically
                                ) {
                                    BrandMark(size = 30.dp)
                                    Spacer(modifier = Modifier.width(10.dp))
                                    Column {
                                        Text(
                                            text = strings.appTitle,
                                            style = TextStyle(
                                                brush = palette.brandBrush,
                                                fontSize = 16.sp,
                                                fontWeight = FontWeight.ExtraBold,
                                                letterSpacing = 0.3.sp
                                            )
                                        )
                                        Text(
                                            text = strings.homeNode,
                                            color = palette.faint,
                                            fontSize = 11.sp
                                        )
                                    }
                                }
                            },
                            bottomBar = {
                                val tabs = listOf(
                                    Triple(0, strings.tabOverview, Icons.Outlined.Dashboard),
                                    Triple(1, strings.tabServices, Icons.Outlined.Dns),
                                    Triple(2, strings.tabAccount, Icons.Outlined.Person),
                                    Triple(3, strings.tabLogs, Icons.Outlined.Terminal),
                                    Triple(4, strings.tabSettings, Icons.Outlined.Settings)
                                )
                                NavigationBar(
                                    containerColor = palette.panel.copy(alpha = 0.96f),
                                    tonalElevation = 0.dp
                                ) {
                                    tabs.forEach { (idx, label, icon) ->
                                        NavigationBarItem(
                                            selected = selectedTab == idx,
                                            onClick = { selectedTab = idx },
                                            icon = { Icon(icon, contentDescription = label) },
                                            label = { Text(label, fontSize = 11.sp, maxLines = 1) },
                                            colors = NavigationBarItemDefaults.colors(
                                                selectedIconColor = palette.accent,
                                                selectedTextColor = palette.text,
                                                indicatorColor = palette.accent.copy(alpha = 0.16f),
                                                unselectedIconColor = palette.muted,
                                                unselectedTextColor = palette.muted
                                            )
                                        )
                                    }
                                }
                            }
                        ) { innerPadding ->
                            Box(
                                modifier = Modifier
                                    .fillMaxSize()
                                    .padding(innerPadding)
                            ) {
                                when (selectedTab) {
                                    0 -> OverviewScreen(
                                        uiState = uiState,
                                        strings = strings,
                                        onStartNode = {
                                            requestNotificationPermissionIfNeeded()
                                            NodeRepository.requestStart()
                                        },
                                        onStopNode = { NodeRepository.requestStop() },
                                        onRefreshNetwork = {
                                            NodeRepository.notifyNetworkChanged()
                                            showToast(strings.refreshNetwork)
                                        },
                                        onEnterStandby = { standbyMode = true },
                                        onNavigateTab = { selectedTab = it },
                                        onToast = ::showToast
                                    )
                                    1 -> ServicesScreen(
                                        uiState = uiState,
                                        strings = strings,
                                        onToast = ::showToast
                                    )
                                    2 -> AccountScreen(
                                        uiState = uiState,
                                        strings = strings,
                                        isZh = isZh,
                                        onToast = ::showToast
                                    )
                                    3 -> LogsScreen(
                                        uiState = uiState,
                                        strings = strings,
                                        onToast = ::showToast
                                    )
                                    4 -> SettingsScreen(
                                        uiState = uiState,
                                        strings = strings,
                                        isZh = isZh,
                                        onRequestNotificationPermission = ::requestNotificationPermissionIfNeeded,
                                        onToggleVpnKeepAlive = { enabled ->
                                            if (!enabled) {
                                                scope.launch {
                                                    NodeRepository.updateAppConfig(
                                                        uiState.config.copy(vpnKeepAliveEnabled = false),
                                                        applyToNode = false
                                                    )
                                                }
                                            } else {
                                                requestVpnPermission { granted ->
                                                    if (granted) {
                                                        scope.launch {
                                                            NodeRepository.updateAppConfig(
                                                                uiState.config.copy(vpnKeepAliveEnabled = true),
                                                                applyToNode = false
                                                            )
                                                            if (NodeRepository.isRunning()) {
                                                                NodeKeepAliveVpnService.start(this@MainActivity)
                                                            }
                                                        }
                                                    } else {
                                                        showToast(strings.vpnPermissionDenied)
                                                    }
                                                }
                                            }
                                        },
                                        onToast = ::showToast
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        NodeRepository.refreshKeepAliveHealth()
    }

    private fun requestNotificationPermissionIfNeeded() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            val granted = ContextCompat.checkSelfPermission(
                this,
                Manifest.permission.POST_NOTIFICATIONS
            ) == PackageManager.PERMISSION_GRANTED
            if (!granted) {
                notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
            }
        }
    }

    private fun requestVpnPermission(onResult: (Boolean) -> Unit) {
        val intent = VpnService.prepare(this)
        if (intent == null) {
            onResult(true)
        } else {
            onVpnPermissionResult = onResult
            vpnPermissionLauncher.launch(intent)
        }
    }

    private fun isDeviceCharging(): Boolean {
        val batteryStatus = registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
        val status = batteryStatus?.getIntExtra(BatteryManager.EXTRA_STATUS, -1) ?: -1
        return status == BatteryManager.BATTERY_STATUS_CHARGING ||
            status == BatteryManager.BATTERY_STATUS_FULL
    }
}

@Composable
private fun StandbyOverlay(
    uiState: NodeUiState,
    strings: com.palveni.node.ui.i18n.AppStrings,
    onExit: () -> Unit
) {
    val palette = LocalPalveniPalette.current
    val status = uiState.status
    val (label, color) = when {
        status?.online == true -> strings.stateOnline to palette.good
        status?.account == null -> strings.stateWaiting to palette.warn
        else -> strings.stateConnecting to palette.info
    }
    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(Color.Black)
            .pointerInput(Unit) {
                detectTapGestures(onDoubleTap = { onExit() })
            },
        contentAlignment = Alignment.Center
    ) {
        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(12.dp),
            modifier = Modifier.padding(32.dp)
        ) {
            BrandMark(size = 44.dp)
            Text(
                text = status?.name ?: uiState.config.nodeName,
                color = Color(0xFF9C99A6),
                fontSize = 18.sp,
                fontWeight = FontWeight.SemiBold
            )
            StatusPill(label = label, color = color)
            if (status != null) {
                Text(
                    text = "${status.tunnels} ${strings.metricTunnels} · ${status.servicesCount} ${strings.metricServices}",
                    color = Color(0xFF6A6876),
                    fontSize = 13.sp,
                    fontFamily = FontFamily.Monospace
                )
            }
            Spacer(modifier = Modifier.height(24.dp))
            Text(
                text = strings.standbyExitHint,
                color = Color(0xFF4A4854),
                fontSize = 12.sp
            )
        }
    }
}
