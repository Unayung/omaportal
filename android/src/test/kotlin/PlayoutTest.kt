package io.github.unayung.omaportal

import java.nio.ShortBuffer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class PlayoutTest {
    private val playout = Playout()

    private fun push(count: Int = Playout.PACKET, value: Int = 1000) = playout.push(ShortBuffer.wrap(ShortArray(2 * count) { value.toShort() }))

    private fun pull(count: Int = Playout.PACKET) = ShortArray(2 * count).also(playout::pull).filterIndexed { i, _ -> i % 2 == 0 }.map(Short::toInt)

    @Test
    fun onePacketStaysBehind() {
        push()
        assertTrue(pull().all { it == 0 })
        push()
        val heard = pull()
        // It fades in, and stays.
        assertEquals(0, heard[0])
        assertTrue(heard.zipWithNext().all { (a, b) -> a <= b })
        assertEquals(1000, heard.last())
        assertEquals(0, playout.starved)
    }

    @Test
    fun whatIsMissingFadesOut() {
        push()
        pull()
        val heard = pull(2 * Playout.PACKET)
        assertEquals(1000, heard[Playout.PACKET / 2])
        val end = heard.take(Playout.PACKET).takeLast(96)
        assertTrue(end.zipWithNext().all { (a, b) -> a >= b })
        assertTrue(end.last() <= 1000 / 96)
        assertTrue(heard.drop(Playout.PACKET).all { it == 0 })
        assertEquals(Playout.PACKET, playout.starved)
    }

    @Test
    fun muchAtOnceIsOld() {
        repeat(12) { push(value = it * 100) }
        assertTrue(playout.waiting <= 5 * Playout.PACKET)
        assertTrue(pull().last() >= 700)
    }

    @Test
    fun aLastingReserveShrinks() {
        repeat(6) { push() }
        val before = playout.waiting
        repeat(210) {
            pull()
            push()
        }
        assertTrue(playout.waiting < before)
        assertEquals(0, playout.starved)
    }
}
