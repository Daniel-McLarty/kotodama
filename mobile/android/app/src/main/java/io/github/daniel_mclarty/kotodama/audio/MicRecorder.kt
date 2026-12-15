// SPDX-License-Identifier: MPL-2.0

package io.github.daniel_mclarty.kotodama.audio

import android.annotation.SuppressLint
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.withContext
import uniffi.kotodama_ffi.FfiMicLevelSnapshot
import kotlin.math.log10
import kotlin.math.max
import kotlin.math.sqrt

data class RecordedMicTake(
    val samples16kHz: List<Float>,
    val speechDetected: Boolean,
    val autoStoppedBySilence: Boolean,
)

class MicRecorder {
    companion object {
        const val SAMPLE_RATE_HZ = 16_000
        private const val CHUNK_SAMPLES = 320 // 20 ms at 16 kHz
        private const val MAX_DURATION_MS = 15_000L
        private const val PADDING_SAMPLES = 960 // 60 ms padding
    }

    @Volatile
    private var activeRecord: AudioRecord? = null

    @Volatile
    private var stopRequested = false

    private val _liveLevel = MutableStateFlow(
        FfiMicLevelSnapshot(
            rms = 0f,
            peak = 0f,
            meterRatio = 0f,
            speechDetected = false,
            clipping = false,
            dbFs = -60f,
        ),
    )
    val liveLevel: StateFlow<FfiMicLevelSnapshot> = _liveLevel.asStateFlow()

    @SuppressLint("MissingPermission")
    suspend fun recordUtterance(
        inputGain: Float,
        vadRmsThreshold: Float,
        vadSilenceMs: Long,
        autoStopOnSilence: Boolean = true,
    ): RecordedMicTake = withContext(Dispatchers.IO) {
        stopRequested = false
        val minBufBytes = AudioRecord.getMinBufferSize(
            SAMPLE_RATE_HZ,
            AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_FLOAT,
        )
        val bufferBytes = max(minBufBytes, CHUNK_SAMPLES * 4 * 8)

        val recorder = AudioRecord(
            MediaRecorder.AudioSource.VOICE_RECOGNITION,
            SAMPLE_RATE_HZ,
            AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_FLOAT,
            bufferBytes,
        )
        if (recorder.state != AudioRecord.STATE_INITIALIZED) {
            recorder.release()
            throw IllegalStateException(
                "Could not open your microphone. Grant audio permission and try again.",
            )
        }

        activeRecord = recorder
        val captured = ArrayList<Float>(SAMPLE_RATE_HZ * 4)
        val chunk = FloatArray(CHUNK_SAMPLES)
        val gain = inputGain.coerceIn(0.25f, 3.0f)
        val threshold = vadRmsThreshold.coerceIn(0.005f, 0.25f)
        val silenceFramesRequired = max(10L, vadSilenceMs / 20L)

        var speechSeen = false
        var firstSpeechSample = 0
        var lastSpeechSample = 0
        var trailingSilentFrames = 0L
        var autoStopped = false
        val startMs = System.currentTimeMillis()

        try {
            recorder.startRecording()
            while (!stopRequested && currentCoroutineContext().isActive) {
                val read = recorder.read(chunk, 0, chunk.size, AudioRecord.READ_BLOCKING)
                if (read <= 0) continue

                for (i in 0 until read) {
                    val gained = (chunk[i] * gain).coerceIn(-1.0f, 1.0f)
                    captured.add(gained)
                }

                val snap = computeSnapshot(captured, captured.size - read, captured.size, threshold)
                _liveLevel.value = snap

                if (snap.speechDetected) {
                    if (!speechSeen) {
                        speechSeen = true
                        firstSpeechSample = max(0, captured.size - read)
                    }
                    lastSpeechSample = captured.size
                    trailingSilentFrames = 0L
                } else if (speechSeen) {
                    trailingSilentFrames += 1L
                    if (autoStopOnSilence && trailingSilentFrames >= silenceFramesRequired) {
                        autoStopped = true
                        break
                    }
                }

                if (System.currentTimeMillis() - startMs >= MAX_DURATION_MS) {
                    break
                }
            }
        } catch (ce: CancellationException) {
            throw ce
        } finally {
            runCatching { recorder.stop() }
            runCatching { recorder.release() }
            activeRecord = null
            _liveLevel.value = FfiMicLevelSnapshot(0f, 0f, 0f, false, false, -60f)
        }

        if (!speechSeen || captured.isEmpty()) {
            return@withContext RecordedMicTake(
                samples16kHz = emptyList(),
                speechDetected = false,
                autoStoppedBySilence = false,
            )
        }

        val startIdx = max(0, firstSpeechSample - PADDING_SAMPLES)
        val endIdx = minOf(captured.size, lastSpeechSample + PADDING_SAMPLES)
        val trimmed = if (endIdx > startIdx) captured.subList(startIdx, endIdx).toList() else captured
        RecordedMicTake(
            samples16kHz = trimmed,
            speechDetected = true,
            autoStoppedBySilence = autoStopped,
        )
    }

    @SuppressLint("MissingPermission")
    suspend fun monitorCalibration(
        inputGainProvider: () -> Float,
        vadThresholdProvider: () -> Float,
    ) = withContext(Dispatchers.IO) {
        stopRequested = false
        val minBufBytes = AudioRecord.getMinBufferSize(
            SAMPLE_RATE_HZ,
            AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_FLOAT,
        )
        val recorder = AudioRecord(
            MediaRecorder.AudioSource.VOICE_RECOGNITION,
            SAMPLE_RATE_HZ,
            AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_FLOAT,
            max(minBufBytes, CHUNK_SAMPLES * 4 * 4),
        )
        if (recorder.state != AudioRecord.STATE_INITIALIZED) {
            recorder.release()
            throw IllegalStateException("Microphone is unavailable for calibration.")
        }
        activeRecord = recorder
        val chunk = FloatArray(CHUNK_SAMPLES)
        try {
            recorder.startRecording()
            while (!stopRequested && currentCoroutineContext().isActive) {
                val read = recorder.read(chunk, 0, chunk.size, AudioRecord.READ_BLOCKING)
                if (read <= 0) continue
                val gain = inputGainProvider().coerceIn(0.25f, 3.0f)
                val gained = FloatArray(read) { idx -> (chunk[idx] * gain).coerceIn(-1f, 1f) }
                _liveLevel.value = computeArraySnapshot(gained, vadThresholdProvider())
            }
        } finally {
            runCatching { recorder.stop() }
            runCatching { recorder.release() }
            activeRecord = null
            _liveLevel.value = FfiMicLevelSnapshot(0f, 0f, 0f, false, false, -60f)
        }
    }

    fun stop() {
        stopRequested = true
        runCatching { activeRecord?.stop() }
    }

    private fun computeSnapshot(
        samples: List<Float>,
        start: Int,
        end: Int,
        threshold: Float,
    ): FfiMicLevelSnapshot {
        val count = (end - start).coerceAtLeast(1)
        var sumSq = 0.0
        var peak = 0f
        for (i in start until end) {
            val s = samples[i]
            if (s.isFinite()) {
                val abs = kotlin.math.abs(s)
                if (abs > peak) peak = abs
                sumSq += s.toDouble() * s.toDouble()
            }
        }
        val rms = sqrt(sumSq / count).toFloat()
        val dbFs = (20f * log10(rms.coerceAtLeast(1e-6f))).coerceIn(-60f, 0f)
        val ratio = ((dbFs + 60f) / 60f).coerceIn(0f, 1f)
        return FfiMicLevelSnapshot(
            rms = rms,
            peak = peak,
            meterRatio = ratio,
            speechDetected = rms >= threshold,
            clipping = peak >= 0.98f,
            dbFs = dbFs,
        )
    }

    private fun computeArraySnapshot(samples: FloatArray, threshold: Float): FfiMicLevelSnapshot {
        if (samples.isEmpty()) return FfiMicLevelSnapshot(0f, 0f, 0f, false, false, -60f)
        var sumSq = 0.0
        var peak = 0f
        for (s in samples) {
            if (s.isFinite()) {
                val abs = kotlin.math.abs(s)
                if (abs > peak) peak = abs
                sumSq += s.toDouble() * s.toDouble()
            }
        }
        val rms = sqrt(sumSq / samples.size).toFloat()
        val dbFs = (20f * log10(rms.coerceAtLeast(1e-6f))).coerceIn(-60f, 0f)
        val ratio = ((dbFs + 60f) / 60f).coerceIn(0f, 1f)
        return FfiMicLevelSnapshot(
            rms = rms,
            peak = peak,
            meterRatio = ratio,
            speechDetected = rms >= threshold,
            clipping = peak >= 0.98f,
            dbFs = dbFs,
        )
    }
}
