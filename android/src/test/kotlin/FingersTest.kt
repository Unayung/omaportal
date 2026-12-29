package io.github.unayung.omaportal

import org.junit.Assert.assertEquals
import org.junit.Test

class FingersTest {
    private val said = mutableListOf<String>()
    private val fingers = Fingers(object : Hands {
        override fun click(button: Int, x: Float, y: Float) = say("click $button", x, y)
        override fun held() = say("held")
        override fun grab(x: Float, y: Float) = say("grab", x, y)
        override fun drag(x: Float, y: Float) = say("drag", x, y)
        override fun drop(x: Float, y: Float) = say("drop", x, y)
        override fun scroll(phase: Int, up: Int, left: Int, x: Float, y: Float) = say("scroll $phase $up $left", x, y)
    })

    private fun say(what: String, vararg place: Float) {
        said += (listOf(what) + place.map { it.toInt() }).joinToString(" ")
    }

    private fun heard(vararg expected: String) {
        assertEquals(expected.toList(), said)
        said.clear()
    }

    private fun at(vararg places: Pair<Int, Int>) = places.map { (x, y) -> x.toFloat() to y.toFloat() }

    @Test
    fun tap() {
        fingers.down(0, at(10 to 20))
        fingers.move(20, at(13 to 22))
        fingers.end(80)
        heard("click 0 10 20")
        // Even a slow one, if nobody has said that it is held.
        fingers.down(1000, at(10 to 20))
        fingers.end(1340)
        heard("click 0 10 20")
    }

    @Test
    fun tapWithTwo() {
        fingers.down(0, at(10 to 20))
        fingers.down(30, at(10 to 20, 30 to 40))
        fingers.up(at(30 to 40))
        fingers.end(120)
        heard("click 1 20 30")
        // They come and go one after the other, so there is time to hold one. It isn't.
        fingers.down(1000, at(10 to 20))
        fingers.down(1030, at(10 to 20, 30 to 40))
        fingers.hold()
        fingers.up(at(10 to 20))
        fingers.end(1700)
        heard()
        fingers.down(2000, at(10 to 20))
        fingers.down(2010, at(10 to 20, 30 to 40))
        fingers.down(2020, at(10 to 20, 30 to 40, 50 to 60))
        fingers.up(at(10 to 20, 30 to 40))
        fingers.up(at(10 to 20))
        fingers.end(2100)
        heard()
    }

    @Test
    fun holdAndLetGo() {
        fingers.down(0, at(10 to 20))
        fingers.hold()
        fingers.move(400, at(14 to 20))
        fingers.end(500)
        heard("held", "click 1 10 20")
    }

    @Test
    fun holdAndDrag() {
        fingers.down(0, at(10 to 20))
        fingers.hold()
        fingers.move(400, at(30 to 20))
        fingers.move(420, at(50 to 25))
        fingers.end(440)
        heard("held", "grab 10 20", "drag 30 20", "drag 50 25", "drop 50 25")
        fingers.down(1000, at(10 to 20))
        fingers.hold()
        fingers.move(1400, at(30 to 20))
        fingers.cancel(1500)
        heard("held", "grab 10 20", "drag 30 20", "drop 30 20")
    }

    @Test
    fun scroll() {
        fingers.down(0, at(100 to 100))
        fingers.move(10, at(100 to 105))
        fingers.move(20, at(100 to 110))
        // It was a scroll before anybody held anything.
        fingers.hold()
        fingers.move(30, at(100 to 130))
        fingers.move(40, at(98 to 150))
        fingers.move(50, at(98 to 170))
        fingers.end(55)
        // 40 points in the 25 ms since the first of them.
        heard("scroll 1 0 0 100 100", "scroll 2 20 0 100 100", "scroll 2 20 -2 100 100", "scroll 2 20 0 100 100", "scroll 4 1600 -80 100 100")
    }

    @Test
    fun aRestingFingerThrowsNothing() {
        fingers.down(0, at(100 to 100))
        fingers.move(10, at(100 to 120))
        fingers.move(20, at(100 to 140))
        fingers.end(80)
        heard("scroll 1 0 0 100 100", "scroll 2 20 0 100 100", "scroll 4 0 0 100 100")
    }

    @Test
    fun fingersComeAndGoWithoutAJump() {
        fingers.down(0, at(100 to 100))
        fingers.move(10, at(100 to 120))
        fingers.down(20, at(100 to 120, 200 to 300))
        fingers.move(30, at(100 to 130, 200 to 310))
        fingers.up(at(200 to 310))
        fingers.move(40, at(200 to 315))
        fingers.cancel(200)
        heard("scroll 1 0 0 100 100", "scroll 2 10 0 100 100", "scroll 2 5 0 100 100", "scroll 4 0 0 100 100")
    }

    @Test
    fun smallStepsAddUp() {
        fingers.down(0, at(100 to 100))
        fingers.move(10, at(100 to 120))
        for (i in 1..5) fingers.move(10L + 10 * i, listOf(100f to 120 + 0.4f * i))
        fingers.cancel(200)
        heard("scroll 1 0 0 100 100", "scroll 2 1 0 100 100", "scroll 2 1 0 100 100", "scroll 4 0 0 100 100")
    }
}
