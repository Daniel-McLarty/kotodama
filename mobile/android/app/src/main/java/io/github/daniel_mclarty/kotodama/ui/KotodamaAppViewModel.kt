// SPDX-License-Identifier: MPL-2.0

package io.github.daniel_mclarty.kotodama.ui

import android.app.Application
import android.os.Build
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import io.github.daniel_mclarty.kotodama.audio.AudioPlayer
import io.github.daniel_mclarty.kotodama.audio.MicRecorder
import io.github.daniel_mclarty.kotodama.audio.RecordedMicTake
import io.github.daniel_mclarty.kotodama.data.KotodamaRepository
import io.github.daniel_mclarty.kotodama.data.UniFfiKotodamaRepository
import io.github.daniel_mclarty.kotodama.sync.DiscoveredDesktopHost
import io.github.daniel_mclarty.kotodama.sync.LanHostDiscovery
import io.github.daniel_mclarty.kotodama.ui.practice.AudioHardwareBridge
import io.github.daniel_mclarty.kotodama.ui.practice.FfiMicLevelSnapshotWrapper
import io.github.daniel_mclarty.kotodama.ui.practice.PracticeController
import io.github.daniel_mclarty.kotodama.ui.practice.PracticePhase
import io.github.daniel_mclarty.kotodama.ui.practice.focusedPracticeTitle
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import uniffi.kotodama_ffi.FfiActiveDeckSummary
import uniffi.kotodama_ffi.FfiAppSettings
import uniffi.kotodama_ffi.FfiDailyLessonPlan
import uniffi.kotodama_ffi.FfiDashboardSnapshot
import uniffi.kotodama_ffi.FfiDeckAudioExample
import uniffi.kotodama_ffi.FfiDecodedAudioChunk
import uniffi.kotodama_ffi.FfiFocusedPracticeKind
import uniffi.kotodama_ffi.FfiMicroLesson
import uniffi.kotodama_ffi.FfiModelStatus
import uniffi.kotodama_ffi.FfiMoraChartCategory
import uniffi.kotodama_ffi.FfiMoraChartEntry
import uniffi.kotodama_ffi.FfiPairedHostInfo
import uniffi.kotodama_ffi.FfiThemeMode
import java.io.File

enum class AppNavTab(val label: String) {
    DASHBOARD("Dashboard"),
    PRACTICE("Practice"),
    LEARN("Learn"),
    SETTINGS("Settings"),
}

data class ModelDownloadUiProgress(
    val fileName: String,
    val bytesDownloaded: Long,
    val totalBytes: Long,
) {
    val ratio: Float
        get() = if (totalBytes > 0L) (bytesDownloaded.toFloat() / totalBytes.toFloat()).coerceIn(0f, 1f) else 0f
}

data class KotodamaUiState(
    val activeTab: AppNavTab = AppNavTab.DASHBOARD,
    val dashboard: FfiDashboardSnapshot? = null,
    val activeDeck: FfiActiveDeckSummary? = null,
    val todayLesson: FfiDailyLessonPlan? = null,
    val settings: FfiAppSettings = defaultSettings(),
    val modelStatus: FfiModelStatus = FfiModelStatus.NotDownloaded,
    val modelDownloadProgress: ModelDownloadUiProgress? = null,
    val pairedHost: FfiPairedHostInfo? = null,
    val isSyncing: Boolean = false,
    val syncStatusMessage: String? = null,
    val microLessons: List<FfiMicroLesson> = emptyList(),
    val selectedLessonId: String = "mora-timing-vs-stress",
    val lessonExamples: List<FfiDeckAudioExample> = emptyList(),
    val selectedMoraCategory: FfiMoraChartCategory = FfiMoraChartCategory.GOJUON,
    val moraEntries: List<FfiMoraChartEntry> = emptyList(),
    val selectedMoraKana: String = "あ",
    val moraExamples: List<FfiDeckAudioExample> = emptyList(),
    val isPlayingLearnAudio: Boolean = false,
    val isCalibratingMic: Boolean = false,
    val errorMessage: String? = null,
    val statusMessage: String? = null,
    val pendingShareFile: File? = null,
)

private fun defaultSettings(): FfiAppSettings = FfiAppSettings(
    themeMode = FfiThemeMode.SYSTEM,
    micInputGain = 1.0f,
    vadRmsThreshold = 0.025f,
    vadSilenceMs = 1000uL,
    autoPlayAbOnMiss = true,
    dailyGoalLessons = 1u,
    playbackSlowDefault = false,
    blindMode = false,
)

class KotodamaAppViewModel(application: Application) : AndroidViewModel(application) {
    private val repository: KotodamaRepository = UniFfiKotodamaRepository(
        dataDir = File(application.filesDir, "kotodama").absolutePath,
        cacheDir = File(application.cacheDir, "kotodama").absolutePath,
    )
    private val micRecorder = MicRecorder()
    private val audioPlayer = AudioPlayer()
    private val lanDiscovery = LanHostDiscovery(application)

    private val _uiState = MutableStateFlow(KotodamaUiState())
    val uiState: StateFlow<KotodamaUiState> = _uiState.asStateFlow()

    val discoveredHosts: StateFlow<List<DiscoveredDesktopHost>> = lanDiscovery.hosts
    val liveMicLevel = micRecorder.liveLevel

    private var calibrationJob: Job? = null
    private var learnPlaybackJob: Job? = null

    private val audioBridge = object : AudioHardwareBridge {
        override val micLevel: StateFlow<FfiMicLevelSnapshotWrapper> = micRecorder.liveLevel
            .map { FfiMicLevelSnapshotWrapper(it) }
            .stateIn(
                scope = viewModelScope,
                started = SharingStarted.Eagerly,
                initialValue = FfiMicLevelSnapshotWrapper(micRecorder.liveLevel.value),
            )

        override suspend fun playChunk(chunk: FfiDecodedAudioChunk) {
            audioPlayer.playChunk(chunk)
        }

        override fun stopPlayback() {
            audioPlayer.stop()
        }

        override suspend fun recordUtterance(
            inputGain: Float,
            vadRmsThreshold: Float,
            vadSilenceMs: Long,
            autoStopOnSilence: Boolean,
        ): RecordedMicTake = micRecorder.recordUtterance(
            inputGain = inputGain,
            vadRmsThreshold = vadRmsThreshold,
            vadSilenceMs = vadSilenceMs,
            autoStopOnSilence = autoStopOnSilence,
        )

        override fun stopRecording() {
            micRecorder.stop()
        }
    }

    val practiceController = PracticeController(
        repository = repository,
        audioBridge = audioBridge,
        scope = viewModelScope,
        onDashboardUpdated = { snapshot ->
            _uiState.update { it.copy(dashboard = snapshot) }
            refreshTodayLesson()
        },
        onError = { msg -> setError(msg) },
    )

    val practicePhase: StateFlow<PracticePhase> = practiceController.phase

    init {
        lanDiscovery.startDiscovery()
        loadInitialState()
    }

    override fun onCleared() {
        super.onCleared()
        stopCalibration()
        practiceController.stopAllAudio()
        learnPlaybackJob?.cancel()
        lanDiscovery.stopDiscovery()
    }

    private fun loadInitialState() {
        viewModelScope.launch {
            runCatching {
                val settings = repository.getSettings()
                val modelStatus = repository.modelStatus()
                val dashboard = repository.getDashboardSnapshot()
                val deck = repository.getActiveDeckSummary()
                val paired = repository.getPairedHost()
                val lessons = repository.listMicroLessons()
                val morae = repository.listMoraChart(FfiMoraChartCategory.GOJUON)
                val todayLesson = repository.generateTodayLesson()
                val firstLessonId = lessons.firstOrNull()?.id ?: "mora-timing-vs-stress"
                val lessonExamples = repository.findDeckExamplesForLesson(firstLessonId, 5u)
                val moraExamples = repository.findDeckExamplesForMora("あ", 5u)

                _uiState.update {
                    it.copy(
                        settings = settings,
                        modelStatus = modelStatus,
                        dashboard = dashboard,
                        activeDeck = deck,
                        pairedHost = paired,
                        microLessons = lessons,
                        selectedLessonId = firstLessonId,
                        lessonExamples = lessonExamples,
                        moraEntries = morae,
                        moraExamples = moraExamples,
                        todayLesson = todayLesson,
                    )
                }
                if (modelStatus is FfiModelStatus.Ready) {
                    repository.preloadPhonemeModel()
                }
            }.onFailure { err ->
                setError(err.message ?: "Failed to initialize Kotodama.")
            }
        }
    }

    fun selectTab(tab: AppNavTab) {
        if (_uiState.value.activeTab == AppNavTab.SETTINGS && tab != AppNavTab.SETTINGS) {
            stopCalibration()
        }
        if (_uiState.value.activeTab == AppNavTab.PRACTICE && tab != AppNavTab.PRACTICE) {
            practiceController.stopAllAudio()
        }
        if (_uiState.value.activeTab == AppNavTab.LEARN && tab != AppNavTab.LEARN) {
            stopLearnPlayback()
        }
        _uiState.update { it.copy(activeTab = tab) }
        if (tab == AppNavTab.DASHBOARD || tab == AppNavTab.PRACTICE) {
            refreshDashboardAndLesson()
        }
    }

    fun refreshDashboardAndLesson() {
        viewModelScope.launch {
            runCatching {
                val dash = repository.getDashboardSnapshot()
                val deck = repository.getActiveDeckSummary()
                val lesson = repository.generateTodayLesson()
                _uiState.update {
                    it.copy(dashboard = dash, activeDeck = deck, todayLesson = lesson)
                }
            }
        }
    }

    private fun refreshTodayLesson() {
        viewModelScope.launch {
            runCatching { repository.generateTodayLesson() }
                .onSuccess { plan -> _uiState.update { it.copy(todayLesson = plan) } }
        }
    }

    fun startTodayLesson() {
        val plan = _uiState.value.todayLesson
        if (plan == null) {
            setError("Sync an Anki deck from Kotodama Desktop in Settings first.")
            return
        }
        practiceController.beginPlan(
            plan = plan,
            title = "Today's Lesson",
            settings = _uiState.value.settings,
            dailyLesson = true,
            placementCheck = false,
        )
    }

    fun startFocusedPractice(kind: FfiFocusedPracticeKind) {
        viewModelScope.launch {
            runCatching {
                repository.generateFocusedLesson(kind)
            }.onSuccess { plan ->
                if (plan == null) {
                    setError("No matching recordings were found in your active deck for that drill.")
                } else {
                    practiceController.beginPlan(
                        plan = plan,
                        title = focusedPracticeTitle(kind),
                        settings = _uiState.value.settings,
                        dailyLesson = false,
                        placementCheck = false,
                    )
                }
            }.onFailure { err ->
                setError(err.message ?: "Could not start focused practice.")
            }
        }
    }

    fun startPlacementCheck() {
        viewModelScope.launch {
            runCatching {
                repository.generatePlacementCheck()
            }.onSuccess { plan ->
                if (plan == null) {
                    setError("No multi-mora recordings are available in your synced deck yet.")
                } else {
                    practiceController.beginPlan(
                        plan = plan,
                        title = "Placement Check",
                        settings = _uiState.value.settings,
                        dailyLesson = false,
                        placementCheck = true,
                    )
                }
            }.onFailure { err ->
                setError(err.message ?: "Could not start Placement Check.")
            }
        }
    }

    fun selectMicroLesson(lessonId: String) {
        _uiState.update { it.copy(selectedLessonId = lessonId) }
        viewModelScope.launch {
            runCatching { repository.findDeckExamplesForLesson(lessonId, 6u) }
                .onSuccess { examples -> _uiState.update { it.copy(lessonExamples = examples) } }
        }
    }

    fun selectMoraCategory(category: FfiMoraChartCategory) {
        _uiState.update { it.copy(selectedMoraCategory = category) }
        viewModelScope.launch {
            runCatching { repository.listMoraChart(category) }
                .onSuccess { entries ->
                    val firstKana = entries.firstOrNull()?.kana ?: "あ"
                    _uiState.update { it.copy(moraEntries = entries, selectedMoraKana = firstKana) }
                    selectMoraEntry(firstKana)
                }
        }
    }

    fun selectMoraEntry(kana: String) {
        _uiState.update { it.copy(selectedMoraKana = kana) }
        viewModelScope.launch {
            runCatching { repository.findDeckExamplesForMora(kana, 6u) }
                .onSuccess { examples -> _uiState.update { it.copy(moraExamples = examples) } }
        }
    }

    fun playLearnExample(cardId: Long, useSentence: Boolean) {
        stopLearnPlayback()
        _uiState.update { it.copy(isPlayingLearnAudio = true) }
        learnPlaybackJob = viewModelScope.launch {
            runCatching {
                val chunk = repository.loadExampleAudio(
                    cardId = cardId,
                    useSentence = useSentence,
                    slow075x = _uiState.value.settings.playbackSlowDefault,
                )
                audioPlayer.playChunk(chunk)
            }.onFailure { err ->
                setError(err.message ?: "Could not play example audio.")
            }
            _uiState.update { it.copy(isPlayingLearnAudio = false) }
        }
    }

    fun stopLearnPlayback() {
        learnPlaybackJob?.cancel()
        learnPlaybackJob = null
        audioPlayer.stop()
        _uiState.update { it.copy(isPlayingLearnAudio = false) }
    }

    fun updateSettings(transform: (FfiAppSettings) -> FfiAppSettings) {
        val next = transform(_uiState.value.settings)
        _uiState.update { it.copy(settings = next) }
        viewModelScope.launch {
            runCatching { repository.updateSettings(next) }
                .onSuccess { saved -> _uiState.update { it.copy(settings = saved) } }
                .onFailure { err -> setError(err.message ?: "Could not save settings.") }
        }
    }

    fun downloadPhonemeModel() {
        if (_uiState.value.modelDownloadProgress != null) return
        _uiState.update {
            it.copy(modelDownloadProgress = ModelDownloadUiProgress("Preparing download...", 0L, 0L))
        }
        viewModelScope.launch {
            runCatching {
                repository.ensurePhonemeModel { file, bytes, total ->
                    _uiState.update {
                        it.copy(modelDownloadProgress = ModelDownloadUiProgress(file, bytes, total))
                    }
                }
            }.onSuccess { status ->
                _uiState.update {
                    it.copy(
                        modelStatus = status,
                        modelDownloadProgress = null,
                        statusMessage = "On-device Japanese speech model is ready.",
                    )
                }
            }.onFailure { err ->
                _uiState.update { it.copy(modelDownloadProgress = null) }
                setError(err.message ?: "Could not download the Japanese speech model.")
            }
        }
    }

    fun pairWithQr(qrJson: String) {
        viewModelScope.launch {
            _uiState.update { it.copy(isSyncing = true, syncStatusMessage = "Pairing with desktop...") }
            val deviceName = "${Build.MANUFACTURER} ${Build.MODEL}".trim().ifEmpty { "Android" }
            runCatching {
                val host = repository.pairWithQrJson(qrJson, deviceName)
                val summary = repository.syncWithHost()
                host to summary
            }.onSuccess { (host, summary) ->
                _uiState.update {
                    it.copy(
                        isSyncing = false,
                        pairedHost = host,
                        syncStatusMessage = "Synced ${summary.cardsSynced} cards (${summary.audioFilesDownloaded} new audio clips).",
                    )
                }
                refreshAfterSync()
            }.onFailure { err ->
                _uiState.update { it.copy(isSyncing = false, syncStatusMessage = null) }
                setError(err.message ?: "QR pairing failed.")
            }
        }
    }

    fun pairManual(host: String, portText: String, token: String) {
        val port = portText.trim().toIntOrNull()?.takeIf { it in 1..65535 }?.toUShort()
        if (port == null) {
            setError("Port must be a number between 1 and 65535.")
            return
        }
        viewModelScope.launch {
            _uiState.update { it.copy(isSyncing = true, syncStatusMessage = "Pairing with $host...") }
            val deviceName = "${Build.MANUFACTURER} ${Build.MODEL}".trim().ifEmpty { "Android" }
            runCatching {
                val paired = repository.pairManual(host.trim(), port, token.trim(), deviceName)
                val summary = repository.syncWithHost()
                paired to summary
            }.onSuccess { (paired, summary) ->
                _uiState.update {
                    it.copy(
                        isSyncing = false,
                        pairedHost = paired,
                        syncStatusMessage = "Synced ${summary.cardsSynced} cards (${summary.audioFilesDownloaded} new audio clips).",
                    )
                }
                refreshAfterSync()
            }.onFailure { err ->
                _uiState.update { it.copy(isSyncing = false, syncStatusMessage = null) }
                setError(err.message ?: "Pairing failed. Check that Desktop sync is running on the same WiFi.")
            }
        }
    }

    fun syncNow() {
        if (_uiState.value.isSyncing) return
        viewModelScope.launch {
            _uiState.update { it.copy(isSyncing = true, syncStatusMessage = "Syncing with desktop...") }
            runCatching {
                val summary = repository.syncWithHost()
                val host = repository.getPairedHost()
                summary to host
            }.onSuccess { (summary, host) ->
                _uiState.update {
                    it.copy(
                        isSyncing = false,
                        pairedHost = host,
                        syncStatusMessage = "Synced ${summary.cardsSynced} cards, ${summary.audioFilesDownloaded} downloaded, ${summary.reviewsUploaded} logs sent.",
                    )
                }
                refreshAfterSync()
            }.onFailure { err ->
                _uiState.update { it.copy(isSyncing = false, syncStatusMessage = null) }
                setError(err.message ?: "WiFi sync failed.")
            }
        }
    }

    fun unpairHost() {
        viewModelScope.launch {
            runCatching { repository.unpairHost() }
                .onSuccess {
                    _uiState.update {
                        it.copy(pairedHost = null, syncStatusMessage = "Unpaired from desktop host.")
                    }
                }
                .onFailure { err -> setError(err.message ?: "Could not unpair host.") }
        }
    }

    private suspend fun refreshAfterSync() {
        runCatching {
            val dash = repository.getDashboardSnapshot()
            val deck = repository.getActiveDeckSummary()
            val lesson = repository.generateTodayLesson()
            val lessonEx = repository.findDeckExamplesForLesson(_uiState.value.selectedLessonId, 6u)
            val moraEx = repository.findDeckExamplesForMora(_uiState.value.selectedMoraKana, 6u)
            _uiState.update {
                it.copy(
                    dashboard = dash,
                    activeDeck = deck,
                    todayLesson = lesson,
                    lessonExamples = lessonEx,
                    moraExamples = moraEx,
                )
            }
        }
    }

    fun toggleMicCalibration() {
        if (_uiState.value.isCalibratingMic) {
            stopCalibration()
            return
        }
        _uiState.update { it.copy(isCalibratingMic = true) }
        calibrationJob = viewModelScope.launch {
            runCatching {
                micRecorder.monitorCalibration(
                    inputGainProvider = { _uiState.value.settings.micInputGain },
                    vadThresholdProvider = { _uiState.value.settings.vadRmsThreshold },
                )
            }.onFailure { err ->
                if (err !is kotlinx.coroutines.CancellationException) {
                    setError(err.message ?: "Could not start mic calibration.")
                }
            }
            _uiState.update { it.copy(isCalibratingMic = false) }
        }
    }

    fun stopCalibration() {
        calibrationJob?.cancel()
        calibrationJob = null
        micRecorder.stop()
        _uiState.update { it.copy(isCalibratingMic = false) }
    }

    fun exportProgressJson() {
        val exportDir = File(getApplication<Application>().cacheDir, "exports").apply { mkdirs() }
        val target = File(exportDir, "kotodama_progress.json")
        viewModelScope.launch {
            runCatching { repository.exportProgressJson(target.absolutePath) }
                .onSuccess { _uiState.update { it.copy(pendingShareFile = target) } }
                .onFailure { err -> setError(err.message ?: "JSON export failed.") }
        }
    }

    fun clearPendingShare() {
        _uiState.update { it.copy(pendingShareFile = null) }
    }

    fun resetProgress() {
        viewModelScope.launch {
            runCatching { repository.resetProgress() }
                .onSuccess { dash ->
                    _uiState.update {
                        it.copy(
                            dashboard = dash,
                            statusMessage = "Learning progress reset. Synced deck kept.",
                        )
                    }
                    refreshTodayLesson()
                }
                .onFailure { err -> setError(err.message ?: "Could not reset progress.") }
        }
    }

    fun factoryReset(deleteModels: Boolean) {
        stopCalibration()
        practiceController.exitToLobby()
        viewModelScope.launch {
            runCatching { repository.factoryReset(deleteModels) }
                .onSuccess {
                    _uiState.update {
                        it.copy(
                            pairedHost = null,
                            activeDeck = null,
                            todayLesson = null,
                            statusMessage = "Kotodama has been reset to a clean state.",
                        )
                    }
                    loadInitialState()
                }
                .onFailure { err -> setError(err.message ?: "Factory reset failed.") }
        }
    }

    fun dismissError() {
        _uiState.update { it.copy(errorMessage = null) }
    }

    fun dismissStatus() {
        _uiState.update { it.copy(statusMessage = null) }
    }

    private fun setError(message: String) {
        _uiState.update { it.copy(errorMessage = message) }
    }
}
