// SPDX-License-Identifier: MPL-2.0

package io.github.daniel_mclarty.kotodama.ui.practice

import io.github.daniel_mclarty.kotodama.audio.RecordedMicTake
import io.github.daniel_mclarty.kotodama.data.KotodamaRepository
import io.github.daniel_mclarty.kotodama.ui.components.PitchContourTimingMode
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import uniffi.kotodama_ffi.FfiAppSettings
import uniffi.kotodama_ffi.FfiDailyLessonPlan
import uniffi.kotodama_ffi.FfiDashboardSnapshot
import uniffi.kotodama_ffi.FfiDecodedAudioChunk
import uniffi.kotodama_ffi.FfiFocusedPracticeKind

interface AudioHardwareBridge {
    val micLevel: StateFlow<FfiMicLevelSnapshotWrapper>
    suspend fun playChunk(chunk: FfiDecodedAudioChunk)
    fun stopPlayback()
    suspend fun recordUtterance(
        inputGain: Float,
        vadRmsThreshold: Float,
        vadSilenceMs: Long,
        autoStopOnSilence: Boolean,
    ): RecordedMicTake
    fun stopRecording()
}

data class FfiMicLevelSnapshotWrapper(
    val value: uniffi.kotodama_ffi.FfiMicLevelSnapshot,
)

class PracticeController(
    private val repository: KotodamaRepository,
    private val audioBridge: AudioHardwareBridge,
    private val scope: CoroutineScope,
    private val onDashboardUpdated: (FfiDashboardSnapshot) -> Unit,
    private val onError: (String) -> Unit,
) {
    private val _phase = MutableStateFlow<PracticePhase>(PracticePhase.Lobby)
    val phase: StateFlow<PracticePhase> = _phase.asStateFlow()

    private var queue: List<LessonProgressItem> = emptyList()
    private var lessonTitle: String = ""
    private var isPlacementCheck: Boolean = false
    private var isDailyLesson: Boolean = false
    private var startedAtMs: Long = 0L
    private var listeningCorrect: Int = 0
    private var listeningTotal: Int = 0
    private var speakingScores: MutableList<Float> = mutableListOf()
    private var recordedItemIndices: MutableSet<Int> = mutableSetOf()
    private var playbackJob: Job? = null
    private var recordJob: Job? = null
    private var micCollectorJob: Job? = null

    fun beginPlan(
        plan: FfiDailyLessonPlan,
        title: String,
        settings: FfiAppSettings,
        dailyLesson: Boolean,
        placementCheck: Boolean,
    ) {
        stopAllAudio()
        val items = plan.blocks.flatMapIndexed { blockIdx, block ->
            block.items.mapIndexed { itemIdx, item ->
                LessonProgressItem(
                    block = block,
                    item = item,
                    blockIndex = blockIdx,
                    itemIndexInBlock = itemIdx,
                )
            }
        }
        if (items.isEmpty()) {
            onError("No practice recordings are available in your active deck yet.")
            return
        }
        queue = items
        lessonTitle = title
        isDailyLesson = dailyLesson
        isPlacementCheck = placementCheck
        startedAtMs = System.currentTimeMillis()
        listeningCorrect = 0
        listeningTotal = 0
        speakingScores = mutableListOf()
        recordedItemIndices = mutableSetOf()

        val firstStep = buildStepForItem(
            entry = items.first(),
            blindMode = settings.blindMode,
            playbackSlow = settings.playbackSlowDefault,
        )
        _phase.value = PracticePhase.InLesson(
            lessonTitle = title,
            currentIndex = 0,
            totalItems = items.size,
            step = firstStep,
        )
    }

    fun exitToLobby() {
        stopAllAudio()
        queue = emptyList()
        _phase.value = PracticePhase.Lobby
    }

    fun playReference(settings: FfiAppSettings) {
        val current = _phase.value as? PracticePhase.InLesson ?: return
        val entry = stepEntry(current.step) ?: return
        val slow = stepPlaybackSlow(current.step)

        stopAllAudio()
        updateStep(setPlaying(current.step, true))

        playbackJob = scope.launch {
            runCatching {
                val chunk = repository.loadItemReferenceAudio(
                    cardId = entry.item.cardId,
                    isSentence = entry.item.isSentenceClip,
                    sliceStartMs = entry.item.sliceStartMs,
                    sliceEndMs = entry.item.sliceEndMs,
                    slow075x = slow,
                )
                audioBridge.playChunk(chunk)
            }.onFailure { err ->
                onError(err.message ?: "Could not play reference audio.")
            }
            (_phase.value as? PracticePhase.InLesson)?.let { latest ->
                updateStep(setPlaying(latest.step, false))
            }
        }
    }

    fun togglePlaybackSpeed() {
        val current = _phase.value as? PracticePhase.InLesson ?: return
        val updated = when (val s = current.step) {
            is LessonStep.Teaching -> s.copy(playbackSlow = !s.playbackSlow)
            is LessonStep.ListeningQuiz -> s.copy(playbackSlow = !s.playbackSlow)
            is LessonStep.SpeakingWarmup -> s.copy(playbackSlow = !s.playbackSlow)
            is LessonStep.SpeakingDrill -> s.copy(playbackSlow = !s.playbackSlow)
            is LessonStep.LessonComplete -> s
        }
        updateStep(updated)
    }

    fun selectListeningOption(optionIndex: Int) {
        val current = _phase.value as? PracticePhase.InLesson ?: return
        val quiz = current.step as? LessonStep.ListeningQuiz ?: return
        if (quiz.selectedOptionIndex != null) return
        val question = quiz.entry.item.perception ?: return
        val chosen = question.options.getOrNull(optionIndex) ?: return

        updateStep(quiz.copy(selectedOptionIndex = optionIndex))
        listeningTotal += 1
        if (chosen.isCorrect) listeningCorrect += 1

        scope.launch {
            runCatching {
                repository.recordListeningAnswer(
                    cardId = question.cardId,
                    skillKey = question.targetSkillKey,
                    correct = chosen.isCorrect,
                    isPlacement = isPlacementCheck,
                )
            }.onSuccess(onDashboardUpdated)
                .onFailure { err -> onError(err.message ?: "Could not save listening answer.") }
        }
    }

    /**
     * Starts microphone recording ONLY when the active step is [LessonStep.SpeakingWarmup] or
     * [LessonStep.SpeakingDrill]. Any call during Teaching, Listening, or Complete is rejected.
     */
    fun toggleRecording(settings: FfiAppSettings) {
        val current = _phase.value as? PracticePhase.InLesson ?: return
        if (!current.step.isMicPermitted) {
            stopRecordingOnly()
            return
        }

        val isAlreadyRecording = when (val s = current.step) {
            is LessonStep.SpeakingWarmup -> s.isRecording
            is LessonStep.SpeakingDrill -> s.isRecording
            else -> false
        }
        if (isAlreadyRecording) {
            audioBridge.stopRecording()
            return
        }

        val entry = stepEntry(current.step) ?: return
        val isWarmup = current.step is LessonStep.SpeakingWarmup
        stopAllAudio()

        updateStep(
            when (val s = current.step) {
                is LessonStep.SpeakingWarmup -> s.copy(isRecording = true, textRevealed = true)
                is LessonStep.SpeakingDrill -> s.copy(isRecording = true, textRevealed = true)
                else -> return
            },
        )

        micCollectorJob = scope.launch {
            audioBridge.micLevel.collect { snap ->
                val active = (_phase.value as? PracticePhase.InLesson)?.step ?: return@collect
                if (!active.isMicPermitted) return@collect
                updateStep(
                    when (active) {
                        is LessonStep.SpeakingWarmup -> if (active.isRecording) active.copy(micLevel = snap.value) else active
                        is LessonStep.SpeakingDrill -> if (active.isRecording) active.copy(micLevel = snap.value) else active
                        else -> active
                    },
                )
            }
        }

        recordJob = scope.launch {
            val takeResult = runCatching {
                audioBridge.recordUtterance(
                    inputGain = settings.micInputGain,
                    vadRmsThreshold = settings.vadRmsThreshold,
                    vadSilenceMs = settings.vadSilenceMs.toLong(),
                    autoStopOnSilence = true,
                )
            }
            micCollectorJob?.cancel()
            micCollectorJob = null

            val latest = (_phase.value as? PracticePhase.InLesson) ?: return@launch
            if (!latest.step.isMicPermitted) return@launch

            val take = takeResult.getOrElse { err ->
                updateStep(clearRecordingState(latest.step, evaluating = false))
                onError(err.message ?: "Microphone recording failed.")
                return@launch
            }

            if (!take.speechDetected || take.samples16kHz.isEmpty()) {
                updateStep(clearRecordingState(latest.step, evaluating = false))
                onError("Couldn't hear speech — try speaking a little louder.")
                return@launch
            }

            updateStep(clearRecordingState(latest.step, evaluating = true))

            val evalResult = runCatching {
                repository.evaluateSpeakingTake(
                    cardId = entry.item.cardId,
                    isSentence = entry.item.isSentenceClip,
                    sliceStartMs = entry.item.sliceStartMs,
                    sliceEndMs = entry.item.sliceEndMs,
                    userPcm16kHz = take.samples16kHz,
                    isWarmup = isWarmup,
                    skillKey = entry.item.skillKey,
                    includeAbReplay = true,
                )
            }

            val afterEvalPhase = (_phase.value as? PracticePhase.InLesson) ?: return@launch
            if (!afterEvalPhase.step.isMicPermitted) return@launch

            evalResult.onSuccess { eval ->
                if (!isWarmup && recordedItemIndices.add(afterEvalPhase.currentIndex)) {
                    speakingScores.add(eval.combinedScorePercent)
                }
                val firstMoraIdx = if (eval.moraResults.isNotEmpty()) 0 else null
                updateStep(
                    when (val s = afterEvalPhase.step) {
                        is LessonStep.SpeakingWarmup -> s.copy(
                            isRecording = false,
                            isEvaluating = false,
                            micLevel = emptyMicLevel(),
                            evaluation = eval,
                            selectedMoraIndex = firstMoraIdx,
                        )
                        is LessonStep.SpeakingDrill -> s.copy(
                            isRecording = false,
                            isEvaluating = false,
                            micLevel = emptyMicLevel(),
                            evaluation = eval,
                            selectedMoraIndex = firstMoraIdx,
                        )
                        else -> s
                    },
                )
                if (!isWarmup) {
                    runCatching { repository.getDashboardSnapshot() }
                        .onSuccess(onDashboardUpdated)
                }
                val ab = eval.abReplayAudio
                if (!eval.passed && settings.autoPlayAbOnMiss && ab != null) {
                    playAbComparison(ab)
                }
            }.onFailure { err ->
                updateStep(clearRecordingState(afterEvalPhase.step, evaluating = false))
                onError(err.message ?: "Could not evaluate your recording.")
            }
        }
    }

    fun playAbReplay() {
        val current = _phase.value as? PracticePhase.InLesson ?: return
        val ab = when (val s = current.step) {
            is LessonStep.SpeakingWarmup -> s.evaluation?.abReplayAudio
            is LessonStep.SpeakingDrill -> s.evaluation?.abReplayAudio
            else -> null
        } ?: return
        playAbComparison(ab)
    }

    private fun playAbComparison(chunk: FfiDecodedAudioChunk) {
        val current = _phase.value as? PracticePhase.InLesson ?: return
        stopPlaybackOnly()
        updateStep(setPlaying(current.step, true))
        playbackJob = scope.launch {
            runCatching { audioBridge.playChunk(chunk) }
                .onFailure { err -> onError(err.message ?: "Comparison playback failed.") }
            (_phase.value as? PracticePhase.InLesson)?.let { latest ->
                updateStep(setPlaying(latest.step, false))
            }
        }
    }

    fun selectTimingMode(mode: PitchContourTimingMode) {
        val current = _phase.value as? PracticePhase.InLesson ?: return
        updateStep(
            when (val s = current.step) {
                is LessonStep.SpeakingWarmup -> s.copy(timingMode = mode)
                is LessonStep.SpeakingDrill -> s.copy(timingMode = mode)
                else -> s
            },
        )
    }

    fun selectMora(index: Int) {
        val current = _phase.value as? PracticePhase.InLesson ?: return
        updateStep(
            when (val s = current.step) {
                is LessonStep.SpeakingWarmup -> s.copy(selectedMoraIndex = index)
                is LessonStep.SpeakingDrill -> s.copy(selectedMoraIndex = index)
                else -> s
            },
        )
    }

    fun revealText() {
        val current = _phase.value as? PracticePhase.InLesson ?: return
        updateStep(
            when (val s = current.step) {
                is LessonStep.SpeakingWarmup -> s.copy(textRevealed = true)
                is LessonStep.SpeakingDrill -> s.copy(textRevealed = true)
                else -> s
            },
        )
    }

    fun advanceStep(settings: FfiAppSettings) {
        val current = _phase.value as? PracticePhase.InLesson ?: return
        stopAllAudio()

        val nextIdx = current.currentIndex + 1
        if (nextIdx < queue.size) {
            val nextEntry = queue[nextIdx]
            _phase.value = PracticePhase.InLesson(
                lessonTitle = lessonTitle,
                currentIndex = nextIdx,
                totalItems = queue.size,
                step = buildStepForItem(
                    entry = nextEntry,
                    blindMode = settings.blindMode,
                    playbackSlow = settings.playbackSlowDefault,
                ),
            )
            return
        }

        val minutes = ((System.currentTimeMillis() - startedAtMs) / 60_000L).toInt().coerceAtLeast(0).toUInt()
        val placementPassed = isPlacementCheck && listeningCorrect >= 3
        val initialSummary = LessonCompleteSummary(
            title = lessonTitle,
            listeningCorrect = listeningCorrect,
            listeningTotal = listeningTotal,
            speakingScores = speakingScores.toList(),
            isPlacementCheck = isPlacementCheck,
            placementPassed = placementPassed,
            updatedDashboard = null,
        )
        _phase.value = PracticePhase.InLesson(
            lessonTitle = lessonTitle,
            currentIndex = queue.size,
            totalItems = queue.size,
            step = LessonStep.LessonComplete(initialSummary),
        )

        if (isDailyLesson || isPlacementCheck) {
            scope.launch {
                runCatching {
                    repository.completeDailyLesson(
                        minutesSpent = minutes,
                        isPlacementCheck = isPlacementCheck,
                        placementPassed = placementPassed,
                    )
                }.onSuccess { dash ->
                    onDashboardUpdated(dash)
                    val latest = _phase.value as? PracticePhase.InLesson
                    val complete = latest?.step as? LessonStep.LessonComplete
                    if (complete != null) {
                        _phase.value = latest.copy(
                            step = complete.copy(summary = complete.summary.copy(updatedDashboard = dash)),
                        )
                    }
                }.onFailure { err ->
                    onError(err.message ?: "Could not save lesson summary.")
                }
            }
        }
    }

    fun stopAllAudio() {
        stopPlaybackOnly()
        stopRecordingOnly()
    }

    private fun stopPlaybackOnly() {
        playbackJob?.cancel()
        playbackJob = null
        audioBridge.stopPlayback()
    }

    private fun stopRecordingOnly() {
        micCollectorJob?.cancel()
        micCollectorJob = null
        recordJob?.cancel()
        recordJob = null
        audioBridge.stopRecording()
    }

    private fun updateStep(step: LessonStep) {
        val current = _phase.value as? PracticePhase.InLesson ?: return
        _phase.value = current.copy(step = step)
    }

    private fun stepEntry(step: LessonStep): LessonProgressItem? = when (step) {
        is LessonStep.Teaching -> step.entry
        is LessonStep.ListeningQuiz -> step.entry
        is LessonStep.SpeakingWarmup -> step.entry
        is LessonStep.SpeakingDrill -> step.entry
        is LessonStep.LessonComplete -> null
    }

    private fun stepPlaybackSlow(step: LessonStep): Boolean = when (step) {
        is LessonStep.Teaching -> step.playbackSlow
        is LessonStep.ListeningQuiz -> step.playbackSlow
        is LessonStep.SpeakingWarmup -> step.playbackSlow
        is LessonStep.SpeakingDrill -> step.playbackSlow
        is LessonStep.LessonComplete -> false
    }

    private fun setPlaying(step: LessonStep, playing: Boolean): LessonStep = when (step) {
        is LessonStep.Teaching -> step.copy(isPlayingAudio = playing)
        is LessonStep.ListeningQuiz -> step.copy(isPlayingAudio = playing)
        is LessonStep.SpeakingWarmup -> step.copy(isPlayingAudio = playing)
        is LessonStep.SpeakingDrill -> step.copy(isPlayingAudio = playing)
        is LessonStep.LessonComplete -> step
    }

    private fun clearRecordingState(step: LessonStep, evaluating: Boolean): LessonStep = when (step) {
        is LessonStep.SpeakingWarmup -> step.copy(
            isRecording = false,
            isEvaluating = evaluating,
            micLevel = emptyMicLevel(),
        )
        is LessonStep.SpeakingDrill -> step.copy(
            isRecording = false,
            isEvaluating = evaluating,
            micLevel = emptyMicLevel(),
        )
        else -> step
    }
}

fun focusedPracticeTitle(kind: FfiFocusedPracticeKind): String = when (kind) {
    FfiFocusedPracticeKind.PITCH_LISTENING -> "Pitch Listening"
    FfiFocusedPracticeKind.PITCH_ACCENT -> "Pitch Accent"
    FfiFocusedPracticeKind.MORA_RHYTHM -> "Mora Rhythm"
    FfiFocusedPracticeKind.SENTENCE_SHADOWING -> "Sentence Shadowing"
    FfiFocusedPracticeKind.WEAKEST_KANA -> "Weakest Kana"
}

fun focusedPracticeSubtitle(kind: FfiFocusedPracticeKind): String = when (kind) {
    FfiFocusedPracticeKind.PITCH_LISTENING -> "Contrast pitch patterns by ear"
    FfiFocusedPracticeKind.PITCH_ACCENT -> "Speak words across all pitch patterns"
    FfiFocusedPracticeKind.MORA_RHYTHM -> "Drill っ, long vowels, and tricky beats"
    FfiFocusedPracticeKind.SENTENCE_SHADOWING -> "Shadow sentences at your length"
    FfiFocusedPracticeKind.WEAKEST_KANA -> "Target your lowest-scoring sounds"
}
