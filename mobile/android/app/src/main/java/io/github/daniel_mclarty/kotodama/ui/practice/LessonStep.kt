// SPDX-License-Identifier: MPL-2.0

package io.github.daniel_mclarty.kotodama.ui.practice

import io.github.daniel_mclarty.kotodama.ui.components.PitchContourTimingMode
import uniffi.kotodama_ffi.FfiDashboardSnapshot
import uniffi.kotodama_ffi.FfiLessonBlock
import uniffi.kotodama_ffi.FfiLessonBlockKind
import uniffi.kotodama_ffi.FfiLessonItem
import uniffi.kotodama_ffi.FfiMicLevelSnapshot
import uniffi.kotodama_ffi.FfiSpeakingEvaluation

data class LessonProgressItem(
    val block: FfiLessonBlock,
    val item: FfiLessonItem,
    val blockIndex: Int,
    val itemIndexInBlock: Int,
)

data class LessonCompleteSummary(
    val title: String,
    val listeningCorrect: Int,
    val listeningTotal: Int,
    val speakingScores: List<Float>,
    val isPlacementCheck: Boolean,
    val placementPassed: Boolean,
    val updatedDashboard: FfiDashboardSnapshot?,
) {
    val averageSpeakingScore: Float?
        get() = if (speakingScores.isEmpty()) null else speakingScores.average().toFloat()
}

/**
 * Strict Practice step state machine.
 * Microphone recording fields and controls exist ONLY on [SpeakingWarmup] and [SpeakingDrill].
 */
sealed interface LessonStep {
    val isMicPermitted: Boolean
        get() = this is SpeakingWarmup || this is SpeakingDrill

    data class Teaching(
        val entry: LessonProgressItem,
        val isPlayingAudio: Boolean = false,
        val playbackSlow: Boolean = false,
    ) : LessonStep

    data class ListeningQuiz(
        val entry: LessonProgressItem,
        val selectedOptionIndex: Int? = null,
        val isPlayingAudio: Boolean = false,
        val playbackSlow: Boolean = false,
    ) : LessonStep

    data class SpeakingWarmup(
        val entry: LessonProgressItem,
        val isRecording: Boolean = false,
        val isEvaluating: Boolean = false,
        val micLevel: FfiMicLevelSnapshot = emptyMicLevel(),
        val evaluation: FfiSpeakingEvaluation? = null,
        val timingMode: PitchContourTimingMode = PitchContourTimingMode.ACTUAL_TIMING,
        val selectedMoraIndex: Int? = null,
        val textRevealed: Boolean = true,
        val isPlayingAudio: Boolean = false,
        val playbackSlow: Boolean = false,
    ) : LessonStep

    data class SpeakingDrill(
        val entry: LessonProgressItem,
        val isRecording: Boolean = false,
        val isEvaluating: Boolean = false,
        val micLevel: FfiMicLevelSnapshot = emptyMicLevel(),
        val evaluation: FfiSpeakingEvaluation? = null,
        val timingMode: PitchContourTimingMode = PitchContourTimingMode.ACTUAL_TIMING,
        val selectedMoraIndex: Int? = null,
        val textRevealed: Boolean = true,
        val isPlayingAudio: Boolean = false,
        val playbackSlow: Boolean = false,
    ) : LessonStep

    data class LessonComplete(
        val summary: LessonCompleteSummary,
    ) : LessonStep
}

sealed interface PracticePhase {
    data object Lobby : PracticePhase
    data class InLesson(
        val lessonTitle: String,
        val currentIndex: Int,
        val totalItems: Int,
        val step: LessonStep,
    ) : PracticePhase
}

fun buildStepForItem(
    entry: LessonProgressItem,
    blindMode: Boolean,
    playbackSlow: Boolean,
): LessonStep = when (entry.block.kind) {
    FfiLessonBlockKind.LESSON_GUIDE -> LessonStep.Teaching(
        entry = entry,
        playbackSlow = playbackSlow,
    )
    FfiLessonBlockKind.LISTENING_PRACTICE -> LessonStep.ListeningQuiz(
        entry = entry,
        playbackSlow = playbackSlow,
    )
    FfiLessonBlockKind.SPEAKING_WARMUP -> LessonStep.SpeakingWarmup(
        entry = entry,
        textRevealed = !blindMode,
        playbackSlow = playbackSlow,
    )
    FfiLessonBlockKind.WORD_SPEAKING,
    FfiLessonBlockKind.SENTENCE_SHADOWING -> LessonStep.SpeakingDrill(
        entry = entry,
        textRevealed = !blindMode,
        playbackSlow = playbackSlow,
    )
}

fun emptyMicLevel(): FfiMicLevelSnapshot = FfiMicLevelSnapshot(
    rms = 0f,
    peak = 0f,
    meterRatio = 0f,
    speechDetected = false,
    clipping = false,
    dbFs = -60f,
)
