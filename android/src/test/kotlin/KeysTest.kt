package io.github.unayung.omaportal

import android.view.KeyEvent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class KeysTest {
    @Test
    fun charactersOfAnAmericanKeyboardAreKeys() {
        for ((character, code) in mapOf('a' to 0, 's' to 1, 'v' to 9, 'b' to 11, 'q' to 12, 'w' to 13, '1' to 18, 'o' to 31, ' ' to 49, '`' to 50, '.' to 47)) {
            assertEquals("$character", code to 0, Keys.key(character)!!.run { this.code to flags })
        }
        for ((character, code) in mapOf('A' to 0, '!' to 18, '"' to 39, '~' to 50, '?' to 44, '>' to 47)) {
            assertEquals("$character", code to Keys.SHIFT, Keys.key(character)!!.run { this.code to flags })
        }
        for (other in "é注\u0000\n") assertNull(Keys.key(other))
    }

    @Test
    fun typingHasTheRestInHex() {
        val a = listOf("K 0 1 0 0", "K 0 0 0 0")
        assertEquals(a + "T c3a9e6b3a8" + a, Keys.typing("aé注a"))
        assertEquals(listOf("K 0 1 0 1", "K 0 0 0 1", "K 36 1 0 0", "K 36 0 0 0", "K 48 1 0 0", "K 48 0 0 0"), Keys.typing("A\n\t"))
        assertEquals(a, Keys.typing("a\u0007"))
        // The accent is a character of its own here, and stays with its letter.
        assertEquals(listOf("T 65cc81"), Keys.typing("e\u0301"))
    }

    @Test
    fun longTextsAreCutBetweenCharacters() {
        fun text(command: String) = command.removePrefix("T ").hexToByteArray().decodeToString()
        val smiles = "\uD83D\uDE00".repeat(11)
        val cut = Keys.typing("注$smiles").map(::text)
        assertEquals("注$smiles", cut.joinToString(""))
        assertEquals(listOf(19, 4), cut.map(String::length))
    }

    @Test
    fun shortcutsWorkInEveryLayout() {
        assertEquals(Keys.V, Keys.code(KeyEvent.KEYCODE_V, 'v'))
        // AZERTY has an A where others have Q.
        assertEquals(0, Keys.code(KeyEvent.KEYCODE_A, 'a'))
        assertEquals(Keys.V, Keys.code(KeyEvent.KEYCODE_V, 'ㄒ'))
        assertEquals(27, Keys.code(KeyEvent.KEYCODE_MINUS, 'ㄦ'))
        assertEquals(29, Keys.code(KeyEvent.KEYCODE_0, 'ㄢ'))
        assertEquals(Keys.LEFT, Keys.code(KeyEvent.KEYCODE_DPAD_LEFT, '\u0000'))
        assertEquals(55, Keys.code(KeyEvent.KEYCODE_META_LEFT, '\u0000'))
        assertNull(Keys.code(KeyEvent.KEYCODE_VOLUME_UP, '\u0000'))
    }

    @Test
    fun flagsOfEitherSide() {
        assertEquals(Keys.COMMAND or Keys.SHIFT, Keys.flags(KeyEvent.META_META_ON or KeyEvent.META_META_RIGHT_ON or KeyEvent.META_SHIFT_ON))
        assertEquals(Keys.CONTROL or Keys.OPTION, Keys.flags(KeyEvent.META_CTRL_ON or KeyEvent.META_ALT_ON or KeyEvent.META_CAPS_LOCK_ON))
    }

    @Test
    fun holdingIsCalledWhatItIsThere() {
        fun holding(vararg able: String) = Keys.holding(setOf(*able))
        assertEquals(listOf("⌃" to 2, "⌥" to 4, "⌘" to 8), holding("0.4.4"))
        assertEquals(listOf("Ctrl" to 2, "Alt" to 4, "Super" to 8), holding("linux"))
        assertEquals(listOf("Ctrl" to 2, "Alt" to 4, "Win" to 8), holding("linux", "windows"))
    }

    @Test
    fun closingIsCalledWhatItIsThere() {
        fun closing(vararg able: String) = Keys.closing(setOf(*able)).map { listOf(it.name, it.code, it.flags) }
        assertEquals(listOf(listOf("⌘W", 13, 8), listOf("⌘Q", 12, 8)), closing("0.4.4"))
        assertEquals(listOf(listOf("Super W", 13, 8), listOf("Super Q", 12, 8)), closing("linux"))
        assertEquals(listOf(listOf("Ctrl W", 13, 2), listOf("Alt F4", 118, 4)), closing("linux", "windows"))
    }
}
