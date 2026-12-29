package io.github.unayung.omaportal

import android.media.MediaCodec
import android.media.MediaFormat
import android.os.Handler
import android.os.HandlerThread
import android.os.Process
import android.view.Surface
import java.nio.ByteBuffer
import java.util.concurrent.CountDownLatch

/** Turns compressed pictures into ones on the screen, with the device's own chip. */
class Decoder(private val hears: Hears) {
    /** On the thread of the decoder. */
    interface Hears {
        fun shown(geometry: Long, width: Int, height: Int)

        /** The host may send one more. Each picture gets this, in order, even if nobody saw it. */
        fun done(id: Long, us: Long)

        fun failed(why: String)
    }

    private class Frame(val id: Long, val geometry: Long, val data: ByteArray) {
        val came = System.nanoTime()
        val stamp get() = came / 1000
    }

    private val worker = HandlerThread("pictures", Process.THREAD_PRIORITY_DISPLAY).apply { start() }
    private val handler = Handler(worker.looper)
    private var surface: Surface? = null
    private var format: Format? = null
    private var codec: MediaCodec? = null
    private var size = 0 to 0

    /** Before the codec and in it. */
    private val waiting = ArrayDeque<Frame>()
    private val inside = ArrayDeque<Frame>()
    private val inputs = ArrayDeque<Int>()
    private var first = false

    /** Brings the last picture out of a decoder that keeps some, see Format.again. */
    private var pushes = 0
    private val push = object : Runnable {
        override fun run() {
            val codec = codec ?: return
            // None needs more than 16 at once.
            if (inside.isEmpty() || pushes == 16) return
            if (inputs.isNotEmpty()) {
                val picture = format!!.again() ?: return
                val index = inputs.removeFirst()
                pushes++
                codec.getInputBuffer(index)!!.put(picture)
                codec.queueInputBuffer(index, 0, picture.size, inside.last().stamp + pushes, 0)
            }
            handler.postDelayed(this, 10)
        }
    }

    /** Returns once nothing uses the old one anymore. */
    fun show(on: Surface?) {
        val done = CountDownLatch(1)
        val posted = handler.post {
            stop()
            surface = on
            start()
            done.countDown()
        }
        if (posted) done.await()
    }

    /** What Event.FORMAT says. */
    fun learn(data: ByteArray) {
        handler.post {
            stop()
            format = Format(data)
            start()
        }
    }

    fun decode(id: Long, geometry: Long, data: ByteArray) {
        val frame = Frame(id, geometry, data)
        handler.post {
            waiting.addLast(frame)
            if (codec == null) finish() else feed()
        }
    }

    fun end() {
        handler.post {
            stop()
            worker.quitSafely()
        }
    }

    private fun start() {
        val (surface, format) = (surface ?: return) to (format ?: return)
        val (width, height) = format.size ?: return hears.failed("It sends pictures that this app doesn't know.")
        var new: MediaCodec? = null
        try {
            new = MediaCodec.createDecoderByType(format.type)
            new.setCallback(Calls(), handler)
            val wanted = MediaFormat.createVideoFormat(format.type, width, height)
            format.sets.forEachIndexed { i, sets -> wanted.setByteBuffer("csd-$i", ByteBuffer.wrap(sets)) }
            // Large enough for a picture that hardly gets smaller.
            wanted.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, maxOf(1 shl 20, width * height / 2))
            wanted.setInteger(MediaFormat.KEY_PRIORITY, 0)
            val able = new.codecInfo.getCapabilitiesForType(format.type)
            // The name of FEATURE_LowLatency and KEY_LOW_LATENCY, which came with Android 11.
            if (able.isFeatureSupported("low-latency")) wanted.setInteger("low-latency", 1)
            new.configure(wanted, surface, null, 0)
            new.start()
            codec = new
            first = true
        } catch (_: Exception) {
            // Each device has its own reasons, and none that would help the user.
            new?.release()
            hears.failed("This device can't show pictures of $width × $height.")
        }
    }

    private fun stop() {
        codec?.release()
        codec = null
        inputs.clear()
        finish()
    }

    /** Nobody will see these. */
    private fun finish() {
        (inside + waiting).forEach { hears.done(it.id, 0) }
        inside.clear()
        waiting.clear()
    }

    private fun feed() {
        val codec = codec ?: return
        while (waiting.isNotEmpty() && inputs.isNotEmpty()) {
            val frame = waiting.removeFirst()
            val alone = format!!.standsAlone(frame.data)
            if (first && !alone) {
                hears.done(frame.id, 0)
                continue
            }
            first = false
            val index = inputs.removeFirst()
            inside.addLast(frame)
            val room = codec.getInputBuffer(index)!!
            val data = format!!.ready(frame.data)
            if (room.capacity() < data.size) return fail()
            room.put(data)
            codec.queueInputBuffer(index, 0, data.size, frame.stamp, if (alone) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0)
            pushes = 0
            handler.removeCallbacks(push)
            handler.postDelayed(push, PATIENCE)
        }
    }

    /** The next one that needs no others can be far away. */
    private fun fail() {
        stop()
        hears.failed("This device can't show these pictures.")
    }

    private inner class Calls : MediaCodec.Callback() {
        override fun onInputBufferAvailable(from: MediaCodec, index: Int) {
            if (from !== codec) return
            inputs.addLast(index)
            feed()
        }

        override fun onOutputBufferAvailable(from: MediaCodec, index: Int, info: MediaCodec.BufferInfo) {
            if (from !== codec) return
            // At once. If there are several for one refresh, the screen takes the last.
            from.releaseOutputBuffer(index, System.nanoTime())
            while (inside.isNotEmpty() && inside.first().stamp <= info.presentationTimeUs) {
                val frame = inside.removeFirst()
                hears.done(frame.id, (System.nanoTime() - frame.came) / 1000)
                if (frame.stamp == info.presentationTimeUs) hears.shown(frame.geometry, size.first, size.second)
            }
        }

        override fun onOutputFormatChanged(from: MediaCodec, format: MediaFormat) {
            if (from !== codec) return
            fun number(name: String, or: Int) = if (format.containsKey(name)) format.getInteger(name) else or
            // Only a part of what the chip works on is the picture.
            val (width, height) = format.getInteger(MediaFormat.KEY_WIDTH) to format.getInteger(MediaFormat.KEY_HEIGHT)
            size = number("crop-right", width - 1) - number("crop-left", 0) + 1 to number("crop-bottom", height - 1) - number("crop-top", 0) + 1
        }

        override fun onError(from: MediaCodec, e: MediaCodec.CodecException) {
            if (from === codec) fail()
        }
    }

    private companion object {
        /** Most decoders need less for a picture, in milliseconds. */
        const val PATIENCE = 40L
    }
}
