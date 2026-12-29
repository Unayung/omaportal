package io.github.unayung.omaportal

import kotlin.math.hypot

/** What fingers do on the picture, in points of this device. */
interface Hands {
    fun click(button: Int, x: Float, y: Float)

    /** From now on, moving drags. Without that, it is a click with the right button. */
    fun held()

    fun grab(x: Float, y: Float)

    fun drag(x: Float, y: Float)

    fun drop(x: Float, y: Float)

    /** The phases of the command W. The last has the speed in points per second. */
    fun scroll(phase: Int, up: Int, left: Int, x: Float, y: Float)
}

/** Counts points, and how fast they came in the end. */
class Scroll(private val does: Hands) {
    private class Step(val time: Long, val x: Float, val y: Float)

    private val trail = ArrayDeque<Step>()
    private var rest = 0f to 0f
    private var at = 0f to 0f

    fun begin(x: Float, y: Float) {
        trail.clear()
        rest = 0f to 0f
        at = x to y
        does.scroll(BEGAN, 0, 0, x, y)
    }

    fun move(time: Long, x: Float, y: Float) {
        trail.addLast(Step(time, x, y))
        while (time - trail.first().time > RECENT) trail.removeFirst()
        val (left, up) = rest.first + x to rest.second + y
        rest = left - left.toInt() to up - up.toInt()
        if (left.toInt() != 0 || up.toInt() != 0) does.scroll(MOVED, up.toInt(), left.toInt(), at.first, at.second)
    }

    fun end(time: Long) {
        // A finger that lies still for a moment doesn't throw anything.
        val still = trail.isEmpty() || time - trail.last().time > STILL
        val spent = if (still) 0 else time - trail.first().time
        fun speed(way: (Step) -> Float) = if (spent <= 0) 0 else (trail.drop(1).sumOf { way(it).toDouble() } * 1000 / spent).toInt()
        does.scroll(ENDED, speed(Step::y), speed(Step::x), at.first, at.second)
    }

    private companion object {
        const val BEGAN = 1
        const val MOVED = 2
        const val ENDED = 4
        const val RECENT = 100
        const val STILL = 40
    }
}

/**
 * Tells what fingers mean: a tap, a tap with two, holding, or scrolling. Times are
 * milliseconds. Somebody has to call `hold` after HOLD of them.
 */
class Fingers(private val does: Hands) {
    private enum class Way { NONE, HELD, DRAGS, SCROLLS, OVER }

    private val scroll = Scroll(does)
    private var way = Way.OVER
    private var began = 0L
    private var most = 0

    /** Between the fingers: at first, now, and with the most of them. */
    private var start = 0f to 0f
    private var last = 0f to 0f
    private var middle = 0f to 0f

    fun down(time: Long, fingers: List<Pair<Float, Float>>) {
        if (fingers.size == 1) {
            began = time
            most = 0
            way = Way.NONE
            start = fingers.middle()
        } else {
            start = start.first + fingers.middle().first - last.first to start.second + fingers.middle().second - last.second
        }
        last = fingers.middle()
        if (fingers.size > most) {
            most = fingers.size
            middle = last
        }
    }

    fun move(time: Long, fingers: List<Pair<Float, Float>>) {
        val now = fingers.middle()
        val far = hypot(now.first - start.first, now.second - start.second) > SLOP
        when (way) {
            Way.NONE -> if (far) {
                way = Way.SCROLLS
                scroll.begin(start.first, start.second)
            }
            Way.HELD -> if (far) {
                way = Way.DRAGS
                does.grab(start.first, start.second)
                does.drag(now.first, now.second)
            }
            Way.DRAGS -> does.drag(now.first, now.second)
            Way.SCROLLS -> scroll.move(time, now.first - last.first, now.second - last.second)
            Way.OVER -> {}
        }
        last = now
    }

    /** One of several leaves, and these stay. */
    fun up(fingers: List<Pair<Float, Float>>) {
        val now = fingers.middle()
        start = start.first + now.first - last.first to start.second + now.second - last.second
        last = now
    }

    /** The last one leaves. */
    fun end(time: Long) {
        when (way) {
            Way.NONE -> if (most == 1) {
                does.click(0, middle.first, middle.second)
            } else if (most == 2 && time - began < TAP) {
                does.click(1, middle.first, middle.second)
            }
            Way.HELD -> does.click(1, start.first, start.second)
            Way.DRAGS -> does.drop(last.first, last.second)
            Way.SCROLLS -> scroll.end(time)
            Way.OVER -> {}
        }
        way = Way.OVER
    }

    fun hold() {
        if (way != Way.NONE || most != 1) return
        way = Way.HELD
        does.held()
    }

    /** Somebody else takes these fingers. */
    fun cancel(time: Long) {
        if (way == Way.DRAGS || way == Way.SCROLLS) end(time)
        way = Way.OVER
    }

    private fun List<Pair<Float, Float>>.middle() =
        (sumOf { it.first.toDouble() } / size).toFloat() to (sumOf { it.second.toDouble() } / size).toFloat()

    companion object {
        const val HOLD = 350L
        private const val TAP = 500
        private const val SLOP = 8
    }
}
