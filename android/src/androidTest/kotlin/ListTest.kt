package io.github.unayung.omaportal

import androidx.test.uiautomator.By
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ListTest : Rig() {
    private fun open(abilities: String) {
        launch(abilities)
        text("My game", 15)
    }

    @Test
    fun asksTwiceBeforeItQuits() {
        open("0.4.7 offer linux quit")
        // Two windows of the game, the game and the notes with a window. Not the closed app.
        val quit = device.findObjects(By.desc("Quit"))
        assertEquals(5, quit.size)
        val place = quit[0].visibleCenter
        device.click(place.x, place.y)
        device.click(place.x, place.y)
        text("This closes all 2 windows of Game.")
        assertEquals(listOf<String>(), log())
        // Another row asks for itself. It is the first one now that still says Quit.
        named("Quit").click()
        Thread.sleep(600)
        assertEquals(1, device.findObjects(By.desc("Really quit")).size)
        assertEquals(listOf<String>(), log())
        named("Really quit").click()
        gone(By.text("My game"), 8)
        assertEquals(listOf("quit game"), log())
        assertTrue(device.hasObject(By.text("My notes")))
    }

    @Test
    fun olderHostsCannotQuit() {
        open("0.4.3 offer linux")
        assertFalse(device.hasObject(By.desc("Quit")))
        assertTrue(device.hasObject(By.text("One more screen")))
    }

    @Test
    fun windowsHasOneScreen() {
        open("0.4.7 offer linux windows quit")
        assertTrue(device.hasObject(By.text("Desktop as it is there")))
        assertFalse(device.hasObject(By.text("One more screen")))
    }

    @Test
    fun findsSomething() {
        open("0.4.7 offer linux quit")
        val field = find(By.clazz("android.widget.EditText"))
        field.text = "GAM"
        gone(By.text("My notes"))
        // Both of its windows, too, whatever they are called.
        for (name in listOf("My game", "Its settings", "Game")) text(name)
        assertFalse(device.hasObject(By.text("Closed")))
        named("Clear").click()
        text("My notes")
    }

    @Test
    fun changesAComputer() {
        open("0.4.7 offer linux quit")
        named("More").click()
        text("Edit").click()
        text("Cancel")
        device.findObjects(By.clazz("android.widget.EditText"))[0].text = "Holiday"
        text("Save").click()
        text("Holiday")
        // It is the same one, so nobody asks about its key again.
        text("My game", 15)
        assertEquals("Holiday", Store(context).machines.single().name)
        Store(context).run { put(machines.single().copy(name = "Test")) }
    }
}
