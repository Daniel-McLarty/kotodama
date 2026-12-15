// SPDX-License-Identifier: MPL-2.0

package io.github.daniel_mclarty.kotodama.ui.components

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.github.daniel_mclarty.kotodama.ui.theme.LocalKotodamaColors
import uniffi.kotodama_ffi.FfiAccuracyPoint
import uniffi.kotodama_ffi.FfiContourSeries
import uniffi.kotodama_ffi.FfiMicLevelSnapshot
import uniffi.kotodama_ffi.FfiPitchMoraCell

enum class PitchContourTimingMode(val label: String) {
    ACTUAL_TIMING("Actual Timing"),
    ALIGNED_TO_NATIVE("Aligned to Native"),
}

@Composable
fun PitchShapeDiagram(
    morae: List<FfiPitchMoraCell>,
    modifier: Modifier = Modifier,
    accentColor: Color? = null,
    compact: Boolean = false,
) {
    val colors = LocalKotodamaColors.current
    val lineColor = accentColor ?: colors.coral
    if (morae.isEmpty()) return

    val cellWidth = if (compact) 28.dp else 36.dp
    val canvasHeight = if (compact) 30.dp else 38.dp

    Column(modifier = modifier, horizontalAlignment = Alignment.CenterHorizontally) {
        Canvas(
            modifier = Modifier
                .width(cellWidth * morae.size)
                .height(canvasHeight),
        ) {
            val stepW = size.width / morae.size.coerceAtLeast(1)
            val highY = size.height * 0.24f
            val lowY = size.height * 0.76f
            val strokeW = if (compact) 4f else 5f
            val nodeR = if (compact) 5.5f else 7f

            val points = morae.mapIndexed { idx, cell ->
                val x = (idx + 0.5f) * stepW
                val y = if (cell.isHigh) highY else lowY
                Offset(x, y)
            }

            if (points.size > 1) {
                val path = Path().apply {
                    moveTo(points.first().x, points.first().y)
                    for (i in 1 until points.size) {
                        lineTo(points[i].x, points[i].y)
                    }
                }
                drawPath(
                    path = path,
                    color = lineColor,
                    style = Stroke(width = strokeW, cap = StrokeCap.Round, join = StrokeJoin.Round),
                )
            }

            morae.forEachIndexed { idx, cell ->
                val pt = points[idx]
                drawCircle(
                    color = if (cell.dropAfter) colors.coral else lineColor,
                    radius = nodeR,
                    center = pt,
                )
                drawCircle(
                    color = colors.cardSurface,
                    radius = nodeR * 0.42f,
                    center = pt,
                )
                if (cell.dropAfter) {
                    val xDrop = (idx + 0.92f) * stepW
                    drawLine(
                        color = colors.coral,
                        start = Offset(xDrop, highY - 4f),
                        end = Offset(xDrop, lowY + 4f),
                        strokeWidth = 3f,
                        cap = StrokeCap.Round,
                    )
                }
            }
        }

        Row(
            modifier = Modifier.width(cellWidth * morae.size),
            horizontalArrangement = Arrangement.SpaceEvenly,
        ) {
            morae.forEach { cell ->
                Box(
                    modifier = Modifier.width(cellWidth),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = cell.kana,
                        fontSize = if (compact) 13.sp else 16.sp,
                        fontWeight = if (cell.dropAfter) FontWeight.Bold else FontWeight.Medium,
                        color = if (cell.dropAfter) colors.coralText else colors.textPrimary,
                    )
                }
            }
        }
    }
}

@Composable
fun PitchContourGraph(
    actualContour: FfiContourSeries,
    alignedContour: FfiContourSeries,
    timingMode: PitchContourTimingMode,
    modifier: Modifier = Modifier,
) {
    val colors = LocalKotodamaColors.current
    val series = when (timingMode) {
        PitchContourTimingMode.ACTUAL_TIMING -> actualContour
        PitchContourTimingMode.ALIGNED_TO_NATIVE -> alignedContour
    }

    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(170.dp)
                .clip(RoundedCornerShape(12.dp))
                .background(colors.cardMuted)
                .border(1.dp, colors.border, RoundedCornerShape(12.dp))
                .padding(12.dp),
        ) {
            if (series.referenceSt.isEmpty() && series.userSt.isEmpty()) {
                Text(
                    text = "Record your take to compare pitch movement",
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.textMuted,
                    modifier = Modifier.align(Alignment.Center),
                )
            } else {
                Canvas(modifier = Modifier.matchParentSize()) {
                    val minSt = series.minSt
                    val maxSt = series.maxSt.coerceAtLeast(minSt + 1f)
                    val span = (maxSt - minSt).coerceAtLeast(1f)

                    for (tick in listOf(-6f, 0f, 6f)) {
                        if (tick < minSt - 0.1f || tick > maxSt + 0.1f) continue
                        val normY = ((tick - minSt) / span).coerceIn(0f, 1f)
                        val y = size.height * (1f - normY)
                        drawLine(
                            color = if (tick == 0f) colors.textMuted.copy(alpha = 0.45f) else colors.border,
                            start = Offset(0f, y),
                            end = Offset(size.width, y),
                            strokeWidth = if (tick == 0f) 2.5f else 1.5f,
                            pathEffect = if (tick == 0f) PathEffect.dashPathEffect(floatArrayOf(10f, 8f)) else null,
                        )
                    }

                    val totalFrames = when (timingMode) {
                        PitchContourTimingMode.ACTUAL_TIMING ->
                            maxOf(series.referenceSt.size, series.userSt.size, 1)
                        PitchContourTimingMode.ALIGNED_TO_NATIVE ->
                            series.referenceSt.size.coerceAtLeast(series.userSt.size).coerceAtLeast(1)
                    }

                    drawContourSegments(
                        values = series.referenceSt,
                        totalFrames = totalFrames,
                        minSt = minSt,
                        span = span,
                        color = colors.sage,
                        strokeWidth = 5.5f,
                    )
                    drawContourSegments(
                        values = series.userSt,
                        totalFrames = totalFrames,
                        minSt = minSt,
                        span = span,
                        color = colors.coral,
                        strokeWidth = 6f,
                    )
                }
            }
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(16.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            LegendChip(color = colors.sage, label = "Native")
            LegendChip(color = colors.coral, label = "Your Take")
            Spacer(modifier = Modifier.weight(1f))
            Text(
                text = if (timingMode == PitchContourTimingMode.ACTUAL_TIMING) {
                    "Real elapsed timing"
                } else {
                    "Time-aligned to native"
                },
                style = MaterialTheme.typography.labelSmall,
                color = colors.textMuted,
            )
        }
    }
}

private fun androidx.compose.ui.graphics.drawscope.DrawScope.drawContourSegments(
    values: List<Float?>,
    totalFrames: Int,
    minSt: Float,
    span: Float,
    color: Color,
    strokeWidth: Float,
) {
    if (values.isEmpty()) return
    val lastIdx = maxOf(totalFrames, values.size) - 1
    var currentPath: Path? = null
    var pointsInSegment = 0
    var lastPoint = Offset.Zero

    values.forEachIndexed { idx, value ->
        if (value != null && value.isFinite()) {
            val x = if (lastIdx <= 0) size.width * 0.5f else (idx.toFloat() / lastIdx.toFloat()) * size.width
            val normY = ((value - minSt) / span).coerceIn(0f, 1f)
            val y = size.height * (1f - normY)
            val pt = Offset(x, y)
            if (currentPath == null) {
                currentPath = Path().apply { moveTo(pt.x, pt.y) }
                pointsInSegment = 1
            } else {
                currentPath?.lineTo(pt.x, pt.y)
                pointsInSegment += 1
            }
            lastPoint = pt
        } else {
            flushContourSegment(currentPath, pointsInSegment, lastPoint, color, strokeWidth)
            currentPath = null
            pointsInSegment = 0
        }
    }
    flushContourSegment(currentPath, pointsInSegment, lastPoint, color, strokeWidth)
}

private fun androidx.compose.ui.graphics.drawscope.DrawScope.flushContourSegment(
    path: Path?,
    pointsInSegment: Int,
    lastPoint: Offset,
    color: Color,
    strokeWidth: Float,
) {
    if (path == null) return
    if (pointsInSegment == 1) {
        drawCircle(color = color, radius = strokeWidth, center = lastPoint)
    } else {
        drawPath(
            path = path,
            color = color,
            style = Stroke(width = strokeWidth, cap = StrokeCap.Round, join = StrokeJoin.Round),
        )
    }
}

@Composable
private fun LegendChip(color: Color, label: String) {
    val colors = LocalKotodamaColors.current
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        Box(modifier = Modifier.size(10.dp).clip(CircleShape).background(color))
        Text(text = label, style = MaterialTheme.typography.labelSmall, color = colors.textMuted)
    }
}

@Composable
fun AccuracyTrendChart(
    points: List<FfiAccuracyPoint>,
    modifier: Modifier = Modifier,
) {
    val colors = LocalKotodamaColors.current
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(150.dp)
                .clip(RoundedCornerShape(12.dp))
                .background(colors.cardMuted)
                .border(1.dp, colors.border, RoundedCornerShape(12.dp))
                .padding(12.dp),
        ) {
            if (points.isEmpty()) {
                Text(
                    text = "Complete a few speaking drills to see your accuracy trend",
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.textMuted,
                    modifier = Modifier.align(Alignment.Center),
                )
            } else {
                Canvas(modifier = Modifier.matchParentSize()) {
                    for (pct in listOf(25f, 50f, 75f, 100f)) {
                        val y = size.height * (1f - pct / 100f)
                        drawLine(
                            color = colors.border,
                            start = Offset(0f, y),
                            end = Offset(size.width, y),
                            strokeWidth = 1.5f,
                        )
                    }

                    val moraPts = points.mapIndexedNotNull { idx, p ->
                        p.moraAccuracy?.let { idx to it }
                    }
                    val pitchPts = points.mapIndexedNotNull { idx, p ->
                        p.pitchAccuracy?.let { idx to it }
                    }
                    val total = (points.size - 1).coerceAtLeast(1)

                    drawTrendLine(moraPts, total, colors.sage)
                    drawTrendLine(pitchPts, total, colors.coral)
                }
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
            LegendChip(color = colors.sage, label = "Mora Clarity")
            LegendChip(color = colors.coral, label = "Pitch Accuracy")
        }
    }
}

private fun androidx.compose.ui.graphics.drawscope.DrawScope.drawTrendLine(
    pts: List<Pair<Int, Float>>,
    maxIndex: Int,
    color: Color,
) {
    if (pts.isEmpty()) return
    val offsets = pts.map { (idx, pct) ->
        val x = if (pts.size == 1 && maxIndex == 1) size.width * 0.5f else (idx.toFloat() / maxIndex.toFloat()) * size.width
        val y = size.height * (1f - (pct.coerceIn(0f, 100f) / 100f))
        Offset(x, y)
    }
    if (offsets.size > 1) {
        val path = Path().apply {
            moveTo(offsets.first().x, offsets.first().y)
            for (i in 1 until offsets.size) {
                lineTo(offsets[i].x, offsets[i].y)
            }
        }
        drawPath(path = path, color = color, style = Stroke(width = 5f, cap = StrokeCap.Round))
    }
    offsets.forEach { pt ->
        drawCircle(color = color, radius = 6f, center = pt)
    }
}

@Composable
fun MicLevelMeter(
    snapshot: FfiMicLevelSnapshot,
    vadThreshold: Float,
    modifier: Modifier = Modifier,
) {
    val colors = LocalKotodamaColors.current
    val barColor = when {
        snapshot.clipping -> colors.danger
        snapshot.speechDetected -> colors.sage
        else -> colors.amber
    }

    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Canvas(
            modifier = Modifier
                .fillMaxWidth()
                .height(14.dp)
                .clip(RoundedCornerShape(7.dp)),
        ) {
            drawRoundRect(
                color = colors.cardMuted,
                size = size,
                cornerRadius = CornerRadius(7.dp.toPx(), 7.dp.toPx()),
            )
            val fillWidth = size.width * snapshot.meterRatio.coerceIn(0f, 1f)
            if (fillWidth > 1f) {
                drawRoundRect(
                    color = barColor,
                    size = Size(fillWidth, size.height),
                    cornerRadius = CornerRadius(7.dp.toPx(), 7.dp.toPx()),
                )
            }
            val threshDb = (20f * kotlin.math.log10(vadThreshold.coerceAtLeast(1e-6f))).coerceIn(-60f, 0f)
            val threshRatio = ((threshDb + 60f) / 60f).coerceIn(0f, 1f)
            val threshX = size.width * threshRatio
            drawLine(
                color = colors.textPrimary.copy(alpha = 0.7f),
                start = Offset(threshX, 0f),
                end = Offset(threshX, size.height),
                strokeWidth = 3f,
            )
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Text(
                text = when {
                    snapshot.clipping -> "Clipping — lower mic gain"
                    snapshot.speechDetected -> "Voice detected"
                    else -> "Quiet"
                },
                style = MaterialTheme.typography.labelSmall,
                color = if (snapshot.clipping) colors.danger else colors.textMuted,
            )
            Text(
                text = "${snapshot.dbFs.toInt()} dBFS",
                style = MaterialTheme.typography.labelSmall,
                color = colors.textMuted,
            )
        }
    }
}
