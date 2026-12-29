package io.github.unayung.omaportal

import java.io.ByteArrayOutputStream

/** What Event.FORMAT says: the kind of the pictures, and the parameter sets in front of them. */
class Format(data: ByteArray) {
    private val hevc = data[0].toInt() == 1
    val type = if (hevc) "video/hevc" else "video/avc"

    /** As MediaCodec wants them: apart for H.264, and all in one for HEVC. */
    val sets: List<ByteArray>
    val size: Pair<Int, Int>?
    private var sequence: H264? = null
    private var choices = listOf<Choices>()

    init {
        val all = data.copyOfRange(1, data.size)
        val units = units(all).map { all.sliceArray(it) }
        val marked = units.map { START + it }
        sets = if (hevc) listOf(marked.fold(byteArrayOf()) { sets, set -> sets + set }) else marked
        fun all(kind: Int) = units.filter { kind(it[0]) == kind }
        if (hevc) {
            size = all(33).firstOrNull()?.let { hevcSize(Bits(it, 2)) }
        } else {
            sequence = all(7).firstOrNull()?.let { H264(Bits(it, 1)) }
            choices = all(8).map { Choices(Bits(it, 1)) }
            size = sequence?.size
        }
    }

    private fun kind(first: Byte) = if (hevc) first.toInt() shr 1 and 63 else first.toInt() and 31

    /** Whether this picture needs no others before it. */
    fun standsAlone(picture: ByteArray) =
        units(picture).any { kind(picture[it.first]) in if (hevc) 16..21 else 5..5 }

    /** How many pictures were put in since the last that needs no others, see again. */
    private var more = 0

    /** What the next one of these would begin with: its number, and its choices. */
    private var next: Pair<Int, Choices>? = null

    /** As a decoder wants it, with a start code before each unit. This is for each picture in turn. */
    fun ready(picture: ByteArray): ByteArray {
        val sequence = sequence?.takeIf { it.plain }
        val ready = ByteArrayOutputStream(picture.size + 16)
        next = null
        for (range in units(picture)) {
            var unit = picture.sliceArray(range)
            val kind = kind(unit[0])
            if (sequence != null && kind in listOf(1, 5)) {
                if (kind == 5) more = 0
                // The head of a slice, 7.3.3 in H.264: where it begins, its type, its choices, its number.
                val slice = Bits(if (more == 0) unit.copyOf(minOf(unit.size, 32)) else unit, 1)
                slice.number()
                slice.number()
                val id = slice.number()
                val number = slice.change(sequence.numberBits) { it + more }
                // Only one that others refer to can be repeated.
                next = choices.firstOrNull { it.id == id && it.plain && unit[0].toInt() and 0x60 != 0 }?.let { number + 1 to it }
                if (more != 0) unit = guard(slice.data)
            }
            ready.write(START)
            ready.write(unit)
        }
        return ready.toByteArray()
    }

    /**
     * One more picture, which looks like the last. Some decoders keep a few until others come, and
     * that can take forever while nothing moves. This is only for what OpenH264 makes, on Omarchy
     * and Windows. A Mac repeats the last one by itself.
     */
    fun again(): ByteArray? {
        val (number, choices) = next ?: return null
        val sequence = sequence!!
        more++
        next = number + 1 to choices
        // All of it is one slice of type P, which the next one can refer to.
        val slice = Writer()
        slice.bits(0x61, 8)
        slice.number(0)
        slice.number(5)
        slice.number(choices.id)
        slice.bits(number, sequence.numberBits)
        if (choices.redundant) slice.number(0)
        // The usual references in their order, and nothing else changes.
        slice.bits(0, 3)
        slice.number(0)
        if (choices.deblocks) slice.number(1)
        // All blocks are skipped.
        slice.number(sequence.blocks)
        return START + guard(slice.end())
    }

    private companion object {
        val START = byteArrayOf(0, 0, 0, 1)

        /** Each comes after its length of four bytes. */
        fun units(data: ByteArray): List<IntRange> {
            val units = mutableListOf<IntRange>()
            var at = 0
            while (at + 4 < data.size) {
                val length = (0..3).fold(0) { sum, i -> sum shl 8 or (data[at + i].toInt() and 255) }
                units += at + 4 until at + 4 + length
                at += 4 + length
            }
            return units
        }
    }
}

/** Puts a 3 after two zeros that would look like a start code together with what follows. */
private fun guard(data: ByteArray): ByteArray {
    val guarded = ByteArrayOutputStream(data.size + 16)
    var zeros = 0
    for (byte in data) {
        if (zeros >= 2 && byte in 0..3) {
            guarded.write(3)
            zeros = 0
        }
        zeros = if (byte.toInt() == 0) zeros + 1 else 0
        guarded.write(byte.toInt())
    }
    return guarded.toByteArray()
}

/** Reads a unit bit by bit, after its head. */
private class Bits(unit: ByteArray, head: Int) {
    /** Without what guard has put in. */
    val data: ByteArray
    private var at = 8 * head

    init {
        val clean = ByteArrayOutputStream(unit.size)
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

    /** Puts another one in the place of these bits, as far as it fits, and returns that. */
    fun change(count: Int, to: (Int) -> Int): Int {
        val new = to(bits(count)) and (1 shl count) - 1
        for (i in 0 until count) {
            val (place, bit) = at - 1 - i to (new shr i and 1)
            val mask = 128 shr place % 8
            data[place / 8] = (data[place / 8].toInt() and mask.inv() or if (bit == 1) mask else 0).toByte()
        }
        return new
    }
}

/** The other way around. */
private class Writer {
    private val all = mutableListOf<Boolean>()

    fun bits(value: Int, count: Int) {
        for (i in count - 1 downTo 0) all += value shr i and 1 == 1
    }

    fun number(value: Int) {
        val length = 32 - (value + 1).countLeadingZeroBits()
        bits(0, length - 1)
        bits(value + 1, length)
    }

    /** All of it, and the bit that ends it. */
    fun end(): ByteArray {
        val bytes = (all + true).chunked(8) { part -> part.foldIndexed(0) { i, sum, bit -> if (bit) sum or (128 shr i) else sum } }
        return ByteArray(bytes.size) { bytes[it].toByte() }
    }
}

// These follow the standards ITU-T H.264 and H.265, as far as they are needed here.

/** What all pictures have in common, 7.3.2.1.1 in H.264. */
private class H264(set: Bits) {
    val size: Pair<Int, Int>
    val blocks: Int

    /** How long the number of a picture is. */
    val numberBits: Int

    /** Each only needs the one before, and there are no half pictures. */
    val plain: Boolean

    init {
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
        numberBits = set.number() + 4
        val order = set.number()
        when (order) {
            0 -> set.number()
            1 -> {
                set.skip(1)
                set.number()
                set.number()
                repeat(set.number()) { set.number() }
            }
        }
        val references = set.number()
        set.skip(1)
        val columns = set.number() + 1
        val rows = set.number() + 1
        val fields = if (set.flag()) 1 else 2
        if (fields == 2) set.skip(1)
        set.skip(1)
        var (x, y) = 0 to 0
        if (set.flag()) {
            x = (set.number() + set.number()) * if (chroma in 1..2) 2 else 1
            y = (set.number() + set.number()) * (if (chroma == 1) 2 else 1) * fields
        }
        size = 16 * columns - x to 16 * rows * fields - y
        blocks = columns * rows * fields
        plain = order == 2 && references == 1 && fields == 1
    }
}

/** What some of them have in common, 7.3.2.2 in H.264. */
private class Choices(set: Bits) {
    val id = set.number()

    /** Without arithmetic coding, groups of slices and weights. */
    val plain: Boolean
    val deblocks: Boolean
    val redundant: Boolean

    init {
        set.number()
        val arithmetic = set.flag()
        set.skip(1)
        val groups = set.number()
        set.number()
        set.number()
        plain = !arithmetic && groups == 0 && !set.flag()
        set.skip(2)
        repeat(3) { set.number() }
        deblocks = set.flag()
        set.skip(1)
        redundant = set.flag()
    }
}

/** 7.3.2.2 in H.265. */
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
