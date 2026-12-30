package io.github.unayung.omaportal

import android.view.KeyEvent
import java.text.BreakIterator

/** The protocol has the numbers of a Mac's keys. */
object Keys {
    const val SHIFT = 1
    const val CONTROL = 2
    const val OPTION = 4
    const val COMMAND = 8

    const val H = 4
    const val V = 9
    const val Q = 12
    const val W = 13
    const val RETURN = 36
    const val M = 46
    const val TAB = 48
    const val SPACE = 49
    const val GRAVE = 50
    const val DELETE = 51
    const val ESCAPE = 53
    const val FORWARD_DELETE = 117
    const val F4 = 118
    const val LEFT = 123
    const val RIGHT = 124
    const val DOWN = 125
    const val UP = 126

    /** Of a KeyEvent's or MotionEvent's metaState. */
    fun flags(meta: Int): Int {
        fun flag(on: Int, flag: Int) = if (meta and on != 0) flag else 0
        return flag(KeyEvent.META_SHIFT_ON, SHIFT) or flag(KeyEvent.META_CTRL_ON, CONTROL) or
            flag(KeyEvent.META_ALT_ON, OPTION) or flag(KeyEvent.META_META_ON, COMMAND)
    }

    val modifiers = mapOf(
        KeyEvent.KEYCODE_META_LEFT to 55, KeyEvent.KEYCODE_META_RIGHT to 54,
        KeyEvent.KEYCODE_SHIFT_LEFT to 56, KeyEvent.KEYCODE_SHIFT_RIGHT to 60,
        KeyEvent.KEYCODE_ALT_LEFT to 58, KeyEvent.KEYCODE_ALT_RIGHT to 61,
        KeyEvent.KEYCODE_CTRL_LEFT to 59, KeyEvent.KEYCODE_CTRL_RIGHT to 62,
    )

    /** Keys that type nothing. */
    val special = mapOf(
        KeyEvent.KEYCODE_ENTER to RETURN, KeyEvent.KEYCODE_TAB to TAB, KeyEvent.KEYCODE_DEL to DELETE,
        KeyEvent.KEYCODE_ESCAPE to ESCAPE, KeyEvent.KEYCODE_FORWARD_DEL to FORWARD_DELETE,
        KeyEvent.KEYCODE_DPAD_LEFT to LEFT, KeyEvent.KEYCODE_DPAD_RIGHT to RIGHT,
        KeyEvent.KEYCODE_DPAD_DOWN to DOWN, KeyEvent.KEYCODE_DPAD_UP to UP,
        KeyEvent.KEYCODE_MOVE_HOME to 115, KeyEvent.KEYCODE_PAGE_UP to 116,
        KeyEvent.KEYCODE_MOVE_END to 119, KeyEvent.KEYCODE_PAGE_DOWN to 121,
        KeyEvent.KEYCODE_F1 to 122, KeyEvent.KEYCODE_F2 to 120, KeyEvent.KEYCODE_F3 to 99, KeyEvent.KEYCODE_F4 to F4,
        KeyEvent.KEYCODE_F5 to 96, KeyEvent.KEYCODE_F6 to 97, KeyEvent.KEYCODE_F7 to 98, KeyEvent.KEYCODE_F8 to 100,
        KeyEvent.KEYCODE_F9 to 101, KeyEvent.KEYCODE_F10 to 109, KeyEvent.KEYCODE_F11 to 103, KeyEvent.KEYCODE_F12 to 111,
        KeyEvent.KEYCODE_NUMPAD_ENTER to 76,
    )

    /** The others by what they type on a US keyboard, without and with Shift. */
    private const val PLAIN = "asdfhgzxcv\u0000bqweryt123465=97-80]ou[ip\u0000lj'k;\\,/nm.\u0000 `"
    private const val SHIFTED = "ASDFHGZXCV\u0000BQWERYT!@#$^%+(&_*)}OU{IP\u0000LJ\"K:|<?NM>\u0000\u0000~"

    class Key(val code: Int, val flags: Int = 0)

    /** The key for a character, with Shift if it needs that. */
    fun key(character: Char): Key? {
        if (character == '\u0000') return null
        val plain = PLAIN.indexOf(character)
        if (plain >= 0) return Key(plain)
        val shifted = SHIFTED.indexOf(character)
        return if (shifted >= 0) Key(shifted, SHIFT) else null
    }

    /** Where the keys that type something are on a US keyboard. */
    private val places = mapOf(
        KeyEvent.KEYCODE_SPACE to ' ', KeyEvent.KEYCODE_MINUS to '-', KeyEvent.KEYCODE_EQUALS to '=',
        KeyEvent.KEYCODE_LEFT_BRACKET to '[', KeyEvent.KEYCODE_RIGHT_BRACKET to ']', KeyEvent.KEYCODE_BACKSLASH to '\\',
        KeyEvent.KEYCODE_SEMICOLON to ';', KeyEvent.KEYCODE_APOSTROPHE to '\'', KeyEvent.KEYCODE_GRAVE to '`',
        KeyEvent.KEYCODE_COMMA to ',', KeyEvent.KEYCODE_PERIOD to '.', KeyEvent.KEYCODE_SLASH to '/',
    )

    /**
     * The key of a shortcut, by what it types without any others. A layout such as Zhuyin has
     * no letters, so there the place of the key counts.
     */
    fun code(key: Int, types: Char): Int? {
        (special[key] ?: modifiers[key])?.let { return it }
        key(types.lowercaseChar())?.let { return it.code }
        val place = when (key) {
            in KeyEvent.KEYCODE_A..KeyEvent.KEYCODE_Z -> 'a' + (key - KeyEvent.KEYCODE_A)
            in KeyEvent.KEYCODE_0..KeyEvent.KEYCODE_9 -> '0' + (key - KeyEvent.KEYCODE_0)
            else -> places[key]
        }
        return place?.let(::key)?.code
    }

    /**
     * Commands that type a text, with keys where a US keyboard has them, since games and
     * terminals wait for those.
     */
    fun typing(text: String): List<String> {
        val commands = mutableListOf<String>()
        val other = StringBuilder()
        // At most 20 UTF-16 units at once.
        fun flush() {
            var start = 0
            while (start < other.length) {
                var end = minOf(start + 20, other.length)
                if (end < other.length && other[end - 1].isHighSurrogate()) end--
                commands += "T " + other.substring(start, end).encodeToByteArray().toHexString()
                start = end
            }
            other.clear()
        }
        val parts = BreakIterator.getCharacterInstance().apply { setText(text) }
        var start = parts.first()
        while (true) {
            val end = parts.next()
            if (end == BreakIterator.DONE) break
            val part = text.substring(start, end)
            start = end
            val key = when (part) {
                "\n", "\r\n", "\r" -> Key(RETURN)
                "\t" -> Key(TAB)
                else -> part.singleOrNull()?.let(::key)
            }
            if (key != null) {
                flush()
                commands += press(key.code, key.flags)
            } else if (part.none(Char::isISOControl)) {
                other.append(part)
            }
        }
        flush()
        return commands
    }

    fun press(code: Int, flags: Int = 0) = listOf("K $code 1 0 $flags", "K $code 0 0 $flags")

    /** The keys that the bar holds for the next one, as the keyboard of that computer calls them. */
    fun holding(able: Set<String>) = when {
        "windows" in able -> listOf("Ctrl" to CONTROL, "Alt" to OPTION, "Win" to COMMAND)
        "linux" in able -> listOf("Ctrl" to CONTROL, "Alt" to OPTION, "Super" to COMMAND)
        else -> listOf("⌃" to CONTROL, "⌥" to OPTION, "⌘" to COMMAND)
    }

    /** A shortcut with a button of its own. */
    class Shortcut(val name: String, val code: Int, val flags: Int)

    /**
     * What closes a window and what quits its app, as people say it on that computer. On
     * Omarchy, both close the window.
     */
    fun closing(able: Set<String>): List<Shortcut> {
        if ("windows" in able) return listOf(Shortcut("Ctrl W", W, CONTROL), Shortcut("Alt F4", F4, OPTION))
        val held = if ("linux" in able) "Super " else "⌘"
        return listOf(Shortcut("${held}W", W, COMMAND), Shortcut("${held}Q", Q, COMMAND))
    }
}
