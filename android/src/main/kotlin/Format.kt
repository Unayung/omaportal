package io.github.unayung.omaportal

import java.io.ByteArrayOutputStream

/** What Event.FORMAT says: the kind of the pictures, and the parameter sets in front of them. */
class Format(data: ByteArray) {
    private val hevc = data[0].toInt() == 1
    val type = if (hevc) "video/hevc" else "video/avc"

    /** As MediaCodec wants them: apart for H.264, and all in one for HEVC. */
    val sets: List<ByteArray>
    val size: Pair<Int, Int>?

    init {
        val all = data.copyOfRange(1, data.size)
        val units = units(all)
        mark(all)
        sets = if (hevc) listOf(all) else units.map { all.copyOfRange(it.first - 4, it.last + 1) }
        val rules = units.map { all.sliceArray(it) }.firstOrNull { if (hevc) kind(it[0]) == 33 else kind(it[0]) == 7 }
        size = rules?.let { if (hevc) hevcSize(Bits(it, 2)) else h264Size(Bits(it, 1)) }
    }

    private fun kind(first: Byte) = if (hevc) first.toInt() shr 1 and 63 else first.toInt() and 31

    /** Whether this picture needs no others before it. */
    fun standsAlone(picture: ByteArray) =
        units(picture).any { kind(picture[it.first]) in if (hevc) 16..21 else 5..5 }

    companion object {
        /** Each comes after its length of four bytes. */
        private fun units(data: ByteArray): List<IntRange> {
            val units = mutableListOf<IntRange>()
            var at = 0
            while (at + 4 < data.size) {
                val length = (0..3).fold(0) { sum, i -> sum shl 8 or (data[at + i].toInt() and 255) }
                units += at + 4 until at + 4 + length
                at += 4 + length
            }
            return units
        }

        /** Puts a start code where each length was. */
        fun mark(data: ByteArray) {
            for (unit in units(data)) for (i in 1..4) data[unit.first - i] = if (i == 1) 1 else 0
        }
    }
}

/** Reads a parameter set bit by bit, after its head. */
private class Bits(unit: ByteArray, head: Int) {
    private val data: ByteArray
    private var at = 8 * head

    init {
        // A 3 after two zeros only keeps them from looking like a start code.
        val clean = ByteArrayOutputStream()
        var zeros = 0
        for (byte in unit) {
            if (zeros >= 2 && byte.toInt() == 3) {
                zeros = 0
                continue
            }
            zeros = if (byte.toInt() == 0) zeros + 1 else 0
            clean.write(byte.toInt())
        }
        data = clean.toByteArray()
    }

    fun skip(count: Int) {
        at += count
    }

    fun bits(count: Int) = (1..count).fold(0) { sum, _ ->
        val bit = data[at / 8].toInt() shr 7 - at % 8 and 1
        at++
        sum shl 1 or bit
    }

    fun flag() = bits(1) == 1

    /** One with as many zeros in front as it has bits after the first. */
    fun number(): Int {
        var zeros = 0
        while (!flag()) zeros++
        return (1 shl zeros) - 1 + bits(zeros)
    }
}

// Both follow the standards, ITU-T H.264 7.3.2.1.1 and H.265 7.3.2.2, as far as the size.

private fun h264Size(set: Bits): Pair<Int, Int> {
    val profile = set.bits(8)
    set.skip(16)
    set.number()
    var chroma = 1
    if (profile in listOf(100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135)) {
        chroma = set.number()
        if (chroma == 3) set.skip(1)
        set.number()
        set.number()
        set.skip(1)
        if (set.flag()) {
            for (list in 0 until if (chroma == 3) 12 else 8) {
                if (!set.flag()) continue
                var (last, next) = 8 to 8
                repeat(if (list < 6) 16 else 64) {
                    if (next != 0) {
                        val code = set.number()
                        next = (last + (if (code % 2 == 1) (code + 1) / 2 else -code / 2) + 256) % 256
                    }
                    if (next != 0) last = next
                }
            }
        }
    }
    set.number()
    when (set.number()) {
        0 -> set.number()
        1 -> {
            set.skip(1)
            set.number()
            set.number()
            repeat(set.number()) { set.number() }
        }
    }
    set.number()
    set.skip(1)
    val width = 16 * (set.number() + 1)
    val rows = set.number() + 1
    val fields = if (set.flag()) 1 else 2
    if (fields == 2) set.skip(1)
    set.skip(1)
    var (x, y) = 0 to 0
    if (set.flag()) {
        x = (set.number() + set.number()) * if (chroma in 1..2) 2 else 1
        y = (set.number() + set.number()) * (if (chroma == 1) 2 else 1) * fields
    }
    return width - x to 16 * rows * fields - y
}

private fun hevcSize(set: Bits): Pair<Int, Int> {
    set.skip(4)
    val layers = set.bits(3)
    set.skip(1 + 88 + 8)
    val more = List(layers) { set.flag() to set.flag() }
    if (layers > 0) set.skip(2 * (8 - layers))
    for ((profile, level) in more) set.skip((if (profile) 88 else 0) + if (level) 8 else 0)
    set.number()
    val chroma = set.number()
    if (chroma == 3) set.skip(1)
    val (width, height) = set.number() to set.number()
    var (x, y) = 0 to 0
    if (set.flag()) {
        x = (set.number() + set.number()) * if (chroma in 1..2) 2 else 1
        y = (set.number() + set.number()) * if (chroma == 1) 2 else 1
    }
    return width - x to height - y
}
