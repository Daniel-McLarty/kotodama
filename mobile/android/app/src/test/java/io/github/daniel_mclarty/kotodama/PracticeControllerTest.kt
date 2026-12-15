// SPDX-License-Identifier: MPL-2.0

package io.github.daniel_mclarty.kotodama

import io.github.daniel_mclarty.kotodama.data.KotodamaRepository
import io.github.daniel_mclarty.kotodama.ui.components.PitchContourTimingMode
import io.github.daniel_mclarty.kotodama.ui.practice.LessonStep
import io.github.daniel_mclarty.kotodama.ui.practice.PracticeController
import io.github.daniel_mclarty.kotodama.ui.practice.PracticePhase
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.kotodama_ffi.FfiActiveDeckSummary
import uniffi.kotodama_ffi.FfiAppSettings
import uniffi.kotodama_ffi.FfiContourSeries
import uniffi.kotodama_ffi.FfiDailyLessonPlan
import uniffi.kotodama_ffi.FfiDashboardSnapshot
import uniffi.kotodama_ffi.FfiDeckAudioExample
import uniffi.kotodama_ffi.FfiDecodedAudioChunk
import uniffi.kotodama_ffi.FfiFocusedPracticeKind
import uniffi.kotodama_ffi.FfiLearningStage
import uniffi.kotodama_ffi.FfiLessonBlock
import uniffi.kotodama_ffi.FfiLessonBlockKind
import uniffi.kotodama_ffi.FfiLessonGradingState
import uniffi.kotodama_ffi.FfiLessonItem
import uniffi.kotodama_ffi.FfiMicroLesson
import uniffi.kotodama_ffi.FfiModelStatus
import uniffi.kotodama_ffi.FfiMoraChartCategory
import uniffi.kotodama_ffi.FfiMoraChartEntry
import uniffi.kotodama_ffi.FfiPairedHostInfo
import uniffi.kotodama_ffi.FfiPerceptionOption
import uniffi.kotodama_ffi.FfiPerceptionQuestion
import uniffi.kotodama_ffi.FfiPitchMoraCell
import uniffi.kotodama_ffi.FfiPitchPatternKind
import uniffi.kotodama_ffi.FfiSpeakingEvaluation
import uniffi.kotodama_ffi.FfiSyncSummary

@OptIn(ExperimentalCoroutinesApi::class)
class PracticeControllerTest {
    @Test
    fun fullLessonFlowEvaluatesSpeakingTogglesTimingAndTriggersAbOnMiss() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val scope = TestScope(dispatcher)
        val fakeRepo = FakeKotodamaRepository(nextEvalPassed = false)
        val fakeAudio = CountingAudioBridge()
        val settings = sampleSettings()
        var dashboardUpdates = 0

        val controller = PracticeController(
            repository = fakeRepo,
            audioBridge = fakeAudio,
            scope = scope,
            onDashboardUpdated = { dashboardUpdates += 1 },
            onError = { err -> throw AssertionError("Unexpected error: $err") },
        )

        val listeningItem = sampleItem(2L).copy(
            perception = FfiPerceptionQuestion(
                cardId = 2L,
                word = "朝日",
                kana = "あさひ",
                isParticlePhrase = false,
                correctPattern = FfiPitchPatternKind.ATAMADAKA,
                options = listOf(
                    FfiPerceptionOption(
                        index = 0u,
                        label = "Atamadaka",
                        moraSpecs = listOf(FfiPitchMoraCell("あ", true, true)),
                        isCorrect = true,
                    ),
                    FfiPerceptionOption(
                        index = 1u,
                        label = "Flat",
                        moraSpecs = listOf(FfiPitchMoraCell("あ", false, false)),
                        isCorrect = false,
                    ),
                ),
                targetSkillKey = "perception.atamadaka",
                highlightedPhrase = null,
                sentenceContext = null,
            ),
        )

        val plan = FfiDailyLessonPlan(
            dateIso = "2026-12-15",
            focusLabel = "Atamadaka",
            productionUnlocked = true,
            sentenceLengthCeiling = 8u,
            blocks = listOf(
                FfiLessonBlock(
                    kind = FfiLessonBlockKind.LISTENING_PRACTICE,
                    title = "Listening",
                    subtitle = "Pick the pattern",
                    gradingState = FfiLessonGradingState.GRADED,
                    microLessonId = null,
                    items = listOf(listeningItem),
                ),
                sampleBlock(FfiLessonBlockKind.WORD_SPEAKING, FfiLessonGradingState.GRADED),
            ),
        )

        controller.beginPlan(plan, "Today's Lesson", settings, dailyLesson = true, placementCheck = false)
        controller.selectListeningOption(0)
        scope.advanceUntilIdle()
        assertEquals(1, fakeRepo.listeningCalls)

        controller.advanceStep(settings)
        controller.toggleRecording(settings)
        scope.advanceUntilIdle()

        val speaking = (controller.phase.value as PracticePhase.InLesson).step as LessonStep.SpeakingDrill
        assertNotNull(speaking.evaluation)
        // Missed take with autoPlayAbOnMiss = true automatically plays Native -> Your Take.
        assertEquals(1, fakeAudio.playedChunks.size)

        controller.selectTimingMode(PitchContourTimingMode.ALIGNED_TO_NATIVE)
        val afterToggle = (controller.phase.value as PracticePhase.InLesson).step as LessonStep.SpeakingDrill
        assertEquals(PitchContourTimingMode.ALIGNED_TO_NATIVE, afterToggle.timingMode)

        controller.advanceStep(settings)
        scope.advanceUntilIdle()
        val complete = (controller.phase.value as PracticePhase.InLesson).step as LessonStep.LessonComplete
        assertEquals(1, complete.summary.listeningCorrect)
        assertEquals(1, complete.summary.listeningTotal)
        assertEquals(1, complete.summary.speakingScores.size)
        assertTrue(dashboardUpdates >= 2)
    }
}

class FakeKotodamaRepository(
    private val nextEvalPassed: Boolean = true,
) : KotodamaRepository {
    var listeningCalls = 0

    override suspend fun modelStatus(): FfiModelStatus = FfiModelStatus.NotDownloaded
    override suspend fun preloadPhonemeModel(): Boolean = false
    override suspend fun ensurePhonemeModel(onProgress: (String, Long, Long) -> Unit): FfiModelStatus =
        FfiModelStatus.NotDownloaded

    override suspend fun getDashboardSnapshot(): FfiDashboardSnapshot = sampleDashboard()
    override suspend fun getActiveDeckSummary(): FfiActiveDeckSummary? = null
    override suspend fun generateTodayLesson(): FfiDailyLessonPlan? = null
    override suspend fun generateFocusedLesson(kind: FfiFocusedPracticeKind): FfiDailyLessonPlan? = null
    override suspend fun generatePlacementCheck(): FfiDailyLessonPlan? = null

    override suspend fun loadItemReferenceAudio(
        cardId: Long,
        isSentence: Boolean,
        sliceStartMs: Float?,
        sliceEndMs: Float?,
        slow075x: Boolean,
    ): FfiDecodedAudioChunk = FfiDecodedAudioChunk(List(1600) { 0.1f }, 16_000u, 100u)

    override suspend fun loadExampleAudio(
        cardId: Long,
        useSentence: Boolean,
        slow075x: Boolean,
    ): FfiDecodedAudioChunk = FfiDecodedAudioChunk(List(1600) { 0.1f }, 16_000u, 100u)

    override suspend fun recordListeningAnswer(
        cardId: Long,
        skillKey: String,
        correct: Boolean,
        isPlacement: Boolean,
    ): FfiDashboardSnapshot {
        listeningCalls += 1
        return sampleDashboard()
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
    ): FfiSpeakingEvaluation = FfiSpeakingEvaluation(
        combinedScorePercent = if (nextEvalPassed) 88f else 54f,
        moraAccuracyPercent = if (nextEvalPassed) 90f else 60f,
        pitchAccuracyPercent = if (nextEvalPassed) 86f else 48f,
        pitchErrorPercent = if (nextEvalPassed) 14f else 52f,
        passed = nextEvalPassed,
        moraResults = emptyList(),
        loudnessWarning = null,
        coachingTips = emptyList(),
        pitchFeedbackSummary = null,
        actualTimingContour = FfiContourSeries(listOf(0f, 3f), listOf(0f, -2f), -6f, 6f),
        alignedContour = FfiContourSeries(listOf(0f, 3f), listOf(0f, -2f), -6f, 6f),
        abReplayAudio = FfiDecodedAudioChunk(List(3200) { 0.05f }, 16_000u, 200u),
    )

    override suspend fun completeDailyLesson(
        minutesSpent: UInt,
        isPlacementCheck: Boolean,
        placementPassed: Boolean,
    ): FfiDashboardSnapshot = sampleDashboard()

    override suspend fun listMicroLessons(): List<FfiMicroLesson> = emptyList()
    override suspend fun listMoraChart(category: FfiMoraChartCategory?): List<FfiMoraChartEntry> = emptyList()
    override suspend fun findDeckExamplesForLesson(lessonId: String, limit: UInt): List<FfiDeckAudioExample> =
        emptyList()

    override suspend fun findDeckExamplesForMora(kana: String, limit: UInt): List<FfiDeckAudioExample> =
        emptyList()

    override suspend fun getSettings(): FfiAppSettings = sampleSettings()
    override suspend fun updateSettings(updated: FfiAppSettings): FfiAppSettings = updated
    override suspend fun resetProgress(): FfiDashboardSnapshot = sampleDashboard()
    override suspend fun factoryReset(deleteModels: Boolean) {}
    override suspend fun exportProgressJson(outputPath: String): String = outputPath
    override suspend fun exportProgressCsv(outputDir: String): List<String> = emptyList()
    override suspend fun getPairedHost(): FfiPairedHostInfo? = null
    override suspend fun pairWithQrJson(qrJson: String, deviceName: String): FfiPairedHostInfo =
        error("unused")

    override suspend fun pairManual(
        host: String,
        port: UShort,
        token: String,
        deviceName: String,
    ): FfiPairedHostInfo = error("unused")

    override suspend fun unpairHost() {}
    override suspend fun syncWithHost(): FfiSyncSummary = error("unused")

    private fun sampleDashboard(): FfiDashboardSnapshot = FfiDashboardSnapshot(
        currentStreakDays = 1u,
        longestStreakDays = 1u,
        lessonsCompletedToday = 1u,
        dailyGoalLessons = 1u,
        streakLabel = "1 day",
        todayProgressLabel = "1 lesson today",
        currentStage = FfiLearningStage.WORD_PRONUNCIATION,
        stageUnlockHint = "Keep going!",
        productionUnlocked = true,
        placementTestedOut = false,
        perceptionPassedItems = 100u,
        perceptionTotalAttempts = 110u,
        perceptionAccuracyPercent = 90.9f,
        sentenceLengthCeiling = 8u,
        skillBars = emptyList(),
        overallMoraAccuracyPercent = 85f,
        overallPitchAccuracyPercent = 82f,
        totalReviews = 1uL,
        accuracySeries = emptyList(),
        kanaMistakes = emptyList(),
    )
}
