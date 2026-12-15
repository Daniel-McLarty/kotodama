// SPDX-License-Identifier: MPL-2.0

package io.github.daniel_mclarty.kotodama.data

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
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
import uniffi.kotodama_ffi.FfiSpeakingEvaluation
import uniffi.kotodama_ffi.FfiSyncSummary
import uniffi.kotodama_ffi.KotodamaEngine
import uniffi.kotodama_ffi.ModelDownloadCallback

interface KotodamaRepository {
    suspend fun modelStatus(): FfiModelStatus
    suspend fun preloadPhonemeModel(): Boolean
    suspend fun ensurePhonemeModel(onProgress: (String, Long, Long) -> Unit): FfiModelStatus
    suspend fun getDashboardSnapshot(): FfiDashboardSnapshot
    suspend fun getActiveDeckSummary(): FfiActiveDeckSummary?
    suspend fun generateTodayLesson(): FfiDailyLessonPlan?
    suspend fun generateFocusedLesson(kind: FfiFocusedPracticeKind): FfiDailyLessonPlan?
    suspend fun generatePlacementCheck(): FfiDailyLessonPlan?
    suspend fun loadItemReferenceAudio(
        cardId: Long,
        isSentence: Boolean,
        sliceStartMs: Float?,
        sliceEndMs: Float?,
        slow075x: Boolean,
    ): FfiDecodedAudioChunk

    suspend fun loadExampleAudio(
        cardId: Long,
        useSentence: Boolean,
        slow075x: Boolean,
    ): FfiDecodedAudioChunk

    suspend fun recordListeningAnswer(
        cardId: Long,
        skillKey: String,
        correct: Boolean,
        isPlacement: Boolean,
    ): FfiDashboardSnapshot

    suspend fun evaluateSpeakingTake(
        cardId: Long,
        isSentence: Boolean,
        sliceStartMs: Float?,
        sliceEndMs: Float?,
        userPcm16kHz: List<Float>,
        isWarmup: Boolean,
        skillKey: String,
        includeAbReplay: Boolean,
    ): FfiSpeakingEvaluation

    suspend fun completeDailyLesson(
        minutesSpent: UInt,
        isPlacementCheck: Boolean,
        placementPassed: Boolean,
    ): FfiDashboardSnapshot

    suspend fun listMicroLessons(): List<FfiMicroLesson>
    suspend fun listMoraChart(category: FfiMoraChartCategory?): List<FfiMoraChartEntry>
    suspend fun findDeckExamplesForLesson(lessonId: String, limit: UInt): List<FfiDeckAudioExample>
    suspend fun findDeckExamplesForMora(kana: String, limit: UInt): List<FfiDeckAudioExample>
    suspend fun getSettings(): FfiAppSettings
    suspend fun updateSettings(updated: FfiAppSettings): FfiAppSettings
    suspend fun resetProgress(): FfiDashboardSnapshot
    suspend fun factoryReset(deleteModels: Boolean)
    suspend fun exportProgressJson(outputPath: String): String
    suspend fun exportProgressCsv(outputDir: String): List<String>
    suspend fun getPairedHost(): FfiPairedHostInfo?
    suspend fun pairWithQrJson(qrJson: String, deviceName: String): FfiPairedHostInfo
    suspend fun pairManual(host: String, port: UShort, token: String, deviceName: String): FfiPairedHostInfo
    suspend fun unpairHost()
    suspend fun syncWithHost(): FfiSyncSummary
}

class UniFfiKotodamaRepository(
    dataDir: String,
    cacheDir: String,
) : KotodamaRepository {
    private val engine: KotodamaEngine = KotodamaEngine(dataDir, cacheDir)

    override suspend fun modelStatus(): FfiModelStatus = withContext(Dispatchers.IO) {
        engine.modelStatus()
    }

    override suspend fun preloadPhonemeModel(): Boolean = withContext(Dispatchers.IO) {
        engine.preloadPhonemeModel()
    }

    override suspend fun ensurePhonemeModel(
        onProgress: (String, Long, Long) -> Unit,
    ): FfiModelStatus = withContext(Dispatchers.IO) {
        engine.ensurePhonemeModel(
            object : ModelDownloadCallback {
                override fun onProgress(
                    fileName: String,
                    bytesDownloaded: ULong,
                    totalBytes: ULong,
                ) {
                    onProgress(fileName, bytesDownloaded.toLong(), totalBytes.toLong())
                }
            },
        )
    }

    override suspend fun getDashboardSnapshot(): FfiDashboardSnapshot = withContext(Dispatchers.IO) {
        engine.getDashboardSnapshot()
    }

    override suspend fun getActiveDeckSummary(): FfiActiveDeckSummary? = withContext(Dispatchers.IO) {
        engine.getActiveDeckSummary()
    }

    override suspend fun generateTodayLesson(): FfiDailyLessonPlan? = withContext(Dispatchers.IO) {
        engine.generateTodayLesson()
    }

    override suspend fun generateFocusedLesson(
        kind: FfiFocusedPracticeKind,
    ): FfiDailyLessonPlan? = withContext(Dispatchers.IO) {
        engine.generateFocusedLesson(kind)
    }

    override suspend fun generatePlacementCheck(): FfiDailyLessonPlan? = withContext(Dispatchers.IO) {
        engine.generatePlacementCheck()
    }

    override suspend fun loadItemReferenceAudio(
        cardId: Long,
        isSentence: Boolean,
        sliceStartMs: Float?,
        sliceEndMs: Float?,
        slow075x: Boolean,
    ): FfiDecodedAudioChunk = withContext(Dispatchers.IO) {
        engine.loadItemReferenceAudio(cardId, isSentence, sliceStartMs, sliceEndMs, slow075x)
    }

    override suspend fun loadExampleAudio(
        cardId: Long,
        useSentence: Boolean,
        slow075x: Boolean,
    ): FfiDecodedAudioChunk = withContext(Dispatchers.IO) {
        engine.loadExampleAudio(cardId, useSentence, slow075x)
    }

    override suspend fun recordListeningAnswer(
        cardId: Long,
        skillKey: String,
        correct: Boolean,
        isPlacement: Boolean,
    ): FfiDashboardSnapshot = withContext(Dispatchers.IO) {
        engine.recordListeningAnswer(cardId, skillKey, correct, isPlacement)
    }

    override suspend fun evaluateSpeakingTake(
        cardId: Long,
        isSentence: Boolean,
        sliceStartMs: Float?,
        sliceEndMs: Float?,
        userPcm16kHz: List<Float>,
        isWarmup: Boolean,
        skillKey: String,
        includeAbReplay: Boolean,
    ): FfiSpeakingEvaluation = withContext(Dispatchers.IO) {
        engine.evaluateSpeakingTake(
            cardId,
            isSentence,
            sliceStartMs,
            sliceEndMs,
            userPcm16kHz,
            isWarmup,
            skillKey,
            includeAbReplay,
        )
    }

    override suspend fun completeDailyLesson(
        minutesSpent: UInt,
        isPlacementCheck: Boolean,
        placementPassed: Boolean,
    ): FfiDashboardSnapshot = withContext(Dispatchers.IO) {
        engine.completeDailyLesson(minutesSpent, isPlacementCheck, placementPassed)
    }

    override suspend fun listMicroLessons(): List<FfiMicroLesson> = withContext(Dispatchers.IO) {
        engine.listMicroLessons()
    }

    override suspend fun listMoraChart(category: FfiMoraChartCategory?): List<FfiMoraChartEntry> =
        withContext(Dispatchers.IO) {
            engine.listMoraChart(category)
        }

    override suspend fun findDeckExamplesForLesson(
        lessonId: String,
        limit: UInt,
    ): List<FfiDeckAudioExample> = withContext(Dispatchers.IO) {
        engine.findDeckExamplesForLesson(lessonId, limit)
    }

    override suspend fun findDeckExamplesForMora(
        kana: String,
        limit: UInt,
    ): List<FfiDeckAudioExample> = withContext(Dispatchers.IO) {
        engine.findDeckExamplesForMora(kana, limit)
    }

    override suspend fun getSettings(): FfiAppSettings = withContext(Dispatchers.IO) {
        engine.getSettings()
    }

    override suspend fun updateSettings(updated: FfiAppSettings): FfiAppSettings =
        withContext(Dispatchers.IO) {
            engine.updateSettings(updated)
        }

    override suspend fun resetProgress(): FfiDashboardSnapshot = withContext(Dispatchers.IO) {
        engine.resetProgress()
    }

    override suspend fun factoryReset(deleteModels: Boolean) = withContext(Dispatchers.IO) {
        engine.factoryReset(deleteModels)
    }

    override suspend fun exportProgressJson(outputPath: String): String =
        withContext(Dispatchers.IO) {
            engine.exportProgressJson(outputPath)
        }

    override suspend fun exportProgressCsv(outputDir: String): List<String> =
        withContext(Dispatchers.IO) {
            engine.exportProgressCsv(outputDir)
        }

    override suspend fun getPairedHost(): FfiPairedHostInfo? = withContext(Dispatchers.IO) {
        engine.getPairedHost()
    }

    override suspend fun pairWithQrJson(qrJson: String, deviceName: String): FfiPairedHostInfo =
        withContext(Dispatchers.IO) {
            engine.pairWithQrJson(qrJson, deviceName)
        }

    override suspend fun pairManual(
        host: String,
        port: UShort,
        token: String,
        deviceName: String,
    ): FfiPairedHostInfo = withContext(Dispatchers.IO) {
        engine.pairManual(host, port, token, deviceName)
    }

    override suspend fun unpairHost() = withContext(Dispatchers.IO) {
        engine.unpairHost()
    }

    override suspend fun syncWithHost(): FfiSyncSummary = withContext(Dispatchers.IO) {
        engine.syncWithHost()
    }
}
