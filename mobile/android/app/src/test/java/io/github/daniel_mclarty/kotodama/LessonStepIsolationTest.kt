// SPDX-License-Identifier: MPL-2.0

package io.github.daniel_mclarty.kotodama

import io.github.daniel_mclarty.kotodama.audio.RecordedMicTake
import io.github.daniel_mclarty.kotodama.ui.components.PitchContourTimingMode
import io.github.daniel_mclarty.kotodama.ui.practice.AudioHardwareBridge
import io.github.daniel_mclarty.kotodama.ui.practice.FfiMicLevelSnapshotWrapper
import io.github.daniel_mclarty.kotodama.ui.practice.LessonCompleteSummary
import io.github.daniel_mclarty.kotodama.ui.practice.LessonProgressItem
import io.github.daniel_mclarty.kotodama.ui.practice.LessonStep
import io.github.daniel_mclarty.kotodama.ui.practice.PracticeController
import io.github.daniel_mclarty.kotodama.ui.practice.PracticePhase
import io.github.daniel_mclarty.kotodama.ui.practice.emptyMicLevel
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.kotodama_ffi.FfiAppSettings
import uniffi.kotodama_ffi.FfiDailyLessonPlan
import uniffi.kotodama_ffi.FfiDecodedAudioChunk
import uniffi.kotodama_ffi.FfiLessonBlock
import uniffi.kotodama_ffi.FfiLessonBlockKind
import uniffi.kotodama_ffi.FfiLessonGradingState
import uniffi.kotodama_ffi.FfiLessonItem
import uniffi.kotodama_ffi.FfiThemeMode

@OptIn(ExperimentalCoroutinesApi::class)
class LessonStepIsolationTest {
    @Test
    fun micPermissionFlagExistsOnlyOnSpeakingSteps() {
        val dummyEntry = LessonProgressItem(
            block = sampleBlock(FfiLessonBlockKind.LESSON_GUIDE, FfiLessonGradingState.UNGRADED_GUIDE),
            item = sampleItem(1L),
            blockIndex = 0,
            itemIndexInBlock = 0,
        )

        assertFalse(LessonStep.Teaching(dummyEntry).isMicPermitted)
        assertFalse(LessonStep.ListeningQuiz(dummyEntry).isMicPermitted)
        assertTrue(LessonStep.SpeakingWarmup(dummyEntry).isMicPermitted)
        assertTrue(LessonStep.SpeakingDrill(dummyEntry).isMicPermitted)
        assertFalse(
            LessonStep.LessonComplete(
                LessonCompleteSummary(
                    title = "Done",
                    listeningCorrect = 0,
                    listeningTotal = 0,
                    speakingScores = emptyList(),
                    isPlacementCheck = false,
                    placementPassed = false,
                    updatedDashboard = null,
                ),
            ).isMicPermitted,
        )
    }

    @Test
    fun toggleRecordingIsRejectedDuringTeachingAndListeningAndStoppedOnAdvance() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val scope = TestScope(dispatcher)
        val fakeRepo = FakeKotodamaRepository()
        val fakeAudio = CountingAudioBridge()
        val settings = sampleSettings()

        val controller = PracticeController(
            repository = fakeRepo,
            audioBridge = fakeAudio,
            scope = scope,
            onDashboardUpdated = {},
            onError = {},
        )

        val plan = FfiDailyLessonPlan(
            dateIso = "2026-12-15",
            focusLabel = "Atamadaka",
            productionUnlocked = true,
            sentenceLengthCeiling = 8u,
            blocks = listOf(
                sampleBlock(FfiLessonBlockKind.LESSON_GUIDE, FfiLessonGradingState.UNGRADED_GUIDE),
                sampleBlock(FfiLessonBlockKind.LISTENING_PRACTICE, FfiLessonGradingState.GRADED),
                sampleBlock(FfiLessonBlockKind.WORD_SPEAKING, FfiLessonGradingState.GRADED),
            ),
        )

        controller.beginPlan(plan, "Today's Lesson", settings, dailyLesson = true, placementCheck = false)
        assertTrue((controller.phase.value as PracticePhase.InLesson).step is LessonStep.Teaching)

        // Attempt to record during Teaching -> must be ignored.
        controller.toggleRecording(settings)
        scope.advanceUntilIdle()
        assertEquals(0, fakeAudio.recordInvocations)

        // Advance to ListeningQuiz -> attempt to record -> must still be ignored.
        controller.advanceStep(settings)
        assertTrue((controller.phase.value as PracticePhase.InLesson).step is LessonStep.ListeningQuiz)
        controller.toggleRecording(settings)
        scope.advanceUntilIdle()
        assertEquals(0, fakeAudio.recordInvocations)

        // Advance to SpeakingDrill -> recording is now permitted.
        controller.advanceStep(settings)
        val step = (controller.phase.value as PracticePhase.InLesson).step as LessonStep.SpeakingDrill
        assertEquals(PitchContourTimingMode.ACTUAL_TIMING, step.timingMode)
        controller.toggleRecording(settings)
        scope.advanceUntilIdle()
        assertEquals(1, fakeAudio.recordInvocations)
    }
}

class CountingAudioBridge : AudioHardwareBridge {
    private val _mic = MutableStateFlow(FfiMicLevelSnapshotWrapper(emptyMicLevel()))
    override val micLevel: StateFlow<FfiMicLevelSnapshotWrapper> = _mic
    var recordInvocations = 0
    var playedChunks: MutableList<FfiDecodedAudioChunk> = mutableListOf()
    var stopRecordingCount = 0

    override suspend fun playChunk(chunk: FfiDecodedAudioChunk) {
        playedChunks.add(chunk)
    }

    override fun stopPlayback() {}

    override suspend fun recordUtterance(
        inputGain: Float,
        vadRmsThreshold: Float,
        vadSilenceMs: Long,
        autoStopOnSilence: Boolean,
    ): RecordedMicTake {
        recordInvocations += 1
        return RecordedMicTake(
            samples16kHz = List(1600) { 0.1f },
            speechDetected = true,
            autoStoppedBySilence = true,
        )
    }

    override fun stopRecording() {
        stopRecordingCount += 1
    }
}

fun sampleSettings(): FfiAppSettings = FfiAppSettings(
    themeMode = FfiThemeMode.SYSTEM,
    micInputGain = 1.0f,
    vadRmsThreshold = 0.025f,
    vadSilenceMs = 1000uL,
    autoPlayAbOnMiss = true,
    dailyGoalLessons = 1u,
    playbackSlowDefault = false,
    blindMode = false,
)

fun sampleItem(cardId: Long): FfiLessonItem = FfiLessonItem(
    cardId = cardId,
    deckName = "Core 2k",
    word = "朝日",
    kana = "あさひ",
    sentence = null,
    sentenceKana = null,
    isSentenceClip = false,
    skillKey = "production.atamadaka",
    teaching = null,
    perception = null,
    sliceStartMs = null,
    sliceEndMs = null,
    hasPhraseSlice = false,
    wordParticlePhrase = null,
    sentenceContext = null,
)

fun sampleBlock(kind: FfiLessonBlockKind, gradingState: FfiLessonGradingState): FfiLessonBlock =
    FfiLessonBlock(
        kind = kind,
        title = "Block",
        subtitle = "Subtitle",
        gradingState = gradingState,
        microLessonId = null,
        items = listOf(sampleItem(1L)),
    )
