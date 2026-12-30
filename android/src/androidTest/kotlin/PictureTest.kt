package io.github.unayung.omaportal

import android.content.ClipData
import android.content.ClipboardManager
import android.graphics.BitmapFactory
import android.graphics.Point
import android.graphics.Rect
import android.os.SystemClock
import android.view.InputDevice
import android.view.KeyCharacterMap
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.uiautomator.By
import androidx.test.uiautomator.Until
import java.util.regex.Pattern
import kotlin.math.abs
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** A test picture of a real host, for which tests/host.py hears all that is done to it. */
class PictureTest : Rig() {
    private val board = context.getSystemService(ClipboardManager::class.java)

    private fun open(abilities: String = "0.4.7 offer files text linux", text: String? = null) {
        launch(abilities)
        onMain { if (text != null) board.setPrimaryClip(ClipData.newPlainText("", text)) else board.clearPrimaryClip() }
        text("My game", 15).click()
        ready()
    }

    private fun ready() {
        find(By.text(Pattern.compile("⌘W|Super W|Ctrl W")), 15)
        Thread.sleep(500)
        assertEquals("connections", 1, log().count { it == "C" })
    }

    private fun onMain(does: () -> Unit) = rig.runOnMainSync(does)

    private fun picture(): Picture {
        fun look(view: View): Picture? = view as? Picture ?: (view as? ViewGroup)?.run { (0 until childCount).firstNotNullOfOrNull { look(getChildAt(it)) } }
        var found: Picture? = null
        app!!.onActivity { found = look(it.window.decorView) }
        return found!!
    }

    /** Where it is on the screen, from 0 to 1 in both directions. */
    private fun at(x: Double, y: Double): Point {
        val place = IntArray(2)
        val screen = picture().getChildAt(0)
        screen.getLocationOnScreen(place)
        return Point((place[0] + x * screen.width).toInt(), (place[1] + y * screen.height).toInt())
    }

    private var downTime = 0L

    private fun touch(action: Int, vararg places: Point, source: Int = InputDevice.SOURCE_TOUCHSCREEN, buttons: Int = 0, wheel: Float = 0f) {
        val now = SystemClock.uptimeMillis()
        if (action == MotionEvent.ACTION_DOWN) downTime = now
        val mouse = source == InputDevice.SOURCE_MOUSE
        val tools = Array(places.size) { i ->
            MotionEvent.PointerProperties().apply {
                id = i
                toolType = if (mouse) MotionEvent.TOOL_TYPE_MOUSE else MotionEvent.TOOL_TYPE_FINGER
            }
        }
        val coords = Array(places.size) { i ->
            MotionEvent.PointerCoords().apply {
                x = places[i].x.toFloat()
                y = places[i].y.toFloat()
                pressure = 1f
                size = 1f
                setAxisValue(MotionEvent.AXIS_VSCROLL, wheel)
            }
        }
        val event = MotionEvent.obtain(downTime, now, action, places.size, tools, coords, 0, buttons, 1f, 1f, 0, 0, source, 0)
        assertTrue(rig.uiAutomation.injectInputEvent(event, true))
    }

    private fun drag(from: Point, to: Point, wait: Long = 0, source: Int = InputDevice.SOURCE_TOUCHSCREEN, buttons: Int = 0) {
        touch(MotionEvent.ACTION_DOWN, from, source = source, buttons = buttons)
        Thread.sleep(wait)
        for (i in 1..10) {
            Thread.sleep(8)
            touch(MotionEvent.ACTION_MOVE, Point(from.x + (to.x - from.x) * i / 10, from.y + (to.y - from.y) * i / 10), source = source, buttons = buttons)
        }
        touch(MotionEvent.ACTION_UP, to, source = source)
    }

    private fun key(code: Int, meta: Int = 0, held: Long = 0) {
        val now = SystemClock.uptimeMillis()
        for (action in listOf(KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP)) {
            if (action == KeyEvent.ACTION_UP) Thread.sleep(held)
            rig.sendKeySync(KeyEvent(now, SystemClock.uptimeMillis(), action, code, 0, meta, KeyCharacterMap.VIRTUAL_KEYBOARD, 0, 0, InputDevice.SOURCE_KEYBOARD))
        }
    }

    /** Where the pointer was, from 0 to 1. */
    private fun places() = log().filter { it.startsWith("M ") }.map { line -> line.split(' ').let { it[1].toInt() / 65535.0 to it[2].toInt() / 65535.0 } }

    private fun assertNear(x: Double, y: Double, place: Pair<Double, Double>) =
        assertTrue("$x $y isn't $place", abs(place.first - x) < 0.005 && abs(place.second - y) < 0.005)

    @Test
    fun touches() {
        open()
        val point = at(0.25, 0.5)
        device.click(point.x, point.y)
        hears("B 0 1 1 0", "B 0 0 1 0")
        assertNear(0.25, 0.5, places().single())
        // Twice in the same place, but only quickly.
        Thread.sleep(500)
        repeat(2) { device.click(point.x, point.y) }
        hears("B 0 1 1 0", "B 0 0 1 0", "B 0 1 2 0", "B 0 0 2 0")

        val other = at(0.35, 0.5)
        touch(MotionEvent.ACTION_DOWN, point)
        touch(MotionEvent.ACTION_POINTER_DOWN or (1 shl MotionEvent.ACTION_POINTER_INDEX_SHIFT), point, other)
        touch(MotionEvent.ACTION_POINTER_UP or (1 shl MotionEvent.ACTION_POINTER_INDEX_SHIFT), point, other)
        touch(MotionEvent.ACTION_UP, point)
        hears("B 1 1 1 0", "B 1 0 1 0")
        assertNear(0.3, 0.5, places().last())

        // Held in place, then moved, even to somewhere outside.
        drag(at(0.2, 0.2), at(0.5, 1.2), wait = 600)
        hears("B 0 1 1 0", "B 0 0 1 0")
        assertNear(0.5, 1.0, places().last())
        // Without moving, it is the other button.
        drag(at(0.2, 0.2), at(0.2, 0.2), wait = 600)
        hears("B 1 1 1 0", "B 1 0 1 0")
    }

    @Test
    fun scrolls() {
        open()
        drag(at(0.5, 0.8), at(0.5, 0.2))
        Thread.sleep(300)
        val said = log().filter { it.startsWith("W ") }.map { it.split(' ').drop(1).map(String::toInt) }
        assertEquals("$said", listOf(0, 0, 1, 0), said.first())
        assertTrue("$said", said.drop(1).dropLast(1).all { it[0] < 0 && it[2] == 2 })
        // A finger that is still on its way throws the page.
        assertTrue("$said", said.last().let { it[0] < -200 && it[2] == 4 })
        assertNear(0.5, 0.8, places().single())
        assertFalse(log().any { it.startsWith("B ") })
    }

    @Test
    fun pointer() {
        open()
        val mouse = InputDevice.SOURCE_MOUSE
        val (from, to) = at(0.25, 0.25) to at(0.75, 0.5)
        touch(MotionEvent.ACTION_HOVER_ENTER, from, source = mouse)
        touch(MotionEvent.ACTION_HOVER_MOVE, to, source = mouse)
        Thread.sleep(300)
        assertNear(0.75, 0.5, places().last())
        touch(MotionEvent.ACTION_HOVER_EXIT, to, source = mouse)
        for ((mask, number) in listOf(MotionEvent.BUTTON_PRIMARY to 0, MotionEvent.BUTTON_SECONDARY to 1, MotionEvent.BUTTON_TERTIARY to 2)) {
            Thread.sleep(450)
            drag(to, from, source = mouse, buttons = mask)
            hears("B $number 1 1 0", "B $number 0 1 0")
            assertNear(0.25, 0.25, places().last())
        }
        touch(MotionEvent.ACTION_SCROLL, to, source = mouse, wheel = 1f)
        touch(MotionEvent.ACTION_SCROLL, to, source = mouse, wheel = -0.5f)
        hears("W 36 0 0 0", "W -18 0 0 0")
    }

    @Test
    fun keys() {
        open()
        key(KeyEvent.KEYCODE_A)
        key(KeyEvent.KEYCODE_1, KeyEvent.META_SHIFT_ON or KeyEvent.META_SHIFT_LEFT_ON)
        key(KeyEvent.KEYCODE_ESCAPE)
        key(KeyEvent.KEYCODE_DPAD_LEFT, KeyEvent.META_ALT_ON or KeyEvent.META_ALT_LEFT_ON)
        key(KeyEvent.KEYCODE_C, KeyEvent.META_CTRL_ON or KeyEvent.META_CTRL_LEFT_ON)
        hears("K 0 1 0 0", "K 0 0 0 0", "K 18 1 0 1", "K 18 0 0 1", "K 53 1 0 0", "K 53 0 0 0", "K 123 1 0 4", "K 123 0 0 4", "K 8 1 0 2", "K 8 0 0 2")
        // The bar holds a key for the next one, and for a click.
        text("Super").click()
        text("Alt").click()
        key(KeyEvent.KEYCODE_F)
        key(KeyEvent.KEYCODE_F)
        hears("K 3 1 0 12", "K 3 0 0 12", "K 3 1 0 0", "K 3 0 0 0")
        text("Ctrl").click()
        at(0.5, 0.5).let { device.click(it.x, it.y) }
        // On this computer, the click could lead to a menu that pastes.
        hears("B 0 1 1 2", "B 0 0 1 2")
    }

    /** The one of Gboard for Zhuyin passes the second one of a very short press on first. */
    @Test
    fun staysUpAfterAnInputMethod() {
        open()
        onMain {
            val picture = picture()
            val (down, up) = listOf(KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP).map { KeyEvent(it, KeyEvent.KEYCODE_ESCAPE) }
            picture.dispatchKeyEventPreIme(down)
            picture.dispatchKeyEventPreIme(up)
            picture.dispatchKeyEvent(up)
            picture.dispatchKeyEvent(down)
        }
        hears("K 53 1 0 0", "K 53 0 0 0")
        // One that has just started can be so slow that all is up again before it passes anything on.
        onMain {
            val picture = picture()
            val held = KeyEvent.META_META_ON or KeyEvent.META_META_LEFT_ON
            fun event(action: Int, code: Int, meta: Int) = KeyEvent(0, 0, action, code, 0, meta)
            val events = listOf(
                event(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_META_LEFT, held), event(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_W, held),
                event(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_W, held), event(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_META_LEFT, 0),
            )
            events.forEach(picture::dispatchKeyEventPreIme)
            events.forEach(picture::dispatchKeyEvent)
        }
        hears("K 55 1 0 8", "K 13 1 0 8", "K 13 0 0 8", "K 55 0 0 0")
        // A keyboard on the screen may repeat one without letting go. Omarchy only takes a new one.
        onMain { for (count in 0..2) picture().dispatchKeyEvent(KeyEvent(0, 0, KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DEL, count)) }
        hears(*Array(6) { "K 51 ${1 - it % 2} 0 0" })
    }

    @Test
    fun writes() {
        open()
        lateinit var typist: InputConnection
        onMain { typist = picture().onCreateInputConnection(EditorInfo()) }
        onMain { typist.commitText("aé", 1) }
        hears("K 0 1 0 0", "K 0 0 0 0", "T c3a9")
        // What is being composed is only shown.
        onMain { typist.setComposingText("ㄓㄨˋ", 1) }
        text("ㄓㄨˋ")
        hears()
        onMain { typist.commitText("注", 1) }
        hears("T e6b3a8")
        gone(By.text("ㄓㄨˋ"))
        onMain {
            typist.deleteSurroundingText(1, 0)
            typist.performEditorAction(EditorInfo.IME_ACTION_NONE)
        }
        hears("K 51 1 0 0", "K 51 0 0 0", "K 36 1 0 0", "K 36 0 0 0")
        text("Super").click()
        onMain { typist.commitText("r", 1) }
        hears("K 15 1 0 8", "K 15 0 0 8")
    }

    private val held = KeyEvent.META_META_ON or KeyEvent.META_META_LEFT_ON

    /** Shortcuts that Android would like to have come from the bar. */
    private fun hold(code: Int, held: String = "Super") {
        text(held).click()
        key(code)
    }

    @Test
    fun shortcutsOfOmarchy() {
        open()
        hold(KeyEvent.KEYCODE_M)
        hold(KeyEvent.KEYCODE_W)
        key(KeyEvent.KEYCODE_J, held)
        hears("K 46 1 0 8", "K 46 0 0 8", "K 13 1 0 8", "K 13 0 0 8", "K 38 1 0 8", "K 38 0 0 8")
    }

    /** The first would hide the only window that is here, and the last leaves the app open. */
    @Test
    fun shortcutsOfAMac() {
        open("0.4.7 offer files text")
        hold(KeyEvent.KEYCODE_M, "⌘")
        hold(KeyEvent.KEYCODE_F, "⌘")
        hears("K 3 1 0 8", "K 3 0 0 8")
        hold(KeyEvent.KEYCODE_Q, "⌘")
        text("My game", 15)
        hears()
    }

    /** They always get there, even the one that only leaves if a keyboard sends it. */
    private fun close(abilities: String, held: String, window: String, app: String, vararg expected: String) {
        open(abilities)
        text(held).click()
        text(window).click()
        text(app).click()
        hears(*expected)
        assertTrue(device.hasObject(By.desc("Keyboard")))
    }

    @Test
    fun closesOnAMac() = close("0.4.7 offer files text", "⌘", "⌘W", "⌘Q", "K 13 1 0 8", "K 13 0 0 8", "K 12 1 0 8", "K 12 0 0 8")

    @Test
    fun closesOnOmarchy() = close("0.4.7 offer files text linux", "Super", "Super W", "Super Q", "K 13 1 0 8", "K 13 0 0 8", "K 12 1 0 8", "K 12 0 0 8")

    @Test
    fun closesOnWindows() {
        val store = Store(context)
        val usual = store.machines.single()
        store.put(usual.copy(windows = true))
        try {
            close("0.4.7 offer files text linux windows", "Win", "Ctrl W", "Alt F4", "K 13 1 0 2", "K 13 0 0 2", "K 118 1 0 4", "K 118 0 0 4")
        } finally {
            store.put(usual)
        }
    }

    private fun clip() = board.primaryClip?.getItemAt(0)

    @Test
    fun pastesHereAndThere() {
        open(text = "héllo 注音")
        hold(KeyEvent.KEYCODE_V)
        hears("R 0 0 0 0", "COMMIT Théllo 注音")
        // An app there asks for it.
        key(KeyEvent.KEYCODE_V, KeyEvent.META_CTRL_ON or KeyEvent.META_CTRL_LEFT_ON, held = 500)
        val number = log().last { it.startsWith("O ") }.split(' ')[2]
        hears("O 1 $number 0", "K 9 1 0 2", "GIVE Théllo 注音", "K 9 0 0 2")
        // Something newer over there comes here, and is pasted there by its own system.
        hold(KeyEvent.KEYCODE_C)
        eventually("從那邊來的") { clip()?.text?.toString() }
        hold(KeyEvent.KEYCODE_V)
        hears("K 8 1 0 8", "K 8 0 0 8", "K 9 1 0 8", "K 9 0 0 8")
    }

    @Test
    fun picturesAndPasswords() {
        open(text = "old")
        hold(KeyEvent.KEYCODE_X)
        eventually("image/png") { board.primaryClipDescription?.getMimeType(0) }
        val picture = context.contentResolver.openInputStream(clip()!!.uri)!!.use(BitmapFactory::decodeStream)
        assertEquals(3 to 2, picture.width to picture.height)
        hold(KeyEvent.KEYCODE_P)
        eventually("hunter2") { clip()?.text?.toString() }
        assertTrue(board.primaryClipDescription!!.extras.getBoolean("android.content.extra.IS_SENSITIVE"))
        // Somebody copies a file there. It can't come, but what is here is older now.
        hold(KeyEvent.KEYCODE_Z)
        hold(KeyEvent.KEYCODE_V)
        hears("K 7 1 0 8", "K 7 0 0 8", "K 35 1 0 8", "K 35 0 0 8", "K 6 1 0 8", "K 6 0 0 8", "K 9 1 0 8", "K 9 0 0 8")
    }

    @Test
    fun nothingToPaste() {
        open()
        assertNull(clip())
        hold(KeyEvent.KEYCODE_V)
        hears("K 9 1 0 8", "K 9 0 0 8")
    }

    /** The bar follows what the window is called there. */
    @Test
    fun title() {
        open()
        text("My game")
        key(KeyEvent.KEYCODE_G, KeyEvent.META_CTRL_ON or KeyEvent.META_CTRL_LEFT_ON)
        text("Holiday 假期.txt")
        assertFalse(device.hasObject(By.text("My game")))
    }

    /** The bar goes away, comes for a moment, and stays again, all with the same connection. */
    @Test
    fun picturesHaveTheBarsPlace() {
        open()
        val before = Rect().also { picture().getGlobalVisibleRect(it) }
        named("Hide the bar").click()
        named("Show the bar")
        assertFalse(device.hasObject(By.desc("Keyboard")))
        assertTrue(Rect().also { picture().getGlobalVisibleRect(it) }.height() > before.height())
        named("Show the bar").click()
        named("Keyboard")
        gone(By.desc("Keyboard"), 7)
        // It waits for the key.
        named("Show the bar").click()
        text("Super").click()
        Thread.sleep(5000)
        assertTrue(device.hasObject(By.desc("Keyboard")))
        key(KeyEvent.KEYCODE_R)
        gone(By.desc("Keyboard"), 7)
        named("Show the bar").click()
        named("Keep the bar").click()
        Thread.sleep(5000)
        assertTrue(device.hasObject(By.desc("Keyboard")))
        hears("K 15 1 0 8", "K 15 0 0 8")
    }

    @Test
    fun soundStaysOff() {
        open()
        named("Sound off").click()
        hears("U 1")
        named("Close").click()
        text("My game", 15)
        assertTrue(Store(context).flag("muted"))
        Store(context).flag("muted", false)
    }

    /** The one of the search would cover the picture, and later the one of the picture the list. */
    @Test
    fun putsTheKeyboardAway() {
        fun shown() = "mInputShown=true" in device.executeShellCommand("dumpsys input_method")
        launch("0.4.7 offer files text linux")
        val game = text("My game", 15)
        find(By.clazz("android.widget.EditText")).click()
        eventually(true, ::shown)
        game.click()
        ready()
        eventually(false, ::shown)
        named("Keyboard").click()
        eventually(true, ::shown)
        named("Close").click()
        text("My game", 15)
        eventually(false, ::shown)
    }

    /** Another app is in front for a while. Then there is a new connection to the same. */
    @Test
    fun comesBack() {
        open()
        key(KeyEvent.KEYCODE_G, KeyEvent.META_CTRL_ON or KeyEvent.META_CTRL_LEFT_ON)
        text("Holiday 假期.txt")
        device.pressHome()
        Thread.sleep(1500)
        context.startActivity(context.packageManager.getLaunchIntentForPackage(context.packageName))
        text("Holiday 假期.txt")
        text("Super W", 15)
        assertFalse(ViewCompat.getRootWindowInsets(picture())!!.isVisible(WindowInsetsCompat.Type.systemBars()))
        hears("K 5 1 0 2", "K 5 0 0 2")
        at(0.5, 0.5).let { device.click(it.x, it.y) }
        hears("B 0 1 1 0", "B 0 0 1 0")
        device.pressBack()
        // The first only takes the keyboard off the screen, which came with the key above.
        if (!device.wait(Until.hasObject(By.text("My game")), 2000)) device.pressBack()
        text("My game")
    }

    /** There is only one picture as long as nothing happens in a window. */
    @Test
    fun still() {
        launch("0.4.7 offer files text linux still")
        text("My game", 15).click()
        text("Super W", 15)
        assertFalse(device.hasObject(By.text("Connecting…")))
    }

    /** Past SSH. The bar only has room to say so on its side. */
    @Test
    fun quic() {
        device.setOrientationLandscape()
        try {
            launch("0.4.7 quic")
            text("My game", 15).click()
            find(By.textStartsWith("QUIC · "), 15)
            gone(By.text("Connecting…"))
        } finally {
            device.unfreezeRotation()
        }
    }

    /** The other way around, it is still the same connection, which gets the new size. */
    @Test
    fun turns() {
        open()
        fun size() = log().last { it.startsWith("S ") }.split(' ').drop(1).map(String::toInt)
        eventually(true) { log().any { it.startsWith("S ") } }
        val (width, height, scale) = size()
        val upright = height > width
        try {
            if (upright) device.setOrientationLandscape() else device.setOrientationPortrait()
            eventually(upright) { size().let { it[0] > it[1] } }
            assertEquals("connections", 1, log().count { it == "C" })
            assertTrue("$scale", scale >= 120)
            at(0.5, 0.5).let { device.click(it.x, it.y) }
            hears("B 0 1 1 0", "B 0 0 1 0")
            assertNear(0.5, 0.5, places().last())
        } finally {
            device.unfreezeRotation()
        }
    }
}
