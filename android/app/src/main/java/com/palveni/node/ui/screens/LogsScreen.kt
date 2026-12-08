package com.palveni.node.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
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
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.palveni.node.data.NodeUiState
import com.palveni.node.ui.i18n.AppStrings
import com.palveni.node.ui.theme.LocalPalveniPalette

@Composable
fun LogsScreen(
    uiState: NodeUiState,
    strings: AppStrings,
    onToast: (String) -> Unit
) {
    val palette = LocalPalveniPalette.current
    val clipboard = LocalClipboardManager.current
    var warningsOnly by remember { mutableStateOf(false) }
    var autoScroll by remember { mutableStateOf(true) }
    val listState = rememberLazyListState()

    val filtered = remember(uiState.logs, warningsOnly) {
        if (!warningsOnly) {
            uiState.logs
        } else {
            uiState.logs.filter {
                it.line.contains(" WARN ") || it.line.contains(" ERROR ")
            }
        }
    }

    LaunchedEffect(filtered.size, autoScroll) {
        if (autoScroll && filtered.isNotEmpty()) {
            listState.scrollToItem(filtered.lastIndex)
        }
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .padding(horizontal = 16.dp, vertical = 12.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            FilterChip(
                selected = warningsOnly,
                onClick = { warningsOnly = !warningsOnly },
                label = { Text(strings.warningsOnly, fontSize = 12.5.sp) }
            )
            FilterChip(
                selected = autoScroll,
                onClick = { autoScroll = !autoScroll },
                label = { Text(strings.autoScroll, fontSize = 12.5.sp) }
            )
            Spacer(modifier = Modifier.weight(1f))
            IconButton(
                onClick = {
                    val text = filtered.joinToString("\n") { it.line }
                    if (text.isNotEmpty()) {
                        clipboard.setText(AnnotatedString(text))
                        onToast(strings.copied)
                    }
                }
            ) {
                Icon(
                    imageVector = Icons.Outlined.ContentCopy,
                    contentDescription = strings.copyLogs,
                    tint = palette.muted,
                    modifier = Modifier.size(19.dp)
                )
            }
        }

        Spacer(modifier = Modifier.height(10.dp))

        LazyColumn(
            state = listState,
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f)
                .clip(RoundedCornerShape(16.dp))
                .background(palette.panel)
                .border(1.dp, palette.border, RoundedCornerShape(16.dp)),
            contentPadding = PaddingValues(12.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp)
        ) {
            if (filtered.isEmpty()) {
                item {
                    Text(
                        text = strings.noLogsYet,
                        color = palette.faint,
                        fontSize = 13.sp
                    )
                }
            } else {
                items(filtered, key = { it.seq.toLong() }) { entry ->
                    val color = when {
                        entry.line.contains(" ERROR ") -> palette.bad
                        entry.line.contains(" WARN ") -> palette.warn
                        else -> palette.text
                    }
                    Text(
                        text = entry.line,
                        color = color,
                        fontSize = 11.5.sp,
                        lineHeight = 16.5.sp,
                        fontFamily = FontFamily.Monospace
                    )
                }
            }
        }
    }
}
