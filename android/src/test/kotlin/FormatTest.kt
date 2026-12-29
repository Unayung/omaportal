package io.github.unayung.omaportal

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class FormatTest {
    /** As Event.FORMAT brings them. */
    private fun format(kind: Int, vararg units: String): ByteArray =
        byteArrayOf(kind.toByte()) + units.map { it.hexToByteArray() }.fold(byteArrayOf()) { all, unit -> all + byteArrayOf(0, 0, 0, unit.size.toByte()) + unit }

    @Test
    fun ofAComputerWithLinux() {
        val format = Format(format(0, "6742c0298c6804805fe4e6a0202020f08846a0", "68ce3c80"))
        assertEquals("video/avc", format.type)
        assertEquals(1146 to 752, format.size)
        assertEquals(2, format.sets.size)
        assertArrayEquals("0000000168ce3c80".hexToByteArray(), format.sets[1])
    }

    @Test
    fun ofX264() {
        val format = Format(format(0, "67640028acb200f0044fcb8088000003000800000301e078c19240", "68ebc3cb22c0"))
        assertEquals(1920 to 1080, format.size)
    }

    @Test
    fun ofX265() {
        val sets = arrayOf("40010c01ffff01600000030090000003000003005d928090", "42010101600000030090000003000003005da00240802f1c9e592a4932bc05a020000003002000000303c1", "4401c172b46240")
        val format = Format(format(1, *sets))
        assertEquals("video/hevc", format.type)
        assertEquals(1146 to 752, format.size)
        assertArrayEquals(sets.joinToString("") { "00000001$it" }.hexToByteArray(), format.sets.single())
    }

    @Test
    fun picturesOnTheirOwn() {
        val h264 = Format(format(0, "6742c0298c6804805fe4e6a0202020f08846a0", "68ce3c80"))
        assertTrue(h264.standsAlone("0000000265b8000000026501".hexToByteArray()))
        assertFalse(h264.standsAlone("0000000261b8".hexToByteArray()))
        val hevc = Format(format(1, "42010101600000030090000003000003005da00240802f1c9e592a4932bc05a020000003002000000303c1"))
        assertTrue(hevc.standsAlone("000000032601af".hexToByteArray()))
        assertFalse(hevc.standsAlone("000000030201af".hexToByteArray()))
    }

    @Test
    fun startCodes() {
        val picture = "0000000265b80000000361aabb".hexToByteArray()
        Format.mark(picture)
        assertEquals("0000000165b80000000161aabb", picture.toHexString())
    }

    @Test
    fun sizesToAskFor() {
        fun size(width: Int, height: Int, density: Float) = Picture.pixels(width, height, density)?.run { listOf(this.width, this.height, scale) }
        assertEquals(listOf(2560, 1504, 240), size(2560, 1505, 2f))
        // Not smaller than the protocol allows, but as small for the app.
        assertEquals(listOf(800, 400, 480), size(400, 200, 2f))
        assertEquals(listOf(4096, 2048, 192), size(8192, 4096, 3.2f))
        assertEquals(null, size(0, 100, 2f))
        assertEquals(null, size(10000, 500, 2f))
    }
}
