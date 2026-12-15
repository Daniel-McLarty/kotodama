// SPDX-License-Identifier: MPL-2.0

package io.github.daniel_mclarty.kotodama

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.MenuBook
import androidx.compose.material.icons.rounded.AutoGraph
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.RecordVoiceOver
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import io.github.daniel_mclarty.kotodama.ui.AppNavTab
import io.github.daniel_mclarty.kotodama.ui.KotodamaAppViewModel
import io.github.daniel_mclarty.kotodama.ui.dashboard.DashboardScreen
import io.github.daniel_mclarty.kotodama.ui.learn.LearnScreen
import io.github.daniel_mclarty.kotodama.ui.practice.PracticeScreen
import io.github.daniel_mclarty.kotodama.ui.settings.SettingsScreen
import io.github.daniel_mclarty.kotodama.ui.theme.KotodamaTheme
import io.github.daniel_mclarty.kotodama.ui.theme.LocalKotodamaColors

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            KotodamaRootScreen()
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun KotodamaRootScreen(
    vm: KotodamaAppViewModel = viewModel(),
) {
    val uiState by vm.uiState.collectAsStateWithLifecycle()
    val practicePhase by vm.practicePhase.collectAsStateWithLifecycle()
    val discoveredHosts by vm.discoveredHosts.collectAsStateWithLifecycle()
    val liveMicLevel by vm.liveMicLevel.collectAsStateWithLifecycle()
    val context = LocalContext.current

    val micPermissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { granted ->
        if (granted) {
            vm.practiceController.toggleRecording(uiState.settings)
        }
    }

    LaunchedEffect(uiState.pendingShareFile) {
        val file = uiState.pendingShareFile ?: return@LaunchedEffect
        val uri = FileProvider.getUriForFile(
            context,
            "${BuildConfig.APPLICATION_ID}.fileprovider",
            file,
        )
        val intent = Intent(Intent.ACTION_SEND).apply {
            type = "application/json"
            putExtra(Intent.EXTRA_STREAM, uri)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        context.startActivity(Intent.createChooser(intent, "Export Kotodama Progress"))
        vm.clearPendingShare()
    }

    KotodamaTheme(themeMode = uiState.settings.themeMode) {
        val colors = LocalKotodamaColors.current
        Scaffold(
            containerColor = colors.canvasBg,
            topBar = {
                TopAppBar(
                    title = {
                        Text(
                            text = "Kotodama",
                            fontWeight = FontWeight.Bold,
                            color = colors.textPrimary,
                        )
                    },
                    colors = TopAppBarDefaults.topAppBarColors(containerColor = colors.topBarBg),
                )
            },
            bottomBar = {
                NavigationBar(containerColor = colors.sidebarBg) {
                    AppNavTab.entries.forEach { tab ->
                        val icon = when (tab) {
                            AppNavTab.DASHBOARD -> Icons.Rounded.AutoGraph
                            AppNavTab.PRACTICE -> Icons.Rounded.RecordVoiceOver
                            AppNavTab.LEARN -> Icons.AutoMirrored.Rounded.MenuBook
                            AppNavTab.SETTINGS -> Icons.Rounded.Settings
                        }
                        NavigationBarItem(
                            selected = uiState.activeTab == tab,
                            onClick = { vm.selectTab(tab) },
                            icon = { Icon(icon, contentDescription = tab.label) },
                            label = { Text(tab.label) },
                        )
                    }
                }
            },
        ) { innerPadding ->
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(innerPadding),
            ) {
                uiState.errorMessage?.let { err ->
                    Surface(
                        color = colors.dangerSoft,
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp),
                        shape = MaterialTheme.shapes.medium,
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Text(
                                text = err,
                                style = MaterialTheme.typography.bodySmall,
                                color = colors.danger,
                                modifier = Modifier.weight(1f),
                            )
                            IconButton(onClick = vm::dismissError) {
                                Icon(Icons.Rounded.Close, contentDescription = "Dismiss", tint = colors.danger)
                            }
                        }
                    }
                }

                uiState.statusMessage?.let { msg ->
                    Surface(
                        color = colors.sageSoft,
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp),
                        shape = MaterialTheme.shapes.medium,
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Text(
                                text = msg,
                                style = MaterialTheme.typography.bodySmall,
                                color = colors.sage,
                                modifier = Modifier.weight(1f),
                            )
                            IconButton(onClick = vm::dismissStatus) {
                                Icon(Icons.Rounded.Close, contentDescription = "Dismiss", tint = colors.sage)
                            }
                        }
                    }
                }

                Box(modifier = Modifier.fillMaxSize()) {
                    when (uiState.activeTab) {
                        AppNavTab.DASHBOARD -> DashboardScreen(
                            uiState = uiState,
                            onOpenPractice = { vm.selectTab(AppNavTab.PRACTICE) },
                            onExportJson = vm::exportProgressJson,
                        )
                        AppNavTab.PRACTICE -> PracticeScreen(
                            uiState = uiState,
                            practicePhase = practicePhase,
                            onStartTodayLesson = vm::startTodayLesson,
                            onStartFocused = vm::startFocusedPractice,
                            onStartPlacement = vm::startPlacementCheck,
                            onOpenSettingsSync = { vm.selectTab(AppNavTab.SETTINGS) },
                            onExitLesson = vm.practiceController::exitToLobby,
                            onPlayReference = { vm.practiceController.playReference(uiState.settings) },
                            onToggleSpeed = vm.practiceController::togglePlaybackSpeed,
                            onSelectListeningOption = vm.practiceController::selectListeningOption,
                            onToggleRecord = {
                                val hasMic = ContextCompat.checkSelfPermission(
                                    context,
                                    Manifest.permission.RECORD_AUDIO,
                                ) == PackageManager.PERMISSION_GRANTED
                                if (hasMic) {
                                    vm.practiceController.toggleRecording(uiState.settings)
                                } else {
                                    micPermissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
                                }
                            },
                            onPlayAbReplay = vm.practiceController::playAbReplay,
                            onSelectTimingMode = vm.practiceController::selectTimingMode,
                            onSelectMora = vm.practiceController::selectMora,
                            onRevealText = vm.practiceController::revealText,
                            onAdvanceStep = { vm.practiceController.advanceStep(uiState.settings) },
                        )
                        AppNavTab.LEARN -> LearnScreen(
                            uiState = uiState,
                            onSelectLesson = vm::selectMicroLesson,
                            onSelectMoraCategory = vm::selectMoraCategory,
                            onSelectMoraKana = vm::selectMoraEntry,
                            onPlayExample = vm::playLearnExample,
                        )
                        AppNavTab.SETTINGS -> SettingsScreen(
                            uiState = uiState,
                            discoveredHosts = discoveredHosts,
                            liveMicLevel = liveMicLevel,
                            onUpdateSettings = vm::updateSettings,
                            onPairWithQr = vm::pairWithQr,
                            onPairManual = vm::pairManual,
                            onSyncNow = vm::syncNow,
                            onUnpair = vm::unpairHost,
                            onDownloadModel = vm::downloadPhonemeModel,
                            onToggleMicCalibration = {
                                val hasMic = ContextCompat.checkSelfPermission(
                                    context,
                                    Manifest.permission.RECORD_AUDIO,
                                ) == PackageManager.PERMISSION_GRANTED
                                if (hasMic) {
                                    vm.toggleMicCalibration()
                                } else {
                                    micPermissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
                                }
                            },
                            onResetProgress = vm::resetProgress,
                            onFactoryReset = vm::factoryReset,
                        )
                    }
                }
            }
        }
    }
}
