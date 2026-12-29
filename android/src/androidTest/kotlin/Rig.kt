package io.github.unayung.omaportal

import android.os.SystemClock
import androidx.test.core.app.ActivityScenario
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.BySelector
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.UiObject2
import androidx.test.uiautomator.Until
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.rules.TestWatcher
import org.junit.runner.Description

/** The app on this device, and the computer that tests/serve stands in for. See tests/run. */
abstract class Rig {
    protected val rig = InstrumentationRegistry.getInstrumentation()!!
    protected val context = rig.targetContext!!
    protected val device = UiDevice.getInstance(rig)
    protected val given = InstrumentationRegistry.getArguments()!!
    protected var app: ActivityScenario<App>? = null
        private set

    /** How much of the log has been looked at. */
    private var seen = 0

    protected fun ask(request: String) = Store(context).run { Core.ask(json(machines.single()), request) }.decodeToString()

    /** Starts the app, for a computer that can do this. */
    protected fun launch(abilities: String? = null) {
        if (abilities != null) ask("begin $abilities")
        app = ActivityScenario.launch(App::class.java)
    }

    @get:Rule
    val end = object : TestWatcher() {
        override fun failed(e: Throwable, test: Description) {
            device.takeScreenshot(File(context.getExternalFilesDir(null), "${test.methodName}.png"))
        }

        override fun finished(test: Description) {
            app?.close()
        }
    }

    protected fun find(what: BySelector, seconds: Int = 5): UiObject2 =
        device.wait(Until.findObject(what), seconds * 1000L) ?: throw AssertionError("There is no $what")

    protected fun text(text: String, seconds: Int = 5) = find(By.text(text), seconds)

    /** A button that shows no text, or something else with this name. */
    protected fun named(name: String, seconds: Int = 5) = find(By.desc(name), seconds)

    protected fun gone(what: BySelector, seconds: Int = 5) =
        assertTrue("There still is $what", device.wait(Until.gone(what), seconds * 1000L))

    protected fun <T> eventually(expected: T, now: () -> T) {
        val end = SystemClock.uptimeMillis() + 5000
        while (now() != expected && SystemClock.uptimeMillis() < end) Thread.sleep(50)
        assertEquals(expected, now())
    }

    /** All that the computer has heard by now. */
    protected fun log() = ask("log").lines().filter(String::isNotEmpty)

    /** What it heard since the last look, without where the pointer was and what no user does. */
    protected fun hears(vararg expected: String) {
        val end = SystemClock.uptimeMillis() + 5000
        var said: List<String>
        do {
            Thread.sleep(50)
            said = log().filter { it.substringBefore(' ') !in listOf("C", "E", "F", "M", "S") }
        } while (said.size < seen + expected.size && SystemClock.uptimeMillis() < end)
        assertEquals(expected.toList(), said.drop(seen))
        seen = said.size
    }
}
