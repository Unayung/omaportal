package io.github.unayung.omaportal

import android.view.KeyEvent
import org.junit.Assert.assertEquals
import org.junit.Test

class PadTest {
    @Test
    fun buttons() {
        assertEquals(setOf<Int>(), Pad.keys(Pad.State()))
        val pressed = setOf(KeyEvent.KEYCODE_BUTTON_A, KeyEvent.KEYCODE_BUTTON_START, KeyEvent.KEYCODE_DPAD_UP)
        assertEquals(setOf(40, Keys.RETURN, Keys.UP), Pad.keys(Pad.State(pressed)))
        assertEquals(setOf(6), Pad.keys(Pad.State(left = 1f)))
        // Many say both.
        assertEquals(setOf(8), Pad.keys(Pad.State(setOf(KeyEvent.KEYCODE_BUTTON_R2), right = 1f)))
        assertEquals(setOf(Keys.LEFT, Keys.DOWN), Pad.keys(Pad.State(hatX = -1f, hatY = 1f)))
    }

    @Test
    fun stick() {
        val (w, a, s, d) = listOf(13, 0, 1, 2)
        for ((x, y, keys) in listOf(
            Triple(0f, -1f, setOf(w)), Triple(1f, -1f, setOf(w, d)), Triple(1f, 0f, setOf(d)), Triple(1f, 1f, setOf(d, s)),
            Triple(0f, 1f, setOf(s)), Triple(-1f, 1f, setOf(s, a)), Triple(-1f, 0f, setOf(a)), Triple(-1f, -0.01f, setOf(a)),
            Triple(-1f, -1f, setOf(a, w)), Triple(0.2f, 0.2f, setOf()),
        )) assertEquals("$x $y", keys, Pad.keys(Pad.State(x = x, y = y)))
        // It lets go later than it starts.
        assertEquals(setOf<Int>(), Pad.keys(Pad.State(x = 0.35f)))
        assertEquals(setOf(d), Pad.keys(Pad.State(x = 0.35f), setOf(d)))
    }
}
