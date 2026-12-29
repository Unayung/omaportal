package io.github.unayung.omaportal

import android.content.res.Configuration
import android.os.Build
import android.view.InputDevice
import androidx.test.uiautomator.By
import java.io.FileOutputStream
import java.util.concurrent.atomic.AtomicBoolean
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test

/** A controller, a touchpad and a keyboard, which Android takes for real ones. */
class DevicesTest : Rig() {
    /** Events are a type, a code and a value each, as in linux/input-event-codes.h. */
    private inner class Fake(private val name: String, product: Int, axes: Map<Int, IntRange>, keys: Iterable<Int>, properties: List<Int> = listOf()) : AutoCloseable {
        private val pipes = rig.uiAutomation.executeShellCommandRw("uinput -")
        private val commands = FileOutputStream(pipes[1].fileDescriptor)

        init {
            fun part(type: Int, data: Iterable<Int>) = JSONObject().put("type", type).put("data", JSONArray(data.toList()))
            val parts = mutableListOf(part(EVENTS, listOfNotNull(KEY, ABS.takeIf { axes.isNotEmpty() })), part(KEYS, keys))
            if (axes.isNotEmpty()) parts += part(AXES, axes.keys)
            if (properties.isNotEmpty()) parts += part(PROPERTIES, properties)
            val ranges = axes.map { (code, range) ->
                val info = JSONObject().put("value", 0).put("minimum", range.first).put("maximum", range.last).put("fuzz", 0).put("flat", 0).put("resolution", 12)
                JSONObject().put("code", code).put("info", info)
            }
            say("register") {
                put("name", name).put("vid", 0x045e).put("pid", product).put("bus", "usb")
                put("configuration", JSONArray(parts)).put("abs_info", JSONArray(ranges))
            }
            eventually(true) { here }
            Thread.sleep(500)
        }

        val here get() = InputDevice.getDeviceIds().any { InputDevice.getDevice(it)?.name == name }

        private fun say(command: String, more: JSONObject.() -> Unit) {
            commands.write((JSONObject().put("id", 1).put("command", command).apply(more).toString() + "\n").encodeToByteArray())
            commands.flush()
        }

        /** All at once. */
        fun does(vararg events: Triple<Int, Int, Int>, wait: Long = 50) {
            say("inject") { put("events", JSONArray((events.toList() + Triple(0, 0, 0)).flatMap { it.toList() })) }
            Thread.sleep(wait)
        }

        /** Keys that are down together, and up again. In one go: a busy emulator can take so long
         * from one command to the next that Android repeats the key, as if it were held. */
        fun press(vararg keys: Int) {
            val events = keys.map { Triple(KEY, it, 1) } + keys.reversed().map { Triple(KEY, it, 0) }
            does(*events.flatMap { listOf(it, Triple(0, 0, 0)) }.toTypedArray(), wait = 300)
        }

        override fun close() {
            pipes.forEach { it.close() }
        }
    }

    private fun open(abilities: String = "0.4.7 offer files text linux") {
        assumeTrue("Android 12 has a way to make devices", Build.VERSION.SDK_INT >= Build.VERSION_CODES.S)
        launch(abilities)
        text("My game", 15).click()
        find(By.textStartsWith(if ("linux" in abilities) "Super W" else "⌘W"), 15)
        Thread.sleep(500)
    }

    @Test
    fun controller() {
        open()
        assertFalse(device.hasObject(By.desc("Controller on")))
        val stick = -32768..32767
        // As the one of an Xbox, with its triggers at 2 and 5.
        val axes = mapOf(0 to stick, 1 to stick, 3 to stick, 4 to stick, 2 to 0..255, 5 to 0..255, 16 to -1..1, 17 to -1..1)
        val buttons = listOf(304, 305, 307, 308, 310, 311, 314, 315, 316, 317, 318)
        Fake("Controller of a test", 0x028e, axes, buttons).use { pad ->
            named("Controller on")
            // It only plays once it is told to.
            pad.press(304)
            hears()
            named("Controller on").click()
            named("Controller off")
            for (button in listOf(304, 305, 307, 308)) pad.press(button)
            hears("K 40 1 0 0", "K 40 0 0 0", "K 38 1 0 0", "K 38 0 0 0", "K 34 1 0 0", "K 34 0 0 0", "K 32 1 0 0", "K 32 0 0 0")
            // Up, then to the right as well, and back to the middle.
            pad.does(Triple(ABS, 1, -32768))
            pad.does(Triple(ABS, 0, 32767))
            pad.does(Triple(ABS, 0, 0), Triple(ABS, 1, 0))
            hears("K 13 1 0 0", "K 2 1 0 0", "K 2 0 0 0", "K 13 0 0 0")
            pad.does(Triple(ABS, 5, 255))
            pad.does(Triple(ABS, 5, 0), Triple(ABS, 16, -1))
            pad.does(Triple(ABS, 16, 0))
            hears("K 8 1 0 0", "K 8 0 0 0", "K 123 1 0 0", "K 123 0 0 0")
            // It breaks while a button is down.
            pad.does(Triple(KEY, 304, 1))
            hears("K 40 1 0 0")
        }
        gone(By.desc("Controller off"))
        hears("K 40 0 0 0")
        Store(context).flag("plays ${Store(context).machines.single().id} My game", false)
    }

    @Test
    fun touchpad() {
        open()
        val axes = mapOf(0 to 0..1200, 1 to 0..900, 47 to 0..4, 53 to 0..1200, 54 to 0..900, 57 to 0..65535, 58 to 0..255)
        Fake("Touchpad of a test", 0x0001, axes, listOf(272, 325, 330, 333), listOf(0, 2)).use { pad ->
            var number = 0
            /** Moves this many fingers from one place to another. */
            fun swipe(fingers: Int, x: IntProgression, y: Int, steps: Int) {
                fun place(finger: Int, step: Int) = arrayOf(
                    Triple(ABS, 47, finger), Triple(ABS, 53, x.first + 250 * finger + (x.last - x.first) * step / steps), Triple(ABS, 54, 450 + y * step / steps), Triple(ABS, 58, 60),
                )
                val tool = if (fingers == 1) 325 else 333
                pad.does(*(0 until fingers).flatMap { listOf(Triple(ABS, 47, it), Triple(ABS, 57, ++number)) + place(it, 0) }.toTypedArray(), Triple(KEY, 330, 1), Triple(KEY, tool, 1))
                for (step in 1..steps) pad.does(*(0 until fingers).flatMap { place(it, step).toList() }.toTypedArray(), wait = 10)
                pad.does(*(0 until fingers).flatMap { listOf(Triple(ABS, 47, it), Triple(ABS, 57, -1)) }.toTypedArray(), Triple(KEY, 330, 0), Triple(KEY, tool, 0))
                Thread.sleep(600)
            }
            swipe(1, 300..800, -100, 40)
            assertTrue(log().any { it.startsWith("M ") })
            hears()
            swipe(2, 300..300, -300, 30)
            val said = log().filter { it.startsWith("W ") }.map { it.split(' ').drop(1).map(String::toInt) }
            assertEquals("$said", listOf(0, 0, 1, 0), said.first())
            assertTrue("$said", said.drop(1).dropLast(1).all { it[2] == 2 } && said.last()[2] == 4)
            assertTrue("$said", said.sumOf { if (it[2] == 2) it[0] else 0 } < -50)
            assertFalse("$said", log().any { it.startsWith("B ") })
        }
    }

    /** All that people press on a computer, even what means something here. */
    @Test
    fun keyboard() {
        open()
        Fake("Keyboard of a test", 0x0002, mapOf(), 1..126).use { keys ->
            assertEquals(Configuration.KEYBOARD_QWERTY, context.resources.configuration.keyboard)
            val (meta, alt, control) = listOf(125, 56, 29)
            keys.press(30)
            hears("K 0 1 0 0", "K 0 0 0 0")
            fun held(key: Int, flag: Int, vararg codes: Int) =
                listOf("K $key 1 0 $flag") + codes.flatMap { listOf("K $it 1 0 $flag", "K $it 0 0 $flag") } + "K $key 0 0 0"
            // Super with J, W, Tab, Space, L, D, N, 1, an arrow and Escape. Android keeps Return,
            // and Control+Space.
            for ((key, code) in listOf(36 to 38, 17 to 13, 15 to 48, 57 to 49, 38 to 37, 32 to 2, 49 to 45, 2 to 18, 105 to 123, 1 to 53)) {
                keys.press(meta, key)
                hears(*held(55, Keys.COMMAND, code).toTypedArray())
            }
            keys.press(alt, 15)
            hears(*held(58, Keys.OPTION, 48).toTypedArray())
            keys.press(control, 46)
            hears(*held(59, Keys.CONTROL, 8).toTypedArray())
            keys.press(1)
            hears("K 53 1 0 0", "K 53 0 0 0")
            // The one on the screen stays away, and so the picture keeps its size.
            assertEquals(1, log().count { it.startsWith("S ") })
            // In the list, Android has all of them.
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.BAKLAVA && Build.VERSION.SDK_INT_FULL >= Build.VERSION_CODES_FULL.BAKLAVA_1) {
                fun captured() = with(AtomicBoolean()) { app!!.onActivity { set(it.window.attributes.hasKeyboardCapture()) }; get() }
                assertTrue(captured())
                named("Close").click()
                text("My game")
                eventually(false, ::captured)
            }
        }
    }

    private companion object {
        const val KEY = 1
        const val ABS = 3

        // Those of linux/uinput.h.
        const val EVENTS = 100
        const val KEYS = 101
        const val AXES = 103
        const val PROPERTIES = 110
    }
}
