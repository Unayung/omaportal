package io.github.unayung.omaportal

import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import android.media.MediaCodec
import android.media.MediaFormat
import android.os.Handler
import android.os.HandlerThread
import android.os.Process
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.ShortBuffer
import kotlin.concurrent.thread

/**
 * What waits to be heard, in stereo. As in the viewer for computers, one packet is kept back
 * for those that come late, and sound fades instead of breaking off.
 */
class Playout {
    private val sound = ShortArray(2 * ROOM)
    private var first = 0
    private var gain = FADE

    // The least that waited here since the last look, and how long ago that was.
    private var lowest = Int.MAX_VALUE
    private var played = 0

    var waiting = 0
        private set
    var starved = 0
        private set

    private fun at(i: Int) = 2 * ((first + i) and (ROOM - 1))

    @Synchronized
    fun push(samples: ShortBuffer) {
        val count = samples.remaining() / 2
        if (count == 0 || waiting + count + PACKET > ROOM) return
        val starting = waiting == 0
        if (starting) {
            for (i in 0 until PACKET) for (side in 0..1) sound[at(i) + side] = 0
            waiting = PACKET
            gain = FADE
        }
        for (i in 0 until count) {
            val part = if (starting && i < FADE) i.toFloat() / FADE else 1f
            for (side in 0..1) sound[at(waiting + i) + side] = (samples.get() * part).toInt().toShort()
        }
        waiting += count
        // Much of it at once is old by now, so go on with the newest. A little stays until
        // nothing has needed it for a while.
        var skip = 0
        if (waiting > LONGEST) {
            skip = waiting - 2 * PACKET
        } else if (played >= MEMORY) {
            if (lowest > 2 * PACKET && lowest != Int.MAX_VALUE) skip = lowest - PACKET
            lowest = Int.MAX_VALUE
            played = 0
        }
        if (skip == 0) return
        for (i in 0 until FADE) for (side in 0..1) {
            val (old, new) = sound[at(i) + side] to sound[at(skip + i) + side]
            sound[at(skip + i) + side] = (old + (new - old) * i / FADE).toShort()
        }
        first = (first + skip) and (ROOM - 1)
        waiting -= skip
    }

    /** What is missing stays silent. */
    @Synchronized
    fun pull(into: ShortArray) {
        val count = into.size / 2
        val there = minOf(count, waiting)
        for (i in 0 until there) {
            val place = at(0)
            first = (first + 1) and (ROOM - 1)
            waiting--
            gain = minOf(gain + 1, FADE, waiting)
            for (side in 0..1) into[2 * i + side] = (sound[place + side] * gain / FADE).toShort()
        }
        into.fill(0, 2 * there)
        if (there > 0) starved += count - there
        lowest = minOf(lowest, waiting)
        played += count
    }

    companion object {
        const val PACKET = 960 // 20 ms at 48 kHz
        private const val FADE = 96 // 2 ms
        private const val LONGEST = 10 * PACKET
        private const val MEMORY = 200 * PACKET // 4 s
        private const val ROOM = 1 shl 15
    }
}

/** Plays the sound of one stream: Opus in stereo. */
class Sound {
    val playout = Playout()
    private val worker = HandlerThread("sound", Process.THREAD_PRIORITY_AUDIO).apply { start() }
    private val handler = Handler(worker.looper)
    private var codec: MediaCodec? = null
    private val packets = ArrayDeque<ByteArray>()
    private val inputs = ArrayDeque<Int>()

    @Volatile
    private var playing = false

    @Volatile
    private var ended = false

    /** On the thread of the stream. */
    fun play(packet: ByteArray) {
        handler.post {
            if (ended) return@post
            if (codec == null) codec = decoder()
            packets.addLast(packet)
            feed()
        }
    }

    private fun decoder(): MediaCodec {
        val format = MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_OPUS, RATE, 2)
        // The head of an Opus stream: version 1, two channels, nothing to skip, and the rate.
        val head = ByteBuffer.allocate(19).order(ByteOrder.LITTLE_ENDIAN)
        head.put("OpusHead".encodeToByteArray()).put(1).put(2).putShort(0).putInt(RATE).putShort(0).put(0).flip()
        format.setByteBuffer("csd-0", head)
        // How much to skip at first, and after a jump, in nanoseconds.
        for (name in listOf("csd-1", "csd-2")) format.setByteBuffer(name, ByteBuffer.allocate(8))
        val codec = MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_AUDIO_OPUS)
        codec.setCallback(object : MediaCodec.Callback() {
            override fun onInputBufferAvailable(codec: MediaCodec, index: Int) {
                inputs.addLast(index)
                feed()
            }

            override fun onOutputBufferAvailable(codec: MediaCodec, index: Int, info: MediaCodec.BufferInfo) {
                codec.getOutputBuffer(index)?.let { playout.push(it.order(ByteOrder.nativeOrder()).asShortBuffer()) }
                codec.releaseOutputBuffer(index, false)
                start()
            }

            override fun onError(codec: MediaCodec, e: MediaCodec.CodecException) = stop()

            override fun onOutputFormatChanged(codec: MediaCodec, format: MediaFormat) {}
        }, handler)
        codec.configure(format, null, null, 0)
        codec.start()
        return codec
    }

    private fun feed() {
        val codec = codec ?: return
        while (packets.isNotEmpty() && inputs.isNotEmpty()) {
            val (packet, index) = packets.removeFirst() to inputs.removeFirst()
            codec.getInputBuffer(index)?.put(packet)
            codec.queueInputBuffer(index, 0, packet.size, 0, 0)
        }
    }

    /** The next packet starts anew. */
    private fun stop() {
        codec?.release()
        codec = null
        packets.clear()
        inputs.clear()
    }

    /**
     * Begins with the first sound and ends when there is none for a while, so silent streams
     * leave the speaker alone.
     */
    private fun start() {
        if (playing || ended) return
        playing = true
        thread(name = "speaker") {
            Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO)
            val format = AudioFormat.Builder().setSampleRate(RATE).setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO).build()
            val track = AudioTrack.Builder().setAudioFormat(format)
                .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).build())
                .setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
                .setBufferSizeInBytes(AudioTrack.getMinBufferSize(RATE, format.channelMask, format.encoding))
                .build()
            track.play()
            val part = ShortArray(2 * PART)
            var silent = 0
            while (!ended && silent < QUIET) {
                silent = if (playout.waiting == 0) silent + PART else 0
                playout.pull(part)
                if (track.write(part, 0, part.size) < 0) break
            }
            track.release()
            playing = false
        }
    }

    fun end() {
        ended = true
        handler.post {
            stop()
            worker.quitSafely()
        }
    }

    private companion object {
        const val RATE = 48000
        const val PART = 240 // 5 ms
        const val QUIET = 5 * RATE
    }
}
