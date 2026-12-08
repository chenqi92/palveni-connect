package com.palveni.node.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Bedtime
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.PlayArrow
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.Shield
import androidx.compose.material.icons.outlined.Stop
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.palveni.node.data.NodeUiState
import com.palveni.node.ui.components.KeyValueRow
import com.palveni.node.ui.components.PalveniCard
import com.palveni.node.ui.components.SectionHeader
import com.palveni.node.ui.components.StatusPill
import com.palveni.node.ui.components.formatAgo
import com.palveni.node.ui.i18n.AppStrings
import com.palveni.node.ui.theme.LocalPalveniPalette

@Composable
fun OverviewScreen(
    uiState: NodeUiState,
    strings: AppStrings,
    onStartNode: () -> Unit,
    onStopNode: () -> Unit,
    onRefreshNetwork: () -> Unit,
    onEnterStandby: () -> Unit,
    onNavigateTab: (Int) -> Unit,
    onToast: (String) -> Unit
) {
    val palette = LocalPalveniPalette.current
    val clipboard = LocalClipboardManager.current
    val status = uiState.status
    val isServiceRunning = status?.serviceRunning == true

    val (stateLabel, stateColor) = when {
        status == null || !status.serviceRunning -> strings.stateStopped to palette.faint
        status.suspended -> strings.stateSuspended to palette.bad
        status.online -> strings.stateOnline to palette.good
        status.account == null -> strings.stateWaiting to palette.warn
        else -> strings.stateConnecting to palette.info
    }

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 14.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        if (uiState.initError != null || status?.lastError != null) {
            item {
                val err = status?.lastError ?: uiState.initError.orEmpty()
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(14.dp))
                        .background(palette.bad.copy(alpha = 0.14f))
                        .border(1.dp, palette.bad.copy(alpha = 0.4f), RoundedCornerShape(14.dp))
                        .padding(14.dp)
                ) {
                    Text(text = err, color = palette.bad, fontSize = 13.sp)
                }
            }
        }

        // Hero node control card
        item {
            PalveniCard {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = status?.name ?: uiState.config.nodeName,
                            color = palette.text,
                            fontSize = 20.sp,
                            fontWeight = FontWeight.Bold,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis
                        )
                        Spacer(modifier = Modifier.height(3.dp))
                        Text(
                            text = status?.controlUrl ?: uiState.config.effectiveControlUrl(uiState.defaultUrl),
                            color = palette.muted,
                            fontSize = 12.5.sp,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis
                        )
                    }
                    Spacer(modifier = Modifier.width(10.dp))
                    StatusPill(label = stateLabel, color = stateColor)
                }

                if (status?.lastSyncAt != null && status.online) {
                    Spacer(modifier = Modifier.height(6.dp))
                    Text(
                        text = strings.syncedAgo(formatAgo(status.now, status.lastSyncAt, strings)),
                        color = palette.faint,
                        fontSize = 12.sp
                    )
                }

                Spacer(modifier = Modifier.height(16.dp))

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    Button(
                        onClick = if (isServiceRunning) onStopNode else onStartNode,
                        modifier = Modifier
                            .weight(1f)
                            .height(46.dp),
                        shape = RoundedCornerShape(12.dp),
                        colors = ButtonDefaults.buttonColors(
                            containerColor = if (isServiceRunning) palette.panelRaised else palette.accent,
                            contentColor = if (isServiceRunning) palette.bad else Color(0xFF1A1410)
                        )
                    ) {
                        Icon(
                            imageVector = if (isServiceRunning) Icons.Outlined.Stop else Icons.Outlined.PlayArrow,
                            contentDescription = null,
                            modifier = Modifier.size(18.dp)
                        )
                        Spacer(modifier = Modifier.width(6.dp))
                        Text(
                            text = if (isServiceRunning) strings.stopNode else strings.startNode,
                            fontWeight = FontWeight.SemiBold,
                            fontSize = 14.sp
                        )
                    }

                    if (isServiceRunning) {
                        OutlinedButton(
                            onClick = onRefreshNetwork,
                            modifier = Modifier.height(46.dp),
                            shape = RoundedCornerShape(12.dp)
                        ) {
                            Icon(
                                imageVector = Icons.Outlined.Refresh,
                                contentDescription = strings.refreshNetwork,
                                modifier = Modifier.size(18.dp)
                            )
                        }
                        OutlinedButton(
                            onClick = onEnterStandby,
                            modifier = Modifier.height(46.dp),
                            shape = RoundedCornerShape(12.dp)
                        ) {
                            Icon(
                                imageVector = Icons.Outlined.Bedtime,
                                contentDescription = strings.standbyScreenBtn,
                                modifier = Modifier.size(18.dp)
                            )
                        }
                    }
                }
            }
        }

        // Keep-alive readiness strip
        val health = uiState.keepAliveHealth
        if (health != null) {
            item {
                val ok = health.coreReady
                val tint = if (ok) palette.good else palette.warn
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(14.dp))
                        .background(tint.copy(alpha = 0.11f))
                        .border(1.dp, tint.copy(alpha = 0.32f), RoundedCornerShape(14.dp))
                        .clickable { onNavigateTab(4) }
                        .padding(horizontal = 14.dp, vertical = 12.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Icon(
                        imageVector = if (ok) Icons.Outlined.CheckCircle else Icons.Outlined.WarningAmber,
                        contentDescription = null,
                        tint = tint,
                        modifier = Modifier.size(18.dp)
                    )
                    Spacer(modifier = Modifier.width(10.dp))
                    Text(
                        text = if (ok) {
                            "${strings.keepAliveReady} (${health.readyCount}/4)"
                        } else {
                            strings.keepAliveIncomplete
                        },
                        color = palette.text,
                        fontSize = 13.sp,
                        fontWeight = FontWeight.Medium,
                        modifier = Modifier.weight(1f)
                    )
                    if (!ok) {
                        Text(
                            text = strings.configureNow,
                            color = tint,
                            fontSize = 12.5.sp,
                            fontWeight = FontWeight.Bold
                        )
                    }
                }
            }
        }

        // 2x2 Metrics
        item {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                MetricTile(
                    label = strings.metricAccount,
                    value = status?.account?.ownerName ?: strings.notJoined,
                    accentColor = if (status?.account != null) palette.good else palette.warn,
                    modifier = Modifier.weight(1f),
                    onClick = { onNavigateTab(2) }
                )
                MetricTile(
                    label = strings.metricTunnels,
                    value = (status?.tunnels ?: 0u).toString(),
                    accentColor = palette.peri,
                    modifier = Modifier.weight(1f),
                    onClick = null
                )
            }
        }

        item {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                MetricTile(
                    label = strings.metricServices,
                    value = (status?.servicesCount ?: 0u).toString(),
                    accentColor = palette.amber,
                    modifier = Modifier.weight(1f),
                    onClick = { onNavigateTab(1) }
                )
                val lockText = when {
                    status?.lock?.locked == true -> strings.lockKeysCount(status.lock.keys.size)
                    else -> strings.lockOff
                }
                MetricTile(
                    label = strings.metricLock,
                    value = lockText,
                    accentColor = if (status?.lock?.locked == true) palette.good else palette.muted,
                    modifier = Modifier.weight(1f),
                    onClick = { onNavigateTab(4) }
                )
            }
        }

        // Relays
        item {
            PalveniCard {
                SectionHeader(strings.relaysTitle)
                val relays = status?.relays.orEmpty()
                if (relays.isEmpty()) {
                    Text(
                        text = strings.noRelaysYet,
                        color = palette.faint,
                        fontSize = 13.sp
                    )
                } else {
                    relays.forEachIndexed { index, relay ->
                        if (index > 0) {
                            HorizontalDivider(
                                color = palette.border,
                                modifier = Modifier.padding(vertical = 8.dp)
                            )
                        }
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween
                        ) {
                            Row(
                                modifier = Modifier.weight(1f),
                                verticalAlignment = Alignment.CenterVertically
                            ) {
                                Text(
                                    text = relay.url.removePrefix("https://").removePrefix("http://").trimEnd('/'),
                                    color = palette.text,
                                    fontSize = 13.sp,
                                    fontFamily = FontFamily.Monospace,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.weight(1f, fill = false)
                                )
                                if (relay.isHome) {
                                    Spacer(modifier = Modifier.width(8.dp))
                                    Text(
                                        text = strings.homeBadge,
                                        color = palette.amber,
                                        fontSize = 11.sp,
                                        fontWeight = FontWeight.SemiBold,
                                        modifier = Modifier
                                            .clip(RoundedCornerShape(6.dp))
                                            .background(palette.amber.copy(alpha = 0.14f))
                                            .padding(horizontal = 6.dp, vertical = 2.dp)
                                    )
                                }
                            }
                            Spacer(modifier = Modifier.width(10.dp))
                            val rtt = relay.rttMs
                            val rttColor = when {
                                rtt == null -> palette.faint
                                rtt < 80u -> palette.good
                                rtt < 180u -> palette.warn
                                else -> palette.bad
                            }
                            Text(
                                text = rtt?.let { "$it ms" } ?: "—",
                                color = rttColor,
                                fontSize = 13.sp,
                                fontFamily = FontFamily.Monospace,
                                fontWeight = FontWeight.SemiBold
                            )
                        }
                    }
                }
            }
        }

        // Network & identity
        item {
            PalveniCard {
                SectionHeader(strings.networkTitle)
                val net = status?.network
                val measured = net?.measuredAt != null
                KeyValueRow(
                    label = strings.udp4,
                    value = if (!measured) strings.notMeasured else if (net?.udpV4 == true) strings.available else strings.unavailable,
                    valueColor = if (!measured) palette.faint else if (net?.udpV4 == true) palette.good else palette.bad
                )
                KeyValueRow(
                    label = strings.udp6,
                    value = if (!measured) strings.notMeasured else if (net?.udpV6 == true) strings.available else strings.unavailable,
                    valueColor = if (!measured) palette.faint else if (net?.udpV6 == true) palette.good else palette.muted
                )
                KeyValueRow(
                    label = strings.directPath,
                    value = when (net?.mappingVaries) {
                        null -> strings.notMeasured
                        false -> strings.directEasy
                        true -> strings.directHard
                    },
                    valueColor = when (net?.mappingVaries) {
                        null -> palette.faint
                        false -> palette.good
                        true -> palette.warn
                    }
                )
                HorizontalDivider(color = palette.border, modifier = Modifier.padding(vertical = 8.dp))
                if (status != null) {
                    KeyValueRow(
                        label = strings.versionLabel,
                        value = "v${status.version}",
                        mono = true
                    )
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(8.dp))
                            .clickable {
                                clipboard.setText(AnnotatedString(status.nodeKey))
                                onToast(strings.copied)
                            }
                            .padding(vertical = 6.dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text(text = strings.nodeKey, color = palette.muted, fontSize = 13.sp)
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text(
                                text = "${status.nodeKey.take(10)}…${status.nodeKey.takeLast(8)}",
                                color = palette.text,
                                fontSize = 12.5.sp,
                                fontFamily = FontFamily.Monospace
                            )
                            Spacer(modifier = Modifier.width(6.dp))
                            Icon(
                                imageVector = Icons.Outlined.ContentCopy,
                                contentDescription = strings.copied,
                                tint = palette.muted,
                                modifier = Modifier.size(15.dp)
                            )
                        }
                    }
                }
            }
        }

        // Security badge
        item {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 4.dp, vertical = 2.dp),
                verticalAlignment = Alignment.Top
            ) {
                Icon(
                    imageVector = Icons.Outlined.Shield,
                    contentDescription = null,
                    tint = palette.faint,
                    modifier = Modifier
                        .padding(top = 2.dp)
                        .size(15.dp)
                )
                Spacer(modifier = Modifier.width(8.dp))
                Text(
                    text = strings.securityNote,
                    color = palette.faint,
                    fontSize = 12.sp,
                    lineHeight = 17.sp
                )
            }
        }
    }
}

@Composable
private fun MetricTile(
    label: String,
    value: String,
    accentColor: Color,
    modifier: Modifier = Modifier,
    onClick: (() -> Unit)?
) {
    val palette = LocalPalveniPalette.current
    PalveniCard(modifier = modifier, onClick = onClick) {
        Text(
            text = label,
            color = palette.faint,
            fontSize = 11.5.sp,
            fontWeight = FontWeight.SemiBold
        )
        Spacer(modifier = Modifier.height(6.dp))
        Text(
            text = value,
            color = accentColor,
            fontSize = 18.sp,
            fontWeight = FontWeight.Bold,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
    }
}
