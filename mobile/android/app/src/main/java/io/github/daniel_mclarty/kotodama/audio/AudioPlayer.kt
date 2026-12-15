// SPDX-License-Identifier: MPL-2.0

package io.github.daniel_mclarty.kotodama.audio

import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.withContext
import uniffi.kotodama_ffi.FfiDecodedAudioChunk
import kotlin.coroutines.coroutineContext
import kotlin.math.max

class AudioPlayer {
    @Volatile
    private var activeTrack: AudioTrack? = null

    @Volatile
    private var stopRequested = false

    suspend fun playChunk(chunk: FfiDecodedAudioChunk) = withContext(Dispatchers.IO) {
        if (chunk.samples.isEmpty() || chunk.sampleRate == 0u) return@withContext
        stopRequested = false

        val pcm = chunk.samples.toFloatArray()
        val sampleRate = chunk.sampleRate.toInt()
        val minBuf = AudioTrack.getMinBufferSize(
            sampleRate,
            AudioFormat.CHANNEL_OUT_MONO,
            AudioFormat.ENCODING_PCM_FLOAT,
        )
        val byteLen = pcm.size * 4
        val track = AudioTrack.Builder()
            .setAudioAttributes(
                AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                    .build(),
            )
            .setAudioFormat(
                AudioFormat.Builder()
                    .setEncoding(AudioFormat.ENCODING_PCM_FLOAT)
                    .setSampleRate(sampleRate)
                    .setChannelMask(AudioFormat.CHANNEL_OUT_MONO)
                    .build(),
            )
            .setTransferMode(AudioTrack.MODE_STATIC)
            .setBufferSizeInBytes(max(minBuf, byteLen))
            .build()

        activeTrack = track
        try {
            track.write(pcm, 0, pcm.size, AudioTrack.WRITE_BLOCKING)
            track.play()
            val expectedDurationMs = (pcm.size * 1000L) / sampleRate.toLong()
            val deadline = System.currentTimeMillis() + expectedDurationMs + 150L
            while (!stopRequested &&
                coroutineContext.isActive &&
                System.currentTimeMillis() < deadline &&
                track.playbackHeadPosition < pcm.size
            ) {
                delay(25L)
            }
        } catch (ce: CancellationException) {
            throw ce
        } finally {
            runCatching { track.pause() }
            runCatching { track.flush() }
            runCatching { track.release() }
            activeTrack = null
        }
    }

    fun stop() {
        stopRequested = true
        runCatching {
            activeTrack?.let {
                it.pause()
                it.flush()
            }
        }
    }
}
