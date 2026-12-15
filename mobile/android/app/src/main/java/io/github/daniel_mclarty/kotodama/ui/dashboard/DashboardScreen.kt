// SPDX-License-Identifier: MPL-2.0

package io.github.daniel_mclarty.kotodama.ui.dashboard

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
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
import androidx.compose.material.icons.rounded.LocalFireDepartment
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Share
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import io.github.daniel_mclarty.kotodama.ui.KotodamaUiState
import io.github.daniel_mclarty.kotodama.ui.components.AccuracyTrendChart
import io.github.daniel_mclarty.kotodama.ui.theme.LocalKotodamaColors
import uniffi.kotodama_ffi.FfiLearningStage

@Composable
fun DashboardScreen(
    uiState: KotodamaUiState,
    onOpenPractice: () -> Unit,
    onExportJson: () -> Unit,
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
        // Daily Streak & Today's Goal
        Card(
            colors = CardDefaults.cardColors(containerColor = colors.cardSurface),
            border = BorderStroke(1.dp, colors.border),
            shape = RoundedCornerShape(16.dp),
        ) {
            Column(
                modifier = Modifier.fillMaxWidth().padding(18.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.LocalFireDepartment,
                        contentDescription = null,
                        tint = colors.coral,
                        modifier = Modifier.size(30.dp),
                    )
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = dash?.streakLabel ?: "0 days",
                            style = MaterialTheme.typography.headlineSmall,
                            fontWeight = FontWeight.Bold,
                            color = colors.textPrimary,
                        )
                        Text(
                            text = dash?.todayProgressLabel ?: "0 lessons today",
                            style = MaterialTheme.typography.bodySmall,
                            color = colors.textMuted,
                        )
                    }
                    Button(
                        onClick = onOpenPractice,
                        colors = ButtonDefaults.buttonColors(
                            containerColor = colors.coral,
                            contentColor = colors.primaryButtonText,
                        ),
                    ) {
                        Icon(Icons.Rounded.PlayArrow, contentDescription = null)
                        Spacer(modifier = Modifier.size(4.dp))
                        Text("Practice")
                    }
                }

                val activeStageLabel = when (dash?.currentStage ?: FfiLearningStage.PITCH_LISTENING) {
                    FfiLearningStage.PITCH_LISTENING -> "Stage 1 · Pitch Listening"
                    FfiLearningStage.WORD_PRONUNCIATION -> "Stage 2 · Word Pronunciation"
                    FfiLearningStage.SENTENCE_SHADOWING -> "Stage 3 · Sentence Shadowing"
                }
                Text(
                    text = activeStageLabel,
                    style = MaterialTheme.typography.labelLarge,
                    color = colors.sage,
                )
                dash?.stageUnlockHint?.let { hint ->
                    Text(
                        text = hint,
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.textMuted,
                    )
                }
            }
        }

        // Skill Mastery Bars
        Card(
            colors = CardDefaults.cardColors(containerColor = colors.cardSurface),
            border = BorderStroke(1.dp, colors.border),
            shape = RoundedCornerShape(16.dp),
        ) {
            Column(
                modifier = Modifier.fillMaxWidth().padding(18.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Text(
                    text = "Skill Mastery",
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    color = colors.textPrimary,
                )
                (dash?.skillBars ?: emptyList()).forEach { bar ->
                    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Text(
                                text = bar.label,
                                style = MaterialTheme.typography.labelLarge,
                                color = colors.textPrimary,
                            )
                            Text(
                                text = bar.valueLabel,
                                style = MaterialTheme.typography.labelLarge,
                                fontWeight = FontWeight.Bold,
                                color = colors.coralText,
                            )
                        }
                        LinearProgressIndicator(
                            progress = { (bar.masteryPercent / 100f).coerceIn(0f, 1f) },
                            modifier = Modifier.fillMaxWidth().height(8.dp).clip(RoundedCornerShape(4.dp)),
                            color = colors.sage,
                            trackColor = colors.cardMuted,
                        )
                        Text(
                            text = bar.detail,
                            style = MaterialTheme.typography.bodySmall,
                            color = colors.textMuted,
                        )
                    }
                }
            }
        }

        // Accuracy Over Time Chart
        Card(
            colors = CardDefaults.cardColors(containerColor = colors.cardSurface),
            border = BorderStroke(1.dp, colors.border),
            shape = RoundedCornerShape(16.dp),
        ) {
            Column(
                modifier = Modifier.fillMaxWidth().padding(18.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Text(
                    text = "Accuracy Over Time",
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    color = colors.textPrimary,
                )
                AccuracyTrendChart(points = dash?.accuracySeries ?: emptyList())
            }
        }

        // Per-Kana Confusion Breakdown
        Card(
            colors = CardDefaults.cardColors(containerColor = colors.cardSurface),
            border = BorderStroke(1.dp, colors.border),
            shape = RoundedCornerShape(16.dp),
        ) {
            Column(
                modifier = Modifier.fillMaxWidth().padding(18.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(
                    text = "Tricky Sounds Breakdown",
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    color = colors.textPrimary,
                )
                val mistakes = dash?.kanaMistakes ?: emptyList()
                if (mistakes.isEmpty()) {
                    Text(
                        text = "No per-sound confusion data yet. Complete speaking drills with the on-device speech model.",
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.textMuted,
                    )
                } else {
                    mistakes.take(6).forEach { entry ->
                        Text(
                            text = entry.summary,
                            style = MaterialTheme.typography.bodyMedium,
                            color = colors.textPrimary,
                        )
                    }
                }
            }
        }

        OutlinedButton(
            onClick = onExportJson,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Icon(Icons.Rounded.Share, contentDescription = null)
            Spacer(modifier = Modifier.size(6.dp))
            Text("Export Progress Summary (JSON)")
        }
    }
}
