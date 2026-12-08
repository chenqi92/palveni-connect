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
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Add
import androidx.compose.material.icons.outlined.DeleteOutline
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.Radar
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.palveni.node.data.NodeRepository
import com.palveni.node.data.NodeUiState
import com.palveni.node.ui.components.PalveniCard
import com.palveni.node.ui.components.SegmentedRow
import com.palveni.node.ui.i18n.AppStrings
import com.palveni.node.ui.theme.LocalPalveniPalette
import kotlinx.coroutines.launch
import uniffi.palveni_node_ffi.NodeProbedService
import uniffi.palveni_node_ffi.NodeServiceItem

private val SERVICE_KINDS = listOf("", "http", "https", "subsonic", "smb", "webdav", "tcp")

@Composable
fun ServicesScreen(
    uiState: NodeUiState,
    strings: AppStrings,
    onToast: (String) -> Unit
) {
    val palette = LocalPalveniPalette.current
    val scope = rememberCoroutineScope()
    var showAddDialog by remember { mutableStateOf(false) }
    var editingService by remember { mutableStateOf<NodeServiceItem?>(null) }
    var deletingService by remember { mutableStateOf<NodeServiceItem?>(null) }
    var showProbeDialog by remember { mutableStateOf(false) }

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 14.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp)
    ) {
        item {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                Button(
                    onClick = { showAddDialog = true },
                    modifier = Modifier
                        .weight(1f)
                        .height(44.dp),
                    shape = RoundedCornerShape(12.dp),
                    colors = ButtonDefaults.buttonColors(
                        containerColor = palette.accent,
                        contentColor = Color(0xFF1A1410)
                    )
                ) {
                    Icon(Icons.Outlined.Add, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(modifier = Modifier.width(6.dp))
                    Text(strings.addService, fontWeight = FontWeight.SemiBold)
                }
                OutlinedButton(
                    onClick = { showProbeDialog = true },
                    modifier = Modifier
                        .weight(1f)
                        .height(44.dp),
                    shape = RoundedCornerShape(12.dp)
                ) {
                    Icon(Icons.Outlined.Radar, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(modifier = Modifier.width(6.dp))
                    Text(strings.probeServices, fontWeight = FontWeight.SemiBold)
                }
            }
        }

        if (uiState.services.isEmpty()) {
            item {
                PalveniCard {
                    Text(
                        text = strings.servicesEmpty,
                        color = palette.muted,
                        fontSize = 13.5.sp,
                        lineHeight = 20.sp
                    )
                }
            }
        } else {
            items(uiState.services, key = { it.id }) { service ->
                PalveniCard {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Text(
                                    text = service.name,
                                    color = palette.text,
                                    fontSize = 15.5.sp,
                                    fontWeight = FontWeight.SemiBold,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis
                                )
                                Spacer(modifier = Modifier.width(8.dp))
                                Text(
                                    text = service.kind,
                                    color = palette.peri,
                                    fontSize = 11.sp,
                                    fontWeight = FontWeight.SemiBold,
                                    modifier = Modifier
                                        .clip(RoundedCornerShape(6.dp))
                                        .background(palette.peri.copy(alpha = 0.14f))
                                        .padding(horizontal = 6.dp, vertical = 2.dp)
                                )
                            }
                            Spacer(modifier = Modifier.height(5.dp))
                            Text(
                                text = service.target,
                                color = palette.muted,
                                fontSize = 13.sp,
                                fontFamily = FontFamily.Monospace
                            )
                            Text(
                                text = "id: ${service.id}",
                                color = palette.faint,
                                fontSize = 11.5.sp,
                                fontFamily = FontFamily.Monospace
                            )
                        }
                        IconButton(onClick = { editingService = service }) {
                            Icon(
                                imageVector = Icons.Outlined.Edit,
                                contentDescription = strings.editService,
                                tint = palette.muted,
                                modifier = Modifier.size(20.dp)
                            )
                        }
                        IconButton(onClick = { deletingService = service }) {
                            Icon(
                                imageVector = Icons.Outlined.DeleteOutline,
                                contentDescription = strings.deleteService,
                                tint = palette.bad,
                                modifier = Modifier.size(20.dp)
                            )
                        }
                    }
                }
            }
        }
    }

    if (showAddDialog) {
        ServiceEditorDialog(
            title = strings.addService,
            initialName = "",
            initialTarget = uiState.lanSubnetPrefix,
            initialKind = "",
            allowId = true,
            strings = strings,
            onDismiss = { showAddDialog = false },
            onSave = { name, target, kind, id ->
                scope.launch {
                    val result = NodeRepository.addService(name, target, kind.ifEmpty { null }, id.ifEmpty { null })
                    result.onSuccess {
                        showAddDialog = false
                        onToast(strings.addedSuccess)
                    }.onFailure { err ->
                        onToast(NodeRepository.readableError(err))
                    }
                }
            }
        )
    }

    val toEdit = editingService
    if (toEdit != null) {
        ServiceEditorDialog(
            title = strings.editService,
            initialName = toEdit.name,
            initialTarget = toEdit.target,
            initialKind = toEdit.kind,
            allowId = false,
            strings = strings,
            onDismiss = { editingService = null },
            onSave = { name, target, kind, _ ->
                scope.launch {
                    val result = NodeRepository.updateService(
                        idOrName = toEdit.id,
                        name = name,
                        target = target,
                        kind = kind.ifEmpty { null }
                    )
                    result.onSuccess {
                        editingService = null
                        onToast(strings.settingsSaved)
                    }.onFailure { err ->
                        onToast(NodeRepository.readableError(err))
                    }
                }
            }
        )
    }

    val toDelete = deletingService
    if (toDelete != null) {
        AlertDialog(
            onDismissRequest = { deletingService = null },
            title = { Text(strings.deleteService) },
            text = { Text(strings.deleteServiceConfirm(toDelete.name)) },
            confirmButton = {
                TextButton(
                    onClick = {
                        scope.launch {
                            NodeRepository.removeService(toDelete.id)
                                .onSuccess { deletingService = null }
                                .onFailure { onToast(NodeRepository.readableError(it)) }
                        }
                    }
                ) {
                    Text(strings.confirm, color = palette.bad)
                }
            },
            dismissButton = {
                TextButton(onClick = { deletingService = null }) {
                    Text(strings.cancel)
                }
            }
        )
    }

    if (showProbeDialog) {
        ProbeServicesDialog(
            defaultSubnet = uiState.lanSubnetPrefix,
            strings = strings,
            onDismiss = { showProbeDialog = false },
            onAdded = {
                onToast(strings.addedSuccess)
            },
            onError = onToast
        )
    }
}

@Composable
private fun ServiceEditorDialog(
    title: String,
    initialName: String,
    initialTarget: String,
    initialKind: String,
    allowId: Boolean,
    strings: AppStrings,
    onDismiss: () -> Unit,
    onSave: (name: String, target: String, kind: String, id: String) -> Unit
) {
    var name by remember { mutableStateOf(initialName) }
    var target by remember { mutableStateOf(initialTarget) }
    var kind by remember { mutableStateOf(initialKind) }
    var customId by remember { mutableStateOf("") }
    var kindExpanded by remember { mutableStateOf(false) }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(title, fontWeight = FontWeight.Bold) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text(strings.serviceName) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth()
                )
                OutlinedTextField(
                    value = target,
                    onValueChange = { target = it },
                    label = { Text(strings.serviceTarget) },
                    placeholder = { Text(strings.serviceTargetHint, fontSize = 12.sp) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth()
                )
                Box {
                    OutlinedButton(
                        onClick = { kindExpanded = true },
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(10.dp)
                    ) {
                        val label = if (kind.isEmpty()) strings.serviceKindAuto else kind
                        Text("${strings.serviceKind}: $label")
                    }
                    DropdownMenu(
                        expanded = kindExpanded,
                        onDismissRequest = { kindExpanded = false }
                    ) {
                        SERVICE_KINDS.forEach { option ->
                            DropdownMenuItem(
                                text = { Text(if (option.isEmpty()) strings.serviceKindAuto else option) },
                                onClick = {
                                    kind = option
                                    kindExpanded = false
                                }
                            )
                        }
                    }
                }
                if (allowId) {
                    OutlinedTextField(
                        value = customId,
                        onValueChange = { customId = it },
                        label = { Text(strings.serviceIdOptional) },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth()
                    )
                }
            }
        },
        confirmButton = {
            TextButton(onClick = { onSave(name.trim(), target.trim(), kind, customId.trim()) }) {
                Text(strings.save)
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text(strings.cancel)
            }
        }
    )
}

@Composable
private fun ProbeServicesDialog(
    defaultSubnet: String,
    strings: AppStrings,
    onDismiss: () -> Unit,
    onAdded: () -> Unit,
    onError: (String) -> Unit
) {
    val palette = LocalPalveniPalette.current
    val scope = rememberCoroutineScope()
    var mode by remember { mutableIntStateOf(1) } // 0 = local, 1 = LAN host
    var lanHost by remember { mutableStateOf(defaultSubnet) }
    var loading by remember { mutableStateOf(false) }
    var probedOnce by remember { mutableStateOf(false) }
    var found by remember { mutableStateOf<List<NodeProbedService>>(emptyList()) }

    fun runProbe() {
        loading = true
        probedOnce = true
        scope.launch {
            val result = if (mode == 0) {
                NodeRepository.probeLocalServices()
            } else {
                NodeRepository.probeHostServices(lanHost.trim())
            }
            loading = false
            result.onSuccess { found = it }
                .onFailure {
                    found = emptyList()
                    onError(NodeRepository.readableError(it))
                }
        }
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(strings.probeServices, fontWeight = FontWeight.Bold) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                SegmentedRow(
                    options = listOf(0 to strings.probeLocalTab, 1 to strings.probeLanTab),
                    selected = mode,
                    onSelect = {
                        mode = it
                        found = emptyList()
                        probedOnce = false
                    }
                )
                if (mode == 1) {
                    OutlinedTextField(
                        value = lanHost,
                        onValueChange = { lanHost = it },
                        label = { Text(strings.lanHostLabel) },
                        placeholder = { Text(strings.lanHostHint, fontSize = 12.sp) },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth()
                    )
                }
                Button(
                    onClick = ::runProbe,
                    enabled = !loading && (mode == 0 || lanHost.isNotBlank()),
                    modifier = Modifier.fillMaxWidth(),
                    shape = RoundedCornerShape(10.dp),
                    colors = ButtonDefaults.buttonColors(
                        containerColor = palette.accent,
                        contentColor = Color(0xFF1A1410)
                    )
                ) {
                    if (loading) {
                        CircularProgressIndicator(
                            modifier = Modifier.size(16.dp),
                            strokeWidth = 2.dp,
                            color = Color(0xFF1A1410)
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        Text(strings.probing)
                    } else {
                        Text(strings.startProbe, fontWeight = FontWeight.SemiBold)
                    }
                }
                if (!loading && probedOnce && found.isEmpty()) {
                    Text(strings.probeNoneFound, color = palette.muted, fontSize = 13.sp)
                }
                found.forEach { svc ->
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(10.dp))
                            .background(palette.panelRaised)
                            .padding(horizontal = 12.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(svc.name, color = palette.text, fontWeight = FontWeight.SemiBold, fontSize = 13.5.sp)
                            Text(
                                "${svc.target} · ${svc.kind}",
                                color = palette.muted,
                                fontSize = 12.sp,
                                fontFamily = FontFamily.Monospace
                            )
                        }
                        TextButton(
                            onClick = {
                                scope.launch {
                                    NodeRepository.addService(svc.name, svc.target, svc.kind, null)
                                        .onSuccess {
                                            found = found.filterNot { it.target == svc.target }
                                            onAdded()
                                        }
                                        .onFailure { onError(NodeRepository.readableError(it)) }
                                }
                            }
                        ) {
                            Text(strings.addOneTap, color = palette.accent, fontWeight = FontWeight.Bold)
                        }
                    }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = onDismiss) {
                Text(strings.cancel)
            }
        }
    )
}
