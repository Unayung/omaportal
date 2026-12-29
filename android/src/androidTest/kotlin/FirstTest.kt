package io.github.unayung.omaportal

import android.os.Bundle
import androidx.test.uiautomator.By
import androidx.test.uiautomator.Until
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** From nothing to the windows of a computer. */
class FirstTest : Rig() {
    @Test
    fun addsAComputer() {
        launch()
        text("Add a computer").click()
        text("Cancel")
        val fields = device.findObjects(By.clazz("android.widget.EditText"))
        assertEquals("22", fields[3].text)
        for ((field, value) in fields.zip(listOf("Test") + listOf("host", "user", "port").map(given::getString))) field.text = value
        text("Save").click()
        // Since Android 17, it asks before an app may look around in the network.
        device.wait(Until.findObject(By.res("com.android.permissioncontroller:id/permission_allow_button")), 2000)?.click()
        text("Is this your computer?", 15)
        text(given.getString("print")!!)
        text("Connect to it").click()
        text("It doesn't let this ${Style.device} in yet", 15)
        val line = find(By.textStartsWith("ssh-ed25519 ")).text
        assertTrue(line, line.endsWith(" omaportal-android"))
        // tests/run lets this key in.
        rig.sendStatus(0, Bundle().apply { putString("key", line) })
        Thread.sleep(1000)
        text("Try again").click()
        text("My game", 15)
    }
}
