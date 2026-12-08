package com.palveni.node.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.palveni.node.data.LanguageMode
import com.palveni.node.data.NodeRepository
import com.palveni.node.data.NodeUiState
import com.palveni.node.data.ServerMode
import com.palveni.node.data.ThemeMode
import com.palveni.node.service.KeepAliveDiagnostics
import com.palveni.node.ui.components.KeyValueRow
import com.palveni.node.ui.components.PalveniCard
import com.palveni.node.ui.components.SectionHeader
import com.palveni.node.ui.components.SegmentedRow
import com.palveni.node.ui.components.formatRemaining
import com.palveni.node.ui.i18n.AppStrings
import com.palveni.node.ui.theme.LocalPalveniPalette
import kotlinx.coroutines.launch

@Composable
fun SettingsScreen(
    uiState: NodeUiState,
    strings: AppStrings,
    isZh: Boolean,
    onRequestNotificationPermission: () -> Unit,
    onToggleVpnKeepAlive: (Boolean) -> Unit,
    onToast: (String) -> Unit
) {
    val palette = LocalPalveniPalette.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val cfg = uiState.config
    val status = uiState.status
    val enrolledUrl = status?.account?.controlUrl

    var serverMode by remember { mutableStateOf(cfg.serverMode) }
    var customUrl by remember { mutableStateOf(cfg.customControlUrl) }
    var customKey by remember { mutableStateOf(cfg.customServerKey) }
    var nodeName by remember { mutableStateOf(cfg.nodeName) }
    var udpPortText by remember { mutableStateOf(cfg.udpPort.toString()) }
    var bindIpsText by remember { mutableStateOf(cfg.bindIpsRaw) }
    var fetchingKey by remember { mutableStateOf(false) }

    var lockKeysText by remember { mutableStateOf("") }

    LaunchedEffect(cfg) {
        serverMode = cfg.serverMode
        customUrl = cfg.customControlUrl
        customKey = cfg.customServerKey
        nodeName = cfg.nodeName
        udpPortText = cfg.udpPort.toString()
        bindIpsText = cfg.bindIpsRaw
    }

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 14.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        // 1. Background Keep-Alive Center
        item {
            PalveniCard {
                SectionHeader(strings.keepAliveSectionTitle)
                val health = uiState.keepAliveHealth
                if (health != null) {
                    KeepAliveCheckRow(
                        label = strings.checkNotifications,
                        ok = health.notificationsAllowed,
                        okText = strings.statusOk,
                        actionText = strings.statusAction,
                        onAction = {
                            onRequestNotificationPermission()
                            KeepAliveDiagnostics.openNotificationSettings(context)
                        }
                    )
                    KeepAliveCheckRow(
                        label = strings.checkBatteryOpt,
                        ok = health.ignoringBatteryOptimizations,
                        okText = strings.statusOk,
                        actionText = strings.statusAction,
                        onAction = { KeepAliveDiagnostics.openIgnoreBatteryOptimizations(context) }
                    )
                    KeepAliveCheckRow(
                        label = strings.checkBgUnrestricted,
                        ok = health.backgroundUnrestricted,
                        okText = strings.statusOk,
                        actionText = strings.statusAction,
                        onAction = { KeepAliveDiagnostics.openAppDetails(context) }
                    )
                    KeepAliveCheckRow(
                        label = strings.checkDataUnrestricted,
                        ok = health.unrestrictedBackgroundData,
                        okText = strings.statusOk,
                        actionText = strings.statusAction,
                        onAction = { KeepAliveDiagnostics.openUnrestrictedDataSettings(context) }
                    )

                    HorizontalDivider(color = palette.border, modifier = Modifier.padding(vertical = 10.dp))

                    Text(
                        text = strings.oemAutoStartTitle(health.manufacturerLabel),
                        color = palette.text,
                        fontSize = 13.5.sp,
                        fontWeight = FontWeight.SemiBold
                    )
                    Spacer(modifier = Modifier.height(4.dp))
                    Text(
                        text = strings.oemTipsBody,
                        color = palette.muted,
                        fontSize = 12.sp,
                        lineHeight = 17.sp
                    )
                    Spacer(modifier = Modifier.height(10.dp))
                    OutlinedButton(
                        onClick = { KeepAliveDiagnostics.openOemAutoStartSettings(context) },
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(10.dp)
                    ) {
                        Text(strings.oemAutoStartBtn, fontWeight = FontWeight.SemiBold)
                    }
                }

                HorizontalDivider(color = palette.border, modifier = Modifier.padding(vertical = 12.dp))

                ToggleSettingRow(
                    label = strings.toggleAutoStart,
                    checked = cfg.autoStartOnBoot,
                    onCheckedChange = { checked ->
                        scope.launch {
                            NodeRepository.updateAppConfig(cfg.copy(autoStartOnBoot = checked), applyToNode = false)
                        }
                    }
                )
                ToggleSettingRow(
                    label = strings.toggleCpuWake,
                    checked = cfg.keepCpuAwake,
                    onCheckedChange = { checked ->
                        scope.launch {
                            NodeRepository.updateAppConfig(cfg.copy(keepCpuAwake = checked), applyToNode = false)
                        }
                    }
                )
                ToggleSettingRow(
                    label = strings.toggleWifiLock,
                    checked = cfg.keepWifiLowLatency,
                    onCheckedChange = { checked ->
                        scope.launch {
                            NodeRepository.updateAppConfig(cfg.copy(keepWifiLowLatency = checked), applyToNode = false)
                        }
                    }
                )
                ToggleSettingRow(
                    label = strings.toggleWatchdog,
                    checked = cfg.watchdogEnabled,
                    onCheckedChange = { checked ->
                        scope.launch {
                            NodeRepository.updateAppConfig(cfg.copy(watchdogEnabled = checked), applyToNode = false)
                        }
                    }
                )
                ToggleSettingRow(
                    label = strings.toggleChargingScreen,
                    checked = cfg.keepScreenOnWhenCharging,
                    onCheckedChange = { checked ->
                        scope.launch {
                            NodeRepository.updateAppConfig(cfg.copy(keepScreenOnWhenCharging = checked), applyToNode = false)
                        }
                    }
                )

                HorizontalDivider(color = palette.border, modifier = Modifier.padding(vertical = 10.dp))

                ToggleSettingRow(
                    label = strings.toggleVpnKeepAlive,
                    checked = cfg.vpnKeepAliveEnabled,
                    onCheckedChange = onToggleVpnKeepAlive
                )
                if (uiState.vpnKeepAliveActive) {
                    Text(
                        text = strings.vpnKeepAliveActiveBadge,
                        color = palette.good,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.SemiBold,
                        modifier = Modifier.padding(bottom = 4.dp)
                    )
                }
                Text(
                    text = strings.vpnKeepAliveHint,
                    color = palette.muted,
                    fontSize = 12.sp,
                    lineHeight = 17.sp
                )
                if (cfg.vpnKeepAliveEnabled) {
                    Spacer(modifier = Modifier.height(10.dp))
                    OutlinedButton(
                        onClick = { KeepAliveDiagnostics.openVpnSettings(context) },
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(10.dp)
                    ) {
                        Text(strings.openVpnSettingsBtn, fontWeight = FontWeight.SemiBold)
                    }
                }
            }
        }

        // 2. Control Server & Node Configuration
        item {
            PalveniCard {
                SectionHeader(strings.serverSectionTitle)
                SegmentedRow(
                    options = listOf(
                        ServerMode.DEFAULT to strings.serverDefault,
                        ServerMode.CUSTOM to strings.serverCustom
                    ),
                    selected = serverMode,
                    onSelect = { serverMode = it }
                )

                Spacer(modifier = Modifier.height(12.dp))

                if (serverMode == ServerMode.DEFAULT) {
                    KeyValueRow(label = strings.controlServer, value = uiState.defaultUrl, mono = true)
                    if (uiState.defaultKey.isNotEmpty()) {
                        KeyValueRow(
                            label = "Key",
                            value = "${uiState.defaultKey.take(12)}…${uiState.defaultKey.takeLast(8)}",
                            mono = true
                        )
                    }
                } else {
                    OutlinedTextField(
                        value = customUrl,
                        onValueChange = { customUrl = it },
                        label = { Text(strings.customUrlLabel) },
                        placeholder = { Text("https://connect.example.com") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth()
                    )
                    Spacer(modifier = Modifier.height(10.dp))
                    OutlinedTextField(
                        value = customKey,
                        onValueChange = { customKey = it },
                        label = { Text(strings.serverKeyLabel) },
                        placeholder = { Text(strings.serverKeyOptionalHint, fontSize = 12.sp) },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth()
                    )
                    Spacer(modifier = Modifier.height(8.dp))
                    OutlinedButton(
                        onClick = {
                            fetchingKey = true
                            scope.launch {
                                val res = NodeRepository.fetchServerKey(customUrl.trim())
                                fetchingKey = false
                                res.onSuccess { key ->
                                    customKey = key
                                    onToast(strings.settingsSaved)
                                }.onFailure { err ->
                                    onToast(NodeRepository.readableError(err))
                                }
                            }
                        },
                        enabled = !fetchingKey && customUrl.isNotBlank(),
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(10.dp)
                    ) {
                        if (fetchingKey) {
                            CircularProgressIndicator(modifier = Modifier.size(16.dp), strokeWidth = 2.dp)
                        } else {
                            Text(strings.fetchServerKey, fontWeight = FontWeight.Medium)
                        }
                    }
                }

                val targetUrl = if (serverMode == ServerMode.DEFAULT) uiState.defaultUrl else customUrl.trim().trimEnd('/')
                val serverDiffersFromEnrolled = enrolledUrl != null &&
                    enrolledUrl.trimEnd('/') != targetUrl.trimEnd('/')
                if (serverDiffersFromEnrolled) {
                    Spacer(modifier = Modifier.height(8.dp))
                    Text(
                        text = strings.serverSwitchNeedReset,
                        color = palette.warn,
                        fontSize = 12.5.sp,
                        lineHeight = 17.sp
                    )
                }

                Spacer(modifier = Modifier.height(12.dp))
                OutlinedTextField(
                    value = nodeName,
                    onValueChange = { nodeName = it },
                    label = { Text(strings.nodeNameLabel) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth()
                )
                Spacer(modifier = Modifier.height(10.dp))
                OutlinedTextField(
                    value = udpPortText,
                    onValueChange = { raw -> udpPortText = raw.filter { it.isDigit() }.take(5) },
                    label = { Text(strings.udpPortLabel) },
                    placeholder = { Text(strings.udpPortHint, fontSize = 12.sp) },
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth()
                )
                Spacer(modifier = Modifier.height(10.dp))
                OutlinedTextField(
                    value = bindIpsText,
                    onValueChange = { bindIpsText = it },
                    label = { Text(strings.bindIpsLabel) },
                    placeholder = { Text(strings.bindIpsHint, fontSize = 12.sp) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth()
                )
                Spacer(modifier = Modifier.height(14.dp))
                Button(
                    onClick = {
                        val parsedPort = udpPortText.toIntOrNull()?.coerceIn(0, 65535) ?: 0
                        val next = cfg.copy(
                            serverMode = serverMode,
                            customControlUrl = customUrl.trim(),
                            customServerKey = customKey.trim(),
                            nodeName = nodeName.trim(),
                            udpPort = parsedPort,
                            bindIpsRaw = bindIpsText.trim()
                        )
                        scope.launch {
                            NodeRepository.updateAppConfig(next, applyToNode = true)
                                .onSuccess { onToast(strings.settingsSaved) }
                                .onFailure { onToast(NodeRepository.readableError(it)) }
                        }
                    },
                    enabled = !serverDiffersFromEnrolled,
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(44.dp),
                    shape = RoundedCornerShape(12.dp),
                    colors = ButtonDefaults.buttonColors(
                        containerColor = palette.accent,
                        contentColor = Color(0xFF1A1410)
                    )
                ) {
                    Text(strings.applyServerSettings, fontWeight = FontWeight.SemiBold)
                }
            }
        }

        // 3. Local Node Lock Management
        item {
            PalveniCard {
                SectionHeader(strings.lockSectionTitle)
                val lock = status?.lock
                val lockLabel = if (lock?.locked == true) {
                    strings.lockKeysCount(lock.keys.size)
                } else {
                    strings.lockOff
                }
                KeyValueRow(
                    label = strings.metricLock,
                    value = lockLabel,
                    valueColor = if (lock?.locked == true) palette.good else palette.muted
                )
                if (lock != null && lock.keys.isNotEmpty()) {
                    Text(
                        text = lock.keys.joinToString(" · "),
                        color = palette.muted,
                        fontSize = 12.sp,
                        fontFamily = FontFamily.Monospace,
                        modifier = Modifier.padding(vertical = 4.dp)
                    )
                }
                val firstLockUntil = lock?.firstLockUntil
                if (firstLockUntil != null && status != null && firstLockUntil > status.now) {
                    Text(
                        text = strings.lockWindowRemaining(formatRemaining(status.now, firstLockUntil, isZh)),
                        color = palette.amber,
                        fontSize = 12.sp,
                        modifier = Modifier.padding(top = 2.dp)
                    )
                }
                Spacer(modifier = Modifier.height(10.dp))
                OutlinedTextField(
                    value = lockKeysText,
                    onValueChange = { lockKeysText = it },
                    label = { Text(strings.lockKeysInputLabel) },
                    placeholder = { Text(strings.lockKeysInputHint, fontSize = 12.sp) },
                    minLines = 2,
                    maxLines = 4,
                    modifier = Modifier.fillMaxWidth()
                )
                Spacer(modifier = Modifier.height(10.dp))
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    Button(
                        onClick = {
                            scope.launch {
                                NodeRepository.setLockKeys(listOf(lockKeysText))
                                    .onSuccess {
                                        lockKeysText = ""
                                        onToast(strings.settingsSaved)
                                    }
                                    .onFailure { onToast(NodeRepository.readableError(it)) }
                            }
                        },
                        enabled = lockKeysText.isNotBlank(),
                        modifier = Modifier.weight(1f),
                        shape = RoundedCornerShape(10.dp)
                    ) {
                        Text(strings.applyLock)
                    }
                    OutlinedButton(
                        onClick = {
                            scope.launch {
                                NodeRepository.resetLock()
                                    .onSuccess { onToast(strings.settingsSaved) }
                                    .onFailure { onToast(NodeRepository.readableError(it)) }
                            }
                        },
                        modifier = Modifier.weight(1f),
                        shape = RoundedCornerShape(10.dp)
                    ) {
                        Text(strings.resetLock, color = palette.bad)
                    }
                }
            }
        }

        // 4. Appearance & Language
        item {
            PalveniCard {
                SectionHeader(strings.appearanceSectionTitle)
                SegmentedRow(
                    options = listOf(
                        ThemeMode.SYSTEM to strings.themeSystem,
                        ThemeMode.DARK to strings.themeDark,
                        ThemeMode.LIGHT to strings.themeLight
                    ),
                    selected = cfg.themeMode,
                    onSelect = { mode ->
                        scope.launch {
                            NodeRepository.updateAppConfig(cfg.copy(themeMode = mode), applyToNode = false)
                        }
                    }
                )
                Spacer(modifier = Modifier.height(10.dp))
                SegmentedRow(
                    options = listOf(
                        LanguageMode.SYSTEM to strings.langSystem,
                        LanguageMode.ZH to "简体中文",
                        LanguageMode.EN to "English"
                    ),
                    selected = cfg.languageMode,
                    onSelect = { lang ->
                        scope.launch {
                            NodeRepository.updateAppConfig(cfg.copy(languageMode = lang), applyToNode = false)
                        }
                    }
                )
            }
        }
    }
}

@Composable
private fun KeepAliveCheckRow(
    label: String,
    ok: Boolean,
    okText: String,
    actionText: String,
    onAction: () -> Unit
) {
    val palette = LocalPalveniPalette.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Box(
            modifier = Modifier
                .size(8.dp)
                .clip(CircleShape)
                .background(if (ok) palette.good else palette.warn)
        )
        Spacer(modifier = Modifier.width(10.dp))
        Text(
            text = label,
            color = palette.text,
            fontSize = 13.5.sp,
            modifier = Modifier.weight(1f)
        )
        if (ok) {
            Text(
                text = okText,
                color = palette.good,
                fontSize = 12.5.sp,
                fontWeight = FontWeight.SemiBold,
                modifier = Modifier.padding(horizontal = 8.dp, vertical = 6.dp)
            )
        } else {
            TextButton(onClick = onAction) {
                Text(actionText, color = palette.accent, fontWeight = FontWeight.Bold, fontSize = 12.5.sp)
            }
        }
    }
}

@Composable
private fun ToggleSettingRow(
    label: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit
) {
    val palette = LocalPalveniPalette.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween
    ) {
        Text(
            text = label,
            color = palette.text,
            fontSize = 13.5.sp,
            modifier = Modifier
                .weight(1f)
                .padding(end = 12.dp)
        )
        Switch(checked = checked, onCheckedChange = onCheckedChange)
    }
}
