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

    /** The numbers of the pictures have 15 bits here, and come after three more. */
    @Test
    fun repeatsAPicture() {
        val linux = Format(format(0, "6742c0208c6805005ba6a0202020f08846a0", "68ce3c80"))
        fun ready(vararg units: String) = linux.ready(format(0, *units).drop(1).toByteArray()).toHexString()
        assertEquals("0000000165b8000411fffe3f000000016500782e00010479", ready("65b8000411fffe3f", "6500782e00010479"))
        assertEquals("0000000161e0007e411f", ready("61e0007e411f"))
        assertEquals("00000001619a00085000e118", linux.again()?.toHexString())
        assertEquals("00000001619a000c5000e118", linux.again()?.toHexString())
        // It was the third, and now it is the fifth.
        assertEquals("0000000161e0013e437e00000300", ready("61e000be437e00000300"))
        // The next that needs no others begins anew.
        ready("65b8000411fffe3f")
        assertEquals("0000000161e0007e411f", ready("61e0007e411f"))
        // Nothing refers to this one.
        ready("01e000be437e")
        assertEquals(null, linux.again())
    }

    @Test
    fun onlyRepeatsWhatItKnows() {
        // Of a Mac, with arithmetic coding.
        val mac = Format(format(0, "27640020ac13146014016e9a81010083c20109a0", "28ee3cb0"))
        assertEquals("0000000125b80400", mac.ready("0000000425b80400".hexToByteArray()).toHexString())
        assertEquals(null, mac.again())
        val hevc = Format(format(1, "42010101600000030090000003000003005da00240802f1c9e592a4932bc05a020000003002000000303c1"))
        assertEquals("000000012601af", hevc.ready("000000032601af".hexToByteArray()).toHexString())
        assertEquals(null, hevc.again())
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
