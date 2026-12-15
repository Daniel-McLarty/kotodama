// SPDX-License-Identifier: MPL-2.0

package io.github.daniel_mclarty.kotodama.ui.settings

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material.icons.rounded.Sync
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import io.github.daniel_mclarty.kotodama.BuildConfig
import io.github.daniel_mclarty.kotodama.sync.DiscoveredDesktopHost
import io.github.daniel_mclarty.kotodama.sync.QrScannerDialog
import io.github.daniel_mclarty.kotodama.ui.KotodamaUiState
import io.github.daniel_mclarty.kotodama.ui.components.MicLevelMeter
import io.github.daniel_mclarty.kotodama.ui.theme.LocalKotodamaColors
import uniffi.kotodama_ffi.FfiAppSettings
import uniffi.kotodama_ffi.FfiMicLevelSnapshot
import uniffi.kotodama_ffi.FfiModelStatus
import uniffi.kotodama_ffi.FfiThemeMode

@Composable
fun SettingsScreen(
    uiState: KotodamaUiState,
    discoveredHosts: List<DiscoveredDesktopHost>,
    liveMicLevel: FfiMicLevelSnapshot,
    onUpdateSettings: ((FfiAppSettings) -> FfiAppSettings) -> Unit,
    onPairWithQr: (String) -> Unit,
    onPairManual: (host: String, port: String, token: String) -> Unit,
    onSyncNow: () -> Unit,
    onUnpair: () -> Unit,
    onDownloadModel: () -> Unit,
    onToggleMicCalibration: () -> Unit,
    onResetProgress: () -> Unit,
    onFactoryReset: (deleteModels: Boolean) -> Unit,
) {
    val colors = LocalKotodamaColors.current
    val scroll = rememberScrollState()

    var showQrDialog by remember { mutableStateOf(false) }
    var showManualPair by remember { mutableStateOf(false) }
    var manualHost by remember { mutableStateOf("") }
    var manualPort by remember { mutableStateOf("48721") }
    var manualToken by remember { mutableStateOf("") }

    var showResetProgressDialog by remember { mutableStateOf(false) }
    var showFactoryResetDialog by remember { mutableStateOf(false) }
    var factoryDeleteModels by remember { mutableStateOf(false) }
    var showAboutDialog by remember { mutableStateOf(false) }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(scroll)
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        // Appearance
        Card(
            colors = CardDefaults.cardColors(containerColor = colors.cardSurface),
            border = BorderStroke(1.dp, colors.border),
            shape = RoundedCornerShape(16.dp),
        ) {
            Column(
                modifier = Modifier.fillMaxWidth().padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Text(
                    text = "Appearance",
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    color = colors.textPrimary,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    FfiThemeMode.entries.forEach { mode ->
                        FilterChip(
                            selected = uiState.settings.themeMode == mode,
                            onClick = { onUpdateSettings { it.copy(themeMode = mode) } },
                            label = {
                                Text(
                                    when (mode) {
                                        FfiThemeMode.SYSTEM -> "System"
                                        FfiThemeMode.LIGHT -> "Light"
                                        FfiThemeMode.DARK -> "Dark"
                                    },
                                )
                            },
                        )
                    }
                }
            }
        }

        // Local WiFi Sync
        Card(
            colors = CardDefaults.cardColors(containerColor = colors.cardSurface),
            border = BorderStroke(1.dp, colors.border),
            shape = RoundedCornerShape(16.dp),
        ) {
            Column(
                modifier = Modifier.fillMaxWidth().padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Text(
                    text = "Local WiFi Sync",
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    color = colors.textPrimary,
                )
                val paired = uiState.pairedHost
                if (paired != null) {
                    Text(
                        text = "Paired with ${paired.hostName}",
                        style = MaterialTheme.typography.labelLarge,
                        color = colors.sage,
                    )
                    Text(
                        text = paired.lastSyncedIso?.let { "Last synced: $it" } ?: "Ready to sync",
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.textMuted,
                    )
                    uiState.activeDeck?.let { deck ->
                        Text(
                            text = "Active deck: ${deck.deckName} (${deck.activeCards} cards)",
                            style = MaterialTheme.typography.bodySmall,
                            color = colors.textPrimary,
                        )
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        Button(
                            onClick = onSyncNow,
                            enabled = !uiState.isSyncing,
                            modifier = Modifier.weight(1f),
                            colors = ButtonDefaults.buttonColors(
                                containerColor = colors.coral,
                                contentColor = colors.primaryButtonText,
                            ),
                        ) {
                            Icon(Icons.Rounded.Sync, contentDescription = null)
                            Spacer(modifier = Modifier.size(6.dp))
                            Text(if (uiState.isSyncing) "Syncing..." else "Sync Now")
                        }
                        OutlinedButton(onClick = onUnpair, enabled = !uiState.isSyncing) {
                            Text("Unpair")
                        }
                    }
                } else {
                    Text(
                        text = "Pair with Kotodama Desktop on the same WiFi network to sync your Anki deck, native audio, and lesson progress.",
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.textMuted,
                    )
                    if (discoveredHosts.isNotEmpty()) {
                        Text(
                            text = "Discovered on WiFi:",
                            style = MaterialTheme.typography.labelMedium,
                            color = colors.textPrimary,
                        )
                        discoveredHosts.forEach { host ->
                            Surface(
                                color = colors.cardMuted,
                                shape = RoundedCornerShape(10.dp),
                                modifier = Modifier.fillMaxWidth().clickable {
                                    manualHost = host.host
                                    manualPort = host.port.toString()
                                    showManualPair = true
                                },
                            ) {
                                Text(
                                    text = "${host.serviceName} (${host.host}:${host.port}) — tap to enter pairing token",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = colors.textPrimary,
                                    modifier = Modifier.padding(10.dp),
                                )
                            }
                        }
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        Button(
                            onClick = { showQrDialog = true },
                            enabled = !uiState.isSyncing,
                            modifier = Modifier.weight(1f),
                            colors = ButtonDefaults.buttonColors(
                                containerColor = colors.coral,
                                contentColor = colors.primaryButtonText,
                            ),
                        ) {
                            Icon(Icons.Rounded.QrCodeScanner, contentDescription = null)
                            Spacer(modifier = Modifier.size(6.dp))
                            Text("Scan QR")
                        }
                        OutlinedButton(
                            onClick = { showManualPair = !showManualPair },
                            enabled = !uiState.isSyncing,
                        ) {
                            Text("Manual")
                        }
                    }
                }

                if (showManualPair && paired == null) {
                    OutlinedTextField(
                        value = manualHost,
                        onValueChange = { manualHost = it },
                        label = { Text("Desktop IP / Host") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedTextField(
                            value = manualPort,
                            onValueChange = { manualPort = it },
                            label = { Text("Port") },
                            singleLine = true,
                            modifier = Modifier.weight(1f),
                        )
                        OutlinedTextField(
                            value = manualToken,
                            onValueChange = { manualToken = it },
                            label = { Text("Pairing Token") },
                            singleLine = true,
                            modifier = Modifier.weight(2f),
                        )
                    }
                    Button(
                        onClick = {
                            onPairManual(manualHost, manualPort, manualToken)
                            showManualPair = false
                        },
                        enabled = manualHost.isNotBlank() && manualToken.isNotBlank() && !uiState.isSyncing,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text("Pair & Sync")
                    }
                }

                uiState.syncStatusMessage?.let { msg ->
                    Text(text = msg, style = MaterialTheme.typography.bodySmall, color = colors.sage)
                }
            }
        }

        // On-Device Japanese Speech Model
        Card(
            colors = CardDefaults.cardColors(containerColor = colors.cardSurface),
            border = BorderStroke(1.dp, colors.border),
            shape = RoundedCornerShape(16.dp),
        ) {
            Column(
                modifier = Modifier.fillMaxWidth().padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Text(
                    text = "On-Device Speech Scoring Model",
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    color = colors.textPrimary,
                )
                val statusText = when (val st = uiState.modelStatus) {
                    is FfiModelStatus.Ready -> "Ready offline (${st.displayName}, ~${st.expectedSizeMb} MB)"
                    is FfiModelStatus.Error -> "Error: ${st.message}"
                    FfiModelStatus.NotDownloaded -> "Not downloaded yet (~63 MB). Pitch scoring still works offline; download for full mora clarity & timing grading."
                }
                Text(text = statusText, style = MaterialTheme.typography.bodySmall, color = colors.textMuted)

                val dl = uiState.modelDownloadProgress
                if (dl != null) {
                    LinearProgressIndicator(
                        progress = { dl.ratio },
                        modifier = Modifier.fillMaxWidth(),
                        color = colors.coral,
                    )
                    Text(
                        text = "Downloading ${dl.fileName}...",
                        style = MaterialTheme.typography.labelSmall,
                        color = colors.textMuted,
                    )
                } else if (uiState.modelStatus !is FfiModelStatus.Ready) {
                    OutlinedButton(onClick = onDownloadModel, modifier = Modifier.fillMaxWidth()) {
                        Icon(Icons.Rounded.Download, contentDescription = null)
                        Spacer(modifier = Modifier.size(6.dp))
                        Text("Download Speech Model (~63 MB)")
                    }
                }
            }
        }

        // Microphone Calibration & Audio
        Card(
            colors = CardDefaults.cardColors(containerColor = colors.cardSurface),
            border = BorderStroke(1.dp, colors.border),
            shape = RoundedCornerShape(16.dp),
        ) {
            Column(
                modifier = Modifier.fillMaxWidth().padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Text(
                    text = "Microphone & Practice Audio",
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    color = colors.textPrimary,
                )
                OutlinedButton(onClick = onToggleMicCalibration, modifier = Modifier.fillMaxWidth()) {
                    Icon(Icons.Rounded.Mic, contentDescription = null)
                    Spacer(modifier = Modifier.size(6.dp))
                    Text(if (uiState.isCalibratingMic) "Stop Mic Test" else "Test Microphone Level")
                }
                if (uiState.isCalibratingMic) {
                    MicLevelMeter(
                        snapshot = liveMicLevel,
                        vadThreshold = uiState.settings.vadRmsThreshold,
                    )
                }

                Text(
                    text = "Microphone Input Gain: ${"%.2f".format(uiState.settings.micInputGain)}x",
                    style = MaterialTheme.typography.labelMedium,
                    color = colors.textPrimary,
                )
                Slider(
                    value = uiState.settings.micInputGain,
                    onValueChange = { v -> onUpdateSettings { it.copy(micInputGain = v) } },
                    valueRange = 0.25f..3.0f,
                )

                Text(
                    text = "Auto-Stop Silence Delay: ${uiState.settings.vadSilenceMs} ms",
                    style = MaterialTheme.typography.labelMedium,
                    color = colors.textPrimary,
                )
                Slider(
                    value = uiState.settings.vadSilenceMs.toFloat(),
                    onValueChange = { v -> onUpdateSettings { it.copy(vadSilenceMs = v.toLong().toULong()) } },
                    valueRange = 400f..2000f,
                )

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "Auto-play Native → Your Take on miss",
                        style = MaterialTheme.typography.bodyMedium,
                        color = colors.textPrimary,
                        modifier = Modifier.weight(1f),
                    )
                    Switch(
                        checked = uiState.settings.autoPlayAbOnMiss,
                        onCheckedChange = { checked ->
                            onUpdateSettings { it.copy(autoPlayAbOnMiss = checked) }
                        },
                    )
                }

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "Hide target text until recording stops",
                        style = MaterialTheme.typography.bodyMedium,
                        color = colors.textPrimary,
                        modifier = Modifier.weight(1f),
                    )
                    Switch(
                        checked = uiState.settings.blindMode,
                        onCheckedChange = { checked ->
                            onUpdateSettings { it.copy(blindMode = checked) }
                        },
                    )
                }
            }
        }

        // Data Reset & About
        Card(
            colors = CardDefaults.cardColors(containerColor = colors.cardSurface),
            border = BorderStroke(1.dp, colors.border),
            shape = RoundedCornerShape(16.dp),
        ) {
            Column(
                modifier = Modifier.fillMaxWidth().padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                OutlinedButton(
                    onClick = { showAboutDialog = true },
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Icon(Icons.Rounded.Info, contentDescription = null)
                    Spacer(modifier = Modifier.size(6.dp))
                    Text("About Kotodama")
                }
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    OutlinedButton(
                        onClick = { showResetProgressDialog = true },
                        modifier = Modifier.weight(1f),
                    ) {
                        Text("Reset Progress")
                    }
                    OutlinedButton(
                        onClick = { showFactoryResetDialog = true },
                        modifier = Modifier.weight(1f),
                    ) {
                        Text("Factory Reset", color = colors.danger)
                    }
                }
            }
        }
    }

    if (showQrDialog) {
        QrScannerDialog(
            onScanned = { raw ->
                showQrDialog = false
                onPairWithQr(raw)
            },
            onDismiss = { showQrDialog = false },
        )
    }

    if (showResetProgressDialog) {
        AlertDialog(
            onDismissRequest = { showResetProgressDialog = false },
            title = { Text("Reset Learning Progress?") },
            text = {
                Text("This clears your daily streak, skill mastery, and practice logs on this device while keeping your synced Anki deck.")
            },
            confirmButton = {
                Button(
                    onClick = {
                        showResetProgressDialog = false
                        onResetProgress()
                    },
                    colors = ButtonDefaults.buttonColors(containerColor = colors.danger),
                ) {
                    Text("Reset Progress")
                }
            },
            dismissButton = {
                TextButton(onClick = { showResetProgressDialog = false }) {
                    Text("Cancel")
                }
            },
        )
    }

    if (showFactoryResetDialog) {
        AlertDialog(
            onDismissRequest = { showFactoryResetDialog = false },
            title = { Text("Factory Reset Kotodama?") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("This deletes your local database, synced deck audio, settings, and desktop pairing on this device.")
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Checkbox(
                            checked = factoryDeleteModels,
                            onCheckedChange = { factoryDeleteModels = it },
                        )
                        Text("Also delete downloaded speech model (~63 MB)")
                    }
                }
            },
            confirmButton = {
                Button(
                    onClick = {
                        showFactoryResetDialog = false
                        onFactoryReset(factoryDeleteModels)
                    },
                    colors = ButtonDefaults.buttonColors(containerColor = colors.danger),
                ) {
                    Text("Factory Reset")
                }
            },
            dismissButton = {
                TextButton(onClick = { showFactoryResetDialog = false }) {
                    Text("Cancel")
                }
            },
        )
    }

    if (showAboutDialog) {
        AlertDialog(
            onDismissRequest = { showAboutDialog = false },
            title = { Text("Kotodama v${BuildConfig.VERSION_NAME}") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text("Creator: Daniel McLarty", style = MaterialTheme.typography.bodyMedium)
                    Text("License: Mozilla Public License 2.0 (MPL-2.0)", style = MaterialTheme.typography.bodyMedium)
                    Text(
                        "All microphone audio, pitch analysis, and speech scoring run privately on your device.",
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.textMuted,
                    )
                    Text(
                        "Attributions: Japanese HuBERT Phoneme CTC (Apache-2.0), jpreprocess & NAIST-JDIC (BSD-3-Clause), ONNX Runtime (MIT), Symphonia & Opus, SQLite (Public Domain), UniFFI (MPL-2.0), Jetpack Compose & CameraX (Apache-2.0), ZXing (Apache-2.0), JNA (Apache-2.0 / LGPL-2.1).",
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.textMuted,
                    )
                }
            },
            confirmButton = {
                TextButton(onClick = { showAboutDialog = false }) {
                    Text("Close")
                }
            },
        )
    }
}
