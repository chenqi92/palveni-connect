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
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.Key
import androidx.compose.material.icons.outlined.QrCode2
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.palveni.node.data.NodeRepository
import com.palveni.node.data.NodeUiState
import com.palveni.node.ui.components.KeyValueRow
import com.palveni.node.ui.components.PalveniCard
import com.palveni.node.ui.components.SectionHeader
import com.palveni.node.ui.components.formatRemaining
import com.palveni.node.ui.i18n.AppStrings
import com.palveni.node.ui.theme.LocalPalveniPalette
import kotlinx.coroutines.launch

@Composable
fun AccountScreen(
    uiState: NodeUiState,
    strings: AppStrings,
    isZh: Boolean,
    onToast: (String) -> Unit
) {
    val palette = LocalPalveniPalette.current
    val clipboard = LocalClipboardManager.current
    val scope = rememberCoroutineScope()
    val status = uiState.status
    val account = status?.account
    val enrolling = status?.enrolling

    var enrollKeyInput by remember { mutableStateOf("") }
    var joiningByKey by remember { mutableStateOf(false) }
    var requestingCode by remember { mutableStateOf(false) }
    var confirmReset by remember { mutableStateOf(false) }

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 14.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        if (account != null) {
            item {
                PalveniCard {
                    SectionHeader(strings.accountJoinedTitle)
                    KeyValueRow(label = strings.accountOwner, value = account.ownerName, valueColor = palette.good)
                    KeyValueRow(label = strings.controlServer, value = account.controlUrl, mono = true)
                    KeyValueRow(label = strings.accountDeviceId, value = account.deviceId, mono = true)
                    val method = when (account.enrolledWith) {
                        "code" -> strings.methodCode
                        "key" -> strings.methodKey
                        else -> "—"
                    }
                    KeyValueRow(label = strings.accountMethod, value = method)
                    Spacer(modifier = Modifier.height(14.dp))
                    OutlinedButton(
                        onClick = { confirmReset = true },
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(12.dp)
                    ) {
                        Text(strings.resetAccount, color = palette.bad, fontWeight = FontWeight.SemiBold)
                    }
                }
            }
        } else {
            item {
                PalveniCard {
                    SectionHeader(strings.accountNotJoinedTitle)
                    Text(
                        text = strings.accountNotJoinedHint,
                        color = palette.muted,
                        fontSize = 13.sp,
                        lineHeight = 19.sp
                    )
                    val enrollError = status?.enrollError
                    if (enrollError != null) {
                        Spacer(modifier = Modifier.height(10.dp))
                        Text(
                            text = enrollError,
                            color = palette.bad,
                            fontSize = 12.5.sp
                        )
                    }
                    Spacer(modifier = Modifier.height(14.dp))

                    if (enrolling != null) {
                        val shortCode = enrolling.shortCode
                        if (shortCode != null) {
                            Text(strings.shortCodeLabel, color = palette.muted, fontSize = 12.sp)
                            Spacer(modifier = Modifier.height(4.dp))
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clip(RoundedCornerShape(12.dp))
                                    .background(palette.panelRaised)
                                    .border(1.dp, palette.borderStrong, RoundedCornerShape(12.dp))
                                    .clickable {
                                        clipboard.setText(AnnotatedString(shortCode))
                                        onToast(strings.copied)
                                    }
                                    .padding(horizontal = 14.dp, vertical = 12.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.SpaceBetween
                            ) {
                                Text(
                                    text = shortCode,
                                    style = TextStyle(
                                        brush = palette.brandBrush,
                                        fontFamily = FontFamily.Monospace,
                                        fontSize = 28.sp,
                                        fontWeight = FontWeight.Bold,
                                        letterSpacing = 2.sp
                                    )
                                )
                                Icon(Icons.Outlined.ContentCopy, contentDescription = strings.copied, tint = palette.muted)
                            }
                            Spacer(modifier = Modifier.height(12.dp))
                        }

                        Text(strings.fullCodeLabel, color = palette.muted, fontSize = 12.sp)
                        Spacer(modifier = Modifier.height(4.dp))
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(12.dp))
                                .background(palette.panelRaised)
                                .border(1.dp, palette.border, RoundedCornerShape(12.dp))
                                .clickable {
                                    clipboard.setText(AnnotatedString(enrolling.fullCode))
                                    onToast(strings.copied)
                                }
                                .padding(horizontal = 14.dp, vertical = 12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween
                        ) {
                            Text(
                                text = enrolling.fullCode,
                                color = palette.text,
                                fontFamily = FontFamily.Monospace,
                                fontSize = 16.sp,
                                fontWeight = FontWeight.Bold,
                                letterSpacing = 1.sp
                            )
                            Icon(Icons.Outlined.ContentCopy, contentDescription = strings.copied, tint = palette.muted)
                        }

                        Spacer(modifier = Modifier.height(10.dp))
                        Text(
                            text = strings.codeValidFor(formatRemaining(status.now, enrolling.expiresAt, isZh)),
                            color = palette.faint,
                            fontSize = 12.sp
                        )
                        Spacer(modifier = Modifier.height(12.dp))
                        OutlinedButton(
                            onClick = {
                                scope.launch {
                                    requestingCode = false
                                    NodeRepository.cancelEnrollCode()
                                }
                            },
                            modifier = Modifier.fillMaxWidth(),
                            shape = RoundedCornerShape(12.dp)
                        ) {
                            Text(strings.stopEnrollCode)
                        }
                    } else {
                        Button(
                            onClick = {
                                requestingCode = true
                                scope.launch {
                                    NodeRepository.startEnrollCode()
                                        .onFailure {
                                            requestingCode = false
                                            onToast(NodeRepository.readableError(it))
                                        }
                                }
                            },
                            enabled = !requestingCode,
                            modifier = Modifier
                                .fillMaxWidth()
                                .height(46.dp),
                            shape = RoundedCornerShape(12.dp),
                            colors = ButtonDefaults.buttonColors(
                                containerColor = palette.accent,
                                contentColor = Color(0xFF1A1410)
                            )
                        ) {
                            if (requestingCode) {
                                CircularProgressIndicator(
                                    modifier = Modifier.size(16.dp),
                                    strokeWidth = 2.dp,
                                    color = Color(0xFF1A1410)
                                )
                                Spacer(modifier = Modifier.width(8.dp))
                                Text(strings.requestingCode, fontWeight = FontWeight.SemiBold)
                            } else {
                                Icon(Icons.Outlined.QrCode2, contentDescription = null, modifier = Modifier.size(18.dp))
                                Spacer(modifier = Modifier.width(6.dp))
                                Text(strings.showEnrollCode, fontWeight = FontWeight.SemiBold)
                            }
                        }
                    }
                }
            }

            item {
                PalveniCard {
                    SectionHeader(strings.joinWithKeyTitle)
                    OutlinedTextField(
                        value = enrollKeyInput,
                        onValueChange = { enrollKeyInput = it },
                        placeholder = { Text(strings.enrollKeyPlaceholder, fontSize = 13.sp) },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth()
                    )
                    Spacer(modifier = Modifier.height(12.dp))
                    Button(
                        onClick = {
                            joiningByKey = true
                            scope.launch {
                                val res = NodeRepository.joinWithKey(enrollKeyInput)
                                joiningByKey = false
                                res.onSuccess { joined ->
                                    enrollKeyInput = ""
                                    onToast(strings.joinedToast(joined.ownerName))
                                }.onFailure { err ->
                                    onToast(NodeRepository.readableError(err))
                                }
                            }
                        },
                        enabled = !joiningByKey && enrollKeyInput.isNotBlank(),
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(44.dp),
                        shape = RoundedCornerShape(12.dp)
                    ) {
                        if (joiningByKey) {
                            CircularProgressIndicator(modifier = Modifier.size(16.dp), strokeWidth = 2.dp)
                        } else {
                            Icon(Icons.Outlined.Key, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(modifier = Modifier.width(6.dp))
                            Text(strings.joinNow, fontWeight = FontWeight.SemiBold)
                        }
                    }
                }
            }
        }
    }

    if (confirmReset) {
        AlertDialog(
            onDismissRequest = { confirmReset = false },
            title = { Text(strings.resetAccountTitle) },
            text = { Text(strings.resetAccountBody) },
            confirmButton = {
                TextButton(
                    onClick = {
                        scope.launch {
                            NodeRepository.resetAccount()
                                .onSuccess {
                                    confirmReset = false
                                    requestingCode = false
                                }
                                .onFailure { onToast(NodeRepository.readableError(it)) }
                        }
                    }
                ) {
                    Text(strings.confirm, color = palette.bad)
                }
            },
            dismissButton = {
                TextButton(onClick = { confirmReset = false }) {
                    Text(strings.cancel)
                }
            }
        )
    }
}
