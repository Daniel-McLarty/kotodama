// SPDX-License-Identifier: MPL-2.0

package io.github.daniel_mclarty.kotodama.ui.learn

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
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.VolumeUp
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Tab
import androidx.compose.material3.TabRow
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import io.github.daniel_mclarty.kotodama.ui.KotodamaUiState
import io.github.daniel_mclarty.kotodama.ui.components.PitchShapeDiagram
import io.github.daniel_mclarty.kotodama.ui.theme.LocalKotodamaColors
import uniffi.kotodama_ffi.FfiDeckAudioExample
import uniffi.kotodama_ffi.FfiMoraChartCategory

@Composable
fun LearnScreen(
    uiState: KotodamaUiState,
    onSelectLesson: (String) -> Unit,
    onSelectMoraCategory: (FfiMoraChartCategory) -> Unit,
    onSelectMoraKana: (String) -> Unit,
    onPlayExample: (cardId: Long, useSentence: Boolean) -> Unit,
) {
    val colors = LocalKotodamaColors.current
    var subTab by remember { mutableIntStateOf(0) }

    Column(modifier = Modifier.fillMaxSize()) {
        TabRow(
            selectedTabIndex = subTab,
            containerColor = colors.topBarBg,
            contentColor = colors.coralText,
        ) {
            Tab(
                selected = subTab == 0,
                onClick = { subTab = 0 },
                text = { Text("Micro-Lessons (6)") },
            )
            Tab(
                selected = subTab == 1,
                onClick = { subTab = 1 },
                text = { Text("Mora Chart (106)") },
            )
        }

        if (subTab == 0) {
            MicroLessonsContent(
                uiState = uiState,
                onSelectLesson = onSelectLesson,
                onPlayExample = onPlayExample,
            )
        } else {
            MoraChartContent(
                uiState = uiState,
                onSelectMoraCategory = onSelectMoraCategory,
                onSelectMoraKana = onSelectMoraKana,
                onPlayExample = onPlayExample,
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun MicroLessonsContent(
    uiState: KotodamaUiState,
    onSelectLesson: (String) -> Unit,
    onPlayExample: (Long, Boolean) -> Unit,
) {
    val colors = LocalKotodamaColors.current
    val scroll = rememberScrollState()
    val activeLesson = uiState.microLessons.find { it.id == uiState.selectedLessonId }
        ?: uiState.microLessons.firstOrNull()

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(scroll)
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            uiState.microLessons.forEach { lesson ->
                FilterChip(
                    selected = lesson.id == activeLesson?.id,
                    onClick = { onSelectLesson(lesson.id) },
                    label = { Text("${lesson.number}. ${lesson.title}") },
                )
            }
        }

        if (activeLesson != null) {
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
                        text = activeLesson.title,
                        style = MaterialTheme.typography.titleLarge,
                        fontWeight = FontWeight.Bold,
                        color = colors.textPrimary,
                    )
                    Text(
                        text = activeLesson.subtitle,
                        style = MaterialTheme.typography.bodyMedium,
                        color = colors.coralText,
                    )
                    Text(
                        text = activeLesson.summary,
                        style = MaterialTheme.typography.bodyMedium,
                        color = colors.textMuted,
                    )
                }
            }

            activeLesson.sections.forEach { section ->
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
                            text = section.heading,
                            style = MaterialTheme.typography.titleMedium,
                            fontWeight = FontWeight.SemiBold,
                            color = colors.textPrimary,
                        )
                        Text(
                            text = section.body,
                            style = MaterialTheme.typography.bodyMedium,
                            color = colors.textMuted,
                        )
                        section.rules.forEach { rule ->
                            Surface(color = colors.cardMuted, shape = RoundedCornerShape(10.dp)) {
                                Column(
                                    modifier = Modifier.fillMaxWidth().padding(10.dp),
                                    verticalArrangement = Arrangement.spacedBy(2.dp),
                                ) {
                                    Text(
                                        text = rule.title,
                                        style = MaterialTheme.typography.labelLarge,
                                        fontWeight = FontWeight.SemiBold,
                                        color = colors.textPrimary,
                                    )
                                    Text(
                                        text = rule.detail,
                                        style = MaterialTheme.typography.bodySmall,
                                        color = colors.textMuted,
                                    )
                                }
                            }
                        }
                        section.diagrams.forEach { diagram ->
                            Surface(color = colors.cardMuted, shape = RoundedCornerShape(12.dp)) {
                                Column(
                                    modifier = Modifier.fillMaxWidth().padding(12.dp),
                                    verticalArrangement = Arrangement.spacedBy(6.dp),
                                ) {
                                    Row(
                                        modifier = Modifier.fillMaxWidth(),
                                        horizontalArrangement = Arrangement.SpaceBetween,
                                    ) {
                                        Text(
                                            text = "${diagram.word} (${diagram.gloss})",
                                            style = MaterialTheme.typography.labelLarge,
                                            color = colors.textPrimary,
                                        )
                                        Text(
                                            text = diagram.patternLabel,
                                            style = MaterialTheme.typography.labelSmall,
                                            color = colors.coralText,
                                        )
                                    }
                                    PitchShapeDiagram(morae = diagram.morae, accentColor = colors.sage)
                                }
                            }
                        }
                    }
                }
            }

            DeckExamplesCard(
                examples = uiState.lessonExamples,
                isPlaying = uiState.isPlayingLearnAudio,
                onPlayExample = onPlayExample,
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun MoraChartContent(
    uiState: KotodamaUiState,
    onSelectMoraCategory: (FfiMoraChartCategory) -> Unit,
    onSelectMoraKana: (String) -> Unit,
    onPlayExample: (Long, Boolean) -> Unit,
) {
    val colors = LocalKotodamaColors.current
    val scroll = rememberScrollState()
    val selected = uiState.moraEntries.find { it.kana == uiState.selectedMoraKana }
        ?: uiState.moraEntries.firstOrNull()

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(scroll)
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            FfiMoraChartCategory.entries.forEach { cat ->
                FilterChip(
                    selected = cat == uiState.selectedMoraCategory,
                    onClick = { onSelectMoraCategory(cat) },
                    label = {
                        Text(
                            when (cat) {
                                FfiMoraChartCategory.GOJUON -> "Gojūon"
                                FfiMoraChartCategory.DAKUTEN_HANDAKUTEN -> "Dakuten"
                                FfiMoraChartCategory.YOON -> "Yōon"
                                FfiMoraChartCategory.SPECIAL_MORAE -> "Special (っ/ん/ー)"
                            },
                        )
                    },
                )
            }
        }

        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            uiState.moraEntries.forEach { entry ->
                val isSelected = entry.kana == selected?.kana
                Box(
                    modifier = Modifier
                        .clip(RoundedCornerShape(10.dp))
                        .background(if (isSelected) colors.coralSoft else colors.cardSurface)
                        .border(
                            1.dp,
                            if (isSelected) colors.coral else colors.border,
                            RoundedCornerShape(10.dp),
                        )
                        .clickable { onSelectMoraKana(entry.kana) }
                        .padding(horizontal = 12.dp, vertical = 8.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Column(horizontalAlignment = Alignment.CenterHorizontally) {
                        Text(
                            text = entry.kana,
                            style = MaterialTheme.typography.titleMedium,
                            fontWeight = FontWeight.SemiBold,
                            color = if (isSelected) colors.coralText else colors.textPrimary,
                        )
                        Text(
                            text = entry.romaji,
                            style = MaterialTheme.typography.labelSmall,
                            color = colors.textMuted,
                        )
                    }
                }
            }
        }

        if (selected != null) {
            Card(
                colors = CardDefaults.cardColors(containerColor = colors.cardSurface),
                border = BorderStroke(1.dp, colors.border),
                shape = RoundedCornerShape(16.dp),
            ) {
                Column(
                    modifier = Modifier.fillMaxWidth().padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = "${selected.kana} / ${selected.katakana} · ${selected.romaji}",
                            style = MaterialTheme.typography.titleLarge,
                            fontWeight = FontWeight.Bold,
                            color = colors.textPrimary,
                        )
                        Surface(color = colors.sageSoft, shape = RoundedCornerShape(8.dp)) {
                            Text(
                                text = selected.ipa,
                                style = MaterialTheme.typography.labelMedium,
                                color = colors.sage,
                                modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                            )
                        }
                    }
                    DetailBlock("How to say it", selected.articulation)
                    DetailBlock("Common English habit to avoid", selected.englishTrap)
                    DetailBlock("Natural variations", selected.allophonesAndVariations)
                }
            }

            DeckExamplesCard(
                examples = uiState.moraExamples,
                isPlaying = uiState.isPlayingLearnAudio,
                onPlayExample = onPlayExample,
            )
        }
    }
}

@Composable
private fun DetailBlock(title: String, body: String) {
    val colors = LocalKotodamaColors.current
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Text(
            text = title,
            style = MaterialTheme.typography.labelLarge,
            fontWeight = FontWeight.SemiBold,
            color = colors.coralText,
        )
        Text(text = body, style = MaterialTheme.typography.bodySmall, color = colors.textPrimary)
    }
}

@Composable
private fun DeckExamplesCard(
    examples: List<FfiDeckAudioExample>,
    isPlaying: Boolean,
    onPlayExample: (Long, Boolean) -> Unit,
) {
    val colors = LocalKotodamaColors.current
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
                text = "Recordings from Your Deck",
                style = MaterialTheme.typography.titleSmall,
                fontWeight = FontWeight.SemiBold,
                color = colors.textPrimary,
            )
            if (examples.isEmpty()) {
                Text(
                    text = "Sync an Anki deck in Settings to hear matching native examples here.",
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.textMuted,
                )
            } else {
                examples.forEach { ex ->
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                text = "${ex.word} (${ex.kana})",
                                style = MaterialTheme.typography.bodyMedium,
                                fontWeight = FontWeight.Medium,
                                color = colors.textPrimary,
                            )
                            ex.sentence?.let {
                                Text(
                                    text = it,
                                    style = MaterialTheme.typography.bodySmall,
                                    color = colors.textMuted,
                                )
                            }
                        }
                        OutlinedButton(
                            onClick = { onPlayExample(ex.cardId, false) },
                            enabled = !isPlaying,
                        ) {
                            Icon(Icons.AutoMirrored.Rounded.VolumeUp, contentDescription = null, modifier = Modifier.size(16.dp))
                            Spacer(modifier = Modifier.size(4.dp))
                            Text("Word")
                        }
                    }
                }
            }
        }
    }
}
