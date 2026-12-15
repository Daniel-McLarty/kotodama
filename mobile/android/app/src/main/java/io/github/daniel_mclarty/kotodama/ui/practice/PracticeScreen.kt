// SPDX-License-Identifier: MPL-2.0

package io.github.daniel_mclarty.kotodama.ui.practice

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.VolumeUp
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Hearing
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Stop
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import io.github.daniel_mclarty.kotodama.ui.KotodamaUiState
import io.github.daniel_mclarty.kotodama.ui.components.MicLevelMeter
import io.github.daniel_mclarty.kotodama.ui.components.PitchContourGraph
import io.github.daniel_mclarty.kotodama.ui.components.PitchContourTimingMode
import io.github.daniel_mclarty.kotodama.ui.components.PitchShapeDiagram
import io.github.daniel_mclarty.kotodama.ui.theme.LocalKotodamaColors
import uniffi.kotodama_ffi.FfiFocusedPracticeKind
import uniffi.kotodama_ffi.FfiLearningStage
import uniffi.kotodama_ffi.FfiLessonGradingState
import uniffi.kotodama_ffi.FfiMoraResult

@Composable
fun PracticeScreen(
    uiState: KotodamaUiState,
    practicePhase: PracticePhase,
    onStartTodayLesson: () -> Unit,
    onStartFocused: (FfiFocusedPracticeKind) -> Unit,
    onStartPlacement: () -> Unit,
    onOpenSettingsSync: () -> Unit,
    onExitLesson: () -> Unit,
    onPlayReference: () -> Unit,
    onToggleSpeed: () -> Unit,
    onSelectListeningOption: (Int) -> Unit,
    onToggleRecord: () -> Unit,
    onPlayAbReplay: () -> Unit,
    onSelectTimingMode: (PitchContourTimingMode) -> Unit,
    onSelectMora: (Int) -> Unit,
    onRevealText: () -> Unit,
    onAdvanceStep: () -> Unit,
) {
    when (practicePhase) {
        is PracticePhase.Lobby -> PracticeLobby(
            uiState = uiState,
            onStartTodayLesson = onStartTodayLesson,
            onStartFocused = onStartFocused,
            onStartPlacement = onStartPlacement,
            onOpenSettingsSync = onOpenSettingsSync,
        )
        is PracticePhase.InLesson -> ActiveLessonView(
            uiState = uiState,
            lesson = practicePhase,
            onExitLesson = onExitLesson,
            onPlayReference = onPlayReference,
            onToggleSpeed = onToggleSpeed,
            onSelectListeningOption = onSelectListeningOption,
            onToggleRecord = onToggleRecord,
            onPlayAbReplay = onPlayAbReplay,
            onSelectTimingMode = onSelectTimingMode,
            onSelectMora = onSelectMora,
            onRevealText = onRevealText,
            onAdvanceStep = onAdvanceStep,
        )
    }
}

@Composable
private fun PracticeLobby(
    uiState: KotodamaUiState,
    onStartTodayLesson: () -> Unit,
    onStartFocused: (FfiFocusedPracticeKind) -> Unit,
    onStartPlacement: () -> Unit,
    onOpenSettingsSync: () -> Unit,
) {
    val colors = LocalKotodamaColors.current
    val dash = uiState.dashboard
    val scroll = rememberScrollState()

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(scroll)
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        if (uiState.activeDeck == null) {
            Card(
                colors = CardDefaults.cardColors(containerColor = colors.cardSurface),
                border = BorderStroke(1.dp, colors.border),
                shape = RoundedCornerShape(16.dp),
            ) {
                Column(
                    modifier = Modifier.padding(20.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Text(
                        text = "Connect Kotodama Desktop to Start",
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.SemiBold,
                        color = colors.textPrimary,
                    )
                    Text(
                        text = "Sync recordings from your deck over Local WiFi to unlock your daily pitch-listening, word-pronunciation, and sentence-shadowing lessons offline.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = colors.textMuted,
                    )
                    Button(
                        onClick = onOpenSettingsSync,
                        colors = ButtonDefaults.buttonColors(
                            containerColor = colors.coral,
                            contentColor = colors.primaryButtonText,
                        ),
                    ) {
                        Text("Open Local WiFi Sync")
                    }
                }
            }
            return
        }

        // 3-Stage Learning Path card
        val activeStage = dash?.currentStage ?: FfiLearningStage.PITCH_LISTENING
        Card(
            colors = CardDefaults.cardColors(containerColor = colors.cardSurface),
            border = BorderStroke(1.dp, colors.border),
            shape = RoundedCornerShape(16.dp),
        ) {
            Column(
                modifier = Modifier.padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Text(
                    text = "Learning Path",
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.SemiBold,
                    color = colors.textPrimary,
                )
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    StagePill(
                        number = "1",
                        label = "Pitch Listening",
                        selected = activeStage == FfiLearningStage.PITCH_LISTENING,
                        unlocked = true,
                        modifier = Modifier.weight(1f),
                    )
                    StagePill(
                        number = "2",
                        label = "Word Speaking",
                        selected = activeStage == FfiLearningStage.WORD_PRONUNCIATION,
                        unlocked = dash?.productionUnlocked == true,
                        modifier = Modifier.weight(1f),
                    )
                    StagePill(
                        number = "3",
                        label = "Shadowing",
                        selected = activeStage == FfiLearningStage.SENTENCE_SHADOWING,
                        unlocked = dash?.productionUnlocked == true,
                        modifier = Modifier.weight(1f),
                    )
                }
                dash?.stageUnlockHint?.let { hint ->
                    Text(
                        text = hint,
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.textMuted,
                    )
                }
            }
        }

        // Today's Adaptive Lesson card
        Card(
            colors = CardDefaults.cardColors(containerColor = colors.cardSurface),
            border = BorderStroke(1.dp, colors.coral.copy(alpha = 0.45f)),
            shape = RoundedCornerShape(16.dp),
        ) {
            Column(
                modifier = Modifier.padding(18.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Text(
                    text = "Today's Lesson",
                    style = MaterialTheme.typography.titleLarge,
                    fontWeight = FontWeight.Bold,
                    color = colors.textPrimary,
                )
                Text(
                    text = uiState.todayLesson?.focusLabel ?: "Adaptive pitch & pronunciation session",
                    style = MaterialTheme.typography.bodyMedium,
                    color = colors.textMuted,
                )
                val totalItems = uiState.todayLesson?.blocks?.sumOf { it.items.size } ?: 0
                if (totalItems > 0) {
                    Text(
                        text = "${uiState.todayLesson?.blocks?.size ?: 0} guided blocks · $totalItems items",
                        style = MaterialTheme.typography.labelMedium,
                        color = colors.coralText,
                    )
                }
                Button(
                    onClick = onStartTodayLesson,
                    modifier = Modifier.fillMaxWidth(),
                    colors = ButtonDefaults.buttonColors(
                        containerColor = colors.coral,
                        contentColor = colors.primaryButtonText,
                    ),
                ) {
                    Icon(Icons.Rounded.PlayArrow, contentDescription = null)
                    Spacer(modifier = Modifier.size(6.dp))
                    Text("Start Today's Lesson")
                }
            }
        }

        // Optional Placement Check in Stage 1
        if (dash?.productionUnlocked == false) {
            Card(
                colors = CardDefaults.cardColors(containerColor = colors.cardMuted),
                border = BorderStroke(1.dp, colors.border),
                shape = RoundedCornerShape(16.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth().padding(16.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Text(
                            text = "Already hear pitch patterns?",
                            style = MaterialTheme.typography.titleSmall,
                            color = colors.textPrimary,
                        )
                        Text(
                            text = "Take a 4-item Placement Check to unlock speaking right away.",
                            style = MaterialTheme.typography.bodySmall,
                            color = colors.textMuted,
                        )
                    }
                    OutlinedButton(onClick = onStartPlacement) {
                        Text("Test Out")
                    }
                }
            }
        }

        // Focused Practice cards
        Text(
            text = "Focused Practice",
            style = MaterialTheme.typography.titleMedium,
            fontWeight = FontWeight.SemiBold,
            color = colors.textPrimary,
        )
        FfiFocusedPracticeKind.entries.forEach { kind ->
            Card(
                colors = CardDefaults.cardColors(containerColor = colors.cardSurface),
                border = BorderStroke(1.dp, colors.border),
                shape = RoundedCornerShape(14.dp),
                modifier = Modifier.fillMaxWidth().clickable { onStartFocused(kind) },
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth().padding(16.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Text(
                            text = focusedPracticeTitle(kind),
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.SemiBold,
                            color = colors.textPrimary,
                        )
                        Text(
                            text = focusedPracticeSubtitle(kind),
                            style = MaterialTheme.typography.bodySmall,
                            color = colors.textMuted,
                        )
                    }
                    Text(
                        text = "Start →",
                        style = MaterialTheme.typography.labelLarge,
                        color = colors.coralText,
                    )
                }
            }
        }
    }
}

@Composable
private fun StagePill(
    number: String,
    label: String,
    selected: Boolean,
    unlocked: Boolean,
    modifier: Modifier = Modifier,
) {
    val colors = LocalKotodamaColors.current
    val bg = when {
        selected -> colors.coralSoft
        unlocked -> colors.sageSoft
        else -> colors.cardMuted
    }
    val fg = when {
        selected -> colors.coralText
        unlocked -> colors.sage
        else -> colors.textMuted
    }
    Box(
        modifier = modifier
            .clip(RoundedCornerShape(10.dp))
            .background(bg)
            .border(1.dp, if (selected) colors.coral else colors.border, RoundedCornerShape(10.dp))
            .padding(horizontal = 8.dp, vertical = 10.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = "$number. $label",
            style = MaterialTheme.typography.labelSmall,
            fontWeight = if (selected) FontWeight.Bold else FontWeight.Medium,
            color = fg,
            maxLines = 1,
        )
    }
}

@Composable
private fun ActiveLessonView(
    uiState: KotodamaUiState,
    lesson: PracticePhase.InLesson,
    onExitLesson: () -> Unit,
    onPlayReference: () -> Unit,
    onToggleSpeed: () -> Unit,
    onSelectListeningOption: (Int) -> Unit,
    onToggleRecord: () -> Unit,
    onPlayAbReplay: () -> Unit,
    onSelectTimingMode: (PitchContourTimingMode) -> Unit,
    onSelectMora: (Int) -> Unit,
    onRevealText: () -> Unit,
    onAdvanceStep: () -> Unit,
) {
    val colors = LocalKotodamaColors.current
    val scroll = rememberScrollState()

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(scroll)
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = lesson.lessonTitle,
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.SemiBold,
                    color = colors.textPrimary,
                )
                if (lesson.step !is LessonStep.LessonComplete) {
                    Text(
                        text = "Item ${lesson.currentIndex + 1} of ${lesson.totalItems}",
                        style = MaterialTheme.typography.labelSmall,
                        color = colors.textMuted,
                    )
                }
            }
            IconButton(onClick = onExitLesson) {
                Icon(Icons.Rounded.Close, contentDescription = "End lesson", tint = colors.textMuted)
            }
        }

        if (lesson.step !is LessonStep.LessonComplete && lesson.totalItems > 0) {
            LinearProgressIndicator(
                progress = { ((lesson.currentIndex + 1).toFloat() / lesson.totalItems.toFloat()).coerceIn(0f, 1f) },
                modifier = Modifier.fillMaxWidth().height(6.dp).clip(RoundedCornerShape(3.dp)),
                color = colors.coral,
                trackColor = colors.cardMuted,
            )
        }

        when (val step = lesson.step) {
            is LessonStep.Teaching -> TeachingStepCard(
                step = step,
                onPlayReference = onPlayReference,
                onToggleSpeed = onToggleSpeed,
                onContinue = onAdvanceStep,
            )
            is LessonStep.ListeningQuiz -> ListeningQuizCard(
                step = step,
                onPlayReference = onPlayReference,
                onToggleSpeed = onToggleSpeed,
                onSelectOption = onSelectListeningOption,
                onContinue = onAdvanceStep,
            )
            is LessonStep.SpeakingWarmup -> SpeakingStepCard(
                isWarmup = true,
                entry = step.entry,
                isRecording = step.isRecording,
                isEvaluating = step.isEvaluating,
                micLevel = step.micLevel,
                vadThreshold = uiState.settings.vadRmsThreshold,
                evaluation = step.evaluation,
                timingMode = step.timingMode,
                selectedMoraIndex = step.selectedMoraIndex,
                textRevealed = step.textRevealed,
                isPlayingAudio = step.isPlayingAudio,
                playbackSlow = step.playbackSlow,
                onPlayReference = onPlayReference,
                onToggleSpeed = onToggleSpeed,
                onToggleRecord = onToggleRecord,
                onPlayAbReplay = onPlayAbReplay,
                onSelectTimingMode = onSelectTimingMode,
                onSelectMora = onSelectMora,
                onRevealText = onRevealText,
                onContinue = onAdvanceStep,
            )
            is LessonStep.SpeakingDrill -> SpeakingStepCard(
                isWarmup = false,
                entry = step.entry,
                isRecording = step.isRecording,
                isEvaluating = step.isEvaluating,
                micLevel = step.micLevel,
                vadThreshold = uiState.settings.vadRmsThreshold,
                evaluation = step.evaluation,
                timingMode = step.timingMode,
                selectedMoraIndex = step.selectedMoraIndex,
                textRevealed = step.textRevealed,
                isPlayingAudio = step.isPlayingAudio,
                playbackSlow = step.playbackSlow,
                onPlayReference = onPlayReference,
                onToggleSpeed = onToggleSpeed,
                onToggleRecord = onToggleRecord,
                onPlayAbReplay = onPlayAbReplay,
                onSelectTimingMode = onSelectTimingMode,
                onSelectMora = onSelectMora,
                onRevealText = onRevealText,
                onContinue = onAdvanceStep,
            )
            is LessonStep.LessonComplete -> LessonCompleteCard(
                summary = step.summary,
                onDone = onExitLesson,
            )
        }
    }
}

@Composable
private fun TeachingStepCard(
    step: LessonStep.Teaching,
    onPlayReference: () -> Unit,
    onToggleSpeed: () -> Unit,
    onContinue: () -> Unit,
) {
    val colors = LocalKotodamaColors.current
    val item = step.entry.item
    val teaching = item.teaching

    Card(
        colors = CardDefaults.cardColors(containerColor = colors.cardSurface),
        border = BorderStroke(1.dp, colors.border),
        shape = RoundedCornerShape(16.dp),
    ) {
        Column(
            modifier = Modifier.fillMaxWidth().padding(18.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            BadgePill(text = "Lesson Guide · Ungraded", bg = colors.amberSoft, fg = colors.amber)
            Text(
                text = step.entry.block.title,
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.SemiBold,
                color = colors.textPrimary,
            )
            Text(
                text = teaching?.patternLabel ?: item.word,
                style = MaterialTheme.typography.labelLarge,
                color = colors.coralText,
            )
            Text(
                text = teaching?.highlightedPhrase ?: item.word,
                style = MaterialTheme.typography.headlineMedium,
                fontWeight = FontWeight.Bold,
                color = colors.textPrimary,
            )
            teaching?.sentenceContext?.let { ctx ->
                Text(text = ctx, style = MaterialTheme.typography.bodyMedium, color = colors.textMuted)
            }
            if (teaching != null && teaching.moraSpecs.isNotEmpty()) {
                Box(
                    modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    PitchShapeDiagram(morae = teaching.moraSpecs, accentColor = colors.sage)
                }
            }
            teaching?.listeningTip?.let { tip ->
                Surface(color = colors.cardMuted, shape = RoundedCornerShape(12.dp)) {
                    Text(
                        text = tip,
                        style = MaterialTheme.typography.bodyMedium,
                        color = colors.textPrimary,
                        modifier = Modifier.padding(12.dp),
                    )
                }
            }
            PlaybackRow(
                isPlaying = step.isPlayingAudio,
                slow = step.playbackSlow,
                onPlay = onPlayReference,
                onToggleSpeed = onToggleSpeed,
            )
            Button(
                onClick = onContinue,
                modifier = Modifier.fillMaxWidth(),
                colors = ButtonDefaults.buttonColors(
                    containerColor = colors.coral,
                    contentColor = colors.primaryButtonText,
                ),
            ) {
                Text("Continue")
            }
        }
    }
}

@Composable
private fun ListeningQuizCard(
    step: LessonStep.ListeningQuiz,
    onPlayReference: () -> Unit,
    onToggleSpeed: () -> Unit,
    onSelectOption: (Int) -> Unit,
    onContinue: () -> Unit,
) {
    val colors = LocalKotodamaColors.current
    val question = step.entry.item.perception

    Card(
        colors = CardDefaults.cardColors(containerColor = colors.cardSurface),
        border = BorderStroke(1.dp, colors.border),
        shape = RoundedCornerShape(16.dp),
    ) {
        Column(
            modifier = Modifier.fillMaxWidth().padding(18.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            BadgePill(text = "Listening Practice · Graded", bg = colors.coralSoft, fg = colors.coralText)
            Text(
                text = question?.highlightedPhrase ?: question?.word ?: step.entry.item.word,
                style = MaterialTheme.typography.headlineSmall,
                fontWeight = FontWeight.Bold,
                color = colors.textPrimary,
            )
            question?.sentenceContext?.let { ctx ->
                Text(text = ctx, style = MaterialTheme.typography.bodyMedium, color = colors.textMuted)
            }
            PlaybackRow(
                isPlaying = step.isPlayingAudio,
                slow = step.playbackSlow,
                onPlay = onPlayReference,
                onToggleSpeed = onToggleSpeed,
            )

            question?.options?.forEachIndexed { idx, opt ->
                val answered = step.selectedOptionIndex != null
                val chosen = step.selectedOptionIndex == idx
                val borderColor = when {
                    !answered -> colors.border
                    opt.isCorrect -> colors.sage
                    chosen -> colors.danger
                    else -> colors.border
                }
                val bgColor = when {
                    !answered -> colors.cardMuted
                    opt.isCorrect -> colors.sageSoft
                    chosen -> colors.dangerSoft
                    else -> colors.cardMuted
                }

                Card(
                    colors = CardDefaults.cardColors(containerColor = bgColor),
                    border = BorderStroke(1.5.dp, borderColor),
                    shape = RoundedCornerShape(12.dp),
                    modifier = Modifier.fillMaxWidth().clickable(enabled = !answered) {
                        onSelectOption(idx)
                    },
                ) {
                    Column(
                        modifier = Modifier.padding(12.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Text(
                            text = opt.label,
                            style = MaterialTheme.typography.labelLarge,
                            color = colors.textPrimary,
                        )
                        if (opt.moraSpecs.isNotEmpty()) {
                            PitchShapeDiagram(morae = opt.moraSpecs, compact = true)
                        }
                    }
                }
            }

            if (step.selectedOptionIndex != null) {
                Button(
                    onClick = onContinue,
                    modifier = Modifier.fillMaxWidth(),
                    colors = ButtonDefaults.buttonColors(
                        containerColor = colors.coral,
                        contentColor = colors.primaryButtonText,
                    ),
                ) {
                    Text("Next Item")
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SpeakingStepCard(
    isWarmup: Boolean,
    entry: LessonProgressItem,
    isRecording: Boolean,
    isEvaluating: Boolean,
    micLevel: uniffi.kotodama_ffi.FfiMicLevelSnapshot,
    vadThreshold: Float,
    evaluation: uniffi.kotodama_ffi.FfiSpeakingEvaluation?,
    timingMode: PitchContourTimingMode,
    selectedMoraIndex: Int?,
    textRevealed: Boolean,
    isPlayingAudio: Boolean,
    playbackSlow: Boolean,
    onPlayReference: () -> Unit,
    onToggleSpeed: () -> Unit,
    onToggleRecord: () -> Unit,
    onPlayAbReplay: () -> Unit,
    onSelectTimingMode: (PitchContourTimingMode) -> Unit,
    onSelectMora: (Int) -> Unit,
    onRevealText: () -> Unit,
    onContinue: () -> Unit,
) {
    val colors = LocalKotodamaColors.current
    val item = entry.item

    Card(
        colors = CardDefaults.cardColors(containerColor = colors.cardSurface),
        border = BorderStroke(1.dp, colors.border),
        shape = RoundedCornerShape(16.dp),
    ) {
        Column(
            modifier = Modifier.fillMaxWidth().padding(18.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            BadgePill(
                text = if (isWarmup || entry.block.gradingState == FfiLessonGradingState.UNGRADED_WARMUP) {
                    "Warmup · Ungraded"
                } else {
                    "Speaking Practice · Graded"
                },
                bg = if (isWarmup) colors.amberSoft else colors.coralSoft,
                fg = if (isWarmup) colors.amber else colors.coralText,
            )

            if (textRevealed) {
                Text(
                    text = if (item.isSentenceClip) item.sentence ?: item.word else item.word,
                    style = MaterialTheme.typography.headlineSmall,
                    fontWeight = FontWeight.Bold,
                    color = colors.textPrimary,
                )
                Text(
                    text = if (item.isSentenceClip) item.sentenceKana ?: item.kana else item.kana,
                    style = MaterialTheme.typography.bodyLarge,
                    color = colors.textMuted,
                )
            } else {
                OutlinedButton(onClick = onRevealText) {
                    Text("Reveal Text")
                }
            }

            PlaybackRow(
                isPlaying = isPlayingAudio,
                slow = playbackSlow,
                onPlay = onPlayReference,
                onToggleSpeed = onToggleSpeed,
            )

            Button(
                onClick = onToggleRecord,
                enabled = !isEvaluating,
                modifier = Modifier.fillMaxWidth(),
                colors = ButtonDefaults.buttonColors(
                    containerColor = if (isRecording) colors.danger else colors.coral,
                    contentColor = colors.primaryButtonText,
                ),
            ) {
                Icon(
                    imageVector = if (isRecording) Icons.Rounded.Stop else Icons.Rounded.Mic,
                    contentDescription = null,
                )
                Spacer(modifier = Modifier.size(8.dp))
                Text(if (isRecording) "Stop Recording" else "Record Your Take")
            }

            if (isRecording) {
                MicLevelMeter(snapshot = micLevel, vadThreshold = vadThreshold)
            }

            if (isEvaluating) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.Center,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    CircularProgressIndicator(modifier = Modifier.size(20.dp), strokeWidth = 2.dp)
                    Spacer(modifier = Modifier.size(8.dp))
                    Text("Checking pronunciation...", color = colors.textMuted)
                }
            }

            if (evaluation != null) {
                Surface(
                    color = if (evaluation.passed) colors.sageSoft else colors.amberSoft,
                    shape = RoundedCornerShape(12.dp),
                ) {
                    Column(
                        modifier = Modifier.fillMaxWidth().padding(12.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Text(
                            text = "Overall ${evaluation.combinedScorePercent.toInt()}% · " +
                                (evaluation.moraAccuracyPercent?.let { "Mora ${it.toInt()}% · " } ?: "") +
                                (evaluation.pitchAccuracyPercent?.let { "Pitch ${it.toInt()}%" } ?: ""),
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.Bold,
                            color = colors.textPrimary,
                        )
                        evaluation.pitchFeedbackSummary?.let { summary ->
                            Text(text = summary, style = MaterialTheme.typography.bodySmall, color = colors.textPrimary)
                        }
                        evaluation.loudnessWarning?.let { warn ->
                            Text(text = warn, style = MaterialTheme.typography.bodySmall, color = colors.amber)
                        }
                        evaluation.coachingTips.forEach { tip ->
                            Text(text = "• $tip", style = MaterialTheme.typography.bodySmall, color = colors.textPrimary)
                        }
                    }
                }

                if (evaluation.abReplayAudio != null) {
                    OutlinedButton(onClick = onPlayAbReplay, modifier = Modifier.fillMaxWidth()) {
                        Icon(Icons.Rounded.Hearing, contentDescription = null)
                        Spacer(modifier = Modifier.size(6.dp))
                        Text("Hear Native → Your Take")
                    }
                }

                // Pitch contour graph with Actual Timing vs. Aligned to Native toggle
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    PitchContourTimingMode.entries.forEach { mode ->
                        FilterChip(
                            selected = timingMode == mode,
                            onClick = { onSelectTimingMode(mode) },
                            label = { Text(mode.label) },
                        )
                    }
                }
                PitchContourGraph(
                    actualContour = evaluation.actualTimingContour,
                    alignedContour = evaluation.alignedContour,
                    timingMode = timingMode,
                )

                if (evaluation.moraResults.isNotEmpty()) {
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        evaluation.moraResults.forEachIndexed { idx, mora ->
                            MoraChip(
                                mora = mora,
                                selected = selectedMoraIndex == idx,
                                onClick = { onSelectMora(idx) },
                            )
                        }
                    }
                    val chosen = selectedMoraIndex?.let { evaluation.moraResults.getOrNull(it) }
                    if (chosen != null) {
                        Surface(color = colors.cardMuted, shape = RoundedCornerShape(10.dp)) {
                            Column(
                                modifier = Modifier.fillMaxWidth().padding(10.dp),
                                verticalArrangement = Arrangement.spacedBy(2.dp),
                            ) {
                                Text(
                                    text = "Mora '${chosen.expectedKana}' — Heard: ${chosen.heardKana ?: "unclear"} (${(chosen.confidence * 100).toInt()}%)",
                                    style = MaterialTheme.typography.labelMedium,
                                    color = colors.textPrimary,
                                )
                                chosen.timingFeedback?.let {
                                    Text(text = it, style = MaterialTheme.typography.bodySmall, color = colors.amber)
                                }
                            }
                        }
                    }
                }
            }

            Button(
                onClick = onContinue,
                modifier = Modifier.fillMaxWidth(),
                colors = ButtonDefaults.buttonColors(
                    containerColor = if (evaluation != null) colors.coral else colors.cardMuted,
                    contentColor = if (evaluation != null) colors.primaryButtonText else colors.textPrimary,
                ),
            ) {
                Text(if (evaluation != null) "Continue" else "Skip Item")
            }
        }
    }
}

@Composable
private fun MoraChip(
    mora: FfiMoraResult,
    selected: Boolean,
    onClick: () -> Unit,
) {
    val colors = LocalKotodamaColors.current
    val bg = if (mora.passed) colors.sageSoft else colors.coralSoft
    val border = if (selected) colors.textPrimary else if (mora.passed) colors.sage else colors.coral
    Box(
        modifier = Modifier
            .clip(RoundedCornerShape(10.dp))
            .background(bg)
            .border(1.5.dp, border, RoundedCornerShape(10.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 6.dp),
    ) {
        Text(
            text = mora.expectedKana,
            style = MaterialTheme.typography.labelLarge,
            fontWeight = FontWeight.SemiBold,
            color = colors.textPrimary,
        )
    }
}

@Composable
private fun LessonCompleteCard(
    summary: LessonCompleteSummary,
    onDone: () -> Unit,
) {
    val colors = LocalKotodamaColors.current
    Card(
        colors = CardDefaults.cardColors(containerColor = colors.cardSurface),
        border = BorderStroke(1.dp, colors.sage),
        shape = RoundedCornerShape(16.dp),
    ) {
        Column(
            modifier = Modifier.fillMaxWidth().padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Icon(
                imageVector = Icons.Rounded.CheckCircle,
                contentDescription = null,
                tint = colors.sage,
                modifier = Modifier.size(48.dp),
            )
            Text(
                text = if (summary.isPlacementCheck) {
                    if (summary.placementPassed) "Word Pronunciation Unlocked!" else "Keep Listening a Little Longer"
                } else {
                    "Lesson Complete!"
                },
                style = MaterialTheme.typography.headlineSmall,
                fontWeight = FontWeight.Bold,
                color = colors.textPrimary,
            )
            if (summary.listeningTotal > 0) {
                val pct = (summary.listeningCorrect * 100) / summary.listeningTotal
                Text(
                    text = "Listening: ${summary.listeningCorrect}/${summary.listeningTotal} ($pct%)",
                    style = MaterialTheme.typography.bodyLarge,
                    color = colors.textPrimary,
                )
            }
            summary.averageSpeakingScore?.let { avg ->
                Text(
                    text = "Speaking average: ${avg.toInt()}% across ${summary.speakingScores.size} items",
                    style = MaterialTheme.typography.bodyLarge,
                    color = colors.textPrimary,
                )
            }
            summary.updatedDashboard?.let { dash ->
                Text(
                    text = "Streak: ${dash.streakLabel} · ${dash.todayProgressLabel}",
                    style = MaterialTheme.typography.bodyMedium,
                    color = colors.sage,
                )
            }
            Button(
                onClick = onDone,
                modifier = Modifier.fillMaxWidth(),
                colors = ButtonDefaults.buttonColors(
                    containerColor = colors.coral,
                    contentColor = colors.primaryButtonText,
                ),
            ) {
                Text("Back to Practice")
            }
        }
    }
}

@Composable
private fun PlaybackRow(
    isPlaying: Boolean,
    slow: Boolean,
    onPlay: () -> Unit,
    onToggleSpeed: () -> Unit,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        OutlinedButton(onClick = onPlay, modifier = Modifier.weight(1f)) {
            Icon(Icons.AutoMirrored.Rounded.VolumeUp, contentDescription = null)
            Spacer(modifier = Modifier.size(6.dp))
            Text(if (isPlaying) "Playing..." else "Play Native")
        }
        TextButton(onClick = onToggleSpeed) {
            Text(if (slow) "0.75x" else "1.0x", fontWeight = FontWeight.Bold)
        }
    }
}

@Composable
private fun BadgePill(text: String, bg: androidx.compose.ui.graphics.Color, fg: androidx.compose.ui.graphics.Color) {
    Surface(color = bg, shape = RoundedCornerShape(999.dp)) {
        Text(
            text = text,
            style = MaterialTheme.typography.labelSmall,
            fontWeight = FontWeight.SemiBold,
            color = fg,
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
        )
    }
}
